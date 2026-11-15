# Inline AI

Mimir has two Editor interactions: Cmd/Ctrl+K rewrite and `++` ghost completion.

## Inline rewrite

Cmd/Ctrl+K sends escaped context around the selection or cursor through the
Rust-authenticated provider bridge. The agent can answer, inspect approved
context, or call `suggest_edit`. An edit opens the normal full-document diff
(see [Editor](editor-system.md#proposal-and-git-review)). **Refine** returns to
the instruction input; Escape cancels or closes. Cmd/Ctrl+Enter accepts
remaining changes. The last decision automatically applies the reviewed result,
including partial rejections and manual edits.

Follow-up suggestions update the result within the same inline review. They
retain its saved identity, comparison baseline, discussions, and Undo history.
The conversation continues when a reply has no edit. Reopening a review alone
does not replace its result.

Primary ownership is `InlineAI.vue`, `inlineTransport.js`, the Editor diff
store, and the native AI bridge.

## Ghost completion

Typing `++` within 320ms triggers a suggestion request. Tab or Right Arrow
accepts; Alt+Right accepts one word; Up/Down cycles alternatives; Enter
dismisses and passes through; Escape, another edit, or a pointer press cancels.
Authentication and unavailable-model errors remain visible. Other failures
fall back to local suggestions.

Primary ownership is the CodeMirror ghost extension, `services/ai/ghost.js`,
and native generation. Models, credentials, and transport are in
[ai-system.md](ai-system.md).
