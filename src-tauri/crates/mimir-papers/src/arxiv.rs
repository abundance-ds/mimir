//! arXiv's HTML and e-print tiers are distinct. Save the original source,
//! never compile it or unpack a file into the download directory.
use crate::{http::MIB, Candidate, Download, Kind, Record, Session};
use flate2::read::MultiGzDecoder;
use regex::Regex;
use std::{
    io::{self, Read},
    sync::LazyLock,
};
use url::Url;

pub(crate) fn valid_id(id: &str) -> bool {
    static ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:[0-9]{2}(?:0[1-9]|1[0-2])\.[0-9]{4,5}|[a-zA-Z][a-zA-Z.\-]{0,30}/[0-9]{7})(?:v[1-9][0-9]{0,3})?$"
    ).unwrap()
    });
    ID.is_match(id)
}

fn url_id(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if !matches!(
        url.domain()?,
        "arxiv.org" | "www.arxiv.org" | "export.arxiv.org" | "ar5iv.labs.arxiv.org"
    ) || crate::http::check(&url).is_err()
    {
        return None;
    }
    let (kind, id) = url.path().strip_prefix('/')?.split_once('/')?;
    if !matches!(kind, "abs" | "pdf" | "html" | "e-print" | "src") {
        return None;
    }
    let id = id.strip_suffix(".pdf").unwrap_or(id);
    valid_id(id).then(|| id.to_owned())
}

/// Trust a DOI-shaped arXiv identifier or an unambiguous article location
/// returned by a matched provider. Never learn it from citation links.
pub(crate) fn identifier(record: &Record, links: &[Candidate]) -> Option<String> {
    if let Some(id) = record
        .doi
        .as_deref()
        .and_then(|d| d.strip_prefix("10.48550/arxiv."))
    {
        return valid_id(id).then(|| id.to_owned());
    }
    let mut ids = links
        .iter()
        .filter(|l| {
            matches!(l.kind, Kind::Html | Kind::Pdf)
                && matches!(
                    l.source.as_str(),
                    "openalex" | "semantic-scholar" | "unpaywall" | "crossref" | "datacite"
                )
        })
        .filter_map(|l| url_id(&l.url));
    let id = ids.next()?;
    ids.all(|other| other == id).then_some(id)
}

/// A typeset marginal stamp identifies a direct arXiv submission. A
/// citation to that submission, or a match in OCR text, is not a stamp.
pub(crate) fn check_stamp(text: &str, record: &Record) -> Result<bool, String> {
    let Some(wanted) = record
        .doi
        .as_deref()
        .and_then(|d| d.strip_prefix("10.48550/arxiv."))
    else {
        return Ok(false);
    };
    static STAMP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^[ \t]*arxiv:([a-z0-9.\-/]+v[1-9][0-9]*)(?:[ \t]+\[[a-z.\-]+\])?(?:[ \t]+[0-9]{1,2} [a-z]{3} [0-9]{4})?[ \t]*\r?$").unwrap()
    });
    let Some(hit) = STAMP.captures(text) else {
        return Ok(false);
    };
    let id = &hit[1];
    if !valid_id(id) {
        return Ok(false);
    }
    if id == wanted || id.rsplit_once('v').is_some_and(|(base, _)| base == wanted) {
        Ok(true)
    } else {
        Err("PDF is stamped with a different arXiv identifier".into())
    }
}

pub(crate) fn links(id: &str) -> Vec<Candidate> {
    let mut links = vec![
        Candidate::new(Kind::Html, "arxiv", format!("https://arxiv.org/html/{id}")),
        Candidate::new(
            Kind::Html,
            "ar5iv",
            format!("https://ar5iv.labs.arxiv.org/html/{id}"),
        ),
        Candidate::new(Kind::Pdf, "arxiv", format!("https://arxiv.org/pdf/{id}")),
    ];
    for link in &mut links {
        mark(link, id);
    }
    links
}

fn mark(link: &mut Candidate, id: &str) {
    link.version = Some("submittedVersion".into());
    link.label = Some(format!("arXiv:{id}"));
}

/// Provider redirects can reveal a preprint even when an index describes
/// its landing page as the journal version. Reject a different submission.
pub(crate) fn check_redirect(link: &mut Candidate, final_url: &str, record: &Record) -> bool {
    let Some(actual) = url_id(final_url) else {
        return true;
    };
    if let Some(expected) = identifier(record, &[]).or_else(|| url_id(&link.url)) {
        if !same_submission(&expected, &actual) {
            return false;
        }
    }
    mark(link, &actual);
    true
}

fn same_submission(expected: &str, actual: &str) -> bool {
    actual == expected
        || actual.rsplit_once('v').is_some_and(|(base, rev)| {
            base == expected && !rev.is_empty() && rev.bytes().all(|b| b.is_ascii_digit())
        })
}

pub(crate) fn label_location(link: &mut Candidate) {
    if let Some(id) = url_id(&link.url) {
        mark(link, &id);
    }
}

pub(crate) async fn source(http: &mut Session, id: &str) -> Option<Download> {
    for host in ["export.arxiv.org", "arxiv.org"] {
        let url = format!("https://{host}/e-print/{id}");
        let Ok(response) = http
            .get(
                "arxiv-eprint",
                &url,
                "application/gzip,application/x-tar,application/x-tex,*/*;q=0.1",
                40 * MIB,
            )
            .await
        else {
            continue;
        };
        if !url_id(&response.url).is_some_and(|actual| same_submission(id, &actual)) {
            http.outcome("E-print redirect does not match the requested arXiv identifier");
            continue;
        }
        if response.bytes.starts_with(b"%PDF-") {
            http.outcome("PDF-only submission, not LaTeX source");
            return None;
        }
        // Bounded streaming inspection can still be CPU intensive. Do not
        // hold up the async runtime or duplicate the original buffer.
        let (mut response, format) = tokio::task::spawn_blocking(move || {
            let format = classify(&response.bytes);
            (response, format)
        })
        .await
        .ok()?;
        let Some(format) = format else {
            http.outcome("Invalid or oversized e-print source");
            continue;
        };
        response.content_type = format.into();
        let mut origin = Candidate::new(Kind::Latex, "arxiv-eprint", url);
        mark(&mut origin, id);
        http.outcome("accepted arXiv source");
        return Some(Download::new(origin, response, "source_format"));
    }
    None
}

fn classify(bytes: &[u8]) -> Option<&'static str> {
    let gzip = bytes.starts_with(&[0x1f, 0x8b]);
    let reader: Box<dyn Read + '_> = if gzip {
        Box::new(MultiGzDecoder::new(bytes))
    } else {
        Box::new(bytes)
    };
    let mut input = reader.take((64 * MIB + 1) as u64);
    let mut prefix = Vec::new();
    input
        .by_ref()
        .take(32 * 1024)
        .read_to_end(&mut prefix)
        .ok()?;
    if prefix.starts_with(b"%PDF-") {
        return None;
    }
    let tar = prefix.len() >= 512 && tar::Header::from_byte_slice(&prefix[..512]).cksum().is_ok();
    if tar {
        let mut archive = tar::Archive::new(prefix.as_slice().chain(&mut input));
        let mut tex = false;
        for (i, file) in archive.entries().ok()?.raw(true).enumerate() {
            let mut file = file.ok()?;
            if i >= 2048 || file.size() > 64 * MIB as u64 {
                return None;
            }
            if file.header().entry_type().is_file()
                && file.size() > 0
                && file
                    .path()
                    .ok()?
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("tex"))
            {
                tex = true;
            }
            if io::copy(&mut file, &mut io::sink()).ok()? != file.size() {
                return None;
            }
        }
        if !tex {
            return None;
        }
    } else {
        let text = String::from_utf8_lossy(&prefix);
        if text.contains('\0')
            || text.trim_start().starts_with('<')
            || ![
                "\\documentclass",
                "\\documentstyle",
                "\\begin{document}",
                "\\input",
                "\\bye",
            ]
            .iter()
            .any(|marker| text.contains(marker))
        {
            return None;
        }
    }
    // Consume the trailer for CRC verification; reject expansion overflow.
    io::copy(&mut input, &mut io::sink()).ok()?;
    if input.limit() == 0 {
        return None;
    }
    Some(match (tar, gzip) {
        (true, true) => "application/x-tar+gzip",
        (true, false) => "application/x-tar",
        (false, true) => "application/x-tex+gzip",
        (false, false) => "application/x-tex",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(vec![], Default::default());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }
    #[test]
    fn a_margin_stamp_is_not_a_reference_or_a_different_revision() {
        let record = crate::parse_identifier("10.48550/arxiv.1402.4848").unwrap();
        let stamp = "arxiv:1402.4848v1  [quant-ph]  19 feb 2014";
        assert_eq!(check_stamp(stamp, &record), Ok(true));
        assert_eq!(
            check_stamp(&format!("[12] authors {stamp}"), &record),
            Ok(false)
        );
        assert_eq!(
            check_stamp(&format!("{stamp}, see also"), &record),
            Ok(false)
        );
        assert!(check_stamp("arxiv:2408.01234v1", &record).is_err());
        let record = crate::parse_identifier("10.48550/arxiv.1402.4848v2").unwrap();
        assert!(check_stamp(stamp, &record).is_err());
        let mut link = Candidate::new(Kind::Pdf, "openalex", "https://arxiv.org/pdf/1402.4848v1");
        assert!(!check_redirect(
            &mut link,
            "https://arxiv.org/pdf/1402.4848v1",
            &record
        ));
        assert!(same_submission("1402.4848", "1402.4848v1"));
        assert!(!same_submission("1402.4848v1", "1402.4848v2"));
    }

    #[test]
    fn versioned_and_legacy_ids_must_belong_to_the_requested_paper() {
        for id in [
            "0704.0001",
            "1706.03762v7",
            "hep-th/9901001",
            "math.GT/0309136v2",
        ] {
            assert!(valid_id(id));
        }
        for id in [
            "123",
            "1706.123456",
            "hep-th/1234567/other",
            "1706.12345v0",
            "1713.01234",
            "../foo",
            "1706.1234?key=1",
        ] {
            assert!(!valid_id(id));
        }
        let record = crate::parse_identifier("10.1103/physrevlett.116.061102").unwrap();
        let mut links = vec![Candidate::new(
            Kind::Pdf,
            "openalex",
            "https://arxiv.org/pdf/1602.03837.pdf",
        )];
        assert_eq!(identifier(&record, &links).as_deref(), Some("1602.03837"));
        links.push(Candidate::new(
            Kind::Html,
            "openalex",
            "https://arxiv.org/abs/1602.03838",
        ));
        assert_eq!(identifier(&record, &links), None);
        assert_eq!(url_id("https://arxiv.org.example.org/pdf/1602.03837"), None);
    }
    #[tokio::test]
    #[ignore = "uses the public arXiv source service"]
    async fn live_source() {
        let mut http = Session::new().unwrap();
        let file = source(&mut http, "1706.03762").await;
        eprintln!("{:?}", http.attempts);
        let file = file.unwrap();
        eprintln!("{} {} bytes", file.content_type, file.size);
        assert_eq!(file.origin.kind, Kind::Latex);
        assert_eq!(file.origin.version.as_deref(), Some("submittedVersion"));
    }

    #[test]
    fn distinguishes_source_bundles_single_files_and_pdf_only_submissions() {
        let tex = br"\documentclass{article}\begin{document}Hello\end{document}";
        assert_eq!(classify(tex), Some("application/x-tex"));
        assert_eq!(classify(&gzip(tex)), Some("application/x-tex+gzip"));
        let mut bundle = tar::Builder::new(vec![]);
        let mut header = tar::Header::new_gnu();
        header.set_size(tex.len() as u64);
        header.set_cksum();
        bundle
            .append_data(&mut header, "src/main.tex", tex.as_slice())
            .unwrap();
        let bytes = bundle.into_inner().unwrap();
        assert_eq!(classify(&bytes), Some("application/x-tar"));
        assert_eq!(classify(&bytes[..520]), None);
        let mut compressed = gzip(&bytes);
        assert_eq!(classify(&compressed), Some("application/x-tar+gzip"));
        compressed.pop();
        assert_eq!(classify(&compressed), None);
        for invalid in [
            b"%PDF-1.6".as_slice(),
            b"<html>not a \\documentclass</html>",
            b"denied",
            b"\x1f\x8bwrong",
        ] {
            assert_eq!(classify(invalid), None);
            assert_eq!(classify(&gzip(invalid)), None);
        }
    }
}
