use std::collections::HashSet;

use serde_json::Value;
use url::Url;

use crate::http::Session;
use crate::{Candidate, Kind, Record};

const IA_LOOKUP: &str = "https://scholar.archive.org/api/fatcat/v2/release/lookup/fulltext";
const CDX: &str = "https://web.archive.org/cdx/search/cdx";
const MAX_CDX_ROWS: usize = 100;
const MAX_FILES: usize = 20;
const MAX_LISTINGS: usize = 2;
const MAX_LISTING_LINKS: usize = 8;
const MAX_METADATA: usize = 2 * 1024 * 1024;

/// Recover a PDF capture from Internet Archive Scholar. The archive is only a
/// discovery service here: the engine downloads and verifies the returned PDF.
pub(crate) async fn papers(http: &mut Session, record: &Record) -> Vec<Candidate> {
    for (field, id) in [("doi", &record.doi), ("pmid", &record.pmid)] {
        let Some(id) = id else {
            continue;
        };
        let mut url = Url::parse(IA_LOOKUP).unwrap();
        url.query_pairs_mut()
            .append_pair("id_type", field)
            .append_pair("id_value", &id.to_ascii_lowercase());
        // Location is the result. Do not fetch a PDF in a metadata request.
        let Ok(response) = http.lookup("ia_scholar", url.as_str(), 8192).await else {
            break;
        };
        if let Some(url) = capture_url(&response.url) {
            return vec![Candidate::new(Kind::Pdf, "ia_scholar", url)];
        }
        // Only a missing release merits a second lookup. A known release
        // without full text gives the same answer for all identifiers.
        if http.attempts.last().and_then(|a| a.status) != Some(404)
            || !serde_json::from_slice::<Value>(&response.bytes)
                .ok()
                .is_some_and(|body| {
                    body["message"]
                        .as_str()
                        .is_some_and(|s| s.to_ascii_lowercase().starts_with("no release found"))
                })
        {
            break;
        }
    }
    Vec::new()
}

/// Inspect a public supplement listing before attempting archive recovery.
pub(crate) async fn publisher_files(
    http: &mut Session,
    record: &Record,
    links: &[Candidate],
) -> Vec<Candidate> {
    let Some(prefix) = prefix(record, links).filter(|p| p.path.starts_with("/doi/suppl/")) else {
        return vec![];
    };
    let Ok(reply) = http
        .get("atypon", &prefix.query, "text/html", MAX_METADATA)
        .await
    else {
        return vec![];
    };
    if !prefix.owns(&reply.url) {
        return vec![];
    }
    listing_links(&reply.bytes, &reply.url)
        .into_iter()
        .filter(|url| prefix.owns(url))
        .map(|url| Candidate::new(Kind::Supplement, "atypon", url))
        .collect()
}

/// List publisher supplements captured by the Wayback CDX index.
pub(crate) async fn supplements(
    http: &mut Session,
    record: &Record,
    links: &[Candidate],
) -> Vec<Candidate> {
    // PMC XML also supplies bare names, not usable download URLs.
    if links.iter().any(|link| {
        link.kind == Kind::Supplement
            && Url::parse(&link.url).is_ok_and(|url| crate::http::check(&url).is_ok())
    }) {
        return Vec::new();
    }

    let Some(prefix) = prefix(record, links) else {
        return vec![];
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let captures = cdx(http, &prefix.query, true).await;
    for capture in captures.iter().filter(|capture| !is_page(capture)) {
        add_capture(&mut out, &mut seen, &prefix, capture);
        if out.len() >= MAX_FILES {
            break;
        }
    }

    for capture in captures
        .iter()
        .filter(|capture| is_page(capture) && prefix.owns(&capture.original))
        .take(MAX_LISTINGS)
    {
        if out.len() >= MAX_FILES || http.exhausted() {
            break;
        }
        let Some(body) = archived_listing(http, capture).await else {
            continue;
        };
        for original in listing_links(&body, &capture.original) {
            if !prefix.owns(&original) || http.exhausted() {
                continue;
            }
            for file in cdx(http, &original, false).await.into_iter().rev().take(1) {
                if !is_page(&file) {
                    add_capture(&mut out, &mut seen, &prefix, &file);
                }
            }
            if out.len() >= MAX_FILES {
                break;
            }
        }
    }
    out
}

struct Prefix {
    query: String,
    host: &'static str,
    path: String,
}

impl Prefix {
    fn owns(&self, raw: &str) -> bool {
        let Ok(url) = Url::parse(raw) else {
            return false;
        };
        if crate::http::check(&url).is_err()
            || url.host_str() != Some(self.host)
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return false;
        }
        let path = url.path().to_ascii_lowercase();
        let expected = self.path.to_ascii_lowercase();
        if self.host == "ars.els-cdn.com" {
            return path.strip_prefix(&expected).is_some_and(|name| {
                name.starts_with(|c: char| c.is_ascii_digit()) && !name.contains('/')
            });
        }
        path == expected || path.starts_with(&format!("{}/", expected.trim_end_matches('/')))
    }
}

#[derive(Clone)]
struct Capture {
    timestamp: String,
    original: String,
    mimetype: String,
}

fn prefix(record: &Record, links: &[Candidate]) -> Option<Prefix> {
    let doi = record.doi.as_deref()?;
    let (registrant, suffix) = doi.split_once('/')?;
    let (host, path) = match registrant {
        "10.1073" | "10.1126" | "10.1146" | "10.1177" | "10.1080" | "10.1287" | "10.5465" => (
            crate::publisher_routes(doi)?.host,
            format!("/doi/suppl/{doi}"),
        ),
        "10.1037" => (
            "supp.apa.org",
            format!("/psycarticles/supplemental/{suffix}/"),
        ),
        "10.1016" => {
            let pii = links
                .iter()
                .find_map(|link| crate::supplements::elsevier_pii(&link.url))?;
            (
                "ars.els-cdn.com",
                format!("/content/image/1-s2.0-{pii}-mmc"),
            )
        }
        _ => return None,
    };
    Some(Prefix {
        query: format!("https://{host}{path}"),
        host,
        path,
    })
}

fn capture_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    if crate::http::check(&url).is_err()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(
            url.host_str(),
            Some("web.archive.org" | "scholar.archive.org")
        )
    {
        return None;
    }
    let (stamp, original) = url.path().strip_prefix("/web/")?.split_once('/')?;
    raw_capture(archive_timestamp(stamp)?, original)
}

fn archive_timestamp(value: &str) -> Option<&str> {
    if valid_timestamp(value) {
        return Some(value);
    }
    let (digits, suffix) = value.split_at(value.bytes().take_while(u8::is_ascii_digit).count());
    (valid_timestamp(digits)
        && suffix
            .strip_suffix('_')
            .is_some_and(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic())))
    .then_some(digits)
}

fn valid_timestamp(value: &str) -> bool {
    (4..=14).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
}

async fn cdx(http: &mut Session, raw: &str, prefix: bool) -> Vec<Capture> {
    let mut url = match Url::parse(CDX) {
        Ok(url) => url,
        Err(_) => return Vec::new(),
    };
    let query = if prefix {
        format!("{raw}*")
    } else {
        raw.to_owned()
    };
    url.query_pairs_mut()
        .append_pair("url", &query)
        .append_pair("output", "json")
        .append_pair("fl", "timestamp,original,mimetype,length")
        .append_pair("filter", "statuscode:200")
        .append_pair("collapse", "urlkey")
        .append_pair("limit", if prefix { "100" } else { "-1" });
    let Ok(response) = http
        .get(
            "wayback_cdx",
            url.as_str(),
            "application/json",
            MAX_METADATA,
        )
        .await
    else {
        return Vec::new();
    };
    let Ok(Value::Array(rows)) = serde_json::from_slice::<Value>(&response.bytes) else {
        return Vec::new();
    };
    rows.into_iter()
        .skip(1)
        .take(MAX_CDX_ROWS)
        .filter_map(|row| {
            let row = row.as_array()?;
            Some(Capture {
                timestamp: row.first()?.as_str()?.to_owned(),
                original: row.get(1)?.as_str()?.to_owned(),
                mimetype: row
                    .get(2)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect()
}

fn add_capture(
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
    prefix: &Prefix,
    capture: &Capture,
) {
    if out.len() >= MAX_FILES
        || !valid_timestamp(&capture.timestamp)
        || !prefix.owns(&capture.original)
        || Url::parse(&capture.original)
            .ok()
            .is_some_and(|url| url.path().eq_ignore_ascii_case(&prefix.path))
        || is_page(capture)
        || capture.original.ends_with('/')
    {
        return;
    }
    let key = capture.original.to_ascii_lowercase();
    let Some(url) = raw_capture(&capture.timestamp, &capture.original) else {
        return;
    };
    if seen.insert(key) {
        let mut candidate = Candidate::new(Kind::Supplement, "wayback", url);
        candidate.version = Some(capture.timestamp.clone());
        candidate.label = Some(capture.original.clone());
        out.push(candidate);
    }
}

fn raw_capture(timestamp: &str, original: &str) -> Option<String> {
    let url = Url::parse(original).ok()?;
    if crate::http::check(&url).is_err()
        || archive_timestamp(timestamp).is_none()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(format!(
        "https://web.archive.org/web/{timestamp}id_/{original}"
    ))
}

fn is_page(capture: &Capture) -> bool {
    let mime = capture.mimetype.to_ascii_lowercase();
    let path = capture
        .original
        .split('?')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    mime.contains("html")
        || [".html", ".htm", ".css", ".js", ".php", ".asp", ".aspx"]
            .iter()
            .any(|suffix| path.ends_with(suffix))
}

async fn archived_listing(http: &mut Session, capture: &Capture) -> Option<Vec<u8>> {
    let url = raw_capture(&capture.timestamp, &capture.original)?;
    Some(
        http.get("wayback_listing", &url, "text/html", MAX_METADATA)
            .await
            .ok()?
            .bytes,
    )
}

fn listing_links(bytes: &[u8], base: &str) -> Vec<String> {
    let Ok(base) = Url::parse(base) else {
        return Vec::new();
    };
    crate::supplements::hrefs(bytes)
        .into_iter()
        .filter(|s| s.to_ascii_lowercase().contains("/suppl_file/"))
        .filter_map(|href| base.join(&href).ok())
        .map(|url| archived_original(url.as_str()).unwrap_or_else(|| url.into()))
        .take(MAX_LISTING_LINKS)
        .collect()
}

fn archived_original(raw: &str) -> Option<String> {
    let capture = capture_url(raw)?;
    Some(capture.split_once("id_/")?.1.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retry_by_pmid_only_when_doi_is_unknown() {
        let mut http = Session::new().unwrap();
        let record = Record {
            doi: Some("10.1234/article".into()),
            pmid: Some("123".into()),
            ..Default::default()
        };
        http.replay = Some(|_| {
            (
                404,
                "application/json",
                br#"{"message":"no fulltext for doi:10.1234/article"}"#,
            )
        });
        assert!(papers(&mut http, &record).await.is_empty());
        assert_eq!(http.attempts.len(), 1);
        http.replay = Some(|url| {
            if url.query().unwrap().contains("id_type=pmid") {
                (
                    302,
                    "https://web.archive.org/web/20200101223344/https://repo.example/copy.pdf",
                    b"",
                )
            } else {
                (
                    404,
                    "application/json",
                    br#"{"message":"no release found with doi of 10.1234/article"}"#,
                )
            }
        });
        assert_eq!(papers(&mut http, &record).await.len(), 1);
        assert_eq!(http.attempts.len(), 3);
        for bad in [
            "https://example.org/web/2020/https://site.test/a",
            "https://web.archive.org/web/2020/https://localhost/a",
            "https://web.archive.org/web/2020!d_/https://site.test/a",
        ] {
            assert!(capture_url(bad).is_none());
        }
    }

    #[tokio::test]
    async fn publisher_listing_requires_matching_host_and_article() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| {
            (
                200,
                "text/html",
                br#"<a href="/doi/suppl/10.1177/work/suppl_file/ds_1.pdf">File</a>
        <a href="/doi/suppl/10.1177/work2/suppl_file/ds_2.pdf">Other</a>
        <a href="https://other.example/doi/suppl/10.1177/work/suppl_file/ds_3.pdf">Other</a>"#,
            )
        });
        let links = publisher_files(
            &mut http,
            &crate::parse_identifier("10.1177/work").unwrap(),
            &[],
        )
        .await;
        assert_eq!(links.len(), 1);
        assert!(links[0].url.ends_with("/ds_1.pdf"));
    }

    #[tokio::test]
    async fn scholar_returns_only_a_trusted_raw_capture() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            if url.host_str() == Some("scholar.archive.org") {
                return (
                    302,
                    "https://web.archive.org/web/20171112043533/https://core.ac.uk/paper.pdf",
                    &[],
                );
            }
            (200, "application/pdf", b"x")
        });
        let record = Record {
            doi: Some("10.1371/journal.pone.0000308".into()),
            ..Record::default()
        };
        let found = papers(&mut http, &record).await;
        assert_eq!(http.attempts.len(), 1);
        assert_eq!(
            found[0].url,
            "https://web.archive.org/web/20171112043533id_/https://core.ac.uk/paper.pdf"
        );
    }

    #[tokio::test]
    async fn wayback_lists_owned_files_and_ignores_listing_pages() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            if url.path().contains("cdx/search") {
                return (
                    200,
                    "application/json",
                    br#"[["timestamp","original","mimetype","length"],["20221206092804","https://journals.sagepub.com/doi/suppl/10.1177/0956797614520714/suppl_file/ds_1.pdf","application/pdf","10"],["20200101000000","https://journals.sagepub.com/doi/suppl/10.1177/0956797614520714","text/html","10"]]"#,
                );
            }
            (404, "text/html", b"missing")
        });
        let record = Record {
            doi: Some("10.1177/0956797614520714".into()),
            ..Record::default()
        };
        let relative = Candidate::new(Kind::Supplement, "jats", "ds_1.pdf");
        let found = supplements(&mut http, &record, &[relative]).await;
        assert_eq!(found.len(), 1);
        assert!(found[0].url.ends_with("id_/https://journals.sagepub.com/doi/suppl/10.1177/0956797614520714/suppl_file/ds_1.pdf"));
    }

    #[tokio::test]
    async fn existing_supplements_disable_the_archive_fallback() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| (404, "text/html", b"missing"));
        let record = Record {
            doi: Some("10.1177/0956797614520714".into()),
            ..Record::default()
        };
        let links = [Candidate::new(
            Kind::Supplement,
            "publisher",
            "https://example.org/a",
        )];
        assert!(supplements(&mut http, &record, &links).await.is_empty());
        assert!(http.attempts.is_empty());
    }
}
