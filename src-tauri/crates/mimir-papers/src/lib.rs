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

// Compare publication stages within a format, not across formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    Published,
    Accepted,
    Unknown,
    Submitted,
}

impl Candidate {
    pub(crate) fn stage(&self) -> Stage {
        match self.version.as_deref() {
            Some("publishedVersion" | "vor") => Stage::Published,
            Some("acceptedVersion" | "am" | "authorManuscript") => Stage::Accepted,
            Some("submittedVersion" | "sm" | "preprint") => Stage::Submitted,
            _ => Stage::Unknown,
        }
    }

    // A publisher-declared current revision outranks older indexed links.
    // This says nothing about its publication stage or license.
    pub(crate) fn priority(&self) -> (bool, Stage) {
        let stage = self.stage();
        (
            self.source != "elife-api" || stage == Stage::Submitted,
            stage,
        )
    }

    pub(crate) fn requires_verified_pdf(&self) -> bool {
        matches!(
            self.source.as_str(),
            "core" | "ia_scholar" | "dspace_files" | "repository" | "osf" | "ssrn"
        )
    }

    pub(crate) fn merge_metadata(&mut self, mut other: Self) {
        // Keep a repository's stricter verification policy when coalescing
        // links. Otherwise preserve the publisher's revision selection.
        if self.requires_verified_pdf() {
            other.source.clone_from(&self.source);
        } else if other.requires_verified_pdf() || other.source == "elife-api" {
            self.source.clone_from(&other.source);
        }
        // Do not mix a preprint label with publication rights or vice versa.
        let (current, incoming) = (self.stage(), other.stage());
        if current != incoming {
            if incoming == Stage::Submitted {
                *self = other;
                return;
            }
            if current == Stage::Submitted
                || (current != Stage::Unknown && incoming != Stage::Unknown)
            {
                return;
            }
        }
        if self.version.is_none() {
            self.version = other.version;
        }
        if self.license.is_none() {
            self.license = other.license;
        }
        if self.label.is_none() {
            self.label = other.label;
        }
    }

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
