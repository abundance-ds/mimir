//! Publish immutable, content-addressed artifacts first and the receipt last.
//! No path segment comes from a DOI, a URL or a Content-Disposition header.
use super::reader::{Outline, View};
use crate::persistence::{
    prepare_private_file_path, write_private_bytes_atomic, write_private_json_atomic,
};
use mimir_papers::{Candidate, Download, Kind, Record, Report, Request};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(flatten)]
    origin: Candidate,
    content_type: String,
    size: usize,
    sha256: String,
    verification: String,
}

impl Entry {
    fn name(&self) -> String {
        let (stem, ext) = match self.origin.kind {
            Kind::Markdown => ("paper", "md"),
            Kind::Xml => ("paper", "xml"),
            Kind::Html => ("paper", "html"),
            Kind::Pdf => ("paper", "pdf"),
            Kind::Latex => (
                "source",
                match self.content_type.as_str() {
                    "application/x-tar+gzip" => "tar.gz",
                    "application/x-tar" => "tar",
                    "application/x-tex+gzip" => "tex.gz",
                    "application/x-tex" => "tex",
                    _ => "bin",
                },
            ),
            Kind::Pages => ("pages", "json"),
            Kind::References => ("references", "json"),
            Kind::Supplement => ("supplement", self.extension()),
            Kind::Dataset => ("dataset", self.extension()),
            Kind::Figure => ("figure", self.extension()),
        };
        format!("{stem}-{}.{ext}", self.sha256)
    }

    fn extension(&self) -> &str {
        match self.content_type.as_str() {
            "application/pdf" => "pdf",
            "application/zip" | "application/x-zip-compressed" => "zip",
            "text/csv" => "csv",
            "text/tab-separated-values" => "tsv",
            "application/json" => "json",
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/tiff" => "tiff",
            _ => self
                .origin
                .url
                .split(['?', '#'])
                .next()
                .and_then(|path| path.rsplit_once('.'))
                .map(|(_, ext)| ext)
                .filter(|ext| {
                    matches!(
                        *ext,
                        "xlsx"
                            | "xls"
                            | "csv"
                            | "tsv"
                            | "json"
                            | "txt"
                            | "docx"
                            | "doc"
                            | "pptx"
                            | "pdf"
                            | "zip"
                            | "gz"
                            | "tar"
                            | "sav"
                            | "dta"
                            | "h5"
                            | "parquet"
                            | "jpg"
                            | "png"
                            | "tif"
                            | "tiff"
                            | "webp"
                    )
                })
                .unwrap_or("bin"),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    key: String,
    identifier: String,
    retrieved_at: String,
    record: Record,
    files: Vec<Entry>,
    tables: usize,
    figures_referenced: usize,
    warnings: Vec<String>,
    outline: Outline,
}

struct Cache {
    root: PathBuf,
    folder: PathBuf,
    key: String,
    view: Option<View>,
}

pub(super) async fn retrieve(
    root: &Path,
    request: &Request,
    refresh: bool,
    view: Option<View>,
) -> Result<Value, String> {
    let mut cache = Cache::new(root, request)?;
    cache.view = view;
    let cache = if refresh {
        cache
    } else {
        let (cache, hit) =
            tokio::task::spawn_blocking(move || cache.load().map(|hit| (cache, hit)))
                .await
                .map_err(|e| e.to_string())??;
        if let Some(value) = hit {
            return Ok(value);
        }
        cache
    };
    let report = mimir_papers::fetch_with_library(request, |route| async move {
        super::library::download(root, route).await
    })
    .await?;
    let request = request.clone();
    tokio::task::spawn_blocking(move || cache.store(&request, report))
        .await
        .map_err(|e| e.to_string())?
}

impl Cache {
    fn new(root: &Path, request: &Request) -> Result<Self, String> {
        let key = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(5, request)).map_err(|e| e.to_string())?)
        );
        Ok(Self {
            root: root.into(),
            view: None,
            folder: PathBuf::from("downloads/papers").join(&key),
            key,
        })
    }
    fn path(&self, name: &str) -> Result<PathBuf, String> {
        prepare_private_file_path(&self.root, self.folder.join(name)).map_err(|e| e.to_string())
    }
    fn load(&self) -> Result<Option<Value>, String> {
        let mut path = self.path("provenance.json")?;
        // A metadata-only bibliography or unverified PDF may be the only
        // result. Let an explicit part read it without repeating the search.
        // A normal fetch retries; a failed refresh cannot mask a usable copy.
        if self.view.is_some() && !path.try_exists().map_err(|e| e.to_string())? {
            path = self.path("last-attempt.json")?;
        }
        if !fs::metadata(&path).is_ok_and(|m| m.len() <= 2 * 1024 * 1024) {
            return Ok(None);
        }
        let Some(receipt) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Receipt>(&bytes).ok())
        else {
            return Ok(None);
        };
        if receipt.key != self.key || receipt.files.is_empty() || receipt.files.len() > 54 {
            return Ok(None);
        }
        // Keep only the selected artifact as we check all file hashes.
        // The view must use the exact bytes that passed validation.
        let mut part = None;
        for entry in &receipt.files {
            if entry.sha256.len() != 64
                || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                || entry.size > 48 * 1024 * 1024
            {
                return Ok(None);
            }
            let file = self.path(&entry.name())?;
            if !fs::metadata(&file).is_ok_and(|m| m.len() == entry.size as u64) {
                return Ok(None);
            }
            let bytes = fs::read(file).map_err(|e| e.to_string())?;
            if format!("{:x}", Sha256::digest(&bytes)) != entry.sha256 {
                return Ok(None);
            }
            if self.view.as_ref().and_then(View::file_kind) == Some(entry.origin.kind) {
                part = Some(bytes);
            }
        }
        self.result(receipt, path, true, part).map(Some)
    }
    fn store(&self, request: &Request, report: Report) -> Result<Value, String> {
        let mut files = Vec::new();
        let mut outline = Outline::default();
        let mut part = None;
        for Download {
            origin,
            bytes,
            size,
            content_type,
            sha256,
            verification,
        } in report.downloads
        {
            outline.add(origin.kind, &bytes)?;
            let entry = Entry {
                origin,
                size,
                content_type,
                sha256,
                verification: verification.into(),
            };
            write_private_bytes_atomic(self.path(&entry.name())?, &bytes)
                .map_err(|e| e.to_string())?;
            if self.view.as_ref().and_then(View::file_kind) == Some(entry.origin.kind) {
                part = Some(bytes);
            }
            files.push(entry);
        }
        let receipt = Receipt {
            key: self.key.clone(),
            identifier: request.identifier.clone(),
            retrieved_at: chrono::Utc::now().to_rfc3339(),
            record: report.record,
            files,
            tables: report.tables,
            figures_referenced: report.figures_referenced,
            warnings: report.warnings,
            outline,
        };
        // A failed refresh must not replace the last usable retrieval.
        let usable = receipt.files.iter().any(|e| {
            matches!(e.origin.kind, Kind::Markdown | Kind::Pdf | Kind::Latex)
                && e.verification != "unverified"
        });
        let path = self.path(if usable {
            "provenance.json"
        } else {
            "last-attempt.json"
        })?;
        let mut manifest = json!(receipt);
        manifest["request"] = json!(request);
        manifest["attempts"] = json!(report.attempts);
        write_private_json_atomic(&path, &manifest).map_err(|e| e.to_string())?;
        self.result(receipt, path, false, part)
    }
    fn result(
        &self,
        receipt: Receipt,
        path: PathBuf,
        cached: bool,
        part: Option<Vec<u8>>,
    ) -> Result<Value, String> {
        let mut value = if let Some(view) = &self.view {
            let mut selected = view.select(&receipt.outline, |kind| {
                part.ok_or_else(|| {
                    format!("{kind:?} not available. Check the paper and retrieval options.")
                })
            })?;
            selected["identifier"] = json!(receipt.identifier);
            selected["figuresReferenced"] = json!(receipt.figures_referenced);
            selected["warnings"] = json!(receipt.warnings);
            selected
        } else {
            let mut result = json!(receipt);
            result["outline"] = receipt.outline.summary();
            result
        };
        let mut primary = None;
        let mut priority = 0;
        let mut status = "unavailable";
        for (index, file) in receipt.files.iter().enumerate() {
            let local = self.path(&file.name())?;
            if self.view.is_none() {
                value["files"][index]["localPath"] = json!(local);
            }
            match file.origin.kind {
                Kind::Markdown if self.view.is_some() => {
                    value["textVersion"] = json!(file.origin.version)
                }
                Kind::Pdf if self.view.is_some() => {
                    value["pdfVersion"] = json!(file.origin.version);
                    value["pdfVerification"] = json!(file.verification);
                }
                Kind::Latex => value["sourcePath"] = json!(local),
                Kind::Pages => value["pagesPath"] = json!(local),
                Kind::References => value["referencesPath"] = json!(local),
                _ => (),
            }
            let rank = match file.origin.kind {
                Kind::Markdown => 4,
                Kind::Pdf if file.verification == "verified" => 3,
                Kind::Latex => 2,
                Kind::Pdf => 1,
                _ => 0,
            };
            if rank > priority {
                priority = rank;
                primary = Some(local);
                status = if file.verification == "unverified" {
                    "unverified"
                } else {
                    "available"
                };
            }
        }
        value["primaryPath"] = json!(primary);
        value["status"] = json!(status);
        value["cached"] = json!(cached);
        value["provenancePath"] = json!(path);
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Report {
        let bytes = b"# Article".to_vec();
        Report {
            record: Record::default(),
            downloads: vec![Download {
                origin: Candidate::new(Kind::Markdown, "test", "https://example.org/../../unsafe"),
                size: bytes.len(),
                sha256: format!("{:x}", Sha256::digest(&bytes)),
                bytes,
                content_type: "text/markdown".into(),
                verification: "derived",
            }],
            attempts: vec![],
            tables: 1,
            figures_referenced: 0,
            warnings: vec![],
        }
    }

    #[test]
    fn original_source_has_a_fixed_extension_and_does_not_replace_markdown() {
        let tmp = tempfile::tempdir().unwrap();
        let request = Request {
            identifier: "10.48550/arxiv.1706.03762".into(),
            ..Default::default()
        };
        let cache = Cache::new(tmp.path(), &request).unwrap();
        let mut source = sample();
        let file = &mut source.downloads[0];
        file.origin.kind = Kind::Latex;
        file.content_type = "application/x-tar+gzip".into();
        file.verification = "source_format";
        let result = cache.store(&request, source).unwrap();
        assert_eq!(result["status"], "available");
        assert!(result["primaryPath"].as_str().unwrap().ends_with(".tar.gz"));
        let hit = cache.load().unwrap().unwrap();
        assert_eq!(hit["sourcePath"], result["primaryPath"]);
        let mut both = sample();
        let mut file = sample().downloads.pop().unwrap();
        file.origin.kind = Kind::Latex;
        file.content_type = "application/x-tex".into();
        both.downloads.push(file);
        let result = cache.store(&request, both).unwrap();
        assert!(result["sourcePath"].as_str().unwrap().ends_with(".tex"));
        assert!(result["primaryPath"].as_str().unwrap().ends_with(".md"));
    }

    #[test]
    fn metadata_only_references_can_be_paged_without_caching_a_failed_fetch() {
        let temp = tempfile::tempdir().unwrap();
        let request = Request {
            identifier: "10.1234/metadata".into(),
            ..Default::default()
        };
        let mut cache = Cache::new(temp.path(), &request).unwrap();
        let mut report = sample();
        let file = &mut report.downloads[0];
        file.origin.kind = Kind::References;
        file.bytes=br#"{"bibliography_source":"crossref_metadata","references":[{"id":"R1","doi":"10.1234/reference"}],"citations":[]}"#.to_vec();
        file.size = file.bytes.len();
        file.sha256 = format!("{:x}", Sha256::digest(&file.bytes));
        let result = cache.store(&request, report).unwrap();
        assert_eq!(result["status"], "unavailable");
        assert!(cache.load().unwrap().is_none());
        cache.view = Some(View::parse("reference:1", 0).unwrap());
        let part = cache.load().unwrap().unwrap();
        assert_eq!(part["cached"], true);
        assert_eq!(part["reference"]["doi"], "10.1234/reference");
        assert_eq!(part["summary"]["bibliographySource"], "crossref_metadata");
    }

    #[tokio::test]
    async fn part_uses_the_same_private_receipt_without_network_or_browser() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(".mimir");
        let request = Request {
            identifier: "10.1038/test".into(),
            institutional: true,
            ..Default::default()
        };
        let mut report = sample();
        let file = &mut report.downloads[0];
        file.bytes = b"# Article\n## Methods\nA small study\n## Results\nUnrequested data".to_vec();
        file.size = file.bytes.len();
        file.sha256 = format!("{:x}", Sha256::digest(&file.bytes));
        let cache = Cache::new(&root, &request).unwrap();
        let result = cache.store(&request, report).unwrap();
        assert!(!result.to_string().contains("A small study"));
        let selected = super::super::execute(
            &root,
            json!({"identifier":"10.1038/test","access":"institutional","part":"section:1"}),
        )
        .await
        .unwrap();
        assert_eq!(selected["cached"], true);
        assert_eq!(selected["summary"]["sections"], 2);
        assert_eq!(selected["provenancePath"], result["provenancePath"]);
        assert!(selected["text"].as_str().unwrap().contains("A small study"));
        assert!(!selected.to_string().contains("Unrequested data"));
        assert!(!root.join("paper-browser").exists());
        let public = Request {
            institutional: false,
            ..request
        };
        assert!(Cache::new(&root, &public)
            .unwrap()
            .load()
            .unwrap()
            .is_none());
    }

    #[cfg(unix)]
    #[test]
    fn cache_does_not_follow_a_replaced_download() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(".mimir");
        let request = Request {
            identifier: "PMC1234".into(),
            ..Default::default()
        };
        let cache = Cache::new(&root, &request).unwrap();
        let result = cache.store(&request, sample()).unwrap();
        let file = Path::new(result["primaryPath"].as_str().unwrap());
        let target = temp.path().join("outside");
        fs::write(&target, "keep").unwrap();
        fs::remove_file(file).unwrap();
        std::os::unix::fs::symlink(&target, file).unwrap();
        assert!(cache.load().is_err());
        assert!(cache.store(&request, sample()).is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "keep");
    }

    #[test]
    fn private_cache_checks_bytes_and_options_and_survives_failed_refresh() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(".mimir");
        let mut request = Request {
            identifier: "10.1234/abc".into(),
            ..Default::default()
        };
        let cache = Cache::new(&root, &request).unwrap();
        let value = cache.store(&request, sample()).unwrap();
        let path = Path::new(value["primaryPath"].as_str().unwrap());
        assert!(path.starts_with(root.join("downloads/papers")));
        assert_eq!(fs::read_to_string(path).unwrap(), "# Article");
        assert_eq!(cache.load().unwrap().unwrap()["cached"], true);
        let mut failed = sample();
        failed.downloads.clear();
        assert_eq!(
            cache.store(&request, failed).unwrap()["status"],
            "unavailable"
        );
        assert!(cache.load().unwrap().is_some());
        request.datasets = true;
        assert!(Cache::new(&root, &request)
            .unwrap()
            .load()
            .unwrap()
            .is_none());
        fs::write(path, "# Changed").unwrap();
        assert!(cache.load().unwrap().is_none());
    }
}
