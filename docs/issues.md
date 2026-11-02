# Issues

Known defects and gaps. Check before editing; add problems found outside your
task scope.

## Open

- Activity focus: verify the rebuilt macOS app after repeated project switches,
  Editor-to-Main clicks, and return from another app. The first two characters
  must arrive without another click, including during status and background
  session updates. The browser check is in [testing.md](testing.md); the
  mounted-surface constraint belongs to [Activities](activities.md#workspace-projection).

- Rust dependency audit: `bun run check:advisories` reports 15 vulnerabilities
  in the locked `quinn-proto`, `rustls`, `rustls-webpki`, `webpki-root-certs`,
  `webpki-roots`, and `zip` versions. The same findings exist before the Gmail
  text conversion change. Update the affected dependency paths and repeat the
  [dependency checks](building.md#dependencies-and-licenses) before release.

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

- Files sidebar: native verification open for file-drop,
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
