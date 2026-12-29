use super::{
    add_private_scope_warning, execute_native_tool, native_tool_definitions, PRIVATE_SCOPE_WARNING,
};
use crate::business_graph::{GraphRuntime, GraphScopeKind, GraphSourceRoot};
use crate::tool_registry::{
    ToolCallContext, ToolCaller, ToolDescriptor, ToolErrorCode, ToolOwner, ToolRegistration,
    ToolRegistry, ToolResult, ToolSource,
};
use serde_json::{json, Value};
use std::fs;
use tempfile::TempDir;

fn fixture() -> (TempDir, GraphRuntime) {
    let root = TempDir::new().unwrap();
    fs::create_dir_all(root.path().join("graph")).unwrap();
    fs::write(
        root.path().join("graph/client.md"),
        "---\ntitle: Client\ntype: company\n---\n",
    )
    .unwrap();
    fs::write(
        root.path().join("graph/project-alpha.md"),
        "---\ntitle: Project Alpha\ntype: project\nlinks: [\"for_company client\"]\n---\n",
    )
    .unwrap();
    fs::write(
        root.path().join("graph/alex.md"),
        "---\ntitle: Alex Researcher\ntype: person\n---\n",
    )
    .unwrap();
    fs::write(
        root.path().join("graph/issue-1.md"),
        "---\ntitle: Extract evidence\nstatus: plan\npriority: high\nproject: project-alpha\n---\nBody",
    )
    .unwrap();
    let runtime = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
        "project:test",
        GraphScopeKind::Project,
        root.path(),
    )]);
    (root, runtime)
}

#[test]
fn graph_description_accepts_old_writes_and_keeps_identity_after_a_rename() {
    let (_root, runtime) = fixture();
    let created = execute_native_tool(
        &runtime,
        "graph.create",
        json!({
            "kind": "issue", "title": "Réview extraction", "summary": "Legacy description"
        }),
    )
    .unwrap()
    .value;
    let id = created["id"].as_str().unwrap();
    assert!(id.starts_with("review-extraction-"));
    assert_eq!(id.rsplit('-').next().unwrap().len(), 4);
    assert_eq!(created["description"], "Legacy description");
    let updated = execute_native_tool(
        &runtime,
        "graph.update",
        json!({
            "id": id, "title": "New title", "summary": "Legacy", "description": "Replacement",
            "expectedRevision": created["provenance"]["sourceRevision"]
        }),
    )
    .unwrap()
    .value;
    assert_eq!(updated["id"], id);
    assert_eq!(
        updated["provenance"]["sourcePath"],
        created["provenance"]["sourcePath"]
    );
    assert_eq!(updated["description"], "Replacement");
    let result = execute_native_tool(&runtime, "graph.find", json!({"query":"Replacement"}))
        .unwrap()
        .into_result();
    assert_eq!(result.value["items"][0]["id"], id);
    assert_eq!(
        result.display_text.unwrap(),
        format!("- [New title](mimir://graph/{id}) · issue — Replacement")
    );
}

#[test]
fn agent_reads_are_complete_markdown_with_separate_edit_metadata() {
    let (_root, runtime) = fixture();
    let body = format!("## History\n\n{}\n\nEnd.", "🌍".repeat(80_000));
    execute_native_tool(
        &runtime,
        "graph.update",
        json!({
            "id":"project-alpha", "description":"Planning", "body":body
        }),
    )
    .unwrap();
    let direct = execute_native_tool(&runtime, "graph.get", json!({"id":"project-alpha"}))
        .unwrap()
        .into_result();
    let text = direct.display_text.unwrap();
    assert!(text.contains("Planning"));
    assert!(text.contains("[Client](mimir://graph/client)"));
    assert!(text.ends_with(&body));
    assert!(!text.contains("sourceRevision"));
    assert!(!text.contains(direct.value["provenance"]["sourcePath"].as_str().unwrap()));
    assert_eq!(direct.value["body"], body);
    assert!(direct.value["provenance"]["sourceRevision"].is_string());
    let pack = execute_native_tool(
        &runtime,
        "graph.context",
        json!({"focusId":"project-alpha"}),
    )
    .unwrap()
    .into_result();
    let text = pack.display_text.unwrap();
    assert_eq!(text, pack.value["markdown"]);
    assert!(text.chars().count() <= 72_000);
    assert!(text.chars().count() > 71_000);
    assert!(text.contains("[Truncated."));
    assert!(text.contains("## Related"));
    assert!(text.contains("[Client](mimir://graph/client)"));
    assert!(!text.contains("End."));
    assert!(!text.contains("Body"));
    assert!(pack.value["untruncatedChars"].as_u64().unwrap() > 80_000);
    assert_eq!(pack.value["truncatedBodies"], 1);
    assert_eq!(
        pack.value["nodes"][0]["bodyExcerpt"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        text.matches('🌍').count() + "## History\n\n".len()
    );
}

#[test]
fn graph_context_and_display_omit_secrets_inside_objects_and_arrays() {
    let (_root, runtime) = fixture();
    let properties = json!({
        "token": "hidden-root",
        "config": {
            "label": "Public label",
            "token": "hidden-token",
            "accounts": [
                {"name": "Public account", "credentials": {"apiKey": "hidden-api-key"}},
                [{"secret": "hidden-secret", "role": "Public role"}],
                {"sensitive": true, "comment": "hidden-note"}
            ]
        }
    });
    execute_native_tool(
        &runtime,
        "graph.create",
        json!({"id":"example","kind":"note","title":"Example","properties":properties}),
    )
    .unwrap();
    let pack = execute_native_tool(
        &runtime,
        "graph.context",
        json!({"focusId":"example","maxNodes":1}),
    )
    .unwrap()
    .into_result();
    assert!(!pack.value.to_string().contains("hidden-"));
    let config = &pack.value["nodes"][0]["properties"]["config"];
    assert_eq!(config["accounts"][1][0]["role"], "Public role");
    assert!(config.get("token").is_none());

    let direct = execute_native_tool(&runtime, "graph.get", json!({"id":"example"}))
        .unwrap()
        .into_result();
    for text in [pack.display_text.unwrap(), direct.display_text.unwrap()] {
        assert!(!text.contains("hidden-"));
        assert!(text.contains("Public label"));
        assert!(text.contains("Public account"));
        assert!(text.contains("Public role"));
    }
    // Explicit structured reads retain the original fields for editing.
    assert_eq!(direct.value["properties"]["config"], properties["config"]);
}

#[test]
fn graph_relation_aliases_work_for_create_and_update() {
    let (_root, runtime) = fixture();
    for (index, mut relation) in [
        json!({"relation": "references"}),
        json!({"rel": "references"}),
        json!({"relation": "references", "rel": "ignored-alias"}),
    ]
    .into_iter()
    .enumerate()
    {
        relation["target"] = json!("alex");
        let id = format!("alias-{index}");
        let created = execute_native_tool(
            &runtime,
            "graph.create",
            json!({
                "id": id, "kind": "note", "title": "Alias test", "relations": [relation.clone()]
            }),
        )
        .unwrap()
        .value;
        assert_eq!(created["relations"][0]["relation"], "references");
        assert_eq!(created["relations"][0]["target"], "alex");
        assert!(created["relations"][0].get("rel").is_none());

        relation["target"] = json!("project-alpha");
        execute_native_tool(
            &runtime,
            "graph.update",
            json!({
                "id": id, "expectedRevision": created["provenance"]["sourceRevision"],
                "relations": [relation]
            }),
        )
        .unwrap();
        let read = execute_native_tool(&runtime, "graph.get", json!({"id": id}))
            .unwrap()
            .value;
        assert_eq!(read["relations"].as_array().unwrap().len(), 1);
        assert_eq!(read["relations"][0]["relation"], "references");
        assert_eq!(read["relations"][0]["target"], "project-alpha");
    }
}

#[test]
fn graph_delete_revision_alias_is_checked_and_canonical_value_wins() {
    let (root, runtime) = fixture();
    let path = root.path().join("graph/alex.md");
    let changed = format!("{}\nExternal edit.\n", fs::read_to_string(&path).unwrap());
    fs::write(&path, &changed).unwrap();
    for input in [
        json!({"id": "alex", "sourceRevision": "expected-stale"}),
        json!({"id": "alex", "expectedRevision": "expected-stale"}),
        json!({"id": "alex", "expectedRevision": "expected-stale", "sourceRevision": "ignored-alias"}),
    ] {
        let error = execute_native_tool(&runtime, "graph.delete", input).unwrap_err();
        assert_eq!(error.code, ToolErrorCode::Handler);
        let data = error.data.unwrap();
        assert_eq!(data["conflict"], true);
        assert_eq!(data["expectedRevision"], "expected-stale");
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
        assert!(runtime.get("alex").unwrap().is_some());
    }
}

#[test]
fn graph_aliases_reject_invalid_types_before_writing() {
    let (root, runtime) = fixture();
    let path = root.path().join("graph/alex.md");
    let changed = format!("{}\nExternal edit.\n", fs::read_to_string(&path).unwrap());
    fs::write(&path, &changed).unwrap();
    for (tool, input) in [
        (
            "graph.create",
            json!({"id": "invalid-alias", "kind": "note", "title": "Invalid", "relations": [{"rel": 42, "target": "alex"}]}),
        ),
        (
            "graph.update",
            json!({"id": "alex", "relations": [{"rel": 42, "target": "project-alpha"}]}),
        ),
        ("graph.delete", json!({"id": "alex", "sourceRevision": 42})),
    ] {
        let error = execute_native_tool(&runtime, tool, input).unwrap_err();
        assert_eq!(error.code, ToolErrorCode::InvalidInput);
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    }
    assert!(!root.path().join("graph/invalid-alias.md").exists());
}

#[test]
fn timesheet_tools_round_trip_rows_reject_bad_data_and_check_revisions() {
    let (root, runtime) = fixture();
    let row = json!({ "id": "t1", "date": "2026-09-15", "minutes": 90, "description": "Test export", "custom": { "keep": true } });
    let created = execute_native_tool(&runtime, "graph.create", json!({
        "id": "september-time", "kind": "timesheet", "title": "September time", "body": "Client notes.",
        "scopeId": "project:test", "relations": [{"relation":"part_of","target":"project-alpha"}],
        "properties": { "period": "2026-09", "entries": [row.clone()] }
    })).unwrap().value;
    let revision = created["provenance"]["sourceRevision"].as_str().unwrap();
    let mut invoiced = row.clone();
    invoiced["invoice"] = json!("INV-014");
    let updated = execute_native_tool(&runtime, "graph.update", json!({
        "id": "september-time", "expectedRevision": revision, "setProperties": {"entries": [invoiced.clone()]}
    })).unwrap().value;
    assert_eq!(updated["properties"]["entries"][0], invoiced);
    assert_eq!(updated["body"], "Client notes.");
    let path = root.path().join("graph/september-time.md");
    let source = fs::read_to_string(&path).unwrap();
    let read = execute_native_tool(&runtime, "graph.get", json!({"id":"september-time"}))
        .unwrap()
        .value;
    assert_eq!(read["properties"]["entries"][0]["custom"]["keep"], true);
    assert_eq!(read["properties"]["period"], "2026-09");
    let found = execute_native_tool(&runtime, "graph.find", json!({"kinds":["timesheet"]}))
        .unwrap()
        .value;
    assert_eq!(found["items"][0]["id"], "september-time");
    assert!(execute_native_tool(
        &runtime,
        "graph.update",
        json!({
            "id":"september-time", "expectedRevision":revision, "setProperties":{"entries":[row]}
        })
    )
    .is_err());
    for bad in [json!(-1), json!(1.5), json!("90"), json!(1441), Value::Null] {
        let mut invalid = invoiced.clone();
        invalid["minutes"] = bad;
        assert!(execute_native_tool(
            &runtime,
            "graph.update",
            json!({
                "id":"september-time", "expectedRevision":updated["provenance"]["sourceRevision"],
                "setProperties":{"entries":[invalid]}
            })
        )
        .is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }
    assert!(!source.contains("total:"));
    assert!(!source.contains("editedDuration"));
}

#[test]
fn timesheet_tools_accept_36_months_without_a_period_and_can_extend_the_span() {
    let (_root, runtime) = fixture();
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../tests/fixtures/timesheets.json")).unwrap();
    let properties = &cases
        .iter()
        .find(|case| case["name"] == "36 months in one sheet")
        .unwrap()["properties"];
    let created = execute_native_tool(
        &runtime,
        "graph.create",
        json!({
            "id": "three-years", "kind": "timesheet", "title": "Three years",
            "scopeId": "project:test", "properties": properties
        }),
    )
    .unwrap()
    .value;
    assert_eq!(&created["properties"], properties);
    let mut entries = created["properties"]["entries"].as_array().unwrap().clone();
    entries
        .push(json!({"id":"later", "date":"2030-01-01", "minutes":30, "description":"Follow-up"}));
    let updated = execute_native_tool(
        &runtime,
        "graph.update",
        json!({
            "id": "three-years", "expectedRevision": created["provenance"]["sourceRevision"],
            "setProperties": { "entries": entries }
        }),
    )
    .unwrap()
    .value;
    assert_eq!(updated["properties"]["entries"], json!(entries));
    assert!(updated["properties"].get("period").is_none());
}

#[test]
fn body_references_are_consistent_across_read_tools_without_becoming_authored_relations() {
    let (root, runtime) = fixture();
    let path = root.path().join("graph/project-alpha.md");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!("{original}\nAsk [Alex](mimir://graph/alex) and [Alex again](mimir://graph/alex)."),
    )
    .unwrap();
    runtime
        .refresh(vec![path.to_string_lossy().into_owned()])
        .unwrap();

    let get = execute_native_tool(&runtime, "graph.get", json!({"id":"project-alpha"}))
        .unwrap()
        .value;
    assert_eq!(get["relations"].as_array().unwrap().len(), 1);
    assert_eq!(get["relations"][0]["relation"], "for_company");
    assert_eq!(
        get["bodyReferences"]["outgoing"].as_array().unwrap().len(),
        2
    );
    let neighbors = execute_native_tool(&runtime, "graph.neighbors", json!({"id":"alex"}))
        .unwrap()
        .value;
    assert_eq!(
        neighbors
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["relation"] == "references")
            .count(),
        1
    );
    let found = execute_native_tool(
        &runtime,
        "graph.find",
        json!({"relation":"references", "targetId":"alex"}),
    )
    .unwrap()
    .value;
    assert_eq!(found["total"], 1);
    assert_eq!(found["items"][0]["id"], "project-alpha");
    assert_eq!(found["items"][0]["relations"].as_array().unwrap().len(), 1);

    let context = execute_native_tool(
        &runtime,
        "graph.context",
        json!({"focusId":"project-alpha", "maxNodes":10}),
    )
    .unwrap()
    .value;
    let nodes = context["nodes"].as_array().unwrap();
    assert!(nodes.iter().any(|node| node["id"] == "alex"));
    let source = nodes
        .iter()
        .find(|node| node["id"] == "project-alpha")
        .unwrap();
    assert!(source["relations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|relation| relation["relation"] == "references" && relation["target"] == "alex"));
    let legacy = execute_native_tool(&runtime, "knowledge.graph", json!({}))
        .unwrap()
        .value;
    assert!(legacy["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|edge| edge["source"] == "project-alpha"
            && edge["target"] == "alex"
            && edge["rel"] == "references"));

    let node = runtime.get("project-alpha").unwrap().unwrap();
    runtime
        .update(crate::business_graph::GraphNodePatch {
            id: node.id,
            title: Some("Renamed project".into()),
            ..Default::default()
        })
        .unwrap();
    let disk = fs::read_to_string(&path).unwrap();
    let frontmatter = disk.split("---").nth(1).unwrap();
    assert!(!frontmatter.contains("alex"));
    runtime
        .update(crate::business_graph::GraphNodePatch {
            id: "project-alpha".into(),
            body: Some("Reference removed".into()),
            ..Default::default()
        })
        .unwrap();
    let found = execute_native_tool(&runtime, "graph.find", json!({"targetId":"alex"}))
        .unwrap()
        .value;
    assert_eq!(found["total"], 0);
}

#[test]
fn context_membership_includes_old_nodes_beyond_the_first_page() {
    let root = TempDir::new().unwrap();
    let graph = root.path().join("graph");
    fs::create_dir(&graph).unwrap();
    for i in 0..505 {
        fs::write(
            graph.join(format!("note-{i}.md")),
            format!("---\nkind: note\ntitle: Note {i}\nupdated: 2026-09-12\n---\n"),
        )
        .unwrap();
    }
    fs::write(
        graph.join("older.md"),
        "---\nkind: note\ntitle: Older\nupdated: 2020-01-01\n---\n[Target](mimir://graph/oldest)",
    )
    .unwrap();
    fs::write(
        graph.join("oldest.md"),
        "---\nkind: note\ntitle: Oldest\nupdated: 2010-01-01\n---\nTarget",
    )
    .unwrap();
    let runtime = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
        "project:test",
        GraphScopeKind::Project,
        root.path(),
    )]);
    let context = execute_native_tool(&runtime, "graph.context", json!({"focusId":"older"}))
        .unwrap()
        .value;
    assert_eq!(context["totalVisibleNodes"], 507);
    let nodes = context["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    assert!(nodes.iter().any(|node| node["id"] == "oldest"));
}

#[test]
fn definitions_are_accepted_by_the_canonical_registry() {
    let registry = ToolRegistry::new();
    for (name, alias, description, schema) in native_tool_definitions() {
        registry
            .register(ToolRegistration::new(
                ToolDescriptor::new(
                    name,
                    alias,
                    description,
                    schema,
                    ToolOwner::Core,
                    ToolSource::Native,
                ),
                |_context, _input| async { Ok(ToolResult::new(Value::Null)) },
            ))
            .unwrap();
    }
    assert_eq!(registry.list().len(), 40);
}

#[tokio::test]
async fn pi_graph_completion_uses_native_mcp_data() {
    let (_root, runtime) = fixture();
    let runtime = std::sync::Arc::new(runtime);
    let registry = ToolRegistry::new();
    for (name, alias, description, schema) in native_tool_definitions()
        .into_iter()
        .filter(|(name, _, _, _)| matches!(*name, "graph.find" | "graph.get" | "graph.context"))
    {
        let runtime = runtime.clone();
        registry
            .register(ToolRegistration::new(
                ToolDescriptor::new(
                    name,
                    alias,
                    description,
                    schema,
                    ToolOwner::Core,
                    ToolSource::Native,
                ),
                move |_context, input| {
                    let runtime = runtime.clone();
                    async move {
                        execute_native_tool(&runtime, name, input)
                            .map(|result| result.into_result())
                    }
                },
            ))
            .unwrap();
    }
    keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    let (shutdown, task, port) =
        crate::tool_server::start_server(registry, 0, "pi-graph-test".into())
            .await
            .unwrap();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .arg(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../scripts/check-pi-graph-native.mjs"),
            )
            .env("MIMIR_MCP_URL", format!("http://127.0.0.1:{port}/mcp"))
            .env("MIMIR_PI_PTY_DRIVER", std::env::current_exe().unwrap())
            .output()
            .expect("Node is required for the Pi Graph contract test")
    })
    .await
    .unwrap();
    let _ = shutdown.send(true);
    task.await.unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    println!("{}", String::from_utf8_lossy(&output.stdout));
}

// Child driver for the Node contract test. Use the same portable PTY library
// as Activities, with real terminal dimensions and argv boundaries.
#[test]
#[ignore = "started by the Pi Graph contract test when an installed Pi is configured"]
fn pi_graph_cli_pty_bridge() {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 32,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut command = CommandBuilder::new(std::env::var("MIMIR_PI_NODE").unwrap());
    command.arg(std::env::var("MIMIR_PI_TEST_CLI").unwrap());
    command.args([
        "--offline",
        "--no-session",
        "--no-extensions",
        "--no-skills",
        "--no-context-files",
        "--no-mcp",
        "--no-approve",
    ]);
    command.arg("--tui-mode");
    command.arg(std::env::var("MIMIR_PI_TEST_TUI_MODE").unwrap());
    command.arg("-e");
    command
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bin/pi-mimir-extension.ts"));
    command.arg("-e");
    command.arg(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../scripts/fixtures/pi-graph-observer.ts"),
    );
    command.cwd(std::env::var("PI_CODING_AGENT_DIR").unwrap());
    let mut child = pair.slave.spawn_command(command).unwrap();
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().unwrap();
    let mut writer = pair.master.take_writer().unwrap();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut writer);
    });
    use std::io::{Read, Write};
    let mut output = std::io::stdout().lock();
    let mut buffer = [0u8; 8192];
    while let Ok(count) = reader.read(&mut buffer) {
        if count == 0 {
            break;
        }
        output.write_all(&buffer[..count]).unwrap();
        // Full-screen redraws need not contain a newline.
        output.flush().unwrap();
    }
    drop(output);
    assert!(child.wait().unwrap().success());
}

#[test]
fn graph_tools_describe_independent_project_fields() {
    for (name, property) in [
        ("graph.create", "properties"),
        ("graph.update", "setProperties"),
    ] {
        let (_, _, _, schema) = native_tool_definitions()
            .into_iter()
            .find(|(tool, _, _, _)| *tool == name)
            .unwrap();
        let fields = &schema["properties"][property]["properties"];
        assert_eq!(
            fields["projectCategory"]["enum"],
            json!(["engagement", "initiative"])
        );
        assert_eq!(
            fields["projectType"]["enum"],
            json!([
                "consulting",
                "research",
                "product",
                "internal-operations",
                "experiment",
                "grant"
            ])
        );
        let status = &fields["projectStatus"];
        assert_eq!(
            status["enum"],
            json!([
                "candidate",
                "in-conversation",
                "contracting",
                "active",
                "on-hold",
                "done",
                "cancelled"
            ])
        );
        assert!(status["description"].as_str().unwrap().contains("None"));
    }
}

#[test]
fn graph_find_schema_matches_its_bounded_search_limit() {
    let (_, _, _, schema) = native_tool_definitions()
        .into_iter()
        .find(|(name, _, _, _)| *name == "graph.find")
        .unwrap();
    assert_eq!(schema["properties"]["limit"]["maximum"], 100);
}

#[test]
fn graph_find_scans_the_whole_graph_past_the_store_page_size() {
    let root = TempDir::new().unwrap();
    fs::create_dir_all(root.path().join("graph")).unwrap();
    for index in 0..505 {
        fs::write(
            root.path().join(format!("graph/note-{index:03}.md")),
            format!(
                "---\ntitle: Note {index}\ntype: note\nupdated: 2026-01-01T00:00:00.{index:03}Z\n---\n"
            ),
        )
        .unwrap();
    }
    fs::write(
        root.path().join("graph/ancient-needle.md"),
        "---\ntitle: Ancient needle\ntype: note\nupdated: 2020-06-01T00:00:00.000Z\n---\n",
    )
    .unwrap();
    let runtime = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
        "project:test",
        GraphScopeKind::Project,
        root.path(),
    )]);

    let found = execute_native_tool(&runtime, "graph.find", json!({ "limit": 1 })).unwrap();
    assert_eq!(found.value["total"], 506);

    let tail = execute_native_tool(
        &runtime,
        "graph.find",
        json!({ "limit": 100, "offset": 500 }),
    )
    .unwrap();
    assert_eq!(tail.value["total"], 506);
    assert_eq!(tail.value["items"].as_array().unwrap().len(), 6);

    // The needle sorts oldest of 506, so it only exists in results if find
    // filters over the whole graph rather than the newest store page.
    let filtered = execute_native_tool(
        &runtime,
        "graph.find",
        json!({ "updatedBefore": "2021-01-01T00:00:00.000Z" }),
    )
    .unwrap();
    assert_eq!(filtered.value["total"], 1);
    assert_eq!(filtered.value["items"][0]["id"], "ancient-needle");
}

#[test]
fn cli_and_activity_calls_read_the_workspace_descriptor() {
    let root = TempDir::new().unwrap();
    fs::create_dir(root.path().join(".mimir")).unwrap();
    fs::write(
        root.path().join(".mimir/workspace.toml"),
        concat!(
            "version = 1\n",
            "id = \"ws-test\"\n",
            "project = \"project-alpha\"\n",
            "graphScope = \"team\"\n"
        ),
    )
    .unwrap();

    let cli = ToolCallContext {
        caller: ToolCaller::MimirCli,
        cwd: Some(root.path().to_string_lossy().into_owned()),
        ..ToolCallContext::default()
    };
    assert_eq!(
        super::agent_workspace_config(&cli)
            .unwrap()
            .unwrap()
            .project_id
            .as_deref(),
        Some("project-alpha")
    );

    let mut activity = ToolCallContext {
        caller: ToolCaller::Mcp,
        cwd: cli.cwd,
        ..ToolCallContext::default()
    };
    activity
        .metadata
        .insert("activityId".into(), json!("agent:one"));
    assert!(super::agent_workspace_config(&activity).unwrap().is_some());

    activity.metadata.clear();
    assert!(super::agent_workspace_config(&activity).unwrap().is_some());

    let ui = ToolCallContext {
        caller: ToolCaller::Ui,
        cwd: activity.cwd,
        ..ToolCallContext::default()
    };
    assert!(super::agent_workspace_config(&ui).unwrap().is_none());
}

#[test]
fn legacy_facades_and_generic_queries_share_one_store() {
    let (_root, runtime) = fixture();
    let graph = execute_native_tool(
        &runtime,
        "graph.query",
        json!({ "kinds": ["issue"], "limit": 10 }),
    )
    .unwrap();
    assert_eq!(graph.value["total"], 1);

    let issues = execute_native_tool(&runtime, "issues.list", json!({})).unwrap();
    assert_eq!(issues.value["items"][0]["id"], "issue-1");
    assert_eq!(issues.value["items"][0]["project"], json!("project-alpha"));

    let catalog = execute_native_tool(&runtime, "knowledge.catalog", json!({})).unwrap();
    assert_eq!(catalog.value["entries"].as_array().unwrap().len(), 3);
}

#[test]
fn compatibility_writes_create_real_relations_and_revisions() {
    let (root, runtime) = fixture();
    let created = execute_native_tool(
        &runtime,
        "issues.create",
        json!({
            "title": "Draft value story",
            "project": "project-alpha",
            "labels": [{ "name": "strategy", "color": "purple" }]
        }),
    )
    .unwrap();
    let id = created.value["id"].as_str().unwrap();
    assert!(root.path().join("graph").join(format!("{id}.md")).is_file());
    assert!(created.value["sourceRevision"].as_str().unwrap().len() > 20);
    let full = runtime.get(id).unwrap().unwrap();
    assert!(full
        .relations
        .iter()
        .any(|edge| edge.relation == "part_of" && edge.target == "project-alpha"));
}

#[test]
fn knowledge_redaction_is_explicit_and_applies_only_to_automatic_context() {
    let (_root, runtime) = fixture();
    let created = execute_native_tool(
        &runtime,
        "knowledge.create",
        json!({
            "title": "Confidential launch",
            "body": "Direct reads keep this body.",
            "redactFromContext": true
        }),
    )
    .unwrap();
    let id = created.value["id"].as_str().unwrap();
    assert_eq!(created.value["redactFromContext"], true);
    assert_eq!(created.value["body"], "Direct reads keep this body.");

    let context = execute_native_tool(
        &runtime,
        "graph.context",
        json!({ "focusId": id, "maxNodes": 1 }),
    )
    .unwrap();
    assert_eq!(context.value["nodes"][0]["redacted"], true);
    assert_eq!(
        context.value["nodes"][0]["title"],
        "[sensitive record redacted]"
    );
}

#[test]
fn semantic_issue_actions_validate_and_mutate_real_entities() {
    let (_root, runtime) = fixture();
    let moved = execute_native_tool(
        &runtime,
        "issues.move",
        json!({ "id": "issue-1", "status": "in-progress" }),
    )
    .unwrap();
    assert_eq!(moved.value["status"], "in-progress");

    let assigned = execute_native_tool(
        &runtime,
        "issues.assign",
        json!({ "id": "issue-1", "personId": "alex" }),
    )
    .unwrap();
    assert_eq!(assigned.value["assignee"], "alex");
    let issue = runtime.get("issue-1").unwrap().unwrap();
    assert!(issue
        .relations
        .iter()
        .any(|edge| edge.relation == "assigned_to" && edge.target == "alex"));

    let invalid = execute_native_tool(
        &runtime,
        "issues.assign",
        json!({ "id": "issue-1", "personId": "client" }),
    )
    .unwrap_err();
    assert_eq!(invalid.code, ToolErrorCode::InvalidInput);
}

#[test]
fn semantic_project_actions_are_idempotent_and_kind_safe() {
    let (_root, runtime) = fixture();
    execute_native_tool(
        &runtime,
        "projects.link_company",
        json!({ "id": "project-alpha", "companyId": "client" }),
    )
    .unwrap();
    execute_native_tool(
        &runtime,
        "projects.add_contact",
        json!({ "id": "project-alpha", "personId": "alex" }),
    )
    .unwrap();
    execute_native_tool(
        &runtime,
        "projects.add_contact",
        json!({ "id": "project-alpha", "personId": "alex" }),
    )
    .unwrap();

    let project = runtime.get("project-alpha").unwrap().unwrap();
    assert_eq!(
        project
            .relations
            .iter()
            .filter(|edge| edge.relation == "for_company" && edge.target == "client")
            .count(),
        1
    );
    assert_eq!(
        project
            .relations
            .iter()
            .filter(|edge| edge.relation == "has_contact" && edge.target == "alex")
            .count(),
        1
    );

    let invalid = execute_native_tool(
        &runtime,
        "projects.link_company",
        json!({ "id": "project-alpha", "companyId": "alex" }),
    )
    .unwrap_err();
    assert_eq!(invalid.code, ToolErrorCode::InvalidInput);
}

#[test]
fn migration_report_tool_is_read_only_and_exposes_legacy_references() {
    let (root, runtime) = fixture();
    let issue_path = root.path().join("graph/issue-1.md");
    let before = fs::read_to_string(&issue_path).unwrap();

    let report = execute_native_tool(&runtime, "graph.migration_report", json!({})).unwrap();

    assert_eq!(report.value["dryRun"], true);
    assert_eq!(report.value["sourceCount"], 4);
    assert_eq!(
        report.value["legacyReferences"][0]["resolution"],
        "exact-id"
    );
    assert_eq!(fs::read_to_string(issue_path).unwrap(), before);
}

#[test]
fn context_tool_returns_bounded_agent_ready_provenance() {
    let (_root, runtime) = fixture();
    let context = execute_native_tool(
        &runtime,
        "graph.context",
        json!({ "focusId": "issue-1", "maxNodes": 2 }),
    )
    .unwrap();
    assert_eq!(context.value["focusId"], "issue-1");
    assert_eq!(context.value["nodes"][0]["id"], "issue-1");
    assert_eq!(context.value["nodes"].as_array().unwrap().len(), 2);
    assert!(context.value["markdown"]
        .as_str()
        .unwrap()
        .contains("## Related"));
}

#[test]
fn private_graph_reads_add_one_short_scope_warning() {
    let root = TempDir::new().unwrap();
    fs::create_dir_all(root.path().join("graph")).unwrap();
    fs::write(
        root.path().join("graph/private-note.md"),
        "---\ntitle: Private note\ntype: note\n---\nPrivate body",
    )
    .unwrap();
    let runtime = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
        "private:local",
        GraphScopeKind::Private,
        root.path(),
    )]);

    let found = execute_native_tool(&runtime, "graph.find", json!({})).unwrap();
    assert_eq!(found.value["scopeWarning"], PRIVATE_SCOPE_WARNING);

    let got = execute_native_tool(&runtime, "graph.get", json!({ "id": "private-note" })).unwrap();
    assert_eq!(got.value["scopeWarning"], PRIVATE_SCOPE_WARNING);

    let context = execute_native_tool(
        &runtime,
        "graph.context",
        json!({ "focusId": "private-note" }),
    )
    .unwrap();
    assert!(context.value.get("scopeWarning").is_none());
    assert!(context.value["markdown"]
        .as_str()
        .unwrap()
        .starts_with(&format!("> {PRIVATE_SCOPE_WARNING}\n\n")));

    let mut events = json!({ "items": [{ "scopeId": "private:local" }] });
    add_private_scope_warning("graph.events", &mut events);
    assert_eq!(events["scopeWarning"], PRIVATE_SCOPE_WARNING);

    let (_root, project_runtime) = fixture();
    let project_result = execute_native_tool(&project_runtime, "graph.find", json!({})).unwrap();
    assert!(project_result.value.get("scopeWarning").is_none());
}

#[test]
fn explicit_migration_resolution_replaces_legacy_text_with_a_valid_relation() {
    let (_root, runtime) = fixture();
    let resolved = execute_native_tool(
        &runtime,
        "graph.resolve_reference",
        json!({
            "id": "issue-1",
            "field": "assignee",
            "targetId": "alex"
        }),
    )
    .unwrap();
    assert_eq!(resolved.value["assignee"], "alex");
    let issue = runtime.get("issue-1").unwrap().unwrap();
    assert!(issue
        .relations
        .iter()
        .any(|edge| edge.relation == "assigned_to" && edge.target == "alex"));

    let invalid = execute_native_tool(
        &runtime,
        "graph.resolve_reference",
        json!({
            "id": "issue-1",
            "field": "assignee",
            "targetId": "client"
        }),
    )
    .unwrap_err();
    assert_eq!(invalid.code, ToolErrorCode::InvalidInput);
}

#[test]
fn heor_workflow_actions_persist_decisions_evidence_deliverables_and_follow_up() {
    let (root, runtime) = fixture();
    let deliverable = execute_native_tool(
        &runtime,
        "issues.add_deliverable",
        json!({
            "id": "issue-1",
            "path": "outputs/evidence-map.md",
            "label": "Evidence map"
        }),
    )
    .unwrap();
    assert_eq!(
        deliverable.value["deliverables"][0]["path"],
        "outputs/evidence-map.md"
    );

    let next = execute_native_tool(
        &runtime,
        "issues.create_next_action",
        json!({
            "id": "issue-1",
            "title": "QA extracted outcomes",
            "priority": "high",
            "assigneeId": "alex"
        }),
    )
    .unwrap();
    let next_id = next.value["id"].as_str().unwrap().to_string();
    assert_eq!(next.value["project"], "project-alpha");
    assert_eq!(next.value["assignee"], "alex");

    execute_native_tool(
        &runtime,
        "projects.record_decision",
        json!({
            "id": "project-alpha",
            "decisionId": "decision-extraction",
            "title": "Double extract pivotal outcomes",
            "rationale": "Reduce transcription risk"
        }),
    )
    .unwrap();
    execute_native_tool(
        &runtime,
        "research.capture_evidence",
        json!({
            "focusId": "project-alpha",
            "evidenceId": "evidence-landmark",
            "title": "Landmark comparative study",
            "certainty": "moderate",
            "source": "doi:10.example/sanitized"
        }),
    )
    .unwrap();

    let reopened = GraphRuntime::from_roots(vec![GraphSourceRoot::new(
        "project:test",
        GraphScopeKind::Project,
        root.path(),
    )]);
    let follow_up = reopened.get(&next_id).unwrap().unwrap();
    assert!(follow_up
        .relations
        .iter()
        .any(|edge| edge.relation == "related_to" && edge.target == "issue-1"));
    assert_eq!(
        reopened
            .get("decision-extraction")
            .unwrap()
            .unwrap()
            .properties["rationale"],
        "Reduce transcription risk"
    );
    let evidence = reopened.get("evidence-landmark").unwrap().unwrap();
    assert_eq!(evidence.properties["certainty"], "moderate");
    assert!(evidence
        .relations
        .iter()
        .any(|edge| edge.relation == "part_of" && edge.target == "project-alpha"));
    assert!(
        reopened.get("issue-1").unwrap().unwrap().properties["deliverables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["path"] == "outputs/evidence-map.md")
    );
}
