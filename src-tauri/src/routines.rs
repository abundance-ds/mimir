use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use cron::Schedule;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RoutineOverlap {
    #[default]
    Skip,
    Parallel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MissedFirePolicy {
    Skip,
    #[default]
    RunOnce,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineDefinition {
    pub id: String,
    pub title: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Cron expression; a routine without one is manual-only and never
    /// enters the planner. It still runs through `run_now`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preset: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default)]
    pub overlap: RoutineOverlap,
    #[serde(default)]
    pub missed: MissedFirePolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Interactive runs open the agent's live session seeded with the
    /// prompt instead of the headless one-shot adapter, so the user can
    /// send follow-up messages in the terminal.
    #[serde(default, skip_serializing_if = "is_false")]
    pub interactive: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineDiagnostic {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineSource {
    pub path: String,
    pub revision: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineCatalog {
    pub directory: String,
    pub routines: Vec<RoutineDefinition>,
    pub diagnostics: Vec<RoutineDiagnostic>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, RoutineSource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RoutineFireReason {
    Scheduled,
    Missed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineFire {
    pub routine_id: String,
    pub scheduled_for: String,
    pub observed_at: String,
    pub reason: RoutineFireReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineSkip {
    pub routine_id: String,
    pub scheduled_for: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineTick {
    pub fires: Vec<RoutineFire>,
    pub skips: Vec<RoutineSkip>,
    pub next_fires: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutinePlannerState {
    #[serde(default)]
    pub next_fires: BTreeMap<String, String>,
}

pub fn default_routines_dir() -> Result<PathBuf, String> {
    dirs::home_dir()
        .map(|home| home.join(".mimir").join("routines"))
        .ok_or_else(|| "Could not resolve the home directory for routines.".to_string())
}

pub fn load_catalog(directory: &Path) -> RoutineCatalog {
    let mut catalog = RoutineCatalog {
        directory: directory.to_string_lossy().into_owned(),
        ..RoutineCatalog::default()
    };

    let mut paths = match fs::read_dir(directory) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("toml"))
            .collect::<Vec<_>>(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return catalog,
        Err(error) => {
            catalog.diagnostics.push(RoutineDiagnostic {
                path: catalog.directory.clone(),
                field: None,
                message: format!("Could not read routines directory: {error}"),
            });
            return catalog;
        }
    };
    paths.sort();

    let mut ids = HashSet::new();
    for path in paths {
        let display_path = path.to_string_lossy().into_owned();
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) => {
                catalog.diagnostics.push(RoutineDiagnostic {
                    path: display_path,
                    field: None,
                    message: format!("Could not read routine: {error}"),
                });
                continue;
            }
        };
        let definition = match toml::from_str::<RoutineDefinition>(&source) {
            Ok(definition) => definition,
            Err(error) => {
                catalog.diagnostics.push(RoutineDiagnostic {
                    path: display_path,
                    field: None,
                    message: format!("Invalid TOML: {error}"),
                });
                continue;
            }
        };
        if let Err((field, message)) = validate_definition(&definition) {
            catalog.diagnostics.push(RoutineDiagnostic {
                path: display_path,
                field: Some(field),
                message,
            });
            continue;
        }
        if !ids.insert(definition.id.clone()) {
            catalog.diagnostics.push(RoutineDiagnostic {
                path: display_path,
                field: Some("id".into()),
                message: format!("Duplicate routine id '{}'.", definition.id),
            });
            continue;
        }
        catalog.sources.insert(
            definition.id.clone(),
            RoutineSource {
                path: display_path,
                revision: source_revision(source.as_bytes()),
            },
        );
        catalog.routines.push(definition);
    }

    catalog
        .routines
        .sort_by(|left, right| left.title.cmp(&right.title).then(left.id.cmp(&right.id)));
    catalog
}

pub fn source_revision(contents: &[u8]) -> String {
    format!("{:x}", Sha256::digest(contents))
}

pub fn validate_definition(definition: &RoutineDefinition) -> Result<(), (String, String)> {
    validate_id(&definition.id).map_err(|message| ("id".into(), message))?;
    if definition.title.trim().is_empty() {
        return Err(("title".into(), "Title must not be empty.".into()));
    }
    let agent = definition
        .agent
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if agent.is_some() {
        if !definition.preset.trim().is_empty() || !definition.prompt.trim().is_empty() {
            return Err((
                "agent".into(),
                "Agent is mutually exclusive with preset and prompt.".into(),
            ));
        }
    } else {
        if definition.preset.trim().is_empty() {
            return Err((
                "preset".into(),
                "Preset must not be empty when agent is absent.".into(),
            ));
        }
        if definition.prompt.trim().is_empty() {
            return Err((
                "prompt".into(),
                "Prompt must not be empty when agent is absent.".into(),
            ));
        }
    }
    if definition.prompt.contains('\0') {
        return Err(("prompt".into(), "Prompt must not contain NUL bytes.".into()));
    }
    if let Some(workspace) = &definition.workspace {
        if workspace.trim().is_empty() || workspace.contains('\0') {
            return Err((
                "workspace".into(),
                "Workspace must be a non-empty path without NUL bytes.".into(),
            ));
        }
    }
    parse_timezone(&definition.timezone).map_err(|message| ("timezone".into(), message))?;
    if let Some(schedule) = &definition.schedule {
        if schedule.trim().is_empty() {
            return Err((
                "schedule".into(),
                "Remove the schedule field for a manual routine, or provide a cron expression."
                    .into(),
            ));
        }
        parse_schedule(schedule).map_err(|message| ("schedule".into(), message))?;
    }
    Ok(())
}

pub fn next_fire(
    definition: &RoutineDefinition,
    after: DateTime<Utc>,
) -> Result<DateTime<Utc>, String> {
    let timezone = parse_timezone(&definition.timezone)?;
    let schedule = definition
        .schedule
        .as_deref()
        .ok_or_else(|| format!("Routine '{}' is manual-only.", definition.id))?;
    let schedule = parse_schedule(schedule)?;
    schedule
        .after(&after.with_timezone(&timezone))
        .next()
        .map(|next| next.with_timezone(&Utc))
        .ok_or_else(|| format!("Routine '{}' has no future fire time.", definition.id))
}

pub fn reconcile_tick(
    catalog: &RoutineCatalog,
    state: &mut RoutinePlannerState,
    observed_at: DateTime<Utc>,
    running_routines: &HashSet<String>,
) -> RoutineTick {
    let mut tick = RoutineTick::default();
    let live_ids = catalog
        .routines
        .iter()
        .map(|routine| routine.id.as_str())
        .collect::<HashSet<_>>();
    state
        .next_fires
        .retain(|routine_id, _| live_ids.contains(routine_id.as_str()));

    for routine in &catalog.routines {
        if !routine.enabled || routine.schedule.is_none() {
            state.next_fires.remove(&routine.id);
            continue;
        }

        let stored_next = state
            .next_fires
            .get(&routine.id)
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc));

        let Some(scheduled_for) = stored_next else {
            if let Ok(next) = next_fire(routine, observed_at) {
                state
                    .next_fires
                    .insert(routine.id.clone(), next.to_rfc3339());
            }
            continue;
        };

        if scheduled_for > observed_at {
            continue;
        }

        let overdue = observed_at
            .signed_duration_since(scheduled_for)
            .num_seconds()
            > 1;
        if overdue && routine.missed == MissedFirePolicy::Skip {
            tick.skips.push(RoutineSkip {
                routine_id: routine.id.clone(),
                scheduled_for: scheduled_for.to_rfc3339(),
                reason: "missed-fire-policy".into(),
            });
        } else if running_routines.contains(&routine.id) && routine.overlap == RoutineOverlap::Skip
        {
            tick.skips.push(RoutineSkip {
                routine_id: routine.id.clone(),
                scheduled_for: scheduled_for.to_rfc3339(),
                reason: "previous-run-active".into(),
            });
        } else {
            tick.fires.push(RoutineFire {
                routine_id: routine.id.clone(),
                scheduled_for: scheduled_for.to_rfc3339(),
                observed_at: observed_at.to_rfc3339(),
                reason: if overdue {
                    RoutineFireReason::Missed
                } else {
                    RoutineFireReason::Scheduled
                },
            });
        }

        match next_fire(routine, observed_at) {
            Ok(next) => {
                state
                    .next_fires
                    .insert(routine.id.clone(), next.to_rfc3339());
            }
            Err(_) => {
                state.next_fires.remove(&routine.id);
            }
        }
    }

    tick.next_fires = state.next_fires.clone();
    tick
}

fn default_enabled() -> bool {
    true
}

fn default_timezone() -> String {
    "local".into()
}

fn parse_timezone(value: &str) -> Result<Tz, String> {
    if value.trim().is_empty() || value == "local" {
        let detected = iana_time_zone::get_timezone().ok();
        let env_tz = std::env::var("TZ").ok();
        return Ok(resolve_local_timezone(
            detected.as_deref(),
            env_tz.as_deref(),
        ));
    }
    value
        .parse::<Tz>()
        .map_err(|_| format!("Unknown IANA timezone '{value}'."))
}

fn resolve_local_timezone(detected: Option<&str>, env_tz: Option<&str>) -> Tz {
    if let Some(tz) = detected.and_then(|value| value.trim().parse::<Tz>().ok()) {
        return tz;
    }
    if let Some(tz) = env_tz.and_then(|value| {
        let trimmed = value.trim();
        let stripped = trimmed.strip_prefix(':').unwrap_or(trimmed);
        stripped.parse::<Tz>().ok()
    }) {
        return tz;
    }
    Tz::UTC
}

fn parse_schedule(value: &str) -> Result<Schedule, String> {
    let normalized = normalize_schedule(value)?;
    Schedule::from_str(&normalized).map_err(|error| format!("Invalid cron expression: {error}"))
}

fn normalize_schedule(value: &str) -> Result<String, String> {
    let fields = value.split_whitespace().collect::<Vec<_>>();
    match fields.len() {
        5 => {
            // Five-field files use conventional cron numbering (0/7 Sunday,
            // 1 Monday). The parser's seconds-aware syntax uses 1 Sunday, so
            // translate only the day-of-week field while adding seconds/year.
            let day_of_week = normalize_standard_day_of_week(fields[4])?;
            Ok(format!(
                "0 {} {} {} {} {} *",
                fields[0], fields[1], fields[2], fields[3], day_of_week
            ))
        }
        6 | 7 => Ok(fields.join(" ")),
        count => Err(format!(
            "Cron expression must have 5, 6, or 7 fields; found {count}."
        )),
    }
}

fn normalize_standard_day_of_week(value: &str) -> Result<String, String> {
    value
        .split(',')
        .map(|part| {
            let (base, step) = part
                .split_once('/')
                .map(|(base, step)| (base, Some(step)))
                .unwrap_or((part, None));
            if base == "*"
                || base
                    .chars()
                    .any(|character| character.is_ascii_alphabetic())
            {
                return Ok(match step {
                    Some(step) => format!("{base}/{step}"),
                    None => base.to_string(),
                });
            }
            if let Some((start, end)) = base.split_once('-') {
                let start_raw = parse_standard_weekday(start)?;
                let end_raw = parse_standard_weekday(end)?;
                if end_raw == 7 && start_raw <= end_raw {
                    if let Some(step) = step {
                        let step_value = step
                            .parse::<usize>()
                            .ok()
                            .filter(|value| *value > 0)
                            .ok_or_else(|| format!("Invalid day-of-week step '{step}'."))?;
                        let mut mapped = Vec::new();
                        for day in (start_raw..=end_raw).step_by(step_value) {
                            let cron_day = map_standard_weekday_num(day);
                            if !mapped.contains(&cron_day) {
                                mapped.push(cron_day);
                            }
                        }
                        return Ok(mapped
                            .into_iter()
                            .map(|day| day.to_string())
                            .collect::<Vec<_>>()
                            .join(","));
                    }
                    return Ok(match start_raw {
                        0 | 1 => "1-7".to_string(),
                        7 => "1".to_string(),
                        6 => "7,1".to_string(),
                        start_day => format!("{}-7,1", map_standard_weekday_num(start_day)),
                    });
                }
                let normalized = format!(
                    "{}-{}",
                    map_standard_weekday_num(start_raw),
                    map_standard_weekday_num(end_raw)
                );
                return Ok(match step {
                    Some(step) => format!("{normalized}/{step}"),
                    None => normalized,
                });
            }
            let normalized = map_standard_weekday(base)?.to_string();
            Ok(match step {
                Some(step) => format!("{normalized}/{step}"),
                None => normalized,
            })
        })
        .collect::<Result<Vec<_>, String>>()
        .map(|parts| parts.join(","))
}

fn parse_standard_weekday(value: &str) -> Result<u8, String> {
    let weekday = value
        .parse::<u8>()
        .map_err(|_| format!("Invalid day-of-week value '{value}'."))?;
    if weekday <= 7 {
        Ok(weekday)
    } else {
        Err(format!(
            "Day-of-week value '{weekday}' must be between 0 and 7."
        ))
    }
}

fn map_standard_weekday_num(weekday: u8) -> u8 {
    match weekday {
        0 | 7 => 1,
        1..=6 => weekday + 1,
        _ => unreachable!("validated standard weekday is 0..=7"),
    }
}

fn map_standard_weekday(value: &str) -> Result<u8, String> {
    Ok(map_standard_weekday_num(parse_standard_weekday(value)?))
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err("Id must be 1-64 ASCII letters, numbers, hyphens, or underscores.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, TimeZone, Timelike};
    use tempfile::tempdir;

    fn routine(schedule: &str) -> RoutineDefinition {
        RoutineDefinition {
            id: "daily-review".into(),
            title: "Daily review".into(),
            enabled: true,
            schedule: Some(schedule.into()),
            timezone: "Europe/Berlin".into(),
            agent: None,
            preset: "claude-headless".into(),
            prompt: "Review recent changes and leave comments.".into(),
            overlap: RoutineOverlap::Skip,
            missed: MissedFirePolicy::RunOnce,
            workspace: None,
            interactive: false,
        }
    }

    #[test]
    fn five_field_cron_is_normalized_and_computes_in_requested_timezone() {
        let definition = routine("30 8 * * 1-5");
        let after = Utc.with_ymd_and_hms(2026, 7, 24, 12, 0, 0).unwrap();
        let next = next_fire(&definition, after).unwrap();
        let berlin = next.with_timezone(&chrono_tz::Europe::Berlin);
        assert_eq!(berlin.weekday(), chrono::Weekday::Mon);
        assert_eq!((berlin.hour(), berlin.minute()), (8, 30));
    }

    #[test]
    fn dst_transition_never_synthesizes_a_nonexistent_local_time() {
        let definition = routine("30 2 * * *");
        let after = Utc.with_ymd_and_hms(2026, 3, 28, 23, 0, 0).unwrap();
        let next = next_fire(&definition, after).unwrap();
        let berlin = next.with_timezone(&chrono_tz::Europe::Berlin);
        assert!(berlin.date_naive() >= chrono::NaiveDate::from_ymd_opt(2026, 3, 29).unwrap());
        assert_ne!(
            (berlin.date_naive(), berlin.hour(), berlin.minute()),
            (chrono::NaiveDate::from_ymd_opt(2026, 3, 29).unwrap(), 2, 30)
        );
    }

    #[test]
    fn catalog_keeps_valid_files_and_reports_precise_invalid_ones() {
        let directory = tempdir().unwrap();
        fs::write(
            directory.path().join("review.toml"),
            r#"
id = "review"
title = "Review"
schedule = "0 9 * * 1-5"
timezone = "Europe/Berlin"
preset = "codex"
prompt = "Review the latest files."
"#,
        )
        .unwrap();
        fs::write(
            directory.path().join("broken.toml"),
            r#"
id = "broken"
title = "Broken"
schedule = "whenever"
preset = "codex"
prompt = "Try."
"#,
        )
        .unwrap();

        let catalog = load_catalog(directory.path());
        assert_eq!(catalog.routines.len(), 1);
        assert_eq!(catalog.routines[0].id, "review");
        let source = catalog.sources.get("review").unwrap();
        assert!(source.path.ends_with("review.toml"));
        assert_eq!(
            source.revision,
            source_revision(&fs::read(&source.path).unwrap())
        );
        assert_eq!(catalog.diagnostics.len(), 1);
        assert_eq!(catalog.diagnostics[0].field.as_deref(), Some("schedule"));
        assert!(catalog.diagnostics[0].path.ends_with("broken.toml"));
    }

    #[test]
    fn catalog_reports_duplicate_ids_without_hiding_first_definition() {
        let directory = tempdir().unwrap();
        let source = r#"
id = "review"
title = "Review"
schedule = "0 9 * * *"
timezone = "UTC"
preset = "codex"
prompt = "Review."
"#;
        fs::write(directory.path().join("a.toml"), source).unwrap();
        fs::write(directory.path().join("b.toml"), source).unwrap();

        let catalog = load_catalog(directory.path());
        assert_eq!(catalog.routines.len(), 1);
        assert_eq!(catalog.diagnostics.len(), 1);
        assert!(catalog.diagnostics[0].message.contains("Duplicate"));
    }

    #[test]
    fn first_tick_arms_without_backfilling_and_due_tick_runs_once() {
        let definition = routine("* * * * *");
        let catalog = RoutineCatalog {
            routines: vec![definition],
            ..RoutineCatalog::default()
        };
        let mut state = RoutinePlannerState::default();
        let start = Utc.with_ymd_and_hms(2026, 7, 25, 10, 0, 10).unwrap();

        let armed = reconcile_tick(&catalog, &mut state, start, &HashSet::new());
        assert!(armed.fires.is_empty());
        let scheduled = DateTime::parse_from_rfc3339(state.next_fires.get("daily-review").unwrap())
            .unwrap()
            .with_timezone(&Utc);

        let due = reconcile_tick(
            &catalog,
            &mut state,
            scheduled + chrono::Duration::seconds(1),
            &HashSet::new(),
        );
        assert_eq!(due.fires.len(), 1);
        assert_eq!(due.fires[0].reason, RoutineFireReason::Scheduled);
    }

    #[test]
    fn sleep_wake_collapses_missed_fires_to_one_and_rearms_after_now() {
        let definition = routine("* * * * *");
        let catalog = RoutineCatalog {
            routines: vec![definition],
            ..RoutineCatalog::default()
        };
        let mut state = RoutinePlannerState::default();
        let start = Utc.with_ymd_and_hms(2026, 7, 25, 10, 0, 10).unwrap();
        reconcile_tick(&catalog, &mut state, start, &HashSet::new());

        let wake = start + chrono::Duration::hours(5);
        let tick = reconcile_tick(&catalog, &mut state, wake, &HashSet::new());
        assert_eq!(tick.fires.len(), 1);
        assert_eq!(tick.fires[0].reason, RoutineFireReason::Missed);
        let next = DateTime::parse_from_rfc3339(state.next_fires.get("daily-review").unwrap())
            .unwrap()
            .with_timezone(&Utc);
        assert!(next > wake);
    }

    #[test]
    fn overlap_and_missed_policies_skip_with_explicit_reasons() {
        let overlap = routine("* * * * *");
        let mut missed = overlap.clone();
        missed.id = "missed".into();
        missed.missed = MissedFirePolicy::Skip;
        let catalog = RoutineCatalog {
            routines: vec![overlap.clone(), missed],
            ..RoutineCatalog::default()
        };
        let start = Utc.with_ymd_and_hms(2026, 7, 25, 10, 0, 10).unwrap();
        let due = start + chrono::Duration::hours(1);
        let scheduled = (start + chrono::Duration::minutes(1)).to_rfc3339();
        let mut state = RoutinePlannerState {
            next_fires: BTreeMap::from([
                (overlap.id.clone(), scheduled.clone()),
                ("missed".into(), scheduled),
            ]),
        };
        let running = HashSet::from([overlap.id.clone()]);

        let tick = reconcile_tick(&catalog, &mut state, due, &running);
        assert_eq!(tick.fires.len(), 0);
        assert_eq!(tick.skips.len(), 2);
        assert!(tick
            .skips
            .iter()
            .any(|skip| skip.reason == "previous-run-active"));
        assert!(tick
            .skips
            .iter()
            .any(|skip| skip.reason == "missed-fire-policy"));
    }

    #[test]
    fn manual_routine_without_schedule_is_valid_and_never_planned() {
        let mut definition = routine("* * * * *");
        definition.schedule = None;
        assert!(validate_definition(&definition).is_ok());
        assert!(next_fire(&definition, Utc::now()).is_err());

        let catalog = RoutineCatalog {
            routines: vec![definition],
            ..RoutineCatalog::default()
        };
        let mut state = RoutinePlannerState {
            next_fires: BTreeMap::from([("daily-review".into(), Utc::now().to_rfc3339())]),
        };
        let tick = reconcile_tick(&catalog, &mut state, Utc::now(), &HashSet::new());
        assert!(tick.fires.is_empty());
        assert!(tick.skips.is_empty());
        assert!(state.next_fires.is_empty());
    }

    #[test]
    fn empty_schedule_string_is_rejected_with_manual_hint() {
        let mut definition = routine("* * * * *");
        definition.schedule = Some("   ".into());
        let (field, message) = validate_definition(&definition).unwrap_err();
        assert_eq!(field, "schedule");
        assert!(message.contains("manual"));
    }

    #[test]
    fn manual_routine_toml_round_trips_without_schedule_line() {
        let mut definition = routine("* * * * *");
        definition.schedule = None;
        let serialized = toml::to_string_pretty(&definition).unwrap();
        assert!(!serialized.contains("schedule"));
        let parsed = toml::from_str::<RoutineDefinition>(&serialized).unwrap();
        assert_eq!(parsed, definition);
    }

    #[test]
    fn interactive_flag_round_trips_and_stays_out_of_headless_toml() {
        let headless = routine("* * * * *");
        let serialized = toml::to_string_pretty(&headless).unwrap();
        assert!(!serialized.contains("interactive"));
        assert!(
            !toml::from_str::<RoutineDefinition>(&serialized)
                .unwrap()
                .interactive
        );

        let mut interactive = routine("* * * * *");
        interactive.interactive = true;
        let serialized = toml::to_string_pretty(&interactive).unwrap();
        assert!(serialized.contains("interactive = true"));
        assert_eq!(
            toml::from_str::<RoutineDefinition>(&serialized).unwrap(),
            interactive
        );
    }

    #[test]
    fn agent_package_replaces_preset_and_prompt_in_toml() {
        let mut definition = routine("* * * * *");
        definition.agent = Some("evidence-sweep".into());
        definition.preset.clear();
        definition.prompt.clear();
        assert!(validate_definition(&definition).is_ok());
        let serialized = toml::to_string_pretty(&definition).unwrap();
        assert!(serialized.contains("agent = \"evidence-sweep\""));
        assert!(!serialized.contains("preset ="));
        assert!(!serialized.contains("prompt ="));

        definition.preset = "codex".into();
        assert_eq!(validate_definition(&definition).unwrap_err().0, "agent");
    }

    #[test]
    fn disabled_routine_is_removed_from_planner_state() {
        let mut definition = routine("* * * * *");
        definition.enabled = false;
        let catalog = RoutineCatalog {
            routines: vec![definition],
            ..RoutineCatalog::default()
        };
        let mut state = RoutinePlannerState {
            next_fires: BTreeMap::from([("daily-review".into(), Utc::now().to_rfc3339())]),
        };
        let tick = reconcile_tick(&catalog, &mut state, Utc::now(), &HashSet::new());
        assert!(tick.fires.is_empty());
        assert!(state.next_fires.is_empty());
    }

    #[test]
    fn local_timezone_prefers_system_iana_then_posix_tz_then_utc() {
        assert_eq!(
            resolve_local_timezone(Some("Europe/Berlin"), Some("America/New_York")),
            chrono_tz::Europe::Berlin
        );
        assert_eq!(
            resolve_local_timezone(None, Some(":Europe/Berlin")),
            chrono_tz::Europe::Berlin
        );
        assert_eq!(
            resolve_local_timezone(Some("Not/A_Zone"), Some("America/New_York")),
            chrono_tz::America::New_York
        );
        assert_eq!(resolve_local_timezone(None, Some("Invalid")), Tz::UTC);
        assert_eq!(resolve_local_timezone(None, None), Tz::UTC);
    }

    #[test]
    fn five_field_cron_ranges_ending_in_sunday_seven_parse_and_fire_on_expected_weekdays() {
        use chrono::Weekday;

        // 2026-07-20 is a Monday; collect all distinct weekdays matched over 7 days.
        let monday_start = Utc.with_ymd_and_hms(2026, 7, 20, 0, 0, 0).unwrap();
        let weekdays_for = |dow: &str| -> Vec<Weekday> {
            let mut def = routine(&format!("0 9 * * {dow}"));
            def.timezone = "UTC".into();
            let schedule = parse_schedule(def.schedule.as_deref().unwrap()).unwrap();
            let mut days = schedule
                .after(&monday_start)
                .take(7)
                .filter(|dt| *dt < monday_start + chrono::Duration::days(7))
                .map(|dt| dt.weekday())
                .collect::<Vec<_>>();
            days.dedup();
            days
        };

        assert_eq!(
            weekdays_for("5-7"),
            vec![Weekday::Fri, Weekday::Sat, Weekday::Sun]
        );
        assert_eq!(weekdays_for("6-7"), vec![Weekday::Sat, Weekday::Sun]);
        assert_eq!(
            weekdays_for("1-7"),
            vec![
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
                Weekday::Sat,
                Weekday::Sun,
            ]
        );
        assert_eq!(
            weekdays_for("0-7"),
            vec![
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
                Weekday::Sat,
                Weekday::Sun,
            ]
        );
        assert_eq!(weekdays_for("7"), vec![Weekday::Sun]);
        assert_eq!(weekdays_for("5-7/2"), vec![Weekday::Fri, Weekday::Sun]);
    }
}
