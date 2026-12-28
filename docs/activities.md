# Activities

An Activity is the execution record for terminals, CLI agents, process Apps,
and Routine runs. Files, Routines, Chats, and stable Apps are singleton Tools
that do not appear in Activity history.

## Authority

- Native Rust owns PTY-backed records, processes, persistence, status, and
  lifecycle constraints. The renderer owns singleton navigation and surfaces.
- Inspect host and origin, not `kind`, to determine authority.
- Commands retain exact argv, working directory, and environment boundaries.
- Plain terminals start ephemeral; closing or archiving promotes them to durable
  History. Agents and Routine runs are durable from launch.

## Plain terminal status

A live plain shell is `idle`. PTY output cannot prove that a foreground command
started or ended. Only process exit changes it to done, stopped, error, or
interrupted. Do not infer command state from output or silence.

## Agent status signals

Native `activities/status.rs` reads CLI terminal control sequences. Codex
launches set a one-run `tui.terminal_title` override (Codex configuration is
not edited) so Mimir receives explicit word
states (Starting, Working, Thinking, Waiting, Ready, Action Required) even with
`tui.animations=false`. Resume refreshes this integration. Ordinary PTY
redraws never replace an explicit CLI status signal. Already running processes
need a new launch or resume to receive the override.

Claude Code [reports status](https://code.claude.com/docs/en/terminal-config#see-session-status-in-your-terminal)
after a terminal capability check. Only for a Claude agent, the native PTY
supervisor answers the exact OSC `7501;?` query once per process. It queues a
fixed reply before the renderer can answer the next device query. Replay never
sends input. This avoids dependence on animated title symbols. Setting
`CLAUDE_CODE_DISABLE_TERMINAL_TITLE=1` also disables these reports.

Pi launches and resumes set `PI_PROGRAM_STATUS=1` in the process environment.
This is a Mimir-owned launch override; Pi's settings file is not changed.

Antigravity launches set `AGY_CLI_OSC7501=on` (requires AGY 1.4 or later).
AGY otherwise waits for a terminal capability reply.
The override applies only to the child environment; saved presets, custom
titles, and AGY settings stay unchanged. Existing AGY processes need a new
launch to receive the override.

Native `program_status.rs` validates OSC 7501 root reports from all three agents,
even without an attached terminal view. Child records and unsupported or
malformed reports cannot replace the Activity state.

A valid program report takes priority over titles, bells, and legacy progress
signals until a terminal full reset or a new process. `working`, `done`,
`error`, and `idle` map directly; `blocked` maps to blocking `needs-input`;
`clear` removes the signal and shows `idle`. Program states survive silence,
screen changes, and redraws. Actual process exit remains authoritative.

`done` and `error` can describe a response while the CLI remains open. Native
process ownership and `session.exit` determine liveness, terminal attachment,
and stop/archive actions. They must not be inferred from those status words.

## Terminal links

Terminal hyperlinks (OSC 8) retain the complete target when a CLI draws the
label on separate rows. Local paths and local `file:` URLs open through the
Editor; relative targets use the Activity launch directory. HTTP(S) targets
use the external opener. Other URL schemes and remote file hosts are rejected.
`terminalLinkInteraction.js` owns recognized link clicks before mouse reporting
can send them to a full-screen CLI. A drag replays the delayed press and keeps
the terminal/CLI selection behavior; redraws invalidate pending clicks.

Plain file references survive terminal wraps. Recovery for breaks inside path
components uses the loaded file index to accept one complete path across up to eight consistently
indented rows. It does no disk I/O on hover and preserves a complete existing
path before apparent continuation text. Unknown or ambiguous paths are not
reconstructed. Slash-boundary recovery for file paths and web addresses accepts
up to three indented rows without an index match. Arbitrary hard-row splits in
web addresses need an explicit hyperlink target.

`mimir://graph/<id>` links in terminal output open Graph Details. Links work
across line wraps and up to two indented continuation lines (consistent
indentation required). Recovery needs one matching ID in the loaded Graph; it
uses an in-memory index and does not read files or request data on hover.
Unloaded records, ambiguous matches, and table-border continuations are not
recovered.

## Terminal images

`terminalImages.js` owns Kitty inline images and the version-bound bridge to
the pinned xterm/image-addon beta set. It keeps uploaded data when Pi deletes
only placements, defers cursor-preserving alternate-screen placements until
the synchronized frame ends, and keeps tile geometry stable across DOM/WebGL
and font changes. Public terminal resets also clear uploads and pending decoders.
Do not update the xterm packages independently. SIXEL,
iTerm images, animation, filesystem transfers, and multiple placements per
Kitty image ID are not part of this integration.

`terminalImageCache.js` keeps decoded sources separate from immutable placement
canvases. Placement-only deletion retains sources; upload replacement, removal,
reset, and disposal invalidate them. Crop and scale use one canvas draw, not
new `ImageBitmap` copies. A 32 MiB LRU pixel budget covers reusable sources and
prepared canvases, in addition to the placement store below. Under pressure,
drop prepared canvases before sources. Never clear a canvas still held by a
placement in scrollback. This cache trades bounded memory for warm redraws
without decoding; it is not part of checkpoints.

Every PTY spawn, including resume, reports `TERM_PROGRAM=mimir` and removes
inherited outer-terminal identity variables. Pi receives `PI_IMAGE_PROTOCOL=kitty`,
`PI_HYPERLINKS=1`, and `PI_TRUE_COLOR=1`; explicit preset values for these three
variables take precedence. Pi settings and its installed package are not changed.

Checkpoint format 2 stores text, painted image tiles, and reusable uploads in
one JSON envelope. Format 1 remains readable. Image encoding occupies the
ordered terminal queue so output and resize cannot cross the saved sequence.
An incomplete control sequence, multipart image, or synchronized frame must
not advance a checkpoint. Native revision/lease checks and atomic tail
compaction apply to the complete envelope. PNG and upload-base64 encodings use
a shared 16 MiB encoded-character cache with weak image/Blob keys; unchanged
pixels and uploads do not need encoding again. The first upload encoding uses
`FileReader`, not a JavaScript byte-to-string loop. Encoding remains inside the
ordered capture boundary, and the checkpoint format is unchanged.

Per terminal, encoded uploads are limited to 16 MiB, decoded placements to
32 MB, individual images to 8 MiB and 8 megapixels, and pending multipart
uploads to four. Image snapshots have a 16 MiB payload budget; older omitted
placements restore as placeholders. Source dimensions are checked before
pixel decoding; zlib output is limited to 32 MiB. Restore inserts images in
storage-ID order so memory eviction cannot skip older entries.
The native checkpoint limit is 48 MiB
including text and JSON overhead. The raw event tail is 16 MiB so one maximum
base64 image fits before the first attachment. These limits also apply while
an Activity is hidden. Data already removed from older text-only checkpoints
cannot be recovered by the new format.

## Terminal navigation keys

Command+Up/Down scroll xterm history. In a Pi Activity with the alternate
buffer active, they send Control+Home/End instead: Pi owns the full-screen
transcript and uses those bindings to reach its start/end. The end action also
follows new output. This uses Pi's default bindings; custom Pi remapping must
retain those keys. Restoring or ended processes receive no navigation input.

## Workspace projection

Workspace switching hides other Project Activities but never stops or retargets
them. Home/custom-cwd Activities stay global. Scope is captured at launch and
changes only through an explicit workspace move. Restoring an Activity from
another workspace opens that workspace first. Activities do not add folders to
the project switcher. Each workspace remembers its selected Activity and visible Editor tab for the app
session only.

`ActivityHost.vue` mounts surfaces on first visit and keeps their DOM order
stable across record updates. Moving an existing surface can remove keyboard
focus even when its component remains mounted. The host reads current records
by ID; Activity recency and navigation order must not move mounted surfaces.

## Workspace moves

Local Codex agent Activities can move to an existing workspace. Preparation
validates the folder and reads the exact CLI session binding before stopping
anything. The native respawn path still requires an ended process; only a
successful spawn replaces the saved workspace and launch record. A failed
spawn retains the stopped source Activity for retry. CLI startup failures after
spawn remain visible at the destination, as with ordinary resume.

The move keeps the Activity identity, title, launch policy, and CLI conversation.
It replaces the working-directory argument with explicit `--cd`, refreshes the
Mimir tool context, and sets workspace scope. Subsequent resumes use that
recorded workspace even if the preset uses home or a custom directory. Project
files and provider transcripts are not moved. Old project references remain in
the conversation; Codex loads the destination context on resume. Other CLI
providers, remote sessions, managed worktrees, Apps, and Routine runs are not
eligible until their directory-change behavior is verified.

Renderer ownership is `useActivityWorkspaceMove.js`, `MoveActivityDialog.vue`,
and `activityRuntime.js`; native preparation is in the Activity supervisor.

## PTY lifecycle and recovery

- PTY bytes remain binary. Output and resize share one ordered sequence.
- xterm is the terminal state engine. One mounted run owns one xterm model,
  which keeps consuming output while hidden.
- Keep macOS background throttling disabled; batch output without crossing
  resize events, and reveal only after catch-up.
- Checkpoints and a bounded event tail live in
  `~/.mimir/activities/activities.sqlite3`.
- Startup reads the Activity records and retained byte counts. Opening a terminal
  or searching its history reads saved output on demand. A history search keeps
  only its results after it reads each archived terminal.
- xterm's serializer omits mouse encoding. `terminalMouseState.js` observes
  parsed SGR cell/pixel mode changes and appends the active encoding to each
  checkpoint. Reset this state when resetting the terminal for a new run.
- Forward both xterm input channels: `onData` is UTF-8; `onBinary` contains
  raw bytes. Legacy mouse reports, including those from older checkpoints,
  use the binary channel. Both channels share the ordered PTY input queue.
- Checkpoint writes use run, revision, durable-sequence, and renderer-lease
  checks; a stale WebView cannot trim newer output.
- Never checkpoint a failed terminal model; clear its queued events before
  resume.
- Restored live processes become `interrupted`; Mimir never claims an old PTY
  survived application exit.
- Install the Activity listener before the initial native list and terminal
  restore calls.
- Stop is idempotent. Archive and clear require an ended Activity; native code
  enforces this, not only the UI.

Interrupted agents can resume their exact CLI session when their workspace
becomes active. One attempt per app session; explicit error after 45 s without
output. Deliberately stopped Activities do not resume.

Native ownership is `src-tauri/src/activities/` and `activity_commands.rs`.
Renderer ownership is the Activity stores, Workbench lifecycle composables,
main tabs, and Activity surfaces. Launcher and continuation details are in
[agent-setup.md](agent-setup.md).

## Terminal resize position

Resizing keeps the view at the bottom if already there. Otherwise a temporary
anchor follows the first visible logical line through wrapping changes; a
cleared-and-redrawn history falls back to saved scroll percentage.

The anchor lasts one second after the latest resize event. User input (wheel,
pointer, keyboard, paste), hiding the Activity, changing terminal buffers, or
starting a new run cancels it. Alternate screens keep the CLI's own behavior.
The anchor is not saved in checkpoints. Text
that has left scrollback cannot be recovered.

`terminalResizeAnchor.test.js` checks the real xterm buffer.
`scripts/check-terminal-resize.mjs` checks display scroll timing (Node +
Puppeteer Core; `PUPPETEER_MODULE` and `CHROME_PATH` select installations).
These checks do not establish macOS WebView behavior.
