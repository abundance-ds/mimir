# Agent setup

Mimir detects Codex, Claude, Pi, Gemini, and Antigravity (`agy`) from the
login-shell `PATH`.
Presets live in `~/.mimir/launchers.json` and preserve exact argv, environment,
and working-directory policy (`workspace`, `home`, or custom). The preset array
order in `launchers.json` is the single ordering authority for Go to (`Cmd+P`),
Go to agent chords (`1`–`9`), New Tab (`Cmd+T`), and agent pickers; Settings
saves agent presets before terminal presets. On macOS and
Linux the login-shell `PATH` is used for skill preparation and agent processes
so desktop launches find runtimes like Node. An explicit preset `env.PATH`
takes precedence. `~/.mimir/bin` is added to either path.

## Pi launch presets

Multiple named Pi presets share one detected Pi installation. Provider,
Model, and Thinking controls edit the existing `--provider`, `--model`, and
`--thinking` argument pairs; there is no separate model configuration store.
`launcher_list_pi_models` queries authenticated models asynchronously with
`pi --no-mcp --no-skills --no-prompt-templates --no-themes --no-context-files --list-models`
on the login-shell `PATH` and parses `stdout` after the table header. Selecting
a catalog entry writes both `--provider` and `--model` (safe for gateway model
IDs containing `/`) and updates an untouched default preset title (`Pi N` →
`Pi · <model>`).
Unrelated arguments and environment values remain intact. Blank options use
Pi's defaults. A provider requires a model because Pi ignores a provider-only
selection. Model ids and provider names remain open text for custom providers.

Saved preset changes apply to new launches. Existing Activities retain their
recorded launch policy for resume; Pi's own in-session model controls remain
available.

## Connection

Every Activity receives its scoped MCP URL, Activity and agent IDs, and
`~/.mimir/bin` on `PATH`. Mimir adds one product-owned `mimir_workbench`
connection while preserving unrelated client configuration:

| Client | Connection |
|---|---|
| Codex | one-run `mcp_servers.mimir_workbench.url` override (or `env.MIMIR_MCP_URL` when global stdio `mimir_workbench` is configured) |
| Claude | inline `mimir_workbench` HTTP definition (omitted when global stdio `mimir_workbench` is configured, so its proxy inherits `MIMIR_MCP_URL`) |
| Pi | installed Mimir extension (core 4 tools + `@g:` and `@path`) |
| Gemini | owned `mimir_workbench` stdio-proxy setting |
| Antigravity | owned stdio-proxy entry in `~/.gemini/config/mcp_config.json` |

A conflicting unrelated entry with the same name is an error. Resume uses the
exact recorded session and launch policy, never an implicit “latest” session,
and refreshes Mimir's own Codex/Claude MCP flags if external setup changed.

## External setup

`Settings > Agents` (**Use outside Mimir**) provides explicit opt-in setup
for terminals and agents started outside Mimir without silent edits to global
configuration:

- **CLI on `PATH`:** installs or removes a symlink (`~/.local/bin/mimir`,
  `/opt/homebrew/bin/mimir`, or `/usr/local/bin/mimir`) pointing to
  `~/.mimir/bin/mimir`. On Unix, `~/.mimir/bin/mimir` is a POSIX `sh` wrapper
  that resolves `node` across standard macOS paths and executes
  `~/.mimir/bin/mimir.mjs`, so GUI MCP hosts with a minimal `PATH` still work.
- **External MCP clients:** registers or removes one shared `mimir_workbench`
  stdio entry (`~/.mimir/bin/mimir mcp-proxy`) via `codex mcp add`/`remove`,
  `claude mcp add`/`remove --scope user`, `~/.gemini/settings.json`, or
  `~/.gemini/config/mcp_config.json`. Conflicting unrelated entries are never
  overwritten or removed. Outside Mimir, `mimir mcp-proxy` falls back to
  `http://127.0.0.1:17532/mcp?cwd=<process.cwd()>` (ignoring unset or
  unexpanded `$MIMIR_MCP_URL` values). Meeting hooks set
  `MIMIR_MCP_DISABLED=1` so CLI/proxy calls fail closed.
- **Other MCP clients:** Settings shows copyable stdio JSON and the loopback
  HTTP URL (`http://127.0.0.1:17532/mcp`). `mimir doctor --verbose` and
  `mimir doctor --json` also report `PATH` and external client status.

Native ownership for external setup is `external_integrations.rs`; Settings UI
is `ExternalIntegrationsSettings.vue`.

The Pi extension adds `/clear` as an alias for `/new`. It calls Pi's
`ctx.newSession()` without options, so Pi owns cancellation, active-response
abort, and session replacement. The old Pi session remains available; this
command does not delete files or clear Mimir Activity history.

Antigravity inherits the Activity URL through its proxy process environment.
Its separate configuration preserves unrelated entries and refuses a conflicting
or disabled `mimir_workbench` entry. Mimir initializes an absent or blank
configuration file (empty, or only spaces, tabs, and line endings). Invalid
non-blank configuration blocks launch and stays unchanged.
[Scratchpad](scratchpad.md) owns project path binding and file completion.
Existing launcher files are not expanded when the catalog changes; the detected catalog remains
available for adding presets.

Antigravity resumes through `--conversation <id>` using exact session capture.
Because `agy` does not accept a caller-selected ID for a new session, Mimir
passes a per-session `--settings` override (never saved to disk) that wraps
`statusLine` with `mimir internal agy-statusline`. That helper records each
active UUID `conversation_id` to Mimir's run-scoped session binding file and
forwards `stdin`/`stdout` to any active user `statusLine` command (preserved in
`MIMIR_AGY_STATUS_LINE`); without a custom user status line, it sets
`stack_with_default: true` and prints nothing so AGY's built-in status line
stays unchanged. Resume refreshes the `statusLine` entry in `--settings` while
retaining other recorded flags, and tracks mid-session switches (`/new`,
`/clear`, `/resume`, `/fork`). Sessions closed before a conversation starts,
headless `--print` routines (which have no TUI status line), or runs where
`/statusline off` disabled the hook keep their transcript without guessing a
conversation to resume. CLI flags are defined by `agy --help`; see the
[Antigravity CLI guide](https://antigravity.google/docs/cli-using).

## Inclusion budget

Each expansion has 72,000 Unicode characters, including headings and notices.
One prompt's Graph selections share a budget. Startup Graph references and
local imports share another. Each read-result expansion and each native
Graph context request has its own budget. Nested files use the parent
expansion's budget. Direct reads and original instruction text do not count.
Include full entries when possible. On overflow, keep short items intact,
share the remainder proportionally among larger items, prefer paragraph
boundaries and mark omissions. There is no separate per-item text limit.

## Pi Graph references

The Pi extension accepts `@g:`, `@g:<query>`, and `@g: <multiword query>` in the
prompt editor. Completion and submission use one mention grammar. A query
ends at a line break, another mention, or Markdown punctuation; select a
record before continuing prose. Literal code, escaped text, and existing
links do not start Graph completion.

Search uses `graph_find` across mounted scopes; an empty query lists recent
entries. Native summaries supply source path, scope, and revision. Incompatible
results produce a visible diagnostic rather than an empty list. The menu
shows title, kind, scope and optional description, with searching, no-match and unavailable
states. Enter and Tab select a record without sending the prompt. **Use as
text** inserts a literal code span without attaching Graph data; Escape closes
the menu. An unresolved query remains editable instead of producing repeated
submission errors.

`bin/pi-mimir-graph-editor.mjs` extends Pi's `CustomEditor` through public APIs.
Its `SelectList` keeps old rows visible until current search results replace
them. The menu reserves the configured suggestion count (five by default)
plus one scroll-indicator row, including loading, empty, and error states.
Blank padding is not selectable. Updates preserve the highlighted source when
it remains in the results. Pending searches reject keyboard and mouse
acceptance; cancelled requests cannot replace current results.

Only an explicit selection enters Pi's native completion path. Pi applies the
range replacement, cursor update, and undo step; file/command completion stays
native. Input received during that short completion step follows the inserted
reference. Selection inserts a standard `mimir://graph/` Markdown link. No Pi
installation or global keybinding is modified. Pi has one custom-editor slot;
competing editor-replacement extensions cannot share it with this adapter.

On submission, Graph links outside literal code receive fresh Markdown
from `graph_context`, one node per distinct link. Steering and queued follow-ups
keep the snapshot in their own prompt. Source identity and revisions stay in
branch-local session entries, outside model text. Neighbors are not expanded.
Native redaction applies. See [Inclusion budget](#inclusion-budget).

A prompt accepts at most eight references.
An unavailable selected record, source mismatch, or failed context request
blocks submission and restores the text draft if the editor is empty. A newer
draft is never replaced; the failed prompt remains in Pi's input history.
Completed selections retain scope and source identity in Pi's branch-local
session entries; a workspace switch must not substitute a different legacy
record with the same id.
Resubmitting an expanded prompt replaces its generated attachment rather than
adding another copy. This does not restrict ordinary agent Graph access.

`bin/pi-mimir-graph.mjs` owns search, reference parsing, and injection. The
installer publishes it and the editor adapter beside
`~/.mimir/pi/mimir-tools.ts` before publishing the extension entry.

### Instruction-file context

Pi registers `mimir_graph_get` at session start from the native `graph_get`
schema. The agent can pass the id from a `mimir://graph/<id>` link directly;
no search or manual tool discovery is required.

The **Project context** and **Organisational context** sections in a Pi-loaded
`AGENTS.md` select references for automatic loading. **Organizational context**
and the older **Always-on Graph context** heading are also accepted. Headings
are case-insensitive and can use any ATX level. Each section includes nested
headings and ends at the next heading of the same or higher level. Keep
conditional references outside these sections. For example:

```markdown
## Project context
- [Our project](mimir://graph/project-id)

## Organisational context
- [Our company](mimir://graph/company-id)

## Task references
- For design work, read [Design context](mimir://graph/design-id).
```

Before each agent run, Pi refreshes up to eight unique references from these
sections through `graph_context` with `maxNodes: 1`. An explicit prompt
selection takes precedence over the same automatic entry. Literal code and comments
are excluded. `AGENT.md` and `SKILL.md` do not opt into this automatic policy.
Conditional links remain available for direct reads by the agent.

Automatic loading excludes `record` entries, entries with `sensitive: true`,
and any redacted context. Full sensitive content requires an explicit
`graph_get` call. Missing, deleted, unmounted, or failed targets are skipped
without preventing the run; other available references still load. The
ordinary prompt-link submission policy above remains separate.

## Pi local-file imports

The Mimir Pi extension expands explicit `@path` references in Pi-loaded
instruction files before each agent run. It also appends imports to successful
text `read` results, including reads called through codemode. It does not
replace Pi's tools or expand ordinary Markdown links or shell output.

Use normal text, not inline code or a fenced block. For example, put these
lines directly in `AGENTS.md`:

```markdown
@README.md
@docs/_MAP.md
```

Paths resolve relative to the file that contains the reference, not the
working directory. Inline references also work. Escape spaces with a backslash,
for example `@docs/My\ File.md`; quoted paths do not import. Code spans,
fenced and indented code, HTML comments, emails, and Graph mentions are excluded.

Each expansion permits 32 distinct path attempts and four import levels
within the [inclusion budget](#inclusion-budget).
Canonical paths prevent duplicate and cyclic imports. Truncated content and
skipped imports carry notices; the agent can read omitted content explicitly.
Only the included portion of an imported file can select further imports.
If an import would hide its own reference, omit it and redistribute its share.
Missing, binary, invalid UTF-8, and non-regular files do not stop the run.

Automatic imports stay inside Pi's working directory, with symbolic links
resolved before the boundary check. External paths require an explicit read.
A replacement `read` tool disables automatic local imports, including startup
imports, so an SSH, sandbox, or access-control extension does not cause host
files to load through this feature. This is not an operating-system sandbox.

For tool results, only reads starting at line 1 expand imports. Later pages
lack the opening Markdown state needed to distinguish references from code
examples. Expansion uses the returned text, not a second read of the source,
so earlier result filters remain effective. Original read text stays unchanged.
Imports are separate excerpts with source paths, never replacement file bytes.

Pi still owns instruction-file discovery and reload. `--no-context-files`
disables startup imports. Imported file contents refresh on each run; changes
to the references in an already-loaded instruction file need `/reload`.
Import sets and budgets are local to each expansion; there is no session-wide
cache that could survive a file edit, compaction, or branch switch.

`bin/pi-mimir-files.mjs` owns parsing, bounded reads, and injection. It shares
the literal-text mask with the Graph reference parser and the allocator in
`bin/pi-mimir-includes.mjs` with Graph injection. The native installer
publishes these modules before `~/.mimir/pi/mimir-tools.ts`; no global Pi package
or user configuration is changed.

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

The native renderer fills `{{project_name}}` with the linked Project title,
or the folder name when no title is available. `{{project_context}}` becomes
the configured Project link, or empty text. Title lookup is restricted to the
workspace's configured Graph scope. Rendering reads link metadata only;
it does not load Graph bodies. `{{organisation_context}}` becomes a link to the
Company selected by [Graph identity](business-graph.md#you-and-organisation),
or empty text if none is available. The default places it under
**Organisational context**, so Pi applies the existing automatic-reference
rules, including sensitive-content exclusions. Existing project files and
custom templates stay unchanged. Exact previous defaults gain the organisation
token, the skill/Graph guide, and the rule to use file tools for Scratchpad
drafts. A user edit prevents this automatic update. The Editor offers known
old Scratchpad and Propose clauses as a reviewed update; it preserves custom
rules and line endings.

The Editor's AGENTS.md header action uses the current Settings template and
the document's workspace. Empty documents offer **Insert default**; others
offer **Reset to default**. The action replaces the complete working text as
one isolated undo step, keeps line endings, and follows normal autosave.
It never writes the file directly. A failed lookup or a changed document,
path, template, or selected tab leaves the current text intact. Reviews and
read-only views do not offer the action. Editing and undo use the ordinary
[Editor document model](editor-system.md#document-model).

`agent_instructions.rs` publishes complete contents without replacing an
existing entry, including symbolic links. Write failures leave the workspace
open and appear with other startup diagnostics. Generated files follow normal
Project Git rules. Mimir does not create, migrate, or remove `CLAUDE.md` in
user projects. Claude must support `AGENTS.md` directly; its own instruction
selection rules still apply.

The Settings control is `AgentInstructionsSettings.vue` under Agents;
`useWorkspaceBootstrap.js` calls the native command through
`services/agentInstructions.js` after workspace opening succeeds.

## Skills and packages

Mimir installs four packaged skills into the Private scope from `skills/`:
`mimir` (overview), `mimir-config`, `mimir-graph`, and `mimir-meetings`. A test
keeps the overview's tool list equal to the public tool allowlist.

Pi's native `/skill:name` completion remains in use. Tab accepts a suggestion
and leaves the prompt editable; Enter can submit a completed command. Mimir
does not add a separate skill picker or change skill contents.

`mimir run <name>` resolves `agents/<name>/AGENT.md` through the same Activity
path. Routines can reference agent package names directly.

Resolution order, skill projection, and package format are in
[agent-interface.md](agent-interface.md). Native ownership is `launchers.rs`,
`agent_packages.rs`, and `mimir_cli.rs`. Renderer ownership is the launcher
service/store and Activity runtime.
