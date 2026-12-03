# Issues

Known defects and gaps. Check before editing; add problems found outside your
task scope.

## Open

- Project Scratchpad: verify native focus, clean and dirty restart recovery,
  resume/moves, and ignored-file completion in all supported agent CLIs.
  Automated storage, session recovery, migration, and PTY file-write checks do
  not establish these installed-app behaviors. Follow
  [Scratchpad verification](scratchpad.md#verification).

- Chat navigation: verify unread-list focus, first-unread positioning, restart
  recovery, and offline/reconnect behavior in the rebuilt macOS app. Verify
  a shared Project chat link on two machines and confirm that both reach the
  same channel. Renderer and browser checks use disposable replies; they do
  not establish the installed app or live Team synchronization. Behavior is
  defined in [Chats](chat.md); browser checks are in [testing.md](testing.md).

- Tracker classification: verify permissions, browser title changes,
  sleep/relaunch, and the selected AI provider in the rebuilt macOS app.
  Automated tests cover backlog recovery and corrections; browser checks use
  deterministic replies. See [Tracker verification](tracker.md#verification).

- Rust lint: `cargo clippy --manifest-path src-tauri/Cargo.toml --lib -- -D warnings`
  fails on a needless borrow in `graph_identity.rs::update_manifest`
  at the `write_bytes_atomic` call. Remove the redundant path borrow.

- Identity: verify first-open setup, Settings, shared organisation sync, and
  Scribe participant defaults in the rebuilt macOS app. Native tests and
  browser keyboard/layout checks pass, but do not establish WKWebView behavior.
  The contract is in [Graph identity](business-graph.md#you-and-organisation).

- Rust formatting: `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`
  reports existing formatting differences in
  `src-tauri/src/launchers.rs::parse_pi_models_output`.

- Pi integration and packaging (deferred): retain the existing integration.
  Do not expand it, extract or publish a package, or bundle a Pi runtime until
  this work is explicitly resumed. Direction to revisit:
  - Outside Mimir: normal Pi with the user's settings and extensions. Inside
    Mimir: the same upstream Pi with those settings and extensions, plus
    Mimir's integration and Activity connection. No fork or replacement of
    the global Pi installation; no changes to unrelated user configuration.
  - Separate extension code from its delivery policy. A self-contained Pi
    package can remain in this repository. Prefer one implementation with a
    Mimir-tested version supplied for Mimir launches; independent installation
    for standalone Pi is optional, not another required setup step. Define
    version compatibility and prevent duplicate loading before distribution.
  - Mimir owns domain operations, validation, stored state, and review. Pi
    owns agent execution and conversation state. The extension owns the
    Pi-side connection, references, and context injection. Keep one capability
    registry; MCP and the CLI remain adapters for other agents and scripts.
  - Generic completion behavior should use Pi's APIs where possible. Package
    extraction alone does not remove the custom-editor compatibility limit.
    Revisit suitable upstream APIs separately from distribution.
  - A managed runtime, separate settings/credential profile, and RPC control
    remain optional future decisions, not requirements of this launch model.
  Current behavior belongs to [agent-setup.md](agent-setup.md).

- Activity focus: verify the rebuilt macOS app after repeated project switches,
  Editor-to-Main clicks, and return from another app. The first two characters
  must arrive without another click, including during status and background
  session updates. The browser check is in [testing.md](testing.md); the
  mounted-surface constraint belongs to [Activities](activities.md#workspace-projection).

- Dependency audit: `bun audit --prod` reports the existing `zod@4.4.3`
  collection-allocation vulnerability (GHSA-mrhx-c7xc-m3w5). `cargo audit`
  reports 23 vulnerabilities in the unchanged Rust lockfile, including
  `libsqlite3-sys`, `libz-sys`, `pulldown-cmark`, `quinn-proto`, `quinn-udp`,
  `rustls`, and `zip`. These dependencies were not added by terminal images.
  Update the affected dependency paths and repeat the
  [dependency checks](building.md#dependencies-and-licenses) before release.

- Full renderer suite: Files integration has nine failures, Graph integration
  has one close-confirmation failure, and the Pi extension test cannot resolve
  `@mariozechner/pi-coding-agent`. These are outside the passing terminal image
  checks. The separate Live Preview failure is listed below.

- Terminal images: installed-app launch/resume and app-restart checks remain
  open. The real Pi/browser, native WebView, PTY, and database checks cover the
  components separately. See [Terminal images](activities.md#terminal-images)
  and [Testing](testing.md) before updating the pinned xterm beta dependencies.

- Pi Graph references: native macOS verification remains open for `@g:`
  stable suggestion geometry, keyboard selection after launch/resume,
  submitted context, and always-on instruction context. Pi preset controls also need a rebuilt native
  app check after their browser verification.
  The native contract check uses real Graph handlers, MCP, and the installed
  Pi CLI through a PTY. The editor check covers controlled failure cases.
  Neither establishes WebView behavior. The contract is in
  [Pi Graph references](agent-setup.md#pi-graph-references).

- Antigravity status: verify working, completion, error, approvals, and repeated
  prompts in the macOS app. The installed-CLI check verifies blocking reports
  without terminal negotiation; scripted PTY tests cover the remaining states.
  The contract is in [activities.md](activities.md#agent-status-signals).

- Pi status: native macOS UI verification remains open for the working
  indicator, input dialogs, and repeated prompts after launch/resume. Native
  PTY checks use Pi's installed status reporter with scripted lifecycle events.
  The contract is in [activities.md](activities.md#agent-status-signals).

- Scribe automatic stop: signed installed-app checks remain open for call-app
  mute/unmute, leave, input-device changes, and excluded dictation apps during
  a call. Native tests cover the decision policy and recording lifecycle, but
  do not prove each meeting app's microphone behavior. See [meetings.md](meetings.md).

- Google downloads: checks with real Gmail attachments, Drive files and
  exports, shared-drive access, and account selection remain open. Follow
  [Google download verification](agent-interface.md#google-download-verification).

- Terminal links and Pi navigation: native macOS verification remains open for
  file-link clicks, Command+Up/Down, trackpad scrolling after screen restore,
  resize, and drag selection. Browser checks
  use the real xterm and installed Pi full-screen renderer; they do not establish
  WKWebView behavior. Contracts are in [activities.md](activities.md#terminal-links).

- Editor preview test: `livePreview.test.js` → `keeps the accent on the nested
  marker span` fails in isolation and in the full suite. The heading's computed
  color is empty instead of `rgb(220, 220, 220)`; browser behavior needs checking.

- Release 0.4.1: CI, published-file digests, source manifest, update feed,
  macOS signature, and notarization checks passed. Installed-app launch,
  relaunch, file save, terminal, permissions, Scribe, and managed Git checks
  remain open. Follow [release smoke](building.md#release-smoke).

- Workspace moves: native macOS checks remain open for the folder picker and
  a real Codex conversation resumed in a second folder. The sandbox blocks
  the local preview server and Chrome launch. Renderer tests and a native
  shell PTY check pass; they do not prove the installed Codex UI. Behavior is
  defined in [Workspace moves](activities.md#workspace-moves).

- Sidebar resize: native macOS checks remain open for 120 px controls,
  drag collapse/reopen, and window-button clearance. Renderer tests and
  `scripts/check-sidebar-geometry.mjs` pass; they do not prove native layout.

- Project instructions: browser layout and native macOS checks remain open
  for the default template editor and project creation/restoration. The
  sandbox blocks the local preview server. Check Settings > CLI tools and
  a disposable workspace in the native app; behavior belongs to
  [agent-setup.md](agent-setup.md#project-instructions).
  Also check the AGENTS.md default action and Cmd+Z after autosave in the
  native app; browser keyboard checks do not establish native menu routing.

- Review discussions: visual macOS checks and a real restart check of saved
  review records remain open. See
  [Discussions in a review](comments.md#discussions-in-a-review).

- Review gutters: browser and native macOS layout checks remain open for line
  number toggles, wrapped Split alignment and reading position, long files,
  and offscreen comment markers. The sandbox blocks the local preview server.
  Behavior belongs to [Editor review](editor-system.md#proposal-and-git-review).

- Spelling: native macOS verification of Mimir-drawn underlines, the custom menu,
  and absence of native popups remains open. The development sandbox denies
  access to the Apple spelling service (`NSCocoaErrorDomain` 4099, sandbox
  restriction). Renderer mocks and a native compile cannot close this check;
  follow [Editor spelling verification](editor-system.md#spelling-and-automatic-text-input).

- `scripts/tauri.mjs`: the Windows release error cites a restoration path in
  `building.md` that the doc does not contain. Fix the message or add the path.

- Code comments in `useBoardDrag.js` and `BusinessGraphApp.test.js` cite a
  `gotchas.md` anchor that does not exist; the constraint is a bullet under
  [UI and input](gotchas.md#ui-and-input).

- Interactive sheets (deferred): Markdown tables lack cell editing and live
  formulas. Candidates: Jspreadsheet CE, Univer Sheets, Handsontable +
  HyperFormula. Check size, formulas, and licenses. Multi-user editing is
  separate scope.

- Connection setup: automated coverage exists for credentials, OAuth flows,
  login subprocess lifecycle, and inline forms. Remaining: signed-app checks
  with real Google/Slack consent, Slack/Granola Keychain storage, and GitHub
  login. The agent runs the checks; the user supplies only login and consent.

- Native Editor menu: Select All, Undo, and Redo call the Editor surface even
  when a non-editor text input (e.g. Go to search) has focus. Route these edit
  commands to the active text control. Copy/Cut/Paste use native roles.

- Editor document changes: native macOS verification needed for sidebar opens,
  key routing, close decisions, and restart recovery. Follow
  [Editor verification](editor-system.md#verification).

- CLI entry path: `bin/mimir.mjs` compares `pathToFileURL(process.argv[1])`
  against `import.meta.url` without resolving symlinks. A symlink (e.g.
  `/tmp` vs `/private/tmp` on macOS) silently exits with status 0. Resolve both
  paths before comparison.

- Scribe notification repair: banner/RECORD behavior, repeated-call CPU, call
  transitions, and signed installed-app verification need real-app records.
  See [meetings.md](meetings.md).

- Files sidebar: native verification open for output-folder visibility and
  automatic updates, file-drop,
  workspace-switch-during-search, and click/Return rename-focus.
  See [files.md](files.md#verification).

- Release 0.3.3: basic signed-app checks passed
  ([building.md](building.md#release-smoke)). Permission prompt capture,
  Scribe smoke, and managed Git evidence remain open.

- Image preview: verify physical pinch, default-app opening, and return-focus refresh in the installed macOS app.

- Git dependency review: revisit the local Git and `gh` dependency after real
  Team onboarding. Keep it (no Mimir-owned token) unless `gh` install or
  sign-in causes repeated setup friction; only then consider GitHub device
  login. Keep the existing-repository-only URL handoff while GitHub's form
  handles owner, visibility, and collaborator choices.

- Managed Team: needs a signed-release smoke record covering GitHub login,
  repository URL setup, two-machine sync, offline recovery, History, and
  repository migration. Automated tests cover rollback, validation, limits,
  batching, merging, and recovery.

- Project-specific agent context (deferred): `contextPolicy` and isolation
  code removed. Before reintroducing, define retrieval boundary, workspace
  behavior, and human control as one design. A workspace Project link
  associates new work but does not restrict graph reads.

- Local Apps management (deferred): `Settings > Apps` was removed (no local
  definitions, duplicated navigation). Native app commands, catalog, launch
  pipeline, and SDK remain. Revive only for real definitions under
  `~/.mimir/apps`: one Settings destination, local apps and diagnostics only.
  Built-in apps (Today, Scribe, Business graph, Tracker) stay out.

- Scribe not ready: `com.abundanceds.mimir` identity needs signed installed-app
  smoke (TCC, microphone, live transcription, Stop, library reads). Live
  audio-to-durable transcript and interrupted-recording recovery still need
  signed end-to-end records. Automated contracts do not substitute for those.

- Business graph: desktop screenshots (narrow/default/wide, rail,
  reduced-motion) remain a manual release check.

- Terminal `working` status (deferred): current live-shell state is `idle`.
  Any implementation needs the command-boundary contract in
  [activities.md](activities.md#plain-terminal-status).

- Terminal replay: verify no replay after >5 min minimized in rebuilt macOS app.
  Mocked tests cannot prove WebKit scheduling or GPU behavior.

- Live Preview nested emphasis: `***bold italic***` keeps its inner `**`
  visible. In `livePreview.js`, `StrongEmphasis` is never reached
  because `Emphasis` returns false; the Emphasis handler hides only the
  outer marks (first and last `EmphasisMark`).

- Editor comment navigation is available only while the formatting toolbar is
  enabled. Add reusable keyboard or menu commands before treating comment
  navigation as independent of toolbar visibility.

- Proposal restart: `create` proposals survive in `proposals.json` but have
  no open tab after restart. `checkProposalsForFile` in
  `useEditorProposalLifecycle.js` only checks proposals matching the
  current file's path, so `create` proposals stay invisible.
