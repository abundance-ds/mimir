use crate::{Kind, Record};
use roxmltree::Node;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

const MAX_HTML: usize = 10 * 1024 * 1024;
const MAX_REFS: usize = 2_000;
const MAX_CITATIONS: usize = 4_000;
const MAX_TEXT: usize = 4_096;
const MAX_CONTEXT: usize = 480;

#[derive(Clone, Debug, Default)]
struct RefItem {
    original_id: Option<String>,
    id: String,
    label: String,
    title: Option<String>,
    raw: String,
    doi: Option<String>,
    pmid: Option<String>,
    year: Option<String>,
    authors: Vec<String>,
    source: String,
    doi_source: Option<String>,
    provenance: Map<String, Value>,
}

#[derive(Clone, Debug)]
struct Xref {
    node_id: u32,
    targets: Vec<String>,
    label: String,
    context: String,
    section: Option<String>,
    range_end: Option<u32>,
}

/// Extract bibliography records and in-text bibliography links from one source.
/// `crossref` is a Crossref work object, never a response envelope.
pub(crate) fn build(
    record: &crate::Record,
    source: Option<(crate::Kind, &[u8])>,
    crossref: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    let (mut refs, mut xrefs, mut source_name) = match source {
        Some((Kind::Xml, bytes)) => parse_xml(bytes).unwrap_or_default(),
        Some((Kind::Html, bytes)) => parse_html(bytes).unwrap_or_default(),
        _ => Default::default(),
    };
    let usable_crossref = crossref.filter(|value| crossref_is_for_record(value, record));
    let items = usable_crossref
        .and_then(|work| work["reference"].as_array())
        .into_iter()
        .flatten()
        .take(MAX_REFS)
        .enumerate()
        .filter_map(|(index, item)| crossref_item(item, index + 1))
        .collect::<Vec<_>>();
    if refs.is_empty() {
        // Crossref order is not a map to in-text citation numbers.
        source_name.clear();
        xrefs.clear();
        refs = items;
        for r in &mut refs {
            r.provenance.insert("kind".into(), json!("metadata_only"));
        }
    } else {
        enrich(&mut refs, &items);
    }
    if refs.is_empty() {
        return None;
    }

    assign_ids(&mut refs);
    let id_map = id_map(&refs);
    let citations = make_citations(xrefs, &id_map, &refs);
    let references = refs.into_iter().map(reference_json).collect::<Vec<_>>();
    let output_source = if source_name.is_empty() {
        "crossref"
    } else {
        source_name.as_str()
    };
    let bibliography_source = if source_name.is_empty() {
        "crossref_metadata"
    } else {
        source_name.as_str()
    };
    Some(json!({
        "references": references,
        "citations": citations,
        "source": output_source,
        "bibliography_source": bibliography_source,
        "provenance": {
            "record_doi": record.doi.clone(),
            "crossref_verified": usable_crossref.is_some(),
        },
    }))
}

/// Last resort for verified PDFs without structured records. Require a
/// standalone bibliography heading and consecutive, explicitly numbered
/// entries. Keep the original text, not guessed authors, titles or targets.
pub(crate) fn from_pdf(pages: &crate::Pages) -> Option<Value> {
    use regex::Regex;
    use std::sync::LazyLock;
    static NUMBER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:\[(\d{1,4})\]|(\d{1,4})[.)])\s+(.+)$").unwrap());
    let mut started = false;
    let mut rows: Vec<(usize, String)> = Vec::new();
    'pages: for page in &pages.pages {
        if page.ocr {
            if started {
                break;
            }
            continue;
        }
        for line in page.text.lines().map(str::trim).filter(|s| !s.is_empty()) {
            if line.len() <= 48 {
                let heading = line.trim_end_matches(':').to_ascii_lowercase();
                if matches!(
                    heading.as_str(),
                    "references" | "bibliography" | "literature cited" | "works cited"
                ) {
                    started = true;
                    continue;
                }
                if started
                    && matches!(
                        heading.as_str(),
                        "acknowledgments"
                            | "acknowledgements"
                            | "appendix"
                            | "supporting information"
                            | "supplementary information"
                            | "author contributions"
                    )
                {
                    break 'pages;
                }
            }
            if !started {
                continue;
            }
            if let Some(cap) = NUMBER.captures(line) {
                let n = cap
                    .get(1)
                    .or_else(|| cap.get(2))?
                    .as_str()
                    .parse::<usize>()
                    .ok()?;
                if n != rows.len() + 1 || n > MAX_REFS {
                    break 'pages;
                }
                rows.push((page.number, trim_limit(&cap[3], MAX_TEXT)));
            } else if let Some((_, entry)) = rows.last_mut() {
                if entry.len() < MAX_TEXT && !line.bytes().all(|c| c.is_ascii_digit()) {
                    entry.push(' ');
                    entry.extend(line.chars().take(MAX_TEXT - entry.len()));
                }
            }
        }
    }
    if rows.len() < 3
        || rows.iter().take(3).any(|(_, text)| {
            text.chars().count() < 18 || (year_from(text).is_none() && find_doi(text).is_none())
        })
    {
        return None;
    }
    let references = rows
        .into_iter()
        .enumerate()
        .map(|(i, (page, raw))| {
            let doi = find_doi(&raw);
            let mut provenance = Map::new();
            provenance.insert("pdf_page".into(), json!(page));
            reference_json(RefItem {
                id: format!("pdf-{}", i + 1),
                label: (i + 1).to_string(),
                raw,
                source: "pdf".into(),
                doi_source: doi.as_ref().map(|_| "pdf".into()),
                doi,
                provenance,
                ..Default::default()
            })
        })
        .collect::<Vec<_>>();
    Some(
        json!({"references":references,"citations":[],"source":"pdf","bibliography_source":"pdf","provenance":{"method":"numbered_text","crossref_verified":false}}),
    )
}

fn parse_xml(bytes: &[u8]) -> Option<(Vec<RefItem>, Vec<Xref>, String)> {
    let document = crate::jats::read_xml(bytes).ok()?;
    let root = document.root_element();
    if matches!(local(root), "pmc-articleset" | "article-set")
        && root
            .children()
            .filter(|node| node.is_element() && local(*node) == "article")
            .count()
            != 1
    {
        return None;
    }
    if root.descendants().any(|node| node.ancestors().count() > 52) {
        return None;
    }
    let mut refs = Vec::new();
    let mut source = "jats";
    for node in root.descendants().filter(|node| node.is_element()) {
        let tag = local(node);
        let is_ref = if tag == "ref" {
            node.ancestors().any(|parent| local(parent) == "ref-list")
        } else if tag == "bib-reference" {
            node.ancestors()
                .any(|parent| matches!(local(parent), "bibliography" | "bibliography-sec"))
        } else if matches!(tag, "bibl" | "biblStruct") {
            node.ancestors().any(|parent| local(parent) == "listBibl")
        } else {
            false
        };
        if !is_ref || refs.len() >= MAX_REFS {
            continue;
        }
        if matches!(tag, "bib-reference") {
            source = "elsevier";
        } else if matches!(tag, "bibl" | "biblStruct") {
            source = "tei";
        }
        if tag == "ref"
            && node
                .ancestors()
                .any(|parent| parent.id() != node.id() && local(parent) == "ref")
        {
            continue;
        }
        refs.push(xml_reference(node, source));
    }
    let xrefs = xml_xrefs(root, &refs);
    Some((refs, xrefs, source.into()))
}

fn xml_reference(node: Node<'_, '_>, source: &str) -> RefItem {
    let citation = node.descendants().find(|child| {
        matches!(
            local(*child),
            "element-citation" | "mixed-citation" | "nlm-citation" | "citation"
        )
    });
    let field_root = citation.unwrap_or(node);
    let raw = clean_text(&text_of(field_root)).unwrap_or_default();
    let title = first_text(
        field_root,
        &["article-title", "chapter-title", "part-title", "title"],
    );
    let doi = first_id(field_root, &["doi"], &["pub-id", "idno"]);
    let pmid = first_id(field_root, &["pmid", "pubmed"], &["pub-id", "idno"]);
    let year = first_text(field_root, &["year", "date", "date-in-citation"])
        .or_else(|| {
            field_root
                .descendants()
                .find_map(|child| child.attribute("when").map(str::to_owned))
        })
        .and_then(|value| year_from(&value));
    let authors = people(field_root);
    let extracted_doi = doi.or_else(|| find_doi(&raw)).and_then(normalize_doi);
    RefItem {
        original_id: attr(node, &["id", "xml:id"]).filter(|value| value.len() <= 256),
        id: String::new(),
        label: first_direct_text(node, "label").unwrap_or_default(),
        title,
        raw: trim_limit(&raw, MAX_TEXT),
        doi: extracted_doi.clone(),
        pmid: pmid
            .or_else(|| find_marker(&raw, "pmid"))
            .filter(|v| !v.is_empty() && v.len() <= 12 && v.bytes().all(|c| c.is_ascii_digit())),
        year,
        authors,
        source: source.into(),
        doi_source: extracted_doi.as_ref().map(|_| source.into()),
        ..RefItem::default()
    }
}

fn xml_xrefs(root: Node<'_, '_>, refs: &[RefItem]) -> Vec<Xref> {
    let known = refs
        .iter()
        .filter_map(|r| r.original_id.as_deref())
        .collect::<HashSet<_>>();
    root.descendants()
        .filter(|n| matches!(local(*n), "xref" | "ref" | "cross-ref" | "cross-refs"))
        .filter_map(|node| {
            if in_bibliography(node) {
                return None;
            }
            let ty = node
                .attribute("ref-type")
                .or_else(|| node.attribute("type"));
            if ty.is_some_and(|t| !matches!(t, "bibr" | "bibliography" | "ref" | "bibl")) {
                return None;
            }
            let targets = attr(node, &["rid", "refid", "refids", "target"])?
                .split_whitespace()
                .map(|value| value.trim_start_matches('#'))
                .filter(|value| !value.is_empty() && value.len() <= 256)
                .take(32)
                .map(str::to_owned)
                .collect::<Vec<_>>();
            // CE cross-ref also addresses figures and footnotes. Keep broken
            // bibliography links, but do not report other anchors as citations.
            if targets.is_empty()
                || (ty.is_none()
                    && !targets.iter().any(|id| {
                        known.contains(id.as_str())
                            || local(node) == "xref"
                            || id.starts_with("bib")
                    }))
            {
                return None;
            }
            Some(Xref {
                node_id: node.id().get(),
                targets,
                label: trim_limit(text_of(node).trim(), 64),
                context: context(node),
                section: section(node),
                // The next *retained* citation may not be the adjacent
                // element. Bind the range to that exact XML sibling.
                range_end: node
                    .next_sibling_element()
                    .filter(|next| range_separator(node, *next))
                    .map(|next| next.id().get()),
            })
        })
        .take(MAX_CITATIONS)
        .collect()
}

fn parse_html(bytes: &[u8]) -> Option<(Vec<RefItem>, Vec<Xref>, String)> {
    if bytes.is_empty() || bytes.len() > MAX_HTML {
        return None;
    }
    let source = String::from_utf8_lossy(bytes);
    let dom = dom_query::Document::from(source.as_ref());
    let reference_selection = dom.select(
        "[role=doc-biblioentry],.references li,.reference-list li,.ref-list li,.bibliography li,#references li,li[id*='ref'],li[id^='bib'],li[id^='B'],li.ref,li.reference,div.ref,div.reference,p.ref,p.reference,p[id^='ref'],[data-reference-id]",
    );
    let selected = reference_selection.nodes();
    let ids = selected.iter().map(|node| node.id).collect::<HashSet<_>>();
    let mut refs = Vec::new();
    for node in selected {
        if refs.len() >= MAX_REFS {
            break;
        }
        if node
            .ancestors(None)
            .iter()
            .any(|parent| ids.contains(&parent.id))
            || node.has_name("a")
        {
            continue;
        }
        let raw = clean_text(&node.text()).unwrap_or_default();
        if raw.is_empty() {
            continue;
        }
        let id = node
            .attr("id")
            .or_else(|| node.attr("data-reference-id"))
            .or_else(|| node.attr("data-ref-id"))
            .map(|value| value.trim_start_matches('#').to_owned());
        let label = leading_number(&raw);
        let doi = find_doi(&raw).or_else(|| {
            node.descendants()
                .iter()
                .filter_map(|n| n.attr("href"))
                .find_map(|s| normalize_doi(s.to_string()))
        });
        refs.push(RefItem {
            original_id: id.filter(|value| value.len() <= 256),
            id: String::new(),
            label: label.unwrap_or_default(),
            title: None,
            raw: trim_limit(&raw, MAX_TEXT),
            doi: doi.clone(),
            pmid: find_marker(&raw, "pmid"),
            year: year_from(&raw),
            authors: Vec::new(),
            source: "html".into(),
            doi_source: doi.map(|_| "html".into()),
            provenance: Map::new(),
        });
    }
    let mut xrefs = Vec::new();
    let known = refs
        .iter()
        .filter_map(|r| r.original_id.as_deref())
        .collect::<HashSet<_>>();
    let xref_selection = dom.select("a[href^='#'],a[data-rid],a[data-ref-id],span[xref]");
    for node in xref_selection.nodes().iter().copied().take(MAX_CITATIONS) {
        if node
            .ancestors(None)
            .iter()
            .any(|parent| ids.contains(&parent.id))
        {
            continue;
        }
        let target = node
            .attr("data-rid")
            .or_else(|| node.attr("data-ref-id"))
            .or_else(|| node.attr("xref"))
            .or_else(|| node.attr("href"))
            .unwrap_or_default()
            .trim_start_matches('#')
            .to_owned();
        if target.is_empty()
            || target.len() > 256
            || (!known.contains(target.as_str())
                && node.attr("role").as_deref() != Some("doc-biblioref"))
        {
            continue;
        }
        xrefs.push(Xref {
            node_id: 0,
            targets: vec![target],
            label: trim_limit(node.text().trim(), 64),
            context: html_context(node),
            section: html_section(node),
            range_end: None,
        });
    }
    Some((refs, xrefs, "html".into()))
}

// Match only unique, corroborated identifiers. Crossref often puts the
// title inside a formatted citation instead of a separate article-title.
// Pre-normalize once; never use the position in the reference array.
fn compact(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    value
        .nfkd()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn enrich(refs: &mut [RefItem], items: &[RefItem]) {
    if items.is_empty() {
        return;
    }
    let mut source_counts = HashMap::new();
    for reference in refs.iter() {
        if let (Some(year), Some(title)) = (&reference.year, &reference.title) {
            *source_counts
                .entry((year.clone(), compact(title)))
                .or_insert(0usize) += 1;
        }
    }
    let mut by_year: HashMap<&str, Vec<(&RefItem, String)>> = HashMap::new();
    for item in items {
        if let Some(year) = item.year.as_deref() {
            if item.doi.is_some() {
                by_year
                    .entry(year)
                    .or_default()
                    .push((item, compact(item.title.as_deref().unwrap_or(&item.raw))));
            }
        }
    }
    for reference in refs {
        let (Some(year), Some(title)) = (&reference.year, &reference.title) else {
            continue;
        };
        let Some(candidates) = by_year.get(year.as_str()) else {
            continue;
        };
        let wanted = compact(title);
        let length = wanted.chars().count();
        if length < 12
            || candidates.len() > 256
            || source_counts.get(&(year.clone(), wanted.clone())) != Some(&1)
        {
            continue;
        }
        let mut matches = candidates.iter().filter(|(candidate, text)| {
            if candidate.title.is_some() {
                *text == wanted
            } else {
                length >= 24 && text.contains(&wanted)
            }
        });
        let Some((candidate, _)) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        let Some(doi) = candidate.doi.as_ref() else {
            continue;
        };
        if let Some(own) = &reference.doi {
            if !same_doi(own, doi) {
                reference
                    .provenance
                    .insert("conflicting_crossref_doi".into(), json!(doi));
            }
            continue;
        }
        if reference.raw.to_ascii_lowercase().contains("preprint")
            || reference.raw.to_ascii_lowercase().contains("arxiv:")
        {
            continue;
        }
        reference.doi = Some(doi.clone());
        reference.doi_source = Some("crossref".into());
        reference
            .provenance
            .insert("doi_evidence".into(), json!("unique_title_and_year"));
    }
}

fn make_citations(xrefs: Vec<Xref>, ids: &HashMap<String, String>, refs: &[RefItem]) -> Vec<Value> {
    // Never infer numbers from array positions or duplicate labels.
    let mut labels = HashMap::new();
    for r in refs {
        if let Ok(n) = r.label.trim_matches(['.', '[', ']']).parse::<u32>() {
            labels
                .entry(n)
                .and_modify(|id| *id = None)
                .or_insert(Some(&r.id));
        }
    }
    let mut out = Vec::new();
    let mut skip = false;
    for (index, xref) in xrefs.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        let mut unresolved = Vec::new();
        let mut explicit = Vec::new();
        for target in &xref.targets {
            if let Some(id) = ids.get(target) {
                explicit.push(id.clone());
            } else {
                unresolved.push(target.clone());
            }
        }
        let mut resolved = explicit.clone();
        let mut inferred = Vec::new();
        if let Some(next) = xrefs.get(index + 1) {
            if let Some((start, end)) = range(xref, next) {
                let lookup = |n| labels.get(&n).copied().flatten();
                // Both endpoints must resolve to their printed labels. If
                // any intervening label is missing, leave two resolved links.
                if resolved.first().is_some_and(|id| Some(id) == lookup(start))
                    && lookup(end).is_some_and(|id| Some(id) == ids.get(&next.targets[0]))
                {
                    if let Some(middle) = (start + 1..end)
                        .map(|n| lookup(n).cloned())
                        .collect::<Option<Vec<_>>>()
                    {
                        inferred = middle;
                        resolved.extend(inferred.iter().cloned());
                        resolved.push(ids[&next.targets[0]].clone());
                        explicit.push(ids[&next.targets[0]].clone());
                        skip = true;
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        resolved.retain(|id| seen.insert(id.clone()));
        out.push(json!({
            "targets": resolved,
            "context": xref.context,
            "section": xref.section,
            "explicit": explicit,
            "inferred": inferred,
            "unresolved": unresolved,
            "unresolved_source": "in_text_xref",
        }));
    }
    out
}

fn range(first: &Xref, second: &Xref) -> Option<(u32, u32)> {
    if first.range_end != Some(second.node_id)
        || first.targets.len() != 1
        || second.targets.len() != 1
    {
        return None;
    }
    let (a, b) = (first.label.parse().ok()?, second.label.parse().ok()?);
    (b > a && b - a <= 20).then_some((a, b))
}

fn assign_ids(refs: &mut [RefItem]) {
    let mut used = HashSet::new();
    for (index, item) in refs.iter_mut().enumerate() {
        let preferred = item
            .original_id
            .clone()
            .filter(|id| !id.is_empty() && used.insert(id.clone()));
        item.id = preferred.unwrap_or_else(|| {
            let mut candidate = format!("ref-{}", index + 1);
            while !used.insert(candidate.clone()) {
                candidate.push('x');
            }
            candidate
        });
    }
}

fn id_map(refs: &[RefItem]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut ambiguous = HashSet::new();
    for item in refs {
        if let Some(original) = &item.original_id {
            if ambiguous.contains(original) {
                continue;
            }
            if out.contains_key(original) {
                out.remove(original);
                ambiguous.insert(original.clone());
            } else {
                out.insert(original.clone(), item.id.clone());
            }
        }
    }
    out
}

fn reference_json(item: RefItem) -> Value {
    json!({
        "id": item.id,
        "label": trim_limit(&item.label,64),
        "confidence": match item.source.as_str() {
            "pdf" => "low",
            "crossref" | "html" => "medium",
            _ if item.doi_source.as_deref()==Some("crossref") => "medium",
            _ => "high"
        },
        "title": item.title,
        "raw": item.raw,
        "doi": item.doi,
        "pmid": item.pmid,
        "year": item.year,
        "authors": item.authors,
        "source": item.source,
        "doi_source": item.doi_source,
        "provenance": item.provenance,
    })
}

fn crossref_is_for_record(value: &Value, record: &Record) -> bool {
    match (record.doi.as_deref(), crossref_doi(value)) {
        (Some(a), Some(b)) => same_doi(a, &b),
        _ => false,
    }
}

fn crossref_item(item: &Value, index: usize) -> Option<RefItem> {
    let doi = crossref_doi(item);
    let title = crossref_string(item, &["article-title", "title"]);
    let raw = crossref_string(item, &["unstructured"])
        .or_else(|| title.clone())
        .or_else(|| doi.clone())?;
    Some(RefItem {
        original_id: crossref_string(item, &["key"]).filter(|id| id.len() <= 256),
        label: index.to_string(),
        title,
        year: crossref_year(item),
        raw,
        doi_source: doi.as_ref().map(|_| "crossref".into()),
        doi,
        pmid: crossref_string(item, &["pmid"]),
        authors: crossref_authors(item),
        source: "crossref".into(),
        ..Default::default()
    })
}

fn crossref_string(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        value.get(*key).and_then(|v| match v {
            Value::String(text) => clean_text(text),
            Value::Array(values) => values.first().and_then(|v| {
                v.as_str()
                    .and_then(clean_text)
                    .or_else(|| v.as_i64().map(|number| number.to_string()))
            }),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
    })
}

fn crossref_doi(value: &Value) -> Option<String> {
    crossref_string(value, &["DOI", "doi"]).and_then(normalize_doi)
}
fn crossref_year(value: &Value) -> Option<String> {
    crossref_string(value, &["year"])
        .and_then(|value| year_from(&value))
        .or_else(|| value.get("published-print").and_then(date_year))
        .or_else(|| value.get("published-online").and_then(date_year))
}
fn date_year(value: &Value) -> Option<String> {
    value
        .get("date-parts")?
        .as_array()?
        .first()?
        .as_array()?
        .first()?
        .as_i64()
        .map(|n| n.to_string())
}
fn crossref_authors(value: &Value) -> Vec<String> {
    if let Some(name) = value["author"].as_str() {
        return vec![trim_limit(name, 256)];
    }
    value
        .get("author")
        .and_then(Value::as_array)
        .map(|authors| {
            authors
                .iter()
                .take(32)
                .filter_map(|author| {
                    author
                        .get("family")
                        .and_then(Value::as_str)
                        .or_else(|| author.get("name").and_then(Value::as_str))
                        .map(|name| trim_limit(name, 256))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn people(node: Node<'_, '_>) -> Vec<String> {
    node.descendants()
        .filter(|child| {
            matches!(
                local(*child),
                "name" | "string-name" | "author" | "persName" | "collab"
            )
        })
        .take(64)
        .filter_map(|child| {
            let value =
                first_text(child, &["surname", "family"]).or_else(|| clean_text(&text_of(child)));
            value.filter(|v| !v.is_empty() && v.len() <= 256)
        })
        .collect()
}

fn first_id(node: Node<'_, '_>, values: &[&str], containers: &[&str]) -> Option<String> {
    node.descendants()
        .find(|child| {
            values
                .iter()
                .any(|value| local(*child).eq_ignore_ascii_case(value))
                || (containers
                    .iter()
                    .any(|value| local(*child).eq_ignore_ascii_case(value))
                    && child
                        .attribute("pub-id-type")
                        .or_else(|| child.attribute("type"))
                        .is_some_and(|kind| {
                            values.iter().any(|value| kind.eq_ignore_ascii_case(value))
                        }))
        })
        .and_then(|child| clean_text(&text_of(child)))
}
fn first_text(node: Node<'_, '_>, names: &[&str]) -> Option<String> {
    node.descendants()
        .find(|child| names.iter().any(|name| local(*child) == *name))
        .and_then(|child| clean_text(&text_of(child)))
}
fn first_direct_text(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .find(|child| local(*child) == name)
        .and_then(|child| clean_text(&text_of(child)))
}
fn attr(node: Node<'_, '_>, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        node.attribute(*name)
            .or_else(|| {
                (*name == "xml:id")
                    .then(|| node.attribute(("http://www.w3.org/XML/1998/namespace", "id")))
                    .flatten()
            })
            .map(str::to_owned)
    })
}
fn local<'a, 'input>(node: Node<'a, 'input>) -> &'input str {
    if !node.is_element() {
        ""
    } else {
        node.tag_name()
            .name()
            .rsplit(':')
            .next()
            .unwrap_or(node.tag_name().name())
    }
}
fn in_bibliography(node: Node<'_, '_>) -> bool {
    node.ancestors().any(|parent| {
        parent.id() != node.id()
            && matches!(
                local(parent),
                "ref-list"
                    | "listBibl"
                    | "bibliography"
                    | "bibliography-sec"
                    | "bib-reference"
                    | "ref"
            )
    })
}
fn range_separator(first: Node<'_, '_>, second: Node<'_, '_>) -> bool {
    if first.parent().map(|node| node.id()) != second.parent().map(|node| node.id()) {
        return false;
    }
    let mut current = first.next_sibling();
    let mut text = String::new();
    while let Some(node) = current {
        if node.id() == second.id() {
            return matches!(text.trim(), "-" | "–" | "—");
        }
        if node.is_text() {
            text.push_str(node.text().unwrap_or_default());
        } else if node.is_element() {
            return false;
        }
        current = node.next_sibling();
    }
    false
}
fn text_of(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for child in node
        .descendants()
        .filter(|child| child.is_text())
        .take(10_000)
    {
        if let Some(value) = child.text() {
            if out.len() >= MAX_TEXT * 2 {
                break;
            }
            if value.len() > MAX_TEXT * 2 {
                out.extend(value.chars().take(MAX_TEXT * 2));
                break;
            }
            out.push_str(value);
            out.push(' ');
        }
    }
    out
}
fn clean_text(value: &str) -> Option<String> {
    let end = value
        .char_indices()
        .nth(MAX_TEXT * 2)
        .map(|(index, _)| index)
        .unwrap_or(value.len());
    let value = value[..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!value.is_empty()).then_some(value)
}
fn trim_limit(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}
fn year_from(value: &str) -> Option<String> {
    value
        .split(|c: char| !c.is_ascii_digit())
        .find(|part| {
            part.len() == 4
                && part
                    .as_bytes()
                    .first()
                    .is_some_and(|byte| *byte == b'1' || *byte == b'2')
        })
        .map(str::to_owned)
}
fn normalize_doi(value: String) -> Option<String> {
    let value = value
        .trim()
        .trim_start_matches("https://doi.org/")
        .trim_start_matches("http://doi.org/")
        .trim_start_matches("doi:")
        .trim()
        .trim_end_matches(['.', ',', ';']);
    let value = if value.ends_with(')') && !value.contains('(') {
        value.trim_end_matches(')')
    } else {
        value
    };
    if value.len() > 512 {
        return None;
    }
    crate::parse_identifier(value).ok()?.doi
}
fn same_doi(a: &str, b: &str) -> bool {
    normalize_doi(a.to_owned())
        .zip(normalize_doi(b.to_owned()))
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(&b))
}
fn find_doi(value: &str) -> Option<String> {
    value.split_whitespace().find_map(|word| {
        word.find("10.")
            .and_then(|i| normalize_doi(word[i..].to_owned()))
    })
}
fn find_marker(value: &str, marker: &str) -> Option<String> {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .windows(2)
        .find(|pair| pair[0].trim_end_matches(':').eq_ignore_ascii_case(marker))
        .and_then(|pair| {
            clean_text(pair[1]).map(|v| v.trim_matches(|c: char| !c.is_ascii_digit()).to_owned())
        })
}
fn leading_number(value: &str) -> Option<String> {
    value.split_whitespace().next().and_then(|v| {
        v.trim_matches(|c: char| !c.is_ascii_digit())
            .parse::<u32>()
            .ok()
            .map(|n| n.to_string())
    })
}
fn context(node: Node<'_, '_>) -> String {
    let block = node
        .ancestors()
        .find(|p| matches!(local(*p), "p" | "para" | "ab" | "s" | "caption"))
        .unwrap_or(node);
    if block == node {
        return trim_limit(text_of(node).trim(), MAX_CONTEXT);
    }
    // Read a bounded window around the actual marker, not the beginning
    // of a paragraph that may span several pages.
    let mut before = String::new();
    for text in node
        .prev_siblings()
        .skip(1)
        .chain(
            node.ancestors()
                .skip(1)
                .take_while(|p| *p != block)
                .flat_map(|p| p.prev_siblings().skip(1)),
        )
        .take(64)
    {
        let snippet = text_of(text);
        before.extend(
            snippet
                .chars()
                .rev()
                .take(MAX_CONTEXT / 2 - before.chars().count()),
        );
        if before.chars().count() >= MAX_CONTEXT / 2 {
            break;
        }
    }
    let mut value = before.chars().rev().collect::<String>();
    for text in node
        .next_siblings()
        .chain(
            node.ancestors()
                .skip(1)
                .take_while(|p| *p != block)
                .flat_map(|p| p.next_siblings().skip(1)),
        )
        .take(64)
    {
        value.extend(
            text_of(text)
                .chars()
                .take(MAX_CONTEXT - value.chars().count()),
        );
        if value.chars().count() >= MAX_CONTEXT {
            break;
        }
    }
    clean_text(&value).unwrap_or_default()
}
fn section(node: Node<'_, '_>) -> Option<String> {
    node.ancestors()
        .into_iter()
        .find(|parent| matches!(local(*parent), "sec" | "div" | "section"))
        .and_then(|parent| first_text(parent, &["title", "head", "section-title"]))
        .map(|value| trim_limit(&value, 256))
}
fn html_context(node: dom_query::NodeRef<'_>) -> String {
    node.ancestors(None)
        .into_iter()
        .find(|parent| parent.has_name("p") || parent.has_name("div"))
        .map(|parent| trim_limit(&clean_text(&parent.text()).unwrap_or_default(), MAX_CONTEXT))
        .unwrap_or_else(|| trim_limit(&clean_text(&node.text()).unwrap_or_default(), MAX_CONTEXT))
}
fn html_section(node: dom_query::NodeRef<'_>) -> Option<String> {
    node.ancestors(None)
        .into_iter()
        .find(|parent| parent.has_name("section") || parent.has_name("article"))
        .and_then(|parent| {
            parent
                .children()
                .into_iter()
                .find(|child| child.has_name("h1") || child.has_name("h2") || child.has_name("h3"))
                .and_then(|head| clean_text(&head.text()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        Record {
            doi: Some("10.1000/main".into()),
            ..Record::default()
        }
    }

    #[test]
    fn pdf_requires_a_numbered_list_in_a_text_layer() {
        let mut pages=crate::Pages{page_count:2,pages:vec![
            crate::Page{number:1,ocr:false,text:"Results\n1. A measured outcome in 2024.\nReferences\n[1] The first publication (2021).".into()},
            crate::Page{number:2,ocr:false,text:"[2] Second publication (2022).\ndoi:10.1234/second\n[3] Third publication (2023).\nAppendix\n[4] Not a reference.".into()}]};
        let data = from_pdf(&pages).unwrap();
        assert_eq!(data["references"].as_array().unwrap().len(), 3);
        assert_eq!(data["references"][1]["provenance"]["pdf_page"], 2);
        assert_eq!(data["references"][1]["confidence"], "low");
        assert_eq!(data["references"][1]["doi"], "10.1234/second");
        pages.pages[1].ocr = true;
        assert!(from_pdf(&pages).is_none());
        pages.pages[1].ocr = false;
        pages.pages[0].text.clear();
        assert!(from_pdf(&pages).is_none());
    }

    #[test]
    fn html_anchors_do_not_turn_navigation_or_figures_into_citations() {
        let html=br##"<nav><a href="#main">Skip</a></nav><article><p>See <a href="#bib1">[1]</a> and <a href="#fig1">Fig. 1</a>.</p></article><div class="references"><ol><li id="bib1">[1] Study. 2020. <a href="https://doi.org/10.1234/ref">DOI</a></li></ol></div>"##;
        let output = build(&record(), Some((Kind::Html, html)), None).unwrap();
        assert_eq!(output["citations"].as_array().unwrap().len(), 1);
        assert_eq!(output["citations"][0]["targets"][0], "bib1");
        assert_eq!(output["references"][0]["doi"], "10.1234/ref");
    }

    #[test]
    fn crossref_requires_matching_year_and_unique_title_not_order() {
        let xml=br#"<article><back><ref-list><ref id="r1"><article-title>Long article title on a specific subject</article-title><year>2021</year></ref><ref id="r2"><article-title>Another long article title on a specific subject</article-title><year>2022</year></ref></ref-list></back></article>"#;
        let work = json!({"DOI":"10.1000/main","reference":[
            {"year":"2020","unstructured":"Another long article title on a specific subject. J. Sci 84.","DOI":"10.1234/other"},
            {"year":"2021","unstructured":"Someone. Long article title on a specific subject. J. Sci 85.","DOI":"10.1234/right"}]});
        let data = build(&record(), Some((Kind::Xml, xml)), Some(&work)).unwrap();
        assert_eq!(data["references"][0]["doi"], "10.1234/right");
        assert_eq!(data["references"][0]["doi_source"], "crossref");
        assert!(data["references"][1]["doi"].is_null());
    }

    #[test]
    fn a_range_with_no_target_or_duplicate_labels_stays_explicit() {
        let xml = r#"<article><body><p>See <xref rid="a">1</xref>–<xref rid="b">3</xref>.</p></body><back><ref-list><ref id="a"><label>1</label></ref><ref id="x"><label>2</label></ref><ref id="y"><label>2</label></ref><ref id="b"><label>3</label></ref></ref-list></back></article>"#;
        for xml in [xml.to_owned(), xml.replace("rid=\"a\"", "rid=\"unknown\"")] {
            let data = build(&record(), Some((Kind::Xml, xml.as_bytes())), None).unwrap();
            assert_eq!(data["citations"].as_array().unwrap().len(), 2);
            assert_eq!(data["citations"][0]["inferred"], json!([]));
        }
    }

    #[test]
    fn a_skipped_xref_cannot_join_citations_across_sections() {
        for skipped in [
            r#"<xref ref-type="fig" rid="f1">Fig 1</xref>"#,
            r#"<xref ref-type="bibr">2</xref>"#,
        ] {
            let xml = format!(
                r#"<article><body>
                <sec><title>Intro</title><p>Prior work <xref ref-type="bibr" rid="r1">1</xref>–{skipped}.</p></sec>
                <sec><title>Methods</title><p>Protocol <xref ref-type="bibr" rid="r4">4</xref>.</p></sec>
                </body><back><ref-list>
                <ref id="r1"><label>1</label></ref><ref id="r2"><label>2</label></ref>
                <ref id="r3"><label>3</label></ref><ref id="r4"><label>4</label></ref>
                </ref-list></back></article>"#
            );
            let output = build(&record(), Some((Kind::Xml, xml.as_bytes())), None).unwrap();
            let citations = output["citations"].as_array().unwrap();
            assert_eq!(citations.len(), 2, "{skipped}");
            assert_eq!(citations[0]["targets"], json!(["r1"]));
            assert_eq!(citations[0]["inferred"], json!([]));
            assert_eq!(citations[1]["section"], "Methods");
            assert_eq!(citations[1]["targets"], json!(["r4"]));
        }
    }

    #[test]
    fn extracts_xml_and_expands_range() {
        let xml = r#"<article><body><p>See <xref rid="R2">2</xref>–<xref rid="R5">5</xref>.</p></body><back><ref-list><ref id="R2"><label>2</label><mixed-citation>Smith. First study. 2020. doi:10.1/a</mixed-citation></ref><ref id="R3"><label>3</label><mixed-citation>Second study. 2020.</mixed-citation></ref><ref id="R4"><label>4</label><mixed-citation>Third study. 2021.</mixed-citation></ref><ref id="R5"><label>5</label><element-citation><article-title>Fourth study</article-title><year>2022</year></element-citation></ref></ref-list></back></article>"#;
        let output = build(&record(), Some((Kind::Xml, xml.as_bytes())), None).unwrap();
        assert_eq!(output["references"].as_array().unwrap().len(), 4);
        assert_eq!(output["citations"][0]["explicit"], json!(["R2", "R5"]));
        assert_eq!(
            output["citations"][0]["targets"].as_array().unwrap().len(),
            4
        );
        assert_eq!(
            output["citations"][0]["inferred"].as_array().unwrap().len(),
            2
        );
    }

    #[test]
    fn keeps_wrong_doi_and_rejects_wrong_crossref_work() {
        let xml = br#"<article><back><ref-list><ref id="r1"><mixed-citation><article-title>Same title</article-title><year>2020</year><pub-id pub-id-type="doi">10.1000/wrong</pub-id></mixed-citation></ref></ref-list></back></article>"#;
        let crossref = json!({"DOI":"10.1000/other","reference":[{"title":["Same title"],"year":"2020","DOI":"10.1000/right"}]});
        let output = build(&record(), Some((Kind::Xml, xml)), Some(&crossref)).unwrap();
        assert_eq!(output["references"][0]["doi"], "10.1000/wrong");
        assert!(!output["provenance"]["crossref_verified"].as_bool().unwrap());
    }

    #[test]
    fn ambiguous_crossref_does_not_add_doi() {
        let xml = br#"<article><back><ref-list><ref id="r1"><mixed-citation><article-title>Same specific title</article-title><year>2020</year></mixed-citation></ref></ref-list></back></article>"#;
        let crossref = json!({"DOI":"10.1000/main","reference":[{"title":["Same specific title"],"year":"2020","DOI":"10.1000/a"},{"title":["Same specific title"],"year":"2020","DOI":"10.1000/b"}]});
        let output = build(&record(), Some((Kind::Xml, xml)), Some(&crossref)).unwrap();
        assert!(output["references"][0]["doi"].is_null());
    }

    #[test]
    fn tei_and_elsevier_match_named_targets_not_figure_links() {
        let cases = [
            (
                r##"<TEI><text><body><p>As shown in <ref type="bibl" target="#r1">A</ref>.</p></body><back><listBibl><biblStruct xml:id="r1"><analytic><title>Test title</title></analytic><idno type="DOI">10.1234/linked</idno></biblStruct></listBibl></back></text></TEI>"##,
                "tei",
            ),
            (
                r#"<article xmlns:ce="http://www.elsevier.com/xml/common/dtd"><body><ce:para>As shown in <ce:cross-ref refid="r1">A</ce:cross-ref> and <ce:cross-ref refid="fig1">Fig. 1</ce:cross-ref>.</ce:para></body><ce:bibliography><ce:bib-reference id="r1"><ce:doi>10.1234/linked</ce:doi></ce:bib-reference></ce:bibliography></article>"#,
                "elsevier",
            ),
        ];
        for (xml, name) in cases {
            let result = build(&record(), Some((Kind::Xml, xml.as_bytes())), None).unwrap();
            assert_eq!(result["bibliography_source"], name);
            assert_eq!(result["references"][0]["doi"], "10.1234/linked");
            assert_eq!(result["citations"].as_array().unwrap().len(), 1);
            assert_eq!(result["citations"][0]["targets"], json!(["r1"]));
        }
    }

    #[test]
    fn a_formatted_crossref_citation_does_not_replace_a_preprint() {
        let xml=br#"<article><back><ref-list><ref id="r1"><mixed-citation><article-title>Long article title on a specific subject</article-title>arXiv preprint<year>2021</year></mixed-citation></ref></ref-list></back></article>"#;
        let work = json!({"DOI":"10.1000/main","reference":[{"title":"Long article title on a specific subject","year":"2021","DOI":"10.1234/later"}]});
        let data = build(&record(), Some((Kind::Xml, xml)), Some(&work)).unwrap();
        assert!(data["references"][0]["doi"].is_null());
        let repeated="<ref><article-title>Long article title on a specific subject</article-title><year>2021</year></ref>";
        let refs =
            format!("<article><back><ref-list>{repeated}{repeated}</ref-list></back></article>");
        let data = build(&record(), Some((Kind::Xml, refs.as_bytes())), Some(&work)).unwrap();
        assert!(data["references"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["doi"].is_null()));
    }

    #[test]
    fn metadata_only_crossref_is_labeled() {
        let crossref = json!({"DOI":"10.1000/main","reference":[{"key":"x1","unstructured":"A cited work (2019).","DOI":"10.1000/cited"}]});
        let output = build(&record(), Some((Kind::Pdf, b"not parsed")), Some(&crossref)).unwrap();
        assert_eq!(output["bibliography_source"], "crossref_metadata");
        assert_eq!(output["references"][0]["source"], "crossref");
    }

    #[test]
    fn missing_ids_are_stable_and_unresolved_links_are_visible() {
        let xml = br#"<article><body><p><xref rid="missing">1</xref></p></body><back><ref-list><ref><mixed-citation>No id</mixed-citation></ref></ref-list></back></article>"#;
        let output = build(&record(), Some((Kind::Xml, xml)), None).unwrap();
        assert_eq!(output["references"][0]["id"], "ref-1");
        assert_eq!(output["citations"][0]["unresolved"][0], "missing");
        assert_eq!(output["citations"][0]["explicit"], json!([]));
        assert_eq!(output["citations"][0]["targets"], json!([]));
    }
}
