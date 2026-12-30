#[cfg(test)]
mod tests;

use crate::{archives, arxiv, dspace, locations, Stage};
use crate::{
    datasets, html,
    http::{public_url, Attempt, Response, MIB},
    jats, pdf, publisher, resolve, supplements, Candidate, Document, Kind, Record, Session,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchMode {
    #[default]
    Fallback,
    Always,
    Never,
}

impl FetchMode {
    fn wanted(self, missing: bool) -> bool {
        self == Self::Always || (missing && self == Self::Fallback)
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Request {
    pub identifier: String,
    pub pdf: FetchMode,
    pub latex: FetchMode,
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
    pub(crate) fn new(
        mut origin: Candidate,
        response: Response,
        verification: &'static str,
    ) -> Self {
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

#[derive(Default)]
struct Search {
    record: Record,
    candidates: Vec<Candidate>,
    tried: HashSet<(Kind, String)>,
    expanded: bool,
    preprint: Option<crate::structured::Preprint>,
    pmc_version: Option<String>,
    structured: Option<(Download, Document)>,
    // Store each already-paid-for PDF until verification. The HTTP session
    // charges these bytes against the same per-paper transfer budget.
    pending_pdfs: HashMap<String, (usize, Response)>,
    pdf_mode: FetchMode,
}

impl Search {
    fn offer(&mut self, links: Vec<Candidate>) {
        for mut link in links {
            arxiv::label_location(&mut link);
            if let Some(previous) = self
                .candidates
                .iter_mut()
                .find(|c| c.kind == link.kind && c.url == link.url)
            {
                previous.merge_metadata(link);
            } else if self.candidates.len() < 256 {
                self.candidates.push(link);
            }
        }
    }

    // Links arrive after initial resolution, and a repository URL can
    // correct a provider's version label. Rank only as we select a copy.
    fn best(&self, kind: Kind, buffered_only: bool) -> Option<&Candidate> {
        self.candidates
            .iter()
            .filter(|c| {
                c.kind == kind
                    && !self.tried.contains(&(kind, c.url.clone()))
                    && (!buffered_only || self.pending_pdfs.contains_key(&c.url))
            })
            .min_by_key(|c| {
                (
                    c.priority(),
                    kind == Kind::Pdf && !self.pending_pdfs.contains_key(&c.url),
                )
            })
    }

    fn next(&mut self, kind: Kind) -> Option<Candidate> {
        let c = self.best(kind, false)?.clone();
        self.tried.insert((kind, c.url.clone()));
        Some(c)
    }

    // A redirect can select a different rendition. Use the exact
    // destination's metadata together, not the landing page's license.
    fn apply_destination(&self, link: &mut Candidate, url: &str) {
        if let Some(target) = self
            .candidates
            .iter()
            .find(|p| p.kind == link.kind && p.url == url)
        {
            // A redirect must not weaken identity checks on either route.
            if !link.requires_verified_pdf() || target.requires_verified_pdf() {
                link.source.clone_from(&target.source);
            }
            link.version.clone_from(&target.version);
            link.license.clone_from(&target.license);
            link.label.clone_from(&target.label);
        }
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
            // A long list of repository mirrors must leave budget for a
            // source or PDF, especially after repeated redirects.
            if http.exhausted() || self.has_xml() || http.attempts.len() >= 40 {
                break;
            }
            let Some(mut c) = self.next(Kind::Xml).or_else(|| {
                // A redirect may have revealed a preprint, or the page
                // itself may have supplied a better HTML rendition.
                if let Some((saved, _)) = &self.structured {
                    if self.best(Kind::Html, false)?.priority() >= saved.origin.priority() {
                        return None;
                    }
                }
                self.next(Kind::Html)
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
            if !arxiv::check_redirect(&mut c, base, &self.record) {
                http.outcome("Mismatched arXiv location");
                continue;
            }
            if response.bytes.starts_with(b"%PDF-") {
                // A repository landing link can point straight to a PDF. Do
                // not let this pre-empt the remaining structured sources.
                self.tried.insert((c.kind, base.clone()));
                c.kind = Kind::Pdf;
                if self.pdf_mode == FetchMode::Never {
                    http.outcome("Ignored PDF at a markup URL");
                } else {
                    if c.url != *base {
                        self.tried.insert((Kind::Pdf, c.url.clone()));
                    }
                    self.apply_destination(&mut c, base);
                    c.url = base.clone();
                    // Use the ordinary candidate queue so later metadata
                    // enriches this response rather than fetching it twice.
                    self.offer(vec![c]);
                    self.pending_pdfs
                        .entry(base.clone())
                        .or_insert((http.attempts.len() - 1, response));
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
                self.apply_destination(&mut c, base);
                // A handle resolver can redirect to a repository item that
                // exposes its original files only through the DSpace API.
                if base != &c.url {
                    let landing = public_url(base);
                    if !landing.is_empty() && self.tried.insert((Kind::Html, landing.clone())) {
                        let mut redirect = c.clone();
                        redirect.url = landing;
                        self.offer(vec![redirect]);
                    }
                }
                let mut links = Vec::new();
                let doc = html::page(&response.bytes, &self.record, base, &mut links);
                self.offer(links);
                doc
            } else {
                c.kind = Kind::Xml;
                self.apply_destination(&mut c, base);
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
                    if self.structured.as_ref().is_none_or(|(saved, _)| {
                        c.kind == Kind::Xml || c.priority() < saved.origin.priority()
                    }) {
                        self.structured = Some((Download::new(c, response, "full_text"), doc));
                    }
                }
                Ok(_) => http.outcome("Converted article too large"),
                Err(reason) => http.outcome(reason),
            }
        }
    }

    fn offer_preprint(&mut self) {
        if let Some(id) = arxiv::identifier(&self.record, &self.candidates) {
            self.offer(arxiv::links(&id));
        }
    }

    async fn more(&mut self, http: &mut Session) {
        if self.expanded || http.exhausted() {
            return;
        }
        self.expanded = true;
        self.offer(resolve::more(http, &self.record).await);
        self.offer_preprint();
    }

    async fn find_text(&mut self, http: &mut Session, request: &Request) {
        self.offer(publisher::direct(&self.record));
        self.offer_preprint();
        if let Some(mut item) = crate::structured::preprint(http, &self.record).await {
            self.offer(std::mem::take(&mut item.links));
            self.preprint = Some(item);
        }
        self.markup(http).await;
        if !self.has_xml() {
            if let Some(id) = &self.record.pmcid {
                self.offer(crate::structured::europe_pmc(http, id).await);
                self.markup(http).await;
            }
        }
        if !self.has_xml()
            || request.supplementary
            || request.figures
            || request.pdf == FetchMode::Always
        {
            self.pmc_version = supplements::pmc_version(http, &self.record).await;
            if let (Some(pmcid), Some(version)) = (&self.record.pmcid, &self.pmc_version) {
                // Prefer a versioned archive object to a PDF viewer or a preprint.
                self.candidates
                    .splice(..0, supplements::renditions(pmcid, version));
                self.markup(http).await;
            }
        }
        if self.structured.is_none()
            || (request.latex == FetchMode::Always
                && arxiv::identifier(&self.record, &self.candidates).is_none())
        {
            self.more(http).await;
            self.markup(http).await;
        }
    }

    fn emit_text(&mut self, downloads: &mut Vec<Download>, datasets: bool) -> (usize, usize) {
        let Some((original, doc)) = self.structured.take() else {
            return (0, 0);
        };
        if self.record.title.is_none() {
            self.record.title = doc.title;
        }
        self.offer(doc.links);
        if datasets {
            self.offer(crate::pages::deposits_in_text(&doc.markdown));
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
        (doc.tables, doc.figures)
    }

    async fn optional_files(
        &mut self,
        http: &mut Session,
        request: &Request,
        downloads: &mut Vec<Download>,
        warnings: &mut Vec<String>,
    ) {
        let media = request.supplementary || request.figures;
        if !media && !request.datasets {
            return;
        }
        // XML can omit publisher-only supplementary files (e.g. Nature ESM).
        if let Some(doi) = &self.record.doi {
            let url = format!("https://doi.org/{doi}");
            if self.tried.insert((Kind::Html, url.clone())) {
                if let Ok(page) = http.get("publisher", &url, "text/html", 6 * MIB).await {
                    self.offer(publisher::discover(&page.bytes, &page.url, &self.record));
                }
            }
        }
        let mut files = if media {
            supplements::discover(
                http,
                &self.record,
                &self.candidates,
                self.pmc_version.as_deref(),
                self.preprint.as_ref(),
            )
            .await
        } else {
            Vec::new()
        };
        if request.supplementary {
            supplements::listings(http, &self.record, &self.candidates, &mut files).await;
            extras(http, Kind::Supplement, &files, downloads, warnings).await;
        }
        if request.datasets {
            let links = datasets::discover(http, &self.record, &self.candidates).await;
            extras(http, Kind::Dataset, &links, downloads, warnings).await;
        }
        if request.figures {
            supplements::pmc_figures(http, &self.record, &self.candidates, &mut files).await;
            extras(http, Kind::Figure, &files, downloads, warnings).await;
        }
    }

    async fn public_pdf(&mut self, http: &mut Session, ocr: bool) -> Option<PreparedPdf> {
        let mut fallback: Option<PreparedPdf> = None;
        // Exhaust the current candidates before querying the next provider.
        enum Tier {
            Known,
            Secondary,
            Core,
            Archive,
        }
        for tier in [Tier::Known, Tier::Secondary, Tier::Core, Tier::Archive] {
            match tier {
                Tier::Core if fallback.as_ref().is_some_and(PreparedPdf::verified) => break,
                Tier::Known => (),
                Tier::Secondary if self.expanded => continue,
                Tier::Secondary => self.more(http).await,
                Tier::Core => self.offer(locations::core(http, &self.record).await),
                Tier::Archive => self.offer(archives::papers(http, &self.record).await),
            }
            for _ in 0..12 {
                let Some(mut link) = self.best(Kind::Pdf, http.exhausted()).cloned() else {
                    break;
                };
                if link.stage() == Stage::Submitted
                    && fallback.as_ref().is_some_and(PreparedPdf::verified)
                {
                    break;
                }
                self.tried.insert((Kind::Pdf, link.url.clone()));
                let (index, reply) = if let Some(downloaded) = self.pending_pdfs.remove(&link.url) {
                    downloaded
                } else {
                    let Ok(response) = http
                        .get(&link.source, &link.url, "application/pdf", 48 * MIB)
                        .await
                    else {
                        continue;
                    };
                    if response.url != link.url {
                        self.apply_destination(&mut link, &response.url);
                        self.tried.insert((Kind::Pdf, response.url.clone()));
                    }
                    (http.attempts.len() - 1, response)
                };
                let strict = link.requires_verified_pdf();
                let attempt = &mut http.attempts[index];
                match prepare_pdf(link, reply, &self.record, ocr).await {
                    Ok(paper) if paper.verified() => {
                        attempt.outcome = "verified PDF".into();
                        // A redirect can reveal a preprint only after download.
                        // Keep it while checking for a public journal copy.
                        if paper.usable_public_copy() {
                            return Some(paper);
                        }
                        if !fallback.as_ref().is_some_and(PreparedPdf::verified) {
                            fallback = Some(paper);
                        }
                    }
                    Ok(paper) => {
                        attempt.outcome = "PDF identity unverified".into();
                        if !strict {
                            fallback.get_or_insert(paper);
                        }
                    }
                    Err(reason) => attempt.outcome = reason,
                }
            }
            if http.exhausted() {
                break;
            }
        }
        fallback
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
    let (mut candidates, crossref) = resolve::resolve(http, &mut record).await;
    crate::structured::elife(http, &record, &mut candidates).await;
    let mut search = Search {
        record,
        pdf_mode: request.pdf,
        ..Default::default()
    };
    search.offer(candidates);
    search.find_text(http, request).await;
    let mut downloads = Vec::new();
    let mut warnings = Vec::new();
    let (tables, figures_referenced) = search.emit_text(&mut downloads, request.datasets);
    if request.latex.wanted(downloads.is_empty()) {
        if let Some(id) = arxiv::identifier(&search.record, &search.candidates) {
            if let Some(file) = arxiv::source(http, &id).await {
                downloads.push(file);
                warnings.push("arXiv submission source, not a publisher copy. Do not execute or compile downloaded code.".into());
            } else {
                warnings.push("No usable LaTeX source for this arXiv submission.".into());
            }
        } else if request.latex == FetchMode::Always {
            warnings.push("No unambiguous arXiv identifier found for this paper.".into());
        }
    }
    let want_pdf = request.pdf.wanted(downloads.is_empty());
    if want_pdf || request.supplementary {
        search.offer(
            dspace::discover(
                http,
                &search.record,
                &search.candidates,
                want_pdf,
                request.supplementary,
            )
            .await,
        );
    }
    if want_pdf || request.supplementary || request.datasets {
        search.offer(
            datasets::own_files(
                http,
                &search.record,
                want_pdf,
                request.datasets,
                request.supplementary,
            )
            .await,
        );
    }
    if want_pdf {
        let mut paper = search.public_pdf(http, request.ocr).await;
        // Browser access is separate from the public crawler and opt-in per call.
        // Never hand the browser a link from provider metadata or a document.
        if let Some(route) =
            route.filter(|_| paper.as_ref().is_none_or(|p| !p.usable_public_copy()))
        {
            let url = route
                .pdf
                .clone()
                .unwrap_or_else(|| format!("https://doi.org/{}", route.doi));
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
                if let Ok(pages) = &paper.pages {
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
    search
        .optional_files(http, request, &mut downloads, &mut warnings)
        .await;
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
    pages: Result<crate::Pages, String>,
}

impl PreparedPdf {
    fn verified(&self) -> bool {
        self.file.verification == "verified"
    }

    fn usable_public_copy(&self) -> bool {
        self.verified() && self.file.origin.stage() != Stage::Submitted
    }

    fn publish(self, downloads: &mut Vec<Download>, warnings: &mut Vec<String>) {
        if self.file.verification == "unverified" {
            warnings.push("PDF identity unverified. Check the paper before citing it.".into());
        }
        if self.file.origin.stage() == Stage::Submitted {
            warnings.push(
                "The PDF is a submitted version. It can differ from the published article.".into(),
            );
        }
        let mut origin = self.file.origin.clone();
        downloads.push(self.file);
        let pages = match self.pages {
            Ok(pages) => pages,
            Err(reason) => {
                warnings.push(reason);
                return;
            }
        };
        pages.describe(warnings);
        origin.kind = Kind::Pages;
        if let Some(file) = derived_json(origin, &pages, warnings) {
            downloads.push(file);
        }
    }
}

async fn prepare_pdf(
    mut origin: Candidate,
    response: Response,
    record: &Record,
    ocr: bool,
) -> Result<PreparedPdf, String> {
    if !arxiv::check_redirect(&mut origin, &response.url, record) {
        return Err("Mismatched arXiv location".into());
    }
    pdf::integrity(&response.bytes)?;
    let pages = crate::pages::read(&response.bytes, ocr).await;
    // A readable document is authoritative even when the front pages
    // contain no text. Do not reclassify scans using unrelated PDF objects.
    let verified = match &pages {
        Ok(p) => pdf::check_pages(p, record)?,
        Err(_) => pdf::quick_identity(&response.bytes, record)?,
    };
    let file = Download::new(
        origin,
        response,
        if verified { "verified" } else { "unverified" },
    );
    Ok(PreparedPdf { file, pages })
}

async fn library_copy(
    bytes: Vec<u8>,
    url: &str,
    record: &Record,
    ocr: bool,
    warnings: &mut Vec<String>,
) -> Option<PreparedPdf> {
    if bytes.len() <= 48 * MIB {
        let origin = Candidate::new(Kind::Pdf, "institution", url);
        let response = Response {
            bytes,
            url: url.into(),
            content_type: "application/pdf".into(),
        };
        if let Ok(paper) = prepare_pdf(origin, response, record, ocr).await {
            if paper.verified() {
                return Some(paper);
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
        if !supplements::acceptable(&response.bytes, &response.content_type)
            || (kind == Kind::Figure && !supplements::image(&response.bytes))
        {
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
