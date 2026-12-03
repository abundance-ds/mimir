use crate::activities::{
    ActivityEvent, ActivityEventSink, ActivityHistorySearchHit, ActivityRecord, ActivitySnapshot,
    ActivitySupervisor, ActivityTerminalAttachment, ActivityTerminalCheckpointRequest,
    SavedTerminalCheckpoint, SpawnActivityRequest,
};
use std::sync::Arc;
use tauri::Emitter;

const ACTIVITY_EVENT: &str = "mimir://activity-event";

pub struct TauriActivitySink {
    app: tauri::AppHandle,
}

impl TauriActivitySink {
    pub fn install(app: &tauri::AppHandle, supervisor: &ActivitySupervisor) -> u64 {
        supervisor.subscribe(Arc::new(Self { app: app.clone() }))
    }
}

impl ActivityEventSink for TauriActivitySink {
    fn publish(&self, event: &ActivityEvent) {
        let _ = self.app.emit(ACTIVITY_EVENT, event);
    }
}

#[tauri::command]
pub fn activity_list(supervisor: tauri::State<'_, ActivitySupervisor>) -> Vec<ActivityRecord> {
    supervisor.list()
}

#[tauri::command]
pub async fn activity_search_history(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<ActivityHistorySearchHit>, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor.search_history(&query, limit.unwrap_or(30).min(100))
    })
    .await
    .map_err(|error| format!("Activity history search task failed: {error}"))
}

#[tauri::command]
pub async fn activity_spawn(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    record: ActivityRecord,
    cols: u16,
    rows: u16,
    cli_session_id: Option<String>,
) -> Result<ActivitySnapshot, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .spawn(
                SpawnActivityRequest::new(record, cols, rows).with_cli_session_id(cli_session_id),
            )
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity spawn task failed: {error}"))?
}

#[tauri::command]
pub async fn activity_respawn(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    record: ActivityRecord,
    cols: u16,
    rows: u16,
    cli_session_id: Option<String>,
) -> Result<ActivitySnapshot, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .respawn(
                SpawnActivityRequest::new(record, cols, rows).with_cli_session_id(cli_session_id),
            )
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity respawn task failed: {error}"))?
}

#[tauri::command]
pub async fn activity_prepare_workspace_move(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    workspace_path: String,
) -> Result<ActivityRecord, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor.prepare_workspace_move(&activity_id, &workspace_path)
    })
    .await
    .map_err(|error| format!("Workspace move preparation failed: {error}"))?
}

#[tauri::command]
pub async fn activity_snapshot(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    after_sequence: Option<u64>,
) -> Result<ActivitySnapshot, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || supervisor.snapshot(&activity_id, after_sequence))
        .await
        .map_err(|error| format!("Activity snapshot task failed: {error}"))?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn activity_terminal_attach(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    owner_id: String,
) -> Result<ActivityTerminalAttachment, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .terminal_attach(&activity_id, owner_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Terminal attach task failed: {error}"))?
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn activity_terminal_checkpoint(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    run_id: String,
    owner_id: String,
    lease_generation: u64,
    base_revision: u64,
    through_sequence: u64,
    cols: u16,
    rows: u16,
    format_version: u32,
    engine_version: String,
    unicode_version: String,
    data: String,
    search_text: String,
) -> Result<SavedTerminalCheckpoint, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .save_terminal_checkpoint(ActivityTerminalCheckpointRequest {
                activity_id,
                run_id,
                owner_id,
                lease_generation,
                base_revision,
                through_sequence,
                cols,
                rows,
                format_version,
                engine_version,
                unicode_version,
                data,
                search_text,
            })
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Terminal checkpoint task failed: {error}"))?
}

#[tauri::command]
pub fn activity_terminal_release(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    owner_id: String,
    lease_generation: u64,
) -> Result<bool, String> {
    supervisor
        .release_terminal_lease(&activity_id, &owner_id, lease_generation)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn activity_write(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .write(&activity_id, bytes)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity input task failed: {error}"))?
}

#[tauri::command]
pub async fn activity_resize(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .resize(&activity_id, cols, rows)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity resize task failed: {error}"))?
}

#[tauri::command]
pub async fn activity_stop(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
) -> Result<(), String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .stop(&activity_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity stop task failed: {error}"))?
}

#[tauri::command]
pub async fn activity_close(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
) -> Result<ActivityRecord, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .request_close(&activity_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity close task failed: {error}"))?
}

#[tauri::command]
pub fn activity_rename(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    title: String,
) -> Result<ActivityRecord, String> {
    supervisor
        .rename(&activity_id, title)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn activity_provisional_title(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    title: String,
) -> Result<ActivityRecord, String> {
    supervisor
        .provisional_title(&activity_id, title)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn activity_set_archived(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
    archived: bool,
) -> Result<ActivityRecord, String> {
    supervisor
        .set_archived(&activity_id, archived)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn activity_clear(
    supervisor: tauri::State<'_, ActivitySupervisor>,
    activity_id: String,
) -> Result<ActivityRecord, String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .clear(&activity_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity clear task failed: {error}"))?
}

#[tauri::command]
pub fn activity_interrupt_all(supervisor: tauri::State<'_, ActivitySupervisor>) -> usize {
    supervisor.interrupt_all()
}

#[tauri::command]
pub async fn activity_flush(
    supervisor: tauri::State<'_, ActivitySupervisor>,
) -> Result<(), String> {
    let supervisor = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        supervisor
            .flush_persistence()
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("Activity persistence task failed: {error}"))?
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::activities::{
        ActivityHost, ActivityKind, ActivityLaunchSpec, ActivityOrigin, ActivityRetention,
        ActivityStatus, ActivitySupervisorConfig, ActivityTitleSource,
    };
    use std::{collections::BTreeMap, thread, time::Duration};
    use tauri::Manager;

    fn completed_record(id: &str) -> ActivityRecord {
        ActivityRecord {
            id: id.into(),
            kind: ActivityKind::Agent,
            title: id.into(),
            title_source: ActivityTitleSource::Manual,
            legacy_auto_title_eligible: None,
            workspace_path: None,
            status: ActivityStatus::Ready,
            created_at: "2026-07-25T00:00:00Z".into(),
            updated_at: "2026-07-25T00:00:00Z".into(),
            last_viewed_at: None,
            archived_at: None,
            close_requested_at: None,
            retention: ActivityRetention::Durable,
            source: ActivityOrigin::default(),
            host: ActivityHost::pty(None),
            launch: Some(ActivityLaunchSpec {
                command: "/bin/sh".into(),
                args: vec!["-c".into(), "true".into()],
                cwd: None,
                env: BTreeMap::new(),
            }),
            session: None,
            error: None,
        }
    }

    #[test]
    fn lifecycle_commands_delegate_to_the_managed_supervisor() {
        let temp = tempfile::tempdir().unwrap();
        let supervisor =
            ActivitySupervisor::new(ActivitySupervisorConfig::new(temp.path())).unwrap();
        let mut record = completed_record("command-lifecycle");
        record.title_source = ActivityTitleSource::Launcher;
        supervisor
            .spawn(SpawnActivityRequest::new(record, 80, 24))
            .unwrap();
        while !supervisor
            .snapshot("command-lifecycle", None)
            .unwrap()
            .record
            .status
            .is_ended()
        {
            thread::sleep(Duration::from_millis(5));
        }

        let app = tauri::test::mock_app();
        app.manage(supervisor);

        let provisional = activity_provisional_title(
            app.state(),
            "command-lifecycle".into(),
            "Provisional command title".into(),
        )
        .unwrap();
        assert_eq!(provisional.title, "Provisional command title");
        assert_eq!(provisional.title_source, ActivityTitleSource::Provisional);

        let renamed = activity_rename(
            app.state(),
            "command-lifecycle".into(),
            "Command title".into(),
        )
        .unwrap();
        assert_eq!(renamed.title, "Command title");
        assert_eq!(renamed.title_source, ActivityTitleSource::Manual);

        let ignored = activity_provisional_title(
            app.state(),
            "command-lifecycle".into(),
            "Must not replace manual title".into(),
        )
        .unwrap();
        assert_eq!(ignored.title, "Command title");

        let archived =
            activity_set_archived(app.state(), "command-lifecycle".into(), true).unwrap();
        assert!(archived.archived_at.is_some());

        let cleared =
            tauri::async_runtime::block_on(activity_clear(app.state(), "command-lifecycle".into()))
                .unwrap();
        assert_eq!(cleared.id, "command-lifecycle");
        assert!(activity_list(app.state()).is_empty());
    }
}
