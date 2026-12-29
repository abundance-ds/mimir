# Editor

The Editor stays mounted while Activities change. `src/editor/App.vue` composes
the surface; composables own lifecycle, synchronization, proposals, commands,
and cleanup. `src/stores/files.js` owns open files and save state.

## Files and tabs

[Scratchpad](scratchpad.md) is a project-owned Editor document with saved-text history.

- Tab kinds: `text`, `graph`, `pdf`, `external`. Graph rules are in
  [business-graph.md](business-graph.md#product-surface). Only text enters
  CodeMirror; inspect files before opening.
- A single click opens a clean preview; editing or pinning makes it persistent.
- Text and Graph opens share a navigation generation (`navigationGuard.js`). A
  newer open, tab change, workspace change, or unmount cancels older requests.
- Project tabs are hidden, not closed, when the workspace changes. Dirty state
  and reviews remain attached to their stable file id.
- The active tab anchors an Editor selection. Shift-click selects a visible
  range; Cmd/Ctrl-click toggles membership. A context menu targets the group
  only if the clicked tab belongs to it. The close button targets one tab.
- Group close snapshots visible ids, not indexes. `useTabManagement.js` checks
  each target again after a prompt. Cancel, a failed save, or a project change
  stops the sequence. A close never moves a file to Trash.
- Closing the active tab selects the last viewed tab still visible in that
  project. `useTabManagement.js` keeps tab ids in memory only. Without a
  matching id, the normal position-based selection applies.
- On project return, check open, clean text tabs in that project, active tab first.
  Read one file at a time. Matching byte size and modification time skip the text read.
- Files outside retained projects and untitled drafts are global. The
  standalone Editor shows all tabs.
- External changes replace only clean buffers. Missing dirty files recover as
  drafts; missing clean files disappear. Graph drafts retain their source identity.
- `.html`/`.htm` tabs show **Render HTML**; see [Rendered HTML](#rendered-html).
- AGENTS.md tabs offer an undoable default replacement; [Project instructions](agent-setup.md#project-instructions) owns its template and behavior.
- At startup, the Editor opens the selected saved tab first. The user can type
  or change tabs while the other files load. Those tabs return in saved order.
  Persistence starts after the tab list is complete. Close and Quit wait for
  session recovery before saving.
- Save, rename, move, and Trash must settle pending Editor writes before paths
  or ownership change.
- Source-location requests place the cursor at the target and scroll it into view.
  Ordinary scroll requests retain the selection.
- SVG previews use the current buffer; source-location requests select Source.
- External SVG opening saves pending edits first.
- Preview refresh follows workspace changes and window focus; dirty SVG buffers win.
- Image view state is tab-local; binary tabs do not persist across restarts.
- Image reads stop at 64 MiB; the 100-million-pixel check runs after decoding.

### Rendered HTML

`useHtmlPreviews.js` owns rendered tabs separately from editable documents.
Render opens one adjacent tab per source file; another Render refreshes and
selects that tab. A rendered tab stays beside its source when the source moves
in the tab strip; it cannot move separately. Refresh uses the current HTML
buffer, including unsaved text, or reads disk if the source tab has closed.
It does not save the source.
Linked assets come from disk. Edits, saves, file events, and tab selection do
not reload a rendered page.

HTML source tabs also offer **Open in default browser** beside Render. This
action saves pending HTML edits before it opens the file. A failed save stops
the browser action. Rendered tabs keep Refresh in the Render position.

`HtmlPreview.vue` keeps each iframe mounted until its tab closes, including
while another workspace is selected. The view retains page state between tab
selections. Source renames and moves update its file reference without a reload.
If Refresh cannot read the source, it keeps the loaded page and shows the error.
Rendered tabs do not persist across application restarts. Agent reads of the
active rendered view report its loaded HTML as read-only; source edits require
the source tab or an explicit document target.

`html_preview.rs` serves buffer snapshots and local assets through a separate
`html-preview://` origin per load. The canonical workspace root bounds assets;
files outside a workspace use their parent folder. Traversal and symlink
escapes are rejected. HTML is limited to 16 MiB and each asset to 64 MiB.
Responses bypass caches. Closing a tab, refreshing, or destroying its native
window releases the old route.

The iframe permits scripts, forms, modals, and downloads, with an opaque
origin. It has no Mimir SDK, injected theme, parent DOM access, top-level
navigation, or popup permission. Storage and external requests follow browser
sandbox and CORS rules. This surface renders local HTML; it does not start a
development server or compile source frameworks.
Tab shortcuts use the native [panel routing](workbench-design.md#keyboard-scope)
on macOS because iframe key events do not reach the parent document.

## CodeMirror surface

Smart quotes default off.

`src/editor/codemirror/` owns formatting, live Markdown preview, comments, and
ghost completion. `editorHighlightStyle` in `core.js` covers every Markdown
scope; `markdownCodeBlocks.js` adds fenced-code highlighting. The file store is
the durable renderer state; CodeMirror is the active document projection.
Toolbar pointer actions preserve focus and selection.

Live Preview hides block quote `>` markers (and one following space/tab) on
lines without a cursor or selection. Nested quotes use one border per line.

Live Preview renders inline Markdown in table cells. Table links carry their
destination because a block widget cannot map cells through editor coordinates.
Authored HTML stays text. Empty header and body cells keep column positions,
including alignment; the syntax tree omits them, so preview maps nodes through
the complete row.

Column resizing transfers width between adjacent columns. Minimum 64 px where
space permits; pane fit takes priority. Widths live in CodeMirror document state,
not in Markdown or settings; changing column count or replacing a table clears
them. Other embedded Markdown editors keep their own controls.
`tableResize.js` owns pointer and keyboard controls; `livePreview.js` owns
width state and table rendering.

### Spelling and automatic text input

- Native WebKit spellcheck is disabled: its markers can open a native
  suggestion panel even when HTML autocorrect is off. Mimir draws its own
  underlines and correction menu.
- `spell_check` asks macOS `NSSpellChecker` for ranges only (preferred
  languages, UTF-16 offsets, asynchronous through AppKit). `spell_suggest`
  serves explicit menu suggestions. Cursor movement never requests suggestions.
  Both commands run on the main thread. Native strings must preserve all UTF-16
  code units, including leading BOMs; ranges come from the native string.
  Objective-C exceptions become command errors, including callback failures.
  Each check owns its native document tag until completion, failure, timeout,
  or cancellation; cleanup also catches native exceptions.
- `src/editor/codemirror/spelling.js` owns the shared extension for the main
  Editor, Scratchpad, Graph Markdown, Today, and Scribe Markdown.
  **Settings → Editor → Spell check** controls it. It checks visible prose in
  bounded chunks after a typing pause; excludes Markdown code, URLs, and hidden
  tags; waits for input composition; and drops results after an edit, document
  switch, settings change, or unmount. Source-code documents and read-only
  views are not checked. A correction is one undoable edit.
- `src/shared/textInputPolicy.js` disables native spellcheck, autocorrect,
  autocapitalization, browser autocomplete, and writing suggestions on all text
  controls, including library-created and later-added fields. Workbench and
  standalone Editor install it before mount; the local-app HTML bridge installs
  it in each app document.
- Native startup disables automatic spelling correction, text replacement, and
  dash substitution for Mimir only. Smart quotes stay a separate setting.
- `harness/spelling.html` uses a fixed provider; it cannot prove native
  spelling-service or popup behavior. Native check before release with Spell
  check enabled: underlines persist, cursor movement shows no popup, the menu
  corrects the selected word, Undo restores it, and settings changes reach
  every editor. Repeat after a tab switch, rapid typing, and mixed-language
  prose.

### Document model

A tab displays one open document. A document owns its id, current text, saved
text, and save queue. CodeMirror retains its undo history, selection, and scroll
position under that id. A rename or tab switch keeps the document. Replacing
a preview reuses only its tab position and creates a new document and id.

Each editor transaction sends the loaded document's id and text to FileStore
before the transaction returns. The store is the authority for reads, saves,
proposals, and session snapshots. Selection does not determine an edit's target.
An event from a closed document is ignored. No save or tab switch needs to copy
pending text from the active view.

`useContentSync` only reads stored text and publishes it through the document
bridge. Publication, statistics, session writes, and autosave can be delayed;
draft updates cannot. Autosave has one timer per document and pauses during
close confirmation.

For text documents, `savedContent` records the last successful save or disk
load. Undo back to that text clears the changed flag. Pending writes keep the
document changed until their result is known. A restored draft with no readable
saved version keeps an unknown baseline and remains changed.

Store-to-editor updates have an explicit origin. Reloads add no undo step;
accepted edits add a separate one. Updates project stored text exactly, bypassing
typing filters. CodeMirror uses logical newlines; CRLF is two characters on disk
but one editor position. Selection and change offsets refer to editor text, not
the stored string. Range edits and previews use CodeMirror change operations
before serialization. Emitted edits use the first detected line ending; mixed
endings stay on open and normalize to it on edit. Opening does not rewrite text. Diff views
compare logical lines. Single-file reviews serialize with the review's ending.

`patches/style-mod@4.1.3.patch` (both package exports) makes CodeMirror mounts
reuse unchanged stylesheet text instead of replacing the text node. Remove when the dependency
provides the same behavior.

## Verification

`App.documents.test.js` uses the real editor and file store with mocked disk
I/O. `merge.test.js` and `DiffView.test.js` cover diff content in both layouts.
Run these when document identity, draft updates, history, or save timing changes.
Also run affected store and composable tests, the production build, and
`bun run test:scratchpad`. Do not replace these tests with separate editor and
store mocks; the regression crossed their boundary.

Native verification: use disposable LF and CRLF files in the current macOS
build. Test preview opens, pin-and-edit, tab and project switches, Undo/Redo,
close prompts, autosave after Don't Save, draft recovery across restart.
Renderer tests do not prove macOS key routing, native dialogs, or restart.
This native check remains open in [issues.md](issues.md).

For rendered HTML, run `node scripts/check-html-preview.mjs` with `bun run dev`
running. `CHROME_PATH` and `PUPPETEER_MODULE` can select installed tools. This
uses the real header and preview components with a browser adapter for native
file loading. Run `cargo run --manifest-path src-tauri/Cargo.toml --example
html_preview_smoke` on macOS to check the real Tauri protocol, local assets,
scripts, and sandbox isolation in WKWebView. The native probe uses temporary
files and does not start Mimir's normal services. It does not cover the full
Workbench or native keyboard routing.

## Proposal and Git review

- Rust owns proposal lifecycle; the renderer owns presentation and dirty
  buffers. Accept or reject is complete only after `proposal_respond` succeeds.
- `useDocumentTools` captures proposal targets through the same lookup as state
  and comments. It checks the captured buffer or disk content before registration.
  Register the proposal before showing its review. Hidden documents retain their
  reviews; closed documents use the native pending set. Neither requires a tab
  or project switch. A display failure after registration does not fail the tool
  call. Source-open guards compare stable document IDs.
- `reviewSession.js` owns each review's immutable original and proposal, working
  comparison baseline, result, and decision history. Accept advances the working
  baseline; reject changes the result. Both are retained outside CodeMirror.
  `reviewView.js` projects this state and retains reading position when a view
  is replaced. Unified, Split, Original, Result, and file-tab changes preserve
  decisions and Undo/Redo during the session. Original always shows the initial
  snapshot; Result shows the current review result.
  [Comments](comments.md#discussions-in-a-review) owns clean diff text,
  separate discussion decisions, saved review records, and input drafts.
- A review transaction supplies CodeMirror's current text-chunk count with its
  text. Recording an edit must not rebuild the full diff. Text and pending
  decisions remain synchronous; only persistence can wait.
- `reviewHistory.js` stores reversible replacements of the baseline and result
  with comment decisions and text counts. Adjacent typing and deletion join
  within 500 ms; cursor moves, paste, view changes, and decisions end a group.
  Version 2 review records use this compact history. The loader converts version
  1 snapshot stacks without diffing each saved state; old text counts are
  calculated when restored. Live discussion replies remain outside this history.
- Pending-change buttons: 12 px icons, accessible names, keyboard activation.
  Split uses a 30 px center strip. Unified floats a compact pair with local text
  clearance. Green/red stay subtle until hover; keyboard focus stays visible.
- All CodeMirror review views follow `editorLineNumbers`. Reconfigure the open
  views in place so a display preference cannot reset decisions or selection.
  Number gutters use CodeMirror's document-wide digit spacer, not a fixed width
  or the visible line count. Split alone uses compact text insets.
- Bulk actions (Accept all / Reject all) affect only remaining changes. Earlier
  decisions stay intact.
- The final decision automatically applies and reports the result. There is
  no extra confirmation step. Cmd/Ctrl+Enter accepts the remaining changes.
  Batch completion requires decisions for all files. Undo/Redo remains available
  while reviewing; applied document text uses the normal document Undo history.
  A result equal to the original is rejected;
  a mixed result applies only the retained edits. Status retries cannot reapply
  text or undo a file already applied or reported.
- Single-file acceptance checks the draft against the review snapshot, then
  commits the result before reporting. Rejection keeps the current draft. Status
  replies never write document text.
  A failed report offers Retry; retry reports only unfinished proposal ids and
  never reapplies text. The result is read-only once decided; document edits
  made during the report remain intact. A completed report
  clears only the proposals it owns.
- Text actions require Source for Graph entries. Source-location requests and
  proposal-open actions save Details first; failures keep the draft. Review
  decisions cannot change an unseen rich draft.
- Pending proposals, decisions, and discussions survive restart. A source
  mismatch keeps the review open
  for recheck or explicit discard. If all changes have decisions but application
  fails, Discard review remains available until the result is committed. It
  preserves current document prose and completes the saved review record.
- Single-file review is bound to a stable file id, not a visible tab index.
- Git review uses a separate store and read-only virtual tab. It never accepts,
  rejects, or clears a proposal.
- Stage and unstage verify the loaded native snapshot. Stage is unavailable
  while the matching Editor buffer has unsaved text.
- Restoring file History writes a new working change; it does not rewrite Git
  history.

## Agent, AI, and comments

The Editor command bridge can inspect tabs, content, selection, and comments;
open or reveal a location; replace content; save; and present a proposal. The
public projection is defined in [agent-interface.md](agent-interface.md).

Cmd/Ctrl+K and ghost completion are described in [inline-ai.md](inline-ai.md).
Comments are pseudo-XML stored in Markdown and rendered as protected block
widgets; see [comments.md](comments.md). File classification and managed
Project Git are in [files.md](files.md).
