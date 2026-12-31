# Business graph

The Graph stores projects, companies, people, tasks, meetings, and reusable
knowledge as Markdown. The Rust `GraphStore` is a rebuildable read model with
indexes, backlinks, revision checks, diagnostics, and filesystem watchers.

## Storage and scope

- Private: `~/.mimir/private/graph/`.
- Workspace: `<workspace>/graph/`, used only when graph data must travel with
  that folder. Native code calls this scope `project` for file compatibility.
- Team: `~/.mimir/team-graph/`, the normal shared scope.
- A scope is a storage location. A semantic Project is a graph node.
- Graph writes are revision-aware atomic replacements. Delete uses system
  Trash; malformed Markdown stays untouched and becomes a diagnostic.

The managed Team repository has one fixed layout:

```text
~/.mimir/team-graph/
├── .git/
├── mimir-team.toml
├── graph/
├── resources/
├── skills/       # optional
└── agents/       # optional
```

Setup accepts a GitHub repository URL. A non-empty repository must already have
this layout and a GitHub `origin`; an empty one is initialized by Mimir. Setup
installs atomically after a successful first sync. Repository creation,
visibility, and collaborators remain on GitHub. There is no folder mode; old
Team-folder settings are ignored.

## Workspaces, projects, and files

`<workspace>/.mimir/workspace.toml` stores a stable workspace id, an optional
Project id, and the default `team` or `workspace` graph scope. One Project can
resolve to several local workspaces; absolute local paths never enter Team.

- Projects in the Team graph form the shared catalog. A Project can have zero
  or more GitHub repository URLs in the optional `repositories` list in its
  Markdown header. Private Projects use the same format in Private storage.
  A link shares the repository name with readers of the record. GitHub owns
  access to the files. **New project** in Graph creates the record. The same
  action in the Sidebar also creates and opens a local folder.
- Opening a Project from Projects or Home activates Home and the most recently
  used available linked folder. Switching to a Project from either switcher
  activates that folder and restores its last open tab, falling back to Home
  when none can be restored. Without a linked folder, Private and Team stay
  mounted, the native file index closes, and workspace-scoped launches require a
  folder. The selected folderless Project survives restart.
- A folder can be attached or created from Home. On ordinary folder open,
  a resolvable descriptor identifies the Project. A unique GitHub origin match
  can establish a missing link. Conflicts require a choice. Explicit attachment
  rejects a folder that belongs to a different Project.
- **Get files** in Home and the Sidebar switcher shares one operation in
  `useWorkspaceBootstrap.js`. The switcher uses catalog links for Team and
  Private Projects without a known folder. It does not scan for checkouts
  when the menu opens. The operation checks the workspace registry for a
  matching checkout before offering a clone.
  A clone requires a new directory. Check the Project source and repository
  link before cloning and again with the origin before attachment. A later
  project switch wins; a completed clone stays on disk without taking focus.
  **Share folder** creates a private GitHub repository only after confirmation.
  [Project Git](files.md#managed-project-git) owns upload and sync behavior.
- Project deliverables resolve relative to a linked workspace and reject `..`.
- Team `files` entries resolve only inside the Team checkout. They never fall
  back to a same-named Project file.
- Shared files live under `resources/` and are normally linked from a Team
  `resource` node through structured `files` entries.
- Details on a Team Resource entry can attach an unlinked file. Files above
  100 MB are rejected before import.

## Managed synchronization and history

- Mimir includes Git and its GitHub sign-in helper. Sign in once in Settings →
  Connections. Mimir can also use an existing GitHub CLI login. During
  sign-in, the workbench shows the temporary device code and opens GitHub.
  Copying is optional. The code is held in memory until the attempt ends.
- Managed sync uses libgit2. For a GitHub SSH URL, a signed-in account uses
  HTTPS. Otherwise Mimir uses the SSH agent and known hosts. The checkout
  keeps its original remote URL.
- Sync runs at startup, on focus and network recovery, and every five active
  minutes. A local batch closes after five quiet minutes, thirty continuous
  minutes, or application close.
- Offline edits amend one unpublished commit. Published history is never
  squashed or force-pushed; bounded local recovery refs protect rewrites.
- Different-file changes merge. For a same-file conflict, the later recorded
  complete file wins and the losing version remains in History. Project Home
  is the exception: its canvas merges separately from the rest of the Project.
  When both canvases changed, the later canvas timestamp wins, with commit
  time as fallback. Both parent versions remain in History.
- Unpublished work is branch-bound, mutating operations are serialized per
  repository, and a manual ahead commit joins the next push.
- Team stays mounted while offline. Only actionable failures appear in UI.
- **Change repository** first publishes pending work to the old repository,
  then moves the complete history to a pasted empty repository URL.

## Data model

Accepted kinds (`ENTITY_KINDS`): `issue`, `person`, `company`, `project`,
`note`, `journal`, `decision`, `record`, `meeting`, `resource`, `timesheet`,
`study`, `evidence`, `dataset`, `analysis`, `model`, `endpoint`, `publication`,
`submission`, `research-question`, `method`, `client-request`. Writes with any
other kind are rejected. Existing files with unknown kinds remain readable and
produce a diagnostic. Unknown metadata fields are preserved.

- `description` is optional and identifies the entry. Legacy `summary` is
  read as a description. Structured saves write `description`; opening the
  Graph never rewrites existing files.
- Client is a Company role, not a separate kind.
- Tasks are `issue` nodes. Project and assignee use `part_of` and `assigned_to`.
- Backlinks provide inverse relations; write only the forward edge.
- `record` and `sensitive: true` content is redacted from automatic context,
  but remains directly readable. Agent-facing Markdown and structured context
  omit `secret`, `token`, `apiKey` and objects marked `sensitive: true` within
  nested properties. Explicit `graph_get` JSON retains the original properties for edits.
- A filed Scribe meeting stores its summary and stable Scribe id. The transcript
  remains in Scribe.

## Time sheets

A `timesheet` stores one person's project work across any dates.
Use `part_of` for the Project and `assigned_to` for the Person (both optional).

The Markdown header stores `entries` as a YAML list. Each row requires:
- `id`: permanent, unique within the sheet. Alphanumeric first char, then
  letters/digits/underscores/hyphens. Max 128 chars.
- `date`: valid `YYYY-MM-DD`.
- `minutes`: whole number, 1--1440.
- `description`: non-empty string.
- `invoice` (optional): absent = Open; non-empty string = Invoiced. Boolean
  and empty values are invalid. The reference records inclusion on an invoice,
  not payment. Invoiced rows remain editable.

Max 10,000 rows per sheet. Unknown fields stay intact; old `period` does not
restrict dates. Totals are calculated at read time and never written into the
header. Structured saves reject invalid data; malformed source stays intact and
produces diagnostics. Sync resolves conflicts at complete-file level.
Native validation and agent writes share tests with renderer validation.

CSV export uses the current draft and freezes its data before the file dialog
opens. Authored text cannot become a spreadsheet formula. Invalid sheets cannot
export; **Save As** exports an invalid draft as a recovery copy. Hidden rows
never receive selection actions. Tracker import and invoice generation are out
of scope. Fixture preview: `harness/timesheet.html`.

## Inline links and backlinks

Links use Markdown with a Mimir target:
`[Jon Minton](mimir://graph/jon-minton)`. Mimir generates the target ID; users
select titles. The stored label remains fallback text. No alias system is used.
`@` lookup and **Link** work in working notes and the [Home canvas](#project-home).
The Editor enables `@` lookup, target resolution, and link opening in Graph
source and instruction files named `AGENTS.md`, `AGENT.md`, or `SKILL.md`
(case-insensitive, at any path). Lookup ignores case and accents, prefers title
and word prefixes, and searches every entry in the selected scopes. Code,
existing links, escaped text, email addresses, and IME composition do not
start the menu. Other Markdown files do not enable Graph completion or
reference checks. Instruction files remain ordinary text documents; their
links never create Graph backlinks or derived `references` connections.

Completion keeps focus in the text editor. Arrow keys select a result; Return
inserts it; Escape closes the menu. Markdown list and quote continuation must
yield to an active completion menu, including in Source and instruction files.

Rust derives `references` connections from the saved body and Project canvas.
Repeated links keep separate locations but produce one connection. Removing the
last link removes that connection. Explicit relations (e.g. Assigned to) remain
independent. Derived references never enter YAML `links` or editable relation
drafts. Code, images, and HTML comments do not create body references. Native
and editor parsers share one syntax fixture; change both together.

Title changes and scope moves preserve the generated filename and ID.
New IDs use the initial title slug (kind if empty), then four random lowercase
letters or digits. Generation retries mounted IDs and outstanding references.
There is no global reservation across offline copies. Existing and explicitly
supplied IDs remain unchanged. Deleting an entry preserves referring text and marks links
**Unavailable**. Restoring the same ID resolves them again. Hidden or unmounted
targets also show Unavailable. Restore rejects an unmounted source before
writing. Diagnostics report unresolved body targets. Renaming source files outside Mimir changes
their IDs.

GraphStore owns title and reference indexes in memory. Lookup and target
resolution read indexes without reading files. A saved body or canvas reparses
only that entry; a title edit reuses its parsed references. Watcher events
reconcile only affected `graph/*.md` files, with the same duplicate-ID
precedence as startup. The background worker checks file metadata every six
hours to catch missed events. Startup and manual Refresh perform full
reconciliation. Scans run outside the store lock; a mutation gate serializes
writes and scope changes. Unchanged events do not change the graph revision or
reload the UI. There is no separate database or persistent index.

## Product surface

Home, Work, Projects, Graph, and Changes share the top navigation.
[Scribe](meetings.md) owns meeting preparation and filing. Entry details open
in Editor tabs. **Details** and **Source** share one save queue. Changing views
waits for pending writes; a conflict keeps the draft and view intact. Details
saves after a short pause; Source follows the Editor auto-save setting. Native
source writes check the mounted path and revision. Malformed Graph YAML stays
editable in Source; Details becomes available when it parses. An external body
replacement starts a fresh undo history. Deleted or unmounted entries keep
unsaved drafts without recreating the source; **Save As** exports the draft as
a separate copy and never writes the original source.

- Reopening an entry or its source selects the same tab and keeps its view and
  draft, without a source read or a wait for its pending save.
- Refresh updates clean open Graph documents and keeps dirty drafts with their
  original revision. Session restore keeps the saved baseline and the draft;
  remount checks source identity before writing.
- Opening a listed entry uses its mounted scope to locate the source; Rust
  validates source and id, and a stale path falls back to native lookup.
  References, neighbors, Git History availability, and Team file discovery
  load lazily and do not block the document.
- Details keeps the last Source editor state without updating the hidden
  document. Pending reviews activate after the Source buffer catches up.
- Field auto-size batches height reads before height writes and skips hidden
  rail content.
- Incoming explicit relations show under **Related**; body links show only
  under **Links** and **Backlinks**. Raw ids and revisions stay out of normal UI.
- Escape closes Details through the normal tab close check; open menus and
  link suggestions consume Escape first.

Entry-open requests pass from `BusinessGraphApp` through `AppActivity` to the
Workbench’s mounted Editor. Workspace startup owns Graph mounting and event
listening, even when its Main app is closed.

### Issue creation

New issues use a compact dialog with title, Markdown description, project,
status, owner, priority, and due date. The initial Project comes from the
selected Project column, then the Work Project filter, then the workspace link.
A related issue starts with its source entry’s Project. The submitted selection
is the sole new Project assignment; creation never adds the old default as a
second assignment. **Save to** storage is separate from Project membership.
Repeated creation keeps Project, owner, status, priority, and storage but
clears title, description, tags, and due date. Project search uses the complete
Project catalog, not the first entry page. Cmd/Ctrl+Enter creates the issue
before an editor or menu can consume the shortcut. Outside clicks do not close
a draft; Escape and close ask before discarding text. A pending save blocks
close and repeated submission; a failed save keeps the draft. Other kinds use
the general creation form. Fixtures: `harness/issue-create.html`,
`harness/shell.html?section=work&workbench`.

### Project home

Home opens in Main for the selected Project, with the current workspace’s linked Project as its default. It uses the
optional `home.canvas` property in the Project’s Markdown file -- a Markdown
string separate from the stable Project body. No separate entry kind or file.
The body is never copied into the canvas. Home never opens or selects an Editor
document.

Canvas edits autosave after 600 ms. Failed and conflicting drafts stay in Home
and in the session snapshot, including on Quit; recovery never depends on an
Editor tab. A canvas conflict shows the saved text and keeps the local draft
until the user chooses a version. Home writes only its
field against a fresh source path and revision. It retries independent context
changes. Details and Source can rebase a context-only draft over a canvas-only
disk change. Team sync merges canvas separately from other Project fields; when
both canvases changed, the later canvas timestamp wins (commit time as
fallback), and both parent versions remain in History.

`home.updatedAt` and `home.updatedBy` are set only when canvas text changes.
Missing metadata produces no invented date or author. Search, agent context,
and Graph references include canvas text. Canvas backlinks open that Project's
Home in Main.

**Needs attention** shows up to five open tasks that are waiting, in review,
overdue, or due today. Closed and snoozed tasks are excluded. The query reads
all pages of explicitly assigned Project tasks; Graph and Work filters do not
restrict it. A failure shows **Retry**, not an empty result. Fixture:
`harness/project-home.html`.

### Projects

Projects has Board and List views over the complete Project catalog in the
selected scopes. Projects without tasks or local workspace links remain visible.
Work and Graph filters never restrict this catalog. Both views filter by
category, type, status, and client. Search includes those labels, Project
title, description, and tags. Client links use `for_company` and resolve against
the complete company catalog, not the first entry page.

The three optional Project fields are independent. Changing a category retains
the same Project, history, and links. No field restricts the choices for another.
The renderer and agent schemas share `src/shared/graphProjectFields.json`.

- `projectCategory`: `engagement` for current or prospective client work,
  `initiative` for self-directed work. A client link does not set the category.
- `projectType`: the kind of work, not a workflow. Grant includes application
  and delivery work.
- `projectStatus`: the current stage, independent of task progress. Missing
  means **None**.

| Status | Meaning |
|---|---|
| `candidate` | Possible work worth considering. |
| `in-conversation` | Exploring possibilities, including requests and proposals. |
| `contracting` | Working towards a formal agreement. |
| `active` | Current work, including engagements with no open tasks. |
| `on-hold` | Whole project suspended, with an intention to resume. |
| `done` | Work ended, without a judgement of success. |
| `cancelled` | Work will not proceed. |

Board columns follow this order, with None first. Rows sort by title. Pointer
drag changes status only; it does not rank Projects. The status control provides
keyboard access in both views. Done and Cancelled stay hidden until **Show
closed** is enabled. Choosing either status filter enables it; disabling it
clears a closed status filter. View and filters persist independently of Work.

Status edits bind the displayed revision and source path. Clearing status removes
both `projectStatus` and the legacy `status` field. No task edit changes a Project
status, and no Project status edit changes its tasks. Creation defaults to None;
creation from a Board column uses that column's status.

Unknown field values stay visible but are not selectable. They share the
empty group (None, No category, or No type). Only an explicit change to that
field replaces or clears the stored value. There are no value aliases.
`projectStatus` takes precedence over `status` in native summaries and
renderer views. Fixture: `harness/projects.html`.

### Graph table and Work

Graph has one table: Title, Kind, Project, Created, Updated. Default sort is
Updated descending. Kind and Project columns have filter buttons. Kind lists
kinds in the selected scopes independently of other filters and paging. Project
filter includes text search and **No project**.

Search uses **Best match** relevance: exact title matches, then titles
containing all terms, then content matches. Native queries apply scope,
project, and kind filters, then sorting, before pagination. **Show more**
loads the next page: 500 entries for browsing (`MAX_QUERY_LIMIT`) and 100 for
search (`MAX_SEARCH_LIMIT`). A changed order or filter rejects late pages.
Background refresh keeps the loaded entry count, the selected entry, and the
first visible row; it never opens or replaces a document. Selections within a
column match any value; filters across columns must all match. Browse order and
column filters persist; search order lasts for the current query. Missing or
invalid dates and unassigned projects sort last in both directions. Fixture:
`harness/graph.html` (`?pane=380&offset=260` for a narrow clipped pane).

Project filtering includes the Project entry and entries with explicit
`part_of` assignments. A resolved legacy project id is also accepted. Body
mentions, backlinks, and other relation types do not assign a project.
**No project** includes entries with no assignment or no resolved project in
the selected scopes. Multiple memberships use the first project by name for
sorting and match any selected project.

Work hides Done and Cancelled issues by default. **Display → Show done and
cancelled issues** shows them in Board and List. Both status columns stay
available as drop targets and in **Display → Columns**, even when their issues
are hidden. Missing status uses Backlog.
Work treats missing project assignments, old labels, and references without a
matching loaded Project as No project. A named Project filter also matches
explicit secondary assignments. Board drag into No project clears project
assignment; drag within a column changes rank only and preserves stored
references. Board and List share one row grammar (`business-graph/workRow.js`).
Board column visibility follows task filters but ignores search, so typing does
not move columns. Undo of a UI close or bulk status change restores the prior
status and rank only at the saved revision; it never overwrites later edits.

### You and organisation

Identity assigns roles to existing Person and Company records. It adds no
Graph kinds, accounts, permissions, or separate directory. A Person remains
visible to everyone who can read its Graph scope.

- `businessGraphSelfPersonId` selects **You** in local settings. Each user can
  select a different Person from the same shared Graph. It drives Work's
  `you` filter and [Scribe defaults](meetings.md#summary-prompts-and-context).
- One optional organisation is a Company id in the Team root's
  `mimir-team.toml` (`organisation`). Without a connected Team,
  `businessGraphOrganisationId` is a local selection. A connected Team owns
  the selection, including None; the local value is not a fallback.
- A colleague is a Person with `works_at` pointing to that Company and status
  other than `former`. **You**, colleagues, then other people appear in
  participant and owner controls. A current former owner remains selectable.
- Setup and Settings > Identity share one form. Setup can be
  skipped. Choose existing entries or create them in Team, otherwise Private.
  Saving a Person with an organisation adds the stated `works_at` relation.
  Person Details also exposes Works at.
- Old `teamMember` values remain on disk but no longer determine membership.
  Settings lists unmatched old members for review; no employer is inferred.
  Each confirmed link uses the current source path and revision.

Team setting writes use the managed repository lock and a manifest revision
check. They preserve unrelated manifest values and use normal Git sync.
Missing records display as unavailable and can be cleared. Identity reads all
mounted people independently of current filters and pagination. Private and
Team can mount before a workspace exists. Multiple organisations and global
search ranking are deferred.

Native ownership: `graph_identity.rs`; renderer state: `stores/identity.js`.
Agent template behavior belongs to [project instructions](agent-setup.md#project-instructions).

Entry Details offers **Work with agent** in More actions. It saves the entry,
then prepares bounded context for an agent Activity.

Public Graph commands are defined only in [agent-interface.md](agent-interface.md).
Native ownership is under `src-tauri/src/business_graph/`; renderer ownership
is the Graph service, store, and components under
`src/mimir/apps/business-graph/`.
