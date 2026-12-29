use std::collections::HashSet;

use dom_query::Document as HtmlDocument;
use url::Url;

use crate::{Candidate, Kind, Record};

const MAX_CANDIDATES: usize = 32;
const MAX_DISCOVERY_BYTES: usize = 16 * 1024 * 1024;

const REPOSITORY_HOSTS: &[&str] = &[
    "arxiv.org",
    "biorxiv.org",
    "core.ac.uk",
    "dspace.mit.edu",
    "econstor.eu",
    "escholarship.org",
    "ebi.ac.uk",
    "europepmc.org",
    "figshare.com",
    "hal.science",
    "medrxiv.org",
    "ncbi.nlm.nih.gov",
    "eutils.ncbi.nlm.nih.gov",
    "osf.io",
    "papers.ssrn.com",
    "pmc.ncbi.nlm.nih.gov",
    "psycharchives.de",
    "psycharchives.org",
    "ssrn.com",
    "zenodo.org",
];

/// Return deterministic URLs which do not require inspecting a landing page.
pub(crate) fn direct(record: &Record) -> Vec<Candidate> {
    let mut out = Vec::new();
    add_epmc_direct(&mut out, record.pmcid.as_deref());
    let Some(doi) = record.doi.as_deref().and_then(clean_doi) else {
        return out;
    };
    let lower = doi.to_ascii_lowercase();

    let mut add = |kind: Kind, source: &str, url: String| {
        push_direct(&mut out, kind, source, url);
    };

    if let Some(id) = crate::structured::elife_id(&lower) {
        add(
            Kind::Html,
            "elife",
            format!("https://elifesciences.org/articles/{id}"),
        );
    }

    if lower.starts_with("10.1016/") {
        add(
            Kind::Xml,
            "elsevier",
            format!("https://api.elsevier.com/content/article/doi/{doi}?httpAccept=text%2Fxml"),
        );
        add(
            Kind::Pdf,
            "elsevier",
            format!(
                "https://api.elsevier.com/content/article/doi/{doi}?httpAccept=application%2Fpdf"
            ),
        );
    }

    if lower.starts_with("10.1108/") {
        let upper = doi.to_ascii_uppercase();
        add(
            Kind::Pdf,
            "emerald",
            format!("https://www.emerald.com/insight/content/doi/{upper}/full/pdf"),
        );
        add(
            Kind::Pdf,
            "emerald",
            format!("https://www.emerald.com/insight/content/doi/{doi}/full/pdf"),
        );
        add(
            Kind::Html,
            "emerald",
            format!("https://www.emerald.com/insight/content/doi/{doi}/full/html"),
        );
    }

    if lower.starts_with("10.1162/") {
        let mit_doi = lower
            .replace("/imag.a.", "/imag_a_")
            .replace("/imag.", "/imag_");
        add(
            Kind::Pdf,
            "mit",
            format!("https://direct.mit.edu/doi/pdf/{mit_doi}"),
        );
        add(
            Kind::Html,
            "mit",
            format!("https://direct.mit.edu/doi/full/{doi}"),
        );
    }

    if lower.starts_with("10.18388/abp") {
        add(
            Kind::Pdf,
            "frontiers-partnerships",
            format!("https://www.frontierspartnerships.org/journals/acta-biochimica-polonica/articles/{doi}/pdf"),
        );
    }

    if lower.starts_with("10.1371/") {
        if let Some(slug) = plos_slug(&lower) {
            let file = format!("https://journals.plos.org/{slug}/article/file?id={lower}");
            add(Kind::Xml, "plos", format!("{file}&type=manuscript"));
            add(Kind::Pdf, "plos", format!("{file}&type=printable"));
            add(
                Kind::Html,
                "plos",
                format!("https://journals.plos.org/{slug}/article?id={lower}"),
            );
        }
    }

    // A 10.1101 DOI does not say bioRxiv or medRxiv, and the date/version
    // path is not derivable from it. Let DOI or Europe PMC resolution expose
    // the publisher's declared URL instead of spending requests on guesses.

    if let Some(routes) = crate::publisher_routes(&doi) {
        if let Some(pdf) = routes.pdf {
            add(Kind::Pdf, routes.host, pdf);
        }
        if routes.host == "onlinelibrary.wiley.com" {
            add(
                Kind::Pdf,
                routes.host,
                format!("https://{}/doi/pdf/{doi}", routes.host),
            );
            add(
                Kind::Html,
                routes.host,
                format!("https://{}/doi/full/{doi}", routes.host),
            );
        } else if lower.starts_with("10.1186/") {
            add(Kind::Html, routes.host, routes.article);
        }
    }
    if let Some(id) = psyarxiv_id(&lower) {
        let mut html = Candidate::new(
            Kind::Html,
            "psyarxiv",
            format!("https://psyarxiv.com/{id}/"),
        );
        html.version = Some("submittedVersion".into());
        html.label = Some("PsyArXiv preprint".into());
        push_direct_candidate(&mut out, html);
    }
    out
}

/// Harvest article-owned links from a publisher or repository page.
///
/// Metadata links are processed first because `citation_pdf_url` and `og:pdf`
/// are affirmative statements about the page's own article. Generic links are
/// admitted only for the landing host, a known repository, or a publisher URL
/// which carries the requested DOI. This prevents a cited PDF from replacing
/// the requested paper when the article's preferred copy is blocked.
pub(crate) fn discover(bytes: &[u8], base: &str, record: &Record) -> Vec<Candidate> {
    if bytes.is_empty() || bytes.len() > MAX_DISCOVERY_BYTES {
        return Vec::new();
    }
    if bytes.starts_with(b"%PDF-") {
        return Vec::new();
    }
    let source = String::from_utf8_lossy(bytes);
    inspect(&HtmlDocument::from(source.as_ref()), base, record).unwrap_or_default()
}

pub(crate) fn inspect(
    dom: &HtmlDocument,
    base: &str,
    record: &Record,
) -> Result<Vec<Candidate>, String> {
    let base_url = https_url(base).ok_or("Invalid publisher URL")?;
    let expected_doi = record.doi.as_deref().and_then(clean_doi);
    if declared_doi_mismatch(dom, expected_doi.as_deref()) {
        return Err("HTML declares a different DOI".into());
    }
    if dom.root().descendants().len() > 100_000 {
        return Err("HTML contains too many nodes".into());
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for node in dom.select("meta").nodes() {
        let Some(name) = node.attr("name").or_else(|| node.attr("property")) else {
            continue;
        };
        let name = name.to_string().to_ascii_lowercase();
        let Some(value) = node.attr("content").map(|v| v.to_string()) else {
            continue;
        };
        let kind = match name.as_str() {
            "citation_pdf_url" | "og:pdf" | "bepress_citation_pdf_url" => Some(Kind::Pdf),
            "citation_xml_url" | "citation_fulltext_xml_url" | "fulltext_xml_url" => {
                Some(Kind::Xml)
            }
            "citation_fulltext_html_url" | "fulltext_html_url" => Some(Kind::Html),
            _ => None,
        };
        let Some(kind) = kind else { continue };
        if let Some(url) = resolve(&base_url, &value) {
            let mut candidate = Candidate::new(kind, source_for_url(&url, "publisher"), url);
            candidate.version = node
                .attr("content-version")
                .and_then(|value| version_name(value.as_ref()));
            candidate.label = metadata_label(&name);
            add_discovered(
                &mut out,
                &mut seen,
                candidate,
                true,
                expected_doi.as_deref(),
                &base_url,
            );
        }
    }

    for node in dom.select("link").nodes() {
        let Some(raw) = node.attr("href").map(|v| v.to_string()) else {
            continue;
        };
        let rel = node.attr("rel").map(|v| v.to_string()).unwrap_or_default();
        let typ = node.attr("type").map(|v| v.to_string()).unwrap_or_default();
        let context = format!("{} {} {}", node_context(node), rel, typ).to_ascii_lowercase();
        if !is_interesting_context(&context, &raw) {
            continue;
        }
        if let Some(url) = resolve(&base_url, &raw) {
            if let Some(mut candidate) = classify(&url, "publisher", Some(&context)) {
                candidate.version = version_from_context(&context)
                    .or_else(|| preprint_version(candidate.source.as_str()));
                candidate.label =
                    link_label(node).or_else(|| source_label(candidate.source.as_str()));
                add_discovered(
                    &mut out,
                    &mut seen,
                    candidate,
                    false,
                    expected_doi.as_deref(),
                    &base_url,
                );
            }
        }
    }

    for node in dom.select("a").nodes() {
        if out.len() >= MAX_CANDIDATES {
            break;
        }
        let Some(raw) = node.attr("href").map(|v| v.to_string()) else {
            continue;
        };
        let context = node_context(node);
        if is_citation_context(&context) || !is_interesting_context(&context, &raw) {
            continue;
        }
        if let Some(url) = resolve(&base_url, &raw) {
            if let Some(mut candidate) = classify(&url, "publisher", Some(&context)) {
                candidate.version = version_from_context(&context)
                    .or_else(|| preprint_version(candidate.source.as_str()));
                candidate.label =
                    link_label(node).or_else(|| source_label(candidate.source.as_str()));
                add_discovered(
                    &mut out,
                    &mut seen,
                    candidate,
                    false,
                    expected_doi.as_deref(),
                    &base_url,
                );
            }
        }
    }

    Ok(out)
}

fn add_discovered(
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
    candidate: Candidate,
    declared: bool,
    doi: Option<&str>,
    base: &Url,
) {
    if out.len() >= MAX_CANDIDATES
        || !relevant(&candidate, declared, doi, base)
        || !seen.insert(url_key(&candidate.url))
    {
        return;
    }
    let rank = discovery_rank(&candidate, declared, doi, base);
    let position = out
        .iter()
        .position(|existing| discovery_rank(existing, false, doi, base) > rank)
        .unwrap_or(out.len());
    out.insert(position, candidate);
}

fn discovery_rank(
    candidate: &Candidate,
    declared: bool,
    doi: Option<&str>,
    base: &Url,
) -> (u8, u8) {
    let url = Url::parse(&candidate.url).ok();
    let band = if declared
        || candidate
            .label
            .as_deref()
            .is_some_and(|label| label.starts_with("Publisher "))
    {
        0
    } else if url
        .as_ref()
        .is_some_and(|url| doi.is_some_and(|doi| doi_in_path(url, doi)))
    {
        1
    } else if url.as_ref().is_some_and(|url| {
        url.host_str().is_some_and(|host| {
            base.host_str()
                .is_some_and(|base_host| host.eq_ignore_ascii_case(base_host))
        })
    }) {
        2
    } else if url.as_ref().is_some_and(|url| {
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        repository_host(&host) || repository_path(url)
    }) {
        3
    } else {
        4
    };
    let kind = match candidate.kind {
        Kind::Xml => 0,
        Kind::Html => 1,
        Kind::Pdf => 2,
        Kind::Supplement => 3,
        Kind::Dataset => 4,
        Kind::Figure => 5,
        _ => 6,
    };
    (band, kind)
}

fn classify(url: &str, source: &str, context: Option<&str>) -> Option<Candidate> {
    let parsed = https_url(url)?;
    let lower = parsed.as_str().to_ascii_lowercase();
    let context = context.unwrap_or("").to_ascii_lowercase();
    if blocked_endpoint(&lower) {
        return None;
    }

    let supplement = context_has(
        &context,
        &["supplement", "supporting", "supp info", "esm", "mmc"],
    ) || lower.contains("/esm/")
        || lower.contains("moesm")
        || lower.contains("mmc")
        || lower.contains("supplement")
        || lower.contains("/doi/suppl")
        || path_has_s_number(&parsed);
    let dataset = context_has(&context, &["dataset", "data set", "data-set"])
        || lower.contains("dataset")
        || lower.contains("dataverse")
        || lower.contains("figshare");
    let figure = context_has(&context, &["figure", "fig."]) && looks_like_image(&parsed);

    let kind = if figure {
        Kind::Figure
    } else if dataset {
        Kind::Dataset
    } else if supplement {
        Kind::Supplement
    } else if lower.ends_with(".xml")
        || lower.contains("fulltextxml")
        || context.contains("application/xml")
        || context.contains("application/jats+xml")
        || lower.contains("type=manuscript")
        || context.contains("text/xml")
    {
        Kind::Xml
    } else if lower.ends_with(".pdf")
        || lower.contains("/pdf")
        || lower.contains("pdfdirect")
        || lower.contains("type=printable")
        || lower.contains("/stamp/")
        || lower.contains("arnumber=")
        || context.contains("application/pdf")
    {
        Kind::Pdf
    } else {
        Kind::Html
    };
    Some(Candidate::new(
        kind,
        source_for_url(parsed.as_ref(), source),
        parsed.to_string(),
    ))
}

fn relevant(candidate: &Candidate, declared: bool, doi: Option<&str>, base: &Url) -> bool {
    let Ok(url) = Url::parse(&candidate.url) else {
        return false;
    };
    if https_url(url.as_str()).is_none() || blocked_endpoint(&url.as_str().to_ascii_lowercase()) {
        return false;
    }
    if has_foreign_doi(&url, doi) {
        return false;
    }

    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let base_host = base.host_str().unwrap_or_default().to_ascii_lowercase();
    let file_signal = candidate_signal(&url);
    if declared && (file_signal || candidate.kind == Kind::Html) {
        return true;
    }
    if host == base_host
        && (file_signal || html_signal(&url))
        && (!is_ieee_host(&host) || ieee_link_is_confirmed(base, &url))
    {
        return true;
    }
    if doi.is_some_and(|value| doi_in_path(&url, value) && (file_signal || html_signal(&url))) {
        return true;
    }
    if (repository_host(&host) || repository_path(&url)) && (file_signal || html_signal(&url)) {
        return true;
    }
    publisher_host(&host, doi)
        && (file_signal || html_signal(&url))
        && (!is_ieee_host(&host) || ieee_link_is_confirmed(base, &url))
}

fn add_epmc_direct(out: &mut Vec<Candidate>, raw_pmcid: Option<&str>) {
    let Some(pmcid) = raw_pmcid.and_then(valid_pmcid) else {
        return;
    };
    let mut xml = Candidate::new(
        Kind::Xml,
        "europe-pmc",
        format!("https://www.ebi.ac.uk/europepmc/webservices/rest/{pmcid}/fullTextXML"),
    );
    xml.label = Some("Europe PMC full text XML".into());
    push_direct_candidate(out, xml);
    let mut html = Candidate::new(
        Kind::Html,
        "europe-pmc",
        format!("https://europepmc.org/articles/{pmcid}"),
    );
    html.label = Some("Europe PMC".into());
    push_direct_candidate(out, html);
    let mut pdf = Candidate::new(
        Kind::Pdf,
        "europe-pmc",
        format!("https://europepmc.org/articles/{pmcid}?pdf=render"),
    );
    pdf.label = Some("Europe PMC PDF".into());
    push_direct_candidate(out, pdf);
    let mut transform = Candidate::new(
        Kind::Html,
        "europe-pmc",
        format!("https://europepmc.org/api/fulltextXmlTransform?ft_id={pmcid}&source=PMC"),
    );
    transform.label = Some("Europe PMC transformed full text".into());
    push_direct_candidate(out, transform);
}

fn push_direct(out: &mut Vec<Candidate>, kind: Kind, source: &str, url: String) {
    push_direct_candidate(out, Candidate::new(kind, source, url));
}

fn push_direct_candidate(out: &mut Vec<Candidate>, candidate: Candidate) {
    if out.len() >= MAX_CANDIDATES || https_url(&candidate.url).is_none() {
        return;
    }
    let key = url_key(&candidate.url);
    if !out.iter().any(|item| url_key(&item.url) == key) {
        out.push(candidate);
    }
}

fn resolve(base: &Url, href: &str) -> Option<String> {
    let href = html_unescape(href.trim());
    let mut url = base.join(&href).ok()?;
    crate::http::check(&url).ok()?;
    url.set_fragment(None);
    Some(url.into())
}

fn https_url(value: &str) -> Option<Url> {
    let url = Url::parse(value.trim()).ok()?;
    crate::http::check(&url).ok()?;
    Some(url)
}

fn clean_doi(value: &str) -> Option<String> {
    let mut value = value.trim();
    for prefix in [
        "doi:",
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
    ] {
        if value
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            value = value.get(prefix.len()..)?;
            break;
        }
    }
    let value = value.trim().trim_end_matches(['.', ',', ';']);
    if !value.starts_with("10.")
        || value.len() < 7
        || value.len() >= 300
        || !value.contains('/')
        || value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '"'))
    {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

fn declared_doi_mismatch(dom: &HtmlDocument, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    dom.select("meta").nodes().iter().any(|node| {
        let name = node
            .attr("name")
            .or_else(|| node.attr("property"))
            .map(|v| v.to_string().to_ascii_lowercase());
        if !matches!(
            name.as_deref(),
            Some("citation_doi" | "dc.identifier" | "dc.identifier.doi" | "prism.doi")
        ) {
            return false;
        }
        node.attr("content")
            .and_then(|v| clean_doi(v.to_string().as_str()))
            .is_some_and(|declared| declared != expected)
    })
}

fn source_for_url<'a>(url: &str, fallback: &'a str) -> &'a str {
    const HOSTS: &[(&str, &str)] = &[
        ("europepmc.org", "europe-pmc"),
        ("ebi.ac.uk", "europe-pmc"),
        ("ncbi.nlm.nih.gov", "pmc"),
        ("biorxiv.org", "biorxiv"),
        ("medrxiv.org", "medrxiv"),
        ("arxiv.org", "arxiv"),
        ("psyarxiv.com", "psyarxiv"),
        ("psycharchives.org", "psycharchives"),
        ("psycharchives.de", "psycharchives"),
        ("emerald.com", "emerald"),
        ("mit.edu", "mit"),
        ("frontierspartnerships.org", "frontiers-partnerships"),
        ("ieee.org", "ieee"),
    ];
    let Ok(url) = Url::parse(url) else {
        return fallback;
    };
    let host = url.host_str().unwrap_or_default();
    HOSTS
        .iter()
        .find_map(|(domain, name)| {
            host.strip_suffix(domain)
                .filter(|prefix| prefix.is_empty() || prefix.ends_with('.'))
                .map(|_| *name)
        })
        .unwrap_or(fallback)
}

fn version_name(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let version = match value.as_str() {
        "publishedversion" | "version of record" | "vor" => "publishedVersion",
        "acceptedversion" | "accepted manuscript" | "am" => "acceptedVersion",
        "submittedversion" | "submitted manuscript" | "sm" | "preprint" => "submittedVersion",
        _ => return None,
    };
    Some(version.into())
}

fn version_from_context(context: &str) -> Option<String> {
    for value in [
        "version of record",
        "publishedversion",
        "accepted manuscript",
        "acceptedversion",
        "submitted manuscript",
        "submittedversion",
        "preprint",
    ] {
        if context.contains(value) {
            return version_name(value);
        }
    }
    None
}

fn preprint_version(source: &str) -> Option<String> {
    matches!(source, "biorxiv" | "medrxiv" | "psyarxiv").then(|| "submittedVersion".into())
}

fn source_label(source: &str) -> Option<String> {
    match source {
        "biorxiv" => Some("bioRxiv preprint".into()),
        "medrxiv" => Some("medRxiv preprint".into()),
        "psyarxiv" => Some("PsyArXiv preprint".into()),
        "psycharchives" => Some("PsychArchives".into()),
        "europe-pmc" => Some("Europe PMC".into()),
        "pmc" => Some("PMC".into()),
        _ => None,
    }
}

fn metadata_label(name: &str) -> Option<String> {
    match name {
        "citation_fulltext_xml_url" | "fulltext_xml_url" => Some("Publisher full-text XML".into()),
        "citation_fulltext_html_url" | "fulltext_html_url" => Some("Publisher full text".into()),
        "citation_pdf_url" | "og:pdf" | "bepress_citation_pdf_url" => Some("Publisher PDF".into()),
        _ => None,
    }
}

fn link_label(node: &dom_query::NodeRef<'_>) -> Option<String> {
    let mut value = node
        .text()
        .to_string()
        .chars()
        .take(1024)
        .collect::<String>();
    if value.trim().is_empty() {
        value = node
            .attr("aria-label")
            .or_else(|| node.attr("title"))
            .map(|value| value.to_string())
            .unwrap_or_default();
    }
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if matches!(
        value.to_ascii_lowercase().as_str(),
        "pdf" | "xml" | "download"
    ) {
        return None;
    }
    (!value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control))
        .then_some(value)
}

fn url_key(value: &str) -> String {
    let Ok(mut url) = Url::parse(value) else {
        return value.to_owned();
    };
    url.set_fragment(None);
    if url.query().is_none() && url.path() != "/" {
        let path = url.path().trim_end_matches('/').to_owned();
        url.set_path(&path);
    }
    url.into()
}

fn valid_pmcid(value: &str) -> Option<String> {
    let value = value.trim();
    let digits = value
        .strip_prefix("PMC")
        .or_else(|| value.strip_prefix("pmc"))?;
    (!digits.is_empty() && digits.len() <= 16 && digits.chars().all(|c| c.is_ascii_digit()))
        .then(|| format!("PMC{digits}"))
}

fn node_context(node: &dom_query::NodeRef<'_>) -> String {
    let mut context = node.text().to_string().to_ascii_lowercase();
    for key in [
        "id",
        "class",
        "data-test",
        "aria-label",
        "title",
        "rel",
        "type",
    ] {
        if let Some(value) = node.attr(key) {
            context.push(' ');
            context.push_str(&value.to_string().to_ascii_lowercase());
        }
    }
    for ancestor in node.ancestors(Some(6)) {
        if let Some(id) = ancestor.id_attr() {
            context.push(' ');
            context.push_str(&id.to_string().to_ascii_lowercase());
        }
        if let Some(class) = ancestor.class() {
            context.push(' ');
            context.push_str(&class.to_string().to_ascii_lowercase());
        }
    }
    context
}

fn is_interesting_context(context: &str, raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    looks_like_file_path(&lower)
        || lower.contains("/doi/pdf")
        || lower.contains("/doi/full")
        || lower.contains("/stamp/")
        || lower.contains("arnumber=")
        || lower.contains("fulltextxml")
        || context_has(
            context,
            &[
                "supplement",
                "supporting",
                "dataset",
                "data set",
                "figure",
                "download",
                "fulltext",
                "full text",
                "article html",
                "version of record",
                "accepted manuscript",
                "submitted manuscript",
                "alternate",
                "application/pdf",
                "application/xml",
                "application/jats+xml",
                "text/xml",
                "text/html",
            ],
        )
}

fn is_citation_context(context: &str) -> bool {
    context_has(
        context,
        &[
            "reference",
            "ref-list",
            "bibliograph",
            "citation",
            "cited by",
        ],
    )
}

fn context_has(context: &str, words: &[&str]) -> bool {
    words.iter().any(|word| context.contains(word))
}

fn blocked_endpoint(value: &str) -> bool {
    [
        "/preview",
        "preview=",
        "/abstract",
        "/citation",
        "/references",
        "ref-list",
        "citation-export",
        "login",
        "signin",
        "subscribe",
        "purchase",
        "access-denied",
    ]
    .iter()
    .any(|marker| value.contains(marker))
}

fn candidate_signal(url: &Url) -> bool {
    let value = url.as_str().to_ascii_lowercase();
    looks_like_file_path(&value)
        || [
            "/download",
            "download=",
            "/fulltext",
            "fulltextxml",
            "fulltextrepo",
            "fulltextxmltransform",
            "/article/file",
            "/bitstream",
            "/bitstreams",
            "/content/",
            "/document/",
            "/doi/pdf",
            "/doi/suppl",
            "/esm/",
            "/mediaobjects/",
            "/ndownloader/",
            "viewcontent.cgi",
            "/api/access/datafile",
            "efetch.fcgi",
            "/stamp/",
            "arnumber=",
        ]
        .iter()
        .any(|marker| value.contains(marker))
}

fn html_signal(url: &Url) -> bool {
    let value = url.as_str().to_ascii_lowercase();
    [
        "/doi/full",
        "/article/",
        "/articles/",
        "/fulltext",
        "fulltextxmltransform",
        "?pdf=render",
        "/en/item/",
        "/handle/",
    ]
    .iter()
    .any(|marker| value.contains(marker))
}

fn looks_like_file_path(value: &str) -> bool {
    let path = value.split('?').next().unwrap_or(value);
    [
        ".pdf", ".xml", ".zip", ".csv", ".tsv", ".xlsx", ".xls", ".doc", ".docx", ".json", ".h5",
        ".hdf5", ".tif", ".tiff", ".jpg", ".jpeg", ".png", ".gif",
    ]
    .iter()
    .any(|suffix| path.ends_with(suffix))
}

fn looks_like_image(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    [".tif", ".tiff", ".jpg", ".jpeg", ".png", ".gif"]
        .iter()
        .any(|s| path.ends_with(s))
}

fn path_has_s_number(url: &Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    let bytes = path.as_bytes();
    bytes.windows(4).any(|window| {
        (window[0] == b'.' || window[0] == b'_' || window[0] == b'-')
            && window[1] == b's'
            && window[2].is_ascii_digit()
            && window[3].is_ascii_digit()
    })
}

fn doi_in_path(url: &Url, doi: &str) -> bool {
    let suffix = doi.split_once('/').map(|(_, suffix)| suffix).unwrap_or(doi);
    if suffix.len() < 4 {
        return false;
    }
    let path = url.path().to_ascii_lowercase();
    let suffix = suffix.to_ascii_lowercase();
    path.contains(&suffix) || url.as_str().to_ascii_lowercase().contains(doi)
}

fn has_foreign_doi(url: &Url, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    let value = url.as_str().to_ascii_lowercase();
    if !value.contains("10.") {
        return false;
    }
    !doi_in_path(url, expected)
}

fn repository_host(host: &str) -> bool {
    REPOSITORY_HOSTS
        .iter()
        .any(|root| host == *root || host.ends_with(&format!(".{root}")))
}

fn repository_path(url: &Url) -> bool {
    let value = url.as_str().to_ascii_lowercase();
    [
        "/bitstream/",
        "/bitstreams/",
        "viewcontent.cgi",
        "/api/access/datafile",
        "/api/fulltextrepo",
        "/api/fulltextxmltransform",
        "efetch.fcgi",
        "/content/qt",
        "/ndownloader/",
        "/article/file/",
        "/doi/pdf/",
        "/doi/pdfdirect/",
    ]
    .iter()
    .any(|marker| value.contains(marker))
}

fn publisher_host(host: &str, doi: Option<&str>) -> bool {
    let Some(doi) = doi else { return false };
    let family = if doi.starts_with("10.1038/")
        || doi.starts_with("10.1007/")
        || doi.starts_with("10.1186/")
        || doi.starts_with("10.1057/")
        || doi.starts_with("10.1140/")
        || doi.starts_with("10.1245/")
    {
        [
            "nature.com",
            "springer.com",
            "springernature.com",
            "link.springer.com",
            "static-content.springer.com",
            "media.springernature.com",
        ]
        .as_slice()
    } else if doi.starts_with("10.1111/") || doi.starts_with("10.1002/") {
        ["wiley.com"].as_slice()
    } else if doi.starts_with("10.1371/") {
        ["plos.org"].as_slice()
    } else if doi.starts_with("10.1101/") {
        ["biorxiv.org", "medrxiv.org"].as_slice()
    } else if doi.starts_with("10.1080/") {
        ["tandfonline.com"].as_slice()
    } else if doi.starts_with("10.1177/") {
        ["sagepub.com"].as_slice()
    } else if doi.starts_with("10.7554/") {
        ["elifesciences.org"].as_slice()
    } else if doi.starts_with("10.1108/") {
        ["emerald.com"].as_slice()
    } else if doi.starts_with("10.1162/") {
        ["direct.mit.edu"].as_slice()
    } else if doi.starts_with("10.18388/") {
        ["frontierspartnerships.org"].as_slice()
    } else if doi.starts_with("10.31234/osf.io/") {
        ["psyarxiv.com"].as_slice()
    } else if doi.starts_with("10.23668/") {
        ["psycharchives.org", "psycharchives.de"].as_slice()
    } else if doi.starts_with("10.1109/") {
        ["ieeexplore.ieee.org"].as_slice()
    } else {
        return false;
    };
    family
        .iter()
        .any(|root| host == *root || host.ends_with(&format!(".{root}")))
}

fn psyarxiv_id(doi: &str) -> Option<&str> {
    let id = doi.strip_prefix("10.31234/osf.io/")?;
    (id.len() <= 32 && id.len() >= 4 && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .then_some(id)
}

fn is_ieee_host(host: &str) -> bool {
    host == "ieeexplore.ieee.org" || host.ends_with(".ieee.org")
}

fn ieee_document_number(url: &Url) -> Option<String> {
    let path = url.path();
    let marker = "/document/";
    let start = path.find(marker)? + marker.len();
    let number = path[start..].split('/').next()?;
    (number.len() >= 4 && number.len() <= 12 && number.chars().all(|c| c.is_ascii_digit()))
        .then(|| number.to_owned())
}

fn ieee_link_is_confirmed(base: &Url, candidate: &Url) -> bool {
    let Some(number) = ieee_document_number(base) else {
        return false;
    };
    ieee_document_number(candidate).as_deref() == Some(number.as_str())
        || candidate
            .query_pairs()
            .any(|(key, value)| key.eq_ignore_ascii_case("arnumber") && value == number)
}

pub(crate) fn plos_slug(doi: &str) -> Option<&'static str> {
    let rest = doi.strip_prefix("10.1371/journal.")?;
    let stem = rest.split('.').next()?;
    match stem {
        "pone" => Some("plosone"),
        "pbio" => Some("plosbiology"),
        "pmed" => Some("plosmedicine"),
        "pcbi" => Some("ploscompbiol"),
        "pgen" => Some("plosgenetics"),
        "ppat" => Some("plospathogens"),
        "pntd" => Some("plosntds"),
        "pstr" => Some("plossustain"),
        "pclm" => Some("climate"),
        "pwat" => Some("water"),
        "pdig" => Some("digitalhealth"),
        "pgph" => Some("globalpublichealth"),
        _ => None,
    }
}

fn html_unescape(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x2F;", "/")
        .replace("&#47;", "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(doi: &str) -> Record {
        Record {
            doi: Some(doi.into()),
            ..Default::default()
        }
    }

    #[test]
    fn direct_routes_major_publishers_without_guessing_plos_si() {
        let nature = direct(&record("10.1038/s41586-020-2649-2"));
        assert!(nature
            .iter()
            .any(|c| c.url.ends_with("/s41586-020-2649-2.pdf")));

        let plos = direct(&record("10.1371/journal.pone.0000308"));
        assert!(plos.iter().any(|c| c.kind == Kind::Pdf));
        assert!(plos.iter().any(|c| c.kind == Kind::Html));
        assert!(plos
            .iter()
            .any(|c| c.kind == Kind::Xml && c.url.ends_with("type=manuscript")));
        assert!(!plos.iter().any(|c| c.kind == Kind::Supplement));
    }

    #[test]
    fn a_supplement_listing_is_not_a_file() {
        assert!(!direct(&record("10.1177/1234567890123456"))
            .iter()
            .any(|c| c.kind == Kind::Supplement));
    }

    #[test]
    fn direct_routes_public_publisher_fallbacks_without_fabricating_versions() {
        let elife = direct(&record("10.7554/eLife.34573"));
        assert!(elife.iter().any(|c| {
            c.kind == Kind::Html && c.url == "https://elifesciences.org/articles/34573"
        }));
        assert!(!elife.iter().any(|c| c.url.contains("-v1.xml")));

        let elsevier = direct(&record("10.1016/j.example.2020.01.001"));
        assert!(elsevier
            .iter()
            .any(|c| { c.kind == Kind::Pdf && c.url.contains("httpAccept=application%2Fpdf") }));

        let emerald = direct(&record("10.1108/example-01-2020-0001"));
        assert!(emerald
            .iter()
            .any(|c| c.url.contains("emerald.com/insight")));

        let mit = direct(&record("10.1162/imag.a.12345"));
        assert!(mit
            .iter()
            .any(|c| c.url.ends_with("/doi/pdf/10.1162/imag_a_12345")));

        let frontiers = direct(&record("10.18388/abp.2020.1234"));
        assert!(frontiers
            .iter()
            .any(|c| c.url.ends_with("/10.18388/abp.2020.1234/pdf")));
    }

    #[test]
    fn direct_adds_psyarxiv_html_but_not_an_osf_pdf_guess() {
        let candidates = direct(&record("10.31234/osf.io/8r9p7"));
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].url, "https://psyarxiv.com/8r9p7/");
        assert_eq!(candidates[0].version.as_deref(), Some("submittedVersion"));
    }

    #[test]
    fn malformed_nature_doi_does_not_panic_or_create_a_candidate() {
        let candidates = direct(&record("10.1038/"));
        assert!(candidates.is_empty());
    }

    #[test]
    fn pmcid_adds_european_full_text_routes_without_a_doi() {
        let candidates = direct(&Record {
            pmcid: Some("PMC1234567".into()),
            ..Default::default()
        });
        assert!(candidates.iter().any(|candidate| {
            candidate.source == "europe-pmc"
                && candidate.kind == Kind::Xml
                && candidate.url.contains("fullTextXML")
                && candidate.version.is_none()
        }));
        assert!(candidates
            .iter()
            .any(|candidate| candidate.url.contains("fulltextXmlTransform")));
    }

    #[test]
    fn preprint_routes_are_discovered_and_labeled_not_guessed_from_doi() {
        let direct_candidates = direct(&record("10.1101/2020.01.01.123456"));
        assert!(!direct_candidates
            .iter()
            .any(|candidate| candidate.source == "biorxiv" || candidate.source == "medrxiv"));

        let html = br#"<html><head>
            <link rel="alternate" type="application/jats+xml" href="/content/early/2020/01/02/123.source.xml">
        </head><body><a class="preprint" href="/content/early/2020/01/02/123.full.pdf">PDF</a></body></html>"#;
        let found = discover(
            html,
            "https://www.biorxiv.org/content/10.1101/2020.01.01.123456",
            &record("10.1101/2020.01.01.123456"),
        );
        assert!(found.iter().any(|candidate| {
            candidate.source == "biorxiv"
                && candidate.version.as_deref() == Some("submittedVersion")
                && candidate.label.as_deref() == Some("bioRxiv preprint")
        }));
    }

    #[test]
    fn publisher_xml_metadata_keeps_version_and_deduplicates_urls() {
        let xml = br#"<html><head>
          <meta name="citation_fulltext_xml_url" content="/article.xml" content-version="vor">
          <link rel="alternate" type="application/jats+xml" href="/article.xml">
          <meta name="citation_fulltext_html_url" content="/article">
        </head></html>"#;
        let found = discover(
            xml,
            "https://publisher.example/doi/full/10.1234/traffic",
            &record("10.1234/traffic"),
        );
        assert_eq!(
            found
                .iter()
                .filter(|candidate| candidate.url.ends_with("/article.xml"))
                .count(),
            1
        );
        let xml = found
            .iter()
            .find(|candidate| candidate.url.ends_with("/article.xml"))
            .unwrap();
        assert_eq!(xml.kind, Kind::Xml);
        assert_eq!(xml.version.as_deref(), Some("publishedVersion"));
        assert_eq!(
            found
                .iter()
                .find(|candidate| candidate.kind == Kind::Html)
                .unwrap()
                .kind,
            Kind::Html
        );
    }

    #[test]
    fn pmc_fixture_prioritizes_own_pdf_and_drops_citations() {
        let own = "https://pmc.ncbi.nlm.nih.gov/articles/PMC9292464/pdf/nihms-1795017.pdf";
        let cited = "https://www.dietaryguidelines.gov/sites/default/files/2020-12/Dietary_Guidelines_for_Americans_2020-2025.pdf";
        let html = format!(
            "<html><head><meta name=\"citation_pdf_url\" content=\"{own}\"></head><body>\
             <article><a href=\"{own}\">PDF</a></article>\
             <section class=\"ref-list\"><a href=\"{cited}\">cited PDF</a></section></body></html>"
        );
        let candidates = discover(
            html.as_bytes(),
            "https://pmc.ncbi.nlm.nih.gov/articles/PMC9292464/",
            &record("10.1111/all.14949"),
        );
        assert_eq!(candidates.first().map(|c| c.url.as_str()), Some(own));
        assert!(!candidates.iter().any(|c| c.url == cited));
    }

    #[test]
    fn springer_esm_cdn_and_wiley_doi_links_are_kept() {
        let springer = br#"<html><body><a data-test="supp-info-link" href="https://static-content.springer.com/esm/art%3A10.1007%2Fs00000-000-0000-0/MediaObjects/123_2020_0000_MOESM1_ESM.xlsx"></a></body></html>"#;
        let springer_candidates = discover(
            springer,
            "https://link.springer.com/article/10.1007/s00000-000-0000-0",
            &record("10.1007/s00000-000-0000-0"),
        );
        assert!(springer_candidates
            .iter()
            .any(|c| c.kind == Kind::Supplement && c.url.contains("MOESM1_ESM")));

        let wiley_url =
            "https://onlinelibrary.wiley.com/doi/pdfdirect/10.1111/all.14949?download=true";
        let wiley = format!("<a href=\"{wiley_url}\">PDF</a>");
        let candidates = discover(
            wiley.as_bytes(),
            "https://pmc.ncbi.nlm.nih.gov/articles/PMC1/",
            &record("10.1111/all.14949"),
        );
        assert_eq!(candidates.first().map(|c| c.url.as_str()), Some(wiley_url));
    }

    #[test]
    fn ieee_pdf_is_kept_only_when_the_landing_page_confirms_its_document_number() {
        let html = br#"<a href="/stamp/stamp.jsp?arnumber=1234567">PDF</a>"#;
        let found = discover(
            html,
            "https://ieeexplore.ieee.org/document/1234567",
            &record("10.1109/aina.2010.102"),
        );
        assert!(found.iter().any(|candidate| candidate.kind == Kind::Pdf));

        let wrong = discover(
            html,
            "https://ieeexplore.ieee.org/document/7654321",
            &record("10.1109/aina.2010.102"),
        );
        assert!(wrong.is_empty());
    }

    #[test]
    fn psycharchives_html_and_bitstream_links_are_discoverable() {
        let html = br#"<a href="/en/item/abc">Article HTML</a>
            <a href="https://pada.psycharchives.org/bitstream/123e4567-e89b-12d3-a456-426614174000/paper.pdf">PDF</a>"#;
        let found = discover(
            html,
            "https://psycharchives.org/en/item/abc",
            &record("10.23668/psycharchives.12345"),
        );
        assert!(found.iter().any(|candidate| candidate.kind == Kind::Html));
        assert!(found.iter().any(|candidate| candidate.kind == Kind::Pdf));
    }

    #[test]
    fn wrong_doi_and_preview_links_are_rejected() {
        let html = br#"<meta name="citation_doi" content="10.9999/wrong"><a href="https://example.org/10.1234/right.pdf">wrong</a>"#;
        assert!(discover(
            html,
            "https://example.org/article",
            &record("10.1234/right")
        )
        .is_empty());

        let html = br#"<a href="https://example.org/article/preview.pdf">preview</a><a href="https://example.org/article/citation.pdf">citation</a>"#;
        assert!(discover(
            html,
            "https://example.org/article",
            &record("10.1234/right")
        )
        .is_empty());
    }
}
