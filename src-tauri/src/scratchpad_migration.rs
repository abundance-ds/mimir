//! One-way migration of the old shared Scratchpad. No runtime aliases.
use super::{git, regular_or_missing, tracked, SavedText};
use crate::persistence;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

static LOCK: Mutex<()> = Mutex::new(());
const OLD_MARKER: &str = "# Mimir: shared Scratchpad link (local to this project)";

#[derive(Default, Serialize, Deserialize)]
struct Migration {
    version: u8,
    archive: Option<String>,
    pending_links: Vec<PathBuf>,
    notice_dismissed: bool,
}

fn state_path(home: &Path) -> PathBuf {
    home.join(".mimir/migrations/scratchpad-projects-v1.json")
}

fn load(home: &Path) -> Result<Option<Migration>, String> {
    persistence::load_json_optional(state_path(home)).map_err(|e| e.to_string())
}

pub(super) fn run(home: &Path) -> Result<(), String> {
    let _guard = LOCK.lock().map_err(|e| e.to_string())?;
    let mut state = match load(home)? {
        Some(state) => state,
        None => {
            let old = home.join(".mimir/scratchpad.md");
            let journal = home.join(".mimir/scratchpad-history.json");
            let links = home.join(".mimir/scratchpad-links.json");
            // Do not create migration files in a fresh installation.
            if !old.exists() && !journal.exists() && !links.exists() {
                return Ok(());
            }
            let raw = read_optional(&old)?;
            let history_raw = read_optional(&journal)?;
            let archive = home.join(".mimir/recovery/shared-scratchpad.md");
            if raw.is_some() || history_raw.is_some() {
                let mut text = String::from("# Previous shared Scratchpad\n\nThis is a recovery document, not an active Scratchpad. Copy the text you need into a project's Scratchpad.\n\n## Last document text\n\n");
                block(&mut text, body(raw.as_deref().unwrap_or("")));
                if let Some(history) = history_raw.as_deref() {
                    match serde_json::from_str::<Vec<SavedText>>(history) {
                        Ok(entries) => {
                            text.push_str("\n## Saved history\n");
                            for entry in entries {
                                let time = chrono::DateTime::from_timestamp_millis(entry.time as i64)
                                    .map(|t| t.to_rfc3339()).unwrap_or_else(|| entry.time.to_string());
                                text.push_str(&format!("\n### {time}\n\n"));
                                block(&mut text, &entry.content);
                            }
                        },
                        Err(_) => text.push_str("\nThe old history file could not be decoded. Its original bytes remain in the recovery folder.\n"),
                    }
                    preserve(
                        &home.join(".mimir/recovery/shared-scratchpad-history.json"),
                        history,
                    )?;
                }
                if let Some(raw) = raw.as_deref() {
                    preserve(
                        &home.join(".mimir/recovery/shared-scratchpad-original.md"),
                        raw,
                    )?;
                }
                preserve(&archive, &text)?;
            }
            let pending_links: Vec<PathBuf> =
                match persistence::load_json_optional_quarantining(&links)
                    .map_err(|e| e.to_string())?
                {
                    persistence::QuarantinedLoad::Loaded(links) => links,
                    _ => Vec::new(),
                };
            let state = Migration {
                version: 1,
                archive: archive
                    .exists()
                    .then(|| archive.to_string_lossy().into_owned()),
                pending_links,
                notice_dismissed: false,
            };
            // Commit the archive before retiring any links. The original files
            // remain untouched, but no normal Scratchpad code reads them.
            persistence::write_json_atomic(state_path(home), &state).map_err(|e| e.to_string())?;
            state
        }
    };
    if state.version != 1 {
        return Err("Unknown Scratchpad migration version.".into());
    }
    let mut pending = Vec::new();
    for link in &state.pending_links {
        let Some(workspace) = link.parent() else {
            continue;
        };
        if !workspace.is_dir() {
            pending.push(link.clone());
            continue;
        }
        if let Err(error) = clean(home, workspace) {
            log::warn!("Scratchpad link migration: {error}");
            pending.push(link.clone());
        }
    }
    if pending != state.pending_links {
        state.pending_links = pending;
        persistence::write_json_atomic(state_path(home), &state).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn notice(home: &Path, dismiss: bool) -> Result<Option<String>, String> {
    run(home)?;
    let _guard = LOCK.lock().map_err(|e| e.to_string())?;
    let Some(mut state) = load(home)? else {
        return Ok(None);
    };
    if dismiss && !state.notice_dismissed {
        state.notice_dismissed = true;
        persistence::write_json_atomic(state_path(home), &state).map_err(|e| e.to_string())?;
    }
    Ok(if state.notice_dismissed {
        None
    } else {
        state.archive
    })
}

pub(super) fn clean_workspace(home: &Path, workspace: &Path) -> Result<(), String> {
    let _guard = LOCK.lock().map_err(|e| e.to_string())?;
    clean(home, workspace)
}

fn clean(home: &Path, workspace: &Path) -> Result<(), String> {
    let link = workspace.join("scratchpad.md");
    let target = home.join(".mimir/scratchpad.md");
    let points_to_old = fs::read_link(&link).ok().is_some_and(|path| {
        let path = if path.is_absolute() {
            path
        } else {
            workspace.join(path)
        };
        path == target
            || path
                .canonicalize()
                .ok()
                .is_some_and(|p| Some(p) == target.canonicalize().ok())
    });
    if points_to_old && !tracked(workspace, &["scratchpad.md"])? {
        fs::remove_file(&link).map_err(|e| e.to_string())?;
    }
    // Detached ordinary files and unrelated links stay exactly where they are.
    remove_owned_rules(&workspace.join(".ignore"), &["!/scratchpad.md".into()])?;
    // A detached file can contain private draft text. Keep its old Git
    // exclusion; removing it could let managed sync publish that text.
    let removed =
        fs::symlink_metadata(&link).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    if removed {
        if let (Some(root), Some(exclude)) = (
            git(workspace, &["rev-parse", "--show-toplevel"]),
            git(
                workspace,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "info/exclude",
                ],
            ),
        ) {
            if let Ok(relative) = link.strip_prefix(root) {
                remove_owned_rules(
                    Path::new(&exclude),
                    &[format!("/{}", relative.to_string_lossy())],
                )?;
            }
        }
    }
    Ok(())
}

fn remove_owned_rules(path: &Path, rules: &[String]) -> Result<(), String> {
    // Never modify a symlinked ignore file or unrelated rules, even if the
    // same rule occurs outside a block written by the old Mimir version.
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file() || m.file_type().is_symlink()) {
        return Ok(());
    }
    let Some(text) = read_optional(path)? else {
        return Ok(());
    };
    let mut owned = false;
    let mut output = String::new();
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == OLD_MARKER {
            owned = true;
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            owned = false;
        }
        if owned && rules.iter().any(|rule| rule == trimmed) {
            continue;
        }
        output.push_str(line);
    }
    if output != text {
        persistence::write_bytes_atomic(path, output.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn preserve(path: &Path, text: &str) -> Result<(), String> {
    regular_or_missing(path)?;
    if let Some(existing) = read_optional(path)? {
        if existing == text {
            return Ok(());
        }
        return Err(format!(
            "Recovery file already exists: {}. The old Scratchpad has not been replaced.",
            path.display()
        ));
    }
    persistence::write_bytes_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
}

fn block(output: &mut String, text: &str) {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(3.max(longest + 1));
    output.push_str(&format!("{fence}markdown\n{text}\n{fence}\n"));
}

fn body(raw: &str) -> &str {
    if raw.starts_with("<!-- Mimir scratchpad:") {
        if let Some(end) = raw.find("-->") {
            return raw[end + 3..].trim_start_matches(['\r', '\n']);
        }
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    #[cfg(unix)]
    fn migration_is_repeatable_preserves_history_and_only_removes_owned_links() {
        let home = tempdir().unwrap();
        let workspace = tempdir().unwrap();
        fs::create_dir_all(home.path().join(".mimir")).unwrap();
        let old = home.path().join(".mimir/scratchpad.md");
        fs::write(&old, "<!-- Mimir scratchpad: old -->\n\nLatest").unwrap();
        fs::write(
            home.path().join(".mimir/scratchpad-history.json"),
            r#"[{"time":1,"content":"Earlier"}]"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(&old, workspace.path().join("scratchpad.md")).unwrap();
        persistence::write_json_atomic(
            home.path().join(".mimir/scratchpad-links.json"),
            &vec![workspace.path().join("scratchpad.md")],
        )
        .unwrap();
        fs::write(
            workspace.path().join(".ignore"),
            format!("build/\n!/scratchpad.md\n\n{OLD_MARKER}\n!/scratchpad.md\n"),
        )
        .unwrap();
        run(home.path()).unwrap();
        run(home.path()).unwrap();
        assert!(!workspace.path().join("scratchpad.md").exists());
        assert_eq!(
            fs::read_to_string(workspace.path().join(".ignore")).unwrap(),
            "build/\n!/scratchpad.md\n\n"
        );
        let archive = fs::read_to_string(notice(home.path(), false).unwrap().unwrap()).unwrap();
        assert!(archive.contains("Latest") && archive.contains("Earlier"));
        assert!(old.exists());
        assert!(notice(home.path(), true).unwrap().is_none());
        assert!(notice(home.path(), false).unwrap().is_none());
        fs::write(workspace.path().join("scratchpad.md"), "Detached text").unwrap();
        clean_workspace(home.path(), workspace.path()).unwrap();
        assert_eq!(
            fs::read_to_string(workspace.path().join("scratchpad.md")).unwrap(),
            "Detached text"
        );
    }

    #[test]
    fn detached_private_text_stays_excluded_from_git() {
        let home = tempdir().unwrap();
        let workspace = tempdir().unwrap();
        git(workspace.path(), &["init"]).unwrap();
        fs::write(
            workspace.path().join("scratchpad.md"),
            "Private detached draft",
        )
        .unwrap();
        let exclude = git(
            workspace.path(),
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "info/exclude",
            ],
        )
        .unwrap();
        fs::write(&exclude, format!("{OLD_MARKER}\n/scratchpad.md\n")).unwrap();
        clean_workspace(home.path(), workspace.path()).unwrap();
        assert!(git(workspace.path(), &["check-ignore", "scratchpad.md"]).is_some());
        assert_eq!(
            fs::read_to_string(workspace.path().join("scratchpad.md")).unwrap(),
            "Private detached draft"
        );
    }

    #[test]
    fn a_corrupt_legacy_link_list_does_not_block_project_storage() {
        let home = tempdir().unwrap();
        fs::create_dir_all(home.path().join(".mimir")).unwrap();
        fs::write(
            home.path().join(".mimir/scratchpad-links.json"),
            "{broken links",
        )
        .unwrap();
        run(home.path()).unwrap();
        assert!(state_path(home.path()).exists());
        assert!(fs::read_dir(home.path().join(".mimir"))
            .unwrap()
            .flatten()
            .any(|entry| {
                fs::read_to_string(entry.path()).ok().as_deref() == Some("{broken links")
            }));
    }

    #[test]
    fn corrupt_history_is_preserved_and_fresh_installs_have_no_notice() {
        let home = tempdir().unwrap();
        assert!(notice(home.path(), false).unwrap().is_none());
        assert!(!state_path(home.path()).exists());
        fs::create_dir_all(home.path().join(".mimir")).unwrap();
        fs::write(
            home.path().join(".mimir/scratchpad-history.json"),
            "{broken",
        )
        .unwrap();
        run(home.path()).unwrap();
        assert_eq!(
            fs::read_to_string(
                home.path()
                    .join(".mimir/recovery/shared-scratchpad-history.json")
            )
            .unwrap(),
            "{broken"
        );
    }

    #[test]
    #[cfg(unix)]
    fn interrupted_archiving_and_an_unavailable_project_can_resume_safely() {
        let home = tempdir().unwrap();
        fs::create_dir_all(home.path().join(".mimir/recovery")).unwrap();
        let old = home.path().join(".mimir/scratchpad.md");
        fs::write(&old, "Latest text").unwrap();
        let history = r#"[{"time":1,"content":"Earlier text"}]"#;
        fs::write(home.path().join(".mimir/scratchpad-history.json"), history).unwrap();
        // Simulate interruption after the first recovery copy, before the marker.
        fs::write(
            home.path()
                .join(".mimir/recovery/shared-scratchpad-history.json"),
            history,
        )
        .unwrap();
        let workspace = home.path().join("unavailable-project");
        let link = workspace.join("scratchpad.md");
        persistence::write_json_atomic(
            home.path().join(".mimir/scratchpad-links.json"),
            &vec![link.clone()],
        )
        .unwrap();
        run(home.path()).unwrap();
        assert_eq!(
            load(home.path()).unwrap().unwrap().pending_links,
            vec![link.clone()]
        );
        fs::create_dir(&workspace).unwrap();
        std::os::unix::fs::symlink(&old, &link).unwrap();
        run(home.path()).unwrap();
        assert!(load(home.path()).unwrap().unwrap().pending_links.is_empty());
        assert!(fs::symlink_metadata(&link).is_err());
        let archive = fs::read_to_string(notice(home.path(), false).unwrap().unwrap()).unwrap();
        assert!(archive.contains("Latest text") && archive.contains("Earlier text"));
        assert_eq!(fs::read_to_string(old).unwrap(), "Latest text");
    }

    #[test]
    #[cfg(unix)]
    fn archive_collision_does_not_remove_a_link_or_overwrite_recovery_data() {
        let home = tempdir().unwrap();
        let workspace = tempdir().unwrap();
        fs::create_dir_all(home.path().join(".mimir/recovery")).unwrap();
        let old = home.path().join(".mimir/scratchpad.md");
        fs::write(&old, "Latest text").unwrap();
        let archive = home
            .path()
            .join(".mimir/recovery/shared-scratchpad-original.md");
        fs::write(&archive, "Existing recovery text").unwrap();
        let link = workspace.path().join("scratchpad.md");
        std::os::unix::fs::symlink(&old, &link).unwrap();
        persistence::write_json_atomic(
            home.path().join(".mimir/scratchpad-links.json"),
            &vec![link.clone()],
        )
        .unwrap();
        assert!(run(home.path()).is_err());
        assert!(!state_path(home.path()).exists());
        assert_eq!(fs::read_link(link).unwrap(), old);
        assert_eq!(
            fs::read_to_string(archive).unwrap(),
            "Existing recovery text"
        );
        assert_eq!(fs::read_to_string(old).unwrap(), "Latest text");
    }

    #[test]
    #[cfg(unix)]
    fn tracked_and_unrelated_links_are_not_retired() {
        let home = tempdir().unwrap();
        let workspace = tempdir().unwrap();
        fs::create_dir_all(home.path().join(".mimir")).unwrap();
        let old = home.path().join(".mimir/scratchpad.md");
        fs::write(&old, "Shared text").unwrap();
        let link = workspace.path().join("scratchpad.md");
        git(workspace.path(), &["init"]).unwrap();
        std::os::unix::fs::symlink(&old, &link).unwrap();
        git(workspace.path(), &["add", "-f", "scratchpad.md"]).unwrap();
        clean_workspace(home.path(), workspace.path()).unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), old);
        git(workspace.path(), &["rm", "--cached", "scratchpad.md"]).unwrap();
        fs::remove_file(&link).unwrap();
        let unrelated = home.path().join("ordinary.md");
        fs::write(&unrelated, "Other text").unwrap();
        std::os::unix::fs::symlink(&unrelated, &link).unwrap();
        clean_workspace(home.path(), workspace.path()).unwrap();
        assert_eq!(fs::read_link(link).unwrap(), unrelated);
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "Other text");
    }
}
