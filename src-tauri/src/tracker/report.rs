use super::{
    model::{ActivityCategory, DailyBucket, DurationBucket, HeatCell, TrackerReport},
    store::TrackerStore,
};
use chrono::{DateTime, Datelike, Duration, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use std::collections::{BTreeMap, HashMap};

pub fn build_report(
    store: &TrackerStore,
    start_ms: i64,
    end_ms: i64,
    timezone: &str,
    project_filter: Option<&str>,
) -> Result<TrackerReport, String> {
    if end_ms <= start_ms {
        return Err("Tracker report end must be after its start.".into());
    }
    let timezone = timezone
        .parse::<Tz>()
        .map_err(|_| format!("Tracker timezone '{timezone}' is invalid."))?;
    let mut totals = ActivityCategory::ALL
        .into_iter()
        .map(|category| (category.as_str().to_string(), 0))
        .collect::<BTreeMap<_, _>>();
    let mut app_seconds: HashMap<String, (String, i64)> = HashMap::new();
    let mut subcategory_seconds: HashMap<(String, String), i64> = HashMap::new();
    let mut days: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    // Only the day, week and month charts need clock positions. Allow for DST.
    let show_clock = end_ms.saturating_sub(start_ms) <= Duration::days(32).num_milliseconds();
    let mut work_clock = BTreeMap::new();
    let mut active_clock = BTreeMap::new();
    let mut heatmap: BTreeMap<(u32, u32), HeatCell> = BTreeMap::new();
    let mut longest_work_streak_seconds = 0;
    let mut current_work_streak_seconds = 0;
    let mut previous_work_end: Option<i64> = None;

    let mut projects: BTreeMap<String, super::ProjectTotal> = BTreeMap::new();
    {
        let mut stmt = store
            .connection
            .prepare("SELECT key,name FROM tracker_projects ORDER BY name,key")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (key, name) = row.map_err(|e| e.to_string())?;
            projects.insert(
                key.clone(),
                super::ProjectTotal {
                    key,
                    name,
                    ..Default::default()
                },
            );
        }
    }
    let mut sessions: Vec<super::ProjectSession> = Vec::new();
    let mut session_day = None;
    let total_blocks = store.visit_blocks_in_range(start_ms, end_ms, |block| {
        let clipped_start = block.start_ms.max(start_ms);
        let clipped_end = block.end_ms.min(end_ms);
        if clipped_end <= clipped_start {
            return Ok(());
        }
        let seconds = (clipped_end - clipped_start) / 1000;
        *totals.entry(block.activity.as_str().into()).or_default() += seconds;

        let mut project_days = None;
        if block.activity == ActivityCategory::Work {
            let key = block.project_key.as_deref().unwrap_or("");
            let project = projects
                .entry(key.into())
                .or_insert_with(|| super::ProjectTotal {
                    key: key.into(),
                    name: "Work without a project".into(),
                    ..Default::default()
                });
            project.seconds += seconds;
            project_days = Some(&mut project.daily_seconds);
            match block.project_source.as_deref() {
                Some("direct") => project.direct_seconds += seconds,
                Some("manual") => project.manual_seconds += seconds,
                Some("inferred") => project.inferred_seconds += seconds,
                _ => {}
            }
            if project_filter == Some(key) {
                let day = timezone
                    .timestamp_millis_opt(clipped_start)
                    .single()
                    .map(|t| t.date_naive());
                if !sessions
                    .last()
                    .is_some_and(|s| s.end_ms == clipped_start && day == session_day)
                {
                    sessions.push(super::ProjectSession {
                        start_ms: clipped_start,
                        ..Default::default()
                    });
                }
                let s = sessions.last_mut().unwrap();
                s.end_ms = clipped_end;
                s.seconds += seconds;
                s.block_ids.push(block.id);
                session_day = day;
            }
            if previous_work_end.is_some_and(|end| clipped_start > end + 1_000) {
                longest_work_streak_seconds =
                    longest_work_streak_seconds.max(current_work_streak_seconds);
                current_work_streak_seconds = 0;
            }
            current_work_streak_seconds += seconds;
            previous_work_end = Some(clipped_end);
        } else {
            longest_work_streak_seconds =
                longest_work_streak_seconds.max(current_work_streak_seconds);
            current_work_streak_seconds = 0;
            previous_work_end = None;
        }

        if !matches!(
            block.activity,
            ActivityCategory::Afk | ActivityCategory::Off
        ) {
            if let Some(app_name) = block
                .app_name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                let key = block
                    .bundle_id
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or(app_name)
                    .to_string();
                let entry = app_seconds
                    .entry(key)
                    .or_insert_with(|| (app_name.to_string(), 0));
                entry.1 += seconds;
            }
            let subcategory = block
                .subcategory
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("Uncategorized");
            *subcategory_seconds
                .entry((block.activity.as_str().to_string(), subcategory.to_string()))
                .or_default() += seconds;
        }

        let scoped_work = block.activity == ActivityCategory::Work
            && project_filter
                .is_none_or(|filter| filter == block.project_key.as_deref().unwrap_or(""));
        split_local_hours(clipped_start, clipped_end, timezone, |segment| {
            let date_key = segment.local_start.format("%Y-%m-%d").to_string();
            if show_clock {
                match block.activity {
                    ActivityCategory::Work if scoped_work => {
                        add_clock_range(&mut work_clock, &date_key, &segment);
                    }
                    ActivityCategory::Leisure
                    | ActivityCategory::Other
                    | ActivityCategory::Unknown
                        if project_filter.is_none() && work_clock.is_empty() =>
                    {
                        add_clock_range(&mut active_clock, &date_key, &segment);
                    }
                    _ => {}
                }
            }
            if let Some(by_day) = &mut project_days {
                *by_day.entry(date_key.clone()).or_default() += segment.seconds;
            }
            *days
                .entry(date_key)
                .or_default()
                .entry(block.activity.as_str().to_string())
                .or_default() += segment.seconds;
            if !matches!(
                block.activity,
                ActivityCategory::Afk | ActivityCategory::Off
            ) {
                let weekday = segment.local_start.weekday().num_days_from_monday();
                let hour = segment.local_start.hour();
                let cell = heatmap.entry((weekday, hour)).or_insert_with(|| HeatCell {
                    weekday,
                    hour,
                    ..Default::default()
                });
                cell.seconds += segment.seconds;
                if scoped_work {
                    cell.work_seconds += segment.seconds;
                }
            }
        })?;
        Ok(())
    })?;
    longest_work_streak_seconds = longest_work_streak_seconds.max(current_work_streak_seconds);

    let work = *totals.get(ActivityCategory::Work.as_str()).unwrap_or(&0);
    let leisure = *totals.get(ActivityCategory::Leisure.as_str()).unwrap_or(&0);
    let off = *totals.get(ActivityCategory::Off.as_str()).unwrap_or(&0);
    let total_seconds: i64 = totals.values().sum();
    let total_tracked_seconds = total_seconds.saturating_sub(off);
    let work_leisure_ratio = if leisure > 0 {
        Some(work as f64 / leisure as f64)
    } else {
        None
    };

    let mut top_apps = app_seconds
        .into_iter()
        .map(|(key, (label, seconds))| DurationBucket {
            key,
            label,
            seconds,
            activity: None,
        })
        .collect::<Vec<_>>();
    top_apps.sort_by(|left, right| {
        right
            .seconds
            .cmp(&left.seconds)
            .then_with(|| left.label.cmp(&right.label))
    });
    top_apps.truncate(12);

    let mut subcategories = subcategory_seconds
        .into_iter()
        .filter_map(|((activity, label), seconds)| {
            activity
                .parse::<ActivityCategory>()
                .ok()
                .map(|activity| DurationBucket {
                    key: format!("{}:{}", activity.as_str(), label),
                    label,
                    seconds,
                    activity: Some(activity),
                })
        })
        .collect::<Vec<_>>();
    subcategories.sort_by(|left, right| {
        right
            .seconds
            .cmp(&left.seconds)
            .then_with(|| left.label.cmp(&right.label))
    });
    subcategories.truncate(16);

    // As with the headline, use active time only when the entire report has no Work.
    let mut clock = if work == 0 { active_clock } else { work_clock };
    let days = days
        .into_iter()
        .map(|(date, mut day_totals)| {
            for category in ActivityCategory::ALL {
                day_totals.entry(category.as_str().to_string()).or_default();
            }
            DailyBucket {
                clock_ranges: clock.remove(&date).unwrap_or_default(),
                date,
                totals: day_totals,
            }
        })
        .collect::<Vec<_>>();

    let mut projects: Vec<_> = projects.into_values().collect();
    projects.sort_by(|a, b| {
        b.seconds
            .cmp(&a.seconds)
            .then(a.name.cmp(&b.name))
            .then(a.key.cmp(&b.key))
    });
    Ok(TrackerReport {
        projects,
        sessions,
        start_ms,
        end_ms,
        totals,
        total_tracked_seconds,
        work_leisure_ratio,
        longest_work_streak_seconds,
        top_apps,
        subcategories,
        days,
        heatmap: heatmap.into_values().collect(),
        total_blocks,
    })
}

struct LocalSegment {
    local_start: DateTime<Tz>,
    clock_end: u32,
    seconds: i64,
}

fn add_clock_range(days: &mut BTreeMap<String, Vec<[u32; 2]>>, date: &str, segment: &LocalSegment) {
    let ranges = days.entry(date.into()).or_default();
    let start = segment.local_start.num_seconds_from_midnight();
    let end = segment.clock_end;
    if let Some(last) = ranges.last_mut().filter(|last| last[1] == start) {
        last[1] = end;
    } else {
        ranges.push([start, end]);
    }
}

fn split_local_hours(
    start_ms: i64,
    end_ms: i64,
    timezone: Tz,
    mut visitor: impl FnMut(LocalSegment),
) -> Result<(), String> {
    let mut cursor = DateTime::<Utc>::from_timestamp_millis(start_ms).ok_or_else(|| {
        "Tracker block start timestamp is outside the supported range.".to_string()
    })?;
    let end = DateTime::<Utc>::from_timestamp_millis(end_ms)
        .ok_or_else(|| "Tracker block end timestamp is outside the supported range.".to_string())?;
    let start = cursor;
    while cursor < end {
        let local = cursor.with_timezone(&timezone);
        let next = next_clock_boundary(cursor, local, end);
        // Round elapsed time, not each slice, so the day totals sum to the block.
        let seconds = (next - start).num_seconds() - (cursor - start).num_seconds();
        if seconds > 0 {
            visitor(LocalSegment {
                local_start: local,
                clock_end: local.num_seconds_from_midnight()
                    + (local.timestamp_subsec_millis() + (next - cursor).num_milliseconds() as u32)
                        / 1000,
                seconds,
            });
        }
        if next <= cursor {
            return Err("Tracker report could not advance across a local-hour boundary.".into());
        }
        cursor = next;
    }
    Ok(())
}

// Advance on the elapsed clock and re-read local time at the boundary. Resolving
// the next wall hour directly can skip a repeated hour or fill a missing one.
fn next_clock_boundary(
    cursor: DateTime<Utc>,
    local: DateTime<Tz>,
    end: DateTime<Utc>,
) -> DateTime<Utc> {
    let elapsed = (local.minute() * 60 + local.second()) * 1000 + local.timestamp_subsec_millis();
    let mut next = (cursor + Duration::milliseconds(i64::from(3_600_000 - elapsed))).min(end);

    // Some zones change offset inside an hour. Split there too, so no segment
    // crosses a clock change, including one strictly inside a partial hour.
    let same_offset =
        |time: DateTime<Utc>| time.with_timezone(&local.timezone()).offset() == local.offset();
    if !same_offset(next - Duration::milliseconds(1)) {
        let mut low = cursor;
        while (next - low).num_milliseconds() > 1 {
            let middle = low + Duration::milliseconds((next - low).num_milliseconds() / 2);
            if same_offset(middle) {
                low = middle;
            } else {
                next = middle;
            }
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracker::store::NewActivityBlock;
    use tempfile::TempDir;

    fn timestamp(value: &str) -> i64 {
        value.parse::<DateTime<Utc>>().unwrap().timestamp_millis()
    }

    #[test]
    fn report_clips_blocks_at_range_and_day_boundaries() {
        let directory = TempDir::new().unwrap();
        let store = TrackerStore::open(&directory.path().join("tracker.sqlite")).unwrap();
        store
            .insert_block(NewActivityBlock {
                start_ms: timestamp("2026-07-29T21:30:00Z"),
                end_ms: timestamp("2026-07-30T01:30:00Z"),
                activity: ActivityCategory::Work,
                subcategory: Some("Coding"),
                app_name: Some("Mimir"),
                bundle_id: Some("com.abundanceds.mimir"),
                domain: None,
                window_title: None,
                classification_key: Some("com.abundanceds.mimir"),
                source: "test",
                off_reason: None,
            })
            .unwrap();
        let report = build_report(
            &store,
            timestamp("2026-07-29T22:00:00Z"),
            timestamp("2026-07-30T01:00:00Z"),
            "Europe/Berlin",
            None,
        )
        .unwrap();
        assert_eq!(report.totals["Work"], 3 * 60 * 60);
        assert_eq!(report.days.len(), 1);
        assert_eq!(report.days[0].date, "2026-07-30");

        let overnight = build_report(
            &store,
            timestamp("2026-07-29T21:30:00.500Z"),
            timestamp("2026-07-29T22:30:00.500Z"),
            "Europe/Berlin",
            None,
        )
        .unwrap();
        let unassigned = &overnight.projects[0];
        assert_eq!(unassigned.key, "");
        assert_eq!(unassigned.daily_seconds["2026-07-29"], 1799);
        assert_eq!(unassigned.daily_seconds["2026-07-30"], 1801);
        assert_eq!(unassigned.seconds, 3600);
        assert_eq!(overnight.days[0].clock_ranges, [[84600, 86400]]);
        assert_eq!(overnight.days[1].clock_ranges, [[0, 1800]]);
    }

    #[test]
    fn clock_ranges_exclude_breaks_and_gaps_and_fall_back_to_activity_before_classification() {
        let directory = TempDir::new().unwrap();
        let store = TrackerStore::open(&directory.path().join("tracker.sqlite")).unwrap();
        let start = timestamp("2026-07-29T00:00:00Z");
        let at = |hour| start + hour * 3_600_000_i64;
        for (hour, activity) in [
            (8, ActivityCategory::Unknown),
            (9, ActivityCategory::Break),
            (10, ActivityCategory::Leisure),
            (12, ActivityCategory::Work),
            (13, ActivityCategory::Work),
            (14, ActivityCategory::Afk),
            (16, ActivityCategory::Work),
        ] {
            store
                .insert_block(NewActivityBlock {
                    start_ms: at(hour),
                    end_ms: at(hour + 1),
                    activity,
                    subcategory: None,
                    app_name: None,
                    bundle_id: None,
                    domain: None,
                    window_title: None,
                    classification_key: None,
                    source: "test",
                    off_reason: None,
                })
                .unwrap();
        }
        let ranges = |hours, filter| {
            build_report(&store, start, at(hours), "UTC", filter)
                .unwrap()
                .days[0]
                .clock_ranges
                .clone()
        };
        assert_eq!(ranges(12, None), [[28800, 32400], [36000, 39600]]);
        assert_eq!(ranges(24, None), [[43200, 50400], [57600, 61200]]);
        assert_eq!(ranges(24, Some("")), ranges(24, None));
        assert!(ranges(24, Some("other")).is_empty());
        assert!(ranges(24 * 365, None).is_empty());

        // The yearly overlay needs only the scoped Work totals, not individual ranges.
        let hours = |filter| {
            build_report(&store, start, at(24 * 365), "UTC", filter)
                .unwrap()
                .heatmap
                .into_iter()
                .filter(|cell| cell.work_seconds > 0)
                .map(|cell| (cell.weekday, cell.hour, cell.work_seconds))
                .collect::<Vec<_>>()
        };
        assert_eq!(hours(None), [(2, 12, 3600), (2, 13, 3600), (2, 16, 3600)]);
        assert_eq!(hours(Some("")), hours(None));
        assert!(hours(Some("other")).is_empty());
    }

    #[test]
    fn repeated_hour_uses_the_same_clock_positions_without_losing_elapsed_time() {
        let mut ranges = BTreeMap::new();
        let mut seconds = 0;
        split_local_hours(
            timestamp("2026-10-25T00:30:00Z"),
            timestamp("2026-10-25T01:15:00Z"),
            chrono_tz::Europe::Berlin,
            |segment| {
                seconds += segment.seconds;
                add_clock_range(&mut ranges, "day", &segment);
            },
        )
        .unwrap();
        assert_eq!(seconds, 2700);
        assert_eq!(ranges["day"], [[9000, 10800], [7200, 8100]]);
    }

    #[test]
    fn spring_forward_does_not_invent_an_hour() {
        let directory = TempDir::new().unwrap();
        let store = TrackerStore::open(&directory.path().join("tracker.sqlite")).unwrap();
        let start = timestamp("2026-03-29T00:30:00Z");
        let end = timestamp("2026-03-29T02:30:00Z");
        store
            .insert_block(NewActivityBlock {
                start_ms: start,
                end_ms: end,
                activity: ActivityCategory::Work,
                subcategory: None,
                app_name: Some("Editor"),
                bundle_id: None,
                domain: None,
                window_title: None,
                classification_key: Some("Editor"),
                source: "test",
                off_reason: None,
            })
            .unwrap();
        let report = build_report(&store, start, end, "Europe/Berlin", None).unwrap();
        assert_eq!(report.totals["Work"], 2 * 60 * 60);
        assert_eq!(report.days[0].clock_ranges, [[5400, 7200], [10800, 16200]]);
        assert_eq!(
            report.heatmap.iter().map(|cell| cell.seconds).sum::<i64>(),
            2 * 60 * 60
        );
    }
}
