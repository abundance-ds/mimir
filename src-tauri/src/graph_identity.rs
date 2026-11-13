//! Person selection is local. The Team's organisation is a shared Company reference.
use crate::{
    business_graph::{is_valid_id, GraphNodeSummary, GraphQuery, GraphRuntime, GraphScopeKind},
    local_settings,
    managed_git::ManagedGitRuntime,
    persistence::write_bytes_atomic,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use tauri::{Emitter, Manager, State};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphIdentity {
    pub organisation_id: Option<String>,
    pub organisation: Option<GraphNodeSummary>,
    pub team_scope_id: Option<String>,
    pub team_revision: Option<String>,
    pub default_scope_id: Option<String>,
    pub people: Vec<GraphNodeSummary>,
    pub companies: Vec<GraphNodeSummary>,
    pub colleague_ids: Vec<String>,
    pub legacy_member_ids: Vec<String>,
}

fn manifest_at(root: &Path) -> Result<(toml::Value, String), String> {
    let raw = fs::read(root.join("mimir-team.toml")).map_err(|e| e.to_string())?;
    let text = std::str::from_utf8(&raw).map_err(|e| e.to_string())?;
    let manifest: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok((manifest, format!("{:x}", Sha256::digest(&raw))))
}

fn organisation_in(manifest: &toml::Value) -> Result<Option<String>, String> {
    match manifest.get("organisation") {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .filter(|id| is_valid_id(id))
            .map(|id| Some(id.to_string()))
            .ok_or_else(|| "The Team organisation reference is invalid.".into()),
    }
}

pub(crate) fn read_identity(
    graph: &GraphRuntime,
    local_organisation: Option<String>,
) -> Result<GraphIdentity, String> {
    let scopes = graph.open_result()?.scopes;
    let team = scopes
        .iter()
        .find(|scope| scope.kind == GraphScopeKind::Team);
    let (organisation_id, team_revision) = if let Some(team) = team {
        let (manifest, revision) = manifest_at(Path::new(&team.root))?;
        (organisation_in(&manifest)?, Some(revision))
    } else {
        (local_organisation, None)
    };
    // Never derive identity from the current UI filter or its first page.
    let mut catalog = Vec::new();
    loop {
        let page = graph.query(&GraphQuery {
            kinds: ["person".into(), "company".into()].into_iter().collect(),
            offset: catalog.len(),
            limit: 500,
            ..GraphQuery::default()
        })?;
        let finished = page.items.is_empty() || catalog.len() + page.items.len() >= page.total;
        catalog.extend(page.items);
        if finished {
            break;
        }
    }
    catalog.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    let people: Vec<_> = catalog
        .iter()
        .filter(|node| node.kind == "person")
        .cloned()
        .collect();
    let companies: Vec<_> = catalog
        .into_iter()
        .filter(|node| node.kind == "company" && team.is_none_or(|team| node.scope_id == team.id))
        .collect();
    let organisation = organisation_id
        .as_ref()
        .and_then(|id| companies.iter().find(|node| &node.id == id))
        .cloned();
    let colleague_ids: Vec<_> = people
        .iter()
        .filter(|person| {
            person.status.as_deref() != Some("former")
                && organisation.as_ref().is_some_and(|org| {
                    person
                        .relations
                        .iter()
                        .any(|edge| edge.relation == "works_at" && edge.target == org.id)
                })
        })
        .map(|person| person.id.clone())
        .collect();
    let legacy_member_ids = people
        .iter()
        .filter(|person| person.team_member && !colleague_ids.contains(&person.id))
        .map(|person| person.id.clone())
        .collect();
    Ok(GraphIdentity {
        organisation_id,
        organisation,
        team_scope_id: team.map(|scope| scope.id.clone()),
        team_revision,
        default_scope_id: team
            .or_else(|| {
                scopes
                    .iter()
                    .find(|scope| scope.kind == GraphScopeKind::Private)
            })
            .map(|scope| scope.id.clone()),
        people,
        companies,
        colleague_ids,
        legacy_member_ids,
    })
}

pub(crate) fn organisation(graph: &GraphRuntime) -> Option<GraphNodeSummary> {
    read_identity(
        graph,
        local_settings::graph_organisation_id().ok().flatten(),
    )
    .ok()?
    .organisation
}

pub(crate) fn self_person_id(graph: &GraphRuntime) -> Option<String> {
    let id = local_settings::graph_self_person_id().ok().flatten()?;
    graph
        .get(&id)
        .ok()
        .flatten()
        .filter(|node| node.kind == "person")
        .map(|node| node.id)
}

#[tauri::command]
pub async fn graph_identity(app: tauri::AppHandle) -> Result<GraphIdentity, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let graph = app.state::<GraphRuntime>();
        graph.ensure_identity_scopes(&app)?;
        read_identity(&graph, local_settings::graph_organisation_id()?)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganisationUpdate {
    pub organisation_id: Option<String>,
    pub expected_revision: String,
}

fn update_manifest(root: &Path, request: &OrganisationUpdate) -> Result<(), String> {
    let (mut manifest, revision) = manifest_at(root)?;
    if revision != request.expected_revision {
        return Err("Team settings changed. Reload and try again.".into());
    }
    let table = manifest.as_table_mut().ok_or("Invalid Team settings.")?;
    match &request.organisation_id {
        Some(id) if is_valid_id(id) => {
            table.insert("organisation".into(), toml::Value::String(id.clone()));
        }
        Some(_) => return Err("Invalid organisation reference.".into()),
        None => {
            table.remove("organisation");
        }
    }
    let raw = toml::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write_bytes_atomic(&root.join("mimir-team.toml"), raw.as_bytes()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn graph_set_organisation(
    app: tauri::AppHandle,
    graph: State<'_, GraphRuntime>,
    git: State<'_, ManagedGitRuntime>,
    request: OrganisationUpdate,
) -> Result<(), String> {
    let root = crate::managed_git::team_scope_root()?
        .ok_or("Connect a Team before changing its organisation.")?;
    git.with_repository_lock(&root, || {
        let identity = read_identity(&graph, None)?;
        if identity.team_scope_id.is_none() {
            return Err("The Team Graph is not available.".into());
        }
        if let Some(id) = &request.organisation_id {
            if !identity.companies.iter().any(|company| &company.id == id) {
                return Err("Select a Company in the Team Graph.".into());
            }
        }
        update_manifest(&root, &request)
    })?;
    let _ = app.emit("mimir://identity-changed", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::business_graph::{GraphNodeCreate, GraphRelation, GraphSourceRoot};
    use tempfile::tempdir;

    #[test]
    fn colleagues_use_shared_relations_and_ignore_legacy_flags() {
        let dir = tempdir().unwrap();
        let team = dir.path().join("team");
        fs::create_dir_all(team.join("graph")).unwrap();
        fs::write(
            team.join("mimir-team.toml"),
            "version = 1\nname = 'Team'\norganisation = 'abundance'\n",
        )
        .unwrap();
        let graph = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
            "team:main",
            GraphScopeKind::Team,
            &team,
        )]);
        for (id, kind) in [
            ("abundance", "company"),
            ("client", "company"),
            ("paul", "person"),
            ("colleague", "person"),
            ("external", "person"),
        ] {
            graph
                .create(GraphNodeCreate {
                    id: Some(id.into()),
                    kind: kind.into(),
                    title: id.into(),
                    relations: if ["paul", "colleague"].contains(&id) {
                        vec![GraphRelation {
                            relation: "works_at".into(),
                            target: "abundance".into(),
                            legacy: false,
                        }]
                    } else {
                        vec![]
                    },
                    properties: if id == "external" {
                        serde_json::from_value(serde_json::json!({"teamMember":true})).unwrap()
                    } else {
                        Default::default()
                    },
                    ..GraphNodeCreate::default()
                })
                .unwrap();
        }
        let identity = read_identity(&graph, Some("client".into())).unwrap();
        assert_eq!(identity.organisation_id.as_deref(), Some("abundance"));
        assert_eq!(identity.colleague_ids, ["colleague", "paul"]);
        assert_eq!(identity.legacy_member_ids, ["external"]);
    }

    #[test]
    fn team_changes_preserve_other_fields_and_reject_stale_writes() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("mimir-team.toml"),
            "version = 1\nname = 'Team'\ncustom = 'keep'\n",
        )
        .unwrap();
        let (_, revision) = manifest_at(dir.path()).unwrap();
        let request = OrganisationUpdate {
            organisation_id: Some("abundance".into()),
            expected_revision: revision,
        };
        update_manifest(dir.path(), &request).unwrap();
        let (manifest, _) = manifest_at(dir.path()).unwrap();
        assert_eq!(manifest["custom"].as_str(), Some("keep"));
        assert_eq!(
            organisation_in(&manifest).unwrap().as_deref(),
            Some("abundance")
        );
        assert!(update_manifest(dir.path(), &request)
            .unwrap_err()
            .contains("changed"));
    }

    #[test]
    fn personal_identity_reads_beyond_one_page_and_missing_targets_are_empty() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("graph")).unwrap();
        for index in 0..501 {
            fs::write(
                dir.path().join(format!("graph/person-{index}.md")),
                format!("---\nkind: person\ntitle: Person {index}\n---\n"),
            )
            .unwrap();
        }
        fs::write(
            dir.path().join("graph/abundance.md"),
            "---\nkind: company\ntitle: Abundance DS\n---\n",
        )
        .unwrap();
        let graph = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
            "private",
            GraphScopeKind::Private,
            dir.path(),
        )]);
        let identity = read_identity(&graph, Some("abundance".into())).unwrap();
        assert_eq!(identity.people.len(), 501);
        assert!(identity.team_scope_id.is_none());
        assert_eq!(identity.organisation.unwrap().id, "abundance");
        let identity = read_identity(&graph, Some("deleted-company".into())).unwrap();
        assert_eq!(identity.organisation_id.as_deref(), Some("deleted-company"));
        assert!(identity.organisation.is_none());
        assert!(identity.colleague_ids.is_empty());
    }

    #[test]
    fn former_people_and_private_companies_do_not_become_team_identity() {
        let team = tempdir().unwrap();
        let private = tempdir().unwrap();
        fs::create_dir(team.path().join("graph")).unwrap();
        fs::create_dir(private.path().join("graph")).unwrap();
        fs::write(
            team.path().join("mimir-team.toml"),
            "version = 1\nname = 'Team'\norganisation = 'abundance'\n",
        )
        .unwrap();
        fs::write(
            team.path().join("graph/abundance.md"),
            "---\nkind: company\ntitle: Abundance DS\n---\n",
        )
        .unwrap();
        fs::write(
            private.path().join("graph/private-company.md"),
            "---\nkind: company\ntitle: Private\n---\n",
        )
        .unwrap();
        let graph = GraphRuntime::from_roots(vec![
            GraphSourceRoot::new("team:main", GraphScopeKind::Team, team.path()),
            GraphSourceRoot::new("private", GraphScopeKind::Private, private.path()),
        ]);
        graph
            .create(GraphNodeCreate {
                id: Some("former".into()),
                kind: "person".into(),
                title: "Former".into(),
                scope_id: Some("team:main".into()),
                relations: vec![GraphRelation {
                    relation: "works_at".into(),
                    target: "abundance".into(),
                    legacy: false,
                }],
                properties: serde_json::from_value(serde_json::json!({"status":"former"})).unwrap(),
                ..GraphNodeCreate::default()
            })
            .unwrap();
        let identity = read_identity(&graph, None).unwrap();
        assert!(identity.colleague_ids.is_empty());
        assert_eq!(identity.companies.len(), 1);
        let (_, revision) = manifest_at(team.path()).unwrap();
        update_manifest(
            team.path(),
            &OrganisationUpdate {
                organisation_id: None,
                expected_revision: revision,
            },
        )
        .unwrap();
        assert!(read_identity(&graph, Some("private-company".into()))
            .unwrap()
            .organisation
            .is_none());
    }
}
