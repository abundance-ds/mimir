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

pub(crate) fn verify(bytes: &[u8], record: &Record) -> Result<bool, String> {
    if !bytes.starts_with(b"%PDF-") {
        return Err("Response is not a PDF".into());
    }
    if bytes.len() < 512
        || !bytes[bytes.len().saturating_sub(4096)..]
            .windows(5)
            .any(|w| w == b"%%EOF")
    {
        return Err("Truncated PDF".into());
    }
    let input = &bytes[..bytes.len().min(MAX_FRONT)];
    let (front, title) = extract_front(input);
    if record
        .pages
        .as_deref()
        .is_some_and(|pages| is_preview(input, pages))
    {
        return Err("PDF is much shorter than the published page range".into());
    }
    check_front(&front, &title, record)
}

pub(crate) fn check_front(front: &str, title: &str, record: &Record) -> Result<bool, String> {
    let lower = front.to_ascii_lowercase();
    if [
        "purchase pdf",
        "access through your institution",
        "log in to view the full text",
        "your institution does not have access",
        "sign in to download",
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
    // Never use a DOI from a list of cited papers as an identity signal.
    let end = ["references", "bibliography", "literature cited"]
        .iter()
        .filter_map(|word| lower.find(word))
        .min()
        .unwrap_or(lower.len());
    let text = &lower[..end];
    let initial = &text[..text.char_indices().nth(4000).map_or(text.len(), |(i, _)| i)];
    static DOI: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"10\.\d{4,9}/[-._;()/:a-z0-9]+").unwrap());
    let title_match = record
        .title
        .as_deref()
        .is_some_and(|expected| matches_title(title, expected) || matches_title(initial, expected));
    if let Some(expected) = record.doi.as_deref() {
        if let Some(found) = DOI.find(initial) {
            let id = found.as_str().trim_end_matches(['.', ',', ';', ')', ']']);
            if expected.trim_end_matches(')').eq_ignore_ascii_case(id) {
                return Ok(true);
            }
            if initial[..found.start()]
                .trim_end_matches([' ', ':'])
                .ends_with("doi")
            {
                return Err("PDF declares a different article DOI".into());
            }
        }
    }
    for (label, id) in [
        ("pmid", record.pmid.as_deref()),
        ("pmcid", record.pmcid.as_deref()),
    ] {
        if let Some(id) = id {
            if initial.split_once(label).is_some_and(|(_, s)| {
                s.trim_start_matches([' ', ':', '#'])
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .is_some_and(|v| v.eq_ignore_ascii_case(id))
            }) {
                return Ok(true);
            }
        }
    }
    if !title_match && title.split_whitespace().count() >= 5 && record.title.is_some() {
        return Err("PDF metadata names a different paper".into());
    }
    Ok(title_match)
}

fn matches_title(text: &str, expected: &str) -> bool {
    let squash = |value: &str| {
        value
            .nfkd()
            .flat_map(char::to_lowercase)
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let wanted = squash(expected);
    wanted.len() >= 12 && squash(text).contains(&wanted)
}

fn is_preview(input: &[u8], pages: &str) -> bool {
    let Some((a, b)) = pages.split_once(['-', '–']) else {
        return false;
    };
    let (Ok(first), Ok(last)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) else {
        return false;
    };
    let expected = last.saturating_sub(first).saturating_add(1);
    if expected < 4 {
        return false;
    }
    static COUNT: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(r"/Count\s+(\d{1,5})\b").unwrap());
    // A nested Pages object may contain only part of the tree. Require
    // a root page dictionary, not an arbitrary outline or sub-tree count.
    input
        .split(|&v| v == b'>')
        .filter(|part| {
            part.windows(6).any(|w| w == b"/Pages") && !part.windows(7).any(|w| w == b"/Parent")
        })
        .filter_map(|part| COUNT.captures(part))
        .filter_map(|cap| std::str::from_utf8(&cap[1]).ok()?.parse::<u32>().ok())
        .max()
        .is_some_and(|count| count > 0 && count * 2 < expected)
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
        strings(header, &mut front, &mut title);
        if at == input.len() {
            break;
        }
        input = &input[at + 6..];
        let Some(end) = input.windows(9).position(|w| w == b"endstream") else {
            break;
        };
        let stream = &input[..end];
        let stream = stream.strip_prefix(b"\r").unwrap_or(stream);
        let stream = stream.strip_prefix(b"\n").unwrap_or(stream);
        let dict = &header[header.len().saturating_sub(512)..];
        if !dict.windows(6).any(|w| w == b"/Image") {
            if dict.windows(12).any(|w| w == b"/FlateDecode") {
                let mut decoded = Vec::new();
                let result = ZlibDecoder::new(stream)
                    .take(budget.min(256 * 1024) as u64)
                    .read_to_end(&mut decoded);
                budget -= decoded.len();
                if result.is_ok() {
                    strings(&decoded, &mut front, &mut title);
                }
            } else {
                strings(stream, &mut front, &mut title);
            }
        }
        input = &input[end + 9..];
    }
    (front, title)
}

fn strings(bytes: &[u8], front: &mut String, title: &mut String) {
    let mut i = 0;
    while i < bytes.len() && front.len() < MAX_TEXT {
        if bytes[i] != b'(' {
            i += 1;
            continue;
        }
        let is_title = bytes[i.saturating_sub(16)..i]
            .trim_ascii_end()
            .ends_with(b"/Title");
        i += 1;
        let start = front.len();
        while i < bytes.len() && front.len() < MAX_TEXT {
            let mut ch = bytes[i];
            i += 1;
            if ch == b')' {
                break;
            }
            if ch == b'\\' && i < bytes.len() {
                ch = bytes[i];
                i += 1;
            }
            if ch.is_ascii_graphic() || ch == b' ' {
                front.push(ch as char);
            }
        }
        if is_title {
            *title = front[start..].to_string();
        }
        front.push(' ');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdf(body: &str) -> Vec<u8> {
        format!("%PDF-1.7\n1 0 obj << /Type /Pages /Count 1 >> stream\n({body})\nendstream\n{:500}%%EOF", "").into_bytes()
    }

    #[test]
    fn identity_is_distinct_from_completeness() {
        let mut r = Record {
            title: Some("A study of safe retrieval".into()),
            doi: Some("10.1234/example".into()),
            ..Default::default()
        };
        let bytes = pdf("A study of safe retrieval doi:10.1234/example");
        assert_eq!(verify(&bytes, &r), Ok(true));
        assert!(verify(&pdf("doi:10.1234/other"), &r).is_err());
        assert!(verify(&pdf("A study of safe retrieval doi:10.1234/other"), &r).is_err());
        assert_eq!(
            verify(
                &pdf("References: A study of safe retrieval doi:10.1234/example"),
                &r
            ),
            Ok(false)
        );
        r.pages = Some("30-45".into());
        assert!(verify(&bytes, &r).is_err());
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
}
