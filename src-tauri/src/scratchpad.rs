//! Project-local Markdown documents and bounded saved-text history.
use crate::persistence::{self, QuarantinedLoad};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::Emitter;

#[path = "scratchpad_migration.rs"]
mod migration;
const LIMIT: usize = 100;
const CONFLICT: &str = "Scratchpad changed outside the Editor. Your text is still here. Use Keep my text or Use latest.";
const COMPLETION_MARKER: &str = "# Mimir: project Scratchpad completion";
const EXCLUDE_MARKER: &str = "# Mimir: project Scratchpad (local only)";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedText {
    pub time: u64,
    pub content: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub path: String,
    pub workspace: String,
    pub content: String,
    pub history: Vec<SavedText>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    path: String,
    external: bool,
    error: Option<String>,
}

struct Notebook {
    workspace: PathBuf,
    path: PathBuf,
    journal: PathBuf,
    // The file, not the last journal entry, is the saved-text authority. A
    // failed file write may have a recovery entry without having saved text.
    content: String,
    history: Vec<SavedText>,
    last_error: Option<String>,
}

pub fn path_at(workspace: &Path) -> PathBuf {
    workspace.join(".mimir/scratchpad.md")
}

pub fn binding_path(workspace: &str) -> Option<PathBuf> {
    let root = project_root(Path::new(workspace)).ok()?;
    let path = path_at(&root);
    if !path.is_file() {
        return None;
    }
    with_notebook(&path, |book| {
        ensure_untracked(&root)?;
        book.refresh()?;
        Ok(())
    })
    .ok()?;
    Some(path)
}

fn regular_or_missing(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(format!(
            "{} must be a regular file, not a symbolic link.",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn project_root(workspace: &Path) -> Result<PathBuf, String> {
    let root = workspace.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() {
        return Err("The Scratchpad project folder is unavailable.".into());
    }
    // ~/.mimir is app data, never an implicit Home Scratchpad.
    if dirs::home_dir()
        .and_then(|p| p.canonicalize().ok())
        .as_ref()
        == Some(&root)
    {
        return Err(
            "Open a project folder to use Scratchpad. The home folder is not a Scratchpad project."
                .into(),
        );
    }
    let directory = root.join(".mimir");
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => {
            return Err("The project's .mimir path must be a folder, not a symbolic link.".into())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    regular_or_missing(&path_at(&root))?;
    regular_or_missing(&directory.join("scratchpad-history.json"))?;
    Ok(root)
}

fn resolve(path: &Path) -> Result<Option<PathBuf>, String> {
    if path.file_name().is_none_or(|s| s != "scratchpad.md")
        || path
            .parent()
            .and_then(Path::file_name)
            .is_none_or(|s| s != ".mimir")
    {
        return Ok(None);
    }
    let Some(workspace) = path.parent().and_then(Path::parent) else {
        return Ok(None);
    };
    // The old shared file remains an ordinary recovery source, not a managed pad.
    if dirs::home_dir().and_then(|p| p.canonicalize().ok()) == workspace.canonicalize().ok() {
        return Ok(None);
    }
    Ok(Some(path_at(&project_root(workspace)?)))
}

impl Notebook {
    fn open(workspace: &Path, create: bool) -> Result<Self, String> {
        let workspace = project_root(workspace)?;
        let path = path_at(&workspace);
        let journal = workspace.join(".mimir/scratchpad-history.json");
        ensure_untracked(&workspace)?;
        prepare_ignore_rules(&workspace)?;
        if create {
            fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            if !path.exists() && journal.exists() {
                return Err("Scratchpad is missing. Its saved history is still in .mimir/scratchpad-history.json. Restore the file before editing.".into());
            }
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        // Never create a document as a side effect of a read or Save As check.
        let content =
            fs::read_to_string(&path).map_err(|e| format!("Could not read Scratchpad: {e}"))?;
        let history = match persistence::load_json_optional_quarantining(&journal)
            .map_err(|e| e.to_string())?
        {
            QuarantinedLoad::Loaded(value) => value,
            QuarantinedLoad::Missing | QuarantinedLoad::Quarantined { .. } => Vec::new(),
        };
        let mut notebook = Self {
            workspace,
            path,
            journal,
            content: content.clone(),
            history,
            last_error: None,
        };
        notebook.remember(&content)?;
        Ok(notebook)
    }

    fn remember(&mut self, content: &str) -> Result<(), String> {
        if self.history.last().is_some_and(|s| s.content == content) {
            return Ok(());
        }
        ensure_untracked(&self.workspace)?;
        let mut next = self.history.clone();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let time = now.max(next.last().map_or(0, |s| s.time + 1));
        next.push(SavedText {
            time,
            content: content.to_owned(),
        });
        if next.len() > LIMIT {
            next.drain(..next.len() - LIMIT);
        }
        persistence::write_json_atomic(&self.journal, &next).map_err(|e| e.to_string())?;
        self.history = next;
        Ok(())
    }

    fn refresh(&mut self) -> Result<bool, String> {
        project_root(&self.workspace)?;
        let content = match fs::read_to_string(&self.path) {
            Ok(content) => content,
            // Atomic external saves can briefly remove the file. Missing is
            // not Clear, and polling must never recreate a removed document.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("Could not read Scratchpad: {error}")),
        };
        let changed = self.content != content;
        self.remember(&content)?;
        self.content = content;
        Ok(changed)
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            path: self.path.to_string_lossy().into_owned(),
            workspace: self.workspace.to_string_lossy().into_owned(),
            content: self.content.clone(),
            history: self.history.clone(),
        }
    }

    fn save(&mut self, content: &str, expected: &str) -> Result<Snapshot, String> {
        self.refresh()?;
        let current = fs::read_to_string(&self.path)
            .map_err(|e| format!("Could not read Scratchpad: {e}"))?;
        if current != self.content {
            self.remember(&current)?;
            self.content = current.clone();
        }
        if current != expected && current != content {
            return Err(CONFLICT.into());
        }
        ensure_untracked(&self.workspace)?;
        // Preserve both sides before a write. A failed write never advances the
        // saved-content baseline, even when its recovery entry reached disk.
        self.remember(content)?;
        // Journal and Git I/O can take time. Check the file again before the
        // final replace; external file tools do not participate in our lock.
        let latest = fs::read_to_string(&self.path)
            .map_err(|e| format!("Could not read Scratchpad: {e}"))?;
        if latest != current {
            self.remember(&latest)?;
            self.content = latest;
            return Err(CONFLICT.into());
        }
        persistence::write_bytes_atomic(&self.path, content.as_bytes())
            .map_err(|e| format!("Could not save Scratchpad: {e}"))?;
        self.content = content.to_owned();
        self.last_error = None;
        Ok(self.snapshot())
    }
}

fn notebooks() -> &'static Mutex<HashMap<PathBuf, Notebook>> {
    static STATE: OnceLock<Mutex<HashMap<PathBuf, Notebook>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_notebook<T>(
    path: &Path,
    f: impl FnOnce(&mut Notebook) -> Result<T, String>,
) -> Result<T, String> {
    let path = resolve(path)?.ok_or("This file is not a project Scratchpad.")?;
    let mut books = notebooks().lock().map_err(|e| e.to_string())?;
    if !books.contains_key(&path) {
        let workspace = path.parent().unwrap().parent().unwrap();
        books.insert(path.clone(), Notebook::open(workspace, false)?);
    }
    f(books.get_mut(&path).unwrap())
}

/// Used by workspace activation and all launch paths, including headless runs.
pub fn prepare_project(home: &Path, workspace: &Path) -> Result<PathBuf, String> {
    migration::run(home)?;
    migration::clean_workspace(home, workspace)?;
    let workspace = project_root(workspace)?;
    let path = path_at(&workspace);
    let mut books = notebooks().lock().map_err(|e| e.to_string())?;
    if let Some(book) = books.get_mut(&path) {
        prepare_ignore_rules(&workspace)?;
        book.refresh()?;
        if !path.is_file() {
            return Err("Scratchpad is missing. Its saved history has not been cleared.".into());
        }
    } else {
        books.insert(path.clone(), Notebook::open(&workspace, true)?);
    }
    Ok(path)
}

pub fn initialize(app: tauri::AppHandle) {
    if let Some(home) = dirs::home_dir() {
        if let Err(error) = migration::run(&home) {
            log::warn!("Scratchpad migration: {error}");
        }
    }
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        let events = match notebooks().lock() {
            Ok(mut books) => books
                .values_mut()
                .filter_map(|book| match book.refresh() {
                    Ok(changed) => {
                        let recovered = book.last_error.take().is_some();
                        (changed || recovered).then(|| Changed {
                            path: book.snapshot().path,
                            external: changed,
                            error: None,
                        })
                    }
                    Err(error) => {
                        if book.last_error.as_ref() == Some(&error) {
                            return None;
                        }
                        book.last_error = Some(error.clone());
                        Some(Changed {
                            path: book.snapshot().path,
                            external: false,
                            error: Some(error),
                        })
                    }
                })
                .collect::<Vec<_>>(),
            Err(_) => continue,
        };
        for event in events {
            let _ = app.emit("mimir://scratchpad-changed", event);
        }
    });
}

#[tauri::command]
pub async fn scratchpad_snapshot(path: String) -> Result<Snapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_notebook(Path::new(&path), |book| {
            book.refresh()?;
            if !book.path.is_file() {
                return Err(
                    "Scratchpad is missing. Its saved history has not been cleared.".into(),
                );
            }
            Ok(book.snapshot())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn scratchpad_save(
    app: tauri::AppHandle,
    path: String,
    content: String,
    expected: String,
) -> Result<Snapshot, String> {
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        with_notebook(Path::new(&path), |book| book.save(&content, &expected))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit(
        "mimir://scratchpad-changed",
        Changed {
            path: snapshot.path.clone(),
            external: false,
            error: None,
        },
    );
    Ok(snapshot)
}

#[tauri::command]
pub fn scratchpad_resolve(path: String) -> Result<Option<String>, String> {
    resolve(Path::new(&path)).map(|path| path.map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
pub async fn scratchpad_prepare(workspace: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let home = dirs::home_dir().ok_or("Could not find the home folder.")?;
        prepare_project(&home, Path::new(&workspace)).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn scratchpad_migration(dismiss: bool) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let home = dirs::home_dir().ok_or("Could not find the home folder.")?;
        migration::notice(&home, dismiss)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
pub(super) fn git(workspace: &Path, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn discover_repository(workspace: &Path) -> Result<Option<git2::Repository>, String> {
    match git2::Repository::discover(workspace) {
        Ok(repo) => Ok(Some(repo)),
        Err(error) if error.code() == git2::ErrorCode::NotFound => Ok(None),
        Err(error) => Err(format!(
            "Could not check Scratchpad Git exclusions: {error}"
        )),
    }
}

fn worktree_root(repo: &git2::Repository) -> Result<&Path, String> {
    repo.workdir()
        .ok_or_else(|| "The Scratchpad needs a Git working folder.".into())
}

pub(super) fn tracked(workspace: &Path, paths: &[&str]) -> Result<bool, String> {
    let Some(repo) = discover_repository(workspace)? else {
        return Ok(false);
    };
    let canonical = workspace.canonicalize().map_err(|e| e.to_string())?;
    let relative = canonical
        .strip_prefix(worktree_root(&repo)?)
        .map_err(|e| e.to_string())?;
    let index = repo.index().map_err(|e| e.to_string())?;
    Ok(paths.iter().any(|path| {
        let path = relative.join(path);
        (0..=3).any(|stage| index.get_path(&path, stage).is_some())
    }))
}

fn ensure_untracked(workspace: &Path) -> Result<(), String> {
    if tracked(
        workspace,
        &[".mimir/scratchpad.md", ".mimir/scratchpad-history.json"],
    )? {
        return Err("Scratchpad files are tracked by Git. Remove their Git tracking before using them as local Scratchpad files. Mimir has not changed Git tracking.".into());
    }
    Ok(())
}

fn append_rules(path: &Path, marker: &str, rules: &[String]) -> Result<(), String> {
    regular_or_missing(path)?;
    let mut text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let missing: Vec<_> = rules
        .iter()
        .filter(|rule| !text.lines().any(|line| line == rule.as_str()))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("\n{marker}\n"));
    for rule in missing {
        text.push_str(rule);
        text.push('\n');
    }
    persistence::write_bytes_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
}

fn prepare_ignore_rules(workspace: &Path) -> Result<(), String> {
    ensure_untracked(workspace)?;
    let ignore = workspace.join(".ignore");
    regular_or_missing(&ignore)?;
    if let Some(repo) = discover_repository(workspace)? {
        let exclude = repo.commondir().join("info/exclude");
        let canonical = workspace.canonicalize().map_err(|e| e.to_string())?;
        let relative_path = canonical
            .strip_prefix(worktree_root(&repo)?)
            .map_err(|e| e.to_string())?;
        let relative = relative_path
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if relative.contains(['\n', '\r']) {
            return Err(
                "Scratchpad Git exclusions cannot use a folder name with a line break.".into(),
            );
        }
        let escaped: String = relative
            .chars()
            .flat_map(|character| {
                if matches!(character, '\\' | '[' | ']' | '*' | '?' | '#' | '!') {
                    vec!['\\', character]
                } else {
                    vec![character]
                }
            })
            .collect();
        let prefix = if escaped.is_empty() {
            String::new()
        } else {
            format!("{escaped}/")
        };
        let mut rules = [
            ".mimir/scratchpad.md",
            ".mimir/scratchpad-history.json",
            ".mimir/scratchpad-history.json.corrupt-*",
            ".mimir/.scratchpad*.tmp",
        ]
        .iter()
        .map(|name| format!("/{prefix}{name}"))
        .collect::<Vec<_>>();
        if !ignore.exists() {
            rules.push(format!("/{prefix}.ignore"));
        }
        fs::create_dir_all(repo.commondir().join("info")).map_err(|e| e.to_string())?;
        append_rules(&exclude, EXCLUDE_MARKER, &rules)?;
        if !repo
            .status_should_ignore(&relative_path.join(".mimir/scratchpad.md"))
            .map_err(|e| e.to_string())?
        {
            return Err("The local Git rules do not exclude this Scratchpad.".into());
        }
    }
    // Native Codex/Pi completion uses ignore-aware discovery. Re-include only
    // the document; the history remains excluded. Git ignores are unchanged.
    append_rules(
        &ignore,
        COMPLETION_MARKER,
        &["!/.mimir/".into(), "!/.mimir/scratchpad.md".into()],
    )
}

#[cfg(test)]
#[path = "scratchpad_tests.rs"]
mod tests;
