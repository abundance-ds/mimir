fn call_end_candidate(id: &str) -> MeetingCandidate {
    MeetingCandidate {
        id: format!("candidate:{id}"),
        app_id: id.into(),
        app_name: id.into(),
        detected_at: None,
        confidence: 0.95,
    }
}

fn call_end_fixture() -> Fixture {
    let fixture = make_fixture();
    {
        let mut state = fixture.platform.state.lock().unwrap();
        state.projection.config.detection_enabled = true;
        state.projection.config.ignored_apps = vec![MeetingIgnoredApp {
            app_id: "dictation.app".into(),
            app_name: "Dictation".into(),
        }];
        state.projection.candidates = vec![call_end_candidate("us.zoom.xos")];
    }
    fixture
        .runtime
        .start(start_request_for_candidate(
            &fixture.runtime,
            "call",
            Some("candidate:us.zoom.xos"),
        ))
        .unwrap();
    fixture
}

fn call_end_sample(second: u64, apps: &[&str]) -> mimir_meeting_detect::DetectorSnapshot {
    use mimir_meeting_detect::*;
    DetectorSnapshot {
        permission: PermissionSnapshot {
            state: PermissionState::Granted,
            can_request: false,
            remediation: None,
        },
        status: DetectorStatus::Healthy,
        active_apps: apps
            .iter()
            .enumerate()
            .map(|(index, id)| AppEvidence {
                process_id: index as i32 + 100,
                bundle_id: Some((*id).into()),
                app_name: (*id).into(),
            })
            .collect(),
        candidates: Vec::new(), // Start dismisses the suggestion; monitoring must survive it.
        generation: 1,
        observed_at_unix_millis: Some(second * 1000),
        diagnostic: None,
    }
}

fn observe_call(fixture: &Fixture, base: std::time::Instant, second: u64, apps: &[&str]) {
    fixture
        .runtime
        .check_call_end(
            &fixture
                .runtime
                .call_end_run_id()
                .unwrap()
                .unwrap_or_default(),
            || call_end_sample(second, apps),
            base + std::time::Duration::from_secs(second),
        )
        .unwrap();
}

#[test]
fn call_end_ignores_dictation_and_stops_only_after_five_seconds_of_call_absence() {
    let fixture = call_end_fixture();
    let base = std::time::Instant::now();
    observe_call(&fixture, base, 0, &["us.zoom.xos", "dictation.app"]);
    for second in 1..=8 {
        observe_call(&fixture, base, second, &["us.zoom.xos"]);
    }
    assert!(fixture.capture.stops.lock().unwrap().is_empty());
    for second in 9..14 {
        observe_call(&fixture, base, second, &["dictation.app"]);
        assert!(fixture.capture.stops.lock().unwrap().is_empty());
    }
    observe_call(&fixture, base, 14, &["dictation.app"]);
    assert_eq!(fixture.capture.stops.lock().unwrap().len(), 1);
    assert!(fixture
        .runtime
        .snapshot()
        .unwrap()
        .active_meeting_id
        .is_none());
    observe_call(&fixture, base, 15, &[]);
    assert_eq!(fixture.capture.stops.lock().unwrap().len(), 1);
}

#[test]
fn call_end_returning_input_and_helper_process_cancel_pending_stop() {
    let fixture = call_end_fixture();
    let base = std::time::Instant::now();
    observe_call(&fixture, base, 0, &["us.zoom.xos"]);
    for second in 1..5 {
        observe_call(&fixture, base, second, &[]);
    }
    let mut helper = call_end_sample(5, &["us.zoom.xos.helper"]);
    helper.active_apps[0].app_name = "Zoom Helper".into();
    fixture
        .runtime
        .check_call_end(
            &fixture
                .runtime
                .call_end_run_id()
                .unwrap()
                .unwrap_or_default(),
            || helper,
            base + std::time::Duration::from_secs(5),
        )
        .unwrap();
    for second in 6..11 {
        observe_call(&fixture, base, second, &[]);
    }
    assert!(fixture.capture.stops.lock().unwrap().is_empty());
    observe_call(&fixture, base, 11, &[]);
    assert_eq!(fixture.capture.stops.lock().unwrap().len(), 1);
}

#[test]
fn call_end_another_meeting_app_cannot_cancel_pending_stop() {
    let fixture = call_end_fixture();
    let base = std::time::Instant::now();
    observe_call(&fixture, base, 0, &["us.zoom.xos"]);
    observe_call(&fixture, base, 1, &[]);
    for second in 2..6 {
        observe_call(&fixture, base, second, &["com.microsoft.teams2"]);
        assert!(fixture.capture.stops.lock().unwrap().is_empty());
    }
    observe_call(&fixture, base, 6, &["com.microsoft.teams2"]);
    assert_eq!(fixture.capture.stops.lock().unwrap().len(), 1);
    assert!(fixture
        .runtime
        .snapshot()
        .unwrap()
        .active_meeting_id
        .is_none());
}

#[test]
fn call_end_excluding_tracked_app_or_disabling_detection_disarms_the_run() {
    for disable in [false, true] {
        let fixture = call_end_fixture();
        let base = std::time::Instant::now();
        observe_call(&fixture, base, 0, &["us.zoom.xos"]);
        for second in 1..5 {
            observe_call(&fixture, base, second, &[]);
        }
        {
            let mut state = fixture.platform.state.lock().unwrap();
            if disable {
                state.projection.config.detection_enabled = false;
            } else {
                state
                    .projection
                    .config
                    .ignored_apps
                    .push(MeetingIgnoredApp {
                        app_id: "US.ZOOM.XOS".into(),
                        app_name: "Zoom".into(),
                    });
            }
        }
        for second in 5..12 {
            observe_call(&fixture, base, second, &[]);
        }
        assert!(fixture.capture.stops.lock().unwrap().is_empty());
    }
}

#[test]
fn call_end_errors_stale_samples_and_sleep_do_not_complete_a_pending_stop() {
    for fault in ["error", "stale", "sleep", "missing"] {
        let fixture = call_end_fixture();
        let base = std::time::Instant::now();
        observe_call(&fixture, base, 0, &["us.zoom.xos"]);
        for second in 1..5 {
            observe_call(&fixture, base, second, &[]);
        }
        let second = if fault == "sleep" { 100 } else { 5 };
        let mut sample = call_end_sample(second, &[]);
        match fault {
            "error" => sample.status = mimir_meeting_detect::DetectorStatus::Degraded,
            "stale" => sample.observed_at_unix_millis = Some(4000),
            "missing" => sample.observed_at_unix_millis = None,
            _ => (),
        }
        fixture
            .runtime
            .check_call_end(
                &fixture
                    .runtime
                    .call_end_run_id()
                    .unwrap()
                    .unwrap_or_default(),
                || sample,
                base + std::time::Duration::from_secs(second),
            )
            .unwrap();
        for next in second + 1..second + 5 {
            observe_call(&fixture, base, next, &[]);
        }
        assert!(fixture.capture.stops.lock().unwrap().is_empty(), "{fault}");
    }
}

#[test]
fn call_end_requires_observed_input_and_never_uses_an_unrelated_app() {
    let fixture = call_end_fixture();
    let base = std::time::Instant::now();
    for second in 0..10 {
        observe_call(&fixture, base, second, &["dictation.app"]);
    }
    for second in 10..20 {
        observe_call(&fixture, base, second, &[]);
    }
    assert!(fixture.capture.stops.lock().unwrap().is_empty());
}

#[test]
fn call_end_manual_start_only_binds_one_nonexcluded_candidate() {
    for (ids, tracked) in [
        (vec![], false),
        (vec!["dictation.app"], false),
        (vec!["us.zoom.xos", "dictation.app"], true),
        (vec!["us.zoom.xos", "com.microsoft.teams2"], false),
    ] {
        let fixture = make_fixture();
        {
            let mut state = fixture.platform.state.lock().unwrap();
            state.projection.config.detection_enabled = true;
            state.projection.config.ignored_apps = vec![MeetingIgnoredApp {
                app_id: "dictation.app".into(),
                app_name: "Dictation".into(),
            }];
            state.projection.candidates = ids.into_iter().map(call_end_candidate).collect();
        }
        fixture
            .runtime
            .start(start_request(&fixture.runtime, "manual"))
            .unwrap();
        assert_eq!(
            fixture
                .runtime
                .active()
                .unwrap()
                .as_ref()
                .unwrap()
                .call_end
                .is_some(),
            tracked
        );
    }
}

#[test]
fn call_end_pending_stop_does_not_cross_recording_runs() {
    let fixture = call_end_fixture();
    let base = std::time::Instant::now();
    observe_call(&fixture, base, 0, &["us.zoom.xos"]);
    for second in 1..5 {
        observe_call(&fixture, base, second, &[]);
    }
    let id = fixture
        .runtime
        .snapshot()
        .unwrap()
        .active_meeting_id
        .unwrap();
    fixture.runtime.stop(&id).unwrap();
    let consent = fixture
        .runtime
        .start_consent_context_for(None, Some(&id))
        .unwrap();
    fixture
        .runtime
        .start(StartMeetingRequest {
            continue_meeting_id: Some(id),
            authorized_consent: Some(consent),
            ..start_request(&fixture.runtime, "continue")
        })
        .unwrap();
    for second in 5..15 {
        observe_call(&fixture, base, second, &[]);
    }
    assert_eq!(fixture.capture.stops.lock().unwrap().len(), 1);
    assert!(fixture
        .runtime
        .snapshot()
        .unwrap()
        .active_meeting_id
        .is_some());
}

#[test]
fn call_end_old_worker_cannot_observe_or_stop_a_new_recording() {
    let fixture = call_end_fixture();
    let base = std::time::Instant::now();
    let old_run = fixture.runtime.call_end_run_id().unwrap().unwrap();
    observe_call(&fixture, base, 0, &["us.zoom.xos"]);
    for second in 1..5 {
        observe_call(&fixture, base, second, &[]);
    }
    let id = fixture
        .runtime
        .snapshot()
        .unwrap()
        .active_meeting_id
        .unwrap();
    fixture.runtime.stop(&id).unwrap();
    fixture
        .runtime
        .start(start_request(&fixture.runtime, "next-call"))
        .unwrap();
    assert!(!fixture
        .runtime
        .check_call_end(
            &old_run,
            || panic!("old worker must not read detection"),
            base + std::time::Duration::from_secs(6)
        )
        .unwrap());
    assert_eq!(fixture.capture.stops.lock().unwrap().len(), 1);
    assert!(fixture
        .runtime
        .snapshot()
        .unwrap()
        .active_meeting_id
        .is_some());
}

#[test]
fn call_end_scribe_mute_does_not_stop_an_active_call() {
    let fixture = call_end_fixture();
    let base = std::time::Instant::now();
    let id = fixture
        .runtime
        .snapshot()
        .unwrap()
        .active_meeting_id
        .unwrap();
    fixture.runtime.set_microphone_muted(&id, true).unwrap();
    for second in 0..10 {
        observe_call(&fixture, base, second, &["us.zoom.xos"]);
    }
    assert!(fixture.capture.stops.lock().unwrap().is_empty());
    for second in 10..=15 {
        observe_call(&fixture, base, second, &[]);
    }
    assert_eq!(fixture.capture.stops.lock().unwrap().len(), 1);
}
