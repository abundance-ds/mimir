# Agent setup

Mimir detects Codex, Claude, Pi, Gemini, and Antigravity (`agy`) from the
login-shell `PATH`.
Presets live in `~/.mimir/launchers.json` and preserve exact argv, environment,
and working-directory policy (`workspace`, `home`, or custom). On macOS and
Linux the login-shell `PATH` is used for skill preparation and agent processes
so desktop launches find runtimes like Node. An explicit preset `env.PATH`
takes precedence. `~/.mimir/bin` is added to either path.

## Connection

Every Activity receives its scoped MCP URL, Activity and agent IDs, and
`~/.mimir/bin` on `PATH`. Mimir adds one product-owned `mimir_workbench`
connection while preserving unrelated client configuration:

| Client | Connection |
|---|---|
| Codex | one-run `mcp_servers.mimir_workbench.url` override |
| Claude | inline `mimir_workbench` HTTP definition |
| Pi | installed Mimir extension |
| Gemini | owned `mimir_workbench` stdio-proxy setting |
| Antigravity | owned stdio-proxy entry in `~/.gemini/config/mcp_config.json` |

A conflicting unrelated entry with the same name is an error. Resume uses the
exact recorded session and launch policy, never an implicit “latest” session.

The Pi extension adds `/clear` as an alias for `/new`. It calls Pi's
`ctx.newSession()` without options, so Pi owns cancellation, active-response
abort, and session replacement. The old Pi session remains available; this
command does not delete files or clear Mimir Activity history.

Antigravity inherits the Activity URL through its proxy process environment.
Its separate configuration preserves unrelated entries and refuses a conflicting
or disabled `mimir_workbench` entry. The shared Scratchpad directory is added
with `--add-dir`. Existing launcher files are not expanded when the catalog
changes; the detected catalog remains available for adding presets.

Antigravity has no automatic resume adapter. Its CLI supports
`--conversation <id>` but does not accept a caller-selected ID for a new
session. Until an exact session capture is implemented, Mimir stores the
transcript without guessing which conversation to resume. The CLI's `/resume`
picker remains available in a new launch. CLI flags are defined by `agy --help`;
see the [Antigravity CLI guide](https://antigravity.google/docs/cli-using).

## Project instructions

After a local workspace opens, Mimir creates `AGENTS.md` at its root if the
file is absent. Creation also runs for new workspaces and startup restoration,
before automatic agent resume. Setup cancellation, workspace configuration
reads, and Graph Project creation alone do not create instruction files.

Settings stores the editable `agentsTemplate` in the editor snapshot. Its
default comes from `src/shared/agents-starter.md`; blank or invalid settings
use that default. Saving or resetting the template never changes existing
project files. An existing empty `AGENTS.md` also prevents creation. Deleted
files are created again on the next open, using the current template.

`agent_instructions.rs` publishes complete contents without replacing an
existing entry, including symbolic links. Write failures leave the workspace
open and appear with other startup diagnostics. Generated files follow normal
Project Git rules. Mimir does not create, migrate, or remove `CLAUDE.md` in
user projects. Claude must support `AGENTS.md` directly; its own instruction
selection rules still apply.

The Settings control is `AgentInstructionsSettings.vue` under CLI tools;
`useWorkspaceBootstrap.js` calls the native command through
`services/agentInstructions.js` after workspace opening succeeds.

## Skills and packages

Mimir installs four packaged skills into the Private scope from `skills/`:
`mimir` (overview), `mimir-config`, `mimir-graph`, and `mimir-meetings`. A test
keeps the overview's tool list equal to the public tool allowlist.

`mimir run <name>` resolves `agents/<name>/AGENT.md` through the same Activity
path. Routines can reference agent package names directly.

Resolution order, skill projection, and package format are in
[agent-interface.md](agent-interface.md). Native ownership is `launchers.rs`,
`agent_packages.rs`, and `mimir_cli.rs`. Renderer ownership is the launcher
service/store and Activity runtime.
