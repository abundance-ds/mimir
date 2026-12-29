use dom_query::Document as HtmlDocument;
use serde_json::Value;
use url::Url;

use super::{Candidate, Kind, Record};
use crate::http::Session;

const EPMC: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest";
const IDCONV: &str = "https://pmc.ncbi.nlm.nih.gov/tools/idconv/api/v1/articles/";
const NCBI_EFETCH: &str = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi";
const PUBMED: &str = "https://pubmed.ncbi.nlm.nih.gov";
const MAX_CANDIDATES: usize = 128;
const MAX_PUBMED_XML: usize = 4 * 1024 * 1024;
const MAX_PUBMED_HTML: usize = 2 * 1024 * 1024;
const MAX_URL: usize = 4096;
const MAX_TITLE: usize = 4096;
const MAX_METADATA: usize = 1024;

/// Parse one supported scholarly identifier. This does not guess identifiers
/// from prose or accept a list of identifiers.
pub fn parse_identifier(input: &str) -> Result<Record, String> {
    let input = input.trim();
    if input.is_empty() || input.contains(',') || input.chars().any(char::is_control) {
        return Err("identifier must be one non-empty token".into());
    }

    let (value, explicit_prefix) = strip_prefix(input);
    if value.is_empty() || value.chars().any(char::is_whitespace) {
        return Err("identifier must be one non-empty token".into());
    }

    if let Some(prefix) = explicit_prefix {
        return match prefix {
            Prefix::Doi => doi_record(value),
            Prefix::Pmid => numeric_record(value),
            Prefix::Pmcid => pmcid_record(value),
        };
    }

    if value
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
    {
        return parse_doi_url(value);
    }
    if value.contains("://") {
        return Err("only an https://doi.org/<doi> URL is accepted".into());
    }

    let lower = value.to_ascii_lowercase();
    if lower.starts_with("pmid:") || lower.starts_with("pmcid:") || lower.starts_with("doi:") {
        return Err("malformed identifier prefix".into());
    }
    if value.chars().all(|c| c.is_ascii_digit()) {
        return numeric_record(value);
    }
    if lower.starts_with("pmc") {
        return pmcid_record(value);
    }
    if lower.starts_with("10.") {
        return doi_record(value);
    }
    Err("unsupported identifier".into())
}

#[derive(Clone, Copy)]
enum Prefix {
    Doi,
    Pmid,
    Pmcid,
}

fn strip_prefix(input: &str) -> (&str, Option<Prefix>) {
    let Some(colon) = input.find(':') else {
        return (input, None);
    };
    let prefix = input[..colon].trim();
    let prefix = match prefix.to_ascii_lowercase().as_str() {
        "doi" => Some(Prefix::Doi),
        "pmid" => Some(Prefix::Pmid),
        "pmcid" => Some(Prefix::Pmcid),
        _ => None,
    };
    if prefix.is_some() {
        (input[colon + 1..].trim(), prefix)
    } else {
        (input, None)
    }
}

fn parse_doi_url(value: &str) -> Result<Record, String> {
    // Do not normalize the path via Url first: dot components are not
    // valid identifiers and URL normalization would silently remove them.
    const PREFIX: &str = "https://doi.org/";
    let (base, raw_path) = value
        .split_at_checked(PREFIX.len())
        .ok_or("Invalid DOI URL")?;
    if !base.eq_ignore_ascii_case(PREFIX) {
        return Err("only an https://doi.org/<doi> URL is accepted".into());
    }
    doi_record(raw_path)
}

fn numeric_record(value: &str) -> Result<Record, String> {
    if value.is_empty()
        || value.len() > 16
        || !value.chars().all(|c| c.is_ascii_digit())
        || value.parse::<u64>().ok().is_none_or(|id| id == 0)
    {
        return Err("PMID must be a positive number".into());
    }
    Ok(Record {
        pmid: Some(value.to_string()),
        ..Record::default()
    })
}

fn pmcid_record(value: &str) -> Result<Record, String> {
    let normalized = value.to_ascii_uppercase();
    if !normalized.starts_with("PMC")
        || normalized.len() < 4
        || normalized.len() > 16
        || !normalized[3..].chars().all(|c| c.is_ascii_digit())
        || normalized[3..].parse::<u64>().ok().is_none_or(|id| id == 0)
    {
        return Err("PMCID must have the form PMC followed by a positive number".into());
    }
    Ok(Record {
        pmcid: Some(normalized),
        ..Record::default()
    })
}

fn doi_record(value: &str) -> Result<Record, String> {
    let (prefix, suffix) = value.split_once('/').ok_or("malformed DOI")?;
    let digits = prefix.strip_prefix("10.").ok_or("malformed DOI")?;
    if !(4..=9).contains(&digits.len())
        || !digits.chars().all(|c| c.is_ascii_digit())
        || suffix.is_empty()
        || value.len() > 1024
        || value.contains('%')
        || value.contains('\\')
        || value.chars().any(|c| {
            c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '"' | '?' | '#')
        })
        || suffix
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("malformed DOI".into());
    }
    Ok(Record {
        doi: Some(value.to_ascii_lowercase()),
        ..Record::default()
    })
}

pub(crate) async fn resolve(
    http: &mut Session,
    record: &mut Record,
) -> (Vec<Candidate>, Option<Value>) {
    let mut crossref = None;
    let mut candidates = Vec::new();

    let epmc_url = if let Some(pmcid) = record.pmcid.as_deref() {
        format!(
            "{EPMC}/search?query=PMCID:{}&format=json&resultType=core",
            crate::encode(pmcid)
        )
    } else if let Some(pmid) = record.pmid.as_deref() {
        format!(
            "{EPMC}/search?query=EXT_ID:{}%20AND%20SRC:MED&format=json&resultType=core",
            crate::encode(pmid)
        )
    } else if let Some(doi) = record.doi.as_deref() {
        format!(
            "{EPMC}/search?query=DOI:%22{}%22&format=json&resultType=core",
            crate::encode(doi)
        )
    } else {
        String::new()
    };

    if let Ok(payload) = http.json("europe-pmc", &epmc_url).await {
        if let Some(item) = first_epmc_result(&payload, record) {
            merge_epmc(record, item);
            add_epmc_links(&mut candidates, item);
        }
    }

    if record.pmcid.is_none() {
        let (kind, id) = match (&record.doi, &record.pmid) {
            (Some(doi), _) => ("doi", doi.as_str()),
            (_, Some(pmid)) => ("pmid", pmid.as_str()),
            _ => ("", ""),
        };
        if !id.is_empty() {
            let url = format!(
                "{IDCONV}?ids={}&format=json&idtype={kind}",
                crate::encode(id)
            );
            if let Ok(payload) = http.json("ncbi-idconv", &url).await {
                if let Some(item) = payload
                    .get("records")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .find(|item| same_idconv_record(item, record))
                {
                    merge_idconv(record, item);
                }
            }
        }
    }

    // Do not request a second abstract or publisher page when both
    // bibliographic identity and the PMC article are already known.
    if record.pmcid.is_none() || record.doi.is_none() {
        if let Some(pmid) = record.pmid.clone() {
            resolve_pubmed(http, record, &pmid, &mut candidates).await;
        }
    }

    if let Some(pmcid) = record.pmcid.as_deref() {
        let numeric = pmcid.trim_start_matches("PMC");
        add_candidate(
            &mut candidates,
            Candidate::new(
                Kind::Xml,
                "ncbi-efetch",
                format!(
                    "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi?db=pmc&id={numeric}&retmode=xml"
                ),
            ),
        );
        add_candidate(
            &mut candidates,
            Candidate::new(
                Kind::Xml,
                "europe-pmc",
                format!("{EPMC}/{pmcid}/fullTextXML"),
            ),
        );
        add_candidate(
            &mut candidates,
            Candidate::new(
                Kind::Html,
                "pmc-html",
                format!("https://pmc.ncbi.nlm.nih.gov/articles/{pmcid}/"),
            ),
        );
        add_candidate(
            &mut candidates,
            Candidate::new(
                Kind::Pdf,
                "europe-pmc",
                format!("https://europepmc.org/articles/{pmcid}?pdf=render"),
            ),
        );
    }

    if let Some(doi) = record.doi.clone() {
        if let Ok(mut payload) = http
            .json(
                "crossref",
                &format!("https://api.crossref.org/works/{}", crate::encode(&doi)),
            )
            .await
        {
            if let Some(work) = payload.get("message").filter(|v| matches_doi(v, &doi)) {
                merge_crossref(record, work);
                add_crossref_links(&mut candidates, work);
                if doi.starts_with("10.1016/") {
                    candidates.extend(crate::locations::elsevier(work));
                }
                crossref = Some(payload["message"].take());
            }
        }
        if let Ok(payload) = http
            .json(
                "openalex",
                &format!(
                    "https://api.openalex.org/works/https://doi.org/{}",
                    crate::encode(&doi)
                ),
            )
            .await
        {
            if matches_doi(&payload, &doi) {
                merge_openalex(record, &payload);
                add_openalex_links(&mut candidates, &payload);
            }
        }
        if is_datacite_doi(&doi) {
            if let Ok(payload) = http
                .json(
                    "datacite",
                    &format!("https://api.datacite.org/dois/{}", crate::encode(&doi)),
                )
                .await
            {
                if matches_doi(payload.get("data").unwrap_or(&Value::Null), &doi) {
                    merge_datacite(record, payload.get("data").unwrap_or(&Value::Null));
                    add_datacite_links(
                        &mut candidates,
                        payload.get("data").unwrap_or(&Value::Null),
                    );
                }
            }
        }
        // The resolver is often the only way to discover a publisher's
        // full-text page or its declared XML, PDF and supplement links.
        add_candidate(
            &mut candidates,
            Candidate::new(Kind::Html, "doi", format!("https://doi.org/{doi}")),
        );
    }
    (order_candidates(candidates), crossref)
}

pub(crate) async fn more(http: &mut Session, record: &Record) -> Vec<Candidate> {
    let mut out = crate::locations::unpaywall(http, record).await;
    let Some(doi) = record.doi.as_deref() else {
        return out;
    };

    if let Ok(payload) = http
        .json(
            "semantic-scholar",
            &format!(
                "https://api.semanticscholar.org/graph/v1/paper/DOI:{}?fields=externalIds,openAccessPdf,title",
                crate::encode(doi)
            ),
        )
        .await
    {
        if matches_doi(&payload, doi)
            || payload
                .pointer("/externalIds/DOI")
                .and_then(Value::as_str)
                .is_some_and(|value| matches_doi_string(value, doi))
        {
            if let Some(id)=payload.pointer("/externalIds/ArXiv").and_then(Value::as_str).filter(|s|crate::arxiv::valid_id(s)) {
                add_candidate(&mut out,Candidate::new(Kind::Pdf,"semantic-scholar",format!("https://arxiv.org/pdf/{id}")));
            }
            if let Some(url) = payload.pointer("/openAccessPdf/url").and_then(Value::as_str) {
                add_candidate(&mut out, Candidate::new(Kind::Pdf, "semantic-scholar", url));
            }
        }
    }

    if let Ok(payload) = http
        .json(
            "doaj",
            &format!(
                "https://doaj.org/api/search/articles/doi:{}",
                crate::encode(doi)
            ),
        )
        .await
    {
        if let Some(item) = payload
            .pointer("/results/0/bibjson")
            .or_else(|| payload.pointer("/results/0"))
        {
            if item_doi(item).is_some_and(|value| matches_doi_string(value, doi)) {
                for link in item
                    .pointer("/link")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let Some(url) = link.get("url").and_then(Value::as_str) else {
                        continue;
                    };
                    let link_type = link.get("type").and_then(Value::as_str).unwrap_or_default();
                    if link_type.to_ascii_lowercase().contains("fulltext")
                        || link_type.to_ascii_lowercase().contains("pdf")
                        || url.to_ascii_lowercase().contains(".pdf")
                    {
                        add_candidate(&mut out, Candidate::new(kind_for_url(url), "doaj", url));
                    }
                }
            }
        }
    }
    order_candidates(out)
}

async fn resolve_pubmed(
    http: &mut Session,
    record: &mut Record,
    pmid: &str,
    candidates: &mut Vec<Candidate>,
) {
    let efetch_url = format!(
        "{NCBI_EFETCH}?db=pubmed&id={}&retmode=xml",
        crate::encode(pmid)
    );
    if let Ok(response) = http
        .get(
            "ncbi-pubmed",
            &efetch_url,
            "application/xml,text/xml;q=0.9,*/*;q=0.1",
            MAX_PUBMED_XML,
        )
        .await
    {
        if let Some(identity) = pubmed_identity(&response.bytes, pmid) {
            let doi_matches = record.doi.as_deref().is_none_or(|doi| {
                identity.dois.iter().any(|candidate| candidate == doi) || identity.dois.is_empty()
            });
            if doi_matches {
                merge_pubmed(record, identity);
            }
        }
    }

    let page_url = format!("{PUBMED}/{pmid}/");
    if let Ok(response) = http
        .get(
            "pubmed",
            &page_url,
            "text/html,application/xhtml+xml",
            MAX_PUBMED_HTML,
        )
        .await
    {
        add_pubmed_links(candidates, &response.bytes, &page_url, record, pmid);
    }
}

#[derive(Default)]
struct PubmedIdentity {
    dois: Vec<String>,
    pmcids: Vec<String>,
    title: Option<String>,
    year: Option<String>,
}

fn pubmed_identity(bytes: &[u8], requested_pmid: &str) -> Option<PubmedIdentity> {
    if bytes.is_empty() || bytes.len() > MAX_PUBMED_XML {
        return None;
    }
    let doc = crate::jats::read_xml(bytes).ok()?;
    // A reference can also have a PMID and an ArticleIdList. Only accept
    // direct children in the record whose primary PMID matches the request.
    let (article, citation) = doc
        .root_element()
        .children()
        .filter(|n| matches!(n.tag_name().name(), "PubmedArticle" | "PubmedBookArticle"))
        .find_map(|article| {
            let citation = article
                .children()
                .find(|n| matches!(n.tag_name().name(), "MedlineCitation" | "BookDocument"))?;
            citation
                .children()
                .any(|n| n.has_tag_name("PMID") && n.text().map(str::trim) == Some(requested_pmid))
                .then_some((article, citation))
        })?;
    let mut identity = PubmedIdentity::default();
    let ids = article
        .children()
        .filter(|n| matches!(n.tag_name().name(), "PubmedData" | "PubmedBookData"))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name("ArticleIdList"))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name("ArticleId"));
    for id in ids {
        let Some(value) = id.text().map(str::trim) else {
            continue;
        };
        match id
            .attribute("IdType")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "doi" => {
                if let Some(doi) = canonical_doi(value) {
                    push_unique(&mut identity.dois, doi);
                }
            }
            "pmc" | "pmcid" => {
                if let Some(pmcid) = pmcid_record(value).ok().and_then(|r| r.pmcid) {
                    push_unique(&mut identity.pmcids, pmcid);
                }
            }
            _ => (),
        }
    }
    let body = citation
        .children()
        .find(|n| n.has_tag_name("Article"))
        .unwrap_or(citation);
    for id in body.children().filter(|n| {
        n.has_tag_name("ELocationID")
            && n.attribute("EIdType")
                .is_some_and(|s| s.eq_ignore_ascii_case("doi"))
            && !n
                .attribute("ValidYN")
                .is_some_and(|s| s.eq_ignore_ascii_case("N"))
    }) {
        if let Some(doi) = id.text().and_then(canonical_doi) {
            push_unique(&mut identity.dois, doi);
        }
    }
    if let Some(title) = body.children().find(|n| n.has_tag_name("ArticleTitle")) {
        let title = title
            .descendants()
            .filter(|n| n.is_text())
            .filter_map(|n| n.text())
            .collect::<String>();
        identity.title = bounded_text(&title, MAX_TITLE);
    }
    identity.year = body
        .descendants()
        .find(|n| n.has_tag_name("Year"))
        .and_then(|n| n.text())
        .and_then(|s| bounded_text(s, MAX_METADATA));
    Some(identity)
}

fn merge_pubmed(record: &mut Record, identity: PubmedIdentity) {
    if let [doi] = identity.dois.as_slice() {
        record.doi.get_or_insert_with(|| doi.clone());
    }
    if let [pmcid] = identity.pmcids.as_slice() {
        record.pmcid.get_or_insert_with(|| pmcid.clone());
    }
    if record.title.is_none() {
        record.title = identity.title;
    }
    if record.year.is_none() {
        record.year = identity.year;
    }
}

fn add_pubmed_links(
    out: &mut Vec<Candidate>,
    bytes: &[u8],
    base: &str,
    record: &mut Record,
    requested_pmid: &str,
) {
    if bytes.is_empty() || bytes.len() > MAX_PUBMED_HTML {
        return;
    }
    let source = String::from_utf8_lossy(bytes);
    let dom = HtmlDocument::from(source.as_ref());
    let mut page_pmid = None;
    let mut page_doi = None;
    let mut pdf_urls = Vec::new();
    for node in dom.select("meta").nodes() {
        let Some(name) = node.attr("name").or_else(|| node.attr("property")) else {
            continue;
        };
        let Some(content) = node.attr("content") else {
            continue;
        };
        match name.to_string().to_ascii_lowercase().as_str() {
            "citation_pmid" => page_pmid = Some(content.to_string()),
            "citation_doi" => page_doi = canonical_doi(content.as_ref()),
            "citation_pdf_url" => pdf_urls.extend(join_public_url(base, &content)),
            _ => {}
        }
    }
    if page_pmid.as_deref() != Some(requested_pmid)
        || page_doi.as_deref().is_some_and(|doi| {
            record
                .doi
                .as_deref()
                .is_some_and(|expected| doi != expected)
        })
    {
        return;
    }
    if record.doi.is_none() {
        record.doi = page_doi;
    }
    for url in pdf_urls {
        let mut candidate = Candidate::new(Kind::Pdf, "pubmed", url);
        candidate.label = Some("PubMed full text".into());
        add_candidate(out, candidate);
    }
    for node in dom.select("a").nodes() {
        let Some(raw) = node.attr("href") else {
            continue;
        };
        let Some(url) = join_public_url(base, raw.as_ref()) else {
            continue;
        };
        let context = pubmed_node_context(node);
        if context.contains("reference") || context.contains("citation") {
            continue;
        }
        if is_escholarship_item(&url) {
            add_escholarship_candidates(out, &url);
        } else if pubmed_outbound_url(&url, &context) {
            let mut candidate = Candidate::new(kind_for_url(&url), "pubmed-outbound", url);
            candidate.label = Some("PubMed outbound link".into());
            add_candidate(out, candidate);
        }
    }
}

fn join_public_url(base: &str, raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim())
        .ok()
        .or_else(|| Url::parse(base).ok()?.join(raw.trim()).ok())?;
    public_input(url.as_str()).map(Into::into)
}

fn pubmed_node_context(node: &dom_query::NodeRef<'_>) -> String {
    let mut context = node.text().to_string().to_ascii_lowercase();
    for key in ["id", "class", "aria-label", "title", "rel"] {
        if let Some(value) = node.attr(key) {
            context.push(' ');
            context.push_str(&value.to_string().to_ascii_lowercase());
        }
    }
    for ancestor in node.ancestors(Some(6)) {
        for key in ["id", "class"] {
            if let Some(value) = ancestor.attr(key) {
                context.push(' ');
                context.push_str(&value.to_string().to_ascii_lowercase());
            }
        }
    }
    context
}

fn is_escholarship_item(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    parsed
        .domain()
        .is_some_and(|host| host.eq_ignore_ascii_case("escholarship.org"))
        && parsed.path().starts_with("/uc/item/")
        && parsed.path().strip_prefix("/uc/item/").is_some_and(|id| {
            !id.is_empty() && id.chars().all(|value| value.is_ascii_alphanumeric())
        })
}

fn add_escholarship_candidates(out: &mut Vec<Candidate>, item_url: &str) {
    let Ok(parsed) = Url::parse(item_url) else {
        return;
    };
    let Some(item_id) = parsed.path().strip_prefix("/uc/item/") else {
        return;
    };
    add_candidate(out, Candidate::new(Kind::Html, "escholarship", item_url));
    add_candidate(
        out,
        Candidate::new(
            Kind::Pdf,
            "escholarship",
            format!("https://escholarship.org/content/qt{item_id}/qt{item_id}.pdf"),
        ),
    );
}

fn pubmed_outbound_url(url: &str, context: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if context.contains("reference") || context.contains("citation") {
        return false;
    }
    let host = Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.domain().map(str::to_owned));
    let known_provider = [
        "springer.com",
        "wiley.com",
        "tandfonline.com",
        "sagepub.com",
        "sciencedirect.com",
        "nature.com",
        "oup.com",
        "plos.org",
        "frontiersin.org",
        "mdpi.com",
        "bmj.com",
        "jamanetwork.com",
        "liebertpub.com",
        "acs.org",
        "cambridge.org",
        "elsevier.com",
    ]
    .iter()
    .any(|provider| {
        host.as_deref()
            .is_some_and(|value| value == *provider || value.ends_with(&format!(".{provider}")))
    });
    known_provider
        || context.contains("full text")
        || context.contains("fulltext")
        || context.contains("pdf")
        || lower.contains("/doi/full")
        || lower.contains("/doi/pdf")
        || lower.ends_with(".pdf")
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.iter().any(|existing| existing == &value) {
        values.push(value);
    }
}

fn first_epmc_result<'a>(payload: &'a Value, record: &Record) -> Option<&'a Value> {
    payload
        .pointer("/resultList/result")
        .and_then(Value::as_array)
        .and_then(|items| items.iter().find(|item| matches_epmc_record(item, record)))
}

fn matches_epmc_record(value: &Value, record: &Record) -> bool {
    let doi_matches = record.doi.as_deref().is_none_or(|doi| {
        value
            .get("doi")
            .and_then(Value::as_str)
            .is_some_and(|candidate| matches_doi_string(candidate, doi))
    });
    let pmid_matches = record.pmid.as_deref().is_none_or(|pmid| {
        value
            .get("pmid")
            .and_then(value_string)
            .is_some_and(|candidate| candidate == pmid)
    });
    let pmcid_matches = record.pmcid.as_deref().is_none_or(|pmcid| {
        value
            .get("pmcid")
            .and_then(Value::as_str)
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(pmcid))
    });
    let source_matches = record.pmid.as_deref().is_none_or(|_| {
        value
            .get("source")
            .and_then(Value::as_str)
            .is_none_or(|source| source.eq_ignore_ascii_case("MED"))
    });
    doi_matches
        && pmid_matches
        && pmcid_matches
        && source_matches
        && (record.doi.is_some() || record.pmid.is_some() || record.pmcid.is_some())
}

fn merge_epmc(record: &mut Record, value: &Value) {
    set_string(record, "doi", value.get("doi"));
    set_string(record, "pmid", value.get("pmid"));
    set_string(record, "pmcid", value.get("pmcid"));
    set_string(record, "title", value.get("title"));
    set_string(record, "year", value.get("pubYear"));
    set_string(record, "pages", value.get("pageInfo"));
    if record.authors.is_empty() {
        record.authors = value
            .pointer("/authorList/author")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|author| bounded_string(author.get("fullName"), MAX_METADATA))
            .take(128)
            .collect();
    }
}

fn add_epmc_links(out: &mut Vec<Candidate>, value: &Value) {
    for link in value
        .pointer("/fullTextUrlList/fullTextUrl")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(url) = link.get("url").and_then(Value::as_str) else {
            continue;
        };
        let availability = link
            .get("availability")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if availability.contains("subscription")
            || availability.contains("restricted")
            || availability.contains("closed")
        {
            continue;
        }
        let kind = match link.get("documentStyle").and_then(Value::as_str) {
            Some("pdf" | "PDF") => Kind::Pdf,
            Some("xml" | "XML") => Kind::Xml,
            _ => kind_for_url(url),
        };
        add_candidate(out, Candidate::new(kind, "europe-pmc", url));
    }
}

fn merge_idconv(record: &mut Record, value: &Value) {
    set_string(record, "pmcid", value.get("pmcid"));
    set_string(record, "pmid", value.get("pmid"));
    set_string(record, "doi", value.get("doi"));
}

fn merge_crossref(record: &mut Record, value: &Value) {
    set_string(record, "title", value.pointer("/title/0"));
    set_string(record, "year", value.pointer("/published/date-parts/0/0"));
    set_string(record, "pages", value.get("page"));
    if record.authors.is_empty() {
        record.authors = authors(value.get("author"));
    }
}

fn merge_openalex(record: &mut Record, value: &Value) {
    set_string(record, "title", value.get("title"));
    set_string(record, "year", value.get("publication_year"));
    if record.authors.is_empty() {
        record.authors = value
            .get("authorships")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|author| {
                bounded_string(author.pointer("/author/display_name"), MAX_METADATA)
            })
            .take(128)
            .collect();
    }
}

fn merge_datacite(record: &mut Record, value: &Value) {
    let attributes = value.get("attributes").unwrap_or(value);
    set_string(record, "title", attributes.pointer("/titles/0/title"));
    set_string(record, "year", attributes.get("publicationYear"));
    if record.authors.is_empty() {
        record.authors = attributes
            .get("creators")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|creator| {
                creator
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| {
                        let given = creator
                            .get("givenName")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let family = creator
                            .get("familyName")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let name = format!("{given} {family}").trim().to_owned();
                        (!name.is_empty()).then_some(name)
                    })
                    .and_then(|name| (name.len() <= MAX_METADATA).then_some(name))
            })
            .take(128)
            .collect();
    }
}

fn add_datacite_links(out: &mut Vec<Candidate>, value: &Value) {
    let attributes = value.get("attributes").unwrap_or(value);
    for path in ["/url", "/contentUrl"] {
        match attributes.pointer(path) {
            Some(Value::String(url)) => {
                add_candidate(out, Candidate::new(kind_for_url(url), "datacite", url))
            }
            Some(Value::Array(urls)) => {
                for url in urls.iter().filter_map(Value::as_str) {
                    add_candidate(out, Candidate::new(kind_for_url(url), "datacite", url));
                }
            }
            _ => {}
        }
    }
    if let Some(related) = attributes
        .get("relatedIdentifiers")
        .and_then(Value::as_array)
    {
        for item in related {
            let relation = item
                .get("relationType")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !matches!(relation.as_str(), "isversionof" | "isidenticalto") {
                continue;
            }
            if let Some(url) = item.get("relatedIdentifier").and_then(Value::as_str) {
                add_candidate(out, Candidate::new(kind_for_url(url), "datacite", url));
            }
        }
    }
}

fn authors(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|author| {
            if let Some(name) = author.get("name").and_then(Value::as_str) {
                return (name.len() <= MAX_METADATA).then_some(name.to_owned());
            }
            let given = author
                .get("given")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let family = author
                .get("family")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let name = format!("{given} {family}").trim().to_owned();
            (!name.is_empty() && name.len() <= MAX_METADATA).then_some(name)
        })
        .take(128)
        .collect()
}

fn set_string(record: &mut Record, field: &str, value: Option<&Value>) {
    let Some(value) = value else { return };
    let Some(string) = value_string(value) else {
        return;
    };
    match field {
        "doi" => {
            let Some(doi) = canonical_doi(&string) else {
                return;
            };
            if record.doi.is_none() {
                record.doi = Some(doi);
            }
        }
        "pmid" => {
            if let Ok(parsed) = numeric_record(&string) {
                if record.pmid.is_none() {
                    record.pmid = parsed.pmid;
                }
            }
        }
        "pmcid" => {
            if let Ok(parsed) = pmcid_record(&string) {
                if record.pmcid.is_none() {
                    record.pmcid = parsed.pmcid;
                }
            }
        }
        "title" if record.title.is_none() => {
            record.title = bounded_text(&string, MAX_TITLE);
        }
        "year" if record.year.is_none() => {
            record.year = bounded_text(&string, MAX_METADATA);
        }
        "pages" if record.pages.is_none() => {
            record.pages = bounded_text(&string, MAX_METADATA);
        }
        _ => {}
    }
}

fn value_string(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|number| number.to_string()))
}

fn bounded_string(value: Option<&Value>, max: usize) -> Option<String> {
    value
        .and_then(value_string)
        .and_then(|value| bounded_text(&value, max))
}

fn bounded_text(value: &str, max: usize) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= max && !value.chars().any(char::is_control))
        .then_some(value.to_owned())
}

fn item_doi(value: &Value) -> Option<&str> {
    value
        .get("doi")
        .and_then(Value::as_str)
        .or_else(|| value.get("DOI").and_then(Value::as_str))
        .or_else(|| value.get("id").and_then(Value::as_str))
        .or_else(|| value.pointer("/ids/doi").and_then(Value::as_str))
        .or_else(|| {
            value
                .get("identifier")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|item| {
                    item.get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind.eq_ignore_ascii_case("doi"))
                })
                .and_then(|item| item.get("id").and_then(Value::as_str))
        })
}

fn canonical_doi(value: &str) -> Option<String> {
    let value = value.trim();
    if value.to_ascii_lowercase().starts_with("doi:") {
        doi_record(value[4..].trim()).ok()?.doi
    } else if value.to_ascii_lowercase().starts_with("https://doi.org/") {
        parse_doi_url(value).ok()?.doi
    } else {
        doi_record(value).ok()?.doi
    }
}

pub(super) fn matches_doi(value: &Value, doi: &str) -> bool {
    item_doi(value).is_some_and(|candidate| matches_doi_string(candidate, doi))
}

fn matches_doi_string(candidate: &str, requested: &str) -> bool {
    canonical_doi(candidate).is_some_and(|candidate| {
        canonical_doi(requested).is_some_and(|requested| candidate == requested)
    })
}

fn same_idconv_record(value: &Value, record: &Record) -> bool {
    if let Some(doi) = &record.doi {
        return value
            .get("doi")
            .and_then(Value::as_str)
            .is_some_and(|candidate| matches_doi_string(candidate, doi));
    }
    if let Some(pmid) = &record.pmid {
        return value
            .get("pmid")
            .and_then(value_string)
            .is_some_and(|candidate| candidate == *pmid);
    }
    false
}

fn is_datacite_doi(doi: &str) -> bool {
    [
        "10.5281/",
        "10.6084/",
        "10.17605/",
        "10.31234/",
        "10.31235/",
        "10.23668/",
        "10.25384/",
        "10.48550/",
    ]
    .iter()
    .any(|prefix| doi.starts_with(prefix))
}

pub(super) fn kind_for_url(url: &str) -> Kind {
    let lower = url.to_ascii_lowercase();
    if lower.contains(".xml") || lower.contains("fulltextxml") || lower.contains("efetch") {
        Kind::Xml
    } else if lower.ends_with(".pdf") || lower.contains("pdf=") || lower.contains("/pdf") {
        Kind::Pdf
    } else {
        Kind::Html
    }
}

pub(super) fn public_input(raw: &str) -> Option<Url> {
    if raw.len() > MAX_URL || raw.chars().any(char::is_control) {
        return None;
    }
    let raw = raw.trim();
    let authority = raw
        .split_once("://")
        .and_then(|(_, rest)| rest.split('/').next())
        .unwrap_or_default();
    if authority.contains(':') || authority.contains('@') {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    if url.scheme().eq_ignore_ascii_case("http") {
        url.set_scheme("https").ok()?;
    }
    url.set_fragment(None);
    crate::http::check(&url).ok()?;
    (!url.query_pairs().any(|(key, _)| {
        matches!(
            key.to_ascii_lowercase().as_str(),
            "key" | "api_key" | "apikey" | "access_token" | "token"
        )
    }))
    .then_some(url)
}

pub(super) fn add_candidate(out: &mut Vec<Candidate>, mut candidate: Candidate) {
    let Some(url) = public_input(&candidate.url) else {
        return;
    };
    candidate.url = url.into();
    if candidate.source.len() > MAX_METADATA {
        return;
    }
    for value in [
        &mut candidate.version,
        &mut candidate.license,
        &mut candidate.label,
    ] {
        *value = value.as_deref().and_then(|s| bounded_text(s, MAX_METADATA));
    }
    if let Some(previous) = out.iter_mut().find(|item| item.url == candidate.url) {
        if previous.version.is_none() {
            previous.version = candidate.version;
        }
        if previous.license.is_none() {
            previous.license = candidate.license;
        }
        if previous.label.is_none() {
            previous.label = candidate.label;
        }
    } else if out.len() < MAX_CANDIDATES {
        out.push(candidate);
    }
}

fn order_candidates(mut values: Vec<Candidate>) -> Vec<Candidate> {
    values.sort_by_key(|candidate| {
        let format = match candidate.kind {
            Kind::Xml => 0,
            Kind::Html => 1,
            Kind::Pdf => 2,
            _ => 3,
        };
        let version = match candidate.version.as_deref() {
            Some("publishedVersion" | "vor") => 0,
            Some("acceptedVersion" | "am") => 1,
            Some("submittedVersion" | "sm") => 3,
            _ => 2,
        };
        (format, version)
    });
    values
}

fn add_crossref_links(out: &mut Vec<Candidate>, value: &Value) {
    if let Some(url) = value
        .pointer("/resource/primary/URL")
        .and_then(Value::as_str)
    {
        let mut candidate = Candidate::new(Kind::Html, "crossref", url);
        candidate.label = Some("Crossref primary landing page".into());
        add_candidate(out, candidate);
    }
    let licenses = value
        .get("license")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("URL").and_then(Value::as_str))
        .collect::<Vec<_>>();
    let license = licenses.first().map(|value| (*value).to_owned());
    let license_is_closed = licenses.iter().any(|value| is_closed_status(value));
    for link in value
        .get("link")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(url) = link.get("URL").and_then(Value::as_str) else {
            continue;
        };
        let status = ["license", "availability", "content-domain"]
            .iter()
            .filter_map(|key| link.get(*key).and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        if license_is_closed || is_closed_status(&status) {
            continue;
        }
        let mut candidate = Candidate::new(
            link.get("content-type")
                .and_then(Value::as_str)
                .map(kind_for_content_type)
                .unwrap_or_else(|| kind_for_url(url)),
            "crossref",
            url,
        );
        candidate.version = link
            .get("content-version")
            .and_then(Value::as_str)
            .map(str::to_owned);
        candidate.license = license.clone();
        if candidate
            .version
            .as_deref()
            .is_some_and(is_preprint_version)
        {
            candidate.label = Some("Preprint".into());
        }
        add_candidate(out, candidate);
    }
}

fn kind_for_content_type(content_type: &str) -> Kind {
    let content_type = content_type.to_ascii_lowercase();
    if content_type.contains("xml") {
        Kind::Xml
    } else if content_type.contains("pdf") {
        Kind::Pdf
    } else {
        Kind::Html
    }
}

fn add_openalex_links(out: &mut Vec<Candidate>, value: &Value) {
    let work_is_oa = value
        .pointer("/open_access/is_oa")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut locations = Vec::new();
    if let Some(location) = value.get("primary_location") {
        locations.push((location, work_is_oa));
    }
    if let Some(location) = value.get("best_oa_location") {
        locations.push((location, true));
    }
    if let Some(items) = value.get("locations").and_then(Value::as_array) {
        locations.extend(items.iter().map(|location| (location, false)));
    }
    for (location, inferred_oa) in locations {
        if !location
            .get("is_oa")
            .and_then(Value::as_bool)
            .unwrap_or(inferred_oa)
        {
            continue;
        }
        if location
            .get("license")
            .and_then(Value::as_str)
            .is_some_and(is_closed_status)
        {
            continue;
        }
        let version = location
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let license = location
            .get("license")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let label = version
            .as_deref()
            .filter(|value| is_preprint_version(value))
            .map(|_| "Preprint".into());
        for (kind, url) in [
            (
                Kind::Html,
                location.get("landing_page_url").and_then(Value::as_str),
            ),
            (Kind::Pdf, location.get("pdf_url").and_then(Value::as_str)),
        ] {
            let Some(url) = url else { continue };
            let mut candidate = Candidate::new(kind, "openalex", url);
            candidate.version = version.clone();
            candidate.license = license.clone();
            candidate.label = label.clone();
            add_candidate(out, candidate);
        }
    }
}

fn is_closed_status(value: &str) -> bool {
    ["closed", "restricted", "subscription", "paywall"]
        .iter()
        .any(|word| value.to_ascii_lowercase().contains(word))
}

fn is_preprint_version(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "submittedversion" | "sm" | "preprint"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Session;

    #[test]
    fn parses_supported_identifiers_without_unicode_slice_panics() {
        assert_eq!(
            parse_identifier("10.1234/ABC").unwrap().doi.as_deref(),
            Some("10.1234/abc")
        );
        assert_eq!(
            parse_identifier(" DOI : 10.1234/ABC ")
                .unwrap()
                .doi
                .as_deref(),
            Some("10.1234/abc")
        );
        assert_eq!(
            parse_identifier("https://doi.org/10.1234/ABC")
                .unwrap()
                .doi
                .as_deref(),
            Some("10.1234/abc")
        );
        assert_eq!(
            parse_identifier("PMID : 12345").unwrap().pmid.as_deref(),
            Some("12345")
        );
        assert_eq!(
            parse_identifier("pmc12345").unwrap().pmcid.as_deref(),
            Some("PMC12345")
        );
        assert!(parse_identifier("é10.1234/x").is_err());
        assert!(parse_identifier("PMCID:12345").is_err());
        assert!(parse_identifier("PMID:PMC12345").is_err());
    }

    #[test]
    fn rejects_ambiguous_or_unsafe_inputs() {
        for value in [
            "doi:10.1234/x, PMID:2",
            "doi:10.123/x",
            "doi:10.1234/x?next=1",
            "https://example.com/10.1234/x",
            "https://doi.org:443/10.1234/x",
            "https://user@doi.org/10.1234/x",
            "https://doi.org/10.1234/../x",
            "https://doi.org/10.1234/%2e%2e/x",
            "PMCx",
            "PMID:0",
            "10.1234/x y",
        ] {
            assert!(parse_identifier(value).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn candidate_order_is_structured_first_and_http_is_normalized() {
        let mut values = vec![
            Candidate::new(Kind::Pdf, "x", "http://example.org/a.pdf"),
            Candidate::new(Kind::Xml, "x", "https://example.org/a.xml"),
            Candidate::new(Kind::Html, "x", "https://example.org/a"),
        ];
        for value in &mut values {
            let mut out = Vec::new();
            add_candidate(&mut out, value.clone());
            *value = out.pop().unwrap();
        }
        values = order_candidates(values);
        assert_eq!(
            values
                .iter()
                .map(|candidate| candidate.kind)
                .collect::<Vec<_>>(),
            vec![Kind::Xml, Kind::Html, Kind::Pdf]
        );
        assert_eq!(values[2].url, "https://example.org/a.pdf");
    }

    #[test]
    fn crossref_uses_content_fields_and_metadata_is_bounded() {
        let mut record = parse_identifier("10.1234/example").unwrap();
        let payload = serde_json::json!({
            "DOI": "10.1234/example",
            "title": ["A title"],
            "page": "1-9",
            "published": {"date-parts": [[2024]]},
            "author": [{"given": "Ada", "family": "Lovelace"}],
            "link": [{"URL": "http://repo.example/article.xml", "content-type": "text/xml", "content-version": "vor"}]
        });
        merge_crossref(&mut record, &payload);
        let mut candidates = Vec::new();
        add_crossref_links(
            &mut candidates,
            &serde_json::json!({"license": [], "link": payload["link"].clone()}),
        );
        assert_eq!(record.pages.as_deref(), Some("1-9"));
        assert_eq!(record.authors, vec!["Ada Lovelace"]);
        assert_eq!(candidates[0].kind, Kind::Xml);
        assert_eq!(candidates[0].version.as_deref(), Some("vor"));
    }

    #[test]
    fn echoed_id_does_not_override_a_conflicting_record() {
        let record = parse_identifier("10.1234/abc").unwrap();
        let reply = serde_json::json!({"requested-id":"10.1234/abc","doi":"10.1234/other","pmcid":"PMC1000"});
        assert!(!same_idconv_record(&reply, &record));
    }

    #[test]
    fn pubmed_identity_is_exact_and_ignores_reference_dois() {
        let xml = br#"<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>123</PMID><Article><ArticleTitle>Clinical &amp; report</ArticleTitle><ELocationID EIdType="doi">10.1000/actual</ELocationID></Article></MedlineCitation><PubmedData><ArticleIdList><ArticleId IdType="doi">10.1000/actual</ArticleId><ArticleId IdType="pmc">PMC1234</ArticleId></ArticleIdList><ReferenceList><Reference><ArticleIdList><ArticleId IdType="doi">10.1000/cited</ArticleId></ArticleIdList></Reference></ReferenceList></PubmedData></PubmedArticle></PubmedArticleSet>"#;
        let identity = pubmed_identity(xml, "123").unwrap();
        assert_eq!(identity.dois, vec!["10.1000/actual"]);
        assert_eq!(identity.pmcids, vec!["PMC1234"]);
        assert!(pubmed_identity(xml, "999").is_none());
        let dtd = br#"<!DOCTYPE PubmedArticleSet SYSTEM "https://example.org/never-read.dtd">"#;
        assert!(pubmed_identity(&[dtd.as_slice(), xml].concat(), "123").is_some());
        let cited=br#"<PubmedArticleSet><PubmedArticle><MedlineCitation><Other><PMID>123</PMID></Other></MedlineCitation></PubmedArticle></PubmedArticleSet>"#;
        assert!(pubmed_identity(cited, "123").is_none());
    }

    #[test]
    fn pubmed_page_extracts_entity_decoded_own_and_escholarship_links() {
        let html = br#"<html><head>
            <meta name="citation_pmid" content="123">
            <meta name="citation_doi" content="10.1000/actual">
            <meta name="citation_pdf_url" content="https://publisher.example/paper.pdf?a=1&amp;b=2">
        </head><body>
            <a href="https://escholarship.org/uc/item/ab12cd">full text</a>
            <div class="references"><a href="https://cited.example/cited.pdf">cited PDF</a></div>
        </body></html>"#;
        let mut record = parse_identifier("PMID:123").unwrap();
        let mut candidates = Vec::new();
        add_pubmed_links(
            &mut candidates,
            html,
            "https://pubmed.ncbi.nlm.nih.gov/123/",
            &mut record,
            "123",
        );
        assert_eq!(record.doi.as_deref(), Some("10.1000/actual"));
        assert!(candidates
            .iter()
            .any(|candidate| candidate.url == "https://publisher.example/paper.pdf?a=1&b=2"));
        assert!(candidates
            .iter()
            .any(|candidate| candidate.url
                == "https://escholarship.org/content/qtab12cd/qtab12cd.pdf"));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate.url.contains("cited")));
    }

    #[test]
    fn openalex_primary_and_oa_alternatives_are_ordered_and_safe() {
        let payload = serde_json::json!({
            "open_access": {"is_oa": true},
            "primary_location": {"landing_page_url": "https://repo.example/published", "pdf_url": "https://repo.example/published.pdf", "version": "publishedVersion", "is_oa": true},
            "locations": [
                {"landing_page_url": "https://repo.example/preprint", "pdf_url": "https://repo.example/preprint.pdf", "version": "submittedVersion", "is_oa": true},
                {"landing_page_url": "https://closed.example/article", "pdf_url": "https://api.openalex.org/file.pdf?api_key=secret", "is_oa": false}
            ]
        });
        let mut candidates = Vec::new();
        add_openalex_links(&mut candidates, &payload);
        let candidates = order_candidates(candidates);
        assert_eq!(candidates[0].url, "https://repo.example/published");
        assert_eq!(candidates[1].url, "https://repo.example/preprint");
        assert_eq!(candidates[1].label.as_deref(), Some("Preprint"));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate.url.contains("secret")));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate.url.contains("closed.example")));
    }

    #[test]
    fn crossref_primary_landing_is_kept_but_closed_links_are_not() {
        let mut candidates = Vec::new();
        add_crossref_links(
            &mut candidates,
            &serde_json::json!({
                "resource": {"primary": {"URL": "https://publisher.example/article"}},
                "link": [
                    {"URL": "https://publisher.example/article.pdf", "content-type": "application/pdf", "availability": "closed"},
                    {"URL": "https://repo.example/preprint.pdf", "content-type": "application/pdf", "content-version": "submittedVersion"}
                ]
            }),
        );
        assert_eq!(candidates[0].url, "https://publisher.example/article");
        assert_eq!(candidates[1].label.as_deref(), Some("Preprint"));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate.url.contains("closed")));
    }

    #[tokio::test]
    async fn replayed_provider_examples_match_requested_doi_and_skip_closed_openalex() {
        fn replay(url: &Url) -> (u16, &'static str, &'static [u8]) {
            let value = url.as_str();
            if value.contains("europepmc") {
                return (200, "application/json", br#"{"resultList":{"result":[{"doi":"10.5281/zenodo.12345","pmcid":"PMC1817752","title":"Example"}]}}"#);
            }
            if value.contains("api.crossref.org") {
                return (200, "application/json", br#"{"message":{"DOI":"10.5281/zenodo.12345","title":["Crossref example"],"link":[{"URL":"http://repo.example/article.pdf","content-type":"application/pdf","content-version":"publishedVersion"}]}}"#);
            }
            if value.contains("api.openalex.org") {
                return (200, "application/json", br#"{"doi":"https://doi.org/10.5281/zenodo.12345","locations":[{"is_oa":true,"pdf_url":"http://repo.example/a.pdf","landing_page_url":"http://repo.example/a","version":"publishedVersion","license":"cc-by"},{"is_oa":false,"pdf_url":"https://closed.example/secret.pdf"}]}"#);
            }
            if value.contains("api.datacite.org") {
                return (200, "application/json", br#"{"data":{"id":"10.5281/zenodo.12345","attributes":{"titles":[{"title":"DataCite example"}],"url":"http://repo.example/data.pdf"}}}"#);
            }
            (404, "application/json", b"{}")
        }

        let mut http = Session::new().unwrap();
        http.replay = Some(replay);
        let mut record = parse_identifier("10.5281/zenodo.12345").unwrap();
        let (candidates, _) = resolve(&mut http, &mut record).await;
        assert_eq!(record.pmcid.as_deref(), Some("PMC1817752"));
        assert!(candidates
            .iter()
            .any(|candidate| candidate.url.ends_with("a.pdf")));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate.url.contains("closed.example")));
    }
}
