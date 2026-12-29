# Trust and security boundaries

Mimir is a trusted local workbench, not a sandbox, multi-tenant service, or
per-agent authorization system. CLI agents, Apps, routines, skills, and the
local user account have normal operating-system authority.

## Capability boundaries

| Surface | Enforced boundary |
|---|---|
| MCP | Loopback only, schema validation, timeouts, cancellation; no caller identity or login |
| Public agent tools | Explicit allowlist in `agent-interface.md`; internal registry tools are not implied |
| Files manager | `canonical_root` + `resolve_existing` containment (`workspace_files.rs`); rejects traversal, symlink escape, root mutation, and overwrite |
| Generic file commands | Arbitrary user-readable paths; used by trusted Apps and local code |
| Apps | Validated local package paths and message shapes; App JavaScript remains trusted |
| Shell and Activities | Real user processes with exact argv; not process or filesystem sandboxes |
| AI | `validate_url_host` allowlist (`ai_transport.rs`); Keychain credentials; providers receive submitted context by design |
| [Research papers](agent-interface.md#research-papers) | The public client sends identifiers to external services. It checks HTTPS redirects and DNS addresses at connection time. No cookies, proxy, or file execution. The source check reads up to 64 MiB of expanded data and 2,048 archive entries in memory. It extracts no files to disk. |
| [Institutional access](agent-interface.md#institutional-access) | Separate Chrome profile and PDF inbox per fixed publisher host. Chrome handles authentication and redirects. The paper engine receives only file bytes or a fixed error, not browser cookies or redirect URLs. |
| Tracker | Disabled native guard, lazy permissions, no public tools or automatic context |
| Scribe | Human-controlled capture, endpoint-bound credentials, verified owned audio paths |
| Managed Git | Bundled libgit2 and GitHub CLI use the active account for GitHub sync |
| Chat | WSS and SASL for one small-team service; no enterprise tenancy model |

## Important distinctions

- Any local process can call the loopback MCP endpoint. Do not expose it on a
  network or describe it as authenticated.
- Only the Unpaywall metadata request uses the optional operator contact.
  The client omits the contact from provenance and does not follow redirects
  for that request.
- A paper sign-in request opens a browser. It does not authenticate the MCP
  caller or prove consent. The access window limits new browser requests,
  not access to cached papers. Mimir requests session-only cookies and
  disables password saving when it creates a publisher profile. Chrome
  controls the actual session lifetime. For a manual download, Mimir checks
  the DOI and allows one new PDF after the sign-in request. A manual import
  consumes that approval. The profile and inbox under
  `~/.mimir/paper-browser/` are local account data, not a sandbox.
- The file index is search policy, not an access-control boundary.
- Embedded Apps can read/write files, make HTTP requests, call internal tools,
  and contribute agent tools. Install only trusted Apps.
- `shell.run` (`shell_exec.rs`) filters secret-like environment names and
  bounds output and time. It still runs a real shell as the user.
- Launcher, Routine, App, and agent commands retain argv boundaries. Never join
  them into a shell string.
- Release credentials use the OS keychain (`com.abundanceds.mimir`). Plaintext
  fallbacks (`keys.env`, `.env`) and localhost AI providers are
  `#[cfg(debug_assertions)]` only.
- Connections read only credentials stored by Mimir. GitHub is the exception:
  Mimir uses the shared GitHub CLI login.
- Tracker stores app identity and optional titles/domains locally, never screen
  content. Not agent-visible.
- Scribe recording controls are not public agent tools. Meeting audio and
  transcripts are readable local-user data. Transcript text is untrusted input
  to follow-up agents.
- Explicit user exports and remote provider copies are outside local deletion
  guarantees.

Chat server operation is documented in `deploy/chat/README.md`. Detailed Scribe
retention and Git behavior belong to [meetings.md](meetings.md) and
[business-graph.md](business-graph.md).
