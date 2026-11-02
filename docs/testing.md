# Testing and verification

## Standard checks

```bash
bun run test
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

Activity focus changes also use `node scripts/check-activity-focus.mjs` with
the same Chrome/Puppeteer options. It mounts the real Activity host, store,
and xterm, then supplies status and background record updates between keyboard
events. It does not exercise native project restoration or WKWebView focus.

Pi status has an optional check with the installed reporter and terminal
transport through the native PTY supervisor. It uses scripted lifecycle
events and creates no model request or user session:

```bash
MIMIR_PI_PACKAGE_DIR=/absolute/path/to/@earendil-works/pi-coding-agent \
  cargo test --manifest-path src-tauri/Cargo.toml --lib installed_pi_program_status_tracks_live_pty -- --ignored
```

- Tests cannot prove macOS permissions, signed identity, real audio, GitHub
  login, two-machine sync, or installed update behavior.

## Change routing

| Change | Minimum focused evidence |
|---|---|
| Workbench or Editor UI | nearest component/composable/store tests plus production build |
| Editor document identity, history, or save timing | real editor/store tests and native checks in [Editor verification](editor-system.md#verification) |
| Activity or terminal lifecycle | renderer Activity tests, native supervisor/launcher tests, live PTY smoke |
| Command or tool contract | native registry/runtime tests, service tests, command check, CLI smoke |
| Files or Git | native index/workspace/Git tests and Files/Editor tests |
| Scratchpad | `bun run test:scratchpad`; native app checks in [scratchpad.md](scratchpad.md#verification) |
| Graph | native graph/managed-Git tests, fixtures, and affected app tests |
| Tracker | native engine/store/report tests and affected app/settings tests |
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
