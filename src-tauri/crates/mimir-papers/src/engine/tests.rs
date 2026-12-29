use super::*;
use crate::PdfMode;
use url::Url;

const ARTICLE: &[u8] = include_bytes!("../../tests/fixtures/article.xml");
const META: &[u8] = br#"{"resultList":{"result":[{"doi":"10.1234/traffic","pmid":"123456","pmcid":"PMC1234567","title":"Travel times on two city routes","hasPDF":"Y","isOpenAccess":"Y"}]}}"#;
const CSV: &[u8] = b"route,minutes\nA,12.5\nB,11\n";
const PDF: &[u8] = include_bytes!("../../tests/fixtures/paper.pdf");

type Reply = (u16, &'static str, &'static [u8]);
fn fixture(url: &Url) -> Reply {
    match url.path() {
        "/europepmc/webservices/rest/search" => (200, "application/json", META),
        "/europepmc/webservices/rest/PMC1234567/fullTextXML" => (200, "application/xml", ARTICLE),
        "/trips.csv" => (200, "text/csv", CSV),
        "/articles/PMC1234567" => (200, "application/pdf", PDF),
        _ => (404, "text/plain", b"missing"),
    }
}

fn request() -> Request {
    Request {
        identifier: "10.1234/traffic".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn xml_first_and_markdown_preserves_the_evidence() {
    let mut session = Session::new().unwrap();
    session.replay = Some(|url| {
        assert!(!url.as_str().contains("pdf=render"));
        assert_ne!(url.path(), "/trips.csv");
        fixture(url)
    });
    let report = retrieve(&mut session, &request()).await.unwrap();
    assert_eq!(report.downloads.len(), 3, "{:?}", report.attempts);
    assert_eq!(report.downloads[2].origin.kind, Kind::References);
    let refs: serde_json::Value = serde_json::from_slice(&report.downloads[2].bytes).unwrap();
    assert_eq!(refs["references"][0]["doi"], "10.1234/cited");
    assert_eq!(refs["citations"].as_array().unwrap().len(), 0);
    assert_eq!(report.downloads[0].bytes, ARTICLE);
    assert_eq!(report.downloads[1].origin.kind, Kind::Markdown);
    let md = std::str::from_utf8(&report.downloads[1].bytes).unwrap();
    // Semantic invariants from fetchpdf 0.1.13 jats_to_markdown on this same fixture.
    for value in [
        "## Methods",
        "travel time on both routes",
        "12.5",
        "minutes. Route B was faster.",
        "colspan=\"2\"",
        "rowspan=\"2\"",
        "Times are in minutes.",
        "Map of the routes.",
    ] {
        assert!(md.contains(value), "missing {value} in {md}");
    }
    assert!(!md.contains("Unrelated study"));
    assert_eq!((report.tables, report.figures_referenced), (1, 1));
}

#[tokio::test]
async fn requested_extras_do_not_replace_or_invalidate_full_text() {
    let mut session = Session::new().unwrap();
    session.replay = Some(fixture);
    let report = retrieve(
        &mut session,
        &Request {
            pdf: PdfMode::Always,
            supplementary: true,
            ..request()
        },
    )
    .await
    .unwrap();
    for (kind, bytes) in [
        (Kind::Xml, ARTICLE),
        (Kind::Pdf, PDF),
        (Kind::Supplement, CSV),
    ] {
        assert!(
            report
                .downloads
                .iter()
                .any(|d| d.origin.kind == kind && d.bytes == bytes),
            "missing {kind:?}: {:?}",
            report.attempts
        );
    }
}

#[tokio::test]
async fn denial_and_bad_xml_do_not_count_as_full_text() {
    let mut session = Session::new().unwrap();
    session.replay = Some(|url| {
        if url.path().ends_with("fullTextXML") {
            (
                200,
                "application/xml",
                b"<article><front><abstract>Abstract only</abstract></front></article>",
            )
        } else if url.path().ends_with("efetch.fcgi") {
            (200, "application/xml", b"<!-- access denied --><article/>")
        } else {
            fixture(url)
        }
    });
    let report = retrieve(&mut session, &request()).await.unwrap();
    assert!(!report
        .downloads
        .iter()
        .any(|d| matches!(d.origin.kind, Kind::Xml | Kind::Html | Kind::Markdown)));
    #[cfg(target_os = "macos")]
    assert_eq!(report.downloads[1].origin.kind, Kind::Pages);
    assert_eq!(report.downloads[0].origin.kind, Kind::Pdf);
    assert_eq!(report.downloads[0].verification, "verified");
    let strict = retrieve(
        &mut session,
        &Request {
            pdf: PdfMode::Never,
            ..request()
        },
    )
    .await
    .unwrap();
    assert!(strict.downloads.is_empty());
}

#[tokio::test]
async fn landing_page_discovers_better_xml_and_repository_files() {
    fn replay(url: &Url) -> Reply {
        match (url.host_str().unwrap(), url.path()) {
            ("doi.org", _) => (302, "https://publisher.example/article", b""),
            ("publisher.example", "/article") => (200,"text/html",br#"<html><head>
                <meta name="citation_doi" content="10.1234/traffic">
                <meta name="citation_xml_url" content="/article.xml">
                <meta name="citation_pdf_url" content="/paper.pdf">
                </head><body>Abstract</body></html>"#),
            ("publisher.example", "/paper.pdf") => panic!("a PDF was not needed"),
            ("publisher.example", "/article.xml") => (200, "application/xml", ARTICLE),
            ("api.datacite.org", _) => (200, "application/json", br#"{"data":[{"attributes":{"doi":"10.5281/zenodo.1234","types":{"resourceTypeGeneral":"Dataset"},"relatedIdentifiers":[{"relatedIdentifier":"10.1234/traffic","relationType":"IsSupplementTo"}]}}]}"#),
            ("zenodo.org", "/api/records/1234") => (200, "application/json", br#"{"files":[{"key":"routes.csv","links":{"self":"https://zenodo.org/api/files/1234/routes.csv"}}]}"#),
            ("zenodo.org", "/api/files/1234/routes.csv") => (200, "text/csv", CSV),
            _ => (404, "text/plain", b"missing"),
        }
    }
    let mut http = Session::new().unwrap();
    http.replay = Some(replay);
    let result = retrieve(
        &mut http,
        &Request {
            datasets: true,
            ..request()
        },
    )
    .await
    .unwrap();
    let kinds = result
        .downloads
        .iter()
        .map(|d| d.origin.kind)
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [Kind::Xml, Kind::Markdown, Kind::References, Kind::Dataset],
        "{:?}",
        result.attempts
    );
    assert_eq!(result.downloads[3].bytes, CSV);
}

#[tokio::test]
async fn plos_mirrors_are_fallbacks_not_duplicate_transfers() {
    let links = [
        Candidate::new(Kind::Supplement,"pmc_s3","https://pmc-oa-opendata.s3.amazonaws.com/PMC1817752.1/pone.0000308.s001.doc"),
        Candidate::new(Kind::Supplement,"publisher","https://journals.plos.org/plosone/article/file?type=supplementary&id=10.1371/journal.pone.0000308.s001"),
        Candidate::new(Kind::Supplement,"plos","https://journals.plos.org/plosone/article/file?id=10.1371%2Fjournal.pone.0000308.s001&type=supplementary")
    ];
    let mut http = Session::new().unwrap();
    http.replay = Some(|_| (200, "text/csv", CSV));
    let mut downloads = vec![];
    let mut warnings = vec![];
    extras(
        &mut http,
        Kind::Supplement,
        &links,
        &mut downloads,
        &mut warnings,
    )
    .await;
    assert_eq!(http.attempts.len(), 1);
    downloads.clear();
    http.replay = Some(|url| {
        if url.path().ends_with(".doc") {
            (404, "text/plain", b"missing")
        } else {
            (200, "text/csv", CSV)
        }
    });
    extras(
        &mut http,
        Kind::Supplement,
        &links,
        &mut downloads,
        &mut warnings,
    )
    .await;
    assert_eq!(http.attempts.len(), 3);
    assert_eq!(downloads.len(), 1);
    assert!(warnings.is_empty());
}

#[tokio::test]
async fn source_is_below_structured_text_and_above_pdf_and_can_be_disabled() {
    const TEX: &[u8] = br"\documentclass{article}\begin{document}Title\end{document}";
    fn stored(url: &Url) -> Reply {
        match (url.domain(),url.path()) {
            (Some("api.openalex.org"),_)=>(200,"application/json",br#"{"doi":"10.1234/traffic","locations":[{"is_oa":true,"pdf_url":"https://arxiv.org/pdf/1706.03762","version":"publishedVersion"}]}"#),
            (_,"/e-print/1706.03762")=>(200,"application/x-tex",TEX),
            (_,"/pdf/1706.03762")=>(200,"application/pdf",PDF),
            _=>fixture(url)
        }
    }
    for (use_xml, mode, primary, source) in [
        (true, FetchMode::Fallback, Kind::Xml, false),
        (true, FetchMode::Always, Kind::Xml, true),
        (false, FetchMode::Fallback, Kind::Latex, true),
        (false, FetchMode::Never, Kind::Pdf, false),
    ] {
        let mut http = Session::new().unwrap();
        http.replay = if use_xml {
            Some(stored)
        } else {
            Some(|url| {
                if url.path().ends_with("/search") {
                    (404, "text/plain", b"")
                } else {
                    stored(url)
                }
            })
        };
        let report = retrieve(
            &mut http,
            &Request {
                latex: mode,
                ..request()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            report.downloads[0].origin.kind, primary,
            "{:?}",
            report.attempts
        );
        let file = report
            .downloads
            .iter()
            .find(|f| f.origin.kind == Kind::Latex);
        assert_eq!(file.is_some(), source);
        assert_eq!(
            serde_json::to_string(&report.attempts)
                .unwrap()
                .contains("/e-print/"),
            source
        );
        if let Some(file) = file {
            assert_eq!(file.bytes, TEX);
            assert_eq!(file.origin.version.as_deref(), Some("submittedVersion"));
            assert!(report.downloads.iter().all(|d| d.origin.kind != Kind::Pdf));
        }
    }
}

#[tokio::test]
async fn fall_through_a_wrong_core_copy_to_a_verified_archive() {
    let mut http = Session::new().unwrap();
    http.replay = Some(|url| {
        match url.domain(){
        Some("api.core.ac.uk")=>(200,"application/json",br#"{"results":[{"doi":"10.1234/traffic","downloadUrl":"https://other.example/other.pdf"}]}"#),
        Some("other.example")=>(200,"application/pdf",b"%PDF-1.6\npreview"),
        Some("scholar.archive.org")=>(302,"https://web.archive.org/web/20200101120000if_/https://repo.example/work.pdf",b""),
        Some("web.archive.org")=>{
            assert!(url.path().contains("120000id_/"));
            (200,"application/pdf",PDF)
        }
        _=>(404,"text/plain",b"missing")
    }
    });
    let report = retrieve(&mut http, &request()).await.unwrap();
    let file = &report.downloads[0];
    assert_eq!(file.verification, "verified");
    assert_eq!(file.origin.source, "ia_scholar");
}

#[tokio::test]
async fn library_runs_only_after_public_retrieval_and_never_uses_discovered_urls() {
    fn replay(url: &Url) -> Reply {
        if url.domain() == Some("doi.org") {
            (302, "https://publisher.example/landing?token=private", b"")
        } else {
            (404, "text/plain", b"missing")
        }
    }
    let mut session = Session::new().unwrap();
    session.replay = Some(replay);
    let mut req = Request {
        identifier: "10.1038/traffic".into(),
        ..Default::default()
    };
    let unused = |_| async { panic!("no browser access expected") };
    let public = run(&mut session, &req, unused).await.unwrap();
    assert!(public.downloads.is_empty());
    req.institutional = true;
    let denied = run(&mut session, &req, |_| async {
        Err(LibraryError::SignInRequired)
    })
    .await
    .unwrap();
    assert!(denied.downloads.is_empty());
    assert!(denied.warnings.iter().any(|w| w.contains("signin")));
    let wrong = run(&mut session, &req, |_| async { Ok(PDF.to_vec()) })
        .await
        .unwrap();
    assert!(wrong.downloads.is_empty());
    static MATCHING: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
        let mut bytes = PDF.to_vec();
        let pos = bytes.windows(7).position(|w| w == b"10.1234").unwrap();
        bytes[pos..pos + 7].copy_from_slice(b"10.1038");
        bytes
    });
    let report = run(&mut session, &req, |route| async move {
        assert_eq!(
            route.pdf.as_deref(),
            Some("https://www.nature.com/articles/traffic.pdf")
        );
        Ok(MATCHING.clone())
    })
    .await
    .unwrap();
    let output = serde_json::to_string(&report).unwrap();
    assert!(!output.contains("private") && !output.contains("token="));
    assert_eq!(report.downloads[0].verification, "verified");
    assert_eq!(report.downloads[0].origin.source, "institution");
    assert_eq!(
        report.downloads[0].origin.url,
        "https://www.nature.com/articles/traffic.pdf"
    );
    assert_eq!(report.attempts.last().unwrap().outcome, "verified PDF");
    let mut session = Session::new().unwrap();
    session.replay = Some(|url| {
        if url.domain() == Some("www.nature.com") {
            (200, "application/pdf", PDF)
        } else {
            (404, "text/plain", b"")
        }
    });
    // A public PDF for another DOI must not count as a public success.
    let mut callback = false;
    let result = run(&mut session, &req, |_| {
        callback = true;
        async { Err(LibraryError::NoDownload) }
    })
    .await
    .unwrap();
    assert!(callback);
    assert!(result.downloads.iter().all(|d| d.origin.kind != Kind::Pdf));
    session.replay = Some(|url| match url.domain() {
        Some("www.nature.com") => (200, "application/pdf", MATCHING.as_slice()),
        _ => (404, "text/plain", b""),
    });
    let public = run(&mut session, &req, unused).await.unwrap();
    assert_eq!(public.downloads[0].origin.source, "www.nature.com");
}

#[tokio::test]
#[ignore = "uses public paper services"]
async fn live_nature_example() {
    let report = fetch(&Request {
        identifier: "10.1038/nature12373".into(),
        figures: true,
        supplementary: true,
        ..Default::default()
    })
    .await
    .unwrap();
    eprintln!("{}", serde_json::to_string_pretty(&report).unwrap());
    let refs = report
        .downloads
        .iter()
        .find(|f| f.origin.kind == Kind::References)
        .unwrap();
    let data: serde_json::Value = serde_json::from_slice(&refs.bytes).unwrap();
    let records = data["references"].as_array().unwrap();
    let sites = data["citations"].as_array().unwrap();
    eprintln!(
        "{} references, {} DOI, {} from Crossref, {} citations, {} unresolved, {} inferred",
        records.len(),
        records.iter().filter(|r| r["doi"].is_string()).count(),
        records
            .iter()
            .filter(|r| r["doi_source"] == "crossref")
            .count(),
        sites.len(),
        sites
            .iter()
            .filter(|r| r["unresolved"].as_array().is_some_and(|s| !s.is_empty()))
            .count(),
        sites
            .iter()
            .map(|r| r["inferred"].as_array().map_or(0, Vec::len))
            .sum::<usize>()
    );
    assert_eq!(records.len(), 30);
    assert!(sites.len() >= 40);
    assert!(report
        .downloads
        .iter()
        .any(|d| d.origin.kind == Kind::Markdown
            && String::from_utf8_lossy(&d.bytes)
                .to_lowercase()
                .contains("thermometry")));
}
