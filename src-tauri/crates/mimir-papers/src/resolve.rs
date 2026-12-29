use serde_json::Value;
use url::Url;

use super::{Candidate, Kind, Record};
use crate::http::Session;

const EPMC: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest";
const IDCONV: &str = "https://pmc.ncbi.nlm.nih.gov/tools/idconv/api/v1/articles/";
const MAX_CANDIDATES: usize = 128;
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
    let mut out = Vec::new();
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
    doi_matches
        && pmid_matches
        && pmcid_matches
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

fn matches_doi(value: &Value, doi: &str) -> bool {
    item_doi(value).is_some_and(|candidate| matches_doi_string(candidate, doi))
}

fn matches_doi_string(candidate: &str, requested: &str) -> bool {
    canonical_doi(candidate).is_some_and(|candidate| {
        canonical_doi(requested).is_some_and(|requested| candidate == requested)
    })
}

fn same_idconv_record(value: &Value, record: &Record) -> bool {
    let requested = value.get("requested-id").and_then(value_string);
    // The echoed request is useful only when the corresponding field
    // is absent. Never let it override an explicitly conflicting identity.
    if let Some(doi) = &record.doi {
        value
            .get("doi")
            .and_then(Value::as_str)
            .or(requested.as_deref())
            .is_some_and(|candidate| matches_doi_string(candidate, doi))
    } else if let Some(pmid) = &record.pmid {
        value
            .get("pmid")
            .and_then(value_string)
            .or(requested)
            .as_ref()
            == Some(pmid)
    } else {
        false
    }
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

fn kind_for_url(url: &str) -> Kind {
    let lower = url.to_ascii_lowercase();
    if lower.contains(".xml") || lower.contains("fulltextxml") || lower.contains("efetch") {
        Kind::Xml
    } else if lower.ends_with(".pdf") || lower.contains("pdf=") || lower.contains("/pdf") {
        Kind::Pdf
    } else {
        Kind::Html
    }
}

fn normalize_url(raw: &str) -> Option<String> {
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
    let normalized = url.to_string();
    (normalized.len() <= MAX_URL).then_some(normalized)
}

fn add_candidate(out: &mut Vec<Candidate>, mut candidate: Candidate) {
    let Some(url) = normalize_url(&candidate.url) else {
        return;
    };
    candidate.url = url;
    if candidate.source.len() > MAX_METADATA {
        return;
    }
    candidate.version = candidate
        .version
        .as_deref()
        .and_then(|value| bounded_text(value, MAX_METADATA));
    candidate.license = candidate
        .license
        .as_deref()
        .and_then(|value| bounded_text(value, MAX_METADATA));
    candidate.label = candidate
        .label
        .as_deref()
        .and_then(|value| bounded_text(value, MAX_METADATA));
    if let Some(previous) = out.iter_mut().find(|item| item.url == candidate.url) {
        if previous.version.is_none() {
            previous.version = candidate.version;
        }
        if previous.license.is_none() {
            previous.license = candidate.license;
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
    let license = value
        .get("license")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| item.get("URL"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let license_status = license.as_deref().unwrap_or_default().to_ascii_lowercase();
    let license_is_closed = ["subscription", "restricted", "closed", "paywall"]
        .iter()
        .any(|word| license_status.contains(word));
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
        if license_is_closed
            || ["subscription", "restricted", "closed", "paywall"]
                .iter()
                .any(|word| status.contains(word))
        {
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
        .unwrap_or(true);
    if !work_is_oa {
        return;
    }
    for location in value
        .get("locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if !location
            .get("is_oa")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        let mut urls = Vec::new();
        if let Some(url) = location.get("pdf_url").and_then(Value::as_str) {
            urls.push((Kind::Pdf, url));
        }
        if let Some(url) = location.get("landing_page_url").and_then(Value::as_str) {
            urls.push((Kind::Html, url));
        }
        for (kind, url) in urls {
            let mut candidate = Candidate::new(kind, "openalex", url);
            candidate.version = location
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_owned);
            candidate.license = location
                .get("license")
                .and_then(Value::as_str)
                .map(str::to_owned);
            add_candidate(out, candidate);
        }
    }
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
