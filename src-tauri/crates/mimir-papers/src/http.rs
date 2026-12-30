//! All provider traffic, including URLs read from other providers, comes here.
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    header::{ACCEPT, CONTENT_TYPE, LOCATION, RETRY_AFTER},
    redirect::Policy,
    Client,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::time::{sleep_until, timeout_at, Instant};
use url::Url;

pub(crate) const MIB: usize = 1024 * 1024;
const MAX_REQUESTS: usize = 60;
const MAX_REDIRECTS: usize = 5;
const TOTAL_BYTES: usize = 128 * MIB;

#[derive(Debug, Serialize)]
pub struct Attempt {
    source: String,
    url: String,
    pub(crate) status: Option<u16>,
    pub outcome: String,
}

pub(crate) struct Response {
    pub url: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

// A URL preflight followed by normal DNS would allow a second, different
// answer at connect time. Supply only public addresses to the connector.
struct PublicDns;
impl Resolve for PublicDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addrs = tokio::net::lookup_host((name.as_str(), 443))
                .await?
                .filter(|a| public_ip(a.ip()))
                .collect::<Vec<_>>();
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
                && !matches!(
                    (a, b, c),
                    (0 | 224..=255, ..)
                        | (100, 64..=127, _)
                        | (192, 0, 0)
                        | (192, 88, 99)
                        | (198, 18..=19, _)
                )
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!((a, b), (0x2001, 0..=0x1ff | 0xdb8) | (0x2002 | 0x3fff, _))
        }
    }
}

pub(crate) fn check(url: &Url) -> Result<(), String> {
    if url.as_str().len() > 4096
        || url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.domain().is_some_and(|s| {
            let s = s.trim_end_matches('.');
            s.contains('.')
                && ![".local", ".localhost", ".internal", ".onion"]
                    .iter()
                    .any(|tail| s.ends_with(tail))
        })
    {
        return Err("Rejected non-public or unsafe URL".into());
    }
    Ok(())
}

// Signed CDN redirects can include credentials. Never persist their query.
pub(crate) fn public_url(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return String::new();
    };
    if check(&url).is_err() {
        return String::new();
    }
    url.set_fragment(None);
    if url.query_pairs().any(|(key, _)| {
        !matches!(
            key.as_ref(),
            "id" | "db"
                | "retmode"
                | "pdf"
                | "type"
                | "format"
                | "file"
                | "download"
                | "includeInlineImage"
        )
    }) {
        url.set_query(None);
    }
    url.into()
}

// A batch shares the same quota as every concurrent call, not one quota per DOI.
static NEXT: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
async fn throttle(host: &str, backoff: Duration) -> Result<(), String> {
    // Match the source ladder's per-host service budgets. In particular
    // arXiv and public archive services are much slower than PMC.
    let interval = match host {
        "web.archive.org" => 8000,
        "export.arxiv.org" | "arxiv.org" => 3000,
        "ar5iv.labs.arxiv.org" => 2000,
        "api.semanticscholar.org"
        | "www.nature.com"
        | "link.springer.com"
        | "www.biorxiv.org"
        | "www.medrxiv.org"
        | "supp.apa.org"
        | "academic.oup.com" => 1000,
        "api.crossref.org" | "pmc-oa-opendata.s3.amazonaws.com" => 100,
        "www.ebi.ac.uk" | "api.openalex.org" | "api.unpaywall.org" | "doi.org" => 200,
        host if host.ends_with(".ncbi.nlm.nih.gov") => 350,
        _ => 500,
    };
    let slot = {
        let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        next.retain(|_, t| *t > now);
        let at = next.entry(host.to_owned()).or_insert(now);
        let slot = (*at).max(now + backoff);
        if slot > now + Duration::from_secs(10) {
            return Err("Provider rate limit; retry later".into());
        }
        *at = slot + Duration::from_millis(interval);
        slot
    };
    sleep_until(slot).await;
    Ok(())
}

#[cfg(test)]
type Replay = fn(&Url) -> (u16, &'static str, &'static [u8]);

pub(crate) struct Session {
    client: Client,
    until: Instant,
    remaining: usize,
    pub attempts: Vec<Attempt>,
    #[cfg(test)]
    pub replay: Option<Replay>,
}

impl Session {
    pub fn new() -> Result<Self, String> {
        let client = Client::builder()
            .user_agent(concat!("Mimir-Papers/", env!("CARGO_PKG_VERSION")))
            .https_only(true)
            .no_proxy()
            .referer(false)
            .redirect(Policy::none())
            .dns_resolver(Arc::new(PublicDns))
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| "Cannot initialize the paper HTTP client")?;
        Ok(Self {
            client,
            until: Instant::now() + Duration::from_secs(85),
            remaining: TOTAL_BYTES,
            attempts: Vec::new(),
            #[cfg(test)]
            replay: None,
        })
    }

    // Leave room inside the CLI deadline for two native reads and the
    // external download. This does not grant extra public HTTP requests.
    pub fn reserve_browser_time(&mut self) {
        self.until = self.until.min(Instant::now() + Duration::from_secs(60));
    }

    pub fn exhausted(&self) -> bool {
        self.attempts.len() >= MAX_REQUESTS || self.remaining == 0 || Instant::now() >= self.until
    }

    pub fn library_attempt(&mut self, url: &str, outcome: &str) {
        self.attempts.push(Attempt {
            source: "institution".into(),
            url: public_url(url),
            status: None,
            outcome: outcome.to_owned(),
        });
    }

    pub fn outcome(&mut self, message: impl Into<String>) {
        if let Some(attempt) = self.attempts.last_mut() {
            attempt.outcome = message.into();
        }
    }

    pub async fn json(&mut self, source: &str, url: &str) -> Result<serde_json::Value, String> {
        // eLife and other providers serve vendor-specific +json types
        // and can reject a strict application/json Accept with HTTP 406.
        let response = self
            .get(source, url, "application/json, */*;q=0.1", 4 * MIB)
            .await?;
        serde_json::from_slice(&response.bytes).map_err(|_| {
            self.outcome("Invalid metadata JSON");
            "Invalid metadata JSON".into()
        })
    }

    pub async fn get(
        &mut self,
        source: &str,
        raw: &str,
        accept: &str,
        limit: usize,
    ) -> Result<Response, String> {
        self.request(source, raw, accept, limit, true).await
    }

    /// Some metadata endpoints return a URL in Location rather than JSON.
    /// Inspect that response without contacting the destination. A 404 can
    /// contain a machine-readable distinction between missing work and file.
    pub(crate) async fn lookup(
        &mut self,
        source: &str,
        url: &str,
        limit: usize,
    ) -> Result<Response, String> {
        self.request(source, url, "application/json", limit, false)
            .await
    }

    async fn request(
        &mut self,
        source: &str,
        raw: &str,
        accept: &str,
        limit: usize,
        follow: bool,
    ) -> Result<Response, String> {
        if self.exhausted() {
            return Err("Paper request budget exhausted".into());
        }
        let start = self.attempts.len();
        let result = timeout_at(
            self.until,
            self.transfer(source, raw, accept, limit, follow),
        )
        .await
        .unwrap_or_else(|_| Err("Paper deadline reached".into()));
        if let Err(message) = &result {
            if self.attempts.len() > start {
                self.outcome(message.clone());
            }
        }
        result
    }

    async fn transfer(
        &mut self,
        source: &str,
        raw: &str,
        accept: &str,
        limit: usize,
        follow: bool,
    ) -> Result<Response, String> {
        let mut url = Url::parse(raw).map_err(|_| "Malformed provider URL")?;
        let mut retry = None;
        for _ in 0..=MAX_REDIRECTS {
            if self.exhausted() {
                return Err("Paper request budget exhausted".into());
            }
            url.set_fragment(None);
            self.attempts.push(Attempt {
                source: source.into(),
                url: public_url(url.as_str()),
                status: None,
                outcome: "received".into(),
            });
            check(&url)?;
            let limit = limit.min(self.remaining);
            let attempt = self.attempts.last_mut().unwrap();
            #[cfg(test)]
            if let Some(replay) = self.replay {
                let (status, mime, body) = replay(&url);
                attempt.status = Some(status);
                if matches!(
                    disposition(status, source, &url, follow)?,
                    Disposition::Redirect
                ) {
                    url = url.join(mime).map_err(|_| "Invalid redirect")?;
                    if !follow {
                        return redirect_target(url);
                    }
                    continue;
                }
                if body.len() > limit {
                    return Err("File too large".into());
                }
                self.remaining -= body.len();
                return Ok(Response {
                    url: url.into(),
                    bytes: body.to_vec(),
                    content_type: mime.into(),
                });
            }
            throttle(url.domain().unwrap(), retry.unwrap_or_default()).await?;
            let mut response = self
                .client
                .get(url.clone())
                .header(ACCEPT, accept)
                .send()
                .await
                .map_err(|err| {
                    if err.is_timeout() {
                        "Request timed out"
                    } else {
                        "Provider unavailable"
                    }
                })?;
            let status = response.status();
            attempt.status = Some(status.as_u16());
            if matches!(status.as_u16(), 429 | 502..=504) && retry.is_none() {
                let seconds = response
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1)
                    .clamp(1, 60);
                retry = Some(Duration::from_secs(seconds));
                attempt.outcome = "retry".into();
                continue;
            }
            if matches!(
                disposition(status.as_u16(), source, &url, follow)?,
                Disposition::Redirect
            ) {
                attempt.outcome = "redirect".into();
                url = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|location| url.join(location).ok())
                    .ok_or("Invalid redirect")?;
                if !follow {
                    return redirect_target(url);
                }
                continue;
            }
            let length = response.content_length();
            if length.is_some_and(|len| len > limit as u64) {
                return Err("File too large".into());
            }
            let content_type = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| "Incomplete download")? {
                self.remaining = self.remaining.saturating_sub(chunk.len());
                if chunk.len() > limit - bytes.len() {
                    return Err("File too large".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            if bytes.is_empty() || length.is_some_and(|len| len != bytes.len() as u64) {
                return Err("Incomplete download".into());
            }
            return Ok(Response {
                url: url.into(),
                content_type,
                bytes,
            });
        }
        Err("Redirect limit reached".into())
    }
}

enum Disposition {
    Body,
    Redirect,
}

// Apply the same status policy to live requests and fixture replays.
// Elsevier returns a JSON object inventory as HTTP 300, not a Location.
fn disposition(status: u16, source: &str, url: &Url, follow: bool) -> Result<Disposition, String> {
    match status {
        301 | 302 | 303 | 307 | 308 => Ok(Disposition::Redirect),
        200 => Ok(Disposition::Body),
        404 if !follow => Ok(Disposition::Body),
        300 if source == "elsevier_listing"
            && url.host_str() == Some("api.elsevier.com")
            && url.path().starts_with("/content/object/") =>
        {
            Ok(Disposition::Body)
        }
        _ => Err(format!("HTTP {status}")),
    }
}

fn redirect_target(url: Url) -> Result<Response, String> {
    check(&url)?;
    Ok(Response {
        url: url.into(),
        bytes: Vec::new(),
        content_type: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn contact_lookup_does_not_follow_redirects_or_record_the_contact() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|u| {
            assert_eq!(u.host_str(), Some("api.unpaywall.org"));
            (
                302,
                "https://other.example/?email=contact%40example.org",
                b"",
            )
        });
        http.lookup(
            "unpaywall-metadata",
            "https://api.unpaywall.org/v2/10.1234/example?email=contact%40example.org",
            1024,
        )
        .await
        .unwrap();
        assert_eq!(http.attempts.len(), 1);
        let log = serde_json::to_string(&http.attempts).unwrap();
        assert!(
            !log.contains("contact") && !log.contains("email") && !log.contains("other.example")
        );
    }

    #[tokio::test]
    async fn multiple_choices_is_not_a_general_success_or_redirect() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| (300, "application/json", b"{}"));
        for (source, url) in [
            ("publisher", "https://api.elsevier.com/content/object/pii/X"),
            // Individual file downloads must not save a listing as a supplement.
            (
                "elsevier_objects",
                "https://api.elsevier.com/content/object/pii/X",
            ),
            (
                "elsevier_listing",
                "https://other.example/content/object/pii/X",
            ),
            (
                "elsevier_listing",
                "https://api.elsevier.com/content/article/doi/X",
            ),
        ] {
            assert!(http.get(source, url, "application/json", 32).await.is_err());
        }
        assert_eq!(http.attempts.len(), 4);
    }

    #[test]
    fn filters_addresses_at_connect_time() {
        for ip in [
            "127.1.2.3",
            "10.0.0.1",
            "192.168.3.2",
            "100.64.0.1",
            "169.254.169.254",
            "::1",
            "::ffff:127.0.0.1",
            "fe80::1",
            "fd00::1",
            "2001:db8::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        assert!(public_ip("1.1.1.1".parse().unwrap()));
        assert!(public_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    #[tokio::test]
    async fn redirects_recheck_authority_and_hide_signed_queries() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| (302, "https://127.0.0.1/secret", &[]));
        for url in [
            "http://example.org",
            "https://[::1]/",
            "https://user:pass@example.org/",
            "https://localhost./",
            "https://example.org:9000/",
            "https://example.org/?sig=secret",
        ] {
            assert!(http.get("test", url, "*/*", 1).await.is_err());
        }
        assert!(!serde_json::to_string(&http.attempts)
            .unwrap()
            .contains("secret"));
        http.replay = Some(|_| (200, "text/plain", b"ab"));
        assert!(http
            .get("test", "https://example.org/", "*/*", 1)
            .await
            .is_err());
    }
}
