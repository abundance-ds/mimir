use crate::http::{check, Session};
use crate::{datasets::valid_osf_id, resolve::public_input};
use crate::{Candidate, Kind, Record};
use serde_json::Value;
use std::collections::HashSet;
use url::Url;

const MAX_LINKS: usize = 32;
const MAX_TARGETS: usize = 8;
const MAX_BUNDLES: usize = 16;
const MAX_BITSTREAMS: usize = 40;
const MAX_CANDIDATES: usize = 64;
const MAX_TOKEN: usize = 256;

/// Discover repository copies which have a stable, article-owned route.
///
/// DSpace is walked only through its ORIGINAL bundle. TEXT and THUMBNAIL are
/// derivatives of the deposited article, not useful supplementary files.
/// SSRN and OSF routes are deliberately direct preprint PDF candidates; this
/// module does not enumerate OSF projects or render landing pages.
pub(crate) async fn discover(
    http: &mut Session,
    record: &Record,
    links: &[Candidate],
    want_pdf: bool,
    want_extras: bool,
) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut targets = Vec::new();

    let locations = links
        .iter()
        .filter(|l| matches!(l.kind, Kind::Html | Kind::Pdf))
        .take(MAX_LINKS)
        .map(|l| (l.url.as_str(), l.version.clone()));
    for (raw, version) in record
        .doi
        .as_deref()
        .map(|d| (d, None))
        .into_iter()
        .chain(locations)
    {
        if let Some(target) = dspace_target(raw, version) {
            add_target(&mut targets, target);
        }
        if want_pdf {
            if let Some(file) = preprint(raw) {
                push(&mut out, &mut seen, file);
            }
        }
    }
    for target in targets.into_iter().take(MAX_TARGETS) {
        if out.len() >= MAX_CANDIDATES {
            break;
        }
        let files = dspace_files(http, &target, want_pdf, want_extras).await;
        for file in files {
            push(&mut out, &mut seen, file);
        }
    }
    out
}

#[derive(Clone)]
struct DspaceTarget {
    base: String,
    handle: String,
    version: Option<String>,
}

fn add_target(targets: &mut Vec<DspaceTarget>, target: DspaceTarget) {
    if let Some(existing) = targets
        .iter_mut()
        .find(|item| item.base == target.base && item.handle == target.handle)
    {
        if existing.version.is_none() {
            existing.version = target.version;
        }
    } else if targets.len() < MAX_TARGETS {
        targets.push(target);
    }
}

fn dspace_target(raw: &str, version: Option<String>) -> Option<DspaceTarget> {
    let url = public_input(raw)?;
    let host = url.host_str()?.to_ascii_lowercase();

    // Harvard's resolver URL contains an item number, but is not the DSpace
    // service itself. Rewrite it to DASH before making any request.
    let lower_path = url.path().to_ascii_lowercase();
    let marker = "urn-3:hul.instrepos:";
    if host == "nrs.harvard.edu" {
        let start = lower_path.find(marker)? + marker.len();
        let id = url
            .path()
            .get(start..)?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        if !id.is_empty() {
            return Some(DspaceTarget {
                base: "https://dash.harvard.edu".into(),
                handle: format!("1/{id}"),
                version,
            });
        }
    }

    let parts = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    let index = parts
        .iter()
        .position(|part| part.eq_ignore_ascii_case("handle"))?;
    let prefix = parts.get(index + 1).copied()?;
    let id = parts.get(index + 2).copied()?;
    if !valid_handle_part(prefix, true) || !valid_handle_part(id, false) {
        return None;
    }
    Some(DspaceTarget {
        base: url.origin().ascii_serialization(),
        handle: format!("{prefix}/{id}"),
        version,
    })
}

fn valid_handle_part(value: &str, dotted: bool) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TOKEN
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || (dotted && byte == b'.'))
        && (!dotted || value.bytes().any(|byte| byte.is_ascii_digit()))
}

async fn dspace_files(
    http: &mut Session,
    target: &DspaceTarget,
    want_pdf: bool,
    want_extras: bool,
) -> Vec<Candidate> {
    let pid_url = format!(
        "{}/server/api/pid/find?id={}",
        target.base,
        crate::encode(&format!("hdl:{}", target.handle))
    );
    let Ok(item) = http.json("dspace", &pid_url).await else {
        return Vec::new();
    };
    let Some(uuid) = item
        .get("uuid")
        .and_then(Value::as_str)
        .filter(|v| valid_uuid(v))
    else {
        return Vec::new();
    };

    let bundles_url = format!("{}/server/api/core/items/{uuid}/bundles", target.base);
    let Ok(bundles) = http.json("dspace", &bundles_url).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for bundle in bundles
        .pointer("/_embedded/bundles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_BUNDLES)
    {
        if bundle
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| !name.eq_ignore_ascii_case("ORIGINAL"))
        {
            continue;
        }
        let Some(raw_listing) = bundle
            .pointer("/_links/bitstreams/href")
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(listing_url) = same_service_url(&target.base, raw_listing) else {
            continue;
        };
        let Ok(listing) = http.json("dspace", &listing_url).await else {
            continue;
        };
        for bitstream in listing
            .pointer("/_embedded/bitstreams")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_BITSTREAMS)
        {
            let Some(name) = bitstream
                .get("name")
                .and_then(Value::as_str)
                .filter(|value| valid_name(value))
            else {
                continue;
            };
            let Some(raw_content) = bitstream
                .pointer("/_links/content/href")
                .and_then(Value::as_str)
            else {
                continue;
            };
            let Some(content_url) = same_service_url(&target.base, raw_content) else {
                continue;
            };
            let is_pdf = bitstream
                .get("mimeType")
                .and_then(Value::as_str)
                .is_some_and(|mime| mime.eq_ignore_ascii_case("application/pdf"))
                || name.to_ascii_lowercase().ends_with(".pdf");
            let kind = if is_pdf && !crate::datasets::supplement_name(name) {
                if !want_pdf {
                    continue;
                }
                Kind::Pdf
            } else {
                if !want_extras {
                    continue;
                }
                Kind::Supplement
            };
            let mut candidate = Candidate::new(kind, "dspace_files", content_url);
            candidate.version = target.version.clone();
            candidate.label = Some(name.to_owned());
            out.push(candidate);
            if out.len() >= MAX_CANDIDATES {
                return out;
            }
        }
    }
    out
}

fn valid_uuid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TOKEN
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TOKEN
        && !value.chars().any(char::is_control)
        && !value.contains('/')
}

fn same_service_url(base: &str, raw: &str) -> Option<String> {
    let base = Url::parse(base).ok()?;
    let mut url = base.join(raw).ok()?;
    if check(&url).is_err() || url.origin() != base.origin() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

fn preprint(raw: &str) -> Option<Candidate> {
    let lower = raw.to_ascii_lowercase();
    let (source, id) = if let Some(id) = lower
        .strip_prefix("10.2139/ssrn.")
        .or_else(|| lower.strip_prefix("10.2139/ssrn/"))
    {
        ("ssrn", numeric_id(id)?)
    } else if let Some(("10.31219" | "10.31234" | "10.31235", id)) = lower.split_once("/osf.io/") {
        ("osf", id.to_owned())
    } else {
        let url = public_input(raw)?;
        match url.host_str()? {
            "papers.ssrn.com" | "ssrn.com" | "www.ssrn.com" => {
                let (_, id) = url.query_pairs().find(|(k, _)| {
                    k.eq_ignore_ascii_case("abstract_id") || k.eq_ignore_ascii_case("abstractid")
                })?;
                ("ssrn", numeric_id(&id)?)
            }
            host => {
                let path = url.path().trim_matches('/').to_ascii_lowercase();
                let parts = path.split('/').collect::<Vec<_>>();
                let id = match (host, parts.as_slice()) {
                    ("osf.io", ["download", id] | ["preprints", _, id])
                    | ("osf.io" | "psyarxiv.com" | "socarxiv.org" | "edarxiv.org", [id]) => id,
                    _ => return None,
                };
                ("osf", id.to_string())
            }
        }
    };
    let (url, label) = match source {
        "ssrn" => (
            format!("https://papers.ssrn.com/sol3/Delivery.cfm?abstractid={id}"),
            "SSRN preprint",
        ),
        "osf" if valid_osf_id(&id) => (format!("https://osf.io/download/{id}/"), "OSF preprint"),
        _ => return None,
    };
    let mut file = Candidate::new(Kind::Pdf, source, url);
    file.version = Some("submittedVersion".into());
    file.label = Some(label.into());
    Some(file)
}

fn numeric_id(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 16 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    (value.parse::<u64>().ok().is_some_and(|id| id > 0)).then_some(value.to_owned())
}

fn push(out: &mut Vec<Candidate>, seen: &mut HashSet<String>, candidate: Candidate) {
    let Some(url) = Url::parse(&candidate.url).ok() else {
        return;
    };
    if out.len() >= MAX_CANDIDATES || check(&url).is_err() {
        return;
    }
    if seen.insert(candidate.url.clone()) {
        out.push(candidate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Session;

    #[test]
    fn routes_harvard_purl_and_dotted_handles() {
        let harvard =
            dspace_target("http://nrs.harvard.edu/urn-3:HUL.InstRepos:10976353", None).unwrap();
        assert_eq!(harvard.base, "https://dash.harvard.edu");
        assert_eq!(harvard.handle, "1/10976353");

        let mit = dspace_target("https://dspace.mit.edu/handle/1721.1/12345", None).unwrap();
        assert_eq!(mit.handle, "1721.1/12345");
        assert!(dspace_target("hdl:1721.1/999", None).is_none());
        assert!(dspace_target("https://example.org/paper.pdf", None).is_none());
    }

    #[tokio::test]
    async fn original_bundle_yields_pdf_and_requested_extras_only() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            match url.path() {
            "/server/api/pid/find" => (
                200,
                "application/json",
                br#"{"uuid":"item-uuid"}"#,
            ),
            "/server/api/core/items/item-uuid/bundles" => (
                200,
                "application/json",
                br#"{"_embedded":{"bundles":[
                    {"name":"TEXT","_links":{"bitstreams":{"href":"/text"}}},
                    {"name":"ORIGINAL","_links":{"bitstreams":{"href":"/original"}}}
                ]}}"#,
            ),
            "/original" => (
                200,
                "application/json",
                br#"{"_embedded":{"bitstreams":[
                    {"name":"paper.pdf","mimeType":"application/pdf","_links":{"content":{"href":"/bitstreams/p"}}},
                    {"name":"appendix.csv","mimeType":"text/csv","_links":{"content":{"href":"/bitstreams/a"}}}
                ]}}"#,
            ),
            _ => (404, "text/plain", b"missing"),
        }
        });
        let links = vec![Candidate::new(
            Kind::Html,
            "openalex",
            "https://repo.example/handle/1/99",
        )];
        let found = discover(&mut http, &Record::default(), &links, true, true).await;
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, Kind::Pdf);
        assert_eq!(found[1].kind, Kind::Supplement);
        assert!(found[0].url.ends_with("/bitstreams/p"));
        assert!(found[1].url.ends_with("/bitstreams/a"));
    }

    #[test]
    fn makes_only_stable_ssrn_and_osf_preprint_routes() {
        let ssrn = preprint("10.2139/ssrn.12345").unwrap();
        assert_eq!(
            ssrn.url,
            "https://papers.ssrn.com/sol3/Delivery.cfm?abstractid=12345"
        );
        let osf = preprint("https://psyarxiv.com/AbC12").unwrap();
        assert_eq!(osf.url, "https://osf.io/download/abc12/");
        assert!(preprint("https://osf.io/abc12/files").is_none());
    }
}
