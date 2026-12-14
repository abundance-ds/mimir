# Scribe meetings

Status: not ready. Local capture and transcription have signed-build evidence.
Hosted live audio-to-transcript and interrupted-recording recovery still need
signed end-to-end evidence.

Scribe is a local-first meeting recorder. The user starts recording; detection
can only suggest it. Each detection occurrence has a distinct opaque candidate
id carried through the notification queue and native consent/start checks. A
stale suggestion or queued RECORD request cannot start a later call from the
same app. Microphone use by another app is the detection signal, so a call
with its microphone off is not visible to Scribe. Detection polls while
enabled, replaces listeners after microphone device changes, retries failed
registration, and clears errors after recovery. Detection end, dismissal,
disabling, and shutdown remove the owned notification, including a late delivery.
Recording suppresses native and inline start suggestions and removes existing
notifications. Occurrences present at Start or detected during recording stay
consumed until detection ends them. This also applies to Resume and leaves
microphone observations available for automatic Stop. A queued RECORD action
opens Scribe without another Start when a meeting is already active.

Scribe saves app exclusions by bundle ID in native configuration. Settings can
add an exclusion through the native `.app` picker without microphone activity.
The picker reads bundle metadata; it does not scan or launch installed apps.
Automatic stop watches the app selected by the recording suggestion. A manual
or prepared start can bind the sole non-excluded candidate present at start;
no candidate or several candidates leave Stop manual. The binding belongs to
one recording run and never follows unrelated microphone users. After observing
the bound app active, five seconds of healthy, fresh observations without its
microphone input invoke the normal durable Stop path. Only returning input from
the same bound app resets the delay; input from another app does not. Silence
and Scribe's Mute control are not end signals. An app that
releases its input stream on mute can still cause automatic stop.

Excluding the bound app or disabling detection disarms automatic stop for that
run. Excluded dictation apps neither trigger nor delay Stop. Dismissed start
notifications do not remove microphone activity evidence. Partial queries,
detection errors, stale samples, and polling gaps reset the pending delay.
Continue is an explicit manual override and does not re-arm automatic stop.
Native workers own monitoring and stop completion; renderer lifetime does not
control them, and a slow transcript drain does not block monitoring a new run.

Microphone and system audio remain separate durable 16 kHz mono tracks.
Transcription follows committed audio and never blocks the capture callback.

## Product contract

- Only one meeting records at a time.
- Mute writes aligned microphone silence; there is no pause state.
- Transcription uses a selected local Whisper model or one explicit hosted
  endpoint. No hidden provider fallback.
- Stop ends capture at once; transcript tail processing continues in the
  background. Failed or partial transcripts remain recoverable.
- Resume recording adds audio to the same meeting without waiting for
  transcription or summary work. The transcript becomes final only after all
  recording runs finish processing. Silence completes without invented content.
- Navigation never waits for note persistence or transcript finalization.
  Pending edits stay retryable.
- Preparation notes, Project, People, and scope stay editable until filing.
- A user-written title cannot be replaced by automatic work.
- Summary generation is a durable CLI Activity. **Ask agent** is a separate
  interactive Activity.
- Scribe owns preparation, notes, audio, transcript, and summary generation.
  Filing creates one Graph meeting with the reviewed summary and stable Scribe
  id. Graph owns that saved summary; the transcript stays in Scribe.

## File a summary to Graph

Scribe overview shows only unfiled meetings. Filed meetings appear in Graph
under the **Meetings** kind filter. Filing removes from overview without
deleting the source.

- Mimir saves pending edits before filing. New persons and projects created
  during preparation save directly to Graph without waiting for filing.
- Graph keeps the stable source meeting id. Transcript and audio stay local to
  Scribe; filing does not copy them to Team or delete them. Audio follows the
  configured retention period; transcript remains until explicit deletion.
- Generation never changes the Graph summary on its own. A saved hash
  identifies the last reviewed Scribe summary, so separate Graph edits do not
  surface an old summary as a new draft. A conflicting Graph save keeps the
  draft.
- Graph **Open in Scribe** must open meetings outside the loaded library page.

## Delete a meeting

Deletion removes Scribe meeting, transcript, summary, and owned audio. A
stopped meeting can be deleted while transcription or summary work is in
progress. The deletion request is saved immediately; late results and saves
cannot restore the meeting. File cleanup waits for workers to release files and
resumes after restart. Filed Graph records and explicit exports are separate.

## Durability and recovery

Lifecycle: `Detected → Recording → Stopping → Finalizing → Completed`, with
`Interrupted`, `Failed`, and `Discarded` exits.

- SQLite is authority. One-second audio chunks are staged, atomically written,
  hashed, then committed before transcription can read them.
- Recovery verifies staged files, releases expired jobs, and derives duration
  from committed audio rather than relaunch time.
- Renderer events are invalidations. Listeners install before the authoritative
  snapshot; capture survives renderer destruction.
- Quit performs the durable Stop path. If capture state cannot be checked or
  stopped, Mimir remains open.
- App exit explicitly stops detection and maintenance. Repeated shutdown calls
  wait for completion and return the same cleanup result. Exit logs failures.
- Continue retains the meeting and history but creates a new capture `runId`.
  Each stopped run has a fixed audio boundary. Its provider can drain while a
  later run records; it cannot read that later run's audio or finish its capture.
  Provider appends share one atomic transcript revision boundary. A failed run
  queues repair of retained audio after capture and all earlier drains stop.
  Restart recovery rebuilds from committed audio, including continued runs.
- Summary saves check their source transcript under the recording lock. Work
  from an earlier recording cannot replace the summary after Continue.
- Repair is keyed by `runId`, uses verified committed audio from sequence zero,
  stages output privately, and replaces transcript data only after a complete
  terminal pass.
- A successful replacement removes obsolete repair staging and its audio hold.
  Newer repairs and pending or running transcription jobs keep their holds.
  Retention and audio deletion also release obsolete holds left by older builds.
- Automatic recovery keeps the recording's original route and model.
  **Transcribe again** uses the current settings when explicitly requested.

## Transcription and follow-up

- Managed Whisper uses pinned, length- and SHA-256-verified Metal models. Mimir
  does not silently fall back to CPU or network inference.
- Local decoding checks repeated phrases across each audio window and excludes
  repeated text from later context. A detected loop gets one retry with no prior
  text and beam search. A persistent loop gets one subdivision pass in at most
  ten-second parts with fresh context. Parts that still loop become explicit
  transcription gaps; later audio and the other channel continue. Model, audio,
  and persistence errors still fail the job. A failed retranscription keeps the
  existing transcript.
- Transcription gaps belong to their provider run. Repair stages them privately
  with its text, then replaces prior STT gaps at terminal commit; capture gaps
  and historical revisions remain intact. Completion still starts the configured
  summary automatically when text exists. Summary inputs include all transcription
  gaps from the exact transcript revision; missing speech must not be inferred.
  All-silent or all-gap transcripts do not start a summary.
- Hosted endpoints must be public HTTPS. Secrets are endpoint-bound in macOS
  Keychain and never returned through IPC or Activity arguments.
- OpenAI Realtime uses separate microphone and system sessions. Other hosted
  endpoints use the versioned `mimir.stt.v1` WebSocket protocol.
- Follow-up jobs use exact argv, immutable bounded inputs, leased durable rows,
  and schema-validated output inside the meeting directory.
- Notes and transcript are untrusted data. They are never interpolated into a
  command or treated as authority for deletion or Graph mutation.
- Summary jobs freeze the format, prompt and launcher preset ID. Scribe never
  selects a launcher by availability. An empty preset (including the old
  automatic setting) skips automatic summary creation without blocking Stop
  or recovery. A one-off run needs an explicit preset. A missing or hidden
  launcher cannot receive the transcript. Display the CLI and explicit model
  from the recorded Activity, not current launcher settings. Without a model
  argument, report the CLI default rather than guessing its identity.
- Permanent deletion saves a durable tombstone. Renderer updates exclude
  pending and accepted deletions, including late save responses and search
  results.

### Local models

Scribe uses OpenAI Whisper through `whisper.cpp` with Metal. Active recordings
retain their model. Downloads do not change the current selection.

`src-tauri/resources/meeting-models.json` owns the catalog, pinned revisions,
sizes, and checksums. Models download to `~/.mimir/models/stt/` on user action
and are never bundled.

## Summary prompts and context

At creation, the native runtime captures the valid [You Person](business-graph.md#you-and-organisation)
as the initial participant. This applies to prepared meetings and direct
recording starts, including agent preparation. The captured default survives
recording continuation; saved participant edits take precedence. Removing You
stays saved, and changing identity does not modify old meetings. Scribe orders
participant choices as You, colleagues, then other people.

`src-tauri/resources/meeting-summary-prompts.json` owns the built-in prompts
for the renderer and native service. The saved format uses its custom prompt;
other formats use their built-in prompts.

Standard is a personal brief. Team BLUF (`team`) prioritises consequences
over speaking time or seniority. It groups decisions with their rationale,
then lists open questions and agreed actions. Its length targets are guidance,
not output limits. For this format only, `jobs.rs` omits private notes from
the agent workspace and does not append them to the summary. This rule follows
the job's format even with custom instructions. It does not publish the result.

Each summary job reads the transcript. Its prompt includes a
context block, saved as `meeting-context.json` for retries. The block contains
`TITLE`, `YOU`, `THEM: [names]`, and `PROJECT`. Team BLUF also receives the
local start `DATE` when available and `DURATION_MINUTES` for length guidance.
Names come from Graph records.
The configured Graph **You** person is excluded from `THEM`. Filed meetings use
current Graph relations; unfiled meetings use Scribe selections. Retries reuse
the saved context; a new generation reads current selections. Missing records
report an error instead of silently omitting names. `Them` and `Others` refer
to the `THEM` list; multiple names identify the group, not each voice.

## Agent and data boundaries

Public tools are `meetings_prepare`, `meetings_list`, `meetings_get`, `meetings_search`,
`meetings_update`, and `meetings_delete`. List/get include prepared meetings;
search covers stopped meetings. Live meetings are read-only. Agents
cannot start, mute, stop, grant permission, manage credentials or models,
export, or mutate Graph. Permanent deletion requires the exact id, current
reviewed title, and explicit audio or meeting scope.

`summaryTruncated` describes only the returned text. A library preview is
limited to 2,000 characters. The first transcript page supplies the full
saved summary and clears the flag. The flag never describes transcript
coverage or the generation limit.

`meetings_prepare` accepts optional `title` and `workspace_path`. It uses the
same preparation path as the UI and creates no recording or Graph node.
Pass its `id` and `notesRevision` to `meetings_update` as `meeting_id` and
`expected_notes_revision` to write agenda Markdown in `notes`.

Notes are Markdown in `~/.mimir/meetings/.content/<id>.json`. The UI and
agents replace notes with a checked hash (`notesRevision` /
`expected_notes_revision`; renderer `expectedNotesRevision`). State and hash
checks share the native save lock. Omission preserves notes; an empty string
clears them. Filed notes are read-only. UI conflicts retain the draft and show
the saved notes for an explicit choice; pending edits retain their base hash.
Prepared tool reads contain only id, title, lifecycle, notes, and notesRevision;
note updates return id and notesRevision. No transcript or note text is echoed
in that receipt. **Ask agent** saves pending edits and passes the prepared
meeting id; it does not require a transcript.

`~/.mimir/meetings/` contains the SQLite authority and owned audio, reviewed
content, follow-up files, and materialized meeting document. Explicit exports
are outside whole-meeting deletion. Retention never removes audio needed by a
repair or running job.

## Platform and release

Capture and local inference support macOS arm64 14.2 or later. Permission state
must belong to the responsible `com.abundanceds.mimir` app bundle; a terminal-hosted
grant is not release evidence. Release requires signed installed-app checks for
permissions, both real audio channels, Stop, transcription routes, crash
recovery, and deletion/retention.

Native ownership is `src-tauri/src/meetings/` with the narrow Graph bridge in
`meeting_filing.rs`. Renderer ownership is the meetings service, store, and
Scribe app. Exact release commands and evidence rules are in
[testing.md](testing.md) and [building.md](building.md).
