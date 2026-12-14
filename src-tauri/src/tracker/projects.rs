use super::{model::ProjectFocus, store::TrackerStore};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEdit {
    pub block_ids: Vec<i64>,
    pub project: Option<String>,
    #[serde(default)]
    pub recurring: bool,
}

#[derive(serde::Serialize)]
pub struct ProjectRule {
    token: String,
    label: String,
    project: String,
}

impl TrackerStore {
    pub fn record_project(&self, id: i64, focus: &ProjectFocus, start: i64) -> Result<(), String> {
        let db = &self.connection;
        db.execute("INSERT INTO tracker_projects VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET name=excluded.name",params![focus.key,focus.name]).map_err(error)?;
        db.execute("INSERT INTO tracker_project_evidence(block_id,project,kind,subject) VALUES(?1,?2,'direct',?3)",params![id,focus.key,focus.subject]).map_err(error)?;
        // Walk backwards through continuous external observations to the first
        // Mimir or system block. A different project, a global tool, or a gap
        // ends the search. Use timestamps, including the previous day's tail.
        let mut stmt=db.prepare("SELECT b.id,b.start_ms,b.end_ms,b.activity,b.app_name,b.bundle_id,e.kind,e.project FROM activity_blocks b
          LEFT JOIN tracker_project_evidence e ON e.block_id=b.id
          WHERE b.id!=?1 AND b.end_ms>=?2 AND b.start_ms<=?3 ORDER BY b.start_ms DESC,b.id DESC").map_err(error)?;
        let mut rows = stmt
            .query(params![id, start - 600_000, start])
            .map_err(error)?;
        let mut cursor = start;
        let mut candidates = Vec::new();
        while let Some(row) = rows.next().map_err(error)? {
            let end: i64 = row.get(2).map_err(error)?;
            if end != cursor {
                break;
            }
            let kind: Option<String> = row.get(6).map_err(error)?;
            if kind.as_deref() == Some("direct") {
                if row.get::<_, String>(7).map_err(error)? == focus.key {
                    for block in candidates {
                        db.execute("INSERT OR IGNORE INTO tracker_project_evidence(block_id,project,kind) VALUES(?1,?2,'candidate')",params![block,focus.key]).map_err(error)?;
                    }
                }
                break;
            }
            cursor = row.get(1).map_err(error)?;
            let app: Option<String> = row.get(4).map_err(error)?;
            let bundle: Option<String> = row.get(5).map_err(error)?;
            let category: String = row.get(3).map_err(error)?;
            if cursor < start - 600_000
                || matches!(category.as_str(), "AFK" | "OFF" | "Break")
                || app
                    .as_deref()
                    .is_none_or(|a| a.eq_ignore_ascii_case("mimir"))
                || bundle.as_deref() == Some("com.abundanceds.mimir")
            {
                break;
            }
            if end > cursor {
                candidates.push(row.get::<_, i64>(0).map_err(error)?);
            }
        }
        Ok(())
    }

    pub fn project_rules(&self) -> Result<Vec<ProjectRule>, String> {
        let mut stmt=self.connection.prepare(
          "SELECT e.token,
             COALESCE((SELECT COALESCE(b.window_title,b.subcategory,b.app_name) FROM tracker_project_base b WHERE b.project_match=e.match_key ORDER BY b.id LIMIT 1),'Saved activity'),
             COALESCE(p.name,'Without a project')
           FROM tracker_project_edits e LEFT JOIN tracker_projects p ON p.key=e.project
           WHERE e.match_key NOT LIKE 'block:%' AND e.sequence=(SELECT max(x.sequence) FROM tracker_project_edits x WHERE x.match_key=e.match_key)
           ORDER BY e.sequence DESC"
        ).map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ProjectRule {
                    token: r.get(0)?,
                    label: r.get(1)?,
                    project: r.get(2)?,
                })
            })
            .map_err(error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(error)
    }

    pub fn edit_project(&self, edit: ProjectEdit) -> Result<String, String> {
        if edit.block_ids.is_empty()
            || edit.block_ids.len() > 10000
            || (edit.recurring && edit.block_ids.len() != 1)
        {
            return Err("Select an activity or a session.".into());
        }
        let tx = self.connection.unchecked_transaction().map_err(error)?;
        let token = uuid::Uuid::new_v4().to_string();
        for id in edit.block_ids {
            let key:Option<String>=tx.query_row("SELECT CASE WHEN ?2 THEN project_match ELSE 'block:' || id END FROM tracker_history WHERE id=?1 AND activity NOT IN ('OFF','AFK','Break')",params![id,edit.recurring],|r|r.get(0)).optional().map_err(error)?.flatten();
            let key = key.ok_or("This activity has no matching project evidence.")?;
            tx.execute(
                "INSERT INTO tracker_project_edits(token,match_key,project) VALUES(?1,?2,?3)",
                params![token, key, edit.project],
            )
            .map_err(error)?;
        }
        tx.commit().map_err(error)?;
        Ok(token)
    }
}
fn error(e: rusqlite::Error) -> String {
    format!("Tracker project history: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracker::{engine::TrackerEngine, report::build_report, Observation, TrackerConfig};
    use std::collections::BTreeMap;

    fn sample(
        engine: &mut TrackerEngine,
        store: &TrackerStore,
        time: i64,
        project: Option<(&str, &str)>,
        app: &str,
    ) -> i64 {
        let config = TrackerConfig {
            change_confirmation_seconds: 0,
            ..Default::default()
        };
        engine
            .observe(
                store,
                &config,
                Observation {
                    observed_at_ms: time,
                    idle_seconds: 0,
                    app_name: app.into(),
                    bundle_id: None,
                    domain: None,
                    window_title: Some("Documentation for release".into()),
                    mimir_context: project.map(|_| "editor".into()),
                    project: project.map(|(key, subject)| ProjectFocus {
                        key: key.into(),
                        name: key.into(),
                        subject: subject.into(),
                    }),
                },
            )
            .unwrap();
        engine.current_id().unwrap()
    }
    #[test]
    fn direct_return_inference_and_session_edits_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tracker.sqlite");
        let store = TrackerStore::open(&path).unwrap();
        let mut engine = TrackerEngine::default();
        let a = Some(("Alpha", "doc"));
        sample(&mut engine, &store, 1000, a, "Mimir");
        let browser = sample(&mut engine, &store, 16000, None, "Chrome");
        sample(&mut engine, &store, 31000, Some(("Alpha", "chat")), "Mimir");
        sample(&mut engine, &store, 46000, Some(("Beta", "doc")), "Mimir");
        let batch = store.interval_batch(100000, 100000, None, "UTC").unwrap();
        assert_eq!(batch[0].project_candidate.as_deref(), Some("Alpha"));
        let context = store.batch_context(&batch).unwrap();
        let prompt = crate::tracker::classification::batch_prompt(&batch, &context, false, "UTC");
        assert!(prompt.contains("[classify for P1]"));
        assert!(!prompt.contains("Alpha") && !prompt.contains("Documentation"));
        store
            .finish_interval_batch(
                &batch,
                &BTreeMap::from([(browser.to_string(), "project".into())]),
                100000,
                false,
            )
            .unwrap();
        let report = build_report(&store, 1000, 46000, "UTC", Some("Alpha")).unwrap();
        assert_eq!(report.totals["Work"], 45);
        let alpha = report.projects.iter().find(|p| p.key == "Alpha").unwrap();
        assert_eq!(alpha.daily_seconds["1970-01-01"], 45);
        assert_eq!(report.days[0].clock_ranges, [[1, 46]]);
        assert_eq!(report.heatmap[0].work_seconds, 45);
        let other = build_report(&store, 1000, 46000, "UTC", Some("Beta")).unwrap();
        assert_eq!(other.heatmap[0].work_seconds, 0);
        assert_eq!(other.heatmap[0].seconds, 45);
        assert_eq!(
            (alpha.seconds, alpha.direct_seconds, alpha.inferred_seconds),
            (45, 30, 15)
        );
        assert_eq!(report.sessions.len(), 1);
        let token = store
            .edit_project(ProjectEdit {
                block_ids: report.sessions[0].block_ids.clone(),
                project: Some("Beta".into()),
                recurring: false,
            })
            .unwrap();
        drop(store);
        let store = TrackerStore::open(&path).unwrap();
        let report = build_report(&store, 1000, 46000, "UTC", Some("Beta")).unwrap();
        assert_eq!(report.sessions[0].seconds, 45);
        assert_eq!(report.projects[0].daily_seconds["1970-01-01"], 45);
        assert!(report.projects[1].daily_seconds.is_empty());
        assert_eq!(
            report
                .projects
                .iter()
                .find(|p| p.key == "Beta")
                .unwrap()
                .manual_seconds,
            45
        );
        store
            .connection
            .execute("DELETE FROM tracker_project_edits WHERE token=?1", [token])
            .unwrap();
        assert_eq!(
            build_report(&store, 16000, 31000, "UTC", Some("Alpha"))
                .unwrap()
                .sessions[0]
                .seconds,
            15
        );
    }
    #[test]
    fn different_projects_breaks_and_long_returns_cannot_bridge() {
        for barrier in ["Beta", "break", "long", "global"] {
            let dir = tempfile::tempdir().unwrap();
            let store = TrackerStore::open(&dir.path().join("tracker.sqlite")).unwrap();
            let mut engine = TrackerEngine::default();
            let a = Some(("Alpha", "doc"));
            sample(&mut engine, &store, 1000, a, "Mimir");
            sample(&mut engine, &store, 16000, None, "Chrome");
            let mut end = 46000;
            match barrier {
                "break" => {
                    engine.start_break(&store, 31000, 20).unwrap();
                }
                "long" => {
                    for i in 2..45 {
                        sample(&mut engine, &store, 1000 + i * 15000, None, "Chrome");
                    }
                    end = 676000;
                }
                "global" => {
                    sample(&mut engine, &store, 31000, None, "Mimir");
                }
                _ => {}
            }
            sample(
                &mut engine,
                &store,
                end,
                if barrier == "Beta" {
                    Some(("Beta", "doc"))
                } else {
                    a
                },
                "Mimir",
            );
            let n: i64 = store
                .connection
                .query_row(
                    "SELECT count(*) FROM tracker_project_evidence WHERE kind='candidate'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0, "{barrier}");
        }
    }
    #[test]
    fn a_recurring_edit_covers_future_titles_and_wins_over_inflight_ai() {
        let dir = tempfile::tempdir().unwrap();
        let store = TrackerStore::open(&dir.path().join("tracker.sqlite")).unwrap();
        let mut engine = TrackerEngine::default();
        let a = Some(("Alpha", "doc"));
        sample(&mut engine, &store, 1000, a, "Mimir");
        let id = sample(&mut engine, &store, 16000, None, "Chrome");
        sample(&mut engine, &store, 31000, a, "Mimir");
        let batch = store.interval_batch(100000, 100000, None, "UTC").unwrap();
        store
            .edit_project(ProjectEdit {
                block_ids: vec![id],
                project: None,
                recurring: true,
            })
            .unwrap();
        store
            .finish_interval_batch(
                &batch,
                &BTreeMap::from([(id.to_string(), "project".into())]),
                100000,
                false,
            )
            .unwrap();
        let future = sample(&mut engine, &store, 46000, None, "Chrome");
        for block in store
            .blocks_in_range(0, 100000)
            .unwrap()
            .iter()
            .filter(|b| b.id == id || b.id == future)
        {
            assert_eq!(block.project_source.as_deref(), Some("manual"));
            assert!(block.project_key.is_none());
        }
    }
}
