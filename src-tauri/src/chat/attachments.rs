use super::*;
use std::path::{Component, Path};

const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;
const ATTACHMENT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const ATTACHMENT_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

fn validate_attachment_path_component(value: &str, label: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.contains(':')
        || trimmed.contains("..")
        || trimmed.chars().any(|character| {
            matches!(character, '/' | '\\' | '\0') || std::path::is_separator(character)
        })
    {
        return Err(format!("Invalid {label}."));
    }
    let mut components = Path::new(trimmed).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed.to_string()),
        _ => Err(format!("Invalid {label}.")),
    }
}

fn resolve_attachment_cache_path(
    config_path: &Path,
    attachment_id: &str,
    attachment_name: &str,
) -> Result<PathBuf, String> {
    let id = validate_message_id(attachment_id)?;
    let id = validate_attachment_path_component(&id, "attachment ID")?;
    let name = normalize_attachment_name(attachment_name)?;
    let name = validate_attachment_path_component(&name, "attachment filename")?;

    let chat_files = config_path
        .parent()
        .ok_or_else(|| "Chat cache directory is unavailable.".to_string())?
        .join("chat-files");
    fs::create_dir_all(&chat_files).map_err(|error| error.to_string())?;
    let canonical_root = fs::canonicalize(&chat_files).map_err(|error| error.to_string())?;

    let cache = canonical_root.join(&id);
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let canonical_cache = fs::canonicalize(&cache).map_err(|error| error.to_string())?;
    if !canonical_cache.starts_with(&canonical_root) || canonical_cache == canonical_root {
        return Err("Attachment cache path escapes chat-files.".into());
    }

    let path = canonical_cache.join(&name);
    if path.parent() != Some(canonical_cache.as_path()) {
        return Err("Attachment file path escapes chat-files.".into());
    }
    Ok(path)
}

impl ChatRuntime {
    pub async fn upload_path(&self, target: &str, path: &str) -> Result<ChatAttachment, String> {
        let path = PathBuf::from(path);
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| "Attachment filename is not valid UTF-8.".to_string())?;
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|error| format!("Could not read attachment: {error}"))?;
        self.upload_bytes(target, name, mime_for_filename(name), bytes)
            .await
    }

    pub async fn upload_base64(
        &self,
        target: &str,
        name: &str,
        mime: &str,
        data_base64: &str,
    ) -> Result<ChatAttachment, String> {
        let bytes = STANDARD
            .decode(data_base64)
            .map_err(|_| "Pasted attachment data is invalid.".to_string())?;
        self.upload_bytes(target, name, mime, bytes).await
    }

    async fn upload_bytes(
        &self,
        target: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<ChatAttachment, String> {
        let target = normalize_target(target)?;
        let name = normalize_attachment_name(name)?;
        if bytes.is_empty() || bytes.len() > 25 * 1024 * 1024 {
            return Err("Attachments must be between 1 byte and 25 MB.".into());
        }
        let mime = normalize_mime(mime).unwrap_or_else(|| mime_for_filename(&name).into());
        let config = self.config()?;
        let password = load_credential(&self.inner.credential_path, &config)?
            .ok_or_else(|| "No saved chat passphrase was found.".to_string())?;
        let endpoint = attachment_collection_url(&config.endpoint)?;
        let expected_hash = format!("{:x}", Sha256::digest(&bytes));
        let response = reqwest::Client::new()
            .post(endpoint)
            .basic_auth(&config.account, Some(&password))
            .header("Content-Type", &mime)
            .header("X-Mimir-Filename", URL_SAFE_NO_PAD.encode(name.as_bytes()))
            .body(bytes)
            .send()
            .await
            .map_err(|error| format!("Attachment upload failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Attachment upload failed with HTTP {}.",
                response.status().as_u16(),
            ));
        }
        let attachment = response
            .json::<ChatAttachment>()
            .await
            .map_err(|error| format!("Attachment service returned invalid metadata: {error}"))?;
        if attachment.name != name
            || attachment.mime != mime
            || attachment.sha256 != expected_hash
            || attachment.size == 0
        {
            return Err("Attachment service returned mismatched metadata.".into());
        }
        let line = attachment_message_line(&target, &attachment);
        if let Err(error) = self.queue_lines(vec![line]) {
            let _ = delete_remote_attachment(&config, &password, &attachment.url).await;
            return Err(error);
        }
        Ok(attachment)
    }

    pub async fn download_attachment(&self, file_id: &str) -> Result<ChatAttachment, String> {
        let file_id = validate_message_id(file_id)?;
        let attachment = self
            .inner
            .database
            .attachment(&file_id)?
            .ok_or_else(|| "That attachment is not in the local chat cache.".to_string())?;
        if attachment
            .local_path
            .as_deref()
            .is_some_and(|path| std::path::Path::new(path).is_file())
        {
            return Ok(attachment);
        }
        if attachment.size == 0 || attachment.size > MAX_ATTACHMENT_BYTES {
            return Err("Attachment size is outside the allowed limit.".into());
        }
        validate_attachment_path_component(&validate_message_id(&attachment.id)?, "attachment ID")?;
        validate_attachment_path_component(
            &normalize_attachment_name(&attachment.name)?,
            "attachment filename",
        )?;
        let config = self.config()?;
        let password = load_credential(&self.inner.credential_path, &config)?
            .ok_or_else(|| "No saved chat passphrase was found.".to_string())?;
        let client = reqwest::Client::builder()
            .connect_timeout(ATTACHMENT_CONNECT_TIMEOUT)
            .timeout(ATTACHMENT_DOWNLOAD_TIMEOUT)
            .build()
            .map_err(|error| format!("Could not initialize attachment download client: {error}"))?;
        let mut response = client
            .get(&attachment.url)
            .basic_auth(&config.account, Some(&password))
            .send()
            .await
            .map_err(|error| format!("Attachment download failed: {error}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "Attachment download failed with HTTP {}.",
                response.status().as_u16(),
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > attachment.size || length > MAX_ATTACHMENT_BYTES)
        {
            return Err("Downloaded attachment failed its size or checksum check.".into());
        }
        let max_bytes = attachment.size.min(MAX_ATTACHMENT_BYTES) as usize;
        let mut bytes = Vec::with_capacity(max_bytes.min(64 * 1024));
        let mut hasher = Sha256::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| format!("Could not read attachment download: {error}"))?
        {
            if bytes.len().saturating_add(chunk.len()) > max_bytes {
                return Err("Downloaded attachment failed its size or checksum check.".into());
            }
            hasher.update(&chunk);
            bytes.extend_from_slice(&chunk);
        }
        if bytes.len() as u64 != attachment.size
            || format!("{:x}", hasher.finalize()) != attachment.sha256
        {
            return Err("Downloaded attachment failed its size or checksum check.".into());
        }
        let path = resolve_attachment_cache_path(
            &self.inner.config_path,
            &attachment.id,
            &attachment.name,
        )?;
        crate::persistence::write_secret_bytes_atomic(&path, &bytes)
            .map_err(|error| error.to_string())?;
        self.inner
            .database
            .set_attachment_local_path(&attachment.id, &path.to_string_lossy())
    }

    pub fn open_attachment(&self, file_id: &str) -> Result<(), String> {
        let file_id = validate_message_id(file_id)?;
        let attachment = self
            .inner
            .database
            .attachment(&file_id)?
            .ok_or_else(|| "That attachment is not in the local chat cache.".to_string())?;
        let path = attachment
            .local_path
            .filter(|path| std::path::Path::new(path).is_file())
            .ok_or_else(|| "Download the attachment before opening it.".to_string())?;
        #[cfg(target_os = "macos")]
        let mut command = std::process::Command::new("open");
        #[cfg(target_os = "linux")]
        let mut command = std::process::Command::new("xdg-open");
        #[cfg(target_os = "windows")]
        let mut command = std::process::Command::new("explorer");
        command
            .arg(path)
            .spawn()
            .map_err(|error| format!("Could not open attachment: {error}"))?;
        Ok(())
    }

    pub fn attachment_preview(&self, file_id: &str) -> Result<String, String> {
        let file_id = validate_message_id(file_id)?;
        let attachment = self
            .inner
            .database
            .attachment(&file_id)?
            .ok_or_else(|| "That attachment is not in the local chat cache.".to_string())?;
        if !matches!(
            attachment.mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return Err("That attachment does not have an inline image preview.".into());
        }
        if attachment.size > 10 * 1024 * 1024 {
            return Err("Image is too large for an inline preview.".into());
        }
        let path = attachment
            .local_path
            .filter(|path| std::path::Path::new(path).is_file())
            .ok_or_else(|| "Download the attachment before previewing it.".to_string())?;
        let bytes = fs::read(path).map_err(|error| error.to_string())?;
        if format!("{:x}", Sha256::digest(&bytes)) != attachment.sha256 {
            return Err("Cached attachment failed its checksum check.".into());
        }
        Ok(format!(
            "data:{};base64,{}",
            attachment.mime,
            STANDARD.encode(bytes),
        ))
    }
}

#[cfg(test)]
mod attachment_tests {
    use super::*;

    #[test]
    fn resolve_attachment_cache_path_rejects_traversal_and_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("chat.json");

        let valid = resolve_attachment_cache_path(&config_path, "file-123", "report.pdf").unwrap();
        let canonical_root = fs::canonicalize(dir.path().join("chat-files")).unwrap();
        assert!(valid.starts_with(&canonical_root));
        assert_eq!(valid.file_name().unwrap(), "report.pdf");

        for bad_id in [
            "..",
            ".",
            "../escape",
            "..\\escape",
            "a/b",
            "a\\b",
            "id\0x",
            "C:evil",
        ] {
            assert!(
                resolve_attachment_cache_path(&config_path, bad_id, "report.pdf").is_err(),
                "expected attachment id {bad_id:?} to fail"
            );
        }

        for bad_name in ["..", ".", "", "a\0b"] {
            assert!(
                resolve_attachment_cache_path(&config_path, "file-123", bad_name).is_err(),
                "expected attachment name {bad_name:?} to fail"
            );
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = dir.path().join("outside");
            fs::create_dir_all(&outside).unwrap();
            let symlink_id_dir = dir.path().join("chat-files").join("symlinked-id");
            symlink(&outside, &symlink_id_dir).unwrap();
            assert!(resolve_attachment_cache_path(&config_path, "symlinked-id", "a.txt").is_err());
        }
    }
}
