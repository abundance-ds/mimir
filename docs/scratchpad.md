# Scratchpad

One local drafting document belongs to each workspace folder. Agents in that
workspace share it. Other folders, clones, and worktrees do not. A Graph Project
link does not change ownership. Today remains a separate daily planning tool.

## Storage and authority

- `<workspace>/.mimir/scratchpad.md` is a normal Markdown file, without a
  generated header. `<workspace>/.mimir/scratchpad-history.json` holds the last
  100 settled states. Both move with the folder.
- `scratchpad.rs` owns native path validation, saved text, history, and external
  change detection. No global Scratchpad, root alias, or workspace-ID registry
  participates in normal operation. The home folder is not a Scratchpad project.
- The `.mimir` directory and Scratchpad files must not be symbolic links.
  Existing unrelated root-level `scratchpad.md` files remain ordinary documents.
- Local Git exclusions cover the document, history, quarantine files, and Mimir's
  atomic write temporaries. Resolve `info/exclude` through Git, including worktrees.
  Never ignore all of `.mimir`, edit `.gitignore`, or silently untrack a file.
  Tracked Scratchpad files block managed writes. Exclusion is not access control.
- Native completion uses narrow `.ignore` exceptions for `.mimir/scratchpad.md`.
  Preserve user rules; a tracked `.ignore` can show this project change. Refuse
  symbolic-link ignore files. The history stays excluded from completion.
- Preparation runs on workspace activation and project launcher resolution.
  Failures leave the workspace and agent usable, report an error, and never
  select another Scratchpad as a fallback.

## Editor behavior

The ordinary Editor file store owns live buffers, document IDs, save queues,
Undo, and session recovery. Scratchpad adds history and always-on autosave.
Its store holds saved snapshots per canonical path, not another live draft.
The workspace-path cache contains native resolution results only.

- Tools and Go to open the selected project's Scratchpad. With no project,
  opening Scratchpad asks for a project. There is no Home fallback.
- Project switching uses ordinary hidden tabs and remembered Editor selection.
  It does not force Scratchpad open or carry another project's document along.
  Standalone Editor tabs include project names.
- Same-project external writes reveal the tab without taking keyboard focus.
  Focused documents, reviews, and history inspection retain their view and get
  an update notice. One-pane windows retain the terminal. Other-project updates
  never reveal a tab or change the workspace.
- Closing hides the tab. A later same-project external write can reopen it.
  Opening again retains its reading position.
- Clear and Restore add a new state. History inspection is read-only. Selection,
  pending notices, busy state, and conflicts belong to their document.
- Save As exports a copy without moving the Scratchpad or changing its identity.
  A save to the same path uses the checked Scratchpad writer.

Every read, save, accepted review, and closed-document comment write names its
path. It must not read the selected workspace after an asynchronous operation
starts. Native events carry the document path and distinguish external writes
from Editor saves. Late results update only their original document.

The renderer saves against its last saved text. A conflict retains its dirty
buffer. Both explicit conflict choices preserve both texts in history. A failed
file write must not advance the saved baseline, even if a recovery entry reached
the history file. Dirty session entries retain `scratchpadBase`, the text the
draft last read or saved. Restart reads the current disk text but must not replace
that comparison baseline. A recovered draft without a valid baseline requires
an explicit conflict choice before saving. Clean and discarded entries retain
no baseline copy. Canonical path resolution must also preserve the selected tab.
Missing files are not Clear and polling never recreates them.

One native service polls registered documents every 500 ms, including inactive
projects with agents. It does not depend on the selected-workspace Files watcher.
Several external writes within an interval can merge. While Mimir is closed,
only the final text is captured on reopening. File tools do not share Mimir's
write lock; this is not a concurrent collaboration protocol.

## Agent binding

Project launchers, including terminals and routines, receive
`MIMIR_SCRATCHPAD_PATH`. Native PTY spawn derives the final value from recorded
Activity ownership, not cwd, preset overrides, or the selected project. Global
Activities clear the variable. Resume refreshes the binding; an explicit
Activity move uses the destination only after successful launch.

Agents use normal file tools for drafts. Propose is used when an edit needs a
reviewed diff. The packaged skill and default instructions name the project
path and explain that it stays bound when the visible project changes.
Claude's run-local completion helper includes the bound file
and preserves a user suggestion command; it has no global fallback. Scratchpad
needs no extra-directory permission grant on new launches. Existing sessions
retain their recorded CLI permission policy on resume.

The caller path in `mimir_state` and explicit-target checks are defined in
[Agent interface](agent-interface.md#document-targets-and-comments). They prevent
accidental routing, not deliberate filesystem access.

## Migration

`scratchpad_migration.rs` owns the versioned, repeatable migration. Native setup
runs it before routines and automatic agent resume. Original shared text and
history remain untouched. `~/.mimir/recovery/` receives byte-preserving copies and
a readable Markdown document containing the latest text and history. A one-time
Workbench action opens that recovery document. Dismissal affects only the notice.
New project Scratchpads start empty; text is not copied into every workspace.

Remove only confirmed, untracked old links. Detached ordinary files, tracked
paths, and unrelated links remain unchanged. Keep a detached file's Git exclusion
so migration cannot expose draft text to managed sync. Remove only obsolete
Mimir-owned ignore rules. Unavailable folders remain pending and are checked when
reopened. The old link list is migration input, not a runtime repair registry.

Exact old Settings templates upgrade to the current default. Existing project
instructions remain user-owned. Workspace setup reports the known old clause;
the AGENTS.md Editor offers its replacement through the normal diff review.
Custom text and line endings are preserved.

## Verification

`bun run test:scratchpad` covers native storage and migration, renderer state,
real Editor integration, session recovery, agent routing, and completion helpers.
Native process tests use disposable project folders and real PTY file writes;
they do not execute an agent model or a native Editor window.

Release verification still requires the rebuilt native app with all supported
agents. Check two active projects during writes and saves, clean and dirty
restart recovery, conflict choices, ignored-file completion, resume, and explicit
Activity moves. Also check a repeated migration from disposable legacy data.
Automated checks do not prove native focus, application restart, or each installed
CLI's completion behavior.
