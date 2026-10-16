#[test]
fn repair_replaces_partial_and_final_stt_rows_but_preserves_gaps_and_history() {
    let store = store();
    start_recording(&store);
    let mut old_final = segment("old-final", "Old final");
    old_final.is_final = true;
    let prior = batch(
        "prior-live",
        0,
        vec![
            TranscriptChange::UpsertSegment { segment: old_final },
            TranscriptChange::UpsertSegment {
                segment: segment("stale-partial", "unfinished"),
            },
            TranscriptChange::OpenGap {
                gap: TranscriptGapInput {
                    id: "capture-gap".into(),
                    start_ms: 1_000,
                    end_ms: 2_000,
                    reason: TranscriptGapReason::CaptureUnavailable,
                    channel_id: Some("system".into()),
                    detail: Some("capture sleep provenance".into()),
                },
            },
        ],
    );
    store.apply_transcript_batch(&prior).unwrap();
    interrupt(&store);

    assert_eq!(
        store
            .begin_transcript_repair(
                "meeting-1",
                "run-generation-1",
                "repair-run-generation-1",
                T2,
            )
            .unwrap(),
        TranscriptRepairBegin::Collecting
    );
    let mut repaired = segment("new-final", "Repaired from audio sequence zero");
    repaired.is_final = true;
    store
        .stage_transcript_repair_batch(
            "run-generation-1",
            "repair-run-generation-1",
            &batch(
                "repair-segments",
                1,
                vec![TranscriptChange::UpsertSegment { segment: repaired }],
            ),
        )
        .unwrap();
    let applied = store
        .commit_transcript_repair(
            "run-generation-1",
            "repair-run-generation-1",
            &repair_terminal(1),
        )
        .unwrap();
    assert_eq!(applied.revision, 2);
    assert!(!applied.duplicate);

    let current = store.transcript_snapshot("meeting-1", None).unwrap();
    assert_eq!(current.segments.len(), 1);
    assert_eq!(current.segments[0].segment.id, "new-final");
    assert!(current.segments[0].segment.is_final);
    assert_eq!(
        current.segments[0].segment.metadata["providerRunId"],
        "repair-run-generation-1"
    );
    assert_eq!(current.gaps.len(), 1);
    assert_eq!(current.gaps[0].gap.id, "capture-gap");

    let before_repair = store.transcript_snapshot("meeting-1", Some(1)).unwrap();
    assert_eq!(before_repair.segments.len(), 2);
    assert!(before_repair
        .segments
        .iter()
        .any(|segment| segment.segment.id == "stale-partial"));
    assert_eq!(before_repair.gaps[0].gap.id, "capture-gap");

    let duplicate = store
        .commit_transcript_repair(
            "run-generation-1",
            "repair-run-generation-1",
            &repair_terminal(1),
        )
        .unwrap();
    assert!(duplicate.duplicate);
    assert_eq!(duplicate.revision, 2);
}

#[test]
fn repair_restart_twice_clears_stale_staging_and_requires_all_final_output() {
    let store = store();
    start_recording(&store);
    interrupt(&store);
    let mut partial = segment("provider-segment", "partial repair");
    partial.metadata = json!({"attempt": 1});
    store
        .begin_transcript_repair(
            "meeting-1",
            "run-generation-1",
            "repair-run-generation-1",
            T1,
        )
        .unwrap();
    store
        .stage_transcript_repair_batch(
            "run-generation-1",
            "repair-run-generation-1",
            &batch(
                "repair-partial",
                0,
                vec![TranscriptChange::UpsertSegment { segment: partial }],
            ),
        )
        .unwrap();
    assert!(store
        .commit_transcript_repair(
            "run-generation-1",
            "repair-run-generation-1",
            &repair_terminal(0),
        )
        .unwrap_err()
        .to_string()
        .contains("unresolved partial"));

    // Two process restarts replay audio from zero under the same stable
    // provider run. Each begin clears only private staging; no partial
    // repair row ever reaches the authoritative transcript.
    for observed_at in [T2, T3] {
        assert_eq!(
            store
                .begin_transcript_repair(
                    "meeting-1",
                    "run-generation-1",
                    "repair-run-generation-1",
                    observed_at,
                )
                .unwrap(),
            TranscriptRepairBegin::Collecting
        );
        assert_eq!(
            store
                .transcript_overview("meeting-1", 1)
                .unwrap()
                .segment_count,
            0
        );
    }
    let mut final_segment = segment("provider-segment", "complete repair");
    final_segment.is_final = true;
    store
        .stage_transcript_repair_batch(
            "run-generation-1",
            "repair-run-generation-1",
            &batch(
                "repair-final",
                0,
                vec![TranscriptChange::UpsertSegment {
                    segment: final_segment,
                }],
            ),
        )
        .unwrap();
    store
        .commit_transcript_repair(
            "run-generation-1",
            "repair-run-generation-1",
            &repair_terminal(0),
        )
        .unwrap();
    let overview = store.transcript_overview("meeting-1", 1).unwrap();
    assert!(overview.is_final);
    assert_eq!(overview.segment_count, 1);
    assert_eq!(overview.non_final_segment_count, 0);
}

#[test]
fn silent_repair_commits_an_empty_all_final_generation() {
    let store = store();
    start_recording(&store);
    interrupt(&store);
    store
        .begin_transcript_repair("meeting-1", "run-silent", "repair-run-silent", T2)
        .unwrap();
    store
        .commit_transcript_repair("run-silent", "repair-run-silent", &repair_terminal(0))
        .unwrap();
    let overview = store.transcript_overview("meeting-1", 1).unwrap();
    assert!(overview.is_final);
    assert_eq!(overview.segment_count, 0);
    assert_eq!(overview.non_final_segment_count, 0);
}

#[test]
fn repair_reconciliation_is_one_revision_beyond_one_hundred_thousand_segments() {
    let store = store();
    start_recording(&store);
    interrupt(&store);
    store
        .begin_transcript_repair("meeting-1", "run-scale", "repair-run-scale", T2)
        .unwrap();
    {
        let connection = store.lock().unwrap();
        connection
            .execute_batch(
                "WITH RECURSIVE counter(value) AS (
                       SELECT 0
                       UNION ALL
                       SELECT value+1 FROM counter WHERE value<100000
                     )
                     INSERT INTO transcript_repair_segments (
                       meeting_id,capture_generation,segment_id,start_ms,end_ms,
                       text,channel_id,speaker,confidence,is_final,metadata_json,
                       updated_at
                     )
                     SELECT 'meeting-1','run-scale',printf('segment-%06d',value),
                            value*10,value*10+9,printf('text %d',value),
                            'system',NULL,NULL,1,
                            '{\"owner\":\"stt\",\"providerRunId\":\"repair-run-scale\"}',
                            '2026-07-30T10:02:00Z'
                     FROM counter;",
            )
            .unwrap();
    }
    let applied = store
        .commit_transcript_repair("run-scale", "repair-run-scale", &repair_terminal(0))
        .unwrap();
    assert_eq!(applied.revision, 1);
    let overview = store.transcript_overview("meeting-1", 1).unwrap();
    assert_eq!(overview.segment_count, 100_001);
    assert_eq!(overview.non_final_segment_count, 0);
    assert!(overview.is_final);
}

fn failed_repair_with_replacement() -> MeetingStore {
    let store = store();
    start_recording(&store);
    let mut original = segment(
        "original",
        "Keep this transcript until replacement succeeds",
    );
    original.is_final = true;
    store
        .apply_transcript_batch(&batch(
            "original-transcript",
            0,
            vec![TranscriptChange::UpsertSegment { segment: original }],
        ))
        .unwrap();
    interrupt(&store);
    store
        .begin_transcript_repair("meeting-1", "abandoned", "abandoned-provider", T2)
        .unwrap();
    store
        .stage_transcript_repair_batch(
            "abandoned",
            "abandoned-provider",
            &batch(
                "abandoned-partial",
                1,
                vec![TranscriptChange::UpsertSegment {
                    segment: segment("partial", "Failed attempt"),
                }],
            ),
        )
        .unwrap();
    let meeting = store.get_meeting("meeting-1").unwrap();
    store
        .transition_meeting(
            "meeting-1",
            meeting.revision,
            MeetingStatus::Failed,
            T2,
            Some(&MeetingFailure {
                code: "transcription-failed".into(),
                message: "provider unavailable".into(),
                retryable: false,
            }),
        )
        .unwrap();
    store
        .begin_transcript_retranscription("meeting-1", "replacement", "replacement-provider", T3)
        .unwrap();
    store
}

#[test]
fn successful_retranscription_releases_abandoned_holds_without_losing_history() {
    let store = failed_repair_with_replacement();
    let mut exhausted = job("failed-transcription", "failed-transcription", 1);
    exhausted.kind = FollowUpJobKind::Custom("transcription".into());
    exhausted.payload = json!({"captureGeneration": "abandoned"});
    store.enqueue_job(&exhausted, T2).unwrap();
    let claimed = store.claim_next_job("worker", T2, T3).unwrap().unwrap();
    let failed = store
        .finish_job(
            &claimed.definition.id,
            claimed.lease_token.as_deref().unwrap(),
            &JobFinish::Failed {
                error: "provider unavailable".into(),
                retryable: false,
                retry_at: None,
            },
            T2,
        )
        .unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert!(store.has_retention_hold("meeting-1").unwrap());

    let mut replacement = job("replacement-job", "replacement-job", 3);
    replacement.kind = FollowUpJobKind::Custom("transcription".into());
    replacement.payload = json!({"captureGeneration": "replacement"});
    store.enqueue_job(&replacement, T3).unwrap();
    let active = store.claim_next_job("worker", T3, T4).unwrap().unwrap();

    let terminal = repair_terminal(1);
    store
        .commit_transcript_repair("replacement", "replacement-provider", &terminal)
        .unwrap();
    // The transcript commit does not release the still-running worker's hold.
    assert!(store.has_retention_hold("meeting-1").unwrap());
    assert!(store
        .begin_deletion("meeting-1", MeetingDeletionMode::Audio, T3)
        .is_err());
    store
        .finish_job(
            &active.definition.id,
            active.lease_token.as_deref().unwrap(),
            &JobFinish::Succeeded { result: json!({}) },
            T3,
        )
        .unwrap();
    assert!(!store.has_retention_hold("meeting-1").unwrap());
    assert!(store
        .transcript_snapshot("meeting-1", None)
        .unwrap()
        .segments
        .is_empty());
    assert_eq!(
        store
            .transcript_snapshot("meeting-1", Some(1))
            .unwrap()
            .segments[0]
            .segment
            .id,
        "original"
    );
    assert!(
        store
            .commit_transcript_repair("replacement", "replacement-provider", &terminal)
            .unwrap()
            .duplicate
    );
    assert!(store
        .stage_transcript_repair_batch(
            "abandoned",
            "abandoned-provider",
            &batch(
                "late",
                2,
                vec![TranscriptChange::UpsertSegment {
                    segment: segment("late-segment", "Late output from abandoned repair"),
                }]
            )
        )
        .is_err());
    store
        .begin_deletion("meeting-1", MeetingDeletionMode::Audio, T4)
        .unwrap();
}

#[test]
fn failed_retranscription_keeps_audio_holds_and_the_existing_transcript() {
    let store = failed_repair_with_replacement();
    store
        .stage_transcript_repair_batch(
            "replacement",
            "replacement-provider",
            &batch(
                "incomplete-replacement",
                1,
                vec![TranscriptChange::UpsertSegment {
                    segment: segment("new-partial", "Still incomplete"),
                }],
            ),
        )
        .unwrap();
    assert!(store
        .commit_transcript_repair("replacement", "replacement-provider", &repair_terminal(1))
        .is_err());
    assert!(store.has_retention_hold("meeting-1").unwrap());
    assert_eq!(
        store
            .transcript_snapshot("meeting-1", None)
            .unwrap()
            .segments[0]
            .segment
            .id,
        "original"
    );
    assert!(store
        .begin_deletion("meeting-1", MeetingDeletionMode::Audio, T4)
        .is_err());
}

#[test]
fn legacy_obsolete_holds_are_released_by_retention_and_explicit_audio_deletion() {
    for automatic in [false, true] {
        let store = failed_repair_with_replacement();
        store
            .commit_transcript_repair("replacement", "replacement-provider", &repair_terminal(1))
            .unwrap();
        // Older builds kept this row even after a later replacement committed.
        store
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO transcript_repair_runs (
               meeting_id,capture_generation,provider_run_id,state,
               started_at,updated_at,terminal_revision
             ) VALUES ('meeting-1','legacy','legacy-provider','collecting',?1,?1,NULL)",
                [timestamp(T2).unwrap()],
            )
            .unwrap();
        if automatic {
            assert!(!store.has_retention_hold("meeting-1").unwrap());
        }
        store
            .begin_deletion("meeting-1", MeetingDeletionMode::Audio, T4)
            .unwrap();
        assert_eq!(
            store.transcript_overview("meeting-1", 1).unwrap().revision,
            2
        );
        assert_eq!(
            store
                .transcript_snapshot("meeting-1", Some(1))
                .unwrap()
                .segments
                .len(),
            1
        );
    }
}

#[test]
fn replacement_preserves_pending_running_and_newer_repair_holds() {
    for scenario in ["pending", "running", "newer", "unknown-generation"] {
        let store = failed_repair_with_replacement();
        let protected = if scenario == "newer" {
            store
                .begin_transcript_retranscription("meeting-1", "newer", "newer-provider", T4)
                .unwrap();
            ("newer", "newer-provider")
        } else {
            let mut active = job("active-transcription", "active-transcription", 3);
            active.kind = FollowUpJobKind::Custom("transcription".into());
            active.payload = if scenario == "unknown-generation" {
                json!({})
            } else {
                json!({"captureGeneration": "abandoned"})
            };
            store.enqueue_job(&active, T2).unwrap();
            if scenario == "running" {
                store.claim_next_job("worker", T2, T4).unwrap().unwrap();
            }
            ("abandoned", "abandoned-provider")
        };
        store
            .commit_transcript_repair("replacement", "replacement-provider", &repair_terminal(1))
            .unwrap();
        assert!(store.has_retention_hold("meeting-1").unwrap(), "{scenario}");
        // The protected worker can still persist its own staging after commit.
        store
            .stage_transcript_repair_batch(
                protected.0,
                protected.1,
                &batch(
                    "still-active",
                    2,
                    vec![TranscriptChange::UpsertSegment {
                        segment: segment("active-segment", "Still running"),
                    }],
                ),
            )
            .unwrap();
        assert!(
            store
                .begin_deletion("meeting-1", MeetingDeletionMode::Audio, T4)
                .is_err(),
            "{scenario}"
        );
    }
}

fn stt_gap(id: &str) -> TranscriptChange {
    TranscriptChange::OpenGap {
        gap: TranscriptGapInput {
            id: format!("stt-gap:{id}"),
            start_ms: 990_000,
            end_ms: 1_000_000,
            reason: TranscriptGapReason::TranscriptionFailed,
            channel_id: Some("system".into()),
            detail: Some("Repeated text after retry".into()),
        },
    }
}

#[test]
fn repair_gaps_are_private_replace_old_stt_gaps_and_preserve_capture_history() {
    let store = store();
    start_recording(&store);
    let capture = TranscriptChange::OpenGap {
        gap: TranscriptGapInput {
            id: "capture-gap".into(),
            start_ms: 0,
            end_ms: 200,
            reason: TranscriptGapReason::CaptureUnavailable,
            channel_id: Some("system".into()),
            detail: None,
        },
    };
    store
        .apply_transcript_batch(&batch(
            "live-gaps",
            0,
            vec![capture.clone(), stt_gap("live")],
        ))
        .unwrap();
    interrupt(&store);
    store
        .begin_transcript_repair("meeting-1", "repair", "provider-repair", T2)
        .unwrap();
    assert!(store
        .stage_transcript_repair_batch(
            "repair",
            "provider-repair",
            &batch("wrong-owner", 1, vec![capture])
        )
        .is_err());
    store
        .stage_transcript_repair_batch(
            "repair",
            "provider-repair",
            &batch("staged-gap", 1, vec![stt_gap("abandoned")]),
        )
        .unwrap();
    assert_eq!(
        store
            .transcript_snapshot("meeting-1", None)
            .unwrap()
            .gaps
            .len(),
        2
    );
    // A restart clears gaps from the abandoned pass, just as it clears text.
    store
        .begin_transcript_repair("meeting-1", "repair", "provider-repair", T3)
        .unwrap();
    store
        .stage_transcript_repair_batch(
            "repair",
            "provider-repair",
            &batch("staged-gap", 1, vec![stt_gap("replacement")]),
        )
        .unwrap();
    store
        .commit_transcript_repair("repair", "provider-repair", &repair_terminal(1))
        .unwrap();
    let current = store.transcript_snapshot("meeting-1", None).unwrap();
    assert!(store.transcript_overview("meeting-1", 1).unwrap().is_final);
    assert_eq!(
        current
            .gaps
            .iter()
            .map(|gap| gap.gap.id.as_str())
            .collect::<Vec<_>>(),
        ["capture-gap", "stt-gap:replacement"]
    );
    let old = store.transcript_snapshot("meeting-1", Some(1)).unwrap();
    assert_eq!(
        old.gaps
            .iter()
            .map(|gap| gap.gap.id.as_str())
            .collect::<Vec<_>>(),
        ["capture-gap", "stt-gap:live"]
    );
    assert!(
        store
            .commit_transcript_repair("repair", "provider-repair", &repair_terminal(1))
            .unwrap()
            .duplicate
    );
    // Successful later recovery clears old transcription gaps, not capture gaps.
    store
        .begin_transcript_repair("meeting-1", "next", "provider-next", T3)
        .unwrap();
    let mut next_terminal = repair_terminal(2);
    next_terminal.batch_id = "next-terminal".into();
    store
        .commit_transcript_repair("next", "provider-next", &next_terminal)
        .unwrap();
    let current = store.transcript_snapshot("meeting-1", None).unwrap();
    assert_eq!(current.gaps.len(), 1);
    assert_eq!(current.gaps[0].gap.id, "capture-gap");
    assert_eq!(
        store
            .transcript_snapshot("meeting-1", Some(2))
            .unwrap()
            .gaps
            .len(),
        2
    );
}

#[test]
fn gap_pages_are_bounded_and_reject_a_changed_transcript() {
    let store = store();
    start_recording(&store);
    store
        .apply_transcript_batch(&batch(
            "gaps",
            0,
            (0..205).map(|i| stt_gap(&format!("{i:03}"))).collect(),
        ))
        .unwrap();
    assert_eq!(
        store
            .transcript_gap_slice("meeting-1", 1, 0, 100)
            .unwrap()
            .len(),
        100
    );
    assert_eq!(
        store
            .transcript_gap_slice("meeting-1", 1, 100, 100)
            .unwrap()
            .len(),
        100
    );
    assert_eq!(
        store
            .transcript_gap_slice("meeting-1", 1, 200, 100)
            .unwrap()
            .len(),
        5
    );
    assert!(store.transcript_gap_slice("meeting-1", 0, 0, 100).is_err());
}
