//! Stable workspace identity and its optional semantic Project association.
//!
//! The descriptor travels with the folder. The registry is a rebuildable local
//! index that resolves semantic Project ids to paths available on this machine.

use crate::{
    ai_models::app_config_dir,
    persistence::{
        load_json_optional_quarantining, write_bytes_atomic, write_json_atomic, QuarantinedLoad,
    },
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::{Mutex, MutexGuard},
};
use uuid::Uuid;

const DESCRIPTOR_VERSION: u32 = 1;
const DESCRIPTOR_RELATIVE_PATH: &str = ".mimir/workspace.toml";
const REGISTRY_FILE: &str = "workspaces.json";

static WORKSPACE_IO: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkspaceGraphScope {
    #[default]
    Team,
    Workspace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConfig {
    #[serde(default = "descriptor_version")]
    pub version: u32,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "project")]
    pub project_id: Option<String>,
    #[serde(default, rename = "graphScope")]
    pub graph_scope: WorkspaceGraphScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConfigDraft {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default, rename = "project")]
    pub project_id: Option<String>,
    #[serde(default, rename = "graphScope")]
    pub graph_scope: WorkspaceGraphScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalWorkspaceRef {
    pub id: String,
    pub name: String,
    pub path: String,
    pub graph_scope: WorkspaceGraphScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryEntry {
    id: String,
    name: String,
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
    graph_scope: WorkspaceGraphScope,
    last_seen: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct WorkspaceRegistry {
    #[serde(default)]
    workspaces: Vec<RegistryEntry>,
}

fn descriptor_version() -> u32 {
    DESCRIPTOR_VERSION
}

fn lock_workspace_io() -> MutexGuard<'static, ()> {
    WORKSPACE_IO
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn canonical_workspace(path: impl AsRef<Path>) -> Result<PathBuf, String> {
    let raw = path.as_ref();
    let canonical = fs::canonicalize(raw)
        .map_err(|error| format!("Could not resolve workspace '{}': {error}", raw.display()))?;
    if !canonical.is_dir() {
        return Err(format!(
            "Workspace is not a directory: {}",
            canonical.display()
        ));
    }
    Ok(canonical)
}

fn descriptor_path(workspace: &Path) -> PathBuf {
    workspace.join(DESCRIPTOR_RELATIVE_PATH)
}

fn registry_path() -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join(REGISTRY_FILE))
}

pub(crate) fn load_descriptor_at(workspace: &Path) -> Result<Option<WorkspaceConfig>, String> {
    let path = checked_descriptor_path(workspace)?;
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    let config: WorkspaceConfig = toml::from_str(&raw).map_err(|error| {
        format!(
            "Invalid workspace configuration '{}': {error}",
            path.display()
        )
    })?;
    validate_config(&config)?;
    Ok(Some(config))
}

fn validate_config(config: &WorkspaceConfig) -> Result<(), String> {
    if config.version != DESCRIPTOR_VERSION {
        return Err(format!(
            "Unsupported workspace configuration version: {}",
            config.version
        ));
    }
    if config.id.trim().is_empty() {
        return Err("Workspace id must not be empty.".into());
    }
    if config
        .project_id
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        return Err("Workspace Project id must not be empty.".into());
    }
    Ok(())
}

fn checked_descriptor_path(workspace: &Path) -> Result<PathBuf, String> {
    let path = descriptor_path(workspace);
    for candidate in [workspace.join(".mimir"), path.clone()] {
        match fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.is_symlink() => {
                let target = fs::canonicalize(&candidate).map_err(|e| e.to_string())?;
                if !target.starts_with(fs::canonicalize(workspace).map_err(|e| e.to_string())?) {
                    return Err(
                        "Workspace configuration points outside the selected folder.".into(),
                    );
                }
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(path)
}

fn write_descriptor_at(workspace: &Path, config: &WorkspaceConfig) -> Result<(), String> {
    let path = checked_descriptor_path(workspace)?;
    let raw = toml::to_string_pretty(config)
        .map_err(|error| format!("Could not serialize workspace configuration: {error}"))?;
    write_bytes_atomic(&path, raw.as_bytes())
        .map_err(|error| format!("Could not write {}: {error}", path.display()))
}

fn load_registry_at(path: &Path) -> Result<WorkspaceRegistry, String> {
    match load_json_optional_quarantining::<WorkspaceRegistry>(path)
        .map_err(|error| error.to_string())?
    {
        QuarantinedLoad::Loaded(registry) => Ok(registry),
        QuarantinedLoad::Missing => Ok(WorkspaceRegistry::default()),
        QuarantinedLoad::Quarantined { path, reason } => {
            eprintln!(
                "[workspace_config] Invalid registry moved to {}: {reason}",
                path.display()
            );
            Ok(WorkspaceRegistry::default())
        }
    }
}

fn register_at(
    registry_path: &Path,
    workspace: &Path,
    config: &WorkspaceConfig,
) -> Result<(), String> {
    let mut registry = load_registry_at(registry_path)?;
    let path = workspace.to_string_lossy().into_owned();
    let name = workspace
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("Workspace")
        .to_string();
    let entry = RegistryEntry {
        id: config.id.clone(),
        name,
        path: path.clone(),
        project_id: config.project_id.clone(),
        graph_scope: config.graph_scope,
        last_seen: Utc::now().to_rfc3339(),
    };
    registry.workspaces.retain(|candidate| {
        candidate.path != path && (candidate.id != config.id || Path::new(&candidate.path).is_dir())
    });
    registry.workspaces.push(entry);
    registry
        .workspaces
        .sort_by(|left, right| right.last_seen.cmp(&left.last_seen));
    write_json_atomic(registry_path, &registry).map_err(|error| error.to_string())
}

fn load_and_register_at(
    workspace: &Path,
    registry_path: &Path,
) -> Result<Option<WorkspaceConfig>, String> {
    let config = load_descriptor_at(workspace)?;
    if let Some(config) = &config {
        register_at(registry_path, workspace, config)?;
    }
    Ok(config)
}

fn save_at(
    workspace: &Path,
    registry_path: &Path,
    draft: WorkspaceConfigDraft,
) -> Result<WorkspaceConfig, String> {
    let existing = load_descriptor_at(workspace)?;
    let project_id = draft
        .project_id
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let id = draft
        .id
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| existing.as_ref().map(|config| config.id.clone()))
        .unwrap_or_else(|| format!("ws-{}", Uuid::new_v4().simple()));
    let config = WorkspaceConfig {
        version: DESCRIPTOR_VERSION,
        id,
        project_id,
        graph_scope: draft.graph_scope,
    };
    validate_config(&config)?;
    write_descriptor_at(workspace, &config)?;
    register_at(registry_path, workspace, &config)?;
    Ok(config)
}

pub fn load_workspace_config(path: impl AsRef<Path>) -> Result<Option<WorkspaceConfig>, String> {
    let _guard = lock_workspace_io();
    let workspace = canonical_workspace(path)?;
    load_and_register_at(&workspace, &registry_path()?)
}

pub fn read_workspace_config(path: impl AsRef<Path>) -> Result<Option<WorkspaceConfig>, String> {
    let _guard = lock_workspace_io();
    let workspace = canonical_workspace(path)?;
    load_descriptor_at(&workspace)
}

pub fn local_workspace_refs(project_id: &str) -> Result<Vec<LocalWorkspaceRef>, String> {
    let _guard = lock_workspace_io();
    local_workspace_refs_at(Path::new(&registry_path()?), project_id)
}

fn local_workspace_refs_at(
    registry_path: &Path,
    project_id: &str,
) -> Result<Vec<LocalWorkspaceRef>, String> {
    let registry = load_registry_at(registry_path)?;
    let mut refs = Vec::new();
    for entry in registry
        .workspaces
        .into_iter()
        .filter(|entry| entry.project_id.as_deref() == Some(project_id))
    {
        let workspace = PathBuf::from(&entry.path);
        if !workspace.is_dir() {
            continue;
        }
        let Ok(Some(config)) = load_descriptor_at(&workspace) else {
            continue;
        };
        if config.id != entry.id || config.project_id.as_deref() != Some(project_id) {
            continue;
        }
        refs.push(LocalWorkspaceRef {
            id: config.id,
            name: entry.name,
            path: entry.path,
            graph_scope: config.graph_scope,
        });
    }
    refs.sort_by(|left, right| left.name.cmp(&right.name).then(left.path.cmp(&right.path)));
    refs.dedup_by(|left, right| left.path == right.path);
    Ok(refs)
}

pub fn enrich_graph_result(tool: &str, value: &mut Value) {
    match tool {
        "graph.get" => enrich_project_value(value),
        "graph.find" => {
            if let Some(items) = value.get_mut("items").and_then(Value::as_array_mut) {
                for item in items {
                    enrich_project_value(item);
                }
            }
        }
        "graph.context" => {
            if let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) {
                for node in nodes {
                    enrich_project_value(node);
                }
            }
        }
        _ => {}
    }
}

fn enrich_project_value(value: &mut Value) {
    if value.get("kind").and_then(Value::as_str) != Some("project") {
        return;
    }
    let Some(id) = value.get("id").and_then(Value::as_str) else {
        return;
    };
    let Ok(refs) = local_workspace_refs(id) else {
        return;
    };
    if refs.is_empty() {
        return;
    }
    if let Some(object) = value.as_object_mut() {
        if let Ok(serialized) = serde_json::to_value(refs) {
            object.insert("localWorkspaces".into(), serialized);
        }
    }
}

#[tauri::command]
pub fn workspace_config_load(workspace: String) -> Result<Option<WorkspaceConfig>, String> {
    load_workspace_config(workspace)
}

#[tauri::command]
pub fn workspace_config_save(
    workspace: String,
    config: WorkspaceConfigDraft,
) -> Result<WorkspaceConfig, String> {
    let _guard = lock_workspace_io();
    let workspace = canonical_workspace(workspace)?;
    save_at(&workspace, &registry_path()?, config)
}

#[tauri::command]
pub fn workspace_project_paths(project_id: String) -> Result<Vec<LocalWorkspaceRef>, String> {
    local_workspace_refs(project_id.trim())
}

/// Resolves a graph-authored relative file path to an absolute path on this
/// machine. Project-linked local workspaces win; the open workspace is the
/// fallback. Paths that escape the root are rejected, never resolved.
#[tauri::command]
pub fn workspace_project_file_resolve(
    project_id: Option<String>,
    scope_id: Option<String>,
    relative_path: String,
    fallback_workspace: Option<String>,
) -> Result<Option<String>, String> {
    if scope_id.as_deref() == Some("team:main") {
        return team_file_resolve_at(
            crate::managed_git::team_scope_root()?.as_deref(),
            &relative_path,
        );
    }
    workspace_project_file_resolve_at(
        &registry_path()?,
        project_id.as_deref(),
        &relative_path,
        fallback_workspace.as_deref(),
    )
}

fn team_file_resolve_at(
    team_root: Option<&Path>,
    relative_path: &str,
) -> Result<Option<String>, String> {
    let relative = normalized_relative_path(relative_path)?;
    let Some(root) = team_root else {
        return Ok(None);
    };
    let candidate = root.join(relative);
    if !candidate.exists() {
        return Ok(None);
    }
    let canonical_root = fs::canonicalize(root)
        .map_err(|error| format!("Could not resolve the Team location: {error}"))?;
    let canonical_candidate = fs::canonicalize(&candidate)
        .map_err(|error| format!("Could not resolve the Team file: {error}"))?;
    if !canonical_candidate.starts_with(&canonical_root) {
        return Err(format!(
            "Path escapes the Team location: {}",
            relative_path.trim()
        ));
    }
    Ok(Some(canonical_candidate.to_string_lossy().into_owned()))
}

fn normalized_relative_path(value: &str) -> Result<&Path, String> {
    let relative = value.trim();
    if relative.is_empty() {
        return Err("A relative path is required.".to_string());
    }
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!("Path escapes its managed root: {relative}"));
    }
    Ok(path)
}

fn workspace_project_file_resolve_at(
    registry_path: &Path,
    project_id: Option<&str>,
    relative_path: &str,
    fallback_workspace: Option<&str>,
) -> Result<Option<String>, String> {
    let relative = relative_path.trim();
    if relative.is_empty() {
        return Err("A relative path is required.".to_string());
    }
    let path = Path::new(relative);
    if path.is_absolute() {
        return Err("An absolute path does not need resolution.".to_string());
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!("Path escapes the workspace root: {relative}"));
    }
    let mut roots = Vec::new();
    if let Some(project_id) = project_id.map(str::trim).filter(|value| !value.is_empty()) {
        let _guard = lock_workspace_io();
        roots.extend(
            local_workspace_refs_at(registry_path, project_id)?
                .into_iter()
                .map(|reference| PathBuf::from(reference.path)),
        );
    }
    if let Some(workspace) = fallback_workspace
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        roots.push(PathBuf::from(workspace));
    }
    for root in roots {
        let candidate = root.join(path);
        if candidate.exists() {
            return Ok(Some(candidate.to_string_lossy().into_owned()));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[cfg(unix)]
    #[test]
    fn descriptor_cannot_be_saved_through_a_link_to_another_folder() {
        let workspace = tempdir().unwrap();
        let other = tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), workspace.path().join(".mimir")).unwrap();
        let result = save_at(
            workspace.path(),
            &other.path().join("registry.json"),
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("example".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        );
        assert!(result.unwrap_err().contains("outside the selected folder"));
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    }

    #[test]
    fn descriptor_round_trips_and_registry_resolves_the_project() {
        let root = tempdir().unwrap();
        let workspace = root.path().join("Vandage model");
        fs::create_dir(&workspace).unwrap();
        let registry = root.path().join("workspaces.json");
        let saved = save_at(
            &workspace,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("vandage-engagement".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();

        assert!(saved.id.starts_with("ws-"));
        assert_eq!(load_descriptor_at(&workspace).unwrap(), Some(saved.clone()));
        assert_eq!(
            local_workspace_refs_at(&registry, "vandage-engagement").unwrap(),
            vec![LocalWorkspaceRef {
                id: saved.id,
                name: "Vandage model".into(),
                path: workspace.to_string_lossy().into_owned(),
                graph_scope: WorkspaceGraphScope::Team,
            }]
        );
    }

    #[test]
    fn saving_again_preserves_identity_and_updates_the_link() {
        let root = tempdir().unwrap();
        let workspace = root.path().join("work");
        fs::create_dir(&workspace).unwrap();
        let registry = root.path().join("workspaces.json");
        let first = save_at(
            &workspace,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: None,
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();
        let second = save_at(
            &workspace,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("project-alpha".into()),
                graph_scope: WorkspaceGraphScope::Workspace,
            },
        )
        .unwrap();

        assert_eq!(second.id, first.id);
        assert_eq!(second.project_id.as_deref(), Some("project-alpha"));
        assert_eq!(second.graph_scope, WorkspaceGraphScope::Workspace);
        assert!(local_workspace_refs_at(&registry, "missing")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn stale_registry_entries_are_not_returned() {
        let root = tempdir().unwrap();
        let workspace = root.path().join("gone");
        fs::create_dir(&workspace).unwrap();
        let registry = root.path().join("workspaces.json");
        save_at(
            &workspace,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("project-alpha".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();
        fs::remove_dir_all(&workspace).unwrap();

        assert!(local_workspace_refs_at(&registry, "project-alpha")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_second_checkout_with_the_same_descriptor_keeps_both_local_paths() {
        let root = tempdir().unwrap();
        let registry = root.path().join("workspaces.json");
        for name in ["first", "second"] {
            let folder = root.path().join(name);
            fs::create_dir(&folder).unwrap();
            save_at(
                &folder,
                &registry,
                WorkspaceConfigDraft {
                    id: Some("ws-shared".into()),
                    project_id: Some("engagement".into()),
                    graph_scope: WorkspaceGraphScope::Team,
                },
            )
            .unwrap();
        }
        assert_eq!(
            local_workspace_refs_at(&registry, "engagement")
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn moved_workspace_replaces_its_old_registry_path() {
        let root = tempdir().unwrap();
        let original = root.path().join("original");
        let moved = root.path().join("moved");
        fs::create_dir(&original).unwrap();
        let registry = root.path().join("workspaces.json");
        let saved = save_at(
            &original,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("project-alpha".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();
        fs::rename(&original, &moved).unwrap();

        load_and_register_at(&moved, &registry).unwrap();

        let refs = local_workspace_refs_at(&registry, "project-alpha").unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].id, saved.id);
        assert_eq!(refs[0].path, moved.to_string_lossy());
    }

    #[test]
    fn project_file_resolve_prefers_project_workspaces_then_fallback() {
        let root = tempdir().unwrap();
        let linked = root.path().join("linked");
        let fallback = root.path().join("fallback");
        fs::create_dir(&linked).unwrap();
        fs::create_dir(&fallback).unwrap();
        let registry = root.path().join("workspaces.json");
        save_at(
            &linked,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("project-alpha".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();
        fs::write(fallback.join("only-fallback.md"), "fallback").unwrap();
        fs::write(linked.join("evidence.md"), "linked").unwrap();

        assert_eq!(
            workspace_project_file_resolve_at(
                &registry,
                Some("project-alpha"),
                "evidence.md",
                Some(fallback.to_str().unwrap()),
            )
            .unwrap(),
            Some(linked.join("evidence.md").to_string_lossy().into_owned())
        );
        assert_eq!(
            workspace_project_file_resolve_at(
                &registry,
                Some("project-alpha"),
                "only-fallback.md",
                Some(fallback.to_str().unwrap()),
            )
            .unwrap(),
            Some(
                fallback
                    .join("only-fallback.md")
                    .to_string_lossy()
                    .into_owned()
            )
        );
    }

    #[test]
    fn project_file_resolve_rejects_escaping_and_absolute_paths() {
        let root = tempdir().unwrap();
        let registry = root.path().join("workspaces.json");

        assert!(workspace_project_file_resolve_at(
            &registry,
            None,
            "../outside.md",
            Some(root.path().to_str().unwrap()),
        )
        .is_err());
        assert!(workspace_project_file_resolve_at(
            &registry,
            None,
            "/etc/passwd",
            Some(root.path().to_str().unwrap()),
        )
        .is_err());
        assert!(workspace_project_file_resolve_at(&registry, None, "  ", None).is_err());
    }

    #[test]
    fn project_file_resolve_returns_none_when_nowhere_contains_the_file() {
        let root = tempdir().unwrap();
        let workspace = root.path().join("work");
        fs::create_dir(&workspace).unwrap();
        let registry = root.path().join("workspaces.json");
        save_at(
            &workspace,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("project-alpha".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();

        assert_eq!(
            workspace_project_file_resolve_at(
                &registry,
                Some("project-alpha"),
                "missing.md",
                Some(workspace.to_str().unwrap()),
            )
            .unwrap(),
            None
        );
        assert_eq!(
            workspace_project_file_resolve_at(&registry, None, "missing.md", None).unwrap(),
            None
        );
    }

    #[test]
    fn team_file_resolve_never_falls_through_to_a_project_file() {
        let root = tempdir().unwrap();
        let team = root.path().join("team");
        let project = root.path().join("project");
        fs::create_dir_all(team.join("resources")).unwrap();
        fs::create_dir_all(project.join("resources")).unwrap();
        fs::write(project.join("resources/template.html"), "project").unwrap();

        assert_eq!(
            team_file_resolve_at(Some(&team), "resources/template.html").unwrap(),
            None
        );
        assert!(workspace_project_file_resolve_at(
            &root.path().join("workspaces.json"),
            None,
            "resources/template.html",
            Some(project.to_str().unwrap()),
        )
        .unwrap()
        .is_some());
    }

    #[test]
    fn one_invalid_descriptor_does_not_hide_other_project_workspaces() {
        let root = tempdir().unwrap();
        let valid = root.path().join("valid");
        let invalid = root.path().join("invalid");
        fs::create_dir(&valid).unwrap();
        fs::create_dir(&invalid).unwrap();
        let registry = root.path().join("workspaces.json");
        save_at(
            &valid,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("project-alpha".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();
        let invalid_config = save_at(
            &invalid,
            &registry,
            WorkspaceConfigDraft {
                id: None,
                project_id: Some("project-alpha".into()),
                graph_scope: WorkspaceGraphScope::Team,
            },
        )
        .unwrap();
        fs::write(descriptor_path(&invalid), "not valid toml = [").unwrap();

        let refs = local_workspace_refs_at(&registry, "project-alpha").unwrap();
        assert_eq!(refs.len(), 1);
        assert_ne!(refs[0].id, invalid_config.id);
        assert_eq!(refs[0].path, valid.to_string_lossy());
    }
}
