use crate::{Candidate, Document, Kind, Record};
use roxmltree::{Document as XmlDocument, Node};
use std::fmt::Write as _;
use url::Url;

const MAX_XML: usize = 16 * 1024 * 1024;
const MAX_NODES: usize = 300_000;
const MAX_DEPTH: usize = 48;
const MAX_INLINE_DEPTH: usize = 32;
const XLINK: &str = "http://www.w3.org/1999/xlink";

pub(super) fn read_xml(bytes: &[u8]) -> Result<XmlDocument<'_>, String> {
    if bytes.is_empty() || bytes.len() > MAX_XML {
        return Err("XML is empty or too large".into());
    }
    let source = std::str::from_utf8(bytes).map_err(|_| "XML is not UTF-8")?;
    // JATS and PubMed declare external DTDs. roxmltree never loads them.
    // Reject internal entity declarations instead of expanding article input.
    if source.contains("<!ENTITY") {
        return Err("XML entity declarations are not supported".into());
    }
    XmlDocument::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_NODES as u32,
        },
    )
    .map_err(|_| "Invalid or oversized article XML".into())
}

pub(crate) fn parse(bytes: &[u8], record: &Record, base: &str) -> Result<Document, String> {
    let lower = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]).to_ascii_lowercase();
    for marker in [
        "does not allow downloading of the full text",
        "full text is not available for this article",
        "access denied",
        "purchase pdf",
        "enable javascript and cookies",
    ] {
        if lower.contains(marker) {
            return Err("full-text denial or access stub".into());
        }
    }

    let xml = read_xml(bytes)?;
    let mut root = xml.root_element();
    // EFetch wraps even a single result. Never pick an arbitrary article
    // from a multi-record response or a nested citation.
    if matches!(local(root), "pmc-articleset" | "article-set") {
        let mut articles = root.children().filter(|n| n.has_tag_name("article"));
        root = articles.next().ok_or("No article in EFetch result")?;
        if articles.next().is_some() {
            return Err("Multiple articles in EFetch result".into());
        }
    }
    if local(root) == "full-text-retrieval-response"
        || root
            .tag_name()
            .namespace()
            .is_some_and(|ns| ns.contains("elsevier.com/"))
    {
        return crate::elsevier::parse(root, record, base);
    }
    let tei = local(root) == "TEI";
    if !(tei || local(root) == "article")
        || root
            .tag_name()
            .namespace()
            .is_some_and(|namespace| namespace.to_ascii_lowercase().contains("html"))
    {
        return Err("XML is not a JATS or TEI article".into());
    }
    validate_tree(root)?;

    let own = identifiers(root);
    if let Some(expected) = record.doi.as_deref() {
        if own.dois.iter().any(|doi| !same_doi(doi, expected)) {
            return Err("XML declares a different article DOI".into());
        }
    }
    if let Some(expected) = record.pmid.as_deref() {
        if own.pmids.iter().any(|pmid| pmid != expected) {
            return Err("XML declares a different article PMID".into());
        }
    }
    if let Some(expected) = record.pmcid.as_deref() {
        if own.pmcids.iter().any(|pmcid| !same_pmcid(pmcid, expected)) {
            return Err("XML declares a different article PMCID".into());
        }
    }

    let (title, body) = if tei {
        let header = child(root, "teiHeader").and_then(|h| child(h, "fileDesc"));
        let title = header
            .and_then(|h| child(h, "titleStmt"))
            .and_then(|g| child(g, "title"));
        let body = child(root, "text").map(|text| child(text, "body").unwrap_or(text));
        (title, body)
    } else {
        let title = child(root, "front")
            .and_then(|front| child(front, "article-meta"))
            .and_then(|meta| child(meta, "title-group"))
            .and_then(|group| child(group, "article-title"));
        (title, child(root, "body"))
    };
    let title = title
        .map(text)
        .filter(|value| !value.is_empty() && value.len() <= 4096);
    let body = body.ok_or("XML has no full-text body")?;
    let chars = text(body).chars().count();
    // A structured report can be short. Do not accept an abstract, even
    // inside a <body>, as a substitute for the article.
    let has_cells =
        descendants(body).any(|n| matches!(local(n), "td" | "cell") && !text(n).is_empty());
    if root
        .attribute("article-type")
        .is_some_and(|kind| kind.to_ascii_lowercase().contains("abstract"))
        || chars < 150
        || (chars < 1200 && !has_cells)
    {
        return Err("XML contains an abstract-only or empty article".into());
    }

    let keep_relative = record.pmcid.is_some() || !own.pmcids.is_empty();
    let mut out = Document {
        title: title.clone(),
        ..Document::default()
    };
    let mut markdown = String::new();
    if let Some(title) = title.as_deref() {
        writeln!(markdown, "# {}\n", safe_text(title)).ok();
    }

    if let Some(meta) = child(root, "front").and_then(|front| child(front, "article-meta")) {
        if meta.children().any(|node| {
            node.has_tag_name("article-id")
                && node.attribute("pub-id-type") == Some("manuscript-id")
        }) {
            out.version = Some("authorManuscript".into());
        }
        out.license = child(meta, "permissions")
            .and_then(|p| child(p, "license"))
            .and_then(|license| {
                license
                    .attribute((XLINK, "href"))
                    .or_else(|| license.attribute("href"))
            })
            .filter(|url| {
                url.len() <= 1024 && (url.starts_with("https://") || url.starts_with("http://"))
            })
            .map(str::to_owned);
        emit_metadata(meta, &mut markdown, &mut out, base, keep_relative)?;
    }
    collect_data_links(body, &mut out, base, keep_relative);
    walk(body, 2, &mut markdown, &mut out, base, keep_relative, 0)?;
    if let Some(back) = child(root, "back") {
        collect_data_links(back, &mut out, base, keep_relative);
        let mut back_markdown = String::new();
        walk(
            back,
            2,
            &mut back_markdown,
            &mut out,
            base,
            keep_relative,
            0,
        )?;
        if !back_markdown.trim().is_empty() {
            writeln!(markdown, "\n## Back matter\n\n{}", back_markdown.trim()).ok();
        }
    }
    for floats in root.children().filter(|n| n.has_tag_name("floats-group")) {
        walk(floats, 2, &mut markdown, &mut out, base, keep_relative, 0)?;
    }
    out.markdown = markdown.trim().to_string();
    if out.markdown.len() < 120 {
        return Err("XML produced no article text".into());
    }
    Ok(out)
}

fn validate_tree<'a, 'input>(root: Node<'a, 'input>) -> Result<(), String> {
    let mut count = 0usize;
    for node in root.descendants() {
        count += 1;
        if count > MAX_NODES {
            return Err("XML has too many nodes".into());
        }
        if node.ancestors().count() > MAX_DEPTH + 2 {
            return Err("XML nesting is too deep".into());
        }
    }
    Ok(())
}

#[derive(Default)]
struct Ids {
    dois: Vec<String>,
    pmids: Vec<String>,
    pmcids: Vec<String>,
}

fn identifiers<'a, 'input>(article: Node<'a, 'input>) -> Ids {
    let mut ids = Ids::default();
    if let Some(header) = child(article, "teiHeader") {
        for node in descendants(header).filter(|n| local(*n) == "idno") {
            match node
                .attribute("type")
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "doi" => ids.dois.push(text(node)),
                "pmid" => ids.pmids.push(text(node)),
                "pmcid" => ids.pmcids.push(text(node)),
                _ => {}
            }
        }
        return ids;
    }
    let Some(meta) = child(article, "front").and_then(|front| child(front, "article-meta")) else {
        return ids;
    };
    for node in meta.children().filter(|node| node.is_element()) {
        if local(node) != "article-id" {
            continue;
        }
        let kind = node
            .attribute("pub-id-type")
            .unwrap_or("")
            .to_ascii_lowercase();
        let value = clean(&raw_text(node));
        if value.is_empty() {
            continue;
        }
        match kind.as_str() {
            "doi" => ids.dois.push(value),
            "pmid" | "pubmed" => ids.pmids.push(value),
            "pmcid" | "pmc" => ids.pmcids.push(value),
            _ => {}
        }
    }
    ids
}

fn same_doi(a: &str, b: &str) -> bool {
    fn norm(value: &str) -> String {
        value
            .trim()
            .trim_start_matches("https://doi.org/")
            .trim_start_matches("http://doi.org/")
            .trim_start_matches("doi:")
            .to_ascii_lowercase()
    }
    norm(a) == norm(b)
}

fn same_pmcid(a: &str, b: &str) -> bool {
    fn norm(value: &str) -> String {
        value
            .trim()
            .trim_start_matches("https://www.ncbi.nlm.nih.gov/pmc/articles/")
            .trim_start_matches("https://pmc.ncbi.nlm.nih.gov/articles/")
            .trim_start_matches("PMC")
            .split('.')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase()
    }
    norm(a) == norm(b)
}

fn emit_metadata<'a, 'input>(
    meta: Node<'a, 'input>,
    markdown: &mut String,
    doc: &mut Document,
    base: &str,
    keep_relative: bool,
) -> Result<(), String> {
    for node in meta.children().filter(|node| node.is_element()) {
        let tag = local(node);
        if matches!(tag, "abstract" | "trans-abstract") {
            let heading = child(node, "title")
                .map(text)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "Abstract".into());
            writeln!(markdown, "\n## {}\n", safe_text(&heading)).ok();
            walk(node, 3, markdown, doc, base, keep_relative, 0)?;
        }
    }
    Ok(())
}

fn walk<'a, 'input>(
    node: Node<'a, 'input>,
    level: usize,
    markdown: &mut String,
    doc: &mut Document,
    base: &str,
    keep_relative: bool,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("XML nesting is too deep".into());
    }
    for child_node in node.children().filter(|child| child.is_element()) {
        match local(child_node) {
            "ref-list" | "bibliography" | "listBibl" => {}
            "sec" | "div" => {
                if let Some(heading) = child(child_node, "title")
                    .or_else(|| child(child_node, "head"))
                    .map(text)
                    .filter(|s| !s.is_empty())
                {
                    writeln!(
                        markdown,
                        "\n{} {}\n",
                        "#".repeat(level.min(6)),
                        safe_text(&heading)
                    )
                    .ok();
                }
                walk(
                    child_node,
                    level.saturating_add(1),
                    markdown,
                    doc,
                    base,
                    keep_relative,
                    depth + 1,
                )?;
            }
            "p" => {
                let value = inline_skip(
                    child_node,
                    &[
                        "fig",
                        "figure",
                        "fig-group",
                        "table",
                        "table-wrap",
                        "table-wrap-group",
                        "list",
                        "supplementary-material",
                    ],
                );
                if !value.is_empty() {
                    writeln!(markdown, "{value}\n").ok();
                }
                if has_block_child(child_node) {
                    walk(
                        child_node,
                        level,
                        markdown,
                        doc,
                        base,
                        keep_relative,
                        depth + 1,
                    )?;
                }
            }
            "list" => emit_list(child_node, markdown, depth + 1)?,
            "table-wrap" | "table" => {
                emit_table(child_node, markdown, doc, depth + 1)?;
            }
            "table-wrap-group" => {
                for table_wrap in child_node
                    .children()
                    .filter(|child| local(*child) == "table-wrap")
                {
                    emit_table(table_wrap, markdown, doc, depth + 1)?;
                }
            }
            "figure" if child_node.attribute("type") == Some("table") => {
                emit_table(child_node, markdown, doc, depth + 1)?;
            }
            "fig" | "figure" => emit_figure(child_node, markdown, doc, base, keep_relative),
            "fig-group" => {
                for figure in child_node.children().filter(|child| local(*child) == "fig") {
                    emit_figure(figure, markdown, doc, base, keep_relative);
                }
            }
            "supplementary-material" => {
                emit_supplement(child_node, markdown, doc, base, keep_relative)
            }
            "fn-group" | "ack" | "app-group" | "notes" => {
                let heading = child(child_node, "title")
                    .map(text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| title_for(local(child_node)));
                writeln!(markdown, "\n## {}\n", safe_text(&heading)).ok();
                walk(
                    child_node,
                    level + 1,
                    markdown,
                    doc,
                    base,
                    keep_relative,
                    depth + 1,
                )?;
            }
            "fn" => {
                let value = inline_skip(child_node, &["label"]);
                if !value.is_empty() {
                    writeln!(markdown, "\n> **Footnote:** {}\n", value).ok();
                }
            }
            "media" | "graphic" => collect_link(child_node, doc, base, keep_relative, Kind::Figure),
            "title" | "label" => {}
            _ => {
                if has_block_child(child_node) {
                    walk(
                        child_node,
                        level,
                        markdown,
                        doc,
                        base,
                        keep_relative,
                        depth + 1,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn emit_list<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("XML nesting is too deep".into());
    }
    for item in node
        .children()
        .filter(|child| matches!(local(*child), "list-item" | "item"))
    {
        let label = child(item, "label")
            .map(text)
            .filter(|value| value.chars().any(char::is_alphanumeric));
        let value = inline_skip(item, &["label", "list", "list-item"]);
        let line = match (label, value.is_empty()) {
            (Some(label), false) => format!("{} {}", label, value),
            (Some(label), true) => label,
            (None, false) => value,
            (None, true) => String::new(),
        };
        if !line.is_empty() {
            writeln!(markdown, "- {}", line).ok();
        }
        for nested in item.children().filter(|child| local(*child) == "list") {
            emit_list(nested, markdown, depth + 1)?;
        }
    }
    markdown.push('\n');
    Ok(())
}

fn emit_table<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    doc: &mut Document,
    _depth: usize,
) -> Result<(), String> {
    let Some(table) = descendants(node).find(|child| local(*child) == "table") else {
        return Ok(());
    };
    if let Some(label) = child(node, "label").map(inline).filter(|s| !s.is_empty()) {
        write!(markdown, "\n**{label}** ").ok();
    } else if child(node, "caption")
        .or_else(|| child(node, "head"))
        .is_some()
    {
        markdown.push_str("\n**Table** ");
    }
    if let Some(caption) = child(node, "caption")
        .or_else(|| child(node, "head"))
        .map(inline)
        .filter(|s| !s.is_empty())
    {
        writeln!(markdown, "{caption}").ok();
    }
    markdown.push('\n');
    markdown.push_str("<table>\n");
    for row in descendants(table).filter(|child| matches!(local(*child), "tr" | "row")) {
        markdown.push_str("<tr>\n");
        for cell in row
            .children()
            .filter(|child| matches!(local(*child), "td" | "th" | "cell"))
        {
            let tag = if local(cell) == "th"
                || row.attribute("role") == Some("label")
                || cell.attribute("role") == Some("label")
            {
                "th"
            } else {
                "td"
            };
            write!(markdown, "<{tag}").ok();
            for attr in ["colspan", "rowspan"] {
                let tei_attr = if attr == "colspan" { "cols" } else { "rows" };
                if let Some(value) = cell
                    .attribute(attr)
                    .or_else(|| cell.attribute(tei_attr))
                    .filter(|value| {
                        value
                            .parse::<u16>()
                            .ok()
                            .is_some_and(|number| number > 0 && number <= 100)
                    })
                {
                    write!(markdown, " {attr}=\"{value}\"").ok();
                }
            }
            writeln!(markdown, ">{}</{tag}>", inline(cell)).ok();
        }
        markdown.push_str("</tr>\n");
    }
    markdown.push_str("</table>\n");
    let mut notes = Vec::new();
    for note in descendants(node).filter(|child| {
        matches!(
            local(*child),
            "table-wrap-foot" | "table-footnote" | "legend" | "fn"
        )
    }) {
        let value = inline_skip(note, &["label"]);
        if !value.is_empty() && !notes.iter().any(|seen| seen == &value) {
            notes.push(value);
        }
    }
    if !notes.is_empty() {
        markdown.push_str("\n*Table footnotes:*\n");
        for note in notes {
            writeln!(markdown, "- {}", note).ok();
        }
    }
    markdown.push('\n');
    doc.tables += 1;
    Ok(())
}

fn emit_figure<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    doc: &mut Document,
    base: &str,
    keep_relative: bool,
) {
    let label = child(node, "label").map(text).filter(|s| !s.is_empty());
    let caption = child(node, "caption")
        .or_else(|| child(node, "figDesc"))
        .map(inline)
        .filter(|s| !s.is_empty());
    let name = label.unwrap_or_else(|| "Figure".into());
    writeln!(
        markdown,
        "\n> **Figure:** {} *(figure image not included)*\n",
        safe_text(&name)
    )
    .ok();
    if let Some(caption) = caption {
        writeln!(markdown, "> {}\n", caption).ok();
    }
    doc.figures += 1;
    for media in descendants(node).filter(|child| matches!(local(*child), "graphic" | "media")) {
        collect_link(media, doc, base, keep_relative, Kind::Figure);
    }
}

fn emit_supplement<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    doc: &mut Document,
    base: &str,
    keep_relative: bool,
) {
    let label = child(node, "label")
        .map(text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Supplementary material".into());
    writeln!(markdown, "\n**{}**\n", safe_text(&label)).ok();
    collect_link(node, doc, base, keep_relative, Kind::Supplement);
    if let Some(caption) = child(node, "caption").map(inline).filter(|s| !s.is_empty()) {
        writeln!(markdown, "{}\n", caption).ok();
    }
    for link in
        descendants(node).filter(|child| matches!(local(*child), "media" | "graphic" | "ext-link"))
    {
        collect_link(link, doc, base, keep_relative, Kind::Supplement);
    }
}

fn collect_data_links<'a, 'input>(
    node: Node<'a, 'input>,
    doc: &mut Document,
    base: &str,
    keep_relative: bool,
) {
    for link in
        descendants(node).filter(|child| matches!(local(*child), "ext-link" | "uri" | "ref"))
    {
        if link.ancestors().any(|ancestor| {
            ancestor.is_element()
                && matches!(
                    local(ancestor),
                    "ref-list" | "listBibl" | "supplementary-material"
                )
        }) {
            continue;
        }
        let raw = link
            .attribute((XLINK, "href"))
            .or_else(|| link.attribute("href"))
            .or_else(|| link.attribute("target"))
            .unwrap_or("");
        if is_data_link(raw, &text(link)) || crate::datasets::direct_file(raw) {
            collect_link(link, doc, base, keep_relative, Kind::Dataset);
        }
    }
}

fn is_data_link(href: &str, label: &str) -> bool {
    let value = format!("{} {}", href, label).to_ascii_lowercase();
    [
        "10.5281/zenodo",
        "10.6084/m9.figshare",
        "10.5061/dryad",
        "10.7910/dvn",
        "10.17632/",
        "10.1594/pangaea",
        "10.15468/",
        "zenodo.org",
        "figshare.com",
        "datadryad.org",
        "osf.io",
        "dataverse",
        "geobon.org",
        "ncbi.nlm.nih.gov/geo",
        "ebi.ac.uk/arrayexpress",
        "biostudies",
        "dataset",
        "repository",
        "data availability",
        "software availability",
    ]
    .iter()
    .any(|marker| value.contains(marker))
        || (href.trim_start().starts_with("10.") && href.contains('/'))
}

fn collect_link<'a, 'input>(
    node: Node<'a, 'input>,
    doc: &mut Document,
    base: &str,
    keep_relative: bool,
    kind: Kind,
) {
    let Some(raw) = node
        .attribute((XLINK, "href"))
        .or_else(|| node.attribute("href"))
        .or_else(|| node.attribute("url"))
        .or_else(|| node.attribute("target"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return;
    };
    let Some(url) = resolve_href(raw, base, keep_relative) else {
        return;
    };
    if url.len() <= 4096
        && doc.links.len() < 256
        && !doc.links.iter().any(|candidate| candidate.url == url)
    {
        doc.links.push(Candidate::new(kind, "jats", url));
    }
}

fn resolve_href(raw: &str, base: &str, keep_relative: bool) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().starts_with("doi:") {
        return doi_url(&trimmed[4..]);
    }
    if trimmed.starts_with("10.") && trimmed.contains('/') {
        return doi_url(trimmed);
    }
    if let Ok(url) = Url::parse(trimmed) {
        return (url.scheme() == "https").then(|| url.to_string());
    }
    if keep_relative && is_relative_name(trimmed) {
        return Some(trimmed.to_string());
    }
    Url::parse(base)
        .ok()?
        .join(trimmed)
        .ok()
        .filter(|url| url.scheme() == "https")
        .map(|url| url.to_string())
}

fn doi_url(value: &str) -> Option<String> {
    let doi = value.trim();
    if doi.is_empty()
        || doi.len() > 512
        || doi
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    let url = Url::parse(&format!("https://doi.org/{doi}")).ok()?;
    (url.scheme() == "https").then(|| url.to_string())
}

fn is_relative_name(value: &str) -> bool {
    !value.starts_with('/')
        && !value.starts_with('#')
        && !value.contains(':')
        && !value.contains('\\')
        && value.len() <= 512
}

fn inline<'a, 'input>(node: Node<'a, 'input>) -> String {
    inline_skip(node, &[])
}

fn inline_skip<'a, 'input>(node: Node<'a, 'input>, skip: &[&str]) -> String {
    let mut output = String::new();
    render_inline(node, skip, &mut output, 0);
    clean(&output)
}

fn render_inline<'a, 'input>(
    node: Node<'a, 'input>,
    skip: &[&str],
    output: &mut String,
    depth: usize,
) {
    if depth > MAX_INLINE_DEPTH {
        output.push_str(&safe_text(&raw_text(node)));
        return;
    }
    for child_node in node.children() {
        if child_node.is_text() {
            if let Some(value) = child_node.text() {
                output.push_str(&safe_text(value));
            }
            continue;
        }
        if !child_node.is_element() {
            continue;
        }
        let tag = local(child_node);
        if skip.contains(&tag) {
            continue;
        }
        let mut inner = String::new();
        render_inline(child_node, skip, &mut inner, depth + 1);
        let inner = clean(&inner);
        match tag {
            "italic" | "em" => {
                if !inner.is_empty() {
                    write!(output, "*{inner}*").ok();
                }
            }
            "bold" | "strong" => {
                if !inner.is_empty() {
                    write!(output, "**{inner}**").ok();
                }
            }
            "sup" => {
                if !inner.is_empty() {
                    write!(output, "^{inner}^").ok();
                }
            }
            "sub" => {
                if !inner.is_empty() {
                    write!(output, "~{inner}~").ok();
                }
            }
            "break" => output.push(' '),
            "ext-link" | "uri" | "ref" => {
                let href = child_node
                    .attribute((XLINK, "href"))
                    .or_else(|| child_node.attribute("href"))
                    .or_else(|| child_node.attribute("target"));
                if let Some(href) = href.and_then(markdown_url) {
                    if inner.is_empty() {
                        write!(output, "<{href}>").ok();
                    } else {
                        write!(output, "[{inner}](<{href}>)").ok();
                    }
                } else {
                    output.push_str(&inner);
                }
            }
            "tex-math" | "mml:math" | "math" => {
                if !inner.is_empty() {
                    write!(output, "${inner}$").ok();
                }
            }
            _ => output.push_str(&inner),
        }
    }
}

fn markdown_url(value: &str) -> Option<String> {
    let value = value.trim();
    let value = if value.to_ascii_lowercase().starts_with("doi:") {
        return doi_url(&value[4..]);
    } else if value.starts_with("10.") && value.contains('/') {
        return doi_url(value);
    } else {
        value.to_string()
    };
    let url = Url::parse(&value).ok()?;
    (url.scheme() == "https").then(|| url.to_string())
}

fn clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn safe_text(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\\' | '*' | '_' | '`' | '[' | ']' | '~' => {
                output.push('\\');
                output.push(character);
            }
            _ => output.push(character),
        }
    }
    output
}

fn raw_text<'a, 'input>(node: Node<'a, 'input>) -> String {
    node.descendants()
        .filter(|child| child.is_text())
        .filter_map(|child| child.text())
        .collect::<Vec<_>>()
        .join(" ")
}

fn text<'a, 'input>(node: Node<'a, 'input>) -> String {
    clean(&raw_text(node))
}

fn local<'a, 'input>(node: Node<'a, 'input>) -> &'input str {
    node.tag_name().name().rsplit(':').next().unwrap_or("")
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && local(*child) == name)
}

fn descendants<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.descendants().filter(|child| child.is_element())
}

fn has_block_child<'a, 'input>(node: Node<'a, 'input>) -> bool {
    node.children().any(|child| {
        child.is_element()
            && matches!(
                local(child),
                "sec"
                    | "div"
                    | "p"
                    | "table"
                    | "table-wrap"
                    | "table-wrap-group"
                    | "fig"
                    | "fig-group"
                    | "figure"
                    | "list"
                    | "supplementary-material"
            )
    })
}

fn title_for(tag: &str) -> String {
    match tag {
        "ack" => "Acknowledgments",
        "fn-group" => "Notes",
        "app-group" => "Appendices",
        _ => "Notes",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> Record {
        Record {
            doi: Some("10.1234/test".into()),
            pmcid: Some("PMC1817752".into()),
            ..Record::default()
        }
    }

    #[test]
    fn parses_real_style_doctype_nested_prose_tables_figures_and_links() {
        let xml = br#"<?xml version="1.0"?>
<!DOCTYPE article PUBLIC "-//NLM//DTD JATS (Z39.96)//EN" "JATS-archivearticle1-4.dtd">
<article xmlns:xlink="http://www.w3.org/1999/xlink" article-type="research-article"><front><article-meta>
<article-id pub-id-type="pmcid">PMC1817752</article-id><article-id pub-id-type="doi">10.1234/test</article-id>
<title-group><article-title>Sharing <italic>useful</italic> data</article-title></title-group>
<abstract><sec><title>Background</title><p>One sentence with <bold>nested <italic>emphasis</italic></bold>, a number <sup>2</sup>, and more prose after <italic>the nested element</italic>.</p></sec></abstract>
</article-meta></front><body><sec><title>Results</title>
<p>Data are available in <ext-link ext-link-type="uri" xlink:href="https://doi.org/10.5281/zenodo.123">the repository</ext-link>. More than one sentence follows.</p>
<table-wrap><label>Table 1</label><caption><p>Nested <italic>caption</italic>.</p></caption><table><tr><th colspan="2">Group</th></tr><tr><td>A</td><td>1</td></tr></table><table-wrap-foot><fn><p>Values are means. <bold>Footnote text</bold>.</p></fn></table-wrap-foot></table-wrap>
<fig id="f1"><label>Figure 1</label><caption><p>Plot <italic>caption</italic>.</p></caption><graphic xmlns:xlink="http://www.w3.org/1999/xlink" xlink:href="plot.png"/></fig>
<supplementary-material xlink:href="si.xlsx"><label>Data S1</label><caption><p>Supplement.</p></caption></supplementary-material>
<list><list-item><label>1</label><p>First entry with <bold>numbers 12</bold>.</p></list-item><list-item><p>Second entry.</p></list-item></list>
</sec></body><back><ref-list><ref><article-id pub-id-type="doi">10.9999/cited</article-id></ref></ref-list></back></article>"#;
        let document = parse(
            xml,
            &record(),
            "https://eutils.ncbi.nlm.nih.gov/efetch.fcgi",
        )
        .unwrap();
        assert!(document.markdown.contains(r"nested *emphasis*"));
        assert!(document.markdown.contains("more prose after"));
        assert!(document.markdown.contains("Footnote text"));
        assert!(document.markdown.contains("Plot *caption*"));
        assert!(document.markdown.contains("First entry with"));
        assert!(!document.markdown.contains("10.9999/cited"));
        assert_eq!(document.tables, 1);
        assert_eq!(document.figures, 1);
        assert_eq!(
            document
                .links
                .iter()
                .map(|link| link.url.as_str())
                .collect::<Vec<_>>(),
            vec!["https://doi.org/10.5281/zenodo.123", "plot.png", "si.xlsx",]
        );
    }

    #[test]
    fn rejects_wrong_identity_html_and_internal_dtd() {
        let xml = br#"<!DOCTYPE article><article><front><article-meta><article-id pub-id-type="pmcid">PMC2</article-id></article-meta></front><body><p>Long enough body text.</p></body></article>"#;
        assert!(parse(xml, &record(), "").is_err());
        assert!(parse(
            b"<!DOCTYPE html><html><body>no</body></html>",
            &Record::default(),
            ""
        )
        .is_err());
        assert!(parse(
            br#"<!DOCTYPE article [<!ENTITY x "bad">]><article><body><p>x</p></body></article>"#,
            &Record::default(),
            ""
        )
        .is_err());
    }

    #[test]
    fn efetch_wraps_one_manuscript_and_places_figures_outside_body() {
        let article = format!("<article><front><article-meta><article-id pub-id-type='manuscript-id'>MS1</article-id></article-meta></front><body><p>{}</p></body><floats-group><fig><label>Figure 1</label><caption>Test caption</caption></fig></floats-group></article>", "Study results. ".repeat(90));
        let xml = format!("<pmc-articleset>{article}</pmc-articleset>");
        let doc = parse(xml.as_bytes(), &Record::default(), "").unwrap();
        assert_eq!(doc.version.as_deref(), Some("authorManuscript"));
        assert_eq!(doc.figures, 1);
        assert!(doc.markdown.contains("Test caption"));
        let ambiguous = format!("<pmc-articleset>{article}{article}</pmc-articleset>");
        assert!(parse(ambiguous.as_bytes(), &Record::default(), "").is_err());
    }

    #[test]
    fn tei_body_ids_table_spans_and_graphics() {
        let xml = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
            <titleStmt><title>Results for two routes</title></titleStmt>
            <publicationStmt><idno type="DOI">10.1234/test</idno></publicationStmt>
            </fileDesc></teiHeader><text><body><div><head>Methods</head>
            <p>We compared the number of journeys on the two routes. Travel times include scheduled stops and time in traffic. We recorded the results in minutes.</p>
            <table><row role="label"><cell cols="2">Time</cell></row><row><cell>A</cell><cell>12</cell></row></table>
            <figure><graphic url="https://example.org/map.png"/><figDesc>Route map</figDesc></figure>
            </div></body></text></TEI>"#;
        let doc = parse(xml.as_bytes(), &record(), "").unwrap();
        assert_eq!((doc.tables, doc.figures), (1, 1));
        assert!(doc.markdown.contains("## Methods"));
        assert!(doc.markdown.contains(r#"<th colspan="2">Time</th>"#));
        assert_eq!(doc.links[0].url, "https://example.org/map.png");
        let wrong = xml.replace("10.1234/test", "10.1234/wrong");
        assert!(parse(wrong.as_bytes(), &record(), "").is_err());
    }

    #[test]
    fn rejects_denial_and_missing_body() {
        assert!(parse(
            b"<!-- publisher does not allow downloading of the full text -->",
            &Record::default(),
            "",
        )
        .is_err());
        assert!(parse(
            br#"<article><front><article-meta><article-title>x</article-title></article-meta></front></article>"#,
            &Record::default(),
            "",
        )
        .is_err());
    }
}
