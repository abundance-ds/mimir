#[cfg(test)]
mod tests;

use crate::{
    datasets, html,
    http::{public_url, Attempt, Response, MIB},
    jats, pdf, publisher, resolve, supplements, Candidate, Document, Kind, Record, Session,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfMode {
    #[default]
    Fallback,
    Always,
    Never,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Request {
    pub identifier: String,
    pub pdf: PdfMode,
    pub supplementary: bool,
    pub datasets: bool,
    pub figures: bool,
    pub ocr: bool,
    pub institutional: bool,
}

/// A browser can return only PDF bytes or one of these errors. Never
/// serialize a browser error, download name, redirect URL or login state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryError {
    SignInRequired,
    Unavailable,
    Busy,
    NoDownload,
    InvalidDownload,
}

impl LibraryError {
    pub fn message(self) -> &'static str {
        match self {
            Self::SignInRequired => "No active publisher session. Ask the user to sign in with access: signin.",
            Self::Unavailable => "Cannot open the private publisher session. Check Google Chrome in /Applications.",
            Self::Busy => "Another paper is using this publisher session.",
            Self::NoDownload => "No PDF arrived. Check the browser for expired sign-in, missing access or a pending download. Retry with refresh: true.",
            Self::InvalidDownload => "Expected one new publisher PDF no larger than 48 MiB.",
        }
    }
}

/// The byte buffer is never serialized into an agent response or manifest.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    #[serde(flatten)]
    pub origin: Candidate,
    pub content_type: String,
    pub sha256: String,
    pub size: usize,
    pub verification: &'static str,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

impl Download {
    fn new(mut origin: Candidate, response: Response, verification: &'static str) -> Self {
        origin.url = public_url(&response.url);
        for field in [&mut origin.label, &mut origin.version, &mut origin.license] {
            if field
                .as_ref()
                .is_some_and(|s| s.len() > 1024 || s.chars().any(char::is_control))
            {
                *field = None;
            }
        }
        Self {
            origin,
            content_type: response.content_type,
            sha256: format!("{:x}", Sha256::digest(&response.bytes)),
            size: response.bytes.len(),
            bytes: response.bytes,
            verification,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub record: Record,
    pub downloads: Vec<Download>,
    pub attempts: Vec<Attempt>,
    pub tables: usize,
    pub figures_referenced: usize,
    pub warnings: Vec<String>,
}

pub async fn fetch(request: &Request) -> Result<Report, String> {
    retrieve(&mut Session::new()?, request).await
}

pub async fn fetch_with_library<F, Fut>(request: &Request, library: F) -> Result<Report, String>
where
    F: FnOnce(crate::PublisherRoutes) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<u8>, LibraryError>>,
{
    run(&mut Session::new()?, request, library).await
}

struct Search {
    record: Record,
    candidates: Vec<Candidate>,
    tried: HashSet<String>,
    structured: Option<(Download, Document)>,
    pdf: Option<Download>,
    pdf_mode: PdfMode,
}

impl Search {
    fn offer(&mut self, links: Vec<Candidate>) {
        for link in links {
            if self.candidates.len() >= 256 {
                break;
            }
            if !self
                .candidates
                .iter()
                .any(|c| c.kind == link.kind && c.url == link.url)
            {
                self.candidates.push(link);
            }
        }
    }

    fn next(&mut self, kind: Kind) -> Option<Candidate> {
        self.candidates
            .iter()
            .find(|c| c.kind == kind && self.tried.insert(c.url.clone()))
            .cloned()
    }

    fn has_xml(&self) -> bool {
        self.structured
            .as_ref()
            .is_some_and(|(file, _)| file.origin.kind == Kind::Xml)
    }

    /// Check actual bytes even when metadata describes a different format.
    /// A valid HTML page can itself advertise the preferable XML copy.
    async fn markup(&mut self, http: &mut Session) {
        for _ in 0..14 {
            if http.exhausted() || self.has_xml() {
                break;
            }
            let Some(mut c) = self.next(Kind::Xml).or_else(|| {
                if self.structured.is_none() {
                    self.next(Kind::Html)
                } else {
                    None
                }
            }) else {
                break;
            };
            let accept = if c.kind == Kind::Xml {
                "application/xml,text/xml;q=0.9,*/*;q=0.1"
            } else {
                "text/html,application/xhtml+xml"
            };
            let Ok(response) = http.get(&c.source, &c.url, accept, 10 * MIB).await else {
                continue;
            };
            let base = &response.url;
            if response.bytes.starts_with(b"%PDF-") {
                // A repository landing link can point straight to a PDF. Do
                // not let this pre-empt the remaining structured sources.
                c.kind = Kind::Pdf;
                if self.pdf_mode == PdfMode::Never {
                    http.outcome("Ignored PDF at a markup URL");
                } else {
                    self.consider_pdf(http, c, response);
                }
                continue;
            }
            let prefix = String::from_utf8_lossy(&response.bytes[..response.bytes.len().min(512)])
                .to_ascii_lowercase();
            let is_html = response.content_type.contains("html")
                || prefix.contains("<html")
                || prefix.contains("<!doctype html");
            let doc = if is_html
                || (c.kind == Kind::Html
                    && !response.content_type.contains("xml")
                    && !prefix.contains("<?xml"))
            {
                c.kind = Kind::Html;
                let mut links = Vec::new();
                let doc = html::page(&response.bytes, &self.record, base, &mut links);
                self.offer(links);
                doc
            } else {
                c.kind = Kind::Xml;
                jats::parse(&response.bytes, &self.record, base)
            };
            match doc {
                Ok(doc) if doc.markdown.len() <= 16 * MIB => {
                    http.outcome("accepted full text");
                    if let Some(version) = &doc.version {
                        c.version = Some(version.clone());
                    }
                    if let Some(license) = &doc.license {
                        c.license = Some(license.clone());
                    }
                    if self.structured.is_none() || c.kind == Kind::Xml {
                        self.structured = Some((Download::new(c, response, "full_text"), doc));
                    }
                }
                Ok(_) => http.outcome("Converted article too large"),
                Err(reason) => http.outcome(reason),
            }
        }
    }

    fn verified_pdf(&self) -> bool {
        self.pdf
            .as_ref()
            .is_some_and(|file| file.verification == "verified")
    }

    fn consider_pdf(&mut self, http: &mut Session, c: Candidate, response: Response) {
        match pdf::verify(&response.bytes, &self.record) {
            Ok(true) => {
                http.outcome("verified PDF");
                self.pdf = Some(Download::new(c, response, "verified"));
            }
            Ok(false) => {
                http.outcome("PDF identity unverified");
                if self.pdf.is_none() {
                    self.pdf = Some(Download::new(c, response, "unverified"));
                }
            }
            Err(reason) => http.outcome(reason),
        }
    }

    async fn find_pdf(&mut self, http: &mut Session) {
        for _ in 0..12 {
            if http.exhausted() || self.verified_pdf() {
                break;
            }
            let Some(c) = self.next(Kind::Pdf) else { break };
            let Ok(response) = http
                .get(&c.source, &c.url, "application/pdf", 48 * MIB)
                .await
            else {
                continue;
            };
            self.consider_pdf(http, c, response);
        }
    }
}

async fn retrieve(http: &mut Session, request: &Request) -> Result<Report, String> {
    run(http, request, |_| async { Err(LibraryError::Unavailable) }).await
}

async fn run<F, Fut>(http: &mut Session, request: &Request, library: F) -> Result<Report, String>
where
    F: FnOnce(crate::PublisherRoutes) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<u8>, LibraryError>>,
{
    let mut record = resolve::parse_identifier(&request.identifier)?;
    // Bind the browser to the input DOI before resolving any metadata.
    let route = if request.institutional {
        http.reserve_browser_time();
        Some(
            record
                .doi
                .as_deref()
                .and_then(crate::publisher_routes)
                .ok_or("Institutional access requires a supported publisher DOI")?,
        )
    } else {
        None
    };
    let (candidates, crossref) = resolve::resolve(http, &mut record).await;
    let direct = publisher::direct(&record);
    let mut search = Search {
        record,
        candidates,
        tried: HashSet::new(),
        structured: None,
        pdf: None,
        pdf_mode: request.pdf,
    };
    search.offer(direct);
    let mut preprint = crate::structured::preprint(http, &search.record).await;
    if let Some(preprint) = &mut preprint {
        search.offer(std::mem::take(&mut preprint.links));
    }
    search.markup(http).await;
    let want_media = request.supplementary || request.figures;
    let mut pmc_version = None;
    if !search.has_xml() {
        if let Some(pmcid) = &search.record.pmcid {
            let links = crate::structured::europe_pmc(http, pmcid).await;
            if !links.is_empty() {
                search.offer(links);
                search.markup(http).await;
            }
        }
    }
    if !search.has_xml() || want_media || request.pdf == PdfMode::Always {
        pmc_version = supplements::pmc_version(http, &search.record).await;
        if let (Some(pmcid), Some(version)) = (&search.record.pmcid, &pmc_version) {
            // Prefer a versioned archive object to a PDF viewer or a preprint.
            let mut archive = supplements::renditions(pmcid, version);
            archive.append(&mut search.candidates);
            search.candidates = archive;
            search.markup(http).await;
        }
    }
    let need_more = search.structured.is_none();
    if need_more && !http.exhausted() {
        let more = resolve::more(http, &search.record).await;
        search.offer(more);
        search.markup(http).await;
    }
    let mut downloads = Vec::new();
    let mut warnings = Vec::new();
    let mut tables = 0;
    let mut figures_referenced = 0;
    if let Some((original, doc)) = search.structured.take() {
        tables = doc.tables;
        figures_referenced = doc.figures;
        if search.record.title.is_none() {
            search.record.title = doc.title;
        }
        search.offer(doc.links);
        if request.datasets {
            search.offer(crate::pages::deposits_in_text(&doc.markdown));
        }
        let mut origin = original.origin.clone();
        origin.kind = Kind::Markdown;
        let converted = Response {
            bytes: doc.markdown.into_bytes(),
            content_type: "text/markdown".into(),
            url: origin.url.clone(),
        };
        downloads.push(original);
        downloads.push(Download::new(origin, converted, "derived"));
    }
    if request.pdf == PdfMode::Always || (downloads.is_empty() && request.pdf == PdfMode::Fallback)
    {
        search.find_pdf(http).await;
        if !need_more && !search.verified_pdf() && !http.exhausted() {
            search.offer(resolve::more(http, &search.record).await);
            search.find_pdf(http).await;
        }
        let mut paper = match search.pdf.take() {
            Some(file) => prepare_pdf(file, &search.record, request.ocr, &mut warnings).await,
            None => None,
        };
        // Browser access is separate from the public crawler and opt-in per call.
        // Never hand the browser a link from provider metadata or a document.
        if let Some(route) =
            route.filter(|_| paper.as_ref().is_none_or(|p| !p.published_or_accepted()))
        {
            let url = route.pdf.clone();
            let candidate = match library(route).await {
                Ok(bytes) => {
                    library_copy(bytes, &url, &search.record, request.ocr, &mut warnings).await
                }
                Err(reason) => {
                    warnings.push(reason.message().into());
                    None
                }
            };
            http.library_attempt(
                &url,
                if candidate.is_some() {
                    "verified PDF"
                } else {
                    "no verified institutional document"
                },
            );
            if candidate.is_some() {
                paper = candidate;
            }
        }
        if let Some(paper) = paper {
            if request.datasets && paper.file.verification == "verified" {
                if let Some(pages) = &paper.pages {
                    search.offer(crate::pages::deposits(pages));
                }
            }
            paper.publish(&mut downloads, &mut warnings);
        } else {
            warnings.push("No usable PDF retrieved.".into());
        }
    }
    if downloads.is_empty() {
        warnings.push("No full text retrieved.".into());
    }
    add_references(
        &mut downloads,
        &search.record,
        crossref.as_ref(),
        &mut warnings,
    );
    // Landing-page-only material (notably Nature ESM) must still be discoverable
    // when an archive already supplied the XML and no HTML was needed.
    if want_media || request.datasets {
        if let Some(doi) = &search.record.doi {
            let url = format!("https://doi.org/{doi}");
            if search.tried.insert(url.clone()) {
                if let Ok(page) = http.get("publisher", &url, "text/html", 6 * MIB).await {
                    search.offer(publisher::discover(&page.bytes, &page.url, &search.record));
                }
            }
        }
    }
    let mut media = if want_media {
        supplements::discover(
            http,
            &search.record,
            &search.candidates,
            pmc_version.as_deref(),
            preprint.as_ref(),
        )
        .await
    } else {
        Vec::new()
    };
    if request.supplementary {
        supplements::related(http, &search.record, &mut media).await;
        extras(
            http,
            Kind::Supplement,
            &media,
            &mut downloads,
            &mut warnings,
        )
        .await;
    }
    if request.datasets {
        let links = datasets::discover(http, &search.record, &search.candidates).await;
        extras(http, Kind::Dataset, &links, &mut downloads, &mut warnings).await;
    }
    if request.figures {
        extras(http, Kind::Figure, &media, &mut downloads, &mut warnings).await;
    }
    if http.exhausted() {
        warnings.push("Request, time or transfer limit reached. Results may be incomplete.".into());
    }
    Ok(Report {
        record: search.record,
        downloads,
        attempts: std::mem::take(&mut http.attempts),
        tables,
        figures_referenced,
        warnings,
    })
}

fn add_references(
    downloads: &mut Vec<Download>,
    record: &Record,
    work: Option<&serde_json::Value>,
    warnings: &mut Vec<String>,
) {
    let source = downloads
        .iter()
        .find(|f| matches!(f.origin.kind, Kind::Xml | Kind::Html));
    let input = source.map(|f| (f.origin.kind, f.bytes.as_slice()));
    let (refs, mut origin) = if let Some(refs) = crate::references::build(record, input, work) {
        let origin = if let Some(file) = source.filter(|_| refs["source"] != "crossref") {
            file.origin.clone()
        } else {
            let Some(doi) = record.doi.as_deref() else {
                return;
            };
            Candidate::new(
                Kind::References,
                "crossref",
                format!("https://api.crossref.org/works/{}", crate::encode(doi)),
            )
        };
        (refs, origin)
    } else {
        if !downloads
            .iter()
            .any(|d| d.origin.kind == Kind::Pdf && d.verification == "verified")
        {
            return;
        }
        let Some(file) = downloads.iter().find(|f| f.origin.kind == Kind::Pages) else {
            return;
        };
        let Some(refs) = serde_json::from_slice::<crate::Pages>(&file.bytes)
            .ok()
            .and_then(|pages| crate::references::from_pdf(&pages))
        else {
            return;
        };
        warnings.push(
            "Low-confidence PDF bibliography. Check the original pages before citing.".into(),
        );
        (refs, file.origin.clone())
    };
    origin.kind = Kind::References;
    if let Some(file) = derived_json(origin, &refs, warnings) {
        downloads.push(file);
    }
}

fn derived_json(
    origin: Candidate,
    value: &impl Serialize,
    warnings: &mut Vec<String>,
) -> Option<Download> {
    let bytes = serde_json::to_vec(value).ok()?;
    if bytes.len() > 16 * MIB {
        warnings.push(format!("{:?}: derived document too large.", origin.kind));
        return None;
    }
    let response = Response {
        bytes,
        url: origin.url.clone(),
        content_type: "application/json".into(),
    };
    Some(Download::new(origin, response, "derived"))
}

struct PreparedPdf {
    file: Download,
    pages: Option<crate::Pages>,
}

impl PreparedPdf {
    fn published_or_accepted(&self) -> bool {
        self.file.verification == "verified"
            && !matches!(
                self.file.origin.version.as_deref(),
                Some("submittedVersion" | "sm")
            )
    }

    fn publish(self, downloads: &mut Vec<Download>, warnings: &mut Vec<String>) {
        if self.file.verification == "unverified" {
            warnings.push("PDF identity unverified. Check the paper before citing it.".into());
        }
        if matches!(
            self.file.origin.version.as_deref(),
            Some("submittedVersion" | "sm")
        ) {
            warnings.push(
                "The PDF is a submitted version. It can differ from the published article.".into(),
            );
        }
        let mut origin = self.file.origin.clone();
        downloads.push(self.file);
        if let Some(pages) = self.pages {
            pages.describe(warnings);
            origin.kind = Kind::Pages;
            if let Some(file) = derived_json(origin, &pages, warnings) {
                downloads.push(file);
            }
        }
    }
}

async fn prepare_pdf(
    mut file: Download,
    record: &Record,
    ocr: bool,
    warnings: &mut Vec<String>,
) -> Option<PreparedPdf> {
    let pages = match crate::pages::read(&file.bytes, ocr).await {
        Ok(pages) => Some(pages),
        Err(reason) => {
            warnings.push(reason);
            None
        }
    };
    // A native first-page read can recover ligatures and encoded fonts.
    // OCR is never an identity signal.
    if let Some(first) = pages
        .as_ref()
        .and_then(|p| p.pages.first())
        .filter(|p| !p.ocr)
    {
        match pdf::check_front(&first.text, "", record) {
            Ok(true) => file.verification = "verified",
            Ok(false) => (),
            Err(reason) => {
                warnings.push(reason);
                return None;
            }
        }
    }
    Some(PreparedPdf { file, pages })
}

async fn library_copy(
    bytes: Vec<u8>,
    url: &str,
    record: &Record,
    ocr: bool,
    warnings: &mut Vec<String>,
) -> Option<PreparedPdf> {
    let origin = Candidate::new(Kind::Pdf, "institution", url);
    if bytes.len() <= 48 * MIB {
        if let Ok(verified) = pdf::verify(&bytes, record) {
            let response = Response {
                bytes,
                url: url.into(),
                content_type: "application/pdf".into(),
            };
            let file = Download::new(
                origin,
                response,
                if verified { "verified" } else { "unverified" },
            );
            if let Some(paper) = prepare_pdf(file, record, ocr, warnings).await {
                if paper.file.verification == "verified" {
                    return Some(paper);
                }
            }
        }
    }
    warnings.push(
        "The institutional download did not match this paper. It was not added to the paper cache."
            .into(),
    );
    None
}

async fn extras(
    http: &mut Session,
    kind: Kind,
    links: &[Candidate],
    downloads: &mut Vec<Download>,
    warnings: &mut Vec<String>,
) {
    let mut seen = HashSet::new();
    let mut saved = HashSet::new();
    let mut failed = HashSet::new();
    let before = downloads.len();
    for link in links {
        if link.kind != kind || !seen.insert(link.url.clone()) {
            continue;
        }
        let key = supplements::asset_key(link);
        if saved.contains(&key) || (link.source == "europepmc_supplements" && !saved.is_empty()) {
            continue;
        }
        if downloads.len() - before >= 16 || http.exhausted() {
            warnings.push(format!("{kind:?} download limit reached."));
            break;
        }
        let Ok(response) = http.get(&link.source, &link.url, "*/*", 40 * MIB).await else {
            failed.insert(key);
            continue;
        };
        if !supplements::acceptable(&response.bytes, &response.content_type) {
            http.outcome("Not a usable file");
            failed.insert(key);
            continue;
        }
        failed.remove(&key);
        saved.insert(key);
        let file = Download::new(link.clone(), response, "file_type");
        if downloads.iter().any(|d| d.sha256 == file.sha256) {
            http.outcome("duplicate");
            continue;
        }
        http.outcome("accepted file");
        downloads.push(file);
    }
    let failed = failed.len();
    if downloads.len() == before && failed == 0 {
        warnings.push(format!("{kind:?}: no files found in the checked sources."));
    } else if failed != 0 {
        warnings.push(format!(
            "{kind:?}: {} saved, {failed} unavailable. Check provenance for attempted sources.",
            downloads.len() - before
        ));
    }
}
