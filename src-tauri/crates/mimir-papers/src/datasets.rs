use crate::{Candidate, Kind, Record, Session};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use url::Url;

mod related;

const MAX_LINKS: usize = 32;
const MAX_FILES: usize = 64;
const MAX_OSF_FOLDERS: usize = 24;
const MAX_DATACITE_PAGES: usize = 3;
const PAGE_SIZE: usize = 100;
const MAX_DRYAD_PAGES: usize = 10;
const MAX_FIGSHARE_PAGES: usize = 2;
const MAX_MENDELEY_FOLDERS: usize = 24;

pub(crate) fn supplement_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "supplement",
        "supporting",
        "appendix",
        "additional",
        "suppl.",
        "suppl_",
        "_si.",
        "-si.",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

async fn list_files(http: &mut Session, deposit: &Deposit) -> Vec<(String, Option<String>)> {
    match deposit.kind {
        Repo::Zenodo => zenodo(http, &deposit.id).await,
        Repo::Figshare if deposit.collection => figshare_collection(http, &deposit.id).await,
        Repo::Figshare => {
            figshare_checked(
                http,
                &deposit.id,
                deposit.version.as_deref(),
                deposit.verify_figshare_doi.then_some(deposit.doi.as_str()),
            )
            .await
        }
        Repo::Osf => osf(http, &deposit.id).await,
        Repo::Dryad => dryad(http, &deposit.doi).await,
        Repo::Dataverse => dataverse(http, &deposit.doi).await,
        Repo::Mendeley => mendeley(http, &deposit.doi).await,
        Repo::Pangaea => pangaea(http, &deposit.doi).await,
        Repo::FourTu => fourtu(http, &deposit.doi).await,
    }
}

/// A repository DOI can identify the paper itself. Do not promote a PDF
/// inside a *linked* dataset to a candidate for the citing paper.
pub(crate) async fn own_files(
    http: &mut Session,
    record: &Record,
    pdf: bool,
    data: bool,
    supplementary: bool,
) -> Vec<Candidate> {
    let Some(deposit) = record.doi.as_deref().and_then(repository_deposit) else {
        return vec![];
    };
    if !data && !matches!(deposit.kind, Repo::Zenodo | Repo::Figshare | Repo::Osf) {
        return vec![];
    }
    let mut out = vec![];
    for (url, label) in list_files(http, &deposit).await {
        if !file_url(&url) {
            continue;
        }
        let name = label.as_deref().unwrap_or(&url);
        let supplement = supplement_name(name);
        let kind = if pdf
            && name.to_ascii_lowercase().ends_with(".pdf")
            && !supplement
            && !deposit.collection
        {
            Kind::Pdf
        } else if supplementary && supplement {
            Kind::Supplement
        } else if data {
            Kind::Dataset
        } else {
            continue;
        };
        let mut link = Candidate::new(kind, "repository", url);
        link.label = label;
        if matches!(deposit.kind, Repo::Osf) && kind == Kind::Pdf {
            link.version = Some("submittedVersion".into());
        }
        out.push(link);
    }
    out
}

/// Follow declared data files and repository deposits, not arbitrary landing pages.
pub(crate) async fn discover(
    http: &mut Session,
    record: &Record,
    links: &[Candidate],
) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut deposits = Vec::new();

    for link in links
        .iter()
        .filter(|link| link.kind == Kind::Dataset)
        .take(MAX_LINKS)
    {
        if link.source == "repository" {
            if seen.insert(link.url.clone()) {
                out.push(link.clone());
            }
        } else if let Some(deposit) = repository_deposit(&link.url) {
            deposits.push((deposit, link.source.clone()));
        } else if direct_file(&link.url) && seen.insert(link.url.clone()) {
            out.push(link.clone());
        }
    }

    if let Some(article) = record.doi.as_deref().and_then(normalize_doi) {
        for (doi, source) in reverse_datacite(http, &article).await {
            if let Some(deposit) = repository_deposit(&doi) {
                deposits.push((deposit, source));
            }
        }
        related::extend(http, record, &article, &mut deposits).await;
        if out.is_empty() && deposits.is_empty() && repository_deposit(&article).is_none() {
            out = figshare_article_data(http, &article).await;
        }
    }

    let mut seen_deposits = HashSet::new();
    if let Some(own) = record.doi.as_deref().and_then(repository_deposit) {
        seen_deposits.insert(deposit_key(&own));
    }
    for (deposit, source) in deposits {
        if out.len() >= MAX_FILES {
            break;
        }
        if !seen_deposits.insert(deposit_key(&deposit)) {
            continue;
        }

        let files = list_files(http, &deposit).await;
        for (url, label) in files {
            if out.len() >= MAX_FILES || !file_url(&url) || !seen.insert(url.clone()) {
                continue;
            }
            let mut candidate = Candidate::new(Kind::Dataset, &source, url);
            candidate.label = label;
            out.push(candidate);
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Repo {
    Zenodo,
    Figshare,
    Osf,
    Dryad,
    Dataverse,
    Mendeley,
    Pangaea,
    FourTu,
}

struct Deposit {
    kind: Repo,
    id: String,
    doi: String,
    version: Option<String>,
    collection: bool,
    verify_figshare_doi: bool,
}

fn deposit_key(deposit: &Deposit) -> String {
    let identifier = if deposit.id.is_empty() {
        deposit.doi.as_str()
    } else {
        deposit.id.as_str()
    };
    format!(
        "{:?}:{}:{}",
        deposit.kind as u8,
        identifier,
        deposit.version.as_deref().unwrap_or("")
    )
}

fn make_deposit(kind: Repo, id: impl Into<String>, doi: impl Into<String>) -> Deposit {
    Deposit {
        kind,
        id: id.into(),
        doi: doi.into(),
        version: None,
        collection: false,
        verify_figshare_doi: false,
    }
}

fn repository_deposit(input: &str) -> Option<Deposit> {
    let value = input.trim();
    if value.is_empty() {
        return None;
    }

    if let Some(doi) = normalize_doi(value) {
        if let Some(id) = doi.strip_prefix("10.5281/zenodo.") {
            let (id, version) = numeric_version(id)?;
            let mut deposit = make_deposit(Repo::Zenodo, id, doi);
            deposit.version = version;
            return Some(deposit);
        }
        if let Some((id, version, collection)) = figshare_doi(&doi) {
            let mut deposit = make_deposit(Repo::Figshare, id, doi.clone());
            deposit.version = version;
            deposit.collection = collection;
            deposit.verify_figshare_doi = !doi.starts_with("10.6084/m9.figshare.");
            return Some(deposit);
        }
        if let Some(id) = osf_id_from_doi(&doi) {
            return Some(make_deposit(Repo::Osf, id, doi));
        }
        if valid_dryad_doi(&doi) {
            return Some(make_deposit(Repo::Dryad, String::new(), doi));
        }
        if valid_dataverse_doi(&doi) {
            return Some(make_deposit(Repo::Dataverse, String::new(), doi));
        }
        if valid_mendeley_doi(&doi) {
            return Some(make_deposit(Repo::Mendeley, String::new(), doi));
        }
        if valid_pangaea_doi(&doi) {
            return Some(make_deposit(Repo::Pangaea, String::new(), doi));
        }
        if valid_fourtu_doi(&doi) {
            return Some(make_deposit(Repo::FourTu, String::new(), doi));
        }
    }

    let parsed = Url::parse(value).ok()?;
    if !is_safe_https(&parsed) {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let parts: Vec<_> = parsed.path_segments()?.collect();

    if matches!(host.as_str(), "zenodo.org" | "www.zenodo.org") {
        let id = repository_path_id(&parts, &["records", "record"])?;
        return Some(make_deposit(
            Repo::Zenodo,
            id.clone(),
            format!("10.5281/zenodo.{id}"),
        ));
    }

    if host == "osf.io" && parts.len() == 1 && valid_osf_id(parts[0]) {
        return Some(make_deposit(
            Repo::Osf,
            parts[0].to_ascii_lowercase(),
            String::new(),
        ));
    }

    if is_figshare_host(&host) {
        if let Some(id) = repository_path_id(&parts, &["collections"]) {
            let mut deposit = make_deposit(Repo::Figshare, id, String::new());
            deposit.collection = true;
            return Some(deposit);
        }
        let id = repository_path_id(&parts, &["articles"])?;
        return Some(make_deposit(Repo::Figshare, id, String::new()));
    }

    if host == "datadryad.org" || host.ends_with(".datadryad.org") {
        if let Some(doi) = doi_from_path(parsed.path(), "10.5061/dryad.") {
            return Some(make_deposit(Repo::Dryad, String::new(), doi));
        }
    }

    if host == "dataverse.harvard.edu" {
        if let Some(doi) = parsed
            .query_pairs()
            .find(|(key, _)| key.eq_ignore_ascii_case("persistentId"))
            .and_then(|(_, value)| normalize_doi(value.as_ref()))
            .filter(|doi| valid_dataverse_doi(doi))
        {
            return Some(make_deposit(Repo::Dataverse, String::new(), doi));
        }
    }

    if host == "data.mendeley.com" {
        let marker = parts
            .iter()
            .position(|part| part.eq_ignore_ascii_case("datasets"))?;
        let id = parts
            .get(marker + 1)
            .filter(|value| valid_mendeley_id(value))?;
        let version = parts
            .get(marker + 2)
            .filter(|value| is_ascii_digits(value))
            .copied();
        let doi = format!(
            "10.17632/{}{}",
            id.to_ascii_lowercase(),
            version.map_or(String::new(), |value| format!(".{value}"))
        );
        return Some(make_deposit(Repo::Mendeley, String::new(), doi));
    }

    if host == "doi.pangaea.de" || host == "www.pangaea.de" {
        if let Some(doi) = doi_from_path_prefix(parsed.path(), "10.1594/pangaea.")
            .filter(|doi| valid_pangaea_doi(doi))
        {
            return Some(make_deposit(Repo::Pangaea, String::new(), doi));
        }
    }

    None
}

fn doi_from_path(path: &str, prefix: &str) -> Option<String> {
    doi_from_path_prefix(path, prefix).filter(|doi| valid_dryad_doi(doi))
}

fn doi_from_path_prefix(path: &str, prefix: &str) -> Option<String> {
    let path = path.replace("%2F", "/").replace("%2f", "/");
    let lower = path.to_ascii_lowercase();
    let prefix = prefix.to_ascii_lowercase();
    let start = lower.find(&prefix)?;
    let rest = &path[start..];
    let end = rest[prefix.len()..]
        .find('/')
        .map_or(rest.len(), |offset| prefix.len() + offset);
    normalize_doi(&rest[..end])
}

fn normalize_doi(value: &str) -> Option<String> {
    let mut text = value
        .trim()
        .trim_end_matches(|c: char| ['.', ',', ';', ')', ']'].contains(&c))
        .to_string();

    if let Ok(url) = Url::parse(&text) {
        if matches!(url.scheme(), "https" | "http")
            && url.host_str().is_some_and(|host| {
                matches!(host.to_ascii_lowercase().as_str(), "doi.org" | "dx.doi.org")
            })
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
        {
            text = url.path().trim_matches('/').to_string();
        }
    }

    let text = text
        .get(..4)
        .filter(|prefix| prefix.eq_ignore_ascii_case("doi:"))
        .map_or(text.as_str(), |prefix| &text[prefix.len()..])
        .trim();
    static DOI: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"^10\.\d{1,9}/\S+$").unwrap());
    let lower = text.to_ascii_lowercase();
    if text.len() > 512
        || !DOI.is_match(text)
        || text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '"'))
        || text
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    Some(lower)
}

fn numeric_version(value: &str) -> Option<(String, Option<String>)> {
    let mut pieces = value.split('.');
    let id = pieces.next()?;
    if !is_ascii_digits(id) {
        return None;
    }
    let version = pieces.next();
    if pieces.next().is_some() || version.is_some_and(|item| !is_ascii_digits(item)) {
        return None;
    }
    Some((id.to_string(), version.map(str::to_string)))
}

fn figshare_doi(doi: &str) -> Option<(String, Option<String>, bool)> {
    let lower = doi.to_ascii_lowercase();
    let suffix = lower
        .strip_prefix("10.6084/m9.figshare.")
        .or_else(|| lower.strip_prefix("10.25387/"))
        .or_else(|| lower.strip_prefix("10.25386/"))
        .or_else(|| lower.strip_prefix("10.23641/"))
        .or_else(|| lower.strip_prefix("10.15131/"))
        .or_else(|| lower.strip_prefix("10.17028/"))
        .or_else(|| lower.strip_prefix("10.5522/04/"))
        .or_else(|| lower.strip_prefix("10.25452/figshare.plus."))?;

    let (base, version) = match suffix.rsplit_once(".v") {
        Some((base, version)) if is_ascii_digits(version) => (base, Some(version.to_string())),
        _ => (suffix, None),
    };
    if let Some(id) = base
        .strip_prefix("c.")
        .or_else(|| base.rsplit_once(".c.").map(|(_, id)| id))
    {
        return is_ascii_digits(id).then(|| (id.to_string(), version, true));
    }
    let id = base.rsplit(['.', '/']).next()?;
    is_ascii_digits(id).then(|| (id.to_string(), version, false))
}

fn osf_id_from_doi(doi: &str) -> Option<String> {
    let lower = doi.to_ascii_lowercase();
    if let Some((_, id)) = lower.split_once("osf.io/") {
        if valid_osf_id(id) {
            return Some(id.to_string());
        }
    }
    let allowed = ["10.17605/", "10.31219/", "10.31234/", "10.31235/"];
    if allowed.iter().any(|prefix| lower.starts_with(prefix)) {
        let id = lower.rsplit('/').next()?;
        return valid_osf_id(id).then(|| id.to_string());
    }
    None
}

pub(super) fn valid_osf_id(value: &str) -> bool {
    value.len() == 5 && value.chars().all(|c| c.is_ascii_alphanumeric())
}

fn valid_dryad_doi(doi: &str) -> bool {
    let Some(suffix) = doi.strip_prefix("10.5061/dryad.") else {
        return false;
    };
    !suffix.is_empty()
        && suffix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
}

fn valid_dataverse_doi(doi: &str) -> bool {
    let Some(suffix) = doi.strip_prefix("10.7910/dvn/") else {
        return false;
    };
    !suffix.is_empty()
        && suffix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn valid_mendeley_id(value: &str) -> bool {
    (8..=32).contains(&value.len()) && value.chars().all(|c| c.is_ascii_alphanumeric())
}

fn valid_mendeley_doi(doi: &str) -> bool {
    let Some(value) = doi.strip_prefix("10.17632/") else {
        return false;
    };
    let mut parts = value.split('.');
    let Some(id) = parts.next() else {
        return false;
    };
    let version = parts.next();
    valid_mendeley_id(id)
        && parts.next().is_none()
        && version.is_none_or(|value| is_ascii_digits(value) && value.len() <= 6)
}

fn valid_pangaea_doi(doi: &str) -> bool {
    let Some(suffix) = doi.strip_prefix("10.1594/pangaea.") else {
        return false;
    };
    is_ascii_digits(suffix)
}

fn valid_fourtu_doi(doi: &str) -> bool {
    let Some(suffix) = doi.strip_prefix("10.4121/") else {
        return false;
    };
    let (suffix, version) = suffix
        .rsplit_once(".v")
        .filter(|(_, version)| is_ascii_digits(version))
        .map_or((suffix, None), |(base, version)| (base, Some(version)));
    let id = suffix.strip_prefix("uuid:").unwrap_or(suffix);
    let hyphenated = id.len() == 36
        && id.as_bytes().iter().enumerate().all(|(index, ch)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *ch == b'-'
            } else {
                ch.is_ascii_hexdigit()
            }
        });
    let numeric = is_ascii_digits(id);
    (hyphenated || numeric) && version.is_none_or(|value| value.len() <= 6)
}

fn is_ascii_digits(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_digit())
}

fn valid_figshare_item_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn is_safe_https(url: &Url) -> bool {
    crate::http::check(url).is_ok()
}

fn repository_path_id(parts: &[&str], markers: &[&str]) -> Option<String> {
    let marker = parts.iter().position(|part| {
        markers
            .iter()
            .any(|candidate| part.eq_ignore_ascii_case(candidate))
    })?;
    parts
        .iter()
        .skip(marker + 1)
        .find(|part| is_ascii_digits(part))
        .map(|part| (*part).to_string())
}

fn is_figshare_host(host: &str) -> bool {
    host == "figshare.com" || host.ends_with(".figshare.com")
}

async fn reverse_datacite(http: &mut Session, article: &str) -> Vec<(String, String)> {
    let escaped = article.replace('\\', "\\\\").replace('"', "\\\"");
    let query = format!(
        "relatedIdentifiers.relatedIdentifier:(\"{}\" OR \"https://doi.org/{}\")",
        escaped, escaped
    );
    let mut result = Vec::new();
    let mut seen = HashSet::new();

    for page in 1..=MAX_DATACITE_PAGES {
        let url = format!(
            "https://api.datacite.org/dois?query={}&page%5Bsize%5D={}&page%5Bnumber%5D={}",
            crate::encode(&query),
            PAGE_SIZE,
            page
        );
        let Ok(payload) = http.json("datacite", &url).await else {
            break;
        };
        let Some(rows) = payload.get("data").and_then(Value::as_array) else {
            break;
        };
        if rows.is_empty() {
            break;
        }

        for row in rows {
            let Some(attributes) = row.get("attributes") else {
                continue;
            };
            let Some(doi) = attributes
                .get("doi")
                .and_then(Value::as_str)
                .and_then(normalize_doi)
            else {
                continue;
            };
            if doi == article || !claims_article(attributes, article) || !seen.insert(doi.clone()) {
                continue;
            }
            result.push((doi, "datacite_related".to_string()));
            if result.len() >= MAX_FILES {
                return result;
            }
        }

        if rows.len() < PAGE_SIZE {
            break;
        }
    }
    result
}

fn claims_article(attributes: &Value, article: &str) -> bool {
    let general = attributes
        .pointer("/types/resourceTypeGeneral")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    // Figshare journal contributions can be publisher-supplied SI, not
    // articles. Require both the repository and an explicit parent DOI.
    if general == "journalarticle" {
        return attributes["doi"]
            .as_str()
            .and_then(normalize_doi)
            .is_some_and(|id| figshare_doi(&id).is_some())
            && attributes["relatedIdentifiers"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| {
                    r["relationType"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("IsSupplementTo"))
                        && r["relatedIdentifier"]
                            .as_str()
                            .and_then(normalize_doi)
                            .as_deref()
                            == Some(article)
                });
    }
    if matches!(
        general.as_str(),
        "article"
            | "preprint"
            | "book"
            | "bookchapter"
            | "conferencepaper"
            | "peerreview"
            | "report"
            | "dissertation"
            | "publication"
            | "datapaper"
    ) {
        return false;
    }

    attributes
        .get("relatedIdentifiers")
        .and_then(Value::as_array)
        .is_some_and(|relations| {
            relations.iter().any(|relation| {
                let kind = relation
                    .get("relationType")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let target = relation
                    .get("relatedIdentifier")
                    .and_then(Value::as_str)
                    .and_then(normalize_doi);
                matches!(
                    kind.as_str(),
                    "issupplementto"
                        | "ispartof"
                        | "isdescribedby"
                        | "isdocumentedby"
                        | "issupplementedby"
                        | "haspart"
                ) && target.as_deref() == Some(article)
            })
        })
}

async fn zenodo(http: &mut Session, id: &str) -> Vec<(String, Option<String>)> {
    if !is_ascii_digits(id) {
        return Vec::new();
    }
    let url = format!("https://zenodo.org/api/records/{id}");
    let Ok(payload) = http.json("zenodo", &url).await else {
        return Vec::new();
    };
    payload
        .get("files")
        .and_then(Value::as_array)
        .map(|files| files_from_zenodo(files))
        .unwrap_or_default()
}

fn files_from_zenodo(files: &[Value]) -> Vec<(String, Option<String>)> {
    files
        .iter()
        .filter_map(|file| {
            let url = file
                .pointer("/links/self")
                .or_else(|| file.pointer("/links/download"))
                .and_then(Value::as_str)?;
            if !file_url(url) {
                return None;
            }
            Some((
                url.to_string(),
                file.get("key").and_then(Value::as_str).map(str::to_string),
            ))
        })
        .take(MAX_FILES)
        .collect()
}

// Older journal deposits (including PLOS) use the article DOI itself.
// A Figshare search can also return figures and table snapshots labeled
// "dataset". Check both records and only take explicit data file types.
async fn figshare_article_data(http: &mut Session, article: &str) -> Vec<Candidate> {
    let url = format!(
        "https://api.figshare.com/v2/articles?resource_doi={}",
        crate::encode(article)
    );
    let Ok(items) = http.json("figshare-article", &url).await else {
        return vec![];
    };
    let owned = |v: &Value| {
        v["resource_doi"]
            .as_str()
            .and_then(normalize_doi)
            .as_deref()
            == Some(article)
            && v["defined_type_name"] == "dataset"
    };
    let mut links = vec![];
    for item in items
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| owned(v))
        .filter(|v| {
            v["doi"]
                .as_str()
                .and_then(normalize_doi)
                .is_some_and(|doi| doi == article || doi.starts_with("10.6084/m9.figshare."))
        })
        .take(4)
    {
        let Some(id) = item["id"].as_u64() else {
            continue;
        };
        let Ok(detail) = http
            .json(
                "figshare-article",
                &format!("https://api.figshare.com/v2/articles/{id}"),
            )
            .await
        else {
            continue;
        };
        if !owned(&detail) || detail["id"] != id || detail["doi"] != item["doi"] {
            continue;
        }
        for (url, label) in files_from_figshare(&detail) {
            if label.as_deref().is_some_and(data_filename) {
                let mut file = Candidate::new(Kind::Dataset, "figshare-article", url);
                file.label = label;
                file.license = detail
                    .pointer("/license/name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                links.push(file);
            }
        }
    }
    links
}

async fn figshare_checked(
    http: &mut Session,
    id: &str,
    version: Option<&str>,
    expected_doi: Option<&str>,
) -> Vec<(String, Option<String>)> {
    if !is_ascii_digits(id) || version.is_some_and(|value| !is_ascii_digits(value)) {
        return Vec::new();
    }
    let detail_url = match version {
        Some(version) => format!("https://api.figshare.com/v2/articles/{id}/versions/{version}"),
        None => format!("https://api.figshare.com/v2/articles/{id}"),
    };
    let detail = if expected_doi.is_some() {
        http.json("figshare", &detail_url).await.ok()
    } else {
        None
    };
    if let Some(expected) = expected_doi {
        let Some(actual) = detail
            .as_ref()
            .and_then(|payload| payload.get("doi"))
            .and_then(Value::as_str)
            .and_then(normalize_doi)
        else {
            return Vec::new();
        };
        if doi_family(&actual) != doi_family(expected) {
            return Vec::new();
        }
    }

    let files_url = match version {
        Some(version) => {
            format!("https://api.figshare.com/v2/articles/{id}/versions/{version}/files")
        }
        None => format!("https://api.figshare.com/v2/articles/{id}/files"),
    };
    let mut files = Vec::new();
    for page in 1..=MAX_FIGSHARE_PAGES {
        let url = format!("{files_url}?page_size={PAGE_SIZE}&page={page}");
        let Ok(payload) = http.json("figshare", &url).await else {
            break;
        };
        let Some(entries) = payload.as_array() else {
            break;
        };
        let batch = files_from_figshare_entries(entries);
        files.extend(batch);
        if files.len() >= MAX_FILES || entries.len() < PAGE_SIZE {
            files.truncate(MAX_FILES);
            return files;
        }
    }
    if !files.is_empty() {
        files.truncate(MAX_FILES);
        return files;
    }
    if let Some(detail) = detail {
        return files_from_figshare(&detail);
    }
    http.json("figshare", &detail_url)
        .await
        .map(|payload| files_from_figshare(&payload))
        .unwrap_or_default()
}

fn doi_family(doi: &str) -> String {
    let lower = doi.to_ascii_lowercase();
    match lower.rsplit_once(".v") {
        Some((base, version)) if is_ascii_digits(version) => base.to_string(),
        _ => lower,
    }
}

fn files_from_figshare(payload: &Value) -> Vec<(String, Option<String>)> {
    if payload
        .get("is_embargoed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || payload
            .get("is_confidential")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || payload
            .get("is_metadata_record")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return Vec::new();
    }

    payload
        .get("files")
        .and_then(Value::as_array)
        .map(|files| files_from_figshare_entries(files))
        .unwrap_or_default()
}

fn files_from_figshare_entries(files: &[Value]) -> Vec<(String, Option<String>)> {
    files
        .iter()
        .filter_map(|file| {
            if file
                .get("is_link_only")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || file
                    .get("is_incomplete")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                return None;
            }
            let url = file.get("download_url").and_then(Value::as_str)?;
            if !file_url(url) {
                return None;
            }
            Some((
                url.to_string(),
                file.get("name").and_then(Value::as_str).map(str::to_string),
            ))
        })
        .take(MAX_FILES)
        .collect()
}

async fn figshare_collection(http: &mut Session, id: &str) -> Vec<(String, Option<String>)> {
    if !is_ascii_digits(id) {
        return Vec::new();
    }
    let url = format!("https://api.figshare.com/v2/collections/{id}/articles");
    let Ok(payload) = http.json("figshare", &url).await else {
        return Vec::new();
    };
    let Some(items) = payload.as_array() else {
        return Vec::new();
    };

    let mut files = Vec::new();
    for item in items.iter().take(MAX_FILES) {
        let Some(item_id) = item
            .get("id")
            .and_then(Value::as_u64)
            .map(|id| id.to_string())
            .or_else(|| item.get("uuid").and_then(Value::as_str).map(str::to_string))
        else {
            continue;
        };
        if !valid_figshare_item_id(&item_id) {
            continue;
        }
        let item_url = format!("https://api.figshare.com/v2/articles/{item_id}");
        let Ok(article) = http.json("figshare", &item_url).await else {
            continue;
        };
        for file in files_from_figshare(&article) {
            if files.len() >= MAX_FILES {
                return files;
            }
            files.push(file);
        }
    }
    files
}

// OSF uses a JSON:API link object for the file list of a registration,
// storage provider or folder. Older entries can have a plain URL.
fn osf_files_link(entry: &Value) -> Option<&str> {
    [
        entry.pointer("/relationships/files/links/related"),
        entry.pointer("/links/related"),
    ]
    .into_iter()
    .flatten()
    .filter_map(|link| link.as_str().or_else(|| link["href"].as_str()))
    .find(|url| is_osf_listing_url(url))
}

async fn osf(http: &mut Session, id: &str) -> Vec<(String, Option<String>)> {
    if !valid_osf_id(id) {
        return Vec::new();
    }
    let mut queue = VecDeque::new();
    for metadata_url in [
        format!("https://api.osf.io/v2/guids/{id}/"),
        format!("https://api.osf.io/v2/nodes/{id}/"),
    ] {
        let Ok(metadata) = http.json("osf", &metadata_url).await else {
            continue;
        };
        if let Some(files) = osf_files_link(&metadata["data"]) {
            queue.push_back(files.to_string());
            break;
        }
    }
    // A registration has its own file tree. Do not mix it with the live
    // node's data. Keep the direct route for unavailable node metadata.
    if queue.is_empty() || queue[0].starts_with("https://api.osf.io/v2/nodes/") {
        queue.push_back(format!(
            "https://api.osf.io/v2/nodes/{id}/files/osfstorage/"
        ));
    }
    let mut visited = HashSet::new();
    let mut result = Vec::new();

    while let Some(url) = queue.pop_front() {
        if result.len() >= MAX_FILES
            || visited.len() >= MAX_OSF_FOLDERS
            || !visited.insert(url.clone())
            || !is_osf_listing_url(&url)
        {
            continue;
        }
        let Ok(payload) = http.json("osf", &url).await else {
            continue;
        };
        let Some(items) = payload.pointer("/data").and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            if result.len() >= MAX_FILES {
                break;
            }
            let kind = item
                .pointer("/attributes/kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let links = item.get("links");
            if kind.eq_ignore_ascii_case("file") {
                if let Some(download) = links
                    .and_then(|value| value.get("download"))
                    .and_then(Value::as_str)
                    .filter(|value| file_url(value))
                {
                    result.push((
                        download.to_string(),
                        item.pointer("/attributes/name")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    ));
                }
            } else if let Some(next) = osf_files_link(item) {
                if queue.len() < MAX_OSF_FOLDERS && !visited.contains(next) {
                    queue.push_back(next.to_owned());
                }
            }
        }
        if let Some(next) = payload
            .pointer("/links/next")
            .and_then(Value::as_str)
            .filter(|url| is_osf_listing_url(url))
        {
            queue.push_back(next.to_owned());
        }
    }
    result
}

async fn dryad(http: &mut Session, doi: &str) -> Vec<(String, Option<String>)> {
    if !valid_dryad_doi(doi) {
        return Vec::new();
    }
    let encoded = crate::encode(&format!("doi:{doi}"));
    let dataset_url = format!("https://datadryad.org/api/v2/datasets/{encoded}");
    let Ok(dataset) = http.json("dryad", &dataset_url).await else {
        return Vec::new();
    };
    if dataset["identifier"]
        .as_str()
        .is_some_and(|id| !id.trim_start_matches("doi:").eq_ignore_ascii_case(doi))
    {
        return vec![];
    }
    let Some(version) = dataset
        .pointer("/_links/stash:version/href")
        .and_then(Value::as_str)
    else {
        return Vec::new();
    };
    let Some(version) = absolute("https://datadryad.org", version) else {
        return Vec::new();
    };

    // The API download can require a bearer token even for public data.
    // Prefer public file links the dataset itself advertises, but only
    // when the version listing independently names that exact file ID.
    let landing = format!("https://datadryad.org/dataset/doi:{doi}");
    let mut public = HashSet::new();
    if let Ok(page) = http
        .get("dryad-landing", &landing, "text/html", 2 * crate::http::MIB)
        .await
    {
        if page.url.eq_ignore_ascii_case(&landing) {
            let dom = dom_query::Document::from(String::from_utf8_lossy(&page.bytes).as_ref());
            for a in dom
                .select("a[href^='/downloads/file_stream/']")
                .nodes()
                .iter()
                .take(256)
            {
                if let Some(href) = a.attr("href") {
                    public.insert(href.to_string());
                }
            }
        }
    }
    let mut result = Vec::new();
    let mut next = Some(format!("{version}/files"));
    for _ in 0..MAX_DRYAD_PAGES {
        let Some(url) = next.take().filter(|value| is_dryad_api_url(value)) else {
            break;
        };
        let Ok(payload) = http.json("dryad", &url).await else {
            break;
        };
        if let Some(files) = payload
            .pointer("/_embedded/stash:files")
            .and_then(Value::as_array)
        {
            for file in files {
                if result.len() >= MAX_FILES
                    || file
                        .get("status")
                        .and_then(Value::as_str)
                        .is_some_and(|status| status.eq_ignore_ascii_case("deleted"))
                {
                    continue;
                }
                let Some(path) = file
                    .pointer("/_links/stash:download/href")
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                let Some(url) =
                    absolute("https://datadryad.org", path).filter(|value| file_url(value))
                else {
                    continue;
                };
                let url = path
                    .strip_prefix("/api/v2/files/")
                    .and_then(|s| s.strip_suffix("/download"))
                    .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                    .map(|id| format!("/downloads/file_stream/{id}"))
                    .filter(|p| public.contains(p))
                    .map(|p| format!("https://datadryad.org{p}"))
                    .unwrap_or(url);
                result.push((
                    url,
                    file.get("path").and_then(Value::as_str).map(str::to_string),
                ));
            }
        }
        next = payload
            .pointer("/_links/next/href")
            .and_then(Value::as_str)
            .and_then(|value| absolute("https://datadryad.org", value));
        if next.is_none() {
            break;
        }
    }
    result
}

async fn dataverse(http: &mut Session, doi: &str) -> Vec<(String, Option<String>)> {
    if !valid_dataverse_doi(doi) {
        return Vec::new();
    }
    let persistent_id = crate::encode(&format!("doi:{doi}"));
    let url = format!(
        "https://dataverse.harvard.edu/api/datasets/:persistentId/?persistentId={persistent_id}"
    );
    let Ok(payload) = http.json("dataverse", &url).await else {
        return Vec::new();
    };
    let Some(files) = payload
        .pointer("/data/latestVersion/files")
        .or_else(|| payload.pointer("/data/files"))
        .or_else(|| payload.get("data"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    files
        .iter()
        .filter_map(|file| {
            if file
                .get("restricted")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                return None;
            }
            let id = file
                .pointer("/dataFile/id")
                .and_then(Value::as_i64)
                .or_else(|| {
                    file.pointer("/dataFile/id")
                        .and_then(Value::as_str)
                        .and_then(|value| value.parse::<i64>().ok())
                })?;
            Some((
                format!("https://dataverse.harvard.edu/api/access/datafile/{id}"),
                file.pointer("/dataFile/filename")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            ))
        })
        .take(MAX_FILES)
        .collect()
}

async fn mendeley(http: &mut Session, doi: &str) -> Vec<(String, Option<String>)> {
    let Some((id, version)) = mendeley_parts(doi) else {
        return Vec::new();
    };
    let base = format!("https://data.mendeley.com/public-api/datasets/{id}");
    let Ok(dataset) = http.json("mendeley", &base).await else {
        return Vec::new();
    };
    if dataset.get("id").and_then(Value::as_str) != Some(id)
        || dataset
            .get("confidential")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return Vec::new();
    }
    let latest = dataset.get("version").and_then(Value::as_u64);
    let requested = version.and_then(|value| value.parse::<u64>().ok());
    if requested.is_none() || requested == latest {
        return files_from_mendeley(dataset.get("files"));
    }

    let Some(version) = version else {
        return Vec::new();
    };
    let files_url = format!(
        "{base}/files?folder_id=root&version={}",
        crate::encode(version)
    );
    let mut files = files_from_mendeley(http.json("mendeley", &files_url).await.ok().as_ref());
    let folders_url = format!("{base}/folders/{version}");
    if let Ok(folders) = http.json("mendeley", &folders_url).await {
        if let Some(folders) = folders.as_array() {
            for folder in folders.iter().take(MAX_MENDELEY_FOLDERS) {
                let Some(folder_id) = folder.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let url = format!(
                    "{base}/files?folder_id={}&version={}",
                    crate::encode(folder_id),
                    crate::encode(version)
                );
                files.extend(files_from_mendeley(
                    http.json("mendeley", &url).await.ok().as_ref(),
                ));
                if files.len() >= MAX_FILES {
                    files.truncate(MAX_FILES);
                    break;
                }
            }
        }
    }
    files.truncate(MAX_FILES);
    files
}

fn mendeley_parts(doi: &str) -> Option<(&str, Option<&str>)> {
    let value = doi.strip_prefix("10.17632/")?;
    let mut parts = value.split('.');
    let id = parts.next()?;
    let version = parts.next();
    (parts.next().is_none() && valid_mendeley_id(id)).then_some((id, version))
}

fn files_from_mendeley(value: Option<&Value>) -> Vec<(String, Option<String>)> {
    value
        .and_then(Value::as_array)
        .map(|files| {
            files
                .iter()
                .filter_map(|file| {
                    let details = file.get("content_details")?;
                    let url = details.get("download_url").and_then(Value::as_str)?;
                    if !file_url(url) {
                        return None;
                    }
                    Some((
                        url.to_string(),
                        file.get("filename")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    ))
                })
                .take(MAX_FILES)
                .collect()
        })
        .unwrap_or_default()
}

async fn pangaea(http: &mut Session, doi: &str) -> Vec<(String, Option<String>)> {
    let Some(number) = doi.strip_prefix("10.1594/pangaea.") else {
        return Vec::new();
    };
    let url = format!("https://doi.pangaea.de/10.1594/PANGAEA.{number}");
    let Ok(payload) = http.json("pangaea", &url).await else {
        return Vec::new();
    };
    if payload.get("isAccessibleForFree").and_then(Value::as_bool) == Some(false) {
        return Vec::new();
    }
    let Some(distribution) = payload.get("distribution") else {
        return Vec::new();
    };
    let entries = distribution
        .as_array()
        .cloned()
        .or_else(|| Some(vec![distribution.clone()]))
        .unwrap_or_default();
    entries
        .iter()
        .filter_map(|entry| {
            let url = entry.get("contentUrl").and_then(Value::as_str)?;
            let format = entry
                .get("encodingFormat")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            if format == "text/html" || !file_url(url) {
                return None;
            }
            let label = Url::parse(url).ok().and_then(|value| {
                value
                    .path_segments()
                    .and_then(|mut segments| segments.next_back())
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            });
            Some((url.to_string(), label))
        })
        .take(MAX_FILES)
        .collect()
}

async fn fourtu(http: &mut Session, doi: &str) -> Vec<(String, Option<String>)> {
    let Some((id, version, legacy)) = fourtu_parts(doi) else {
        return Vec::new();
    };
    let payload = if legacy {
        let url = format!("https://data.4tu.nl/v2/articles?doi={}", crate::encode(doi));
        let Ok(rows) = http.json("fourtu", &url).await else {
            return Vec::new();
        };
        let Some(id) = rows
            .as_array()
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("uuid").or_else(|| row.get("id")))
            .and_then(Value::as_str)
        else {
            return Vec::new();
        };
        let url = format!("https://data.4tu.nl/v2/articles/{id}");
        match http.json("fourtu", &url).await {
            Ok(payload) => payload,
            Err(_) => return Vec::new(),
        }
    } else {
        let url = match version {
            Some(version) => format!("https://data.4tu.nl/v2/articles/{id}/versions/{version}"),
            None => format!("https://data.4tu.nl/v2/articles/{id}"),
        };
        match http.json("fourtu", &url).await {
            Ok(payload) => payload,
            Err(_) => return Vec::new(),
        }
    };
    if payload
        .get("doi")
        .and_then(Value::as_str)
        .and_then(normalize_doi)
        .is_some_and(|actual| doi_family(&actual) != doi_family(doi))
    {
        return Vec::new();
    }
    files_from_figshare(&payload)
}

fn fourtu_parts(doi: &str) -> Option<(&str, Option<&str>, bool)> {
    let value = doi.strip_prefix("10.4121/")?;
    let legacy = value.starts_with("uuid:");
    let value = value.strip_prefix("uuid:").unwrap_or(value);
    let (id, version) = value
        .rsplit_once(".v")
        .filter(|(_, version)| is_ascii_digits(version))
        .map_or((value, None), |(id, version)| (id, Some(version)));
    valid_fourtu_doi(doi).then_some((id, version, legacy))
}

fn absolute(base: &str, path: &str) -> Option<String> {
    let url = Url::parse(base).ok()?.join(path).ok()?;
    is_safe_https(&url).then(|| url.to_string())
}

fn is_osf_listing_url(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    is_safe_https(&url) && url.host_str() == Some("api.osf.io") && url.path().starts_with("/v2/")
}

fn is_dryad_api_url(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    is_safe_https(&url)
        && url
            .host_str()
            .is_some_and(|host| host == "datadryad.org" || host.ends_with(".datadryad.org"))
        && url.path().starts_with("/api/")
}

pub(crate) fn direct_file(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    crate::http::check(&url).is_ok() && data_filename(url.path())
}

fn data_filename(value: &str) -> bool {
    value.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "csv" | "tsv" | "xls" | "xlsx" | "sav" | "dta" | "h5" | "parquet" | "rds"
        )
    })
}

fn file_url(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if !is_safe_https(&url) {
        return false;
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    host == "zenodo.org"
        || host == "www.zenodo.org"
        || is_figshare_host(&host)
        || host == "osf.io"
        || host.ends_with(".osf.io")
        || host == "datadryad.org"
        || host.ends_with(".datadryad.org")
        || host == "dataverse.harvard.edu"
        || host == "data.mendeley.com"
        || host == "doi.pangaea.de"
        || host == "download.pangaea.de"
        || host == "data.4tu.nl"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn direct_data_files_after_many_unrelated_links() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| panic!("No API needed for a direct file"));
        let mut links = vec![Candidate::new(Kind::Figure, "jats", "fig"); MAX_LINKS + 1];
        for url in [
            "https://data.example/study.csv",
            "https://data.example/about",
            "https://localhost/a.csv",
        ] {
            links.push(Candidate::new(Kind::Dataset, "jats", url));
        }
        let files = discover(&mut http, &Record::default(), &links).await;
        assert_eq!(files.len(), 1);
        assert!(files[0].url.ends_with("study.csv"));
    }
    use crate::http::Session;

    #[tokio::test]
    async fn figshare_resource_lookup_excludes_table_snapshots_and_unrelated_works() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            match url.path(){
            "/v2/articles"=>(200,"application/json",br#"[{"id":152356,"defined_type_name":"dataset","doi":"10.1371/journal.pone.0000308","resource_doi":"10.1371/journal.pone.0000308"},{"id":622088,"defined_type_name":"dataset","doi":"10.1371/journal.pone.0000308.t002","resource_doi":"10.1371/journal.pone.0000308"},{"id":99,"defined_type_name":"dataset","doi":"10.1371/journal.pone.0000308","resource_doi":"10.1371/other"}]"#),
            "/v2/articles/152356"=>(200,"application/json",br#"{"id":152356,"defined_type_name":"dataset","doi":"10.1371/journal.pone.0000308","resource_doi":"10.1371/journal.pone.0000308","files":[{"name":"Data_S1.xls","download_url":"https://ndownloader.figshare.com/files/468789"},{"name":"Text_S1.doc","download_url":"https://ndownloader.figshare.com/files/468387"}]}"#),
            _=>panic!("not article data")
        }
        });
        let links = figshare_article_data(&mut http, "10.1371/journal.pone.0000308").await;
        assert_eq!(links.len(), 1);
        assert!(links[0].url.ends_with("/468789"));
    }

    #[tokio::test]
    async fn dryad_public_links_must_be_in_the_versioned_deposit() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            match url.path(){
            "/dataset/doi:10.5061/dryad.h44j0zpwg"=>(200,"text/html",br#"<a href="/downloads/file_stream/4572540">data</a><a href="/downloads/file_stream/999">other</a>"#),
            "/api/v2/versions/421461/files"=>(200,"application/json",br#"{"_embedded":{"stash:files":[{"path":"G9_Metadata.csv","_links":{"stash:download":{"href":"/api/v2/files/4572540/download"}}}]}}"#),
            _=>(200,"application/json",br#"{"identifier":"doi:10.5061/dryad.h44j0zpwg","_links":{"stash:version":{"href":"/api/v2/versions/421461"}}}"#),
        }
        });
        let links = dryad(&mut http, "10.5061/dryad.h44j0zpwg").await;
        assert_eq!(links.len(), 1);
        assert!(links[0].0.ends_with("/downloads/file_stream/4572540"));
        assert!(dryad(&mut http, "10.5061/dryad.other").await.is_empty());
    }

    #[tokio::test]
    async fn a_repository_pdf_is_not_interchangeable_with_a_linked_supplement() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| {
            (200,"application/json",br#"{"files":[{"key":"supplementary.pdf","links":{"self":"https://zenodo.org/api/files/123/s.pdf"}},{"key":"paper.pdf","links":{"self":"https://zenodo.org/api/files/123/p.pdf"}},{"key":"data.csv","links":{"self":"https://zenodo.org/api/files/123/data.csv"}}]}"#)
        });
        let record = crate::parse_identifier("10.5281/zenodo.123").unwrap();
        let files = own_files(&mut http, &record, true, true, true).await;
        assert_eq!(
            files.iter().map(|f| f.kind).collect::<Vec<_>>(),
            [Kind::Supplement, Kind::Pdf, Kind::Dataset]
        );
        let linked = discover(
            &mut http,
            &Record::default(),
            &[Candidate::new(
                Kind::Dataset,
                "jats",
                "https://zenodo.org/records/123",
            )],
        )
        .await;
        assert!(!linked.is_empty() && linked.iter().all(|l| l.kind == Kind::Dataset));
    }

    #[test]
    fn normalizes_repository_dois_and_rejects_guesses() {
        assert_eq!(
            normalize_doi("https://doi.org/10.5281/Zenodo.42"),
            Some("10.5281/zenodo.42".into())
        );
        assert_eq!(
            repository_deposit("10.31234/osf.io/abcde").map(|deposit| deposit.id),
            Some("abcde".into())
        );
        assert!(repository_deposit("10.5061/dryad.ABC").is_some());
        assert!(repository_deposit("10.7910/dvn/ABC").is_some());
        assert!(repository_deposit("10.2307/40001").is_none());
        assert!(repository_deposit("https://example.com/articles/12345").is_none());
        assert!(repository_deposit("https://figshare.com/articles/data/12345").is_some());
        assert!(repository_deposit("https://figshare.com/collections/data/12345").is_some());
        assert!(repository_deposit("10.17632/abcdefgh.1").is_some());
        assert!(repository_deposit("10.1594/PANGAEA.962980").is_some());
        assert!(repository_deposit("10.4121/2702bc54-def0-4daf-8cd0-7f8e85453616.v1").is_some());
        assert!(
            repository_deposit("https://datadryad.org/stash/dataset/doi:10.5061/dryad.abc123")
                .is_some()
        );
        assert!(repository_deposit(
            "https://dataverse.harvard.edu/dataset.xhtml?persistentId=doi%3A10.7910%2FDVN%2FABC"
        )
        .is_some());
    }

    #[test]
    fn only_supplement_relations_claim_ownership() {
        let attributes = serde_json::json!({
            "types": {"resourceTypeGeneral": "Dataset"},
            "relatedIdentifiers": [{
                "relationType": "IsDerivedFrom",
                "relatedIdentifier": "10.1/paper"
            }]
        });
        assert!(!claims_article(&attributes, "10.1/paper"));
        let attributes = serde_json::json!({
            "types": {"resourceTypeGeneral": "Dataset"},
            "relatedIdentifiers": [{
                "relationType": "IsSupplementTo",
                "relatedIdentifier": "https://doi.org/10.1/PAPER"
            }]
        });
        assert!(claims_article(&attributes, "10.1/paper"));
        let mut si = attributes;
        si["types"]["resourceTypeGeneral"] = serde_json::json!("JournalArticle");
        si["doi"] = serde_json::json!("10.6084/m9.figshare.123456");
        assert!(claims_article(&si, "10.1/paper"));
        si["doi"] = serde_json::json!("10.1234/other");
        assert!(!claims_article(&si, "10.1/paper"));
    }

    #[test]
    fn rejects_non_https_and_untrusted_file_urls() {
        assert!(!file_url("http://zenodo.org/api/files/a"));
        assert!(!file_url("https://evilfigshare.com/files/a"));
        assert!(!file_url("https://example.test/data.zip"));
        assert!(file_url("https://zenodo.org/api/files/a/data.zip"));
        assert!(file_url("https://ndownloader.figshare.com/files/1"));
    }

    #[tokio::test]
    async fn osf_walks_registration_providers_and_nested_folders_once() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            assert_eq!(url.domain(), Some("api.osf.io"));
            let body:&[u8]=match url.path() {
                "/v2/guids/abcde/" => br#"{"data":{"relationships":{"files":{"links":{"related":{"href":"https://api.osf.io/v2/registrations/abcde/files/"}}}}}}"#,
                "/v2/registrations/abcde/files/"=>br#"{"data":[{"relationships":{"files":{"links":{"related":{"href":"https://api.osf.io/v2/registrations/abcde/files/provider/"}}}}}]}"#,
                "/v2/registrations/abcde/files/provider/"=>br#"{"data":[
                    {"attributes":{"kind":"folder"},"relationships":{"files":{"links":{"related":{"href":"https://api.osf.io/v2/registrations/abcde/files/provider/sub/"}}}}},
                    {"attributes":{"kind":"folder"},"relationships":{"files":{"links":{"related":{"href":"https://other.example/v2/files/"}}}}}
                ]}"#,
                "/v2/registrations/abcde/files/provider/sub/"=>br#"{"data":[
                    {"attributes":{"kind":"folder"},"links":{"related":"https://api.osf.io/v2/registrations/abcde/files/provider/"}},
                    {"attributes":{"kind":"file","name":"readings.csv"},"links":{"download":"https://osf.io/abcde/download/"}}
                ]}"#,
                _=>panic!("Unexpected OSF request: {url}"),
            };
            (200, "application/json", body)
        });
        assert_eq!(
            osf(&mut http, "abcde").await,
            vec![(
                "https://osf.io/abcde/download/".to_owned(),
                Some("readings.csv".to_owned())
            )]
        );
        assert_eq!(http.attempts.len(), 4);
    }

    #[tokio::test]
    async fn resolves_real_shaped_deposit_files_without_live_requests() {
        fn replay(url: &Url) -> (u16, &'static str, &'static [u8]) {
            match url.as_str() {
                "https://zenodo.org/api/records/12345" => (
                    200,
                    "application/json",
                    br#"{"files":[{"key":"analysis.csv","links":{"self":"https://zenodo.org/api/records/12345/files/analysis.csv"}}]}"#,
                ),
                "https://api.figshare.com/v2/articles/67890" => (
                    200,
                    "application/json",
                    br#"{"files":[{"name":"data set.csv","download_url":"https://ndownloader.figshare.com/files/67890"},{"name":"landing","download_url":"https://figshare.com/articles/other/1","is_link_only":true}]}"#,
                ),
                "https://api.osf.io/v2/nodes/abcde/files/osfstorage/" => (
                    200,
                    "application/json",
                    br#"{"data":[{"attributes":{"kind":"file","name":"results.csv"},"links":{"download":"https://osf.io/download/abcde/results.csv"}}]}"#,
                ),
                _ => (404, "application/json", br#"{}"#),
            }
        }

        let mut http = Session::new().expect("client");
        http.replay = Some(replay);
        let links = vec![
            Candidate::new(Kind::Dataset, "test", "https://zenodo.org/records/12345"),
            Candidate::new(
                Kind::Dataset,
                "test",
                "https://figshare.com/articles/data/67890",
            ),
            Candidate::new(Kind::Dataset, "test", "https://osf.io/abcde"),
        ];
        let files = discover(&mut http, &Record::default(), &links).await;
        assert_eq!(
            files
                .iter()
                .map(|file| file.url.as_str())
                .collect::<Vec<_>>(),
            vec![
                "https://zenodo.org/api/records/12345/files/analysis.csv",
                "https://ndownloader.figshare.com/files/67890",
                "https://osf.io/download/abcde/results.csv",
            ]
        );
    }

    #[tokio::test]
    async fn excludes_a_datacite_deposit_for_the_wrong_article() {
        fn replay(url: &Url) -> (u16, &'static str, &'static [u8]) {
            if url.host_str() == Some("api.datacite.org") && url.path() == "/dois" {
                return (
                    200,
                    "application/json",
                    br#"{"data":[{"attributes":{"doi":"10.5281/zenodo.777","types":{"resourceTypeGeneral":"Dataset"},"relatedIdentifiers":[{"relationType":"IsSupplementTo","relatedIdentifier":"10.9999/wrong"}]}},{"attributes":{"doi":"10.5281/zenodo.778","types":{"resourceTypeGeneral":"Dataset"},"relatedIdentifiers":[{"relationType":"IsSupplementTo","relatedIdentifier":"10.1000/article"}]}}]}"#,
                );
            }
            if url.as_str() == "https://zenodo.org/api/records/778" {
                return (
                    200,
                    "application/json",
                    br#"{"files":[{"key":"related.csv","links":{"self":"https://zenodo.org/api/records/778/files/related.csv"}}]}"#,
                );
            }
            (404, "application/json", br#"{}"#)
        }

        let mut http = Session::new().expect("client");
        http.replay = Some(replay);
        let record = Record {
            doi: Some("10.1000/article".into()),
            ..Record::default()
        };
        let files = discover(&mut http, &record, &[]).await;
        assert_eq!(files.len(), 1);
        assert_eq!(
            files[0].url,
            "https://zenodo.org/api/records/778/files/related.csv"
        );
        let attempts = serde_json::to_string(&http.attempts).unwrap();
        assert!(!attempts.contains("/records/777"));
        assert_eq!(attempts.matches("/records/778").count(), 1);
    }

    #[tokio::test]
    async fn resolves_additional_public_repository_apis_without_live_requests() {
        fn replay(url: &Url) -> (u16, &'static str, &'static [u8]) {
            match (url.host_str(), url.path()) {
                (Some("data.mendeley.com"), "/public-api/datasets/abcdefgh") => (
                    200,
                    "application/json",
                    br#"{"id":"abcdefgh","version":1,"files":[{"filename":"table.csv","content_details":{"download_url":"https://data.mendeley.com/public-files/datasets/abcdefgh/files/1/file_downloaded"}}]}"#,
                ),
                (Some("doi.pangaea.de"), "/10.1594/PANGAEA.962980") => (
                    200,
                    "application/json",
                    br#"{"isAccessibleForFree":true,"distribution":[{"contentUrl":"https://doi.pangaea.de/10.1594/PANGAEA.962980?format=textfile","encodingFormat":"text/tab-separated-values"},{"contentUrl":"https://doi.pangaea.de/10.1594/PANGAEA.962980?format=html","encodingFormat":"text/html"}]}"#,
                ),
                (Some("data.4tu.nl"), "/v2/articles/2702bc54-def0-4daf-8cd0-7f8e85453616/versions/1") => (
                    200,
                    "application/json",
                    br#"{"doi":"10.4121/2702bc54-def0-4daf-8cd0-7f8e85453616.v1","files":[{"name":"archive.zip","download_url":"https://data.4tu.nl/file/1"}]}"#,
                ),
                (Some("dataverse.harvard.edu"), "/api/datasets/:persistentId/") => (
                    200,
                    "application/json",
                    br#"{"data":{"latestVersion":{"files":[{"dataFile":{"id":42,"filename":"data.csv"}}]}}}"#,
                ),
                _ => (404, "application/json", br#"{}"#),
            }
        }

        let mut http = Session::new().expect("client");
        http.replay = Some(replay);
        let links = vec![
            Candidate::new(Kind::Dataset, "test", "10.17632/abcdefgh.1"),
            Candidate::new(Kind::Dataset, "test", "10.1594/PANGAEA.962980"),
            Candidate::new(
                Kind::Dataset,
                "test",
                "10.4121/2702bc54-def0-4daf-8cd0-7f8e85453616.v1",
            ),
            Candidate::new(Kind::Dataset, "test", "10.7910/dvn/ABC"),
        ];
        let files = discover(&mut http, &Record::default(), &links).await;
        assert_eq!(files.len(), 4);
        assert!(files
            .iter()
            .any(|file| file.url.ends_with("table.csv") || file.url.contains("format=textfile")));
        assert!(files
            .iter()
            .any(|file| file.url == "https://data.4tu.nl/file/1"));
        assert!(files.iter().any(|file| file.url.ends_with("/datafile/42")));
    }

    #[test]
    fn encodes_repository_identifiers_in_api_urls() {
        let doi = "10.7910/dvn/AB-CD";
        assert!(valid_dataverse_doi(doi));
        let encoded = crate::encode(&format!("doi:{doi}"));
        assert_eq!(encoded, "doi%3A10.7910%2Fdvn%2FAB-CD");
    }
}
