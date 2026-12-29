//! XML-first research paper retrieval. Source adapters and
//! tests adapted from fetchpdf 0.1.13 (MIT); see LICENSE-fetchpdf.

use serde::{Deserialize, Serialize};

mod archives;
mod arxiv;
mod datasets;
mod dspace;
mod elsevier;
mod engine;
mod html;
mod http;
mod jats;
mod locations;
mod pages;
mod pdf;
mod publisher;
mod references;
mod resolve;
mod routes;
mod structured;
mod supplements;

pub use engine::{fetch, fetch_with_library, Download, FetchMode, LibraryError, Report, Request};
pub use http::Attempt;
use http::Session;
pub use pages::{Page, Pages};
pub use resolve::parse_identifier;
pub use routes::{publisher_routes, PublisherRoutes};
pub use FetchMode as PdfMode;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub pmcid: Option<String>,
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub year: Option<String>,
    pub pages: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Xml,
    Html,
    Latex,
    Pdf,
    Supplement,
    Dataset,
    Figure,
    Markdown,
    Pages,
    References,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub url: String,
    pub source: String,
    pub kind: Kind,
    pub version: Option<String>,
    pub license: Option<String>,
    pub label: Option<String>,
}

impl Candidate {
    pub fn new(kind: Kind, source: &str, url: impl Into<String>) -> Self {
        Self {
            kind,
            source: source.into(),
            url: url.into(),
            version: None,
            license: None,
            label: None,
        }
    }
}

#[derive(Default, Debug)]
pub(crate) struct Document {
    pub markdown: String,
    pub version: Option<String>,
    pub license: Option<String>,
    pub title: Option<String>,
    pub links: Vec<Candidate>,
    pub tables: usize,
    pub figures: usize,
}

fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
}
