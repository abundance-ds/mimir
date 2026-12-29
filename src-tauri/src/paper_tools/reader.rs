//! A view is a projection of a verified cache entry. It never accepts a path
//! or URL, changes the download key, or feeds article text into tool discovery.
use mimir_papers::{Kind, Pages};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const MAX_PARTS: usize = 2048;
const TEXT_LIMIT: usize = 12_000;

#[derive(Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Outline {
    items: Vec<Span>,
    page_count: usize,
    readable_pages: usize,
    extracted_pages: usize,
    reference_count: usize,
    citation_count: usize,
    explicit: usize,
    inferred: usize,
    unresolved: usize,
    bibliography_source: Option<String>,
    truncated: bool,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Span {
    id: String,
    heading: String,
    level: usize,
    start: usize,
    end: usize,
    words: usize,
}

impl Outline {
    pub fn add(&mut self, kind: Kind, bytes: &[u8]) -> Result<(), String> {
        match kind {
            Kind::Markdown => {
                self.scan(std::str::from_utf8(bytes).map_err(|_| "Invalid article Markdown")?)
            }
            Kind::Pages => {
                let content =
                    serde_json::from_slice::<Pages>(bytes).map_err(|_| "Invalid page text")?;
                self.page_count = content.page_count;
                self.extracted_pages = content.pages.len();
                self.readable_pages = content.pages.iter().filter(|p| !p.text.is_empty()).count();
            }
            Kind::References => {
                let data: Value =
                    serde_json::from_slice(bytes).map_err(|_| "Invalid bibliography")?;
                self.reference_count = data["references"].as_array().map_or(0, Vec::len);
                self.bibliography_source = data["bibliography_source"].as_str().map(str::to_owned);
                for citation in data["citations"].as_array().into_iter().flatten() {
                    self.citation_count += 1;
                    self.explicit += citation["explicit"].as_array().map_or(0, Vec::len);
                    self.inferred += citation["inferred"].as_array().map_or(0, Vec::len);
                    self.unresolved += citation["unresolved"].as_array().map_or(0, Vec::len);
                }
            }
            _ => (),
        }
        Ok(())
    }

    // Headings and table markup come from our converters, not a second
    // publisher HTML parse. Parent sections include their subsections.
    fn scan(&mut self, md: &str) {
        let mut open: Vec<usize> = Vec::new();
        let (mut sections, mut tables, mut pos) = (0, 0, 0);
        let mut fenced = false;
        let mut prior = None;
        for raw in md.split_inclusive('\n') {
            let start = pos;
            pos += raw.len();
            let line = raw.trim_end();
            if line.starts_with("```") {
                fenced = !fenced;
            }
            if fenced || line.is_empty() {
                continue;
            }
            let level = line.bytes().take_while(|b| *b == b'#').count();
            if (1..=6).contains(&level) && line[level..].starts_with(' ') {
                while open.last().is_some_and(|&i| self.items[i].level >= level) {
                    let i = open.pop().unwrap();
                    self.items[i].end = start;
                }
                // The synthesized document title is not a section.
                if level != 1 || start != 0 {
                    sections += 1;
                    open.push(self.items.len());
                    self.items.push(Span {
                        id: format!("section:{sections}"),
                        heading: line[level..].trim().chars().take(180).collect(),
                        level,
                        start,
                        end: md.len(),
                        words: 0,
                    });
                }
            } else if line.starts_with("<table>") {
                if let Some(close) = md[start..].find("</table>") {
                    let mut end = start + close + "</table>".len();
                    // XML table titles precede the cells. Notes carry units,
                    // denominators and qualifiers, so keep them attached.
                    let notes = md[end..].trim_start();
                    if notes.starts_with("*Table footnotes:*\n") {
                        end = md.len() - notes.len() + notes.find("\n\n").unwrap_or(notes.len());
                    }
                    tables += 1;
                    let (at, caption) = prior.unwrap_or((start, ""));
                    let caption = line
                        .strip_prefix("<table><caption>")
                        .and_then(|s| s.split_once("</caption>"))
                        .map_or(caption, |(c, _)| c);
                    self.items.push(Span {
                        id: format!("table:{tables}"),
                        heading: caption.chars().take(180).collect(),
                        level: 0,
                        start: at,
                        end,
                        words: 0,
                    });
                }
            }
            prior = (line.starts_with("**") || line.starts_with("Table ")).then_some((start, line));
            if self.items.len() >= MAX_PARTS {
                self.truncated = true;
                break;
            }
        }
        for span in &mut self.items {
            span.words = md[span.start..span.end].split_whitespace().count();
        }
    }

    pub fn summary(&self) -> Value {
        let sections = self.items.iter().filter(|i| i.level != 0).count();
        json!({
            "sections":sections, "tables":self.items.len()-sections, "truncated":self.truncated,
            "pageCount": self.page_count, "extractedPages":self.extracted_pages, "readablePages":self.readable_pages,
            "references":self.reference_count, "bibliographySource":self.bibliography_source,
            "citations":self.citation_count, "explicitTargets":self.explicit,
            "inferredTargets":self.inferred, "unresolvedTargets":self.unresolved
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct View {
    name: String,
    number: Option<usize>,
    offset: usize,
}

impl View {
    pub fn parse(name: &str, offset: usize) -> Result<Self, String> {
        let number = match name {
            "outline" | "references" => None,
            _ => {
                let (kind, n) = name
                    .split_once(':')
                    .ok_or("Expected a numbered paper part")?;
                if !matches!(kind, "section" | "table" | "reference" | "page")
                    || n.starts_with('0')
                    || !n.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err("Use outline, references, section:N, table:N, page:N or reference:N. Numbers start at 1.".into());
                }
                Some(n.parse().map_err(|_| "Invalid part number")?)
            }
        };
        Ok(Self {
            name: name.into(),
            number,
            offset,
        })
    }

    pub fn file_kind(&self) -> Option<Kind> {
        match self.name.split(':').next()? {
            "section" | "table" => Some(Kind::Markdown),
            "page" => Some(Kind::Pages),
            "reference" | "references" => Some(Kind::References),
            _ => None,
        }
    }

    pub fn requires_pdf(&self) -> bool {
        self.file_kind() == Some(Kind::Pages)
    }

    pub fn select(
        &self,
        outline: &Outline,
        read: impl FnOnce(Kind) -> Result<Vec<u8>, String>,
    ) -> Result<Value, String> {
        let mut result = json!({"part":self.name,"offset":self.offset,"untrusted":true,"summary":outline.summary()});
        let i = self.number.unwrap_or(1) - 1;
        match self.name.split(':').next().unwrap_or_default() {
            "outline" => {
                let items = &outline.items;
                let window = self.window(&mut result, items.len(), 40)?;
                result["items"] = json!(&items[window]);
            }
            "section" | "table" => {
                let span = outline
                    .items
                    .iter()
                    .find(|p| p.id == self.name)
                    .ok_or("Paper part not found. Check the outline.")?;
                let md =
                    String::from_utf8(read(Kind::Markdown)?).map_err(|_| "Invalid Markdown")?;
                result["heading"] = json!(span.heading);
                self.text(
                    &mut result,
                    md.get(span.start..span.end)
                        .ok_or("Invalid section range")?,
                )?;
            }
            "page" => {
                let pages: Pages =
                    serde_json::from_slice(&read(Kind::Pages)?).map_err(|_| "Invalid page file")?;
                let page = pages
                    .pages
                    .get(i)
                    .filter(|p| p.number == i + 1)
                    .ok_or("Page not extracted. Check the PDF.")?;
                result["ocr"] = json!(page.ocr);
                self.text(&mut result, &page.text)?;
            }
            "reference" | "references" => {
                let data: Value = serde_json::from_slice(&read(Kind::References)?)
                    .map_err(|_| "Invalid bibliography")?;
                let refs = data["references"].as_array().ok_or("Missing references")?;
                if self.number.is_some() {
                    let entry = refs.get(i).ok_or("No reference with this number")?;
                    result["reference"] = entry.clone();
                    let citing: Vec<_> = data["citations"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| {
                            c["targets"]
                                .as_array()
                                .is_some_and(|ids| ids.contains(&entry["id"]))
                        })
                        .collect();
                    result["citationCount"] = json!(citing.len());
                    let window = self.window(&mut result, citing.len(), 8)?;
                    result["citations"] = json!(&citing[window]);
                } else {
                    let window = self.window(&mut result, refs.len(), 20)?;
                    result["items"] = Value::Array(
                        window
                            .map(|n| {
                                let entry = &refs[n];
                                let title = entry["title"]
                                    .as_str()
                                    .or_else(|| entry["raw"].as_str())
                                    .unwrap_or_default();
                                json!({
                                    "part":format!("reference:{}",n+1), "label":entry["label"],
                                    "title":title.chars().take(240).collect::<String>(),
                                    "doi":entry["doi"], "doiSource":entry["doi_source"],
                                    "year":entry["year"], "confidence":entry["confidence"]
                                })
                            })
                            .collect(),
                    );
                }
            }
            _ => return Err("Unsupported part".into()),
        }
        Ok(result)
    }

    fn window(
        &self,
        result: &mut Value,
        len: usize,
        limit: usize,
    ) -> Result<std::ops::Range<usize>, String> {
        if self.offset > len {
            return Err("Offset exceeds part length".into());
        }
        let end = (self.offset + limit).min(len);
        if end < len {
            result["nextOffset"] = json!(end);
        }
        Ok(self.offset..end)
    }
    fn text(&self, result: &mut Value, s: &str) -> Result<(), String> {
        let window = self.window(result, s.chars().count(), TEXT_LIMIT)?;
        result["text"] = json!(s
            .chars()
            .skip(window.start)
            .take(window.len())
            .collect::<String>());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_the_requested_page_and_reference_contexts() {
        let pages = json!({"pageCount":3,"pages":[
            {"number":1,"text":"","ocr":false},
            {"number":2,"text":"Scan","ocr":true}
        ]});
        let refs = json!({"bibliography_source":"jats","references":[
            {"id":"R1","doi":"10.1234/first","doi_source":"crossref","label":"1"},
            {"id":"R2","raw":"another paper","label":"2"}
        ],"citations":[
            {"targets":["R1"],"context":"First","explicit":["R1"],"inferred":[],"unresolved":[]},
            {"targets":["R2"],"context":"Other","explicit":[],"inferred":["R2"],"unresolved":[]}
        ]});
        let mut outline = Outline::default();
        for (kind, data) in [(Kind::Pages, &pages), (Kind::References, &refs)] {
            outline
                .add(kind, &serde_json::to_vec(data).unwrap())
                .unwrap();
        }
        let read = |name| {
            View::parse(name, 0)
                .unwrap()
                .select(&outline, |kind| match kind {
                    Kind::Pages => Ok(serde_json::to_vec(&pages).unwrap()),
                    Kind::References => Ok(serde_json::to_vec(&refs).unwrap()),
                    _ => panic!("unexpected artifact"),
                })
        };
        let index = read("outline").unwrap();
        assert_eq!(index["summary"]["pageCount"], 3);
        assert_eq!(index["summary"]["extractedPages"], 2);
        assert_eq!(index["summary"]["readablePages"], 1);
        assert_eq!(index["summary"]["inferredTargets"], 1);
        assert_eq!(read("page:2").unwrap()["ocr"], true);
        assert!(read("page:3").is_err());
        let record = read("reference:1").unwrap();
        assert_eq!(record["citationCount"], 1);
        assert_eq!(record["citations"][0]["context"], "First");
        assert_eq!(record["untrusted"], true);
        assert!(!record.to_string().contains("another paper"));
        assert_eq!(
            read("references").unwrap()["items"][0]["doiSource"],
            "crossref"
        );
    }

    #[test]
    fn section_hierarchy_captions_footnotes_and_paging() {
        let text = format!("# Report\n\n## Methods\n\n### Sample\n\n**Table 2** Results\n\n<table>\n<tr><td>12</td></tr>\n</table>\n\n*Table footnotes:*\n- In minutes.\n\n## Conclusion\n{}", "ü".repeat(TEXT_LIMIT+2));
        let mut outline = Outline::default();
        outline.scan(&text);
        let view = |part: &str, offset| {
            View::parse(part, offset)
                .unwrap()
                .select(&outline, |_| Ok(text.as_bytes().to_vec()))
                .unwrap()
        };
        let section = view("section:1", 0);
        assert!(section["text"].as_str().unwrap().contains("### Sample"));
        assert!(!section["text"].as_str().unwrap().contains("Conclusion"));
        let table = view("table:1", 0);
        assert!(table["text"].as_str().unwrap().starts_with("**Table 2**"));
        assert!(table["text"].as_str().unwrap().ends_with("In minutes."));
        assert_eq!(view("section:3", 0)["nextOffset"], TEXT_LIMIT);
        assert!(view("section:3", TEXT_LIMIT)["text"]
            .as_str()
            .unwrap()
            .ends_with('ü'));
        assert!(View::parse("page:0", 0).is_err());
        assert!(View::parse("table:../../etc", 0).is_err());
    }
}
