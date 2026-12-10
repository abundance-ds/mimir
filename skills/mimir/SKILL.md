---
name: mimir
description: Use Mimir's Today, project Scratchpad, Editor, and tool discovery. For Graph, Scribe, or configuration, use the matching mimir-* skill.
---

# Mimir

- **Scratchpad:** use `MIMIR_SCRATCHPAD_PATH` with file tools. It selects the Activity project's `.mimir/scratchpad.md`. Read before editing. Empty means unavailable. Never use `~/.mimir/scratchpad.md`.
- **Today (daily plan):** read `mimir_state.today`; append with `today_append`. No Graph skill needed.
- **Editor:** `mimir_state` reads; use `mimir_propose` when a document edit needs a reviewed diff. Use file tools for Scratchpad drafts.
- **Comments:** read `mimir_state {target, include_content: true}`. Use the returned path or `documentId` with `comments_*`, and `revision` as `expected_revision` on changes. Explicit targets work across workspaces. Check `saved` in receipts.
- **Graph / Journal:** `mimir-graph`.
- **Scribe:** `mimir-meetings`.
- **Settings, launchers, routines, apps, skills:** `mimir-config`.
- **Files:** use the shell; Mimir reconciles changes. Delete with `files_trash`.
- **Chat:** a room-linked Activity defaults to that room.

## Tools

MCP exposes all public tools directly.
Shell: `mimir tools [<group>]`, `mimir tool <name>`, `mimir call <name> '<json>'`.
The CLI uses the running Mimir server; it does not launch an app.
