use super::{
    model::{ActivityCategory, Observation, TrackerConfig},
    store::{NewActivityBlock, TrackerStore},
};

#[derive(Debug, Clone)]
struct CurrentActivity {
    project_focused: bool,
    block_id: i64,
    key: String,
    start_ms: i64,
    end_ms: i64,
    activity: ActivityCategory,
}

#[derive(Debug, Clone)]
struct Candidate {
    key: String,
    first_seen_ms: i64,
    observation: Observation,
}

#[derive(Debug, Default)]
pub struct TrackerEngine {
    current: Option<CurrentActivity>,
    candidate: Option<Candidate>,
    gap_limit_ms: i64,
}

impl TrackerEngine {
    pub fn current_id(&self) -> Option<i64> {
        self.current.as_ref().map(|block| block.block_id)
    }

    pub fn observe(
        &mut self,
        store: &TrackerStore,
        config: &TrackerConfig,
        observation: Observation,
    ) -> Result<bool, String> {
        if observation.observed_at_ms <= 0 {
            return Err("Tracker observation timestamp is invalid.".into());
        }

        // A suspended worker has no evidence for the gap. Do not extend the
        // last foreground title across sleep, stalls, or failed samples.
        let gap_limit =
            (config.poll_interval_seconds.saturating_mul(3).max(60) as i64).saturating_mul(1000);
        self.gap_limit_ms = gap_limit;
        if let Some(last) = self.current.as_ref().map(|c| c.end_ms) {
            if observation.observed_at_ms.saturating_sub(last) > gap_limit {
                let gap_end = if observation.idle_seconds >= config.afk_threshold_seconds {
                    observation
                        .observed_at_ms
                        .saturating_sub((observation.idle_seconds as i64).saturating_mul(1000))
                        .max(last)
                } else {
                    observation.observed_at_ms
                };
                self.recover_off_gap(store, last, gap_end, "sampling-gap")?;
            }
        }

        if observation.app_name.eq_ignore_ascii_case("loginwindow")
            || observation.bundle_id.as_deref() == Some("com.apple.loginwindow")
        {
            self.candidate = None;
            return self.transition_system(
                store,
                "__locked__",
                ActivityCategory::Afk,
                None,
                observation.observed_at_ms,
                observation.observed_at_ms,
                "native",
                Some("screen-locked"),
            );
        }

        if observation.idle_seconds >= config.afk_threshold_seconds {
            let idle_start = observation
                .observed_at_ms
                .saturating_sub((observation.idle_seconds as i64).saturating_mul(1000));
            return self.transition_system(
                store,
                "__afk__",
                ActivityCategory::Afk,
                None,
                idle_start,
                observation.observed_at_ms,
                "native",
                None,
            );
        }

        if observation.app_name.trim().is_empty() {
            return self.pause(store, observation.observed_at_ms, "foreground-unavailable");
        }

        let key = observation.activity_key();
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.key == key)
        {
            self.candidate = None;
            return self.extend_current(store, observation.observed_at_ms);
        }

        if self.current.as_ref().is_some_and(|c| c.project_focused)
            || observation.mimir_context.is_some()
            || self.current.is_none()
            || self.current.as_ref().is_some_and(|c| {
                matches!(
                    c.activity,
                    ActivityCategory::Off | ActivityCategory::Afk | ActivityCategory::Break
                )
            })
            || super::classification::is_browser(
                observation.bundle_id.as_deref(),
                &observation.app_name,
            )
        {
            self.candidate = None;
            return self.start_observation(store, observation.observed_at_ms, observation);
        }

        let confirmation_ms = (config.change_confirmation_seconds as i64).saturating_mul(1000);
        if confirmation_ms == 0 {
            self.candidate = None;
            return self.start_observation(store, observation.observed_at_ms, observation);
        }

        match self.candidate.as_mut() {
            Some(candidate) if candidate.key == key => {
                candidate.observation = observation.clone();
                if observation
                    .observed_at_ms
                    .saturating_sub(candidate.first_seen_ms)
                    >= confirmation_ms
                {
                    let candidate = self.candidate.take().expect("candidate exists");
                    self.start_observation(store, candidate.first_seen_ms, candidate.observation)
                } else {
                    self.extend_current(store, observation.observed_at_ms)
                }
            }
            _ => {
                self.candidate = Some(Candidate {
                    key,
                    first_seen_ms: observation.observed_at_ms,
                    observation,
                });
                self.extend_current(store, self.candidate.as_ref().unwrap().first_seen_ms)
            }
        }
    }

    pub fn pause(
        &mut self,
        store: &TrackerStore,
        at_ms: i64,
        reason: &str,
    ) -> Result<bool, String> {
        self.candidate = None;
        let start = self
            .current
            .as_ref()
            .map(|c| c.end_ms)
            .filter(|last| at_ms.saturating_sub(*last) > self.gap_limit_ms.max(60_000))
            .unwrap_or(at_ms);
        self.transition_system(
            store,
            &format!("__off__:{reason}"),
            ActivityCategory::Off,
            None,
            start,
            at_ms,
            "native",
            Some(reason),
        )
    }

    pub fn start_break(
        &mut self,
        store: &TrackerStore,
        at_ms: i64,
        minutes: u64,
    ) -> Result<bool, String> {
        self.candidate = None;
        self.transition_system(
            store,
            "__break__",
            ActivityCategory::Break,
            Some(&format!("{minutes}min break")),
            at_ms,
            at_ms,
            "manual",
            None,
        )
    }

    pub fn extend_break(&mut self, store: &TrackerStore, at_ms: i64) -> Result<bool, String> {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.activity == ActivityCategory::Break)
        {
            return self.extend_current(store, at_ms);
        }
        Ok(false)
    }

    pub fn close(&mut self, store: &TrackerStore, at_ms: i64) -> Result<bool, String> {
        self.candidate = None;
        if let Some(last) = self.current.as_ref().map(|c| c.end_ms) {
            if at_ms.saturating_sub(last) > self.gap_limit_ms.max(60_000) {
                self.recover_off_gap(store, last, at_ms, "sampling-gap")?;
            }
        }
        let Some(current) = self.current.take() else {
            return Ok(false);
        };
        store.update_block_end(current.block_id, at_ms.max(current.start_ms))?;
        Ok(true)
    }

    pub fn recover_off_gap(
        &mut self,
        store: &TrackerStore,
        start_ms: i64,
        end_ms: i64,
        reason: &str,
    ) -> Result<bool, String> {
        if end_ms <= start_ms {
            return Ok(false);
        }
        self.candidate = None;
        self.transition_system(
            store,
            &format!("__off__:{reason}"),
            ActivityCategory::Off,
            None,
            start_ms,
            end_ms,
            "recovery",
            Some(reason),
        )
    }

    pub fn recover_break(
        &mut self,
        store: &TrackerStore,
        start_ms: i64,
        end_ms: i64,
        minutes: u64,
    ) -> Result<bool, String> {
        self.candidate = None;
        self.transition_system(
            store,
            "__break__",
            ActivityCategory::Break,
            Some(&format!("{minutes}min break")),
            start_ms,
            end_ms,
            "recovery",
            None,
        )
    }

    fn start_observation(
        &mut self,
        store: &TrackerStore,
        transition_ms: i64,
        observation: Observation,
    ) -> Result<bool, String> {
        let classification_key = observation.classification_key();
        let (activity, subcategory, source) = classification_for_observation(store, &observation)?;
        let transition_ms = self
            .current
            .as_ref()
            .map(|current| transition_ms.max(current.start_ms))
            .unwrap_or(transition_ms);
        let tx = store
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        if let Some(current) = &self.current {
            store.update_block_end(current.block_id, transition_ms)?;
        }
        let block_id = store.insert_block(NewActivityBlock {
            start_ms: transition_ms,
            end_ms: observation.observed_at_ms.max(transition_ms),
            activity,
            subcategory: subcategory.as_deref(),
            app_name: Some(&observation.app_name),
            bundle_id: observation.bundle_id.as_deref(),
            domain: observation.domain.as_deref(),
            window_title: observation.window_title.as_deref(),
            classification_key: Some(&classification_key),
            source,
            off_reason: None,
        })?;
        if let Some(focus) = &observation.project {
            store.record_project(block_id, focus, transition_ms)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        self.current = Some(CurrentActivity {
            block_id,
            key: observation.activity_key(),
            project_focused: observation.project.is_some(),
            start_ms: transition_ms,
            end_ms: observation.observed_at_ms.max(transition_ms),
            activity,
        });
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn transition_system(
        &mut self,
        store: &TrackerStore,
        key: &str,
        activity: ActivityCategory,
        subcategory: Option<&str>,
        transition_ms: i64,
        observed_ms: i64,
        source: &str,
        off_reason: Option<&str>,
    ) -> Result<bool, String> {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.key == key)
        {
            return self.extend_current(store, observed_ms);
        }
        let transition_ms = self
            .current
            .as_ref()
            .map(|current| transition_ms.max(current.start_ms))
            .unwrap_or(transition_ms);
        if let Some(current) = self.current.take() {
            store.update_block_end(current.block_id, transition_ms)?;
        }
        let block_id = store.insert_block(NewActivityBlock {
            start_ms: transition_ms,
            end_ms: observed_ms.max(transition_ms),
            activity,
            subcategory,
            app_name: None,
            bundle_id: None,
            domain: None,
            window_title: None,
            classification_key: None,
            source,
            off_reason,
        })?;
        self.current = Some(CurrentActivity {
            block_id,
            key: key.to_string(),
            project_focused: false,
            start_ms: transition_ms,
            end_ms: observed_ms.max(transition_ms),
            activity,
        });
        Ok(true)
    }

    fn extend_current(&mut self, store: &TrackerStore, at_ms: i64) -> Result<bool, String> {
        let Some(current) = self.current.as_mut() else {
            return Ok(false);
        };
        let end = at_ms.max(current.end_ms);
        store.update_block_end(current.block_id, end)?;
        current.end_ms = end;
        Ok(false)
    }
}

fn classification_for_observation(
    store: &TrackerStore,
    observation: &Observation,
) -> Result<(ActivityCategory, Option<String>, &'static str), String> {
    let is_mimir = observation.bundle_id.as_deref() == Some("com.abundanceds.mimir")
        || observation.app_name.eq_ignore_ascii_case("Mimir");
    if is_mimir {
        let subcategory = match observation.mimir_context.as_deref() {
            Some("editor") => "Writing",
            Some("terminal") => "Coding",
            Some("agent") => "Agent work",
            Some("business-graph") => "Planning",
            Some("tracker") => "Administration",
            Some("files") => "Project navigation",
            _ => "Workbench",
        };
        return Ok((
            ActivityCategory::Work,
            Some(subcategory.to_string()),
            "mimir",
        ));
    }

    if let Some(classification) =
        store.classification_with_fallback(&observation.classification_key())?
    {
        return Ok((
            classification.activity,
            classification.subcategory,
            if classification.manual {
                "manual"
            } else {
                "cache"
            },
        ));
    }
    Ok((ActivityCategory::Unknown, None, "unclassified"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracker::model::TrackerQuery;
    use tempfile::TempDir;

    fn harness() -> (TempDir, TrackerStore, TrackerEngine, TrackerConfig) {
        let directory = TempDir::new().unwrap();
        let store = TrackerStore::open(&directory.path().join("tracker.sqlite")).unwrap();
        let engine = TrackerEngine::default();
        let config = TrackerConfig::default();
        (directory, store, engine, config)
    }

    fn observation(at_ms: i64, idle_seconds: u64, app: &str) -> Observation {
        Observation {
            project: None,
            observed_at_ms: at_ms,
            idle_seconds,
            app_name: app.into(),
            bundle_id: Some(format!("com.example.{}", app.to_ascii_lowercase())),
            domain: None,
            window_title: Some(format!("{app} window")),
            mimir_context: None,
        }
    }

    #[test]
    fn missing_samples_do_not_extend_the_last_page() {
        let (_directory, store, mut engine, config) = harness();
        engine
            .observe(&store, &config, observation(1_000, 0, "Chrome"))
            .unwrap();
        engine
            .observe(&store, &config, observation(16_000, 0, "Chrome"))
            .unwrap();
        engine
            .observe(&store, &config, observation(7_216_000, 0, "Chrome"))
            .unwrap();
        let blocks = store.blocks_in_range(0, 8_000_000).unwrap();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].end_ms, 16_000);
        assert_eq!(blocks[1].activity, ActivityCategory::Off);
        assert_eq!(blocks[1].off_reason.as_deref(), Some("sampling-gap"));
        assert_eq!((blocks[1].start_ms, blocks[1].end_ms), (16_000, 7_216_000));
        assert_eq!(blocks[2].start_ms, 7_216_000);
    }

    #[test]
    fn rapid_tab_changes_do_not_accumulate_on_the_first_title() {
        let (_directory, store, mut engine, config) = harness();
        for i in 0..5 {
            let mut obs = observation(1_000 + i * 15_000, 0, "Google Chrome");
            obs.window_title = Some(format!("Page {i}"));
            engine.observe(&store, &config, obs).unwrap();
        }
        let blocks = store.blocks_in_range(0, 100_000).unwrap();
        assert_eq!(blocks.len(), 5);
        for (i, block) in blocks.iter().enumerate().take(4) {
            assert_eq!(block.end_ms - block.start_ms, 15_000);
            assert_eq!(block.window_title, Some(format!("Page {i}")));
        }
    }

    #[test]
    fn missing_title_and_foreground_do_not_reuse_old_evidence() {
        let (_directory, store, mut engine, config) = harness();
        let mut obs = observation(1000, 0, "Google Chrome");
        obs.window_title = Some("Password Manager".into());
        engine.observe(&store, &config, obs.clone()).unwrap();
        obs.observed_at_ms = 16000;
        obs.window_title = None;
        engine.observe(&store, &config, obs).unwrap();
        assert!(store
            .current_block()
            .unwrap()
            .unwrap()
            .window_title
            .is_none());
        engine
            .observe(&store, &config, observation(31000, 0, ""))
            .unwrap();
        assert_eq!(
            store.current_block().unwrap().unwrap().activity,
            ActivityCategory::Off
        );
    }

    #[test]
    fn confirmed_changes_use_first_observation_time() {
        let (_directory, store, mut engine, mut config) = harness();
        config.change_confirmation_seconds = 20;
        engine
            .observe(&store, &config, observation(1_000, 0, "Editor"))
            .unwrap();
        engine
            .observe(&store, &config, observation(11_000, 0, "Browser"))
            .unwrap();
        engine
            .observe(&store, &config, observation(31_000, 0, "Browser"))
            .unwrap();
        let blocks = store.blocks_in_range(0, 100_000).unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].end_ms, 11_000);
        assert_eq!(blocks[1].start_ms, 11_000);
        assert_eq!(blocks[1].end_ms, 31_000);
    }

    #[test]
    fn brief_glances_remain_in_the_current_block() {
        let (_directory, store, mut engine, config) = harness();
        engine
            .observe(&store, &config, observation(1_000, 0, "Editor"))
            .unwrap();
        engine
            .observe(&store, &config, observation(11_000, 0, "Browser"))
            .unwrap();
        engine
            .observe(&store, &config, observation(21_000, 0, "Editor"))
            .unwrap();
        assert_eq!(store.blocks_in_range(0, 100_000).unwrap().len(), 1);
        assert_eq!(store.current_block().unwrap().unwrap().end_ms, 21_000);
    }

    #[test]
    fn login_screen_is_away_without_waiting_for_idle_threshold() {
        let (_directory, store, mut engine, config) = harness();
        engine
            .observe(&store, &config, observation(1_000, 0, "Editor"))
            .unwrap();
        engine
            .observe(&store, &config, observation(2_000, 0, "loginwindow"))
            .unwrap();
        engine
            .observe(&store, &config, observation(62_000, 0, "loginwindow"))
            .unwrap();
        let blocks = store.blocks_in_range(0, 100_000).unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].end_ms, 2_000);
        assert_eq!(blocks[1].activity, ActivityCategory::Afk);
        assert_eq!(blocks[1].end_ms - blocks[1].start_ms, 60_000);
        assert!(blocks[1].app_name.is_none());
        engine
            .observe(&store, &config, observation(63_000, 0, "Editor"))
            .unwrap();
        engine
            .observe(&store, &config, observation(93_000, 0, "Editor"))
            .unwrap();
        assert_ne!(
            store.current_block().unwrap().unwrap().activity,
            ActivityCategory::Afk
        );
    }

    #[test]
    fn afk_begins_when_input_stopped_not_when_threshold_was_polled() {
        let (_directory, store, mut engine, config) = harness();
        engine
            .observe(&store, &config, observation(1_000, 0, "Editor"))
            .unwrap();
        engine
            .observe(&store, &config, observation(301_000, 300, "Editor"))
            .unwrap();
        let blocks = store.blocks_in_range(0, 700_000).unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].end_ms, 1_000);
        assert_eq!(blocks[1].activity, ActivityCategory::Afk);
        assert_eq!(blocks[1].start_ms, 1_000);
        assert_eq!(blocks[1].end_ms, 301_000);
    }

    #[test]
    fn mimir_context_is_classified_without_ai() {
        let (_directory, store, mut engine, config) = harness();
        let mut value = observation(1_000, 0, "Mimir");
        value.bundle_id = Some("com.abundanceds.mimir".into());
        value.mimir_context = Some("editor".into());
        engine.observe(&store, &config, value).unwrap();
        let block = store.current_block().unwrap().unwrap();
        assert_eq!(block.activity, ActivityCategory::Work);
        assert_eq!(block.subcategory.as_deref(), Some("Writing"));
        assert_eq!(store.pending_progress().unwrap().pending, 0);
    }

    #[test]
    fn query_filters_do_not_change_engine_ordering() {
        let (_directory, store, mut engine, config) = harness();
        engine
            .observe(&store, &config, observation(1_000, 0, "Editor"))
            .unwrap();
        let page = store
            .query(&TrackerQuery {
                start_ms: 0,
                end_ms: 10_000,
                categories: vec![ActivityCategory::Unknown],
                ..TrackerQuery::default()
            })
            .unwrap();
        assert_eq!(page.total, 1);
    }

    #[test]
    fn unknown_apps_remain_manually_classifiable_when_ai_is_off() {
        let (_directory, store, mut engine, mut config) = harness();
        config.classification_enabled = false;
        engine
            .observe(&store, &config, observation(1_000, 0, "Ghostty"))
            .unwrap();

        assert_eq!(store.pending_progress().unwrap().pending, 0);
        engine
            .observe(&store, &config, observation(2_000, 0, "Ghostty"))
            .unwrap();
        assert_eq!(store.pending_progress().unwrap().pending, 1);
        let classifications = store.classifications().unwrap();
        assert_eq!(classifications.len(), 1);
        assert_eq!(classifications[0].activity, ActivityCategory::Unknown);
        assert_eq!(classifications[0].classified_by, "pending");
    }

    #[test]
    fn manual_unknown_is_intentional_and_is_not_requeued_for_ai() {
        let (_directory, store, mut engine, config) = harness();
        store
            .save_classification(
                "com.example.ghostty",
                ActivityCategory::Unknown,
                None,
                "manual",
                true,
                false,
            )
            .unwrap();

        engine
            .observe(&store, &config, observation(1_000, 0, "Ghostty"))
            .unwrap();

        assert_eq!(store.pending_progress().unwrap().pending, 0);
        assert_eq!(store.current_block().unwrap().unwrap().source, "manual");
    }
}
