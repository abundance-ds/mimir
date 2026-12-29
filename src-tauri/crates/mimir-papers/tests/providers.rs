//! Opt-in provider checks. Never use a browser or institutional credentials.
//! Keep the fixtures in the unit tests authoritative for offline behavior.
use mimir_papers::{fetch, FetchMode, Kind, Request};

// Live cases from fetchpdf's linked-artifact and versioned Figshare tests.
#[tokio::test]
#[ignore = "uses public data repositories"]
async fn public_data_files() {
    for identifier in [
        "10.6084/m9.figshare.34735259.v2",
        "10.1371/journal.pone.0000308",
        "10.1186/s40168-025-02261-0",
    ] {
        let report = fetch(&Request {
            identifier: identifier.into(),
            datasets: true,
            pdf: FetchMode::Never,
            latex: FetchMode::Never,
            ..Default::default()
        })
        .await
        .unwrap();
        let data = report
            .downloads
            .iter()
            .filter(|d| d.origin.kind == Kind::Dataset)
            .collect::<Vec<_>>();
        eprintln!(
            "{identifier}: {:?}, {:?}",
            data.iter()
                .map(|d| (&d.origin.source, &d.origin.label, d.size))
                .collect::<Vec<_>>(),
            report.warnings
        );
        if data.is_empty() || report.warnings.iter().any(|w| w.contains("unavailable")) {
            eprintln!("{:?}", report.attempts);
        }
        if identifier.starts_with("10.6084/") {
            assert!(data.iter().any(|d| d.origin.label.as_deref()
                == Some("tpal_a_2753622_sm2942.docx")
                && d.bytes.starts_with(b"PK")));
        } else if identifier.starts_with("10.1371/") {
            assert!(data
                .iter()
                .any(|d| d.origin.label.as_deref() == Some("Data_S1.xls")
                    && d.bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0])));
        } else {
            // The article links its analysis code on Zenodo and primary data on Dryad.
            // Dryad can refuse file transfers even when the listing is public.
            assert!(data.iter().any(|d| d.origin.url.contains("zenodo.org/")
                && d.origin.label.as_deref() == Some("Network_Analyses_(G9).R")));
            let log = serde_json::to_string(&report.attempts).unwrap();
            assert!(log.contains("dryad.h44j0zpwg"));
            if !data
                .iter()
                .any(|d| d.origin.label.as_deref() == Some("G9_Metadata.csv"))
            {
                assert!(
                    log.contains("4572540")
                        && report.warnings.iter().any(|w| w.contains("unavailable"))
                );
            }
        }
    }
}

#[tokio::test]
#[ignore = "sends public identifiers to publication services"]
async fn public_provider_matrix() {
    // Distinct hosts, article formats, manuscript versions, and access policies.
    let papers = [
        ("10.7554/elife.32822", "scholarly literature"),
        ("10.5194/essd-15-5301-2023", "global carbon budget"),
        ("10.48550/arxiv.1706.03762", "attention is all you need"),
        ("10.21105/joss.03021", "seaborn"),
        ("10.1103/physrevlett.116.061102", "gravitational waves"),
        ("10.1038/s41586-020-2649-2", "array programming"),
        ("10.3847/2041-8213/ab0ec7", "first m87"),
        ("10.3390/rs12030470", "bistatic"),
        ("10.1111/2041-210x.12062", "secondary extinctions"),
        ("10.3389/fninf.2017.00019", "weighted brain networks"),
        ("23903748", "thermometry"),
        ("PMC1817752", "sharing detailed research data"),
    ];
    let mut available = 0;
    for (identifier, expected) in papers {
        let latex = if identifier.contains("arxiv.") {
            FetchMode::Always
        } else {
            FetchMode::Fallback
        };
        let report = fetch(&Request {
            identifier: identifier.to_owned(),
            latex,
            ..Default::default()
        })
        .await
        .unwrap();
        let title = report
            .record
            .title
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        let full = report.downloads.iter().find(|f| {
            f.origin.kind == Kind::Markdown
                || (f.origin.kind == Kind::Pdf && f.verification == "verified")
        });
        eprintln!(
            "{identifier}: {} requests, {:?}, {:?}",
            report.attempts.len(),
            report
                .downloads
                .iter()
                .map(|d| (&d.origin.source, d.origin.kind, d.verification))
                .collect::<Vec<_>>(),
            report.warnings
        );
        if !title.is_empty() {
            assert!(title.contains(expected), "{identifier}: {title}");
        }
        if let Some(full) = full {
            assert_eq!(full.size, full.bytes.len());
            assert!(!full.bytes.is_empty());
            if full.origin.kind == Kind::Markdown {
                let text = std::str::from_utf8(&full.bytes).unwrap().to_lowercase();
                let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
                assert!(
                    normalized.contains(expected),
                    "{identifier}: expected '{expected}' in article, got {:?}",
                    normalized.chars().take(185).collect::<String>()
                );
            }
            available += 1;
        } else {
            eprintln!(
                "{identifier} unavailable: {:?}",
                report
                    .attempts
                    .iter()
                    .map(|a| &a.outcome)
                    .collect::<Vec<_>>()
            );
        }
        if latex == FetchMode::Always {
            assert!(report
                .downloads
                .iter()
                .any(|d| d.origin.kind == Kind::Latex && d.verification == "source_format"));
        }
        assert!(report.attempts.len() <= 60);
    }
    eprintln!(
        "{available}/{} structured or verified PDF copies",
        papers.len()
    );
    // Live failures are possible. A complete outage must not pass as success.
    assert!(available >= papers.len() * 2 / 3);
}
