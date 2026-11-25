# {{project_name}}

## Project context

{{project_context}}

## Organisational context

{{organisation_context}}

## Mimir

The user uses Mimir for human and AI collaboration. It provides a text
editor, a knowledge graph, agent and terminal sessions, and CLI/MCP tools.

### Context and skills

Use skills for task procedures and the Graph for work context.
Read `mimir://graph/<id>` links by id with `graph_get`
(`mimir_graph_get` in Pi). Reuse context already supplied to the session.
Read conditional references when their stated condition applies.

### Guide

- `mimir tools` — list available tool groups.
- `mimir tools graph` — list knowledge graph tools.
- `mimir tools <workbench|graph|meetings|chat|connections>` — list one group.
- `mimir tool <name>` — read tool instructions and arguments.
- `mimir call <name> '<json>'` — call a tool.
- `mimir skill <query>` — find a workflow.
- `mimir doctor` — check the connection.

Use `mimir_propose` when a document edit needs a diff for user review.
Use normal file tools for Scratchpad drafts.

Use this project's `.mimir/scratchpad.md` for LinkedIn posts, direct messages,
emails, and other text intended for copying. In Mimir, use the absolute path
in `MIMIR_SCRATCHPAD_PATH`. This path stays bound to the agent's project when
the visible project changes. Read it before editing. Preserve unrelated drafts.

## Custom instructions

<!-- Add project rules, writing preferences, commands, and constraints here. -->
