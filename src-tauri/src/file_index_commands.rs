use crate::file_index::{
    ContentSearchReport, ContentSearchRequest, ContentSearchToken, FileFilterHit, FileIndexEntry,
    FileIndexError, FileIndexSnapshot, FileMove, IndexRefresh, WorkspaceFileIndex,
    NOISE_DIRECTORIES, RENDERER_RECENT_FILES_LIMIT,
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter};

#[derive(Default)]
struct ActiveWorkspace {
    index: Option<Arc<WorkspaceFileIndex>>,
    watcher: Option<RecommendedWatcher>,
}

#[derive(Default)]
pub struct FileIndexState {
    active: Mutex<ActiveWorkspace>,
    open_generation: Arc<AtomicU64>,
}

impl FileIndexState {
    pub(crate) fn index(&self) -> Result<Arc<WorkspaceFileIndex>, String> {
        self.active
            .lock()
            .map_err(|error| error.to_string())?
            .index
            .clone()
            .ok_or_else(|| "No workspace file index is open.".into())
    }

    fn begin_open(&self) -> u64 {
        self.open_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn is_current_generation(&self, generation: u64) -> bool {
        self.open_generation.load(Ordering::Acquire) == generation
    }

    fn install_if_current(
        &self,
        generation: u64,
        index: Arc<WorkspaceFileIndex>,
        watcher: Option<RecommendedWatcher>,
    ) -> Result<bool, String> {
        let mut active = self.active.lock().map_err(|error| error.to_string())?;
        if !self.is_current_generation(generation) {
            return Ok(false);
        }
        active.index = Some(index);
        active.watcher = watcher;
        Ok(true)
    }
}

fn should_emit_for_generation(open_generation: &AtomicU64, generation: u64) -> bool {
    open_generation.load(Ordering::Acquire) == generation
}

#[tauri::command]
pub fn file_index_close(state: tauri::State<'_, FileIndexState>) -> Result<(), String> {
    let mut active = state.active.lock().map_err(|error| error.to_string())?;
    state.begin_open();
    *active = ActiveWorkspace::default();
    Ok(())
}

#[tauri::command]
pub async fn file_index_open(
    app: AppHandle,
    state: tauri::State<'_, FileIndexState>,
    workspace: String,
    defer_scan: Option<bool>,
) -> Result<FileIndexSnapshot, String> {
    let generation = state.begin_open();
    let index = tauri::async_runtime::spawn_blocking(move || {
        if defer_scan.unwrap_or(false) {
            WorkspaceFileIndex::prepare(workspace)
        } else {
            WorkspaceFileIndex::open(workspace)
        }
    })
    .await
    .map_err(|error| format!("File index task failed: {error}"))?
    .map_err(|error| error.to_string())?;
    let files = index.files();
    if !state.is_current_generation(generation) {
        return Ok(files);
    }
    let index = Arc::new(index);
    let watcher = match watch_workspace(
        index.clone(),
        app,
        Arc::clone(&state.open_generation),
        generation,
    ) {
        Ok(watcher) => Some(watcher),
        Err(error) => {
            log::warn!("Workspace file watching is unavailable: {error}");
            None
        }
    };
    let _ = state.install_if_current(generation, index, watcher)?;
    Ok(files)
}

#[tauri::command]
pub async fn file_index_files(
    state: tauri::State<'_, FileIndexState>,
    limit: Option<usize>,
) -> Result<FileIndexSnapshot, String> {
    let index = state.index()?;
    tauri::async_runtime::spawn_blocking(move || match limit {
        Some(max) => index.recent_files(max),
        None => index.files(),
    })
    .await
    .map_err(|error| format!("File index task failed: {error}"))
}

#[tauri::command]
pub async fn file_index_lookup_paths(
    state: tauri::State<'_, FileIndexState>,
    paths: Vec<String>,
) -> Result<Vec<FileIndexEntry>, String> {
    let index = state.index()?;
    tauri::async_runtime::spawn_blocking(move || index.lookup_paths(&paths))
        .await
        .map_err(|error| format!("File index lookup task failed: {error}"))
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceChanged {
    report: IndexRefresh,
    paths: Vec<String>,
    replace_all: bool,
    files: Vec<FileIndexEntry>,
    /// Files recognized under a new path (same filesystem identity): external
    /// moves the renderer must reconcile into open editor buffers.
    moves: Vec<FileMove>,
}

fn watch_workspace(
    index: Arc<WorkspaceFileIndex>,
    app: AppHandle,
    open_generation: Arc<AtomicU64>,
    generation: u64,
) -> Result<RecommendedWatcher, String> {
    let root = index.workspace();
    let event_root = root.clone();
    let (sender, receiver) = mpsc::channel::<Vec<PathBuf>>();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else {
            return;
        };
        let paths: Vec<_> = event
            .paths
            .into_iter()
            .filter(|path| !ignored_watch_path(&event_root, path))
            .collect();
        if !paths.is_empty() {
            let _ = sender.send(paths);
        }
    })
    .map_err(|error| error.to_string())?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .map_err(|error| error.to_string())?;

    std::thread::Builder::new()
        .name("mimir-workspace-watch".into())
        .spawn(move || {
            while let Ok(first) = receiver.recv() {
                if !should_emit_for_generation(&open_generation, generation) {
                    return;
                }
                let mut changed = first;
                loop {
                    match receiver.recv_timeout(Duration::from_millis(110)) {
                        Ok(paths) => changed.extend(paths),
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                if !should_emit_for_generation(&open_generation, generation) {
                    return;
                }
                let mut seen = HashSet::new();
                changed.retain(|path| seen.insert(path.clone()));
                match workspace_change(&index, changed) {
                    Ok(payload) => {
                        if !should_emit_for_generation(&open_generation, generation) {
                            return;
                        }
                        let _ = app.emit("mimir://workspace-files-changed", payload);
                    }
                    Err(error) => log::warn!("Workspace refresh after file change failed: {error}"),
                }
            }
        })
        .map_err(|error| error.to_string())?;

    Ok(watcher)
}

fn ignored_watch_path(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .any(crate::workspace_files::is_hidden_entry_name)
}

fn workspace_change(
    index: &WorkspaceFileIndex,
    changed: Vec<PathBuf>,
) -> Result<WorkspaceChanged, FileIndexError> {
    let root = index.workspace();
    let index_paths: Vec<_> = changed
        .iter()
        .filter(|path| {
            !path
                .strip_prefix(&root)
                .unwrap_or(path)
                .components()
                .filter_map(|component| component.as_os_str().to_str())
                .any(|component| NOISE_DIRECTORIES.contains(&component))
        })
        .cloned()
        .collect();
    // Output changes must reach the browser without rescanning the workspace
    // or cancelling a search. An empty refresh_paths call would do both.
    let (report, moves) = if index_paths.is_empty() {
        (
            IndexRefresh {
                generation: index.generation(),
                added: 0,
                removed: 0,
                changed: 0,
                total: index.files().len(),
            },
            Vec::new(),
        )
    } else {
        index.refresh_paths(&index_paths)?
    };
    // Structural index changes send a bounded recent-first snapshot so large
    // workspaces never serialize every entry over IPC. Browser-only changes
    // send an empty delta with the affected paths for tree reloads.
    let replace_all = report.added > 0 || report.removed > 0;
    let files = if replace_all {
        index.recent_files(RENDERER_RECENT_FILES_LIMIT).to_entries()
    } else if index_paths.is_empty() {
        Vec::new()
    } else {
        index.files_for_paths(&index_paths)
    };
    Ok(WorkspaceChanged {
        report,
        paths: changed
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        replace_all,
        files,
        moves,
    })
}

#[tauri::command]
pub async fn file_index_filter(
    state: tauri::State<'_, FileIndexState>,
    query: String,
    max_results: Option<usize>,
) -> Result<Vec<FileFilterHit>, String> {
    let index = state.index()?;
    tauri::async_runtime::spawn_blocking(move || index.filter_files(&query, max_results))
        .await
        .map_err(|error| format!("File filter task failed: {error}"))
}

#[tauri::command]
pub async fn file_index_refresh(
    state: tauri::State<'_, FileIndexState>,
) -> Result<IndexRefresh, String> {
    let index = state.index()?;
    tauri::async_runtime::spawn_blocking(move || index.refresh())
        .await
        .map_err(|error| format!("File index refresh task failed: {error}"))?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn file_index_begin_search(
    state: tauri::State<'_, FileIndexState>,
) -> Result<ContentSearchToken, String> {
    Ok(state.index()?.begin_content_search())
}

#[tauri::command]
pub fn file_index_cancel_search(
    state: tauri::State<'_, FileIndexState>,
    token: ContentSearchToken,
) -> Result<bool, String> {
    Ok(state.index()?.cancel_content_search(token))
}

#[tauri::command]
pub async fn file_index_search(
    state: tauri::State<'_, FileIndexState>,
    token: ContentSearchToken,
    request: ContentSearchRequest,
) -> Result<ContentSearchReport, String> {
    let index = state.index()?;
    tauri::async_runtime::spawn_blocking(move || index.search_content(token, &request))
        .await
        .map_err(|error| format!("File content search task failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn default_state_reports_missing_workspace() {
        let state = FileIndexState::default();
        assert_eq!(
            state.index().unwrap_err(),
            "No workspace file index is open."
        );
    }

    #[test]
    fn watcher_keeps_output_paths_and_skips_hidden_entries() {
        let root = Path::new("/workspace/out");
        for relative in [
            "out",
            "out/report.md",
            "nested/out/report.md",
            "build/report.md",
            "coverage/report.md",
            "dist/report.md",
            "target/report.md",
            "notes.md",
        ] {
            assert!(
                !ignored_watch_path(root, &root.join(relative)),
                "{relative}"
            );
        }
        for relative in [
            ".git/index",
            "node_modules/pkg/index.js",
            "out/.DS_Store",
            "out/.cache/data",
        ] {
            assert!(ignored_watch_path(root, &root.join(relative)), "{relative}");
        }
    }

    #[test]
    fn output_changes_notify_browser_without_rescanning_or_cancelling_search() {
        let temp = tempdir().unwrap();
        fs::write(temp.path().join(".gitignore"), "out/\n").unwrap();
        fs::write(temp.path().join("notes.md"), "needle").unwrap();
        let index = WorkspaceFileIndex::open(temp.path()).unwrap();
        let root = index.workspace();
        let generation = index.generation();
        let token = index.begin_content_search();
        let before = index.files().to_entries();
        // A full scan would discover this file. Output events must not do so.
        fs::write(root.join("unreported.md"), "another event batch").unwrap();

        for folder in ["out", "build", "coverage", "dist", "target", "nested/out"] {
            let directory = root.join(folder);
            fs::create_dir_all(&directory).unwrap();
            let original = directory.join("report.md");
            fs::write(&original, "result").unwrap();
            let created = vec![directory.clone(), original.clone()];
            let renamed = directory.join("renamed.md");
            let batches = [
                created,
                vec![original.clone()],
                vec![original.clone(), renamed.clone()],
                vec![renamed.clone(), directory.clone()],
            ];
            for (step, changed) in batches.into_iter().enumerate() {
                match step {
                    1 => fs::write(&original, "changed result").unwrap(),
                    2 => fs::rename(&original, &renamed).unwrap(),
                    3 => fs::remove_dir_all(&directory).unwrap(),
                    _ => {}
                }
                let expected_paths: Vec<_> = changed
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                let payload = workspace_change(&index, changed).unwrap();
                assert_eq!(payload.paths, expected_paths);
                assert!(!payload.replace_all);
                assert!(payload.files.is_empty());
                assert!(payload.moves.is_empty());
                assert_eq!(payload.report.generation, generation);
                assert_eq!(payload.report.total, before.len());
                assert_eq!(
                    (
                        payload.report.added,
                        payload.report.removed,
                        payload.report.changed
                    ),
                    (0, 0, 0)
                );
                assert_eq!(index.files().to_entries(), before);
            }
        }

        let report = index.search_content(
            token,
            &ContentSearchRequest {
                query: "needle".into(),
                ..Default::default()
            },
        );
        assert!(!report.cancelled);
        assert_eq!(report.matches.len(), 1);
    }

    #[test]
    fn mixed_source_and_output_events_update_search_and_keep_all_browser_paths() {
        let temp = tempdir().unwrap();
        let index = WorkspaceFileIndex::open(temp.path()).unwrap();
        let root = index.workspace();
        let source = root.join("notes.md");
        fs::write(&source, "needle").unwrap();
        fs::create_dir(root.join("out")).unwrap();
        let output = root.join("out/report.md");
        fs::write(&output, "needle").unwrap();

        let payload = workspace_change(&index, vec![source.clone(), output.clone()]).unwrap();
        assert_eq!(
            payload.paths,
            vec![source.to_string_lossy(), output.to_string_lossy()]
        );
        assert!(payload.replace_all);
        assert_eq!(payload.report.added, 1);
        assert_eq!(payload.files.len(), 1);
        assert_eq!(payload.files[0].relative_path, "notes.md");
        assert!(index.filter_files("report", None).is_empty());
    }

    #[test]
    fn superseded_open_generation_is_ignored_and_watcher_emission_stops() {
        let first_dir = tempdir().unwrap();
        let second_dir = tempdir().unwrap();
        fs::write(first_dir.path().join("first.md"), "one").unwrap();
        fs::write(second_dir.path().join("second.md"), "two").unwrap();

        let state = FileIndexState::default();
        let gen_one = state.begin_open();
        let gen_two = state.begin_open();

        let first_index = Arc::new(WorkspaceFileIndex::open(first_dir.path()).unwrap());
        let second_index = Arc::new(WorkspaceFileIndex::open(second_dir.path()).unwrap());

        assert!(state
            .install_if_current(gen_two, second_index.clone(), None)
            .unwrap());
        assert!(!state
            .install_if_current(gen_one, first_index, None)
            .unwrap());
        assert_eq!(state.index().unwrap().workspace(), second_index.workspace());
        assert!(!should_emit_for_generation(&state.open_generation, gen_one));
        assert!(should_emit_for_generation(&state.open_generation, gen_two));
    }

    #[test]
    fn workspace_change_caps_replace_all_payload_to_renderer_limit() {
        let temp = tempdir().unwrap();
        for item in 0..(RENDERER_RECENT_FILES_LIMIT + 15) {
            fs::write(temp.path().join(format!("item-{item:03}.md")), "body").unwrap();
        }
        let index = WorkspaceFileIndex::open(temp.path()).unwrap();
        let added = index.workspace().join("fresh.md");
        fs::write(&added, "new").unwrap();

        let payload = workspace_change(&index, vec![added]).unwrap();
        assert!(payload.replace_all);
        assert_eq!(payload.report.added, 1);
        assert_eq!(payload.report.total, RENDERER_RECENT_FILES_LIMIT + 16);
        assert_eq!(payload.files.len(), RENDERER_RECENT_FILES_LIMIT);
    }
}
