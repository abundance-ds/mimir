use super::*;
use crate::persistence::{
    prepare_private_file_path, write_private_bytes_atomic, write_private_json_atomic,
};
use std::path::PathBuf;

const MAX_DRIVE_BYTES: usize = 100 * 1024 * 1024;

pub(super) async fn bounded_bytes(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(format!("Download exceeds the {} byte limit.", limit));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("Download failed: {error}"))?
    {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(format!("Download exceeds the {} byte limit.", limit));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadReceipt {
    filename: String,
    mime_type: String,
    size: u64,
    sha256: String,
}

pub(super) struct DownloadTarget {
    path: PathBuf,
    receipt_path: PathBuf,
    filename: String,
    mime_type: String,
}

impl DownloadTarget {
    pub(super) fn new(
        provider: &str,
        account: &str,
        identity: &Value,
        name: &str,
        mime: &str,
    ) -> Result<Self, String> {
        #[cfg(test)]
        let test_root = TEST_CACHE.try_with(Clone::clone).ok();
        #[cfg(not(test))]
        let test_root: Option<PathBuf> = None;
        let root = test_root
            .or_else(|| dirs::home_dir().map(|home| home.join(".mimir")))
            .ok_or("Home directory is unavailable.")?;
        Self::at_root(root, provider, account, identity, name, mime)
    }

    fn at_root(
        root: PathBuf,
        provider: &str,
        account: &str,
        identity: &Value,
        name: &str,
        mime: &str,
    ) -> Result<Self, String> {
        let key = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&json!([
                    provider,
                    account.to_lowercase(),
                    identity,
                    name,
                    mime
                ]))
                .map_err(|error| error.to_string())?
            )
        );
        let filename = download_filename(name);
        let relative = PathBuf::from("downloads").join(provider).join(key);
        let path = prepare_private_file_path(&root, relative.join(&filename))
            .map_err(|error| error.to_string())?;
        let receipt_path = prepare_private_file_path(&root, relative.join(".receipt.json"))
            .map_err(|error| error.to_string())?;
        Ok(Self {
            path,
            receipt_path,
            filename,
            mime_type: mime.into(),
        })
    }

    pub(super) fn cached(
        &self,
        expected_size: Option<u64>,
        expected_sha: Option<&str>,
    ) -> Result<Option<Value>, String> {
        let Ok(metadata) = std::fs::metadata(&self.receipt_path) else {
            return Ok(None);
        };
        if metadata.len() > 8192 {
            return Ok(None);
        }
        let receipt = std::fs::read(&self.receipt_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<DownloadReceipt>(&bytes).ok());
        let Some(receipt) = receipt else {
            return Ok(None);
        };
        if receipt.filename != self.filename
            || receipt.mime_type != self.mime_type
            || receipt.size > MAX_DRIVE_BYTES as u64
            || expected_size.is_some_and(|size| size != receipt.size)
            || expected_sha.is_some_and(|sha| sha != receipt.sha256)
        {
            return Ok(None);
        }
        let Ok(metadata) = std::fs::metadata(&self.path) else {
            return Ok(None);
        };
        if metadata.len() != receipt.size {
            return Ok(None);
        }
        let bytes = std::fs::read(&self.path).map_err(|error| error.to_string())?;
        if format!("{:x}", Sha256::digest(&bytes)) != receipt.sha256 {
            return Ok(None);
        }
        self.result(&receipt).map(Some)
    }

    pub(super) fn save(&self, bytes: &[u8]) -> Result<Value, String> {
        let receipt = DownloadReceipt {
            filename: self.filename.clone(),
            mime_type: self.mime_type.clone(),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        };
        // No file is written until the complete response and size checks pass.
        // These synchronous atomic writes cannot leave an async-cancelled partial file.
        write_private_bytes_atomic(&self.path, bytes).map_err(|error| error.to_string())?;
        write_private_json_atomic(&self.receipt_path, &receipt)
            .map_err(|error| error.to_string())?;
        self.result(&receipt)
    }

    fn result(&self, receipt: &DownloadReceipt) -> Result<Value, String> {
        let mut value = serde_json::to_value(receipt).map_err(|error| error.to_string())?;
        value["localPath"] = json!(self.path);
        Ok(value)
    }
}

fn download_filename(name: &str) -> String {
    let name = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    let mut name = name.trim_matches(['.', ' ']).to_string();
    let suffix = name
        .rsplit_once('.')
        .filter(|(_, extension)| {
            extension.len() <= 16 && extension.chars().all(|c| c.is_ascii_alphanumeric())
        })
        .map(|(_, extension)| format!(".{extension}"))
        .unwrap_or_default();
    // Bound UTF-8 bytes, not character count, for filesystem component limits.
    if name.len() > 180 {
        name.truncate(name.len() - suffix.len());
        while name.len() + suffix.len() > 180 {
            name.pop();
        }
        name.push_str(&suffix);
    }
    if name.is_empty() {
        "attachment".into()
    } else {
        name
    }
}

impl ConnectionRuntime {
    async fn drive_download_metadata(&self, input: &Value, id: &str) -> Result<Value, String> {
        self.google_json(input, Method::GET,
            &format!("https://www.googleapis.com/drive/v3/files/{}", url_encode(id)),
            &[("fields", "id,name,mimeType,size,version,sha256Checksum,capabilities(canDownload),shortcutDetails(targetId)".into()),
              ("supportsAllDrives", "true".into())], None,
        ).await
    }

    pub(super) async fn drive_download(&self, input: &Value) -> Result<Value, String> {
        let id = required_string(input, "file_id")?;
        let metadata = self.drive_download_metadata(input, &id).await?;
        let mime = required_json_string(&metadata, "mimeType")?;
        if mime == "application/vnd.google-apps.folder" {
            return Err("Drive folders cannot be downloaded. Select a file in the folder.".into());
        }
        if mime == "application/vnd.google-apps.shortcut" {
            return Err(format!(
                "This is a Drive shortcut. Download its target file: {}.",
                metadata
                    .pointer("/shortcutDetails/targetId")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
            ));
        }
        if metadata
            .pointer("/capabilities/canDownload")
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err("This Google account cannot download that Drive file.".into());
        }
        let name = required_json_string(&metadata, "name")?;
        let format = string(input, "export_format");
        let export = drive_export(&mime, format.as_deref())?;
        let (filename, output_mime, url, query) = if let Some((extension, output_mime)) = export {
            let filename = if name.to_lowercase().ends_with(&format!(".{extension}")) {
                name
            } else {
                format!("{name}.{extension}")
            };
            (
                filename,
                output_mime.to_string(),
                format!(
                    "https://www.googleapis.com/drive/v3/files/{}/export",
                    url_encode(&id)
                ),
                vec![("mimeType", output_mime.into())],
            )
        } else {
            (
                name,
                mime.clone(),
                format!(
                    "https://www.googleapis.com/drive/v3/files/{}",
                    url_encode(&id)
                ),
                vec![
                    ("alt", "media".into()),
                    ("supportsAllDrives", "true".into()),
                ],
            )
        };
        let expected_size = if export.is_none() {
            metadata
                .get("size")
                .and_then(Value::as_str)
                .and_then(|value| value.parse::<u64>().ok())
        } else {
            None
        };
        if expected_size.is_some_and(|size| size > MAX_DRIVE_BYTES as u64) {
            return Err("Drive file exceeds the 100 MiB limit.".into());
        }
        let checksum = if export.is_none() {
            metadata.get("sha256Checksum").and_then(Value::as_str)
        } else {
            None
        };
        let account = required_string(input, "account")?;
        let target = DownloadTarget::new(
            "drive",
            &account,
            &json!([id, metadata.get("version"), output_mime]),
            &filename,
            &output_mime,
        )?;
        if metadata.get("version").and_then(Value::as_str).is_some() {
            if let Some(file) = target.cached(expected_size, checksum)? {
                return Ok(json!({"fileId": id, "file": file}));
            }
        }
        let response = self
            .google_request(input, Method::GET, &url, &query, None)
            .await?;
        let bytes = bounded_bytes(response, MAX_DRIVE_BYTES).await?;
        if expected_size.is_some_and(|size| size != bytes.len() as u64)
            || checksum.is_some_and(|sha| sha != format!("{:x}", Sha256::digest(&bytes)))
        {
            return Err(
                "Downloaded Drive file does not match its size or checksum. Retry the download."
                    .into(),
            );
        }
        // Exports have no content checksum. Do not cache bytes against a stale revision.
        let current = self.drive_download_metadata(input, &id).await?;
        if metadata.get("version") != current.get("version") {
            return Err("Drive file changed during the download. Retry the download.".into());
        }
        Ok(json!({"fileId": id, "file": target.save(&bytes)?}))
    }
}

fn drive_export(
    mime: &str,
    requested: Option<&str>,
) -> Result<Option<(&'static str, &'static str)>, String> {
    let default = match mime {
        "application/vnd.google-apps.document" => "docx",
        "application/vnd.google-apps.spreadsheet" => "xlsx",
        "application/vnd.google-apps.presentation" => "pptx",
        "application/vnd.google-apps.drawing" => "pdf",
        value if value.starts_with("application/vnd.google-apps.") => {
            return Err("This Google file type does not support this download tool.".into())
        }
        _ => {
            return if requested.is_some() {
                Err("export_format is only valid for Google documents.".into())
            } else {
                Ok(None)
            }
        }
    };
    let format = requested.unwrap_or(default);
    let export = match (default, format) {
        (_, "pdf") => ("pdf", "application/pdf"),
        ("docx", "docx") => (
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        ("xlsx", "xlsx") => (
            "xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        ("pptx", "pptx") => (
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        ("docx" | "pptx", "txt") => ("txt", "text/plain"),
        ("xlsx", "csv") => ("csv", "text/csv"),
        _ => {
            return Err(format!(
                "Export format {format} is not supported for {mime}."
            ))
        }
    };
    Ok(Some(export))
}

#[cfg(test)]
tokio::task_local! { pub(super) static TEST_CACHE: PathBuf; }

#[cfg(test)]
mod tests;
