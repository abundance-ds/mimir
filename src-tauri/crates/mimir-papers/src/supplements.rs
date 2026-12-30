use std::collections::{HashMap, HashSet};

use roxmltree::Document as XmlDocument;
use serde_json::Value;
use url::Url;

use crate::http::Session;
use crate::{Candidate, Kind, Record};

mod related;
pub(crate) async fn listings(
    http: &mut Session,
    record: &Record,
    links: &[Candidate],
    media: &mut Vec<Candidate>,
) {
    let individual =
        |link: &Candidate| link.kind == Kind::Supplement && link.source != "europepmc_supplements";
    if !media.iter().any(individual) {
        media.extend(crate::archives::publisher_files(http, record, links).await);
    }
    related::related(http, record, media).await;
    if !media.iter().any(individual) {
        media.extend(crate::archives::supplements(http, record, links).await);
    }
    media.sort_by_key(|file| file.source == "europepmc_supplements");
}

const EPMC_SUPPLEMENTS: &str =
    "https://www.ebi.ac.uk/europepmc/webservices/rest/{}/supplementaryFiles?includeInlineImage=no";
const PMC_S3: &str = "https://pmc-oa-opendata.s3.amazonaws.com";
const APA_SUPPLEMENT: &str = "https://supp.apa.org/psycarticles/supplemental/{0}/{0}_supp.html";
const MAX_S3_FILES: usize = 96;
const MAX_ELSEVIER_FILES: usize = 40;
const MAX_PUBLISHER_FILES: usize = 40;

pub(crate) async fn discover(
    http: &mut Session,
    record: &Record,
    links: &[Candidate],
    pmc_version: Option<&str>,
    preprint: Option<&crate::structured::Preprint>,
) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let declared = declared_assets(links);

    for link in links {
        let mut link = link.clone();
        if matches!(link.kind, Kind::Html | Kind::Xml)
            && (link.source == "jats" || link.source == "publisher")
        {
            if looks_like_supplement(&link.url) {
                link.kind = Kind::Supplement;
            } else if looks_like_figure(&link.url) {
                link.kind = Kind::Figure;
            }
        }
        if matches!(link.kind, Kind::Supplement | Kind::Figure) {
            push(&mut out, &mut seen, link);
        }
    }

    if let Some(number) = record.pmcid.as_deref().and_then(pmc_number) {
        let epmc = EPMC_SUPPLEMENTS.replace("{}", &format!("PMC{number}"));
        push(
            &mut out,
            &mut seen,
            Candidate::new(Kind::Supplement, "europepmc_supplements", epmc),
        );
        if let Some(version) = pmc_version {
            discover_pmc_s3(http, &number, version, &declared, &mut out, &mut seen).await;
        }
    }

    if let Some(doi) = record.doi.as_deref() {
        let lower = doi.to_ascii_lowercase();
        if lower.starts_with("10.1016/") {
            discover_elsevier(http, doi, links, &mut out, &mut seen).await;
        }
        if let Some(p) = preprint {
            discover_preprint(http, doi, p, &mut out, &mut seen).await;
        }
        if lower.starts_with("10.1037/") {
            discover_apa(http, doi, &mut out, &mut seen).await;
        }
        discover_plos(doi, &declared, &mut out, &mut seen);
    }

    // Prefer versioned individual files to an aggregate fallback archive.
    out.sort_by_key(|file| match file.source.as_str() {
        "pmc_s3" => 0,
        "europepmc_supplements" => 2,
        _ => 1,
    });
    out
}

// PLOS identifies the same supplement by a DOI query on the journal site
// and by its basename in the PMC mirror. Keep both routes for failover.
pub(crate) fn asset_key(file: &Candidate) -> String {
    if file.kind == Kind::Figure && (file.source == "pmc_s3" || file.source == "pmc-blob") {
        if let Some(key) = name_keys(&file.url).pop() {
            return format!("pmc:{key}");
        }
    }
    if file.kind == Kind::Supplement {
        let name = match file.source.as_str() {
            "pmc_s3" => Some(basename(&file.url)),
            _ => Url::parse(&file.url)
                .ok()
                .filter(|url| url.host_str() == Some("journals.plos.org"))
                .and_then(|url| {
                    url.query_pairs()
                        .find(|(k, _)| k == "id")
                        .map(|(_, v)| v.to_ascii_lowercase())
                })
                .and_then(|id| id.strip_prefix("10.1371/journal.").map(str::to_owned)),
        };
        if let Some(name) = name {
            let mut fields = name.split('.');
            if let (Some(journal), Some(article), Some(suffix)) =
                (fields.next(), fields.next(), fields.next())
            {
                if journal.starts_with('p')
                    && article.len() >= 5
                    && article.bytes().all(|b| b.is_ascii_digit())
                    && suffix.starts_with('s')
                    && suffix.len() >= 4
                    && suffix[1..].bytes().all(|b| b.is_ascii_digit())
                {
                    return format!("plos:{journal}.{article}.{suffix}");
                }
            }
        }
    }
    file.url.clone()
}

// A single listing supplies the version for XML, PDF and all media.
pub(crate) async fn pmc_version(http: &mut Session, record: &Record) -> Option<String> {
    let number = pmc_number(record.pmcid.as_deref()?)?;
    let versions_url = format!("{PMC_S3}/?list-type=2&prefix=PMC{number}.&delimiter=/");
    let response = http
        .get("pmc_s3", &versions_url, "application/xml", 256 * 1024)
        .await
        .ok()?;
    latest_version(&response.bytes, &number)
}

pub(crate) fn renditions(pmcid: &str, version: &str) -> Vec<Candidate> {
    let name = format!("{pmcid}.{version}");
    [(Kind::Xml, "xml"), (Kind::Pdf, "pdf")]
        .into_iter()
        .map(|(kind, extension)| {
            let mut file = Candidate::new(
                kind,
                "pmc_s3",
                format!("{PMC_S3}/{name}/{name}.{extension}"),
            );
            file.version = Some(version.into());
            file
        })
        .collect()
}

async fn discover_pmc_s3(
    http: &mut Session,
    number: &str,
    version: &str,
    declared: &HashMap<String, Kind>,
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
) {
    let metadata_url = format!("{PMC_S3}/metadata/PMC{number}.{version}.json");
    let Ok(metadata) = http.json("pmc_s3", &metadata_url).await else {
        return;
    };
    if !pmc_metadata_matches(&metadata, number, version) {
        return;
    }
    let own = own_object_names(&metadata, number, version);
    let Some(media) = metadata.get("media_urls").and_then(Value::as_array) else {
        return;
    };

    for value in media.iter().take(MAX_S3_FILES) {
        let Some(raw) = media_url(value) else {
            continue;
        };
        let Some(key) = s3_key(raw) else { continue };
        let name = basename(key);
        if !key.starts_with(&format!("PMC{number}.{version}/"))
            || name.is_empty()
            || own.contains(&name)
        {
            continue;
        }

        let kind = match declared_kind(declared, &name) {
            Some(kind) => kind,
            None if looks_like_supplement(&name) => Kind::Supplement,
            None if looks_like_figure(&name) => Kind::Figure,
            // Table snapshots, icons and inline equations are not supplements.
            None if image_name(&name) => continue,
            None => Kind::Supplement,
        };
        let mut candidate = Candidate::new(kind, "pmc_s3", format!("{PMC_S3}/{key}"));
        candidate.version = Some(version.into());
        if let Some(license) = metadata.get("license_code").and_then(Value::as_str) {
            candidate.license = Some(license.to_owned());
        }
        push(out, seen, candidate);
    }
}

/// Resolve extensionless JATS graphic hrefs against the article page when
/// individual S3 objects are missing. Never take table snapshots, thumbnails
/// from citations, or a blob belonging to another PMCID.
pub(crate) async fn pmc_figures(
    http: &mut Session,
    record: &Record,
    links: &[Candidate],
    media: &mut Vec<Candidate>,
) {
    let Some(number) = record.pmcid.as_deref().and_then(pmc_number) else {
        return;
    };
    let served = declared_assets(media);
    let unresolved = links
        .iter()
        .filter(|l| l.kind == Kind::Figure && declared_kind(&served, &l.url).is_none())
        .collect::<Vec<_>>();
    let declared = links.iter().any(|l| l.kind == Kind::Figure);
    if unresolved.is_empty() && (declared || media.iter().any(|l| l.kind == Kind::Figure)) {
        return;
    }
    let page = format!("https://pmc.ncbi.nlm.nih.gov/articles/PMC{number}/");
    let Ok(reply) = http
        .get("pmc-figures", &page, "text/html", 10 * crate::http::MIB)
        .await
    else {
        return;
    };
    if crate::http::public_url(&reply.url) != page {
        return;
    }
    let dom = dom_query::Document::from(String::from_utf8_lossy(&reply.bytes).as_ref());
    let mut seen = HashSet::new();
    for img in dom
        .select(if declared {
            "img[src]"
        } else {
            "figure img[src]"
        })
        .nodes()
    {
        let Some(src) = img.attr("src") else {
            continue;
        };
        let Ok(url) = Url::parse(&src) else {
            continue;
        };
        if url.host_str() != Some("cdn.ncbi.nlm.nih.gov")
            || url.query().is_some()
            || !url.path().starts_with("/pmc/blobs/")
            || url.path_segments().and_then(|mut p| p.nth(3)) != Some(&number)
            || !image_name(&basename(&src))
        {
            continue;
        }
        let key = name_keys(&src).pop().unwrap_or_default();
        if (declared && !unresolved.iter().any(|l| name_keys(&l.url).contains(&key)))
            || !seen.insert(key)
        {
            continue;
        }
        if crate::http::check(&url).is_ok() {
            let mut image = Candidate::new(Kind::Figure, "pmc-blob", url);
            image.label = Some("PMC rendered figure".into());
            media.push(image);
        }
        if seen.len() >= MAX_S3_FILES {
            break;
        }
    }
}

async fn discover_elsevier(
    http: &mut Session,
    doi: &str,
    links: &[Candidate],
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
) {
    // Crossref and publisher links often expose the PII even when the DOI form
    // of the object API is slow or stale. Try it first, then the authoritative
    // DOI route. Both routes are article-scoped by the requested identifier.
    let mut routes = Vec::new();
    for link in links {
        if !matches!(
            link.source.as_str(),
            "jats" | "publisher" | "crossref" | "doi" | "europe-pmc"
        ) {
            continue;
        }
        if let Some(pii) = elsevier_pii(&link.url) {
            let url = format!("https://api.elsevier.com/content/object/pii/{pii}");
            if !routes.contains(&url) {
                routes.push(url);
            }
        }
    }
    let doi_url = format!(
        "https://api.elsevier.com/content/object/doi/{}",
        crate::encode(doi)
    );
    if !routes.contains(&doi_url) {
        routes.push(doi_url);
    }

    for url in routes.into_iter().take(2) {
        let Ok(response) = http
            .get(
                "elsevier_listing",
                &url,
                "application/json",
                4 * 1024 * 1024,
            )
            .await
        else {
            continue;
        };
        if !acceptable(&response.bytes, &response.content_type) {
            continue;
        }
        let Ok(payload) = serde_json::from_slice::<Value>(&response.bytes) else {
            continue;
        };
        if has_api_error(&payload) {
            continue;
        }

        let before = out.len();
        for choice in elsevier_choices(&payload)
            .into_iter()
            .take(MAX_ELSEVIER_FILES)
        {
            let kind = match choice
                .get("@type")
                .or_else(|| choice.get("type"))
                .and_then(Value::as_str)
            {
                Some(kind) if kind.eq_ignore_ascii_case("application") => Kind::Supplement,
                Some(kind) if kind.eq_ignore_ascii_case("image-downsampled") => Kind::Figure,
                _ => continue,
            };
            let Some(raw) = choice
                .get("$")
                .or_else(|| choice.get("@href"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let Some(url) = safe_file_url(raw) else {
                continue;
            };
            let reference = choice
                .get("@ref")
                .or_else(|| choice.get("ref"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or("supplement");
            let mut candidate = Candidate::new(kind, "elsevier_objects", url);
            candidate.label = Some(reference.to_owned());
            push(out, seen, candidate);
        }
        // Do not pay for the DOI fallback after a valid PII manifest listed
        // something. An empty but valid manifest is different from an error and
        // should not trigger a second request either.
        if out.len() > before {
            return;
        }
    }
}

pub(super) fn elsevier_pii(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    for marker in ["/pii/", "pii:", "1-s2.0-"] {
        let Some(start) = lower.find(marker) else {
            continue;
        };
        let start = start + marker.len();
        let tail = &value[start..];
        let token = tail
            .split(['/', '?', '#', '&', '%'])
            .next()
            .unwrap_or_default();
        if token.len() == 17
            && token.as_bytes()[0].eq_ignore_ascii_case(&b'S')
            && token.as_bytes()[1..16].iter().all(u8::is_ascii_digit)
            && token.as_bytes()[16].is_ascii_alphanumeric()
        {
            return Some(token.to_ascii_uppercase());
        }
    }
    None
}

async fn discover_preprint(
    http: &mut Session,
    doi: &str,
    preprint: &crate::structured::Preprint,
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
) {
    let (server, version) = (preprint.server, preprint.version);
    let page_url =
        format!("https://www.{server}.org/content/{doi}v{version}.supplementary-material");
    let Ok(response) = http
        .get(
            "preprint_supplements",
            &page_url,
            "text/html",
            2 * 1024 * 1024,
        )
        .await
    else {
        return;
    };
    if !owned_preprint_page(&response.url, server, doi) {
        return;
    }
    for raw in hrefs(&response.bytes).into_iter().take(MAX_PUBLISHER_FILES) {
        let Ok(url) = Url::parse(&response.url).and_then(|base| base.join(&raw)) else {
            continue;
        };
        if !owned_preprint_file(&url, server, doi) {
            continue;
        }
        let mut candidate = Candidate::new(Kind::Supplement, "preprint_supplements", url);
        candidate.version = Some(format!("v{version}"));
        push(out, seen, candidate);
    }
}

async fn discover_apa(
    http: &mut Session,
    doi: &str,
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
) {
    let code = doi.rsplit('/').next().unwrap_or_default();
    if code.is_empty()
        || code.len() > 80
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return;
    }
    let page_url = APA_SUPPLEMENT.replace("{0}", &code.to_ascii_lowercase());
    let Ok(response) = http
        .get("apa_supplemental", &page_url, "text/html", 2 * 1024 * 1024)
        .await
    else {
        return;
    };
    let Some(base) = Url::parse(&response.url).ok() else {
        return;
    };
    let prefix = format!("/psycarticles/supplemental/{}/", code.to_ascii_lowercase());
    if base.host_str() != Some("supp.apa.org") || !base.path().starts_with(&prefix) {
        return;
    }
    for raw in hrefs(&response.bytes).into_iter().take(MAX_PUBLISHER_FILES) {
        let Ok(url) = base.join(&raw) else { continue };
        if url.host_str() != Some("supp.apa.org")
            || !url.path().starts_with(&prefix)
            || is_web_page(&url)
        {
            continue;
        }
        push(
            out,
            seen,
            Candidate::new(Kind::Supplement, "apa_supplemental", url.to_string()),
        );
    }
}

pub(super) fn hrefs(bytes: &[u8]) -> Vec<String> {
    static HREF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?is)(?:href|src)\s*=\s*[\"']([^\"']+)"#).unwrap()
    });
    HREF.captures_iter(&String::from_utf8_lossy(bytes))
        .filter_map(|capture| capture.get(1).map(|value| value.as_str().to_owned()))
        .filter(|value| !value.is_empty() && !value.starts_with('#'))
        .take(MAX_PUBLISHER_FILES * 2)
        .collect()
}

fn owned_preprint_page(value: &str, server: &str, doi: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let host = format!("www.{server}.org");
    url.host_str() == Some(host.as_str())
        && url.path().contains("/content/")
        && url.as_str().to_ascii_lowercase().contains(doi)
}

fn owned_preprint_file(url: &Url, server: &str, doi: &str) -> bool {
    let host = format!("www.{server}.org");
    url.host_str() == Some(host.as_str())
        && url.path().contains("/content/")
        && url.path().contains("/DC")
        && url.path().to_ascii_lowercase().contains("/media-")
        && url.as_str().to_ascii_lowercase().contains(doi)
}

fn is_web_page(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    path.ends_with(".html") || path.ends_with(".htm") || path.ends_with("/")
}

fn discover_plos(
    doi: &str,
    declared: &HashMap<String, Kind>,
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
) {
    let Some(slug) = crate::publisher::plos_slug(&doi.to_ascii_lowercase()) else {
        return;
    };
    let article_id = doi.rsplit('.').next().unwrap_or_default();
    if article_id.is_empty() {
        return;
    }

    let mut suffixes = declared
        .keys()
        .filter_map(|name| {
            let marker = name.find(".s")?;
            let suffix = &name[marker + 1..];
            let suffix = suffix.split('.').next()?;
            (suffix.len() >= 4
                && suffix.starts_with('s')
                && suffix[1..].bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| suffix.to_owned())
        })
        .collect::<Vec<_>>();
    suffixes.sort();
    suffixes.dedup();
    for suffix in suffixes {
        let url = format!(
            "https://journals.plos.org/{slug}/article/file?id={}&type=supplementary",
            crate::encode(&format!("{doi}.{suffix}"))
        );
        let mut candidate = Candidate::new(Kind::Supplement, "plos", url);
        candidate.label = Some(format!("{article_id}.{suffix}"));
        push(out, seen, candidate);
    }
}

pub(crate) fn acceptable(bytes: &[u8], content_type: &str) -> bool {
    if bytes.is_empty() || denial_page(bytes) {
        return false;
    }
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if mime == "text/html" || mime == "application/xhtml+xml" || looks_like_html(bytes) {
        return false;
    }
    if structured_error(bytes, &mime) {
        return false;
    }

    let textual = mime.starts_with("text/")
        || mime == "application/json"
        || mime == "application/xml"
        || mime == "text/xml"
        || mime.ends_with("+json")
        || mime.ends_with("+xml");
    if textual {
        return std::str::from_utf8(bytes).is_ok();
    }
    if recognised_magic(bytes) {
        return true;
    }
    !bytes.iter().take(4096).any(|byte| *byte == 0)
        && std::str::from_utf8(bytes).is_ok()
        && !looks_like_markup(bytes)
}

fn declared_assets(links: &[Candidate]) -> HashMap<String, Kind> {
    let mut declared = HashMap::new();
    for link in links {
        if !matches!(link.kind, Kind::Supplement | Kind::Figure) {
            continue;
        }
        for key in name_keys(&link.url) {
            declared.entry(key).or_insert(link.kind);
        }
    }
    declared
}

fn declared_kind(declared: &HashMap<String, Kind>, name: &str) -> Option<Kind> {
    name_keys(name)
        .into_iter()
        .find_map(|key| declared.get(&key).copied())
}

fn name_keys(value: &str) -> Vec<String> {
    let name = basename(value);
    if name.is_empty() {
        return Vec::new();
    }
    let mut keys = vec![name.clone()];
    if let Some((stem, extension)) = name.rsplit_once('.') {
        if is_file_extension(extension) {
            keys.push(stem.to_owned());
        }
    }
    keys
}

fn is_file_extension(value: &str) -> bool {
    matches!(
        value,
        "pdf"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "csv"
            | "tsv"
            | "txt"
            | "xml"
            | "json"
            | "zip"
            | "gz"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "tif"
            | "tiff"
            | "svg"
            | "eps"
            | "bmp"
            | "webp"
            | "mp4"
            | "mov"
    )
}

fn pmc_metadata_matches(metadata: &Value, number: &str, version: &str) -> bool {
    let expected_pmcid = format!("PMC{number}");
    if let Some(pmcid) = metadata
        .get("pmcid")
        .or_else(|| metadata.get("id"))
        .and_then(Value::as_str)
    {
        if !pmcid.eq_ignore_ascii_case(&expected_pmcid) {
            return false;
        }
    }
    if let Some(found) = metadata.get("version").and_then(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .or_else(|| value.as_u64().map(|number| number.to_string()))
            .or_else(|| {
                value.as_f64().and_then(|number| {
                    (number.is_finite() && number >= 0.0 && number.fract() == 0.0)
                        .then(|| format!("{number:.0}"))
                })
            })
    }) {
        if found != version {
            return false;
        }
    }
    true
}

fn own_object_names(metadata: &Value, number: &str, version: &str) -> HashSet<String> {
    let mut own = HashSet::from([format!("pmc{number}.{version}.json")]);
    for key in ["pdf_url", "xml_url", "text_url"] {
        if let Some(value) = metadata.get(key).and_then(Value::as_str) {
            own.insert(basename(value));
        }
    }
    if let Some(media) = metadata.get("media_urls").and_then(Value::as_array) {
        for value in media {
            if let Some(raw) = media_url(value) {
                if basename(raw).starts_with(&format!("pmc{number}.")) {
                    own.insert(basename(raw));
                }
            }
        }
    }
    own
}

fn media_url(value: &Value) -> Option<&str> {
    value.as_str().or_else(|| {
        value
            .get("url")
            .or_else(|| value.get("s3_url"))
            .or_else(|| value.get("href"))
            .and_then(Value::as_str)
    })
}

fn elsevier_choices(payload: &Value) -> Vec<&Value> {
    let choices = payload
        .get("object-response")
        .unwrap_or(payload)
        .get("choices")
        .and_then(|value| value.get("choice").or(Some(value)));
    match choices {
        Some(Value::Array(values)) => values.iter().collect(),
        Some(value @ Value::Object(_)) => vec![value],
        _ => Vec::new(),
    }
}

fn has_api_error(payload: &Value) -> bool {
    payload.get("service-error").is_some()
        || payload.get("error-response").is_some()
        || payload.get("error").is_some()
        || payload.get("errors").is_some()
}

fn push(out: &mut Vec<Candidate>, seen: &mut HashSet<String>, mut candidate: Candidate) {
    candidate.url = strip_fragment(&candidate.url);
    if valid_https(&candidate.url) && seen.insert(candidate.url.clone()) {
        out.push(candidate);
    }
}

fn valid_https(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| crate::http::check(&url).is_ok())
}

fn safe_file_url(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if crate::http::check(&url).is_err() {
        return None;
    }
    let host = url.host_str().unwrap_or_default();
    if host != "api.elsevier.com" && host != "ars.els-cdn.com" {
        return None;
    }
    (url.path().contains("/content/object/") || host == "ars.els-cdn.com")
        .then(|| strip_fragment(value))
}

fn strip_fragment(value: &str) -> String {
    let Ok(mut url) = Url::parse(value) else {
        return value.to_owned();
    };
    url.set_fragment(None);
    url.into()
}

fn pmc_number(value: &str) -> Option<String> {
    let value = value.trim();
    let digits = value
        .strip_prefix("PMC")
        .or_else(|| value.strip_prefix("pmc"))
        .unwrap_or(value);
    (!digits.is_empty() && digits.len() <= 16 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.to_owned())
}

fn latest_version(bytes: &[u8], pmcid: &str) -> Option<String> {
    let doc = XmlDocument::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let prefix = format!("PMC{pmcid}.");
    doc.descendants()
        .filter(|node| node.has_tag_name("Prefix"))
        .filter_map(|node| node.text())
        .filter_map(|text| text.trim().strip_prefix(&prefix))
        .filter_map(|text| text.strip_suffix('/'))
        .filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .max_by_key(|text| text.parse::<u64>().unwrap_or(0))
        .map(str::to_owned)
}

fn s3_key(value: &str) -> Option<&str> {
    let key = value
        .strip_prefix("s3://pmc-oa-opendata/")
        .or_else(|| value.strip_prefix("https://pmc-oa-opendata.s3.amazonaws.com/"))?
        .split('?')
        .next()
        .filter(|value| !value.is_empty() && value.len() <= 1024)?;
    (!key.contains("..") && !key.bytes().any(|byte| byte.is_ascii_control())).then_some(key)
}

fn basename(value: &str) -> String {
    value
        .split('?')
        .next()
        .unwrap_or(value)
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn looks_like_supplement(value: &str) -> bool {
    static SUPPLEMENT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?:^|[._-])s\d{2,4}(?:[._-]|$)").unwrap());
    let name = basename(value);
    name.contains("supp")
        || name.contains("support")
        || name.contains("additional")
        || name.contains("appendix")
        || name.contains("mmc")
        || SUPPLEMENT.is_match(&name)
}

fn image_name(name: &str) -> bool {
    [
        ".jpg", ".jpeg", ".png", ".gif", ".tif", ".tiff", ".svg", ".bmp", ".webp",
    ]
    .iter()
    .any(|extension| name.ends_with(extension))
}

fn looks_like_figure(value: &str) -> bool {
    let name = basename(value);
    image_name(&name)
        && (name.contains("fig")
            || name.contains("g00")
            || name.contains("-g")
            || name.contains("_g"))
}

fn denial_page(bytes: &[u8]) -> bool {
    let sample = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    [
        "captcha",
        "access denied",
        "request denied",
        "cloudflare",
        "robot check",
        "enable javascript and cookies",
        "you must be logged in",
    ]
    .iter()
    .any(|marker| sample.contains(marker))
}

fn looks_like_html(bytes: &[u8]) -> bool {
    let sample = String::from_utf8_lossy(&bytes[..bytes.len().min(512)])
        .trim_start()
        .to_ascii_lowercase();
    [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<script",
        "<title",
    ]
    .iter()
    .any(|marker| sample.starts_with(marker))
}

fn looks_like_markup(bytes: &[u8]) -> bool {
    let sample = String::from_utf8_lossy(&bytes[..bytes.len().min(512)])
        .trim_start()
        .to_ascii_lowercase();
    sample.starts_with("<?xml") || sample.starts_with('<')
}

fn structured_error(bytes: &[u8], mime: &str) -> bool {
    let sample = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]).to_ascii_lowercase();
    if sample.contains("<service-error")
        || sample.contains("<error-response")
        || sample.contains("<error>")
        || sample.contains("<attachment-metadata-response")
        || sample.contains("<accessdenied")
        || sample.contains("<nosuchkey")
    {
        return true;
    }
    if mime.ends_with("json") || sample.trim_start().starts_with('{') {
        if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
            return has_api_error(&value) || value.get("attachment-metadata-response").is_some();
        }
    }
    false
}

pub(super) fn image(bytes: &[u8]) -> bool {
    [
        b"\x89PNG".as_slice(),
        b"\xff\xd8\xff",
        b"GIF8",
        b"II*\0",
        b"MM\0*",
        b"BM",
    ]
    .iter()
    .any(|magic| bytes.starts_with(magic))
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

fn recognised_magic(bytes: &[u8]) -> bool {
    image(bytes)
        || [
            b"%PDF-".as_slice(),
            b"PK\x03\x04",
            b"\x1f\x8b",
            b"PAR1",
            b"\x89HDF",
            b"$FL2",
            b"<stata_dta>",
            b"Rar!",
            b"7z\xbc\xaf\x27\x1c",
            b"\xd0\xcf\x11\xe0",
        ]
        .iter()
        .any(|magic| bytes.starts_with(magic))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pmc_replay(url: &Url) -> (u16, &'static str, &'static [u8]) {
        if url
            .query()
            .is_some_and(|query| query.contains("delimiter=/"))
        {
            return (
                200,
                "application/xml",
                br#"<ListBucketResult><CommonPrefixes><Prefix>PMC1817752.1/</Prefix><Prefix>PMC1817752.2/</Prefix></CommonPrefixes></ListBucketResult>"#,
            );
        }
        if url.path().contains("/metadata/") {
            return (
                200,
                "application/json",
                br#"{"license_code":"CC BY","pdf_url":"s3://pmc-oa-opendata/PMC1817752.2/PMC1817752.2.pdf","xml_url":"s3://pmc-oa-opendata/PMC1817752.2/PMC1817752.2.xml","text_url":"s3://pmc-oa-opendata/PMC1817752.2/PMC1817752.2.txt","media_urls":["s3://pmc-oa-opendata/PMC1817752.2/paper.t002.jpg","s3://pmc-oa-opendata/PMC1817752.2/paper.g001.jpg","s3://pmc-oa-opendata/PMC1817752.2/paper.s001.csv"]}"#,
            );
        }
        (
            200,
            "application/xml",
            br#"<ListBucketResult><Contents><Key>PMC1817752.2/paper.s001.csv</Key><Size>12</Size></Contents></ListBucketResult>"#,
        )
    }

    #[tokio::test]
    async fn pmc_blob_filenames_follow_graphics_and_article_identity() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| {
            (200,"text/html",br#"<article>
          <figure><img src="https://cdn.ncbi.nlm.nih.gov/pmc/blobs/0b7c/1817752/abc/pone.0000308.g001.jpg"></figure>
          <figure><img src="https://cdn.ncbi.nlm.nih.gov/pmc/blobs/0b7c/888/def/pone.0000308.g002.jpg"></figure>
          <img src="https://cdn.ncbi.nlm.nih.gov/pmc/blobs/0b7c/1817752/abc/pone.0000308.t001.jpg">
          </article>"#)
        });
        let record = crate::parse_identifier("PMC1817752").unwrap();
        let wanted = |s| Candidate::new(Kind::Figure, "jats", s);
        for links in [
            vec![],
            vec![wanted("pone.0000308.g001.tif"), wanted("pone.0000308.g002")],
        ] {
            let mut media = vec![];
            pmc_figures(&mut http, &record, &links, &mut media).await;
            assert_eq!(media.len(), 1);
            assert!(media[0].url.ends_with("g001.jpg"));
        }
    }

    #[tokio::test]
    async fn maps_jats_names_to_pmc_objects_and_keeps_csv() {
        let mut http = Session::new().unwrap();
        http.replay = Some(pmc_replay);
        let links = [
            Candidate::new(Kind::Figure, "jats", "paper.g001"),
            Candidate::new(Kind::Supplement, "jats", "paper.s001.csv"),
        ];
        let record = Record {
            pmcid: Some("PMC1817752".into()),
            ..Record::default()
        };
        let version = pmc_version(&mut http, &record).await.unwrap();
        assert_eq!(version, "2");
        assert!(renditions("PMC1817752", &version)[1]
            .url
            .ends_with("/PMC1817752.2/PMC1817752.2.pdf"));
        let found = discover(&mut http, &record, &links, Some(&version), None).await;
        assert!(!found.iter().any(|c| c.url.contains("t002")));
        assert!(found.iter().any(|candidate| {
            candidate.kind == Kind::Figure && candidate.url.ends_with("paper.g001.jpg")
        }));
        assert!(found.iter().any(|candidate| {
            candidate.kind == Kind::Supplement && candidate.url.ends_with("paper.s001.csv")
        }));
    }

    #[tokio::test]
    async fn accepts_elsevier_application_objects_without_api_keys() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            if url.host_str() == Some("api.elsevier.com") {
                return (
                    300,
                    "application/json",
                    br#"{"choices":{"choice":[{"@type":"IMAGE-DOWNSAMPLED","$":"https://api.elsevier.com/content/object/x/gr1.jpg"},{"@type":"APPLICATION","@ref":"mmc1","$":"https://api.elsevier.com/content/object/x/mmc1.xlsx"}]}}"#,
                );
            }
            (404, "text/plain", b"missing")
        });
        let found = discover(
            &mut http,
            &Record {
                doi: Some("10.1016/j.example.1".into()),
                ..Record::default()
            },
            &[],
            None,
            None,
        )
        .await;
        assert_eq!(
            found
                .iter()
                .filter(|candidate| candidate.kind == Kind::Supplement)
                .count(),
            1
        );
        assert!(found
            .iter()
            .any(|c| c.kind == Kind::Supplement && c.url.ends_with("mmc1.xlsx")));
        assert!(found
            .iter()
            .any(|c| c.kind == Kind::Figure && c.url.ends_with("gr1.jpg")));
    }

    #[test]
    fn validates_manifest_identity_and_publisher_urls() {
        let metadata = serde_json::json!({"pmcid":"PMC42", "version": 2});
        assert!(pmc_metadata_matches(&metadata, "42", "2"));
        assert!(!pmc_metadata_matches(&metadata, "43", "2"));
        assert!(!pmc_metadata_matches(&metadata, "42", "1"));
        assert_eq!(
            elsevier_pii("https://www.sciencedirect.com/science/article/pii/S0048969719320820"),
            Some("S0048969719320820".into())
        );
        assert!(
            safe_file_url("https://api.elsevier.com/content/object/pii/S1/mmc1.xlsx").is_some()
        );
        assert!(safe_file_url("https://example.org/mmc1.xlsx").is_none());
    }

    #[test]
    fn extracts_only_article_owned_preprint_media_links() {
        let html = br#"
            <a href="/content/biorxiv/early/2024/01/02/10.1101/2024.01.01/DC1/media-1.pdf">ok</a>
            <a href="https://www.biorxiv.org/content/biorxiv/early/2024/01/02/10.9999/other/DC1/media-2.pdf">other</a>
        "#;
        let values = hrefs(html);
        assert_eq!(values.len(), 2);
        let base = Url::parse(
            "https://www.biorxiv.org/content/10.1101/2024.01.01v1.supplementary-material",
        )
        .unwrap();
        let owned = base.join(&values[0]).unwrap();
        assert!(owned_preprint_file(&owned, "biorxiv", "10.1101/2024.01.01"));
        let other = Url::parse(&values[1]).unwrap();
        assert!(!owned_preprint_file(
            &other,
            "biorxiv",
            "10.1101/2024.01.01"
        ));
    }

    #[test]
    fn creates_plos_routes_from_declared_supplements() {
        let links = [Candidate::new(
            Kind::Supplement,
            "jats",
            "pone.0000308.s001.csv",
        )];
        let declared = declared_assets(&links);
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        discover_plos(
            "10.1371/journal.pone.0000308",
            &declared,
            &mut found,
            &mut seen,
        );
        assert_eq!(found.len(), 1);
        assert!(found[0].url.contains("type=supplementary"));
    }

    #[test]
    fn rejects_api_stubs_but_keeps_tables_and_data() {
        assert!(acceptable(b"a,b\n1,2\n", "text/csv"));
        assert!(acceptable(
            b"<?xml version=\"1.0\"?><table><tr/></table>",
            "application/xml"
        ));
        assert!(!acceptable(
            b"<attachment-metadata-response/> ",
            "application/pdf"
        ));
        assert!(!acceptable(b"{\"service-error\":{}}", "application/json"));
        assert!(!acceptable(
            br#"{"attachment-metadata-response":{"coredata":{}}}"#,
            "application/json"
        ));
        assert!(!acceptable(
            b"<html>access denied</html>",
            "application/octet-stream"
        ));
    }

    #[tokio::test]
    async fn returns_only_https_figures() {
        let mut http = Session::new().unwrap();
        let links = [
            Candidate::new(Kind::Figure, "jats", "https://example.org/a.png#x"),
            Candidate::new(Kind::Figure, "jats", "http://example.org/b.png"),
            Candidate::new(Kind::Supplement, "jats", "https://example.org/s001.csv"),
        ];
        let found = discover(&mut http, &Record::default(), &links, None, None)
            .await
            .into_iter()
            .filter(|c| c.kind == Kind::Figure)
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, "https://example.org/a.png");
    }
}
