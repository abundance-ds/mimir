//! Checked writes for document tools. The ordinary Editor writer shares this
//! gate, so two local writes cannot pass the same content check.
use crate::ReadTextResponse;
use serde::Serialize;
use std::{fs, path::Path, sync::Mutex};

static WRITES: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentFile {
    path: String,
    content: String,
    open_paths: Vec<String>,
}

#[tauri::command]
pub fn document_file_read(path: String, open_paths: Vec<String>) -> Result<DocumentFile, String> {
    let canonical =
        fs::canonicalize(&path).map_err(|err| format!("Could not read {path}: {err}"))?;
    let content =
        fs::read_to_string(&canonical).map_err(|err| format!("Could not read {path}: {err}"))?;
    let open_paths = open_paths
        .into_iter()
        .filter(|candidate| fs::canonicalize(candidate).is_ok_and(|resolved| resolved == canonical))
        .collect();
    Ok(DocumentFile {
        path: canonical.to_string_lossy().into_owned(),
        content,
        open_paths,
    })
}

#[tauri::command]
pub fn document_file_write(
    path: String,
    content: String,
    expected_content: String,
) -> Result<(), String> {
    let _guard = WRITES.lock().map_err(|err| err.to_string())?;
    let canonical =
        fs::canonicalize(&path).map_err(|err| format!("Could not read {path}: {err}"))?;
    // A replaced file link must not redirect a request after its snapshot.
    if canonical != Path::new(&path) {
        return Err("Document path changed. Read the document again.".into());
    }
    let current =
        fs::read_to_string(&canonical).map_err(|err| format!("Could not read {path}: {err}"))?;
    if current != expected_content {
        return Err("Document conflict: saved text changed. Read the document again.".into());
    }
    write(&canonical, &content)
}

pub fn read_text(path: String, known_stamp: Option<String>) -> Result<ReadTextResponse, String> {
    use std::io::Read;
    let read_error = |err| format!("Could not read {path}: {err}");
    let mut file = fs::File::open(&path).map_err(read_error)?;
    // Use the same handle for metadata and bytes, including during an atomic replacement.
    let stamp = file.metadata().ok().and_then(disk_stamp);
    let content = if stamp.is_some() && stamp == known_stamp {
        None
    } else {
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(read_error)?;
        Some(text)
    };
    Ok(ReadTextResponse {
        path,
        content,
        stamp,
    })
}

fn disk_stamp(metadata: fs::Metadata) -> Option<String> {
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(format!("{}:{}", metadata.len(), modified.as_nanos()))
}

pub fn write_text(path: &Path, content: &str) -> Result<Option<String>, String> {
    let _guard = WRITES.lock().map_err(|err| err.to_string())?;
    crate::persistence::write_bytes_atomic_with_metadata(path, content.as_bytes())
        .map(|metadata| metadata.and_then(disk_stamp))
        .map_err(|err| format!("Could not write {}: {err}", path.display()))
}

fn write(path: &Path, content: &str) -> Result<(), String> {
    crate::persistence::write_bytes_atomic(path, content.as_bytes())
        .map_err(|err| format!("Could not write {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_file_stamp_skips_unchanged_reads_and_detects_a_same_size_edit() {
        use std::fs::FileTimes;
        use std::time::{Duration, SystemTime};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let stamp = write_text(&path, "first").unwrap().unwrap();
        let read = |stamp| read_text(path.to_string_lossy().into_owned(), stamp).unwrap();
        assert_eq!(read(None).stamp.as_ref(), Some(&stamp));
        assert!(read(Some(stamp.clone())).content.is_none());
        fs::write(&path, "other").unwrap();
        let time = SystemTime::now() - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(time))
            .unwrap();
        let changed = read(Some(stamp.clone()));
        assert_ne!(changed.stamp, Some(stamp));
        assert_eq!(changed.content.as_deref(), Some("other"));
    }

    #[test]
    fn checked_write_preserves_newer_text_and_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        write_text(&file, "First\r\nSecond\r\n").unwrap();
        let snapshot = document_file_read(file.to_string_lossy().into(), vec![]).unwrap();
        document_file_write(
            snapshot.path.clone(),
            "Changed\r\n".into(),
            snapshot.content.clone(),
        )
        .unwrap();
        assert!(
            document_file_write(snapshot.path, "Stale".into(), snapshot.content)
                .unwrap_err()
                .contains("conflict")
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "Changed\r\n");
    }

    #[test]
    fn concurrent_changes_cannot_both_replace_the_same_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        write_text(&file, "Original").unwrap();
        let snapshot = document_file_read(file.to_string_lossy().into(), vec![]).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let workers: Vec<_> = ["First", "Second"]
            .into_iter()
            .map(|content| {
                let barrier = barrier.clone();
                let path = snapshot.path.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    document_file_write(path, content.into(), "Original".into())
                })
            })
            .collect();
        assert_eq!(
            workers
                .into_iter()
                .filter_map(|worker| worker.join().unwrap().ok())
                .count(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolves_open_aliases_and_preserves_links() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        let alias = dir.path().join("alias.md");
        write_text(&file, "Original").unwrap();
        std::os::unix::fs::symlink(&file, &alias).unwrap();
        let alias = alias.to_string_lossy().into_owned();
        let snapshot = document_file_read(alias.clone(), vec![alias.clone()]).unwrap();
        assert_eq!(snapshot.open_paths, vec![alias.clone()]);
        document_file_write(snapshot.path, "Comment".into(), snapshot.content).unwrap();
        assert!(fs::symlink_metadata(&alias)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(alias).unwrap(), "Comment");
    }
}
