//! Bounded identity checks, not a PDF renderer. Unsupported fonts, scans and
//! documents without useful front matter are unverified, never a positive hit.
use crate::Record;
use flate2::read::ZlibDecoder;
use regex::Regex;
use std::{io::Read, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

const MAX_FRONT: usize = 512 * 1024;
const MAX_DECODED: usize = 1024 * 1024;
const MAX_TEXT: usize = 16 * 1024;
const TRAILER_TAIL: usize = 4096;

pub(crate) fn integrity(bytes: &[u8]) -> Result<(), String> {
    if !bytes.starts_with(b"%PDF-") {
        return Err("Response is not a PDF".into());
    }
    if bytes.len() < 512 || !has_trailer(bytes) {
        return Err("Truncated or corrupt PDF trailer".into());
    }
    Ok(())
}

pub(crate) fn quick_identity(bytes: &[u8], record: &Record) -> Result<bool, String> {
    let input = &bytes[..bytes.len().min(MAX_FRONT)];
    if let Some(total) = physical_page_count(input) {
        check_page_count(total, record)?;
    }
    let (front, title) = extract_front(input);
    check_front(&front, &title, record)
}

/// Check a native reader's physical page count against the record's printed
/// range. A longer accepted manuscript is valid; only a clear shortfall fails.
pub(crate) fn check_page_count(total: usize, record: &Record) -> Result<(), String> {
    let Some(expected) = record.pages.as_deref().and_then(expected_page_count) else {
        return Ok(());
    };
    if expected < 3 || total.saturating_mul(2) >= expected {
        return Ok(());
    }
    Err(format!(
        "PDF is only {total} of the {expected} pages in the published range ({})",
        record.pages.as_deref().unwrap_or_default()
    ))
}

pub(crate) fn check_pages(pages: &crate::Pages, record: &Record) -> Result<bool, String> {
    check_page_count(pages.page_count, record)?;
    let mut front = String::new();
    for page in pages.pages.iter().take(3) {
        if page.ocr {
            continue;
        }
        let text = page.text.trim();
        // Cover sheets and contents pages sometimes precede a deposited
        // manuscript. Do not search the remaining pages for a cited title.
        let lower = text
            .chars()
            .take(200)
            .collect::<String>()
            .to_ascii_lowercase();
        let cover = lower.starts_with("contents")
            || lower.starts_with("table of contents")
            || lower.contains("repository cover sheet")
            || lower.contains("this is a repository copy");
        if cover && page.number < pages.page_count {
            continue;
        }
        front.push_str(&text.chars().take(MAX_TEXT).collect::<String>());
        if front.chars().filter(|c| c.is_alphabetic()).take(30).count() >= 30 {
            break;
        }
        front.push('\n');
    }
    check_front(&front, "", record)
}

fn check_front(front: &str, embedded_title: &str, record: &Record) -> Result<bool, String> {
    let lower = front.to_lowercase();
    if [
        "purchase pdf",
        "access through your institution",
        "log in to view the full text",
        "your institution does not have access",
        "sign in to download",
        "please sign in",
        "article preview",
        "preview only",
        "abstract only",
        "first page preview",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return Err("PDF is an access wall or preview".into());
    }
    if is_supplement(front, embedded_title) {
        return Err("PDF is supplementary material, not the article".into());
    }

    // Only a bibliography heading ends the front matter. "Preferences"
    // and ordinary mentions of references can occur in the title.
    static BIBLIOGRAPHY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?m)^[ \t]*(?:[0-9]+[.)]?[ \t]+)?",
            r"(?:references|bibliography|literature[ \t]+cited)[ \t]*(?::|\.?[ \t]*\r?$)"
        ))
        .unwrap()
    });
    // "References: a guide" may itself be the recorded title. Only
    // exempt a literal match, never a title cited *after* the heading.
    let known_title = record.title.as_deref().map(|s| s.trim().to_lowercase());
    let text = BIBLIOGRAPHY
        .find_iter(&lower)
        .find(|heading| {
            let marker = heading.as_str().trim_start();
            !(marker.ends_with(':')
                && known_title.as_ref().is_some_and(|title| {
                    title.len() > marker.len()
                        && title.starts_with(marker)
                        && lower[heading.start()..].trim_start().starts_with(title)
                }))
        })
        .map_or(lower.as_str(), |m| &lower[..m.start()]);
    if crate::arxiv::check_stamp(text, record)? {
        return Ok(true);
    }
    let initial_end = text.char_indices().nth(4000).map_or(text.len(), |(i, _)| i);
    let initial = &text[..initial_end];

    let title_match = record.title.as_deref().is_some_and(|expected| {
        let wanted = squash_title(expected);
        wanted.len() >= 8
            && [embedded_title, text]
                .into_iter()
                .any(|s| matches_title(s, &wanted))
    });

    static DOI: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"10\.\d{4,9}/[-._;()/:a-z0-9]+").unwrap());
    let wanted_doi = record.doi.as_deref().map(normalize_doi);
    // Keep word boundaries; only join hard line wraps within the DOI.
    let joined = initial.replace("/\r\n", "/").replace("/\n", "/");
    let initial = joined.as_str();
    let mut requested_doi = false;
    let mut foreign_at = None;
    for found in DOI.find_iter(initial) {
        let id = normalize_doi(found.as_str());
        if wanted_doi.as_deref().is_some_and(|wanted| wanted == id) {
            requested_doi = true;
        } else if wanted_doi.is_some() {
            foreign_at = Some(found.start());
        }
    }

    if requested_doi {
        // A known title is a useful guard against a citing paper or a
        // supplementary PDF that repeats the article DOI. With no title, or
        // with too little text to judge, the DOI is the only useful signal.
        if record.title.is_none()
            || title_match
            || (normalized_len(text) < 40 && !looks_like_citation(initial))
        {
            return Ok(true);
        }
        return Err("PDF cites the requested DOI but does not name the article".into());
    }
    if let Some(at) = foreign_at {
        let preprint = [
            "previously posted",
            "preprint",
            "medrxiv",
            "biorxiv",
            "chemrxiv",
        ]
        .iter()
        .any(|s| initial[..at].contains(s));
        if (title_match && !preprint) || (!title_match && !looks_like_citation(initial)) {
            return Err("PDF declares a different article DOI".into());
        }
    }
    if title_match {
        return Ok(true);
    }

    let substantial = normalized_len(text) >= 30;
    if !record
        .title
        .as_deref()
        .is_some_and(|title| squash_title(title).chars().count() >= 12)
    {
        return Ok(false);
    }
    if substantial {
        return Err("PDF metadata names a different paper".into());
    }
    Ok(false)
}

fn has_trailer(bytes: &[u8]) -> bool {
    let tail = &bytes[bytes.len().saturating_sub(TRAILER_TAIL)..];
    let Some(pos) = tail.windows(5).rposition(|window| window == b"%%EOF") else {
        return false;
    };
    tail[pos + 5..].iter().all(u8::is_ascii_whitespace)
}

fn normalize_doi(value: &str) -> String {
    let lower = value.trim().to_ascii_lowercase();
    let value = lower
        .strip_prefix("https://doi.org/")
        .or_else(|| lower.strip_prefix("http://doi.org/"))
        .or_else(|| lower.strip_prefix("doi:"))
        .unwrap_or(&lower);
    value
        .trim_end_matches(['.', ',', ';', ')', ']', '>'])
        .to_owned()
}

fn looks_like_citation(text: &str) -> bool {
    let lower = text.to_lowercase();
    ["cited", "citation", "et al", "see also", "references"]
        .iter()
        .any(|marker| lower.contains(marker))
}

fn is_supplement(front: &str, embedded_title: &str) -> bool {
    let head = front
        .split_whitespace()
        .take(32)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let markers = [
        "supplementary information",
        "supplementary material",
        "supporting information",
        "supporting material",
        "online appendix",
        "technical appendix",
        "reporting checklist",
    ];
    markers.iter().any(|marker| head.contains(marker))
        || (head
            .split_whitespace()
            .take(8)
            .any(|word| word == "supplement")
            && head.contains("figure"))
        || embedded_title.to_lowercase().contains("supplement")
}

// Match a contiguous title, not a bag of common words. The first column
// stays zero so a local alignment may start anywhere in the front matter.
// One bounded pass also handles long, repetitive inputs without re-scanning.
fn matches_title(text: &str, wanted: &str) -> bool {
    let candidate = squash_title(text);
    if candidate.contains(wanted) {
        return true;
    }
    let wanted: Vec<_> = wanted.chars().collect();
    let n = wanted.len();
    if !(24..=512).contains(&n) || candidate.len() < n * 3 / 4 {
        return false;
    }
    let mut row: Vec<usize> = (0..=n).collect();
    for ch in candidate.chars().take(4096) {
        let mut diagonal = 0;
        for (i, &expected) in wanted.iter().enumerate() {
            let delete = row[i + 1];
            row[i + 1] = (row[i].min(delete) + 1).min(diagonal + usize::from(expected != ch));
            diagonal = delete;
        }
        if row[n] * 100 <= n * 12 {
            return true;
        }
    }
    false
}

fn squash_title(value: &str) -> String {
    let value = strip_title_markup(value);
    value
        .nfkd()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'β' => 'b',
            'μ' => 'u',
            _ => c,
        })
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn strip_title_markup(value: &str) -> String {
    let value = value.replace("&lt;", "<").replace("&gt;", ">");
    let mut output = String::with_capacity(value.len());
    let mut rest = value.as_str();
    while let Some(start) = rest.find('<') {
        output.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            output.push_str(&rest[start..]);
            break;
        };
        let tag = rest[start + 1..start + end]
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let known = tag.starts_with("mml:")
            || matches!(
                tag.as_str(),
                "math"
                    | "mrow"
                    | "mi"
                    | "mn"
                    | "mo"
                    | "semantics"
                    | "annotation"
                    | "sub"
                    | "sup"
                    | "i"
                    | "b"
            );
        if !known {
            output.push_str(&rest[start..start + end + 1]);
        }
        rest = &rest[start + end + 1..];
    }
    output.push_str(rest);
    output
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn normalized_len(value: &str) -> usize {
    squash_title(value).chars().count()
}

fn expected_page_count(value: &str) -> Option<usize> {
    static RANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*[A-Za-z]?(\d+)(?:\s*[-–]\s*[A-Za-z]?(\d+))?\s*$").unwrap()
    });
    let captures = RANGE.captures(value)?;
    let first = captures.get(1)?.as_str().parse::<usize>().ok()?;
    let Some(last) = captures
        .get(2)
        .and_then(|m| m.as_str().parse::<usize>().ok())
    else {
        return Some(1);
    };
    let digits = captures.get(2)?.as_str().len();
    let mut last = last;
    if last < first {
        let factor = 10usize.checked_pow(digits as u32)?;
        last = (first / factor * factor).checked_add(last)?;
        if last < first {
            last = last.checked_add(factor)?;
        }
    }
    let span = last.checked_sub(first)?.checked_add(1)?;
    (1..=400).contains(&span).then_some(span)
}

// Fallback only when native page extraction failed. Inspect complete,
// simple dictionaries. A child /Pages count covers only that subtree;
// the root may be much later in the file than our bounded input.
fn physical_page_count(input: &[u8]) -> Option<usize> {
    use regex::bytes::Regex;
    static DICT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u)<<[^<>]*>>").unwrap());
    static PAGES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u)/Type\s*/Pages\b").unwrap());
    static COUNT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?-u)/Count\s+([0-9]{1,6})\s*(?:/|>>)").unwrap());
    DICT.find_iter(input)
        .filter_map(|m| {
            let dict = m.as_bytes();
            if !PAGES.is_match(dict) || dict.windows(b"/Parent".len()).any(|w| w == b"/Parent") {
                return None;
            }
            let count = COUNT.captures(dict)?.get(1)?.as_bytes();
            std::str::from_utf8(count).ok()?.parse().ok()
        })
        .max()
}

fn extract_front(mut input: &[u8]) -> (String, String) {
    let mut front = String::new();
    let mut title = String::new();
    let mut budget = MAX_DECODED;
    for _ in 0..32 {
        if front.len() >= MAX_TEXT || budget == 0 {
            break;
        }
        let at = input
            .windows(6)
            .position(|w| w == b"stream")
            .unwrap_or(input.len());
        let header = &input[..at];
        // Document properties (timestamps, producer, URIs) are not page text.
        strings(header, &mut title, true);
        if at == input.len() {
            break;
        }
        input = &input[at + 6..];
        let Some(end) = input.windows(9).position(|w| w == b"endstream") else {
            break;
        };
        let stream = input[..end]
            .strip_prefix(b"\r")
            .or_else(|| input[..end].strip_prefix(b"\n"))
            .unwrap_or(&input[..end]);
        let dict = &header[header.len().saturating_sub(512)..];
        if !dict.windows(6).any(|w| w == b"/Image") {
            if dict.windows(12).any(|w| w == b"/FlateDecode") {
                let mut decoded = Vec::new();
                let result = ZlibDecoder::new(stream)
                    .take(budget.min(256 * 1024) as u64)
                    .read_to_end(&mut decoded);
                budget -= decoded.len();
                if result.is_ok() {
                    strings(&decoded, &mut front, false);
                }
            } else {
                strings(stream, &mut front, false);
            }
        }
        input = &input[end + 9..];
    }
    (front, title)
}

fn strings(bytes: &[u8], front: &mut String, title_only: bool) {
    let mut i = 0;
    while i < bytes.len() && front.len() < MAX_TEXT {
        if bytes[i] != b'(' {
            i += 1;
            continue;
        }
        let is_title = bytes[i.saturating_sub(24)..i]
            .trim_ascii_end()
            .ends_with(b"/Title");
        i += 1;
        let mut raw = Vec::new();
        let mut depth = 1usize;
        while i < bytes.len() && front.len() + raw.len() < MAX_TEXT {
            let mut ch = bytes[i];
            i += 1;
            if ch == b'\\' && i < bytes.len() {
                if bytes[i].is_ascii_digit() && bytes[i] <= b'7' {
                    let mut value = 0u8;
                    for _ in 0..3 {
                        if i >= bytes.len() || !bytes[i].is_ascii_digit() || bytes[i] > b'7' {
                            break;
                        }
                        value = value.saturating_mul(8).saturating_add(bytes[i] - b'0');
                        i += 1;
                    }
                    raw.push(value);
                    continue;
                }
                ch = bytes[i];
                i += 1;
            } else if ch == b'(' {
                depth += 1;
            } else if ch == b')' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            raw.push(ch);
        }
        if !title_only || is_title {
            // Preserve run boundaries so a standalone References heading
            // cannot be flattened into the surrounding prose.
            append_text(front, &decode_pdf_string(&raw));
            front.push('\n');
        }
    }
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xfe, 0xff]) {
        return char::decode_utf16(
            bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_be_bytes),
        )
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    }
    if let Ok(value) = std::str::from_utf8(bytes) {
        return value.to_owned();
    }
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

fn append_text(front: &mut String, value: &str) {
    for ch in value.chars() {
        if front.len() >= MAX_TEXT {
            break;
        }
        if !ch.is_control() || ch == '\n' || ch == '\r' || ch == '\t' {
            front.push(ch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verify(bytes: &[u8], record: &Record) -> Result<bool, String> {
        integrity(bytes)?;
        quick_identity(bytes, record)
    }

    fn pdf(body: &str) -> Vec<u8> {
        format!(
            "%PDF-1.7\n1 0 obj << /Type /Pages /Count 1 >> stream\n({body})\nendstream\n{:500}%%EOF",
            ""
        )
        .into_bytes()
    }

    #[test]
    fn replay_fetchpdf_front_page_verdicts() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/fetchpdf-identity.json")).unwrap();
        for case in cases["cases"].as_array().unwrap() {
            let first = case["first"].as_str().unwrap();
            let record = Record {
                doi: Some(case["doi"].as_str().unwrap().into()),
                title: Some(case["title"].as_str().unwrap().into()),
                ..Default::default()
            };
            let text = format!(
                "{first}\n{}",
                (cases["prose"].as_str().unwrap().to_owned() + "\n").repeat(8)
            );
            let hit = check_front(&text, "", &record);
            if first.starts_with("SUPPLEMENTARY") {
                assert!(hit.unwrap_err().contains("supplementary"));
            } else if case["expected"] == "verified" {
                assert_eq!(hit, Ok(true), "{first}");
            } else {
                assert!(hit.is_err(), "{first}: {hit:?}");
            }
        }
    }

    #[test]
    fn contents_and_ocr_do_not_supply_the_identity() {
        let record = Record {
            title: Some("An exact identifying title about physics".into()),
            ..Default::default()
        };
        let mut pages = crate::Pages {
            page_count: 3,
            pages: vec![],
        };
        for text in [
            "Contents\n1 Introduction",
            " ",
            record.title.as_deref().unwrap(),
        ] {
            pages.pages.push(crate::Page {
                number: pages.pages.len() + 1,
                text: text.into(),
                ocr: false,
            });
        }
        assert_eq!(check_pages(&pages, &record), Ok(true));
        pages.pages[2].ocr = true;
        assert_eq!(check_pages(&pages, &record), Ok(false));
        pages.pages[0].text = "Completely unrelated article with sufficient text".into();
        pages.pages[2].ocr = false;
        assert!(check_pages(&pages, &record).is_err());
    }

    #[test]
    fn only_a_bibliography_heading_ends_article_identity_checks() {
        for title in [
            "Patient preferences for primary care delivery",
            "References in clinical education",
            "References: a guide",
        ] {
            let record = Record {
                doi: Some("10.1234/prefs.2025".into()),
                title: Some(title.into()),
                ..Default::default()
            };
            let front=format!("Journal of General Internal Medicine (2025) 40:100-110\n{title}\ndoi:10.1234/prefs.2025");
            assert_eq!(check_front(&front, "", &record), Ok(true));
            for heading in [
                "References:",
                "5. REFERENCES",
                "Bibliography",
                "Literature cited",
            ] {
                assert_eq!(
                    check_front(&format!("{heading}\n{front}"), "", &record),
                    Ok(false)
                );
            }
        }
    }

    #[test]
    fn separate_pdf_strings_cannot_verify_a_cited_paper() {
        let rec = Record {
            doi: Some("10.1234/prefs.2025".into()),
            title: Some("Patient preferences for primary care delivery".into()),
            ..Default::default()
        };
        let citing=pdf("Note) (doi:10.1234/other) (References) (1. Patient preferences for primary care delivery doi:10.1234/prefs.2025");
        assert!(quick_identity(&citing, &rec).is_err());
        let own = pdf("Patient preferences for primary care delivery) (doi:10.1234/prefs.2025");
        assert_eq!(quick_identity(&own, &rec), Ok(true));
    }

    #[test]
    fn metadata_is_not_a_page_text_layer() {
        let meta = b"<< /Producer (Adobe Acrobat Distiller 9) /CreationDate (D:20100101120000Z) /URI (https://doi.org/10.1234/different) >>";
        let record = Record {
            title: Some("Early studies of enzyme kinetics".into()),
            doi: Some("10.1234/main".into()),
            ..Default::default()
        };
        assert_eq!(quick_identity(meta, &record), Ok(false));
        assert_eq!(
            extract_front(b"<< /Title (A document) /Creator (Program) >>")
                .1
                .trim(),
            "A document"
        );
    }

    #[test]
    fn page_count_ignores_child_dictionaries_and_incomplete_roots() {
        let mut bytes =
            b"<< /Type /Pages /Parent 99 0 R /Count 4 >><< /Parent 99 0 R /Count 3 /Type /Pages >>"
                .to_vec();
        bytes.resize(MAX_FRONT, b' ');
        bytes.extend_from_slice(b"<< /Count 20 /Type /Pages >>");
        assert_eq!(physical_page_count(&bytes[..MAX_FRONT]), None);
        assert_eq!(physical_page_count(&bytes), Some(20));
        assert_eq!(physical_page_count(b"<< /Type /Pages /Count 2"), None);
        assert_eq!(
            physical_page_count(b"<< /Type /Pages /Count 2 0 R >>"),
            None
        );
        assert_eq!(
            quick_identity(
                &bytes,
                &Record {
                    pages: Some("101-120".into()),
                    ..Default::default()
                }
            ),
            Ok(false)
        );
    }

    #[test]
    fn identity_is_distinct_from_completeness() {
        let mut record = Record {
            title: Some("A study of safe retrieval".into()),
            doi: Some("10.1234/example".into()),
            ..Default::default()
        };
        let bytes = pdf("A study of safe retrieval doi:10.1234/example");
        assert_eq!(verify(&bytes, &record), Ok(true));
        assert!(verify(&pdf("doi:10.1234/other"), &record).is_err());
        assert!(verify(&pdf("A study of safe retrieval doi:10.1234/other"), &record).is_err());
        assert_eq!(
            verify(
                &pdf("References: A study of safe retrieval doi:10.1234/example"),
                &record
            ),
            Ok(false)
        );
        record.pages = Some("30-45".into());
        assert!(verify(&bytes, &record).is_err());
    }

    #[test]
    fn refuses_html_denial_and_truncation() {
        for bytes in [
            b"<html>login</html>".to_vec(),
            b"%PDF-1.7\n(unfinished)".to_vec(),
            pdf("Article preview - purchase PDF"),
        ] {
            assert!(verify(&bytes, &Record::default()).is_err());
        }
        assert_eq!(
            verify(&pdf("Scanned manuscript"), &Record::default()),
            Ok(false)
        );
    }

    #[test]
    fn unicode_and_near_titles_need_strong_evidence() {
        let record = Record {
            title: Some("Étude β de la récupération scientifique".into()),
            ..Default::default()
        };
        assert_eq!(
            verify(&pdf("Etude b de la recuperation scientifique"), &record),
            Ok(true)
        );
        let near = pdf("Etude b de la recuperation scientifiqe");
        assert_eq!(verify(&near, &record), Ok(true));
        assert!(verify(
            &pdf("A different paper about scientific retrieval"),
            &record
        )
        .is_err());
    }

    #[test]
    fn supplements_and_walls_do_not_pass_identity() {
        let record = Record {
            title: Some("A study of safe retrieval".into()),
            doi: Some("10.1234/example".into()),
            ..Default::default()
        };
        for body in [
            "SUPPLEMENTARY INFORMATION A study of safe retrieval doi:10.1234/example",
            "Access through your institution A study of safe retrieval doi:10.1234/example",
        ] {
            assert!(verify(&pdf(body), &record).is_err());
        }
    }

    #[test]
    fn page_ranges_are_bounded_and_abbreviated_ranges_work() {
        let mut record = Record {
            pages: Some("1049-58".into()),
            ..Default::default()
        };
        assert!(check_page_count(10, &record).is_ok());
        assert!(check_page_count(4, &record).is_err());
        record.pages = Some("e12345".into());
        assert!(check_page_count(1, &record).is_ok());
        record.pages = Some("12, 15, 18".into());
        assert!(check_page_count(1, &record).is_ok());
        record.pages = Some("1-500".into());
        assert!(check_page_count(1, &record).is_ok());
    }

    #[test]
    fn accepted_manuscripts_may_be_longer_than_the_printed_range() {
        let record = Record {
            pages: Some("30-45".into()),
            ..Default::default()
        };
        assert!(check_page_count(16, &record).is_ok());
        assert!(check_page_count(20, &record).is_ok());
    }
}
