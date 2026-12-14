# Tracker

Tracker is a first-party, opt-in desktop activity timeline. Collection is
supported on macOS and is disabled by default.

## State and lifecycle

- `enabled` controls recording, permissions, login launch, and the menu item.
  `armed` pauses recording without hiding Tracker. Closing a window does not
  stop recording; Quit closes the interval and checkpoints SQLite.
- `classification_enabled` separately controls background history processing.
  It can run while recording is off, paused, or waiting for Accessibility.
  History and corrections remain available with recording off.
- `break` persists until its end. AFK starts at the observed idle boundary.
  Pause, shutdown, and relaunch gaps become explicit `OFF` intervals.
  The macOS login screen starts Away immediately, without the idle threshold.
- Browser changes split at the next sample, without the foreground confirmation
  delay. Their activity key includes the normalized title. Other foreground
  changes use the confirmation window. Sampling still cannot capture visits
  that start and end between polls.
- A sample gap longer than three poll periods (at least 60 seconds) becomes
  `OFF` with reason `sampling-gap`, unless the idle clock establishes Away.
  Missing foreground or idle-clock data stops attribution to the last app.
  Sampling gaps are unobserved time, not proof of work, leisure, or absence.

## Evidence and privacy

- App and bundle identity use `NSWorkspace`. Window titles use Accessibility,
  capped at 512 characters, with permission requested lazily.
- Browser-domain collection is separately opt-in; only the normalized host
  is retained. No screenshots, pixels, or full browser URLs are stored.
- App names and recorded domains enter classification requests. Titles enter
  AI only with `include_window_titles_in_ai`. Enabling this setting requeues
  earlier browser AI results with saved titles that were not used in the request.
  Manual corrections remain unchanged. Title sharing stays off by default.
  Original observations survive
  category changes and remain available for retrospective corrections.
- Tracker has no public agent tools and contributes no automatic Graph or
  Mimir context. Normal local filesystem authority still applies.

## Daily classification

`classification.rs` owns the interval queue, prompt, correction rules, and
cost reservations. `runtime.rs` owns scheduling and provider calls.

- Unresolved intervals enter durable `interval_jobs` through SQLite triggers.
  Automatic work includes closed intervals before the current local day.
  **Classify now** persists a later cutoff, excluding the live interval, and
  clears retry delays for eligible records. It does not reset the cost limit.
  Zero-duration records enter the queue only when they gain duration.
- Process unattempted work before retries, with recent dates first; at most
  50 targets from one local day per
  request. Include up to 150 nearby context intervals. Prompt fields are
  bounded and flattened to one line: record number first, then local time,
  duration in seconds, app, domain, and permitted title. A header lists target
  IDs and each target has a `classify` marker to distinguish it from context. Output is only a JSON map of
  record numbers to `work`, `leisure`, or `other`. Eligible project returns
  also accept `project`, as described under Project time.
- The `extract` policy selects the normal cheap model. Existing fixed rules
  run locally. New AI app-wide rules are limited to the single-purpose app
  families in `fixed_app`; browsers and unfamiliar apps remain contextual.
  One AI page decision never becomes a website-wide rule.
- One classification request runs at a time, with at least 5 seconds between
  starts and a 90-second timeout. The queue wakes every five seconds independently
  of the recording poll interval. No database lock spans a provider request.
  Missing or invalid answers remain pending with exponential retry delays,
  capped at one day; retry counts never permanently abandon work.
- Every batch commits independently. Restart needs no in-memory cursor or
  repair of claimed jobs. A crash after provider completion but before commit
  may repeat that request; already committed intervals are not resent.
- Reserve a conservative catalog-based cost before dispatch; settle it to
  reported usage on response, even for malformed answers. Lost responses keep
  their reservation until the budget day ends. Provider billing and catalog
  prices can differ; this is an estimated budget, not a billing guarantee.
- Configuration changes cancel the request where possible and invalidate its
  results. Provider-side billing may continue after cancellation. User
  corrections and changed evidence always beat an in-flight AI result.
- Existing drift reminders remain separate from daily classification. New
  pending intervals do not produce Leisure reminders until classified.

## Corrections and reports

- A category edit defaults to app scope for ordinary apps, or matching title
  for browsers. Titles match by ASCII case-folding and edge whitespace trim,
  with domain (or app identity if no domain exists). Generic/short browser
  titles default to one occurrence.
- Corrections apply to matching history and future intervals in one transaction.
  Scope precedence is occurrence, title, website, app. System intervals are
  never changed. The result provides the affected count and an Undo token.
- **Change scope** atomically undoes the prior edit and applies its replacement.
  Undo restores underlying labels, including intervals recorded since the edit,
  while preserving other rules. A later edit of the same rule invalidates an
  older Undo token. Rules remain editable in the Rules view. **Automatic**
  removes a rule, preserves more specific corrections, and returns uncovered
  intervals to their underlying labels or the AI queue.
- `tracker_labels` retains labels beneath corrections; it is not a second copy
  of the observed title/domain evidence. `tracker_rules` is the correction
  authority. Legacy `classifications` holds existing app/domain rules.
- Active time is Work + Leisure + Other + Pending (`UNKNOWN` in storage).
  Other and Pending have separate totals. Away, Break, and Off are separate. The legacy `totalTrackedSeconds` IPC field
  includes Away and Break, excludes Off, and is not the active-time metric.
- A saved title does not prove continuous page use. The log shows this limit
  for titled intervals of 30 minutes or more. This is a review cue, not a claim
  that those intervals are wrong. Old page changes cannot be reconstructed;
  corrections change labels, not the recorded duration or evidence.
- Reports clip intervals to the exact query range and local-day/DST boundaries.
  History revisions refresh long-range reports after classification/correction;
  ordinary sampling does not repeatedly rebuild lifetime reports.

## Storage and migration

`~/.mimir/tracker/tracker.sqlite` is the WAL-mode authority. Schema 2 adds
interval jobs, corrections, original labels, and the manual processing cutoff.
Migration removes inferred browser rules and requeues their history while
preserving manual rules and system intervals. It does not reconstruct missing
page evidence. If recording was disabled in schema 1, migration disables AI
processing too, preserving the prior no-background-AI behavior until enabled.

Schema 3 repairs login-screen history to Away, removes zero-duration queue
entries, and records whether each AI result used title sharing. On migration,
browser results without title evidence are requeued if title sharing is enabled.

Only recognized SQLite corruption enters quarantine. Operational or migration
errors leave the database in place; newer schemas fail closed. Disabling never
deletes history. Argus import remains one idempotent transaction, refuses to
run while recording or legacy Argus is active, and preserves source files.

Native ownership is `src-tauri/src/tracker/`. Renderer ownership is the Tracker
service, store, app, and Settings panel. `mimir://tracker-changed` is only an
invalidation; install its listener before reading native status. Report reads
and correction commands run outside the UI thread.

## Verification

Run the native Tracker tests and Tracker app, component, service, store, and
Settings tests through the wrappers in [testing.md](testing.md). The durable
queue tests cover a 30-day backlog, repeated restart, partial/stale answers,
retry delays, budget reservations, migration, and correction/Undo precedence.
`node scripts/check-tracker.mjs` uses Chrome and the same `PUPPETEER_MODULE` /
`CHROME_PATH` overrides as the other browser checks. It mounts production
surfaces with deterministic replies; it makes no provider requests.

The rebuilt macOS app still requires checks for Accessibility, browser-domain
permission, title changes, sleep/relaunch, and the selected provider. Browser
and native unit tests do not establish those platform behaviors.

## Project time

Tracker opens to the current month. A workday is a local date with positive
Work time in the selected scope, including a partial day. The average divides
Work by these days, not by elapsed calendar days. Day, week and month charts
use `clockRanges` (local seconds from 00:00 to 24:00) for the selected scope.
Gaps stay empty. A repeated hour can overlap on the chart; durations always
use elapsed time. Reports longer than 32 days omit these ranges. Year and
lifetime timelines show per-workday averages by month and year. The headline
uses the whole period's workday average, not the mean of monthly means.

For weekday profiles, divide each local hour's `heatmap.workSeconds` by the
number of dates with Work on that weekday in the selected scope. A worked
Monday with no morning work still counts in Monday morning's denominator.
Use the same project filter as `clockRanges`. The legacy `heatmap.seconds`
includes non-work time and is not project-specific. Yearly profiles use
these hourly aggregates, not raw records or a span from first to last work.
The weekday grid replaces the timeline for month, year and lifetime reports.
It uses 24 equal cells per day and a fixed scale: zero, then four 15-minute
bands. A weekday without Work has outlined cells, not zeroes. Pointer and
keyboard readings show the actual average, even if a repeated local hour
exceeds the 60-minute scale.
Pending activity, recording gaps and days without Work do not add workdays.
If there is activity but no Work, the unfiltered chart shows active time
instead. This keeps dates available before classification.

Project totals partition Work, including **Work without a project**. Native
`dailySeconds` splits each project's time at the same local boundaries as
`days`. The project filter stays in effect across periods. The day journal
groups contiguous activities by category and, for Work, project. A gap or a
break ends a work session. The project session list groups sessions by start
date; do not use that date to attribute work across midnight. A session edit
applies to the original activities, not just the visible part of a day.

With **Record project time** enabled, the focused document or Scratchpad
uses its owning workspace. Files, foreground agent sessions, and terminals
use their workspace. A shared Project channel uses its unique endpoint and
channel association, even when another workspace is selected. DMs, ambiguous
channels, global tools, and background sessions supply no project. Capture
uses the existing sampling interval. A change of project or document starts
a new block at the next observation. Schema 4 keeps opaque local identifiers
for projects and subjects, and a local project display name. Earlier activity
retains its original evidence and starts without project assignments.

When a continuous excursion ends in the same project within ten minutes,
the usual daily classifier can label each eligible external interval
`project` (related work), `work` (other work), `leisure`, or `other`.
The batch uses temporary project aliases and the existing title-sharing and
budget settings. A settled Work interval can receive a project decision
without changing its category. Breaks, missing samples, and a different return
project interrupt the sequence. Longer trips require a specific matching rule
or a manual assignment. Direct project capture works with AI off.

Project corrections are independent of category corrections. The inspector
can assign an occurrence or apply a match to past and future occurrences of
a document, session identity, or specific app/domain and title. Session edits
apply to the underlying activities. **Without a project** is a lasting choice.
Undo removes only that edit. Rules lists recurring project edits so they can
also be undone after restart.
