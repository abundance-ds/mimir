//! Create project instructions once. Existing entries always belong to the user.

use crate::{
    business_graph::{is_valid_id, GraphRuntime, GraphScopeKind},
    workspace_config::{load_descriptor_at, WorkspaceConfig, WorkspaceGraphScope},
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};
use tauri::Manager;

const DEFAULT_TEMPLATE: &str = include_str!("../../src/shared/agents-starter.md");

#[derive(Debug, Serialize)]
pub struct InstructionsResult {
    created: bool,
}

fn workspace_root(workspace: &Path) -> Result<std::path::PathBuf, String> {
    if !workspace.is_absolute() {
        return Err("Workspace path must be absolute.".into());
    }
    let root = workspace
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("Workspace path must be a directory.".into());
    }
    Ok(root)
}

fn project_title(runtime: &GraphRuntime, root: &Path, config: &WorkspaceConfig) -> Option<String> {
    let id = config.project_id.as_ref()?;
    let scopes: BTreeSet<_> = runtime
        .open_result()
        .ok()?
        .scopes
        .into_iter()
        .filter(|scope| match config.graph_scope {
            WorkspaceGraphScope::Team => scope.kind == GraphScopeKind::Team,
            WorkspaceGraphScope::Workspace => {
                scope.kind == GraphScopeKind::Project && Path::new(&scope.root) == root
            }
        })
        .map(|scope| scope.id)
        .collect();
    // An empty scope set means all scopes to Graph. Never use it as a fallback.
    if scopes.is_empty() {
        return None;
    }
    runtime
        .link_targets(std::slice::from_ref(id), &scopes)
        .ok()?
        .into_iter()
        .find(|target| target.kind.as_deref() == Some("project"))?
        .title
}

fn markdown_label(value: &str) -> String {
    let mut result = String::new();
    for character in value.chars() {
        if character.is_whitespace() {
            result.push(' ');
            continue;
        }
        if character.is_ascii_punctuation() {
            result.push('\\');
        }
        result.push(character);
    }
    result
}

fn render_at(
    root: &Path,
    template: Option<&str>,
    runtime: Option<&GraphRuntime>,
) -> Result<String, String> {
    let template = template
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(DEFAULT_TEMPLATE);
    if !template.contains("{{project_name}}")
        && !template.contains("{{project_context}}")
        && !template.contains("{{organisation_context}}")
    {
        return Ok(template.to_string());
    }
    let config = load_descriptor_at(root)?;
    let title = config
        .as_ref()
        .and_then(|config| runtime.and_then(|runtime| project_title(runtime, root, config)));
    let folder = root
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("Project");
    let name = markdown_label(title.as_deref().unwrap_or(folder));
    let context = match config.and_then(|config| config.project_id) {
        Some(id) if is_valid_id(&id) => format!("- [{name}](mimir://graph/{id})"),
        Some(_) => return Err("The workspace Project link has an invalid id.".into()),
        None => String::new(),
    };
    // One pass: a title that contains template syntax must remain literal text.
    let organisation_context = runtime
        .and_then(crate::graph_identity::organisation)
        .map(|node| {
            format!(
                "- [{}](mimir://graph/{})",
                markdown_label(&node.title),
                node.id
            )
        })
        .unwrap_or_default();
    let fields =
        regex::Regex::new(r"\{\{(project_name|project_context|organisation_context)\}\}").unwrap();
    Ok(fields
        .replace_all(template, |captures: &regex::Captures<'_>| {
            match &captures[1] {
                "project_name" => name.as_str(),
                "organisation_context" => organisation_context.as_str(),
                _ => context.as_str(),
            }
        })
        .into_owned())
}

fn ensure_at(
    workspace: &Path,
    template: Option<&str>,
    runtime: Option<&GraphRuntime>,
) -> Result<InstructionsResult, String> {
    let root = workspace_root(workspace)?;
    let target = root.join("AGENTS.md");
    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_dir() => {
            return Err("AGENTS.md is a directory. Move it before creating instructions.".into());
        }
        Ok(_) => return Ok(InstructionsResult { created: false }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }

    let content = render_at(&root, template, runtime)?;
    let temporary = root.join(format!(".AGENTS.md.{}.tmp", uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| error.to_string())?;
    // Publish only complete contents. A hard link fails if any entry already
    // occupies the target, including a dangling symlink or a concurrent writer.
    let result = (|| {
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        match fs::hard_link(&temporary, &target) {
            Ok(()) => Ok(InstructionsResult { created: true }),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Ok(InstructionsResult { created: false })
            }
            Err(error) => Err(error),
        }
    })();
    drop(file);
    if let Err(error) = fs::remove_file(&temporary) {
        log::warn!("Could not remove instruction temporary file: {error}");
    }
    result.map_err(|error: io::Error| error.to_string())
}

#[tauri::command]
pub async fn workspace_agents_ensure(
    app: tauri::AppHandle,
    workspace: String,
    template: Option<String>,
) -> Result<InstructionsResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        ensure_at(
            Path::new(&workspace),
            template.as_deref(),
            Some(&app.state::<GraphRuntime>()),
        )
    })
    .await
    .map_err(|error| format!("Instruction creation task failed: {error}"))?
}

#[tauri::command]
pub async fn workspace_agents_render(
    app: tauri::AppHandle,
    workspace: String,
    template: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = workspace_root(Path::new(&workspace))?;
        render_at(
            &root,
            template.as_deref(),
            Some(&app.state::<GraphRuntime>()),
        )
    })
    .await
    .map_err(|error| format!("Instruction template task failed: {error}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::business_graph::GraphSourceRoot;
    use tempfile::tempdir;

    fn link_project(root: &Path, scope: &str) {
        fs::create_dir_all(root.join(".mimir")).unwrap();
        fs::write(root.join(".mimir/workspace.toml"), format!(
            "version = 1\nid = 'workspace-test'\nproject = 'project-alpha'\ngraphScope = '{scope}'\n"
        )).unwrap();
    }

    #[test]
    fn renders_folder_and_missing_project_without_writing_files() {
        let temporary = tempdir().unwrap();
        let root = temporary.path().join("Example");
        fs::create_dir(&root).unwrap();
        let text = render_at(&root, None, None).unwrap();
        assert!(text.starts_with("# Example\n"));
        assert!(!text.contains("{{"));
        assert!(!text.contains("](mimir://graph/"));
        assert!(!root.join("AGENTS.md").exists());
        link_project(&root, "team");
        let text = render_at(&root, None, None).unwrap();
        assert!(text.contains("- [Example](mimir://graph/project-alpha)"));
        assert!(!root.join("AGENTS.md").exists());
    }

    #[test]
    fn organisation_template_links_the_shared_company_without_copying_its_body() {
        let root = tempdir().unwrap();
        let team = tempdir().unwrap();
        fs::create_dir(team.path().join("graph")).unwrap();
        fs::write(
            team.path().join("mimir-team.toml"),
            "version = 1\nname = 'Team'\norganisation = 'abundance'\n",
        )
        .unwrap();
        fs::write(
            team.path().join("graph/abundance.md"),
            "---\nkind: company\ntitle: 'Abundance [DS]'\n---\nPrivate company body\n",
        )
        .unwrap();
        let graph = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
            "team:main",
            GraphScopeKind::Team,
            team.path(),
        )]);
        let text = render_at(root.path(), None, Some(&graph)).unwrap();
        assert!(text.contains(
            "## Organisational context\n\n- [Abundance \\[DS\\]](mimir://graph/abundance)"
        ));
        assert!(!text.contains("Private company body"));
        assert!(!text.contains("{{organisation_context}}"));
        fs::write(root.path().join("AGENTS.md"), "My existing instructions").unwrap();
        assert!(!ensure_at(root.path(), None, Some(&graph)).unwrap().created);
        assert_eq!(
            fs::read_to_string(root.path().join("AGENTS.md")).unwrap(),
            "My existing instructions"
        );
    }

    #[test]
    fn resolves_project_titles_only_in_the_configured_scope_and_escapes_markdown() {
        let temporary = tempdir().unwrap();
        let root = workspace_root(temporary.path()).unwrap();
        let team = tempdir().unwrap();
        fs::create_dir(team.path().join("graph")).unwrap();
        fs::write(team.path().join("graph/project-alpha.md"),
            "---\nkind: project\ntitle: 'Alpha [team] {{project_context}}'\n---\nDo not copy this body.\n"
        ).unwrap();
        let runtime = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
            "team:test",
            GraphScopeKind::Team,
            team.path(),
        )]);
        link_project(&root, "team");
        let text = render_at(&root, None, Some(&runtime)).unwrap();
        assert!(text.starts_with("# Alpha \\[team\\] \\{\\{project\\_context\\}\\}\n"));
        assert!(text.contains("(mimir://graph/project-alpha)"));
        assert!(!text.contains("Do not copy this body"));
        link_project(&root, "workspace");
        let text = render_at(&root, None, Some(&runtime)).unwrap();
        assert!(!text.contains("Alpha"));
        assert!(text.contains("(mimir://graph/project-alpha)"));
    }

    #[test]
    fn unmounted_workspace_cannot_use_another_workspaces_project_title() {
        let first = tempdir().unwrap();
        let second = tempdir().unwrap();
        let root = workspace_root(first.path()).unwrap();
        fs::create_dir(root.join("graph")).unwrap();
        fs::write(
            root.join("graph/project-alpha.md"),
            "---\nkind: project\ntitle: Alpha\n---\n",
        )
        .unwrap();
        let runtime = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
            "project:test",
            GraphScopeKind::Project,
            &root,
        )]);
        link_project(&root, "workspace");
        link_project(second.path(), "workspace");
        assert!(render_at(&root, None, Some(&runtime))
            .unwrap()
            .starts_with("# Alpha\n"));
        assert!(!render_at(second.path(), None, Some(&runtime))
            .unwrap()
            .contains("Alpha"));
    }

    #[test]
    fn creates_default_and_custom_templates_without_replacing_existing_content() {
        let root = tempdir().unwrap();
        assert!(ensure_at(root.path(), None, None).unwrap().created);
        let target = root.path().join("AGENTS.md");
        let rendered_default = render_at(root.path(), None, None).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), rendered_default);
        assert!(
            !ensure_at(root.path(), Some("different"), None)
                .unwrap()
                .created
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), rendered_default);
        fs::remove_file(&target).unwrap();
        let custom = "# Project\n\nUse German.\n";
        assert!(ensure_at(root.path(), Some(custom), None).unwrap().created);
        assert_eq!(fs::read_to_string(&target).unwrap(), custom);
        fs::write(&target, "").unwrap();
        assert!(!ensure_at(root.path(), None, None).unwrap().created);
        assert_eq!(fs::read_to_string(&target).unwrap(), "");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn invalid_roots_and_directory_collisions_do_not_create_files() {
        let root = tempdir().unwrap();
        assert!(ensure_at(Path::new("relative"), None, None).is_err());
        assert!(ensure_at(&root.path().join("missing"), None, None).is_err());
        let target = root.path().join("AGENTS.md");
        fs::create_dir(&target).unwrap();
        assert!(ensure_at(root.path(), None, None).is_err());
        assert!(target.is_dir());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn concurrent_creation_publishes_exactly_one_complete_template() {
        let root = tempdir().unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let workers: Vec<_> = (0..8)
            .map(|i| {
                let path = root.path().to_path_buf();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    ensure_at(&path, Some(&format!("writer {i}\n")), None)
                        .unwrap()
                        .created
                })
            })
            .collect();
        assert_eq!(
            workers
                .into_iter()
                .filter_map(|worker| worker.join().unwrap().then_some(()))
                .count(),
            1
        );
        let text = fs::read_to_string(root.path().join("AGENTS.md")).unwrap();
        assert!((0..8).any(|i| text == format!("writer {i}\n")));
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn preserves_symlinks_including_broken_links_and_external_targets() {
        let root = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let external = outside.path().join("instructions");
        let target = root.path().join("AGENTS.md");
        std::os::unix::fs::symlink(&external, &target).unwrap();
        assert!(!ensure_at(root.path(), None, None).unwrap().created);
        assert!(!external.exists());
        fs::write(&external, "Keep this.").unwrap();
        assert!(!ensure_at(root.path(), None, None).unwrap().created);
        assert_eq!(fs::read_to_string(&external).unwrap(), "Keep this.");
        assert_eq!(fs::read_link(&target).unwrap(), external);
    }

    #[cfg(unix)]
    #[test]
    fn reports_write_failure_and_can_read_existing_instructions_in_read_only_roots() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let result = ensure_at(root.path(), None, None);
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        fs::write(root.path().join("AGENTS.md"), "Keep this.").unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let result = ensure_at(root.path(), None, None);
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!result.unwrap().created);
    }
}
