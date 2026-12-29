//! Offline page extraction. Keep the physical PDF page number even if a
//! preceding scan has no text layer. Never infer a journal page or a citation.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pages {
    pub page_count: usize,
    pub pages: Vec<Page>,
}

#[derive(Serialize, Deserialize)]
pub struct Page {
    pub number: usize,
    pub text: String,
    pub ocr: bool,
}

impl Pages {
    pub(crate) fn describe(&self, warnings: &mut Vec<String>) {
        if self.pages.len() < self.page_count {
            warnings.push(format!(
                "Read {} of {} PDF pages before the extraction limit.",
                self.pages.len(),
                self.page_count
            ));
        }
        let blank = self
            .pages
            .iter()
            .filter(|p| p.text.trim().is_empty())
            .count();
        if blank > 0 {
            warnings.push(format!("No readable text on {blank} PDF pages."));
        }
        if self.pages.iter().any(|page| page.ocr) {
            warnings
                .push("Some pages use OCR. Check names, numbers and units against the PDF.".into());
        }
    }
}

pub(crate) async fn read(bytes: &[u8], ocr: bool) -> Result<Pages, String> {
    use std::time::Duration;
    // A native call cannot be cancelled mid-page. Keep its permit until it
    // actually returns even if the caller times out or drops the future.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    tokio::time::timeout(Duration::from_secs(12), async {
        let permit = SLOTS
            .acquire()
            .await
            .map_err(|_| "PDF reader unavailable")?;
        let data = bytes.to_owned();
        tokio::task::spawn_blocking(move || {
            let _slot = permit;
            extract(&data, ocr)
        })
        .await
        .map_err(|_| "PDF reader failed")?
    })
    .await
    .map_err(|_| "PDF extraction timed out".to_string())?
}

/// Extract explicit repository links, not arbitrary URLs in a PDF, and
/// never follow citations, OCR guesses or a download URL inferred from prose.
pub(crate) fn deposits(pages: &Pages) -> Vec<crate::Candidate> {
    let lines = pages
        .pages
        .iter()
        .filter(|p| !p.ocr)
        .flat_map(|p| p.text.lines().map(move |line| (Some(p.number), line)));
    scan(lines)
}

pub(crate) fn deposits_in_text(text: &str) -> Vec<crate::Candidate> {
    scan(text.lines().map(|line| (None, line)))
}

fn scan<'a>(lines: impl Iterator<Item = (Option<usize>, &'a str)>) -> Vec<crate::Candidate> {
    let mut links = Vec::new();
    let mut found = std::collections::HashSet::new();
    use regex::Regex;
    use std::sync::LazyLock;
    static DEPOSIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:https?://(?:www\.)?(?:zenodo\.org/(?:record|records)|osf\.io|figshare\.com/articles|datadryad\.org/stash/dataset|dataverse\.harvard\.edu/dataset\.xhtml|data\.mendeley\.com/datasets)[/?]|10\.(?:5281/zenodo\.|6084/m9\.figshare\.|5061/dryad\.|7910/dvn/|17605/osf\.io/|17632/|1594/pangaea\.|4121/))[-a-z0-9._?=&%/+:]{1,512}"
    ).unwrap()
    });
    for (number, line) in lines {
        if line.len() <= 64
            && matches!(
                line.trim_start_matches('#')
                    .trim()
                    .trim_end_matches(':')
                    .to_ascii_lowercase()
                    .as_str(),
                "references" | "bibliography" | "literature cited" | "works cited"
            )
        {
            break;
        }
        for m in DEPOSIT.find_iter(line) {
            let value = m.as_str().trim_end_matches(['.', ',', ';']);
            let url = if value.starts_with("10.") {
                format!("https://doi.org/{value}")
            } else {
                value.replacen("http://", "https://", 1)
            };
            if found.insert(url.clone()) {
                let mut link = crate::Candidate::new(
                    crate::Kind::Dataset,
                    if number.is_some() {
                        "pdf"
                    } else {
                        "article_text"
                    },
                    url,
                );
                link.label = number.map(|n| format!("PDF page {n}"));
                links.push(link);
                if links.len() == 32 {
                    return links;
                }
            }
        }
    }
    links
}

#[cfg(test)]
mod deposit_tests {
    use super::*;
    #[test]
    fn only_explicit_deposits_outside_references_and_ocr() {
        let pages=Pages{page_count:2,pages:vec![
            Page{number:1,ocr:true,text:"https://osf.io/xxxxx".into()},
            Page{number:2,ocr:false,text:"Data: 10.5281/zenodo.23456. See https://example.org/a.csv\nReferences\nhttps://osf.io/abcde".into()}
        ]};
        let links = deposits(&pages);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://doi.org/10.5281/zenodo.23456");
        assert_eq!(links[0].label.as_deref(), Some("PDF page 2"));
        let prose =
            deposits_in_text("Data: https://osf.io/abcde/\n## References\n10.5281/zenodo.1234");
        assert_eq!(prose.len(), 1);
        assert_eq!(prose[0].source, "article_text");
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn extract(_: &[u8], _: bool) -> Result<Pages, String> {
    Err("Native PDF text extraction requires macOS.".into())
}

#[cfg(target_os = "macos")]
pub(crate) fn extract(bytes: &[u8], ocr: bool) -> Result<Pages, String> {
    use std::ffi::c_void;
    struct Buffer {
        pages: Vec<Page>,
        remaining: usize,
    }
    unsafe extern "C" {
        fn mimir_pdf_pages(
            bytes: *const u8,
            len: usize,
            ocr: bool,
            context: *mut c_void,
            receive: unsafe extern "C" fn(*mut c_void, usize, *const u8, usize, bool) -> bool,
        ) -> usize;
    }
    unsafe extern "C" fn receive(
        ctx: *mut c_void,
        number: usize,
        data: *const u8,
        len: usize,
        ocr: bool,
    ) -> bool {
        // SAFETY: pages.m calls synchronously, with the original context and
        // an NSData byte slice valid until this callback returns.
        let buf = unsafe { &mut *ctx.cast::<Buffer>() };
        if len > buf.remaining || buf.pages.len() >= 250 {
            return false;
        }
        let text = if len == 0 || data.is_null() {
            String::new()
        } else {
            let bytes = unsafe { std::slice::from_raw_parts(data, len) };
            String::from_utf8_lossy(bytes).into_owned()
        };
        buf.remaining -= len;
        buf.pages.push(Page { number, text, ocr });
        true
    }
    let mut buf = Buffer {
        pages: Vec::new(),
        remaining: 8 * crate::http::MIB,
    };
    // SAFETY: both borrows outlive the native synchronous call. The native
    // bridge does not retain the input, callback or context after returning.
    let page_count = unsafe {
        mimir_pdf_pages(
            bytes.as_ptr(),
            bytes.len(),
            ocr,
            std::ptr::from_mut(&mut buf).cast(),
            receive,
        )
    };
    if page_count == 0 || buf.pages.is_empty() {
        return Err("PDF text is inaccessible, copy-restricted or unreadable.".into());
    }
    Ok(Pages {
        page_count,
        pages: buf.pages,
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires local Vision text recognition"]
    fn native_ocr_is_opt_in_and_labeled() {
        let bytes = include_bytes!("../tests/fixtures/scan.pdf");
        let text = extract(bytes, false).unwrap();
        assert!(!text.pages[0].ocr && text.pages[0].text.is_empty());
        let scan = extract(bytes, true).unwrap();
        assert!(scan.pages[0].ocr);
        assert!(
            scan.pages[0].text.contains("2026"),
            "{}",
            scan.pages[0].text
        );
        assert_eq!(scan.pages[0].number, 1);
    }

    #[test]
    fn native_text_has_physical_page_numbers() {
        let pages = extract(include_bytes!("../tests/fixtures/paper.pdf"), false).unwrap();
        assert_eq!(pages.page_count, 1);
        assert_eq!(pages.pages[0].number, 1);
        assert!(!pages.pages[0].ocr);
        assert!(pages.pages[0].text.contains("10.1234/traffic"));
        assert!(extract(b"not a document", false).is_err());
    }
}
