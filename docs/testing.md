# Testing and verification

## Standard checks

```bash
bun run test
node --test bin/*.test.mjs
bun run build
bun run docs:check
bun run check:commands
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo test --manifest-path src-tauri/Cargo.toml
cargo check --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

Use `bun run` wrappers, not Vitest or Vite directly (`scripts/test.mjs` sets
`NODE_OPTIONS`). Vitest includes `src/**/*.test.js`. Rust tests sit beside their
module; `src-tauri/tests/` holds the CLI contract test and fixtures.

The application tests do not run the standalone paper engine tests.
Run these checks when you change paper retrieval:

```bash
cargo test --locked --manifest-path src-tauri/crates/mimir-papers/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/crates/mimir-papers/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib paper_tools
```

The normal tests use local fixtures. For an optional live check, run
`cargo test --locked --manifest-path src-tauri/Cargo.toml --lib live_paper_batch_and_cache -- --ignored`.
This sends two public DOIs to external services and uses a temporary cache.
It also reads a reference from a citation range and a PDF page on macOS.
To check Vision on an image-only fixture, run
`cargo test --locked --manifest-path src-tauri/crates/mimir-papers/Cargo.toml native_ocr_is_opt_in_and_labeled -- --ignored`.

For a broader public check, run the following command. It sends DOI, PMID,
and PMCID examples to external services. It checks article titles, source
archives, linked data files, and explicit reports of unavailable files.

```bash
cargo test --locked --manifest-path src-tauri/crates/mimir-papers/Cargo.toml --test providers -- --ignored --nocapture
```

To test the Chrome download with a temporary local site and a test cookie,
run the following command on macOS. It opens a separate browser window
and closes it after the test. It does not use a real publisher account.

```bash
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib chrome_handoff_uses_one_temporary_session -- --ignored
```

### Paper retrieval coverage

The reference implementation is [fetchpdf 0.1.13](https://github.com/The-Metascience-Observatory/fetchpdf).
Compare behavior on the same inputs, not the number of source files.

| Area | Regression checks |
|---|---|
| XML and HTML | Replay the PubMed and Europe PMC identity checks, preprint JATS, Elsevier, Crossref, PMC revisions, publisher links, and denial responses. |
| Source | Check arXiv identifiers, versions, original TeX and tar files, gzip integrity, and PDF-only submissions. Check each retrieval mode. |
| Public PDF | Check DOI ownership, preprint routes, DSpace ORIGINAL bundles, CORE hits, and Internet Archive redirects. |
| Text | Compare the headings, table spans, notes, captions, and excluded bibliography in `src-tauri/crates/mimir-papers/tests/fixtures/article.xml` with the upstream Markdown conversion. |
| Attachments | Check publisher ownership, PMC image names, Atypon listings, Wayback fallback, Elsevier HTTP 300 listings, nested OSF folders, deposit versions, file types, and limits. |
| Identity | Replay upstream front-page decisions from `tests/fixtures/fetchpdf-identity.json` in the crate. Mimir also rejects a supplement that matches the article title. Check conflicting DOIs, previews, covers, and scans. |
| Institutional access | Test separate profiles, approval expiry, manual DOI binding, partial files, wrong PDFs, and sensitive filenames. The local test does not prove a real subscription works. |
| Mimir additions | Check private caching, bounded part reads, citations, Crossref matches, PDF pages, and OCR separately. |

For a real subscription test, use a supported DOI with no public publisher
copy. Follow [institutional access](agent-interface.md#institutional-access).
Check for a verified PDF with source `institution`. A public PDF, an open
browser window, or a cache hit does not prove institutional access. Check
that the result and manifest contain no browser credentials or redirect URLs.

The tests do not establish full upstream parity. Mimir uses the extraction
order, not the flat-text screening mode. It does not import browser cookies,
use paid API keys, automate login forms, unpack archives to disk, generate
PDFs, or run the upstream AI agent. The tests cover selected upstream cases,
not all publishers or all upstream tests. See [the tool contract](agent-interface.md#research-papers).

## Important limits

- Renderer tests use happy-dom and mocked Tauri modules. They do not prove Rust,
  native windows, PTYs, dialogs, Keychain, Trash, capture, or GPU geometry.
- The default invoke mock returns `undefined`; tests that consume native data
  must provide a representative result.
- `src/test/setup.js` (`VALID_TAURI_COMMANDS`) and Rust `generate_handler!` are
  separate command lists; `bun run check:commands` compares them. Edit both.
- Golden IPC fixtures under `src-tauri/tests/fixtures/ipc/` pin important Rust
  response shapes used by renderer tests. Regenerate an intentional change with:

```bash
UPDATE_IPC_FIXTURES=1 cargo test --manifest-path src-tauri/Cargo.toml ipc_fixtures
```

Terminal link and mouse changes also use `node scripts/check-terminal-links.mjs`
with Chrome and Puppeteer Core (`CHROME_PATH` and `PUPPETEER_MODULE` can select
installations). Set `PI_TUI_MODULE` to an installed `pi-tui/dist/index.js` to
include Pi's full-screen renderer, mouse selection, navigation, and small
trackpad deltas before and after checkpoint restore. This runs
the real renderer in a browser harness, not the native macOS application.

Terminal image and xterm dependency changes use
`node scripts/check-terminal-images.mjs` with the same Chrome/Puppeteer options.
`PI_TUI_MODULE` adds installed Pi image frames, crop/resize, and checkpoint
recovery between redraws. `TERMINAL_IMAGE_SCREENSHOT` saves the last Pi frame.
With a Vite server running, `swift scripts/check-terminal-images-webkit.swift`
runs the shared fixture in a separate macOS WebView. An optional base URL is
the first argument. These checks cover rendering, upload reuse, image recovery,
renderer changes, and split transmissions; they do not restart the installed
Mimir application. Set `TERMINAL_IMAGE_PERFORMANCE=1` for the browser runner,
or pass `--performance` to the Swift runner, to include large-image redraw and
checkpoint timings. Warm operations must not decode images or encode unchanged
checkpoint data; timing values have no machine-specific pass threshold. The
owning contract is [Terminal images](activities.md#terminal-images).

Activity focus changes also use `node scripts/check-activity-focus.mjs` with
the same Chrome/Puppeteer options. It mounts the real Activity host, store,
and xterm, then supplies status and background record updates between keyboard
events. It does not exercise native project restoration or WKWebView focus.

Chat navigation changes use `node scripts/check-chat-navigation.mjs` with the
same Chrome/Puppeteer options. `CHAT_SCREENSHOT_DIR` selects an existing output
directory for theme screenshots. The check mounts the real sidebar, Chat
view, and stores with disposable replies. It checks unread previews, message
anchors, preserved workspace and Editor state, section collapse, keyboard access, sidebar widths, rail access,
and narrow dialogs. It does not establish native focus, live server behavior,
or shared Project link synchronization between machines. The owning contract
is [Chats](chat.md).

Claude Code has an optional installed-CLI check through the native PTY
supervisor. It checks startup, work on a prompt, and cancellation in a
temporary home. A local listener holds the request open. The test uses no
user credentials or remote model:

```bash
MIMIR_CLAUDE_BINARY="$(command -v claude)" \
  cargo test --manifest-path src-tauri/Cargo.toml --lib installed_claude_program_status_tracks_live_pty -- --ignored
```

Pi status has an optional check with the installed reporter and terminal
transport through the native PTY supervisor. It uses scripted lifecycle
events and creates no model request or user session:

```bash
MIMIR_PI_PACKAGE_DIR=/absolute/path/to/@earendil-works/pi-coding-agent \
  cargo test --manifest-path src-tauri/Cargo.toml --lib installed_pi_program_status_tracks_live_pty -- --ignored
```

Antigravity has an optional installed-CLI check through the native launcher
and PTY supervisor. It uses an isolated home and dummy API credential, stops
at onboarding, and verifies blocking status without a terminal capability
reply. It does not sign in or call a model:

```bash
MIMIR_AGY_BINARY=/absolute/path/to/agy \
  cargo test --manifest-path src-tauri/Cargo.toml --lib installed_antigravity_reports_status_without_terminal_negotiation -- --ignored
```

Pi Graph completion has a native cross-process test. It calls the real Rust
Graph handlers through MCP, then exercises the production completion and
injection code. With an installed Pi package, the same test also starts the
real CLI through a native PTY in regular and full-screen modes. A test-only
observer captures prepared prompts before model execution; it uses a temporary
profile without user credentials.

```bash
MIMIR_PI_PACKAGE_DIR=/absolute/path/to/@earendil-works/pi-coding-agent \
  cargo test --manifest-path src-tauri/Cargo.toml --lib pi_graph_completion_uses_native_mcp_data -- --nocapture
```

The complementary editor check covers Graph, instruction-file context,
local-file imports at startup and through Pi's real read tool, and native
skill completion. It uses native-shaped summary fixtures and a
controlled MCP server for delayed responses and failures. It checks stable
composer geometry across changing result counts, loading, empty, and error
states, preserved selection, and stale keyboard/mouse rejection. Pi's `fd`
binary must be on `PATH`, or set `FD_PATH` to its absolute path:

```bash
MIMIR_PI_PACKAGE_DIR=/absolute/path/to/@earendil-works/pi-coding-agent \
  node scripts/check-pi-graph.mjs
```

These checks make no model requests and do not exercise the native macOS
WebView. Do not substitute invented search rows for native summary fixtures.

- Tests cannot prove macOS permissions, signed identity, real audio, GitHub
  login, two-machine sync, or installed update behavior.

## Change routing

Review typing: with `bun run dev` running, use
`node scripts/check-review-performance.mjs`. It accepts the same `CHROME_PATH`
and `PUPPETEER_MODULE` settings as the other browser checks. The real review
component and store run sustained typing in both layouts. The diagnostic
baseline repeats the old full-diff count; the fixed path must perform no full
diff builds and must keep compact history. It reports timings without a
machine-specific pass threshold. `harness/review-performance.html` also supports
manual typing; `?run` runs the probe. Browser results do not prove native input
or restart behavior.

| Change | Minimum focused evidence |
|---|---|
| Workbench or Editor UI | nearest component/composable/store tests plus production build |
| Editor document identity, history, or save timing | real editor/store tests and native checks in [Editor verification](editor-system.md#verification) |
| Activity or terminal lifecycle | renderer Activity tests, native supervisor/launcher tests, live PTY smoke |
| Command or tool contract | native registry/runtime tests, service tests, command check, CLI smoke |
| Files or Git | native index/workspace/Git tests and Files/Editor tests |
| Scratchpad | `bun run test:scratchpad`; native app checks in [scratchpad.md](scratchpad.md#verification) |
| Graph | native graph/managed-Git tests, fixtures, and affected app tests |
| Tracker | native classification/engine/store/report tests, affected renderer tests, and browser checks in [Tracker verification](tracker.md#verification) |
| Routines or Apps | native owner tests and affected service/store/host tests |
| AI | native model/provider/transport tests and affected renderer AI tests |
| Scribe | `bun run check:meetings`, native meeting/audio/detection tests, and affected app tests |
| Release/signing/dependencies | release script tests, advisory/SBOM checks, and clean-tree package build |

Managed Git needs temporary bare-remote tests for setup, batching, exclusion,
merge, and recovery. Before release it also needs a signed-build smoke with a
real GitHub CLI login, organization repository, offline edits, and two machines.

For local Scribe decoder changes, also run the ignored Metal probes with a
catalog model and local 16 kHz mono PCM16 WAV files. Set
`MIMIR_SCRIBE_MODEL_PATH` and `MIMIR_SCRIBE_WAV_PATH`; optionally set
`MIMIR_SCRIBE_HISTORY_PATH` to a UTF-8 file with preceding transcript context.
Keep meeting audio and transcript fixtures outside the repository.

```bash
cargo test --manifest-path src-tauri/Cargo.toml --lib production_metal_window_repetition_regression -- --ignored --nocapture
cargo test --manifest-path src-tauri/Cargo.toml --lib production_metal_healthy_audio_preserves_previous_output -- --ignored --nocapture
```

The recovery probe takes one speech window of at most 30 seconds. The comparison
probe takes consecutive windows and checks normal text, timestamps, segment IDs,
context, and decode counts against the previous successful path. Use recordings
from both channels and each affected model. Sample probes do not establish
whole-meeting word accuracy or signed-app recording behavior.

Scribe release evidence must use the signed installed app for permission,
dual-channel capture, provider routes, forced-restart recovery, retention, and
deletion. Portable tests and fake audio cannot satisfy these claims. Exact
release commands are in [building.md](building.md).

For Scribe automatic stop, use the signed installed app and record the app,
browser (if applicable), and macOS versions. Check each supported call setup:

- Mute and unmute in the call app, then leave the call. Record whether mute
  releases microphone input and whether leaving causes Stop.
- Start and stop an excluded dictation app during the call and during the
  pending stop. Repeat with another non-excluded app.
- Restore microphone use in the same call app before five seconds pass.
- Change the input device during a call. Check that a temporary detection
  failure does not stop recording.
- Exclude the tracked app or disable detection during the pending stop.
- Continue after automatic stop, then start a new recording while the earlier
  transcript is still processing. Check that the old run cannot stop the new run.

The automatic-stop contract belongs to [meetings.md](meetings.md).
