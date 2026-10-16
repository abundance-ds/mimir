use super::*;
use mimir_meeting_detect::{DetectorSnapshot, DetectorStatus};
use std::time::{Duration, Instant};

const ABSENCE_GRACE: Duration = Duration::from_secs(5);
const MAX_SAMPLE_GAP: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub(super) struct CallEndWatch {
    app_id: String,
    seen_active: bool,
    absent_since: Option<Instant>,
    last_sample: Option<(u64, Instant)>,
}

impl CallEndWatch {
    pub(super) fn for_start(
        projection: &MeetingPlatformProjection,
        selected: Option<&MeetingCandidate>,
    ) -> Option<Self> {
        if !projection.config.detection_enabled {
            return None;
        }
        let eligible =
            |candidate: &&MeetingCandidate| !excluded(&projection.config, &candidate.app_id);
        let candidate = if let Some(selected) = selected {
            selected
        } else {
            let mut candidates = projection.candidates.iter().filter(eligible);
            let only = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            only
        };
        if excluded(&projection.config, &candidate.app_id) {
            return None;
        }
        Some(Self {
            app_id: candidate.app_id.to_ascii_lowercase(),
            seen_active: false,
            absent_since: None,
            last_sample: None,
        })
    }

    fn observe(&mut self, snapshot: &DetectorSnapshot, now: Instant) -> bool {
        let Some(sample) = snapshot.observed_at_unix_millis else {
            self.reset();
            return false;
        };
        if snapshot.status != DetectorStatus::Healthy || snapshot.diagnostic.is_some() {
            self.reset();
            return false;
        }
        if let Some((previous_sample, previous_check)) = self.last_sample {
            // Repeated snapshots, sleep, clock changes, and stalled detection
            // cannot count as five seconds of observed absence.
            if sample <= previous_sample
                || sample - previous_sample > MAX_SAMPLE_GAP.as_millis() as u64
                || now.saturating_duration_since(previous_check) > MAX_SAMPLE_GAP
            {
                self.reset();
            }
        }
        self.last_sample = Some((sample, now));
        if snapshot
            .active_apps
            .iter()
            .any(|app| app.app_id() == self.app_id)
        {
            self.seen_active = true;
            self.absent_since = None;
            return false;
        }
        if !self.seen_active {
            return false;
        }
        let absent_since = *self.absent_since.get_or_insert(now);
        now.saturating_duration_since(absent_since) >= ABSENCE_GRACE
    }

    fn reset(&mut self) {
        self.absent_since = None;
        self.last_sample = None;
    }
}

fn excluded(config: &MeetingConfig, app_id: &str) -> bool {
    config
        .ignored_apps
        .iter()
        .any(|app| app.app_id.trim().eq_ignore_ascii_case(app_id))
}

impl MeetingRuntime {
    pub(crate) fn call_end_run_id(&self) -> Result<Option<String>, MeetingRuntimeError> {
        Ok(self
            .active()?
            .as_ref()
            .filter(|active| active.call_end.is_some())
            .map(|active| active.run_id.clone()))
    }

    pub(crate) fn check_call_end(
        &self,
        run_id: &str,
        snapshot: impl FnOnce() -> DetectorSnapshot,
        now: Instant,
    ) -> Result<bool, MeetingRuntimeError> {
        // The sample, current exclusions, and Stop share the recording lock.
        // No delayed action can stop a different run, including Continue.
        let _operation = self.operation()?;
        if !self
            .active()?
            .as_ref()
            .is_some_and(|active| active.run_id == run_id && active.call_end.is_some())
        {
            return Ok(false);
        }
        let config = match self.inner.platform.detection_config() {
            Ok(config) => config,
            Err(message) => {
                if let Some(watch) = self
                    .active()?
                    .as_mut()
                    .and_then(|active| active.call_end.as_mut())
                {
                    watch.reset();
                }
                return Err(port_error("meeting detection settings", message));
            }
        };
        let meeting_id = {
            let mut active = self.active()?;
            let active = active
                .as_mut()
                .expect("active capture checked under operation lock");
            let watch = active
                .call_end
                .as_mut()
                .expect("call watch checked under operation lock");
            if !config.detection_enabled || excluded(&config, &watch.app_id) {
                active.call_end = None;
                return Ok(false);
            }
            watch
                .observe(&snapshot(), now)
                .then(|| active.meeting_id.clone())
        };
        if let Some(meeting_id) = meeting_id {
            self.stop_locked(&meeting_id, _operation)?;
            return Ok(false);
        }
        Ok(true)
    }
}
