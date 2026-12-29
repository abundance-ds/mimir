//! Quiet Git transport for the managed Team checkout and GitHub Projects.
//!
//! Git is an implementation detail here. The user edits normal files. Mimir
//! batches those edits, keeps one unpublished commit while offline, pulls
//! before it pushes, and retains recovery refs before it rewrites local work.

use crate::{ai_models::app_config_dir, persistence};
use git2::{
    build::CheckoutBuilder, DiffOptions, Index, IndexEntry, IndexTime, Oid, Repository,
    RepositoryState, Signature, Sort, StatusOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};

const TEAM_DIRECTORY: &str = "team-graph";
const PROJECT_AUTOMATIC_SYNC: &str = "mimir.automaticSync";
const PROJECT_GIT_MODE: &str = "mimir.projectGitMode";
const TEAM_MANIFEST: &str = "mimir-team.toml";
const SYNC_MESSAGE: &str = "Mimir sync";
const UNPUBLISHED_CONFIG: &str = "mimir.unpublished";
const UNPUBLISHED_BRANCH_CONFIG: &str = "mimir.unpublishedBranch";
const IDLE_BATCH_SECONDS: u64 = 5 * 60;
const MAX_BATCH_SECONDS: u64 = 30 * 60;
const FETCH_SECONDS: u64 = 5 * 60;
const PROJECT_MAX_BYTES: u64 = 10 * 1024 * 1024;
const TEAM_RESOURCE_MAX_BYTES: u64 = 100 * 1024 * 1024;
const POLL_SECONDS: u64 = 30;
const RECOVERY_REF_LIMIT: usize = 20;
const SYNC_ERROR_EVENT: &str = "mimir://managed-git-error";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepositoryKind {
    Team,
    Project,
    LocalProject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectGitMode {
    Manual,
    Local,
    Github,
}

impl ProjectGitMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Local => "local",
            Self::Github => "github",
        }
    }
}

#[derive(Debug, Clone)]
struct Track {
    kind: RepositoryKind,
    first_change: Option<SystemTime>,
    last_change: Option<SystemTime>,
    signature: String,
    last_fetch: Option<SystemTime>,
    last_synced_at: Option<String>,
    error: Option<String>,
}

impl Track {
    fn new(kind: RepositoryKind) -> Self {
        Self {
            kind,
            first_change: None,
            last_change: None,
            signature: String::new(),
            last_fetch: None,
            last_synced_at: None,
            error: None,
        }
    }
}

#[derive(Default)]
pub struct ManagedGitRuntime {
    tracks: Mutex<HashMap<PathBuf, Track>>,
    repository_locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    installed: AtomicBool,
    tick_running: Arc<AtomicBool>,
}

struct TickGuard(Arc<AtomicBool>);

impl Drop for TickGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedRepositoryStatus {
    managed: bool,
    mode: &'static str,
    branch: Option<String>,
    root: String,
    remote_url: Option<String>,
    state: &'static str,
    pending_changes: usize,
    unpublished: bool,
    excluded: Vec<ManagedExcludedFile>,
    last_synced_at: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedExcludedFile {
    path: String,
    reason: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TeamResourceFile {
    path: String,
    size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubConnectionStatus {
    connected: bool,
    git_available: bool,
    cli_available: bool,
    login: Option<String>,
}

impl ManagedGitRuntime {
    fn repository_lock(&self, root: &Path) -> Arc<Mutex<()>> {
        let root = canonical_or_original(root.to_path_buf());
        self.repository_locks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .entry(root)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub(crate) fn with_repository_lock<T>(&self, root: &Path, operation: impl FnOnce() -> T) -> T {
        let lock = self.repository_lock(root);
        let _guard = lock.lock().unwrap_or_else(|value| value.into_inner());
        operation()
    }

    pub fn install(&self, app: &AppHandle) {
        if self.installed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(root) = team_root() {
            if is_valid_team_repository(&root) {
                self.register(root, RepositoryKind::Team);
            }
        }
        let worker_app = app.clone();
        tauri::async_runtime::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(POLL_SECONDS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let app = worker_app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let runtime = app.state::<ManagedGitRuntime>();
                    runtime.tick(&app);
                });
            }
        });
    }

    fn register(&self, root: PathBuf, kind: RepositoryKind) {
        let normalized = canonical_or_original(root);
        let mut tracks = self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner());
        tracks
            .entry(normalized)
            .and_modify(|track| {
                if track.kind != kind {
                    *track = Track::new(kind);
                }
            })
            .or_insert_with(|| Track::new(kind));
    }

    fn unregister(&self, root: &Path) {
        let normalized = canonical_or_original(root.to_path_buf());
        self.tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .remove(&normalized);
    }

    fn status(&self, root: &Path, kind: RepositoryKind) -> Result<ManagedRepositoryStatus, String> {
        self.register(root.to_path_buf(), kind);
        let root = canonical_or_original(root.to_path_buf());
        let repo = match Repository::open(&root) {
            Ok(repo) => repo,
            Err(_) => {
                return Ok(unmanaged_status(root, "notConfigured"));
            }
        };
        let scan = scan_changes(&repo, kind)?;
        let track = self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .get(&root)
            .cloned()
            .unwrap_or_else(|| Track::new(kind));
        let unpublished = kind != RepositoryKind::LocalProject && unpublished_oid(&repo).is_some();
        let state = if track.error.is_some() {
            "error"
        } else if !scan.eligible.is_empty() || unpublished {
            "pending"
        } else {
            "synced"
        };
        Ok(ManagedRepositoryStatus {
            managed: true,
            mode: if kind == RepositoryKind::LocalProject {
                "local"
            } else {
                "github"
            },
            branch: branch_label(&repo),
            root: root.to_string_lossy().into_owned(),
            remote_url: remote_url(&repo),
            state,
            pending_changes: scan.eligible.len(),
            unpublished,
            excluded: scan.excluded,
            last_synced_at: track.last_synced_at,
            error: track.error,
        })
    }

    fn tick(&self, app: &AppHandle) {
        if self.tick_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let _guard = TickGuard(Arc::clone(&self.tick_running));
        let roots = self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .iter()
            .map(|(path, track)| (path.clone(), track.kind))
            .collect::<Vec<_>>();
        for (root, kind) in roots {
            self.tick_repository(app, &root, kind);
        }
    }

    fn tick_repository(&self, app: &AppHandle, root: &Path, kind: RepositoryKind) {
        self.with_repository_lock(root, || self.tick_repository_locked(app, root, kind));
    }

    fn tick_repository_locked(&self, app: &AppHandle, root: &Path, kind: RepositoryKind) {
        let normalized = canonical_or_original(root.to_path_buf());
        if !self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .get(&normalized)
            .is_some_and(|track| track.kind == kind)
        {
            return;
        }
        let now = SystemTime::now();
        let Ok(repo) = Repository::open(root) else {
            return;
        };
        if !active_kind_matches(&repo, kind) {
            return;
        }
        let Ok(scan) = scan_changes(&repo, kind) else {
            return;
        };
        let signature = scan.signature;
        let (sync_due, fetch_due) = {
            let mut tracks = self
                .tracks
                .lock()
                .unwrap_or_else(|value| value.into_inner());
            let Some(track) = tracks.get_mut(&normalized) else {
                return;
            };
            if !scan.eligible.is_empty() {
                if track.first_change.is_none() {
                    track.first_change = Some(now);
                    track.last_change = Some(now);
                }
                if track.signature != signature {
                    track.signature = signature;
                    track.last_change = Some(now);
                }
            } else {
                track.first_change = None;
                track.last_change = None;
                track.signature.clear();
            }
            let unpublished =
                kind != RepositoryKind::LocalProject && unpublished_oid(&repo).is_some();
            due_actions(track, !scan.eligible.is_empty(), unpublished, now)
        };
        if !sync_due && (!fetch_due || kind == RepositoryKind::LocalProject) {
            return;
        }
        let result = if sync_due {
            sync_repository(root, kind)
        } else {
            fetch_and_integrate(root, kind)
        };
        self.record_result(Some(app), root, kind, now, result, sync_due);
    }

    fn sync_on_activation(&self, app: &AppHandle, root: &Path, kind: RepositoryKind) {
        self.with_repository_lock(root, || self.sync_on_activation_locked(app, root, kind));
    }

    fn sync_on_activation_locked(&self, app: &AppHandle, root: &Path, kind: RepositoryKind) {
        let normalized = canonical_or_original(root.to_path_buf());
        if !self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .get(&normalized)
            .is_some_and(|track| track.kind == kind)
        {
            return;
        }
        if kind == RepositoryKind::LocalProject {
            return;
        }
        let now = SystemTime::now();
        let result = Repository::open(root)
            .map_err(|error| format!("Could not open managed repository: {error}"))
            .and_then(|repo| {
                if !active_kind_matches(&repo, kind) {
                    return Ok(false);
                }
                let scan = scan_changes(&repo, kind)?;
                if activation_requires_publish(
                    !scan.eligible.is_empty(),
                    unpublished_oid(&repo).is_some(),
                ) {
                    sync_repository(root, kind).map(|_| true)
                } else {
                    fetch_and_integrate(root, kind).map(|_| scan.eligible.is_empty())
                }
            });
        match result {
            Ok(completed_batch) => {
                self.record_result(Some(app), root, kind, now, Ok(()), completed_batch)
            }
            Err(error) => self.record_result(Some(app), root, kind, now, Err(error), false),
        }
    }

    fn record_result(
        &self,
        app: Option<&AppHandle>,
        root: &Path,
        kind: RepositoryKind,
        now: SystemTime,
        result: Result<(), String>,
        completed_batch: bool,
    ) {
        let normalized = canonical_or_original(root.to_path_buf());
        let mut tracks = self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner());
        let Some(track) = tracks.get_mut(&normalized) else {
            return;
        };
        if track.kind != kind {
            return;
        }
        track.last_fetch = Some(now);
        match result {
            Ok(()) => {
                if kind == RepositoryKind::Team {
                    if let Some(app) = app {
                        let _ = app.emit("mimir://identity-changed", ());
                    }
                }
                track.error = None;
                if completed_batch {
                    track.last_synced_at = Some(chrono::Utc::now().to_rfc3339());
                    track.first_change = None;
                    track.last_change = None;
                    track.signature.clear();
                }
            }
            Err(error) if is_transient_network_error(&error) => {
                // Offline work is expected. The unpublished commit is the queue.
                track.error = None;
            }
            Err(error) => {
                if let Some(app) = app {
                    let _ = app.emit(
                        SYNC_ERROR_EVENT,
                        serde_json::json!({
                            "root": root.to_string_lossy(),
                            "message": error,
                        }),
                    );
                }
                track.error = Some(error);
            }
        }
        if kind != RepositoryKind::Team {
            if let Some(app) = app {
                let _ = app.emit(PROJECT_GIT_CHANGED, root);
            }
        }
    }

    pub fn flush(&self) {
        let roots = self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .iter()
            .map(|(path, track)| (path.clone(), track.kind))
            .collect::<Vec<_>>();
        for (root, kind) in roots {
            let result = self.with_repository_lock(&root, || {
                let repo = Repository::open(&root).map_err(|e| e.to_string())?;
                if !active_kind_matches(&repo, kind) {
                    return Ok(None);
                }
                commit_pending(&root, kind)
            });
            if let Err(error) = result {
                log::warn!(
                    "Could not close managed Git batch for {}: {error}",
                    root.display()
                );
            }
        }
    }

    fn emit_recorded_errors(&self, app: &AppHandle) {
        let errors = self
            .tracks
            .lock()
            .unwrap_or_else(|value| value.into_inner())
            .iter()
            .filter_map(|(root, track)| {
                track
                    .error
                    .as_ref()
                    .map(|message| (root.clone(), message.clone()))
            })
            .collect::<Vec<_>>();
        for (root, message) in errors {
            let _ = app.emit(
                SYNC_ERROR_EVENT,
                serde_json::json!({
                    "root": root.to_string_lossy(),
                    "message": message,
                }),
            );
        }
    }
}

fn elapsed(value: Option<SystemTime>, now: SystemTime) -> u64 {
    value
        .and_then(|value| now.duration_since(value).ok())
        .map(|value| value.as_secs())
        .unwrap_or(u64::MAX)
}

fn due_actions(
    track: &Track,
    has_changes: bool,
    unpublished: bool,
    now: SystemTime,
) -> (bool, bool) {
    let idle = elapsed(track.last_change, now) >= IDLE_BATCH_SECONDS;
    let old = elapsed(track.first_change, now) >= MAX_BATCH_SECONDS;
    let sync_due = if has_changes {
        idle || old
    } else {
        unpublished
    };
    let fetch_due = elapsed(track.last_fetch, now) >= FETCH_SECONDS;
    (sync_due, fetch_due)
}

fn activation_requires_publish(has_changes: bool, unpublished: bool) -> bool {
    !has_changes && unpublished
}

fn canonical_or_original(path: PathBuf) -> PathBuf {
    fs::canonicalize(&path).unwrap_or(path)
}

fn unmanaged_status(root: PathBuf, state: &'static str) -> ManagedRepositoryStatus {
    ManagedRepositoryStatus {
        managed: false,
        mode: "none",
        branch: None,
        root: root.to_string_lossy().into_owned(),
        remote_url: None,
        state,
        pending_changes: 0,
        unpublished: false,
        excluded: Vec::new(),
        last_synced_at: None,
        error: None,
    }
}

pub fn team_root() -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join(TEAM_DIRECTORY))
}

#[derive(Debug, Deserialize)]
struct TeamManifest {
    version: u64,
    name: String,
}

fn validate_team_repository(root: &Path, require_github: bool) -> Result<(), String> {
    if !root.join(".git").is_dir() {
        return Err("The Team location has no .git folder.".into());
    }
    let repo = Repository::open(root)
        .map_err(|_| "The Team location is not a Git repository.".to_string())?;
    let raw = fs::read_to_string(root.join(TEAM_MANIFEST))
        .map_err(|_| "The Team repository has no valid mimir-team.toml file.".to_string())?;
    let manifest = toml::from_str::<TeamManifest>(&raw)
        .map_err(|_| "The Team repository has an invalid mimir-team.toml file.".to_string())?;
    if manifest.version != 1 || manifest.name.trim().is_empty() {
        return Err("mimir-team.toml must contain version = 1 and a Team name.".into());
    }
    if !root.join("graph").is_dir() || !root.join("resources").is_dir() {
        return Err("The Team repository must contain graph and resources folders.".into());
    }
    let origin =
        remote_url(&repo).ok_or_else(|| "The Team repository has no origin remote.".to_string())?;
    if require_github {
        validate_github_remote_url(&origin)?;
    }
    Ok(())
}

pub(crate) fn is_valid_team_repository(root: &Path) -> bool {
    validate_team_repository(root, true).is_ok()
}

pub fn team_scope_root() -> Result<Option<PathBuf>, String> {
    Ok(team_scope_root_at(&team_root()?))
}

fn team_scope_root_at(root: &Path) -> Option<PathBuf> {
    is_valid_team_repository(root).then(|| root.to_path_buf())
}

#[tauri::command]
pub fn team_resource_import(
    runtime: tauri::State<'_, ManagedGitRuntime>,
    source: String,
) -> Result<String, String> {
    let root = team_root()?;
    runtime.with_repository_lock(&root, || import_team_resource_at(&root, &source))
}

#[tauri::command]
pub fn team_resource_list() -> Result<Vec<TeamResourceFile>, String> {
    list_team_resources_at(&team_root()?)
}

pub(crate) fn import_team_resource(source: &str) -> Result<String, String> {
    import_team_resource_at(&team_root()?, source)
}

fn import_team_resource_at(root: &Path, source: &str) -> Result<String, String> {
    let source = fs::canonicalize(source)
        .map_err(|error| format!("Could not open the selected resource: {error}"))?;
    if !source.is_file() {
        return Err("Select one file to add as a Team resource.".into());
    }
    let size = source.metadata().map_err(|error| error.to_string())?.len();
    if size > TEAM_RESOURCE_MAX_BYTES {
        return Err("Team resources must be 100 MB or smaller for GitHub sync.".into());
    }
    if !is_valid_team_repository(root) {
        return Err("Set up Team before adding a shared resource.".into());
    }
    let file_name = source
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "The selected file name is invalid.".to_string())?;
    let resources = root.join("resources");
    fs::create_dir_all(&resources).map_err(|error| error.to_string())?;
    let destination = available_resource_path(&resources, file_name);
    let bytes = fs::read(&source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))?;
    persistence::write_bytes_atomic(&destination, &bytes)
        .map_err(|error| format!("Could not add the Team resource: {error}"))?;
    Ok(format!(
        "resources/{}",
        destination.file_name().unwrap().to_string_lossy()
    ))
}

fn list_team_resources_at(root: &Path) -> Result<Vec<TeamResourceFile>, String> {
    if !is_valid_team_repository(root) {
        return Err("Set up Team before viewing shared resources.".into());
    }
    let resources = root.join("resources");
    let mut directories = vec![resources.clone()];
    let mut files = Vec::new();
    while let Some(directory) = directories.pop() {
        let entries = fs::read_dir(&directory)
            .map_err(|error| format!("Could not read Team resources: {error}"))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("Could not read Team resources: {error}"))?;
            let file_type = entry
                .file_type()
                .map_err(|error| format!("Could not inspect a Team resource: {error}"))?;
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                directories.push(path);
                continue;
            }
            if !file_type.is_file() || entry.file_name() == ".gitkeep" {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|_| "A Team resource is outside the Team repository.".to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            files.push(TeamResourceFile {
                path: relative,
                size: entry
                    .metadata()
                    .map_err(|error| format!("Could not inspect a Team resource: {error}"))?
                    .len(),
            });
        }
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

fn available_resource_path(resources: &Path, file_name: &str) -> PathBuf {
    let initial = resources.join(file_name);
    if !initial.exists() {
        return initial;
    }
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("resource");
    let extension = path.extension().and_then(|value| value.to_str());
    for number in 2..10_000 {
        let name = match extension {
            Some(extension) => format!("{stem}-{number}.{extension}"),
            None => format!("{stem}-{number}"),
        };
        let candidate = resources.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    resources.join(format!("resource-{}", uuid::Uuid::new_v4().simple()))
}

#[tauri::command]
pub fn team_repository_status(
    runtime: tauri::State<'_, ManagedGitRuntime>,
) -> Result<ManagedRepositoryStatus, String> {
    let root = team_root()?;
    if is_valid_team_repository(&root) {
        runtime.status(&root, RepositoryKind::Team)
    } else {
        Ok(unmanaged_status(root, "notConfigured"))
    }
}

#[tauri::command]
pub async fn team_repository_setup(
    app: AppHandle,
    runtime: tauri::State<'_, ManagedGitRuntime>,
    remote_url: String,
    team_name: Option<String>,
) -> Result<ManagedRepositoryStatus, String> {
    validate_github_remote_url(remote_url.trim())?;
    let root = team_root()?;
    let lock = runtime.repository_lock(&root);
    let worker_root = root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock.lock().unwrap_or_else(|value| value.into_inner());
        setup_team_repository(&worker_root, remote_url.trim(), team_name.as_deref(), true)
    })
    .await
    .map_err(|error| format!("Team setup task failed: {error}"))??;
    let _ = app.emit("mimir://identity-changed", ());
    runtime.status(&root, RepositoryKind::Team)
}

#[tauri::command]
pub async fn team_repository_move(
    runtime: tauri::State<'_, ManagedGitRuntime>,
    remote_url: String,
) -> Result<ManagedRepositoryStatus, String> {
    validate_github_remote_url(remote_url.trim())?;
    let root = team_root()?;
    let lock = runtime.repository_lock(&root);
    let worker_root = root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock.lock().unwrap_or_else(|value| value.into_inner());
        move_team_repository(&worker_root, remote_url.trim(), true)
    })
    .await
    .map_err(|error| format!("Team move task failed: {error}"))??;
    runtime.status(&root, RepositoryKind::Team)
}

#[tauri::command]
pub async fn team_repository_sync(
    app: AppHandle,
    runtime: tauri::State<'_, ManagedGitRuntime>,
) -> Result<ManagedRepositoryStatus, String> {
    let root = team_root()?;
    validate_team_repository(&root, true)?;
    runtime.register(root.clone(), RepositoryKind::Team);
    let lock = runtime.repository_lock(&root);
    let worker_root = root.clone();
    let sync_result = tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock.lock().unwrap_or_else(|value| value.into_inner());
        sync_repository(&worker_root, RepositoryKind::Team)
    })
    .await
    .map_err(|error| format!("Team sync task failed: {error}"))?;
    runtime.record_result(
        Some(&app),
        &root,
        RepositoryKind::Team,
        SystemTime::now(),
        sync_result.clone(),
        sync_result.is_ok(),
    );
    sync_result?;
    runtime.status(&root, RepositoryKind::Team)
}

#[tauri::command]
pub fn project_repository_origin(workspace: String) -> Option<String> {
    let repo = Repository::open(workspace).ok()?;
    remote_url(&repo)
}

const PROJECT_GIT_CHANGED: &str = "mimir://project-git-changed";

async fn project_worker<T: Send + 'static>(
    app: AppHandle,
    workspace: PathBuf,
    operation: impl FnOnce(&ManagedGitRuntime, &Path) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<ManagedGitRuntime>();
        let root = canonical_or_original(workspace);
        runtime.with_repository_lock(&root, || operation(&runtime, &root))
    })
    .await
    .map_err(|e| format!("The Git operation failed: {e}"))?
}

#[tauri::command]
pub async fn project_repository_publish(
    app: AppHandle,
    workspace: String,
    repository: String,
    expected_project_id: Option<String>,
) -> Result<String, String> {
    let events = app.clone();
    project_worker(app, workspace.into(), move |runtime, root| {
        if let Some(id) = &expected_project_id {
            if creation_id(root).as_ref() != Some(id) {
                return Err("The project folder changed. Select its original folder.".into());
            }
        }
        let url = publish_private_project(root, &repository)?;
        runtime.register(root.to_owned(), RepositoryKind::Project);
        let _ = events.emit(PROJECT_GIT_CHANGED, root);
        Ok(url)
    })
    .await
}

fn validate_repository_name(repository: &str) -> Result<(), String> {
    let parts: Vec<_> = repository.split('/').collect();
    if parts.len() != 2
        || parts[0].len() > 39
        || parts[1].len() > 100
        || repository.to_ascii_lowercase().ends_with(".git")
        || parts.iter().any(|part| {
            part.is_empty()
                || !part.as_bytes()[0].is_ascii_alphanumeric()
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
    {
        return Err("Enter the GitHub owner and repository name.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn project_repository_check(repository: String) -> Result<(), String> {
    validate_repository_name(&repository)?;
    tauri::async_runtime::spawn_blocking(move || {
        let output = github_command()?
            .args([
                "api",
                "--hostname",
                "github.com",
                "--silent",
                &format!("repos/{repository}"),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            return Err(format!(
                "{repository} already exists. Choose another repository name."
            ));
        }
        // GitHub also returns 404 for inaccessible private repositories. Creation is authoritative.
        if String::from_utf8_lossy(&output.stderr).contains("HTTP 404") {
            return Ok(());
        }
        require_command_success("Could not check the GitHub repository name", &output)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn project_folder_prepare(
    app: AppHandle,
    workspace: PathBuf,
    project_id: String,
) -> Result<(), String> {
    if !workspace.is_absolute() {
        return Err("Choose an absolute path for the new project folder.".into());
    }
    project_worker(app, workspace, move |_, root| {
        prepare_new_folder(root, &project_id)
    })
    .await
}

const CREATION_ID: &str = "mimir.projectCreationId";

fn creation_id(root: &Path) -> Option<String> {
    Repository::open(root)
        .ok()
        .and_then(|repo| local_config(&repo).ok()?.get_string(CREATION_ID).ok())
}

fn prepare_new_folder(root: &Path, project_id: &str) -> Result<(), String> {
    if !root.is_absolute()
        || uuid::Uuid::parse_str(project_id.strip_prefix("project-").unwrap_or("")).is_err()
    {
        return Err("Choose an absolute path for the new project folder.".into());
    }
    let repo = match fs::create_dir(root) {
        Ok(()) => {
            let repo = Repository::init(root).map_err(|e| e.to_string())?;
            local_config(&repo)?
                .set_str(CREATION_ID, project_id)
                .map_err(|e| e.to_string())?;
            repo
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if creation_id(root).as_deref() != Some(project_id) {
                return Err("This folder already exists. Choose a new folder.".into());
            }
            Repository::open(root).map_err(|e| e.to_string())?
        }
        Err(e) => return Err(format!("Could not create {}: {e}", root.display())),
    };
    ensure_project_ignore(root)?;
    if local_config(&repo)?.get_entry(PROJECT_GIT_MODE).is_err() {
        write_project_mode(&repo, ProjectGitMode::Local)?;
    }
    Ok(())
}

fn publish_private_project(root: &Path, repository: &str) -> Result<String, String> {
    publish_private_project_with(root, repository, create_private_repository)
}

fn publish_private_project_with(
    root: &Path,
    repository: &str,
    create: impl FnOnce(&Path, &str) -> Result<(), String>,
) -> Result<String, String> {
    validate_repository_name(repository)?;
    let url = format!("https://github.com/{repository}");
    if !root.is_absolute() || !root.is_dir() {
        return Err("The local folder is unavailable.".into());
    }
    if let Ok(repo) = Repository::open(root) {
        let created = local_config(&repo)?.get_string("mimir.createdGithub").ok();
        if let Ok(origin) = repo.find_remote("origin") {
            if created.as_deref() == Some(&url) && origin.url().ok() == Some(url.as_str()) {
                write_project_mode(&repo, ProjectGitMode::Github)?;
                return Ok(url);
            }
            return Err("This folder already has an origin. Link its existing repository.".into());
        };
    }
    // Complete local preparation before creating anything on GitHub.
    let repo = if root.join(".git").exists() {
        Repository::open(root)
    } else {
        Repository::init(root)
    }
    .map_err(|e| e.to_string())?;
    ensure_project_ignore(root)?;
    let mut config = local_config(&repo)?;
    if config.get_string("mimir.createdGithub").ok().as_deref() != Some(&url) {
        create(root, repository)?;
        config
            .set_str("mimir.createdGithub", &url)
            .map_err(|e| format!("Created {url}. Connect this repository in Settings: {e}"))?;
    }
    repo.remote("origin", &url).map(|_| ()).map_err(|e| {
        format!("Created {url}. Connect this repository in Settings to finish: {e}")
    })?;
    write_project_mode(&repo, ProjectGitMode::Github)?;
    Ok(url)
}

fn create_private_repository(root: &Path, repository: &str) -> Result<(), String> {
    let output = github_command()?
        .args(["repo", "create", repository, "--private"])
        .env("GH_HOST", "github.com")
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
    require_command_success("GitHub could not create the private repository", &output)
}

#[tauri::command]
pub async fn project_repository_clone(
    remote_url: String,
    destination: PathBuf,
) -> Result<(), String> {
    validate_github_remote_url(&remote_url)?;
    if !destination.is_absolute() {
        return Err("Choose an absolute path for the new folder.".into());
    }
    tauri::async_runtime::spawn_blocking(move || clone_new_project(&remote_url, &destination))
        .await
        .map_err(|error| format!("Project download failed: {error}"))?
}

fn clone_new_project(remote_url: &str, destination: &Path) -> Result<(), String> {
    // Reserve the name before Git starts. Never clone into an existing folder.
    fs::create_dir(destination)
        .map_err(|e| format!("Choose a new folder for the download: {e}"))?;
    if let Err(error) = clone_repository_native(remote_url, destination) {
        let _ = fs::remove_dir(destination);
        return Err(error);
    }
    Repository::open(destination)
        .and_then(|repo| repo.config()?.set_bool(PROJECT_AUTOMATIC_SYNC, false))
        .map_err(|e| format!("Downloaded the repository but could not configure local Git: {e}"))
}

#[tauri::command]
pub async fn managed_project_status(
    app: AppHandle,
    workspace: String,
    first_open: Option<bool>,
) -> Result<ManagedRepositoryStatus, String> {
    project_worker(app, workspace.into(), move |runtime, root| {
        let Ok(repo) = Repository::open(root) else {
            runtime.unregister(root);
            return Ok(unmanaged_status(root.to_owned(), "notRepository"));
        };
        if let Some(first) = first_open {
            migrate_project_mode(&repo, first)?;
        }
        project_status(runtime, root, &repo)
    })
    .await
}

fn migrate_project_mode(repo: &Repository, first: bool) -> Result<(), String> {
    let config = local_config(repo)?;
    if config.get_entry(PROJECT_GIT_MODE).is_ok() {
        return Ok(());
    }
    let previous = config
        .get_bool(PROJECT_AUTOMATIC_SYNC)
        .ok()
        .unwrap_or(!first);
    let mode = if previous && github_origin(repo).is_some() {
        ProjectGitMode::Github
    } else {
        ProjectGitMode::Manual
    };
    write_project_mode(repo, mode)
}

fn local_config(repo: &Repository) -> Result<git2::Config, String> {
    repo.config()
        .and_then(|config| config.open_level(git2::ConfigLevel::Local))
        .map_err(|e| e.to_string())
}

fn branch_label(repo: &Repository) -> Option<String> {
    current_branch(repo).ok().or_else(|| {
        repo.find_reference("HEAD")
            .ok()?
            .symbolic_target()
            .ok()??
            .strip_prefix("refs/heads/")
            .map(str::to_owned)
    })
}

fn github_origin(repo: &Repository) -> Option<String> {
    let origin = repo.find_remote("origin").ok()?;
    let url = origin.url().ok()?;
    validate_github_remote_url(url).ok()?;
    // A separate push destination needs a manual workflow.
    if origin.pushurl().ok()?.is_some_and(|push| push != url) {
        return None;
    }
    Some(url.into())
}

fn project_mode(repo: &Repository) -> ProjectGitMode {
    let Ok(config) = local_config(repo) else {
        return ProjectGitMode::Manual;
    };
    match config.get_string(PROJECT_GIT_MODE).as_deref() {
        Ok("local") => ProjectGitMode::Local,
        Ok(saved)
            if github_origin(repo)
                .as_deref()
                .is_some_and(|url| saved.strip_prefix("github:") == Some(url)) =>
        {
            ProjectGitMode::Github
        }
        Err(_)
            if config.get_bool(PROJECT_AUTOMATIC_SYNC).ok() == Some(true)
                && github_origin(repo).is_some() =>
        {
            ProjectGitMode::Github
        }
        _ => ProjectGitMode::Manual,
    }
}

fn automatic_project_remote(repo: &Repository) -> Option<String> {
    (project_mode(repo) == ProjectGitMode::Github)
        .then(|| github_origin(repo))
        .flatten()
}

fn active_kind_matches(repo: &Repository, kind: RepositoryKind) -> bool {
    match kind {
        RepositoryKind::Team => true,
        RepositoryKind::Project => project_mode(repo) == ProjectGitMode::Github,
        RepositoryKind::LocalProject => project_mode(repo) == ProjectGitMode::Local,
    }
}

fn write_project_mode(repo: &Repository, mode: ProjectGitMode) -> Result<(), String> {
    let setting = if mode == ProjectGitMode::Github {
        let origin = github_origin(repo).ok_or_else(|| {
            "Connect a GitHub origin with a matching push destination first.".to_string()
        })?;
        format!("github:{origin}")
    } else {
        mode.as_str().to_string()
    };
    local_config(repo)?
        .set_str(PROJECT_GIT_MODE, &setting)
        .map_err(|e| e.to_string())
}

fn project_status(
    runtime: &ManagedGitRuntime,
    root: &Path,
    repo: &Repository,
) -> Result<ManagedRepositoryStatus, String> {
    if team_root().is_ok_and(|team| canonical_or_original(team) == root)
        && is_valid_team_repository(root)
    {
        return runtime.status(root, RepositoryKind::Team);
    }
    match project_mode(repo) {
        ProjectGitMode::Manual => {
            runtime.unregister(root);
            Ok(ManagedRepositoryStatus {
                mode: "manual",
                branch: branch_label(repo),
                remote_url: remote_url(repo),
                ..unmanaged_status(root.to_owned(), "manual")
            })
        }
        ProjectGitMode::Local => runtime.status(root, RepositoryKind::LocalProject),
        ProjectGitMode::Github => runtime.status(root, RepositoryKind::Project),
    }
}

#[tauri::command]
pub async fn managed_project_set_mode(
    app: AppHandle,
    workspace: String,
    mode: ProjectGitMode,
    initialize: Option<bool>,
    expected_origin: Option<String>,
) -> Result<ManagedRepositoryStatus, String> {
    let events = app.clone();
    project_worker(app, workspace.into(), move |runtime, root| {
        if team_root().is_ok_and(|team| canonical_or_original(team) == root) {
            return Err("Manage the Team graph repository in Settings.".into());
        }
        let repo = match Repository::open(root) {
            Ok(repo) => repo,
            Err(_)
                if initialize == Some(true)
                    && root.is_absolute()
                    && root.is_dir()
                    && !root.join(".git").exists()
                    && mode != ProjectGitMode::Github =>
            {
                ensure_project_ignore(root)?;
                Repository::init(root).map_err(|e| format!("Could not initialize Git: {e}"))?
            }
            Err(_) => return Err("This folder does not contain a Git repository.".into()),
        };
        if let Some(expected) = expected_origin.as_deref() {
            if github_origin(&repo).as_deref() != Some(expected) {
                return Err(
                    "The repository origin changed. Open the folder to review its Git settings."
                        .into(),
                );
            }
        }
        write_project_mode(&repo, mode)?;
        let status = project_status(runtime, root, &repo)?;
        let _ = events.emit(PROJECT_GIT_CHANGED, root);
        Ok(status)
    })
    .await
}

#[tauri::command]
pub async fn managed_project_set_enabled(
    app: AppHandle,
    workspace: String,
    enabled: bool,
    initialize: Option<bool>,
) -> Result<ManagedRepositoryStatus, String> {
    managed_project_set_mode(
        app,
        workspace,
        if enabled {
            ProjectGitMode::Github
        } else {
            ProjectGitMode::Manual
        },
        initialize,
        None,
    )
    .await
}

fn ensure_project_ignore(root: &Path) -> Result<(), String> {
    let path = root.join(".gitignore");
    if path.exists() {
        return Ok(());
    }
    persistence::write_bytes_atomic(
        path,
        b".DS_Store\nThumbs.db\n.env\n.env.*\n!.env.example\nnode_modules/\n",
    )
    .map_err(|error| format!("Could not create the Project ignore file: {error}"))
}

#[tauri::command]
pub async fn managed_project_set_remote(
    app: AppHandle,
    workspace: String,
    remote_url: String,
) -> Result<ManagedRepositoryStatus, String> {
    let events = app.clone();
    project_worker(app, workspace.into(), move |runtime, root| {
        set_project_remote(root, remote_url.trim(), true)?;
        let repo = Repository::open(root).map_err(|e| e.to_string())?;
        let _ = events.emit(PROJECT_GIT_CHANGED, root);
        project_status(runtime, root, &repo)
    })
    .await
}

fn set_project_remote(root: &Path, remote_url: &str, require_github: bool) -> Result<(), String> {
    if require_github {
        validate_github_remote_url(remote_url)?;
    }
    let repo = Repository::open(root)
        .map_err(|_| "This Project folder is not a Git repository.".to_string())?;
    match repo.find_remote("origin") {
        Ok(remote) if remote.url().ok() == Some(remote_url) => return Ok(()),
        Ok(_) => return Err("This Project already has a different origin remote.".into()),
        Err(_) => {}
    }
    require_empty_remote(remote_url)?;
    repo.remote("origin", remote_url)
        .map(|_| ())
        .map_err(|error| format!("Could not connect the Project repository: {error}"))
}

fn validate_github_remote_url(remote_url: &str) -> Result<(), String> {
    if let Some(path) = remote_url.strip_prefix("git@github.com:") {
        return validate_github_remote_path(path);
    }
    let parsed = url::Url::parse(remote_url)
        .map_err(|_| "The GitHub repository URL is invalid.".to_string())?;
    let segments = parsed
        .path_segments()
        .map(|segments| {
            segments
                .filter(|segment| !segment.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let valid_path = segments.len() == 2 && !segments[1].trim_end_matches(".git").is_empty();
    let valid_scheme =
        parsed.scheme() == "https" || (parsed.scheme() == "ssh" && parsed.username() == "git");
    if !valid_scheme
        || parsed.host_str() != Some("github.com")
        || (parsed.scheme() == "https" && !parsed.username().is_empty())
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !valid_path
    {
        return Err("Automatic sync supports GitHub repositories only.".into());
    }
    Ok(())
}

fn validate_github_remote_path(path: &str) -> Result<(), String> {
    let path = path.trim_end_matches('/');
    let segments = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    if segments.len() == 2
        && !segments[0].is_empty()
        && !segments[1].trim_end_matches(".git").is_empty()
        && !path.contains(['?', '#'])
    {
        Ok(())
    } else {
        Err("The GitHub repository URL is invalid.".into())
    }
}

#[tauri::command]
pub async fn managed_project_sync(
    app: AppHandle,
    runtime: tauri::State<'_, ManagedGitRuntime>,
    workspace: String,
) -> Result<ManagedRepositoryStatus, String> {
    let root = canonical_or_original(PathBuf::from(workspace));
    let lock = runtime.repository_lock(&root);
    let worker_root = root.clone();
    let sync_result = tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock.lock().unwrap_or_else(|value| value.into_inner());
        let repo = Repository::open(&worker_root).map_err(|e| e.to_string())?;
        if automatic_project_remote(&repo).is_none() {
            return Err("Turn on automatic GitHub sync for this folder first.".into());
        }
        sync_repository(&worker_root, RepositoryKind::Project)
    })
    .await
    .map_err(|error| format!("Project sync task failed: {error}"))?;
    runtime.record_result(
        Some(&app),
        &root,
        RepositoryKind::Project,
        SystemTime::now(),
        sync_result.clone(),
        sync_result.is_ok(),
    );
    sync_result?;
    managed_project_status(app, root.to_string_lossy().into_owned(), None).await
}

#[tauri::command]
pub async fn managed_repositories_sync(
    app: AppHandle,
    runtime: tauri::State<'_, ManagedGitRuntime>,
) -> Result<(), String> {
    // Focus/reconnect requests do not block the renderer. The ordinary error
    // event remains the only UI surface when user action is necessary.
    let roots = runtime
        .tracks
        .lock()
        .unwrap_or_else(|value| value.into_inner())
        .iter()
        .map(|(path, track)| (path.clone(), track.kind))
        .collect::<Vec<_>>();
    if runtime.tick_running.swap(true, Ordering::SeqCst) {
        // A startup tick can report an error just before the renderer installs
        // its listener. Repeat only that in-flight result; an idle runtime
        // retries first so a recovered connection never shows a stale error.
        runtime.emit_recorded_errors(&app);
        return Ok(());
    }
    let guard = TickGuard(Arc::clone(&runtime.tick_running));
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let runtime = app.state::<ManagedGitRuntime>();
        for (root, kind) in roots {
            runtime.sync_on_activation(&app, &root, kind);
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn github_connection_status() -> Result<GithubConnectionStatus, String> {
    tauri::async_runtime::spawn_blocking(github_cli_status)
        .await
        .map_err(|error| format!("GitHub status task failed: {error}"))
}

static GITHUB_LOGIN_CHANGE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tauri::command]
pub async fn github_connect() -> Result<GithubConnectionStatus, String> {
    let _guard = GITHUB_LOGIN_CHANGE
        .try_lock()
        .map_err(|_| "A GitHub login change is in progress.".to_string())?;
    connect_github_cli().await
}

#[tauri::command]
pub async fn github_disconnect() -> Result<GithubConnectionStatus, String> {
    let _guard = GITHUB_LOGIN_CHANGE
        .try_lock()
        .map_err(|_| "A GitHub login change is in progress.".to_string())?;
    tauri::async_runtime::spawn_blocking(disconnect_github_cli)
        .await
        .map_err(|error| format!("GitHub sign-out task failed: {error}"))?
}

fn github_command() -> Result<Command, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let directory = executable.parent().ok_or("Could not locate Mimir.")?;
    let filename = if cfg!(windows) {
        "mimir-gh.exe"
    } else {
        "mimir-gh"
    };
    let path = directory.join(filename);
    #[cfg(test)]
    let path = if directory.ends_with("deps") {
        directory.parent().unwrap().join(filename)
    } else {
        path
    };
    if path.is_file() {
        let mut command = Command::new(path);
        command
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1");
        // Even querying Apple's git shim can show the Xcode installer on a new Mac.
        // gh accesses Keychain by absolute path. Mimir handles the clipboard below.
        #[cfg(target_os = "macos")]
        command.env("PATH", "/var/empty");
        Ok(command)
    } else {
        Err(
            "The GitHub helper is missing from this copy of Mimir. Reinstall Mimir to sign in."
                .into(),
        )
    }
}

fn github_cli_status() -> GithubConnectionStatus {
    let Ok(mut gh) = github_command() else {
        return GithubConnectionStatus {
            connected: false,
            git_available: true,
            cli_available: false,
            login: None,
        };
    };
    let output = gh
        .args([
            "auth",
            "status",
            "--active",
            "--hostname",
            "github.com",
            "--json",
            "hosts",
        ])
        .output();
    let login = output
        .ok()
        .and_then(|output| github_login_from_status(&output.stdout));
    GithubConnectionStatus {
        connected: login.is_some(),
        git_available: true,
        cli_available: true,
        login,
    }
}

fn github_login_from_status(bytes: &[u8]) -> Option<String> {
    let value = serde_json::from_slice::<Value>(bytes).ok()?;
    value
        .get("hosts")?
        .get("github.com")?
        .as_array()?
        .iter()
        .find(|account| {
            account.get("active").and_then(Value::as_bool) == Some(true)
                && account.get("state").and_then(Value::as_str) == Some("success")
        })?
        .get("login")?
        .as_str()
        .map(str::to_string)
}

async fn connect_github_cli() -> Result<GithubConnectionStatus, String> {
    if !github_connection_status().await?.connected {
        let mut command = tokio::process::Command::from(github_command()?);
        command.args([
            "auth",
            "login",
            "--hostname",
            "github.com",
            "--git-protocol",
            "https",
            "--web",
            "--scopes",
            "repo",
        ]);
        #[cfg(not(target_os = "macos"))]
        command.arg("--clipboard");
        run_github_login(command).await?;
    }

    let status = github_connection_status().await?;
    if status.connected {
        Ok(status)
    } else {
        Err("GitHub sign-in did not complete. Try again.".into())
    }
}

const GITHUB_DEVICE_URL: &str = "https://github.com/login/device";

async fn run_github_login(command: tokio::process::Command) -> Result<(), String> {
    run_github_login_with(command, |_code| {
        #[cfg(target_os = "macos")]
        {
            use std::io::Write;
            let code = _code.ok_or("GitHub did not supply a sign-in code.")?;
            let mut clipboard = Command::new("/usr/bin/pbcopy")
                .stdin(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| format!("Could not open the clipboard: {e}"))?;
            let mut input = clipboard
                .stdin
                .take()
                .ok_or("Could not open the clipboard.")?;
            let written = input.write_all(code.as_bytes());
            drop(input);
            let status = clipboard.wait().map_err(|e| e.to_string())?;
            if written.is_err() || !status.success() {
                return Err("Could not copy the GitHub sign-in code.".into());
            }
        }
        tauri_plugin_opener::open_url(GITHUB_DEVICE_URL, None::<&str>)
            .map_err(|error| format!("Could not open GitHub sign-in in your browser: {error}"))
    })
    .await
}

async fn run_github_login_with(
    mut command: tokio::process::Command,
    open_browser: impl FnOnce(Option<&str>) -> Result<(), String>,
) -> Result<(), String> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut child = command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .spawn()
        .map_err(|error| format!("Could not start GitHub sign-in: {error}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Could not read the GitHub sign-in prompt.")?;
    let mut lines = BufReader::new(stderr).lines();
    let mut open_browser = Some(open_browser);
    let mut clipboard_failed = false;
    let mut device_code = None;
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        // gh prints the URL instead of opening a browser when it has no terminal.
        // Its output can also contain the device code. Keep that out of logs and errors.
        if let Some((_, code)) = line.split_once("First copy your one-time code: ") {
            let code = code.trim();
            if code.len() <= 32
                && !code.is_empty()
                && code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            {
                device_code = Some(code.to_owned());
            }
        }
        if line.contains("Failed to copy one-time code to clipboard") {
            clipboard_failed = true;
        }
        if let Some(url) = line.strip_prefix("Open this URL to continue in your web browser: ") {
            if clipboard_failed {
                return Err(
                    "Could not copy the GitHub code. Check clipboard access and sign in again."
                        .into(),
                );
            }
            if url.trim() != GITHUB_DEVICE_URL {
                return Err("GitHub returned an unexpected sign-in address.".into());
            }
            if let Some(open) = open_browser.take() {
                open(device_code.as_deref())?;
            }
        }
    }
    if child.wait().await.map_err(|e| e.to_string())?.success() {
        Ok(())
    } else {
        Err("GitHub sign-in did not finish. Check your connection and try again.".into())
    }
}

fn disconnect_github_cli() -> Result<GithubConnectionStatus, String> {
    let mut gh = github_command()?;
    let status = github_cli_status();
    let Some(login) = status.login else {
        return Ok(status);
    };
    let output = gh
        .args([
            "auth",
            "logout",
            "--hostname",
            "github.com",
            "--user",
            &login,
        ])
        .output()
        .map_err(|error| format!("Could not sign out of GitHub CLI: {error}"))?;
    require_command_success("GitHub CLI sign-out failed", &output)?;
    Ok(github_cli_status())
}

fn require_command_success(prefix: &str, output: &Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Unknown command error");
    Err(format!("{prefix}: {detail}"))
}

fn setup_team_repository(
    root: &Path,
    remote_url: &str,
    team_name: Option<&str>,
    require_github: bool,
) -> Result<(), String> {
    let remote_url = remote_url.trim();
    if require_github {
        validate_github_remote_url(remote_url)?;
    }
    if root.exists() {
        validate_team_repository(root, require_github).map_err(|error| {
            format!(
                "The Team location already exists but is not a valid Team repository. Move it away, then try again. {error}"
            )
        })?;
        let repo = Repository::open(root).map_err(|error| error.to_string())?;
        ensure_origin(&repo, remote_url)?;
        sync_repository(root, RepositoryKind::Team)?;
        return Ok(());
    }

    let parent = root
        .parent()
        .ok_or_else(|| "The managed Team location has no parent folder.".to_string())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = parent.join(format!(
        ".{TEAM_DIRECTORY}.setup-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let setup = (|| {
        clone_repository_native(remote_url, &temporary)?;
        let repo = Repository::open(&temporary)
            .map_err(|error| format!("Could not open the Team repository: {error}"))?;
        let empty = repo.head().is_err();
        drop(repo);
        if empty {
            ensure_team_layout(&temporary, team_name)?;
        } else {
            validate_team_repository(&temporary, require_github)?;
        }
        sync_repository(&temporary, RepositoryKind::Team)?;
        validate_team_repository(&temporary, require_github)?;
        fs::rename(&temporary, root)
            .map_err(|error| format!("Could not install managed Team storage: {error}"))?;
        Ok(())
    })();
    if setup.is_err() {
        let _ = fs::remove_dir_all(&temporary);
    }
    setup
}

fn move_team_repository(
    root: &Path,
    new_remote_url: &str,
    require_github: bool,
) -> Result<(), String> {
    validate_team_repository(root, require_github)?;
    if require_github {
        validate_github_remote_url(new_remote_url)?;
    }
    let repo = Repository::open(root)
        .map_err(|error| format!("Could not open the Team repository: {error}"))?;
    let previous_remote =
        remote_url(&repo).ok_or_else(|| "The Team repository has no origin remote.".to_string())?;
    if previous_remote == new_remote_url {
        return Ok(());
    }

    require_empty_remote(new_remote_url)
        .map_err(|error| format!("Could not use the new Team repository: {error}"))?;

    // Publish the final local state to the old repository before changing the
    // destination. The old repository remains a complete, remote backup.
    sync_repository(root, RepositoryKind::Team)?;
    let branch = current_branch(&repo)?;
    repo.remote_set_url("origin", new_remote_url)
        .map_err(|error| format!("Could not change the Team repository: {error}"))?;
    if let Err(error) = push_branch(&repo, &branch) {
        repo.remote_set_url("origin", &previous_remote)
            .map_err(|restore| {
                format!("{error}. Could not restore the previous origin: {restore}")
            })?;
        return Err(error);
    }
    repo.find_branch(&branch, git2::BranchType::Local)
        .and_then(|mut local| local.set_upstream(Some(&format!("origin/{branch}"))))
        .map_err(|error| format!("The Team was copied. Could not set the upstream branch: {error}"))
}

fn require_empty_remote(remote_url: &str) -> Result<(), String> {
    let url = transport_url(remote_url);
    let mut remote = git2::Remote::create_detached(url).map_err(|e| e.to_string())?;
    let connection = remote
        .connect_auth(
            git2::Direction::Fetch,
            Some(transport_callbacks()),
            Some(proxy_options()),
        )
        .map_err(|e| format!("Could not inspect the repository: {e}"))?;
    if connection.list().map_err(|e| e.to_string())?.is_empty() {
        Ok(())
    } else {
        Err("The repository is not empty.".into())
    }
}

fn ensure_origin(repo: &Repository, remote_url: &str) -> Result<(), String> {
    match repo.find_remote("origin") {
        Ok(remote) if remote.url().ok() == Some(remote_url) => Ok(()),
        Ok(_) => Err("The managed Team repository already has a different origin.".into()),
        Err(_) => repo
            .remote("origin", remote_url)
            .map(|_| ())
            .map_err(|error| format!("Could not connect the Team repository: {error}")),
    }
}

fn ensure_team_layout(root: &Path, team_name: Option<&str>) -> Result<(), String> {
    fs::create_dir_all(root.join("graph"))
        .and_then(|_| fs::create_dir_all(root.join("resources")))
        .map_err(|error| format!("Could not create Team folders: {error}"))?;
    let manifest = root.join(TEAM_MANIFEST);
    if !manifest.exists() {
        let name = team_name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("Team");
        let encoded_name = toml::Value::String(name.to_string()).to_string();
        let raw = format!("version = 1\nname = {encoded_name}\n");
        persistence::write_bytes_atomic(&manifest, raw.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    for marker in [root.join("graph/.gitkeep"), root.join("resources/.gitkeep")] {
        if !marker.exists() {
            persistence::write_bytes_atomic(&marker, b"").map_err(|error| error.to_string())?;
        }
    }
    let ignore = root.join(".gitignore");
    if !ignore.exists() {
        persistence::write_bytes_atomic(&ignore, b".DS_Store\nThumbs.db\n")
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[derive(Debug)]
struct ChangeScan {
    eligible: Vec<PathBuf>,
    excluded: Vec<ManagedExcludedFile>,
    signature: String,
}

fn scan_changes(repo: &Repository, kind: RepositoryKind) -> Result<ChangeScan, String> {
    let workdir = repo
        .workdir()
        .ok_or_else(|| "Bare repositories cannot use automatic sync.".to_string())?;
    let statuses = repo
        .statuses(Some(
            StatusOptions::new()
                .include_untracked(true)
                .recurse_untracked_dirs(true),
        ))
        .map_err(|error| format!("Could not inspect managed files: {error}"))?;
    let mut eligible = Vec::new();
    let mut excluded = Vec::new();
    let mut signature_parts = Vec::new();
    let head_tree = repo.head().and_then(|head| head.peel_to_tree()).ok();
    for entry in statuses.iter() {
        let Ok(raw_path) = entry.path() else { continue };
        let path = PathBuf::from(raw_path);
        let absolute = workdir.join(&path);
        let reason = if inside_nested_repository(workdir, &path) {
            Some("nested repository")
        } else if kind == RepositoryKind::Team {
            None
        } else {
            project_exclusion_reason(repo, head_tree.as_ref(), &path, &absolute)?
        };
        if let Some(reason) = reason {
            excluded.push(ManagedExcludedFile {
                path: raw_path.to_string(),
                reason,
            });
            continue;
        }
        eligible.push(path.clone());
        let metadata = fs::symlink_metadata(&absolute).ok();
        let modified = metadata
            .as_ref()
            .and_then(|value| value.modified().ok())
            .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let size = metadata.as_ref().map(|value| value.len()).unwrap_or(0);
        signature_parts.push(format!(
            "{raw_path}:{}:{size}:{modified}",
            entry.status().bits()
        ));
    }
    eligible.sort();
    excluded.sort_by(|left, right| left.path.cmp(&right.path));
    signature_parts.sort();
    Ok(ChangeScan {
        eligible,
        excluded,
        signature: signature_parts.join("|"),
    })
}

fn inside_nested_repository(root: &Path, path: &Path) -> bool {
    path.ancestors()
        .take_while(|ancestor| !ancestor.as_os_str().is_empty())
        .any(|ancestor| root.join(ancestor).join(".git").exists())
}

fn project_exclusion_reason(
    repo: &Repository,
    head_tree: Option<&git2::Tree<'_>>,
    path: &Path,
    absolute: &Path,
) -> Result<Option<&'static str>, String> {
    let entry = head_tree.and_then(|tree| tree.get_path(path).ok());
    if entry
        .as_ref()
        .is_some_and(|entry| entry.filemode() == 0o160000)
    {
        return Ok(Some("nested repository"));
    }
    if absolute.is_file() {
        let metadata = fs::metadata(absolute)
            .map_err(|error| format!("Could not inspect {}: {error}", absolute.display()))?;
        if metadata.len() > PROJECT_MAX_BYTES {
            return Ok(Some("large"));
        }
        return is_binary_file(absolute).map(|binary| binary.then_some("binary"));
    }
    let blob = entry.and_then(|entry| repo.find_blob(entry.id()).ok());
    let Some(blob) = blob else { return Ok(None) };
    if blob.size() as u64 > PROJECT_MAX_BYTES {
        Ok(Some("large"))
    } else if is_binary_bytes(blob.content()) {
        Ok(Some("binary"))
    } else {
        Ok(None)
    }
}

fn is_binary_file(path: &Path) -> Result<bool, String> {
    use std::io::Read;
    const PROBE_BYTES: usize = 8192;
    let file = fs::File::open(path)
        .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?;
    let mut sample = Vec::new();
    file.take(PROBE_BYTES as u64)
        .read_to_end(&mut sample)
        .map_err(|error| error.to_string())?;
    Ok(is_binary_prefix(&sample, sample.len() == PROBE_BYTES))
}

fn is_binary_bytes(bytes: &[u8]) -> bool {
    is_binary_prefix(bytes, false)
}

fn is_binary_prefix(bytes: &[u8], truncated: bool) -> bool {
    if bytes.contains(&0) {
        return true;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => false,
        Err(error) => !(truncated && error.error_len().is_none()),
    }
}

fn commit_pending(root: &Path, kind: RepositoryKind) -> Result<Option<Oid>, String> {
    let repo = Repository::open(root)
        .map_err(|error| format!("Could not open managed repository: {error}"))?;
    if repo.state() != RepositoryState::Clean || repo.head_detached().map_err(|e| e.to_string())? {
        return Err(
            "Finish the Git operation and switch to a branch to resume automatic commits.".into(),
        );
    }
    let local = kind == RepositoryKind::LocalProject;
    let current_unpublished = if local {
        None
    } else {
        current_unpublished_oid(&repo)?
    };
    let scan = scan_changes(&repo, kind)?;
    if scan.eligible.is_empty() {
        return Ok(current_unpublished);
    }
    let mut index = repo.index().map_err(|error| error.to_string())?;
    if let Ok(head_tree) = repo.head().and_then(|head| head.peel_to_tree()) {
        index
            .read_tree(&head_tree)
            .map_err(|error| format!("Could not prepare the managed batch: {error}"))?;
    } else {
        index
            .clear()
            .map_err(|error| format!("Could not prepare the first managed batch: {error}"))?;
    }
    stage_paths(&mut index, repo.workdir().unwrap(), &scan.eligible)?;
    let included = scan
        .eligible
        .iter()
        .map(|path| (path, index.get_path(path, 0)))
        .collect::<Vec<_>>();
    let tree_id = index.write_tree().map_err(|error| error.to_string())?;
    let tree = repo.find_tree(tree_id).map_err(|error| error.to_string())?;
    let signature = repository_signature(&repo)?;
    let existing_unpublished = current_unpublished
        .and_then(|oid| repo.find_commit(oid).ok())
        .filter(|commit| repo.head().ok().and_then(|head| head.target()) == Some(commit.id()));
    let oid = if let Some(previous) = existing_unpublished {
        create_recovery_ref(&repo, previous.id())?;
        let parents = previous.parents().collect::<Vec<_>>();
        let parent_refs = parents.iter().collect::<Vec<_>>();
        rewrite_head_commit(&repo, &signature, SYNC_MESSAGE, &tree, &parent_refs)
    } else {
        let parents = repo
            .head()
            .ok()
            .and_then(|head| head.peel_to_commit().ok())
            .into_iter()
            .collect::<Vec<_>>();
        let parent_refs = parents.iter().collect::<Vec<_>>();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            SYNC_MESSAGE,
            &tree,
            &parent_refs,
        )
    }
    .map_err(|error| format!("Could not save the managed change batch: {error}"))?;
    // Keep independently staged excluded files. Only advance index entries in this batch.
    index.read(true).map_err(|e| e.to_string())?;
    for (path, entry) in included {
        if let Some(entry) = entry {
            index.add(&entry).map_err(|e| e.to_string())?;
        } else if index.get_path(path, 0).is_some() {
            index.remove_path(path).map_err(|e| e.to_string())?;
        }
    }
    index.write().map_err(|e| e.to_string())?;
    if !local {
        mark_unpublished(&repo, oid)?;
    }
    prune_recovery_refs(&repo);
    Ok(Some(oid))
}

fn rewrite_head_commit(
    repo: &Repository,
    signature: &Signature<'_>,
    message: &str,
    tree: &git2::Tree<'_>,
    parents: &[&git2::Commit<'_>],
) -> Result<Oid, git2::Error> {
    let buffer = repo.commit_create_buffer(signature, signature, message, tree, parents)?;
    let oid = repo
        .odb()?
        .write(git2::ObjectType::Commit, buffer.as_ref())?;
    repo.head()?
        .set_target(oid, "Mimir amended unpublished batch")?;
    Ok(oid)
}

fn stage_paths(index: &mut Index, workdir: &Path, paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        let absolute = workdir.join(path);
        match fs::symlink_metadata(&absolute) {
            Ok(metadata) if metadata.is_file() || metadata.file_type().is_symlink() => index
                .add_path(path)
                .map_err(|error| format!("Could not include {}: {error}", path.display()))?,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if index.get_path(path, 0).is_some() {
                    index.remove_path(path).map_err(|error| {
                        format!("Could not include deletion of {}: {error}", path.display())
                    })?;
                }
            }
            Err(error) => return Err(format!("Could not inspect {}: {error}", absolute.display())),
        }
    }
    Ok(())
}

fn repository_signature(repo: &Repository) -> Result<Signature<'static>, String> {
    let config = repo.config().ok();
    let name = config
        .as_ref()
        .and_then(|value| value.get_string("user.name").ok())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "Mimir".into());
    let email = config
        .as_ref()
        .and_then(|value| value.get_string("user.email").ok())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "mimir@localhost".into());
    Signature::now(&name, &email).map_err(|error| error.to_string())
}

fn unpublished_oid(repo: &Repository) -> Option<Oid> {
    repo.config()
        .ok()?
        .get_string(UNPUBLISHED_CONFIG)
        .ok()?
        .parse()
        .ok()
}

fn current_unpublished_oid(repo: &Repository) -> Result<Option<Oid>, String> {
    let Some(oid) = unpublished_oid(repo) else {
        return Ok(None);
    };
    let current = current_branch(repo)?;
    let configured = repo
        .config()
        .ok()
        .and_then(|config| config.get_string(UNPUBLISHED_BRANCH_CONFIG).ok());
    if let Some(branch) = configured {
        if branch != current {
            return Err(format!(
                "The unpublished Mimir batch belongs to branch {branch}. Switch back to {branch} before automatic sync."
            ));
        }
    } else if repo.head().ok().and_then(|head| head.target()) != Some(oid) {
        return Err(
            "The unpublished Mimir batch belongs to another branch. Return to that branch before automatic sync."
                .into(),
        );
    }
    Ok(Some(oid))
}

fn mark_unpublished(repo: &Repository, oid: Oid) -> Result<(), String> {
    let branch = current_branch(repo)?;
    let mut config = repo
        .config()
        .map_err(|error| format!("Could not open the managed Git configuration: {error}"))?;
    config
        .set_str(UNPUBLISHED_BRANCH_CONFIG, &branch)
        .and_then(|_| config.set_str(UNPUBLISHED_CONFIG, &oid.to_string()))
        .map_err(|error| format!("Could not mark the unpublished batch: {error}"))
}

fn clear_unpublished(repo: &Repository) {
    if let Ok(mut config) = repo.config() {
        let _ = config.remove(UNPUBLISHED_CONFIG);
        let _ = config.remove(UNPUBLISHED_BRANCH_CONFIG);
    }
}

fn sync_repository(root: &Path, kind: RepositoryKind) -> Result<(), String> {
    commit_pending(root, kind)?;
    if kind == RepositoryKind::LocalProject {
        return Ok(());
    }
    for attempt in 0..3 {
        fetch_and_integrate(root, kind)?;
        let repo = Repository::open(root).map_err(|error| error.to_string())?;
        match push_unpublished(&repo) {
            Ok(()) => return Ok(()),
            Err(error) if push_race(&error) && attempt < 2 => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn push_race(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("branch changed during sync") || error.contains("non-fast-forward")
}

fn fetch_and_integrate(root: &Path, kind: RepositoryKind) -> Result<(), String> {
    if kind == RepositoryKind::LocalProject {
        return Ok(());
    }
    let repo = Repository::open(root).map_err(|error| error.to_string())?;
    if repo.find_remote("origin").is_err() {
        return Ok(());
    }
    fetch_origin(&repo)?;
    integrate_origin(&repo, kind)
}

fn fetch_origin(repo: &Repository) -> Result<(), String> {
    let mut origin = transport_origin(repo)?;
    let mut options = fetch_options();
    options.prune(git2::FetchPrune::On);
    // A transport URL override creates an anonymous remote. Use the same
    // fetch mapping as the named origin, including single-branch clones.
    let config = repo
        .find_remote("origin")
        .and_then(|origin| origin.fetch_refspecs())
        .map_err(|error| error.to_string())?;
    let refspecs = config
        .iter_bytes()
        .map(std::str::from_utf8)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "The origin has an invalid fetch refspec.")?;
    origin
        .fetch(&refspecs, Some(&mut options), None)
        .map_err(|error| format!("Could not pull managed changes: {error}"))
}

fn integrate_origin(repo: &Repository, kind: RepositoryKind) -> Result<(), String> {
    if repo.state() != RepositoryState::Clean {
        return Err("The managed repository has an unfinished Git operation.".into());
    }
    let current_unpublished = current_unpublished_oid(repo)?;
    let scan = scan_changes(repo, kind)?;
    // A normal text edit is still inside its active batch. Fetching is safe,
    // but integration waits until commit_pending has captured that batch.
    if !scan.eligible.is_empty() {
        return Ok(());
    }
    let excluded_paths = scan
        .excluded
        .iter()
        .map(|entry| PathBuf::from(&entry.path))
        .collect::<BTreeSet<_>>();
    let branch = current_branch(repo)?;
    let remote_ref = format!("refs/remotes/origin/{branch}");
    let local_oid = match repo.head().ok().and_then(|head| head.target()) {
        Some(oid) => oid,
        None => return Ok(()),
    };
    let Ok(remote_reference) = repo.find_reference(&remote_ref) else {
        if current_unpublished.is_none() {
            mark_unpublished(repo, local_oid)?;
        }
        return Ok(());
    };
    let Some(remote_oid) = remote_reference.target() else {
        return Ok(());
    };
    if local_oid == remote_oid {
        return Ok(());
    }
    if repo
        .graph_descendant_of(local_oid, remote_oid)
        .map_err(|error| error.to_string())?
    {
        if current_unpublished.is_none() {
            mark_unpublished(repo, local_oid)?;
        }
        return Ok(());
    }
    if repo
        .graph_descendant_of(remote_oid, local_oid)
        .map_err(|error| error.to_string())?
    {
        let remote_paths = changed_paths(repo, local_oid, remote_oid)?;
        ensure_remote_avoids_excluded(repo, &remote_paths, &excluded_paths)?;
        fast_forward(repo, &branch, remote_oid)?;
        clear_unpublished(repo);
        return Ok(());
    }
    if current_unpublished.is_none() {
        return Err(
            "The managed branch diverged outside Mimir. Open its folder to recover it.".into(),
        );
    }
    let base_oid = repo
        .merge_base(local_oid, remote_oid)
        .map_err(|error| format!("Could not find the managed merge base: {error}"))?;
    let remote_paths = changed_paths(repo, base_oid, remote_oid)?;
    ensure_remote_avoids_excluded(repo, &remote_paths, &excluded_paths)?;
    merge_last_edit_wins(repo, local_oid, remote_oid, base_oid)?;
    Ok(())
}

fn ensure_remote_avoids_excluded(
    repo: &Repository,
    remote_paths: &BTreeSet<PathBuf>,
    excluded_paths: &BTreeSet<PathBuf>,
) -> Result<(), String> {
    let Some(path) = remote_paths.iter().find(|path| {
        repo.workdir()
            .is_some_and(|root| inside_nested_repository(root, path))
            || path
                .ancestors()
                .any(|ancestor| excluded_paths.contains(ancestor))
    }) else {
        return Ok(());
    };
    Err(format!(
        "Automatic sync stopped because {} is excluded locally and also changed on GitHub. Move or discard the local file, then try again.",
        path.display()
    ))
}

fn fast_forward(repo: &Repository, branch: &str, target: Oid) -> Result<(), String> {
    let target_commit = repo
        .find_commit(target)
        .map_err(|error| error.to_string())?;
    let target_tree = target_commit.tree().map_err(|error| error.to_string())?;
    repo.checkout_tree(target_tree.as_object(), Some(CheckoutBuilder::new().safe()))
        .map_err(|error| format!("Could not update managed files: {error}"))?;
    let reference_name = format!("refs/heads/{branch}");
    let mut reference = repo
        .find_reference(&reference_name)
        .map_err(|error| error.to_string())?;
    reference
        .set_target(target, "Mimir automatic pull")
        .map_err(|error| format!("Could not apply managed changes: {error}"))?;
    repo.set_head(&reference_name)
        .map_err(|error| error.to_string())
}

fn merge_last_edit_wins(
    repo: &Repository,
    local_oid: Oid,
    remote_oid: Oid,
    base_oid: Oid,
) -> Result<(), String> {
    let local = repo
        .find_commit(local_oid)
        .map_err(|error| error.to_string())?;
    let remote = repo
        .find_commit(remote_oid)
        .map_err(|error| error.to_string())?;
    let mut index = repo
        .merge_commits(&local, &remote, None)
        .map_err(|error| format!("Could not merge managed changes: {error}"))?;
    let local_paths = changed_paths(repo, base_oid, local_oid)?;
    let remote_paths = changed_paths(repo, base_oid, remote_oid)?;
    for path in local_paths.intersection(&remote_paths) {
        let local_time = latest_path_change_time(repo, local_oid, base_oid, path)?;
        let remote_time = latest_path_change_time(repo, remote_oid, base_oid, path)?;
        let winner = if remote_time > local_time {
            remote_oid
        } else {
            local_oid
        };
        replace_index_path_from_commit(repo, &mut index, path, winner)?;
        if path.extension().and_then(|value| value.to_str()) == Some("md")
            && path
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                == Some("graph")
        {
            let read = |oid| -> Option<String> {
                let tree = repo.find_commit(oid).ok()?.tree().ok()?;
                let blob = repo.find_blob(tree.get_path(path).ok()?.id()).ok()?;
                std::str::from_utf8(blob.content()).ok().map(str::to_owned)
            };
            if let (Some(base), Some(local), Some(remote)) =
                (read(base_oid), read(local_oid), read(remote_oid))
            {
                if let Some(merged) = crate::business_graph::project_home::merge_sources(
                    path,
                    &base,
                    &local,
                    &remote,
                    remote_time > local_time,
                ) {
                    if let Some(mut entry) = index.get_path(path, 0) {
                        entry.id = repo
                            .blob(merged.as_bytes())
                            .map_err(|error| error.to_string())?;
                        entry.file_size = merged.len() as u32;
                        index.add(&entry).map_err(|error| error.to_string())?;
                    }
                }
            }
        }
    }
    if index.has_conflicts() {
        return Err("Mimir could not resolve a managed file conflict automatically.".into());
    }
    let tree_oid = index
        .write_tree_to(repo)
        .map_err(|error| format!("Could not save the merged managed files: {error}"))?;
    let tree = repo
        .find_tree(tree_oid)
        .map_err(|error| error.to_string())?;
    let signature = repository_signature(repo)?;
    let oid = repo
        .commit(
            None,
            &signature,
            &signature,
            SYNC_MESSAGE,
            &tree,
            &[&local, &remote],
        )
        .map_err(|error| format!("Could not save the managed merge: {error}"))?;
    repo.checkout_tree(tree.as_object(), Some(CheckoutBuilder::new().safe()))
        .map_err(|error| format!("Could not apply merged managed files: {error}"))?;
    let branch = current_branch(repo)?;
    let reference_name = format!("refs/heads/{branch}");
    repo.find_reference(&reference_name)
        .and_then(|mut reference| reference.set_target(oid, "Mimir automatic merge"))
        .map_err(|error| format!("Could not apply the managed merge: {error}"))?;
    repo.set_head(&reference_name)
        .map_err(|error| format!("Could not apply the managed merge: {error}"))?;
    mark_unpublished(repo, oid)?;
    Ok(())
}

fn changed_paths(repo: &Repository, base: Oid, tip: Oid) -> Result<BTreeSet<PathBuf>, String> {
    let base_tree = repo
        .find_commit(base)
        .and_then(|commit| commit.tree())
        .map_err(|error| error.to_string())?;
    let tip_tree = repo
        .find_commit(tip)
        .and_then(|commit| commit.tree())
        .map_err(|error| error.to_string())?;
    let mut options = DiffOptions::new();
    options.include_typechange(true);
    let diff = repo
        .diff_tree_to_tree(Some(&base_tree), Some(&tip_tree), Some(&mut options))
        .map_err(|error| error.to_string())?;
    let mut paths = BTreeSet::new();
    for delta in diff.deltas() {
        if let Some(path) = delta.new_file().path().or_else(|| delta.old_file().path()) {
            paths.insert(path.to_path_buf());
        }
    }
    Ok(paths)
}

fn latest_path_change_time(
    repo: &Repository,
    tip: Oid,
    base: Oid,
    path: &Path,
) -> Result<i64, String> {
    let mut walk = repo.revwalk().map_err(|error| error.to_string())?;
    walk.push(tip).map_err(|error| error.to_string())?;
    walk.hide(base).map_err(|error| error.to_string())?;
    walk.set_sorting(Sort::TIME)
        .map_err(|error| error.to_string())?;
    for oid in walk {
        let commit = repo
            .find_commit(oid.map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())?;
        let current = tree_entry_oid(
            repo,
            &commit.tree().map_err(|error| error.to_string())?,
            path,
        );
        let previous = commit
            .parent(0)
            .ok()
            .and_then(|parent| parent.tree().ok())
            .and_then(|tree| tree_entry_oid(repo, &tree, path));
        if current != previous {
            return Ok(commit.time().seconds());
        }
    }
    Ok(0)
}

fn tree_entry_oid(_repo: &Repository, tree: &git2::Tree<'_>, path: &Path) -> Option<Oid> {
    tree.get_path(path).ok().map(|entry| entry.id())
}

fn replace_index_path_from_commit(
    repo: &Repository,
    index: &mut Index,
    path: &Path,
    commit_oid: Oid,
) -> Result<(), String> {
    let commit = repo
        .find_commit(commit_oid)
        .map_err(|error| error.to_string())?;
    let tree = commit.tree().map_err(|error| error.to_string())?;
    let _ = index.conflict_remove(path);
    let Ok(entry) = tree.get_path(path) else {
        if index.get_path(path, 0).is_some() {
            index.remove_path(path).map_err(|error| error.to_string())?;
        }
        return Ok(());
    };
    let blob = repo
        .find_blob(entry.id())
        .map_err(|error| error.to_string())?;
    let index_entry = IndexEntry {
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode: entry.filemode() as u32,
        uid: 0,
        gid: 0,
        file_size: blob.size() as u32,
        id: entry.id(),
        flags: 0,
        flags_extended: 0,
        path: path.to_string_lossy().as_bytes().to_vec(),
    };
    index
        .add(&index_entry)
        .map_err(|error| format!("Could not select the newest {}: {error}", path.display()))
}

fn push_unpublished(repo: &Repository) -> Result<(), String> {
    let Some(oid) = current_unpublished_oid(repo)? else {
        return Ok(());
    };
    let branch = current_branch(repo)?;
    let head = repo
        .head()
        .ok()
        .and_then(|head| head.target())
        .ok_or_else(|| "The managed branch has no commit to publish.".to_string())?;
    if head != oid
        && !repo
            .graph_descendant_of(head, oid)
            .map_err(|error| error.to_string())?
    {
        return Err(
            "The managed branch changed after Mimir saved its unpublished batch. Return to that batch before automatic sync."
                .into(),
        );
    }
    push_branch(repo, &branch)?;
    clear_unpublished(repo);
    Ok(())
}

fn push_branch(repo: &Repository, branch: &str) -> Result<(), String> {
    let reference = format!("refs/heads/{branch}");
    let refspec = format!("{reference}:{reference}");
    let mut origin = transport_origin(repo)?;
    let mut pushed_tip = repo.refname_to_id(&reference).map_err(|e| e.to_string())?;
    let mut callbacks = transport_callbacks();
    callbacks.push_negotiation(|updates| {
        if let Some(update) = updates.first() {
            pushed_tip = update.dst();
        }
        Ok(())
    });
    callbacks.push_update_reference(|_, reason| match reason {
        Some(reason) => Err(git2::Error::from_str(reason)),
        None => Ok(()),
    });
    let mut options = git2::PushOptions::new();
    options
        .remote_callbacks(callbacks)
        .proxy_options(proxy_options())
        .follow_redirects(git2::RemoteRedirect::None);
    origin.push(&[&refspec], Some(&mut options)).map_err(|e| {
        if e.code() == git2::ErrorCode::NotFastForward || push_race(e.message()) {
            "The GitHub branch changed during sync. Mimir will pull and retry.".into()
        } else {
            format!("Could not push managed changes: {e}")
        }
    })?;
    drop(options);
    if origin.name().map_err(|e| e.to_string())?.is_none() {
        // An anonymous transport has no fetch refspec to update this ref after push.
        repo.reference(
            &format!("refs/remotes/origin/{branch}"),
            pushed_tip,
            true,
            "Mimir push",
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn current_branch(repo: &Repository) -> Result<String, String> {
    let head = repo
        .head()
        .map_err(|error| format!("Could not read the managed branch: {error}"))?;
    if !head.is_branch() {
        return Err("The managed repository is not on a branch.".into());
    }
    head.shorthand()
        .map(str::to_string)
        .map_err(|_| "The managed branch name is invalid.".to_string())
}

fn github_token() -> Option<String> {
    // Never pass credentials in arguments, URLs, logs, or command errors.
    let output = github_command()
        .ok()?
        .args(["auth", "token", "--hostname", "github.com"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!token.is_empty()).then_some(token)
}

fn transport_url(url: &str) -> String {
    // A GitHub login also works for an SSH origin. Keep the user's origin on disk.
    let ssh_path = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.strip_prefix("ssh://git@github.com/"));
    if let Some(path) = ssh_path {
        if validate_github_remote_url(url).is_ok() && github_token().is_some() {
            return format!("https://github.com/{path}");
        }
    }
    url.to_string()
}

fn transport_origin(repo: &Repository) -> Result<git2::Remote<'_>, String> {
    let origin = repo.find_remote("origin").map_err(|e| e.to_string())?;
    let url = origin.url().map_err(|e| e.to_string())?;
    let transport = transport_url(url);
    if transport == url {
        Ok(origin)
    } else {
        repo.remote_anonymous(&transport).map_err(|e| e.to_string())
    }
}

fn transport_callbacks<'a>() -> git2::RemoteCallbacks<'a> {
    let mut callbacks = git2::RemoteCallbacks::new();
    let mut attempted = false;
    callbacks.credentials(move |url, user, allowed| {
        if validate_github_remote_url(url).is_err() || attempted {
            return Err(git2::Error::from_str(
                "GitHub did not accept the credentials for this repository.",
            ));
        }
        if url.starts_with("https://")
            && allowed.contains(git2::CredentialType::USER_PASS_PLAINTEXT)
        {
            attempted = true;
            let token = github_token()
                .ok_or_else(|| git2::Error::from_str("Sign in to GitHub in Mimir Settings."))?;
            return git2::Cred::userpass_plaintext("x-access-token", &token);
        }
        if !url.starts_with("https://") && allowed.contains(git2::CredentialType::SSH_KEY) {
            attempted = true;
            return git2::Cred::ssh_key_from_agent("git");
        }
        if allowed.contains(git2::CredentialType::USERNAME) {
            return git2::Cred::username(user.unwrap_or("git"));
        }
        Err(git2::Error::from_str(
            "Sign in to GitHub in Mimir Settings.",
        ))
    });
    callbacks
}

fn proxy_options() -> git2::ProxyOptions<'static> {
    let mut options = git2::ProxyOptions::new();
    options.auto();
    options
}

fn fetch_options<'a>() -> git2::FetchOptions<'a> {
    let mut options = git2::FetchOptions::new();
    options
        .remote_callbacks(transport_callbacks())
        .proxy_options(proxy_options())
        .follow_redirects(git2::RemoteRedirect::None);
    options
}

fn clone_repository_native(remote_url: &str, destination: &Path) -> Result<(), String> {
    let url = transport_url(remote_url);
    let repo = git2::build::RepoBuilder::new()
        .fetch_options(fetch_options())
        .clone(&url, destination)
        .map_err(|error| format!("Could not download the repository: {error}"))?;
    if url != remote_url {
        repo.remote_set_url("origin", remote_url)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn remote_url(repo: &Repository) -> Option<String> {
    let raw = repo.find_remote("origin").ok()?.url().ok()?.to_string();
    let Ok(mut parsed) = url::Url::parse(&raw) else {
        return Some(raw);
    };
    if matches!(parsed.scheme(), "http" | "https") {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
    }
    Some(parsed.to_string())
}

fn create_recovery_ref(repo: &Repository, oid: Oid) -> Result<(), String> {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
    repo.reference(
        &format!("refs/mimir/recovery/{stamp}"),
        oid,
        false,
        "Mimir recovery point",
    )
    .map(|_| ())
    .map_err(|error| format!("Could not create a recovery point: {error}"))
}

fn prune_recovery_refs(repo: &Repository) {
    let Ok(references) = repo.references_glob("refs/mimir/recovery/*") else {
        return;
    };
    let mut names = references
        .filter_map(Result::ok)
        .filter_map(|reference| reference.name().ok().map(str::to_string))
        .collect::<Vec<_>>();
    names.sort();
    let remove_count = names.len().saturating_sub(RECOVERY_REF_LIMIT);
    for name in names.into_iter().take(remove_count) {
        if let Ok(mut reference) = repo.find_reference(&name) {
            let _ = reference.delete();
        }
    }
}

fn is_transient_network_error(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    [
        "network",
        "timed out",
        "timeout",
        "could not resolve",
        "failed to resolve",
        "failed to connect",
        "connection reset",
        "connection refused",
        "offline",
        "early eof",
        "ssl error",
    ]
    .iter()
    .any(|needle| error.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clone_repository(remote: &Path, destination: &Path) -> Repository {
        Repository::clone(remote.to_str().unwrap(), destination).unwrap()
    }

    fn remote_fixture(root: &Path) -> PathBuf {
        let remote_path = root.join("remote.git");
        let remote = Repository::init_bare(&remote_path).unwrap();
        let seed_path = root.join("seed");
        let seed = Repository::init(&seed_path).unwrap();
        commit(&seed, "graph/shared.md", b"base", "initial");
        let branch = current_branch(&seed).unwrap();
        seed.remote("origin", remote_path.to_str().unwrap())
            .unwrap();
        seed.find_remote("origin")
            .unwrap()
            .push(&[&format!("refs/heads/{branch}:refs/heads/{branch}")], None)
            .unwrap();
        remote.set_head(&format!("refs/heads/{branch}")).unwrap();
        remote_path
    }

    fn project_remote_fixture(root: &Path) -> PathBuf {
        let remote_path = remote_fixture(root);
        let seed_path = root.join("project-seed");
        let seed = clone_repository(&remote_path, &seed_path);
        commit(&seed, "model.bin", b"remote\0base", "add model");
        push_current(&seed);
        remote_path
    }

    fn push_current(repo: &Repository) {
        let branch = current_branch(repo).unwrap();
        repo.find_remote("origin")
            .unwrap()
            .push(&[&format!("refs/heads/{branch}:refs/heads/{branch}")], None)
            .unwrap();
    }

    #[test]
    fn signed_in_ssh_origin_syncs_with_no_git_on_path() {
        // Use a child process so the artificial login and empty PATH are isolated.
        const PROBE: &str = "MIMIR_TEST_NATIVE_GIT_CHILD";
        if std::env::var_os(PROBE).is_none() {
            let config = tempfile::tempdir().unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "managed_git::tests::signed_in_ssh_origin_syncs_with_no_git_on_path",
                ])
                .env(PROBE, "1")
                .env("PATH", config.path())
                .env("GH_CONFIG_DIR", config.path())
                .env("GH_TOKEN", "test-only")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let bare = remote_fixture(temp.path());
        let root = temp.path().join("checkout");
        let repo = clone_repository(&bare, &root);
        let ssh = "git@github.com:mimir-test/fixture.git";
        let https = "https://github.com/mimir-test/fixture.git";
        repo.remote_set_url("origin", ssh).unwrap();
        assert_eq!(transport_url(ssh), https);
        // Keep the entire transfer on disk while exercising the SSH-to-HTTPS mapping.
        local_config(&repo)
            .unwrap()
            .set_str(&format!("url.{}.insteadOf", bare.display()), https)
            .unwrap();
        let transport = transport_origin(&repo).unwrap();
        assert_eq!(transport.url().unwrap(), bare.to_str().unwrap());
        drop(transport);
        let branch = current_branch(&repo).unwrap();
        let oid = commit(&repo, "shared.md", b"from a new laptop", "shared");
        push_branch(&repo, &branch).unwrap();
        assert_eq!(
            Repository::open_bare(&bare)
                .unwrap()
                .head()
                .unwrap()
                .target(),
            Some(oid)
        );
        let tracking = format!("refs/remotes/origin/{branch}");
        assert_eq!(repo.refname_to_id(&tracking).unwrap(), oid);
        repo.find_reference(&tracking).unwrap().delete().unwrap();
        fetch_origin(&repo).unwrap();
        assert_eq!(repo.refname_to_id(&tracking).unwrap(), oid);
        assert_eq!(repo.find_remote("origin").unwrap().url().unwrap(), ssh);
    }

    fn managed_commit_at(repo: &Repository, path: &str, contents: &[u8], seconds: i64) -> Oid {
        let workdir = repo.workdir().unwrap();
        let absolute = workdir.join(path);
        if let Some(parent) = absolute.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(absolute, contents).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(path)).unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        let time = git2::Time::new(seconds, 0);
        let signature = Signature::new("Test", "test@example.com", &time).unwrap();
        let parent = repo.head().unwrap().peel_to_commit().unwrap();
        let oid = repo
            .commit(
                Some("HEAD"),
                &signature,
                &signature,
                SYNC_MESSAGE,
                &tree,
                &[&parent],
            )
            .unwrap();
        mark_unpublished(repo, oid).unwrap();
        oid
    }

    fn head_file(repo: &Repository, path: &str) -> Vec<u8> {
        let tree = repo.head().unwrap().peel_to_tree().unwrap();
        let entry = tree.get_path(Path::new(path)).unwrap();
        repo.find_blob(entry.id()).unwrap().content().to_vec()
    }

    fn commit(repo: &Repository, path: &str, contents: &[u8], message: &str) -> Oid {
        let workdir = repo.workdir().unwrap();
        let absolute = workdir.join(path);
        if let Some(parent) = absolute.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(absolute, contents).unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(path)).unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        let signature = Signature::now("Test", "test@example.com").unwrap();
        let parents = repo
            .head()
            .ok()
            .and_then(|head| head.peel_to_commit().ok())
            .into_iter()
            .collect::<Vec<_>>();
        let parent_refs = parents.iter().collect::<Vec<_>>();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            message,
            &tree,
            &parent_refs,
        )
        .unwrap()
    }

    #[test]
    fn team_setup_refuses_an_occupied_invalid_location() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("team-graph");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("keep.txt"), "keep").unwrap();

        let error = setup_team_repository(
            &root,
            "https://github.com/test/team-graph.git",
            Some("Outcome Lab"),
            true,
        )
        .unwrap_err();

        assert!(error.contains("already exists"));
        assert_eq!(fs::read_to_string(root.join("keep.txt")).unwrap(), "keep");
    }

    #[test]
    fn team_setup_initializes_and_pushes_an_empty_remote() {
        let directory = tempfile::tempdir().unwrap();
        let remote_path = directory.path().join("empty.git");
        let remote = Repository::init_bare(&remote_path).unwrap();
        let root = directory.path().join("team-graph");

        setup_team_repository(
            &root,
            remote_path.to_str().unwrap(),
            Some("Outcome Lab"),
            false,
        )
        .unwrap();

        assert!(root.join(TEAM_MANIFEST).is_file());
        let branch = current_branch(&Repository::open(&root).unwrap()).unwrap();
        remote.set_head(&format!("refs/heads/{branch}")).unwrap();
        assert!(remote
            .head()
            .unwrap()
            .peel_to_tree()
            .unwrap()
            .get_path(Path::new(TEAM_MANIFEST))
            .is_ok());
    }

    #[test]
    fn team_move_copies_history_and_keeps_the_previous_remote() {
        let directory = tempfile::tempdir().unwrap();
        let previous_path = directory.path().join("previous.git");
        let next_path = directory.path().join("next.git");
        let previous = Repository::init_bare(&previous_path).unwrap();
        let next = Repository::init_bare(&next_path).unwrap();
        let root = directory.path().join("team-graph");
        setup_team_repository(
            &root,
            previous_path.to_str().unwrap(),
            Some("Outcome Lab"),
            false,
        )
        .unwrap();
        fs::write(root.join("graph/project.md"), "project").unwrap();

        move_team_repository(&root, next_path.to_str().unwrap(), false).unwrap();

        let repo = Repository::open(&root).unwrap();
        let branch = current_branch(&repo).unwrap();
        assert_eq!(remote_url(&repo).as_deref(), next_path.to_str());
        for remote in [&previous, &next] {
            remote.set_head(&format!("refs/heads/{branch}")).unwrap();
            assert_eq!(head_file(remote, "graph/project.md"), b"project");
        }
    }

    #[test]
    fn team_move_rejects_a_nonempty_destination_without_changing_origin() {
        let directory = tempfile::tempdir().unwrap();
        let previous_path = directory.path().join("previous.git");
        Repository::init_bare(&previous_path).unwrap();
        let root = directory.path().join("team-graph");
        setup_team_repository(
            &root,
            previous_path.to_str().unwrap(),
            Some("Outcome Lab"),
            false,
        )
        .unwrap();
        let occupied_root = directory.path().join("occupied");
        fs::create_dir(&occupied_root).unwrap();
        let occupied_path = remote_fixture(&occupied_root);

        let error =
            move_team_repository(&root, occupied_path.to_str().unwrap(), false).unwrap_err();

        assert!(error.contains("not empty"));
        assert_eq!(
            remote_url(&Repository::open(&root).unwrap()).as_deref(),
            previous_path.to_str()
        );
    }

    #[test]
    fn project_scan_excludes_binary_and_large_files() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        fs::write(directory.path().join("notes.md"), "plain text").unwrap();
        fs::write(directory.path().join("model.bin"), b"a\0b").unwrap();
        let large = fs::File::create(directory.path().join("large.csv")).unwrap();
        large.set_len(PROJECT_MAX_BYTES + 1).unwrap();

        let scan = scan_changes(&repo, RepositoryKind::Project).unwrap();

        assert_eq!(scan.eligible, vec![PathBuf::from("notes.md")]);
        assert_eq!(scan.excluded.len(), 2);
        assert_eq!(scan.excluded[0].path, "large.csv");
        assert_eq!(scan.excluded[0].reason, "large");
        assert_eq!(scan.excluded[1].reason, "binary");
    }

    #[test]
    fn clone_gets_files_without_auto_sync_and_preserves_occupied_destinations() {
        let temp = tempfile::tempdir().unwrap();
        let remote = remote_fixture(temp.path());
        let target = temp.path().join("checkout");
        clone_new_project(remote.to_str().unwrap(), &target).unwrap();
        assert_eq!(fs::read(target.join("graph/shared.md")).unwrap(), b"base");
        let repo = Repository::open(&target).unwrap();
        repo.remote_set_url("origin", "https://github.com/company/project")
            .unwrap();
        assert!(automatic_project_remote(&repo).is_none());
        assert!(clone_new_project(remote.to_str().unwrap(), &target).is_err());
        assert_eq!(fs::read(target.join("graph/shared.md")).unwrap(), b"base");
    }

    #[test]
    fn publish_requires_an_explicit_owner_and_a_folder_without_an_origin() {
        let temp = tempfile::tempdir().unwrap();
        assert!(publish_private_project(temp.path(), "--private").is_err());
        let repo = Repository::init(temp.path()).unwrap();
        repo.remote("origin", "https://github.com/company/existing")
            .unwrap();
        assert!(publish_private_project(temp.path(), "company/new")
            .unwrap_err()
            .contains("already has an origin"));
        assert_eq!(
            remote_url(&repo).as_deref(),
            Some("https://github.com/company/existing")
        );
    }

    #[test]
    fn new_folder_can_resume_only_its_own_setup_and_publish_once() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Acme");
        let project_id = format!("project-{}", uuid::Uuid::new_v4());
        prepare_new_folder(&root, &project_id).unwrap();
        prepare_new_folder(&root, &project_id).unwrap();
        let other = format!("project-{}", uuid::Uuid::new_v4());
        assert!(prepare_new_folder(&root, &other).is_err());
        let repo = Repository::open(&root).unwrap();
        assert_eq!(project_mode(&repo), ProjectGitMode::Local);
        assert!(
            publish_private_project_with(&root, "team/acme", |_, _| Err("Taken".into())).is_err()
        );
        assert_eq!(remote_url(&repo), None);
        publish_private_project_with(&root, "team/acme-2", |_, _| Ok(())).unwrap();
        publish_private_project_with(&root, "team/acme-2", |_, _| panic!("duplicate publication"))
            .unwrap();
        assert_eq!(project_mode(&repo), ProjectGitMode::Github);
        repo.remote_set_url("origin", "https://github.com/client/other")
            .unwrap();
        assert_eq!(project_mode(&repo), ProjectGitMode::Manual);
    }

    #[test]
    fn local_batches_keep_history_and_do_not_touch_origin_or_nested_checkouts() {
        let temp = tempfile::tempdir().unwrap();
        let remote = project_remote_fixture(temp.path());
        let path = temp.path().join("team");
        let repo = clone_repository(&remote, &path);
        let remote_tip = Repository::open_bare(&remote)
            .unwrap()
            .head()
            .unwrap()
            .target();
        fs::write(path.join(".git/FETCH_HEAD"), b"fetch sentinel").unwrap();
        let nested = path.join("client");
        let client = Repository::init(&nested).unwrap();
        commit(&client, "contract.md", b"client only", "client work");
        write_project_mode(&repo, ProjectGitMode::Local).unwrap();
        let runtime = ManagedGitRuntime::default();
        project_status(&runtime, &path, &repo).unwrap();
        fs::write(path.join("notes.md"), b"one").unwrap();
        sync_repository(&path, RepositoryKind::LocalProject).unwrap();
        let first = repo.head().unwrap().target().unwrap();
        fs::write(path.join("notes.md"), b"two").unwrap();
        runtime.flush();
        let next = repo.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(next.parent_id(0).unwrap(), first);
        assert!(next.tree().unwrap().get_path(Path::new("client")).is_err());
        assert_eq!(
            Repository::open_bare(&remote)
                .unwrap()
                .head()
                .unwrap()
                .target(),
            remote_tip
        );
        assert_eq!(
            fs::read(path.join(".git/FETCH_HEAD")).unwrap(),
            b"fetch sentinel"
        );
        assert!(unpublished_oid(&repo).is_none());
        write_project_mode(&repo, ProjectGitMode::Manual).unwrap();
        fs::write(path.join("notes.md"), b"manual").unwrap();
        runtime.flush();
        assert_eq!(repo.head().unwrap().target(), Some(next.id()));
    }

    #[test]
    fn pull_cannot_write_into_an_ignored_client_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let remote = project_remote_fixture(temp.path());
        let left = temp.path().join("team");
        let right = temp.path().join("author");
        let repo = clone_repository(&remote, &left);
        let other = clone_repository(&remote, &right);
        fs::write(repo.path().join("info/exclude"), "client/\n").unwrap();
        let nested = Repository::init(left.join("client")).unwrap();
        commit(&nested, "brief.md", b"confidential", "client work");
        commit(&other, "client/brief.md", b"team work", "same path");
        push_current(&other);
        assert!(fetch_and_integrate(&left, RepositoryKind::Project)
            .unwrap_err()
            .contains("excluded locally"));
        assert_eq!(
            fs::read(left.join("client/brief.md")).unwrap(),
            b"confidential"
        );
    }

    #[test]
    fn colleague_gets_and_returns_project_files_through_two_checkouts() {
        let temp = tempfile::tempdir().unwrap();
        let remote = project_remote_fixture(temp.path());
        let creator = temp.path().join("creator");
        let colleague = temp.path().join("colleague");
        let first = clone_repository(&remote, &creator);
        fs::create_dir(creator.join(".mimir")).unwrap();
        fs::write(
            creator.join(".mimir/workspace.toml"),
            "version = 1\nid = 'ws'\nproject = 'acme'\ngraphScope = 'team'\n",
        )
        .unwrap();
        fs::write(creator.join("brief.md"), b"Draft").unwrap();
        sync_repository(&creator, RepositoryKind::Project).unwrap();
        clone_new_project(remote.to_str().unwrap(), &colleague).unwrap();
        let second = Repository::open(&colleague).unwrap();
        assert_eq!(project_mode(&second), ProjectGitMode::Manual);
        assert_eq!(head_file(&second, "brief.md"), b"Draft");
        assert_eq!(
            crate::workspace_config::load_descriptor_at(&colleague)
                .unwrap()
                .unwrap()
                .project_id
                .as_deref(),
            Some("acme")
        );
        fs::write(colleague.join("brief.md"), b"Reviewed").unwrap();
        sync_repository(&colleague, RepositoryKind::Project).unwrap();
        fetch_and_integrate(&creator, RepositoryKind::Project).unwrap();
        assert_eq!(head_file(&first, "brief.md"), b"Reviewed");
    }

    #[test]
    fn first_open_and_legacy_settings_are_migrated_once() {
        for (first, legacy, expected) in [
            (true, None, ProjectGitMode::Manual),
            (false, None, ProjectGitMode::Github),
            (false, Some(false), ProjectGitMode::Manual),
            (true, Some(true), ProjectGitMode::Github),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let repo = Repository::init(temp.path()).unwrap();
            repo.remote("origin", "git@github.com:team/project.git")
                .unwrap();
            if let Some(value) = legacy {
                local_config(&repo)
                    .unwrap()
                    .set_bool(PROJECT_AUTOMATIC_SYNC, value)
                    .unwrap();
            }
            migrate_project_mode(&repo, first).unwrap();
            assert_eq!(project_mode(&repo), expected);
            write_project_mode(&repo, ProjectGitMode::Local).unwrap();
            migrate_project_mode(&repo, !first).unwrap();
            assert_eq!(project_mode(&repo), ProjectGitMode::Local);
        }
    }

    #[test]
    fn legacy_enabled_sync_requires_a_github_origin() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        assert_eq!(automatic_project_remote(&repo), None);

        local_config(&repo)
            .unwrap()
            .set_bool(PROJECT_AUTOMATIC_SYNC, true)
            .unwrap();
        repo.remote("origin", "https://github.com/example/project.git")
            .unwrap();
        assert_eq!(
            automatic_project_remote(&repo).as_deref(),
            Some("https://github.com/example/project.git")
        );

        repo.remote_set_url("origin", "git@github.com:example/project.git")
            .unwrap();
        assert_eq!(
            automatic_project_remote(&repo).as_deref(),
            Some("git@github.com:example/project.git")
        );

        repo.remote_set_url("origin", "ssh://git@github.com/example/project.git")
            .unwrap();
        assert_eq!(
            automatic_project_remote(&repo).as_deref(),
            Some("ssh://git@github.com/example/project.git")
        );

        repo.remote_set_url("origin", "https://example.com/example/project.git")
            .unwrap();
        assert_eq!(automatic_project_remote(&repo), None);
    }

    #[test]
    fn project_remote_setup_accepts_only_an_empty_repository() {
        let directory = tempfile::tempdir().unwrap();
        let project_path = directory.path().join("project");
        fs::create_dir(&project_path).unwrap();
        let project = Repository::init(&project_path).unwrap();
        let empty_path = directory.path().join("empty.git");
        Repository::init_bare(&empty_path).unwrap();

        set_project_remote(&project_path, empty_path.to_str().unwrap(), false).unwrap();
        assert_eq!(remote_url(&project).as_deref(), empty_path.to_str());

        let second_path = directory.path().join("second");
        fs::create_dir(&second_path).unwrap();
        Repository::init(&second_path).unwrap();
        let occupied_root = directory.path().join("occupied");
        fs::create_dir(&occupied_root).unwrap();
        let occupied_path = remote_fixture(&occupied_root);
        let error =
            set_project_remote(&second_path, occupied_path.to_str().unwrap(), false).unwrap_err();
        assert!(error.contains("not empty"));
        assert!(Repository::open(&second_path)
            .unwrap()
            .find_remote("origin")
            .is_err());
    }

    #[test]
    fn github_cli_status_selects_only_the_active_successful_account() {
        let status = br#"{
          "hosts": {
            "github.com": [
              { "active": false, "state": "success", "login": "old" },
              { "active": true, "state": "failure", "login": "broken" },
              { "active": true, "state": "success", "login": "waqr" }
            ]
          }
        }"#;

        assert_eq!(github_login_from_status(status).as_deref(), Some("waqr"));
        assert_eq!(github_login_from_status(b"{}"), None);
    }

    #[test]
    fn github_remote_validation_accepts_normal_git_urls_only() {
        for remote in [
            "https://github.com/example/project.git",
            "git@github.com:example/project.git",
            "ssh://git@github.com/example/project.git",
        ] {
            assert!(validate_github_remote_url(remote).is_ok(), "{remote}");
        }
        for remote in [
            "https://example.com/example/project.git",
            "https://token@github.com/example/project.git",
            "git@example.com:example/project.git",
            "git@github.com:example/project.git?x=1",
            "ssh://other@github.com/example/project.git",
        ] {
            assert!(validate_github_remote_url(remote).is_err(), "{remote}");
        }
    }

    #[test]
    fn team_resource_import_rejects_files_github_cannot_sync() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("too-large.bin");
        fs::File::create(&source)
            .unwrap()
            .set_len(TEAM_RESOURCE_MAX_BYTES + 1)
            .unwrap();

        let error = import_team_resource(source.to_str().unwrap()).unwrap_err();

        assert_eq!(
            error,
            "Team resources must be 100 MB or smaller for GitHub sync."
        );
    }

    #[test]
    fn team_resource_import_copies_without_overwriting_a_matching_name() {
        let directory = tempfile::tempdir().unwrap();
        let team = directory.path().join("team-graph");
        fs::create_dir_all(team.join("graph")).unwrap();
        fs::create_dir_all(team.join("resources")).unwrap();
        fs::write(
            team.join(TEAM_MANIFEST),
            "version = 1\nname = \"Test Team\"\n",
        )
        .unwrap();
        let repo = Repository::init(&team).unwrap();
        repo.remote("origin", "https://github.com/example/team-graph.git")
            .unwrap();
        let source = directory.path().join("proposal.html");
        fs::write(&source, "proposal").unwrap();

        let first = import_team_resource_at(&team, source.to_str().unwrap()).unwrap();
        let second = import_team_resource_at(&team, source.to_str().unwrap()).unwrap();

        assert_eq!(first, "resources/proposal.html");
        assert_eq!(second, "resources/proposal-2.html");
        assert_eq!(
            fs::read_to_string(team.join("resources/proposal-2.html")).unwrap(),
            "proposal"
        );
    }

    #[test]
    fn team_resource_list_returns_nested_files_and_skips_markers() {
        let directory = tempfile::tempdir().unwrap();
        let team = directory.path().join("team-graph");
        fs::create_dir_all(team.join("graph")).unwrap();
        fs::create_dir_all(team.join("resources/branding")).unwrap();
        fs::write(
            team.join(TEAM_MANIFEST),
            "version = 1\nname = \"Test Team\"\n",
        )
        .unwrap();
        fs::write(team.join("resources/.gitkeep"), "").unwrap();
        fs::write(team.join("resources/data.csv"), "a,b").unwrap();
        fs::write(team.join("resources/branding/logo.svg"), "logo").unwrap();
        let repo = Repository::init(&team).unwrap();
        repo.remote("origin", "https://github.com/example/team-graph.git")
            .unwrap();

        assert_eq!(
            list_team_resources_at(&team).unwrap(),
            vec![
                TeamResourceFile {
                    path: "resources/branding/logo.svg".into(),
                    size: 4,
                },
                TeamResourceFile {
                    path: "resources/data.csv".into(),
                    size: 3,
                },
            ]
        );
    }

    #[test]
    fn team_scope_root_is_the_repository_not_its_graph_directory() {
        let directory = tempfile::tempdir().unwrap();
        let team = directory.path().join("team-graph");
        fs::create_dir_all(team.join("graph")).unwrap();
        fs::create_dir_all(team.join("resources")).unwrap();
        fs::write(
            team.join(TEAM_MANIFEST),
            "version = 1\nname = \"Test Team\"\n",
        )
        .unwrap();
        let repo = Repository::init(&team).unwrap();
        repo.remote("origin", "https://github.com/example/team-graph.git")
            .unwrap();

        let scope_root = team_scope_root_at(&team).unwrap();

        assert_eq!(scope_root, team);
        assert!(scope_root.join("graph").is_dir());
        assert!(!scope_root.join("graph/graph").exists());
    }

    #[test]
    fn project_commit_does_not_include_a_previously_staged_binary() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        commit(&repo, "model.bin", b"old\0binary", "initial");
        fs::write(directory.path().join("model.bin"), b"new\0binary").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("model.bin")).unwrap();
        index.write().unwrap();
        fs::write(directory.path().join("notes.md"), "managed text").unwrap();

        commit_pending(directory.path(), RepositoryKind::Project).unwrap();

        let tree = repo.head().unwrap().peel_to_tree().unwrap();
        let binary = repo
            .find_blob(tree.get_path(Path::new("model.bin")).unwrap().id())
            .unwrap();
        let notes = repo
            .find_blob(tree.get_path(Path::new("notes.md")).unwrap().id())
            .unwrap();
        assert_eq!(binary.content(), b"old\0binary");
        let staged = repo
            .index()
            .unwrap()
            .get_path(Path::new("model.bin"), 0)
            .unwrap();
        assert_eq!(repo.find_blob(staged.id).unwrap().content(), b"new\0binary");
        assert_eq!(notes.content(), b"managed text");
    }

    #[test]
    fn project_commit_does_not_publish_deletion_of_an_excluded_binary() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        let initial = commit(&repo, "model.bin", b"old\0binary", "initial");
        fs::remove_file(directory.path().join("model.bin")).unwrap();

        let scan = scan_changes(&repo, RepositoryKind::Project).unwrap();
        assert!(scan.eligible.is_empty());
        assert_eq!(scan.excluded[0].reason, "binary");
        assert_eq!(
            commit_pending(directory.path(), RepositoryKind::Project).unwrap(),
            None
        );
        assert_eq!(repo.head().unwrap().target(), Some(initial));
        assert_eq!(head_file(&repo, "model.bin"), b"old\0binary");
    }

    #[test]
    fn project_commit_does_not_publish_deletion_of_an_excluded_large_file() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        let path = directory.path().join("large.csv");
        fs::File::create(&path)
            .unwrap()
            .set_len(PROJECT_MAX_BYTES + 1)
            .unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("large.csv")).unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        let signature = Signature::now("Test", "test@example.com").unwrap();
        let initial = repo
            .commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
            .unwrap();
        fs::remove_file(&path).unwrap();

        let scan = scan_changes(&repo, RepositoryKind::Project).unwrap();
        assert!(scan.eligible.is_empty());
        assert_eq!(scan.excluded[0].reason, "large");
        commit_pending(directory.path(), RepositoryKind::Project).unwrap();
        assert_eq!(repo.head().unwrap().target(), Some(initial));
    }

    #[test]
    fn project_pull_preserves_an_excluded_binary_changed_only_locally() {
        let directory = tempfile::tempdir().unwrap();
        let remote_path = project_remote_fixture(directory.path());
        let left_path = directory.path().join("left");
        let right_path = directory.path().join("right");
        let left = clone_repository(&remote_path, &left_path);
        let right = clone_repository(&remote_path, &right_path);
        fs::write(left_path.join("model.bin"), b"local\0work").unwrap();
        let mut index = left.index().unwrap();
        index.add_path(Path::new("model.bin")).unwrap();
        index.write().unwrap();
        managed_commit_at(&right, "notes.md", b"incoming", 2_000_000_100);
        sync_repository(&right_path, RepositoryKind::Project).unwrap();

        fetch_and_integrate(&left_path, RepositoryKind::Project).unwrap();

        assert_eq!(head_file(&left, "notes.md"), b"incoming");
        assert_eq!(head_file(&left, "model.bin"), b"remote\0base");
        assert_eq!(
            fs::read(left_path.join("model.bin")).unwrap(),
            b"local\0work"
        );
        assert_eq!(
            scan_changes(&left, RepositoryKind::Project)
                .unwrap()
                .excluded
                .len(),
            1
        );
    }

    #[test]
    fn project_merge_preserves_an_excluded_binary_changed_only_locally() {
        let directory = tempfile::tempdir().unwrap();
        let remote_path = project_remote_fixture(directory.path());
        let left_path = directory.path().join("left");
        let right_path = directory.path().join("right");
        let left = clone_repository(&remote_path, &left_path);
        let right = clone_repository(&remote_path, &right_path);
        managed_commit_at(&left, "left.md", b"left", 2_000_000_100);
        fs::write(left_path.join("model.bin"), b"local\0work").unwrap();
        managed_commit_at(&right, "right.md", b"right", 2_000_000_200);
        sync_repository(&right_path, RepositoryKind::Project).unwrap();

        sync_repository(&left_path, RepositoryKind::Project).unwrap();

        assert_eq!(head_file(&left, "left.md"), b"left");
        assert_eq!(head_file(&left, "right.md"), b"right");
        assert_eq!(head_file(&left, "model.bin"), b"remote\0base");
        assert_eq!(
            fs::read(left_path.join("model.bin")).unwrap(),
            b"local\0work"
        );
        assert!(unpublished_oid(&left).is_none());
    }

    #[test]
    fn project_pull_stops_before_overwriting_an_excluded_binary_changed_remotely() {
        let directory = tempfile::tempdir().unwrap();
        let remote_path = project_remote_fixture(directory.path());
        let left_path = directory.path().join("left");
        let right_path = directory.path().join("right");
        let left = clone_repository(&remote_path, &left_path);
        let right = clone_repository(&remote_path, &right_path);
        let left_head = left.head().unwrap().target().unwrap();
        fs::write(left_path.join("model.bin"), b"local\0work").unwrap();
        commit(&right, "model.bin", b"remote\0update", "update model");
        push_current(&right);

        let error = fetch_and_integrate(&left_path, RepositoryKind::Project).unwrap_err();

        assert!(error.contains("model.bin is excluded locally and also changed on GitHub"));
        assert_eq!(left.head().unwrap().target(), Some(left_head));
        assert_eq!(
            fs::read(left_path.join("model.bin")).unwrap(),
            b"local\0work"
        );
    }

    #[test]
    fn invalid_existing_remote_never_installs_the_team_root() {
        let directory = tempfile::tempdir().unwrap();
        let remote = remote_fixture(directory.path());
        let root = directory.path().join("team-graph");

        let error =
            setup_team_repository(&root, remote.to_str().unwrap(), Some("Outcome Lab"), false)
                .unwrap_err();

        assert!(error.contains("mimir-team.toml"));
        assert!(!root.exists());
        assert!(!fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with(".team-graph.setup-")));
    }

    #[test]
    fn later_offline_edits_amend_one_unpublished_commit() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        commit(&repo, "notes.md", b"initial", "initial");
        fs::write(directory.path().join("notes.md"), "first").unwrap();
        let first = commit_pending(directory.path(), RepositoryKind::Project)
            .unwrap()
            .unwrap();
        fs::write(directory.path().join("notes.md"), "second").unwrap();
        let second = commit_pending(directory.path(), RepositoryKind::Project)
            .unwrap()
            .unwrap();

        assert_ne!(first, second);
        assert_eq!(repo.find_commit(second).unwrap().parent_count(), 1);
        assert_eq!(unpublished_oid(&repo), Some(second));
        assert!(
            repo.references_glob("refs/mimir/recovery/*")
                .unwrap()
                .count()
                >= 1
        );
    }

    #[test]
    fn unpublished_batch_is_bound_to_its_branch() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        let initial = commit(&repo, "notes.md", b"initial", "initial");
        let branch = current_branch(&repo).unwrap();
        fs::write(directory.path().join("notes.md"), "draft").unwrap();
        commit_pending(directory.path(), RepositoryKind::Project).unwrap();
        let initial_commit = repo.find_commit(initial).unwrap();
        repo.branch("other", &initial_commit, false).unwrap();
        repo.set_head("refs/heads/other").unwrap();
        repo.checkout_head(Some(CheckoutBuilder::new().force()))
            .unwrap();

        let error = current_unpublished_oid(&repo).unwrap_err();
        assert!(error.contains(&format!("belongs to branch {branch}")));
        assert!(unpublished_oid(&repo).is_some());
    }

    #[test]
    fn sync_publishes_a_manual_local_commit_without_a_marker() {
        let directory = tempfile::tempdir().unwrap();
        let remote_path = remote_fixture(directory.path());
        let local_path = directory.path().join("local");
        let local = clone_repository(&remote_path, &local_path);
        commit(&local, "manual.md", b"manual", "manual change");
        assert!(unpublished_oid(&local).is_none());

        sync_repository(&local_path, RepositoryKind::Team).unwrap();

        let remote = Repository::open_bare(&remote_path).unwrap();
        assert_eq!(head_file(&remote, "manual.md"), b"manual");
        assert!(unpublished_oid(&local).is_none());
    }

    #[test]
    fn repository_operations_share_one_lock_per_root() {
        let directory = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let runtime = ManagedGitRuntime::default();
        let first = runtime.repository_lock(directory.path());
        let same = runtime.repository_lock(&directory.path().join("."));
        let independent = runtime.repository_lock(other.path());

        assert!(Arc::ptr_eq(&first, &same));
        assert!(!Arc::ptr_eq(&first, &independent));
        let guard = first.lock().unwrap();
        assert!(same.try_lock().is_err());
        assert!(independent.try_lock().is_ok());
        drop(guard);
        assert!(same.try_lock().is_ok());
    }

    #[test]
    fn two_clones_merge_different_files_and_retain_both_commits() {
        let directory = tempfile::tempdir().unwrap();
        let remote_path = remote_fixture(directory.path());
        let left_path = directory.path().join("left");
        let right_path = directory.path().join("right");
        let left = clone_repository(&remote_path, &left_path);
        let right = clone_repository(&remote_path, &right_path);

        fs::write(left_path.join("graph/left.md"), "left").unwrap();
        fs::write(right_path.join("graph/right.md"), "right").unwrap();
        let left_oid = commit_pending(&left_path, RepositoryKind::Team)
            .unwrap()
            .unwrap();
        let right_oid = commit_pending(&right_path, RepositoryKind::Team)
            .unwrap()
            .unwrap();

        sync_repository(&left_path, RepositoryKind::Team).unwrap();
        sync_repository(&right_path, RepositoryKind::Team).unwrap();

        let final_oid = right.head().unwrap().target().unwrap();
        assert_eq!(head_file(&right, "graph/left.md"), b"left");
        assert_eq!(head_file(&right, "graph/right.md"), b"right");
        assert!(right.graph_descendant_of(final_oid, left_oid).unwrap());
        assert!(right.graph_descendant_of(final_oid, right_oid).unwrap());
        assert!(unpublished_oid(&left).is_none());
        assert!(unpublished_oid(&right).is_none());
    }

    #[test]
    fn two_clones_resolve_same_file_by_recorded_edit_time() {
        let directory = tempfile::tempdir().unwrap();
        let remote_path = remote_fixture(directory.path());
        let early_path = directory.path().join("early");
        let late_path = directory.path().join("late");
        let early = clone_repository(&remote_path, &early_path);
        let late = clone_repository(&remote_path, &late_path);

        let early_oid = managed_commit_at(&early, "graph/shared.md", b"early", 2_000_000_100);
        let late_oid = managed_commit_at(&late, "graph/shared.md", b"late", 2_000_000_200);
        sync_repository(&late_path, RepositoryKind::Team).unwrap();
        sync_repository(&early_path, RepositoryKind::Team).unwrap();
        let merged_oid = early.head().unwrap().target().unwrap();
        assert_eq!(head_file(&early, "graph/shared.md"), b"late");
        assert!(early.graph_descendant_of(merged_oid, early_oid).unwrap());
        assert!(early.graph_descendant_of(merged_oid, late_oid).unwrap());

        let older_path = directory.path().join("older");
        let newer_path = directory.path().join("newer");
        let older = clone_repository(&remote_path, &older_path);
        let newer = clone_repository(&remote_path, &newer_path);
        managed_commit_at(&older, "graph/shared.md", b"older", 2_000_000_300);
        managed_commit_at(&newer, "graph/shared.md", b"newer", 2_000_000_400);
        sync_repository(&older_path, RepositoryKind::Team).unwrap();
        sync_repository(&newer_path, RepositoryKind::Team).unwrap();
        assert_eq!(head_file(&newer, "graph/shared.md"), b"newer");
    }

    #[test]
    fn project_home_sync_preserves_context_and_both_canvas_versions() {
        let directory = tempfile::TempDir::new().unwrap();
        let remote_path = remote_fixture(directory.path());
        let seed_path = directory.path().join("seed-home");
        let seed = clone_repository(&remote_path, &seed_path);
        let source = |body: &str, canvas: &str| {
            format!("---\nkind: project\ntitle: Atlas\nhome:\n  canvas: {canvas}\n---\n{body}")
        };
        managed_commit_at(
            &seed,
            "graph/atlas.md",
            source("Context", "Old").as_bytes(),
            2_000_000_000,
        );
        sync_repository(&seed_path, RepositoryKind::Team).unwrap();
        let a_path = directory.path().join("home-a");
        let b_path = directory.path().join("home-b");
        let a = clone_repository(&remote_path, &a_path);
        let b = clone_repository(&remote_path, &b_path);
        let a_oid = managed_commit_at(
            &a,
            "graph/atlas.md",
            source("New context", "Local canvas").as_bytes(),
            2_000_000_100,
        );
        let b_oid = managed_commit_at(
            &b,
            "graph/atlas.md",
            source("Context", "Remote canvas").as_bytes(),
            2_000_000_200,
        );
        sync_repository(&b_path, RepositoryKind::Team).unwrap();
        sync_repository(&a_path, RepositoryKind::Team).unwrap();
        let merged = String::from_utf8(head_file(&a, "graph/atlas.md")).unwrap();
        assert!(merged.contains("New context"));
        assert!(merged.contains("Remote canvas"));
        let head = a.head().unwrap().target().unwrap();
        assert!(a.graph_descendant_of(head, a_oid).unwrap());
        assert!(a.graph_descendant_of(head, b_oid).unwrap());
    }

    #[test]
    fn batching_deadlines_and_activation_keep_young_changes_uncommitted() {
        let now = UNIX_EPOCH + Duration::from_secs(10_000);
        let mut track = Track::new(RepositoryKind::Team);
        track.first_change = Some(now - Duration::from_secs(60));
        track.last_change = Some(now - Duration::from_secs(60));
        track.last_fetch = Some(now);

        assert_eq!(due_actions(&track, true, false, now), (false, false));
        assert!(!activation_requires_publish(true, true));

        track.last_change = Some(now - Duration::from_secs(IDLE_BATCH_SECONDS));
        assert_eq!(due_actions(&track, true, false, now), (true, false));

        track.first_change = Some(now - Duration::from_secs(MAX_BATCH_SECONDS));
        track.last_change = Some(now - Duration::from_secs(1));
        assert_eq!(due_actions(&track, true, false, now), (true, false));
        assert!(activation_requires_publish(false, true));
    }

    #[test]
    fn binary_probe_accepts_multibyte_utf8_crossing_boundary() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.md");
        let mut bytes = vec![b'a'; 8190];
        bytes.extend_from_slice("🚀 continued".as_bytes());
        fs::write(&path, &bytes).unwrap();
        assert!(!is_binary_file(&path).unwrap());

        let invalid = directory.path().join("short-invalid.bin");
        fs::write(&invalid, [b'a', 0xf0, 0x9f]).unwrap();
        assert!(is_binary_file(&invalid).unwrap());
    }

    #[test]
    fn record_result_never_reregisters_disabled_project_and_updates_active_track() {
        let directory = tempfile::tempdir().unwrap();
        let repo = Repository::init(directory.path()).unwrap();
        commit(&repo, "notes.md", b"initial", "initial");

        let runtime = ManagedGitRuntime::default();
        let root = canonical_or_original(directory.path().to_path_buf());
        runtime.register(root.clone(), RepositoryKind::Project);
        runtime.record_result(
            None,
            &root,
            RepositoryKind::Project,
            SystemTime::now(),
            Err("non-transient sync error".into()),
            false,
        );
        let errored = runtime.status(&root, RepositoryKind::Project).unwrap();
        assert_eq!(errored.state, "error");
        assert_eq!(errored.error.as_deref(), Some("non-transient sync error"));
        assert!(errored.last_synced_at.is_none());

        // Manual sync recording Ok(()) clears stale errors and sets last_synced_at.
        runtime.record_result(
            None,
            &root,
            RepositoryKind::Project,
            SystemTime::now(),
            Ok(()),
            true,
        );
        let recovered = runtime.status(&root, RepositoryKind::Project).unwrap();
        assert_eq!(recovered.state, "synced");
        assert!(recovered.error.is_none());
        assert!(recovered.last_synced_at.is_some());

        // Unregistering prevents an in-flight completion from re-registering the track.
        runtime.unregister(&root);
        runtime.record_result(
            None,
            &root,
            RepositoryKind::Project,
            SystemTime::now(),
            Ok(()),
            true,
        );
        assert!(!runtime.tracks.lock().unwrap().contains_key(&root));
    }

    #[test]
    fn tick_guard_resets_running_flag_even_on_panic() {
        let running = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&running);
        let panicked = std::panic::catch_unwind(move || {
            let _guard = TickGuard(flag);
            panic!("simulated tick panic");
        });
        assert!(panicked.is_err());
        assert!(!running.load(Ordering::SeqCst));
    }
}

#[cfg(all(test, unix))]
mod login_process_tests {
    use super::*;

    #[tokio::test]
    async fn github_login_reports_success_and_failure() {
        let mut success = tokio::process::Command::new("/bin/sh");
        success.args(["-c", "exit 0"]);
        run_github_login(success).await.unwrap();
        let mut failure = tokio::process::Command::new("/bin/sh");
        failure.args(["-c", "echo test-login-failure >&2; exit 1"]);
        assert!(run_github_login(failure)
            .await
            .unwrap_err()
            .contains("GitHub sign-in did not finish"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn desktop_login_opens_only_the_github_device_page() {
        let prompt = "Open this URL to continue in your web browser: ";
        let make_command = |url: &str| {
            let mut command = tokio::process::Command::new("/bin/sh");
            command.args([
                "-c",
                "echo '! First copy your one-time code: TEST-CODE' >&2; echo \"$1\" >&2",
                "test-login",
                &format!("{prompt}{url}"),
            ]);
            command
        };
        let mut opened = false;
        run_github_login_with(make_command(GITHUB_DEVICE_URL), |code| {
            assert_eq!(code, Some("TEST-CODE"));
            opened = true;
            Ok(())
        })
        .await
        .unwrap();
        assert!(opened);
        let invalid = run_github_login_with(make_command("https://example.org/"), |_| {
            panic!("unexpected URL")
        })
        .await;
        assert!(invalid.is_err());
    }

    #[test]
    #[ignore = "read-only check against a small public GitHub repository"]
    fn public_github_clone_and_fetch() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("download");
        clone_new_project("https://github.com/octocat/Hello-World.git", &root).unwrap();
        let repo = Repository::open(&root).unwrap();
        assert!(root.join("README").is_file());
        fetch_origin(&repo).unwrap();
    }

    #[tokio::test]
    async fn cancelling_github_login_terminates_the_child() {
        let directory = tempfile::tempdir().unwrap();
        let pid_path = directory.path().join("pid");
        let mut command = tokio::process::Command::new("/bin/sh");
        command
            .args(["-c", "echo $$ > \"$1\"; exec sleep 30", "test-login"])
            .arg(&pid_path);
        let task = tokio::spawn(run_github_login(command));
        let pid: i32 = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(value) = std::fs::read_to_string(&pid_path) {
                    if let Ok(pid) = value.trim().parse() {
                        break pid;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Test login did not start");
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        tokio::time::timeout(Duration::from_secs(5), async {
            // kill(pid, 0) checks existence; it sends no signal.
            while unsafe { libc::kill(pid, 0) } == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Cancelled login child is still running");
    }
}
