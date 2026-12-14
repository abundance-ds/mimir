# AI system

Rust owns model metadata, credentials, provider validation, requests, and usage
normalization. Renderer owns feature prompts, selection UI, inline tools, and
stream consumption.

## Models and credentials

- Providers: `anthropic`, `openai`, `google` (`ai_providers.rs`). Unknown
  providers are rejected.
- Product defaults: `src-tauri/resources/ai-models.json` (embedded at build).
  Feature defaults (`chat`, `agent`, `rewrite`, `ghost`, `extract`) are ordered
  model lists. The catalog owns IDs, names, controls, and prices; do not copy
  the model inventory into documentation.
- Current catalog choices use fixed provider model IDs so pickers always show
  the exact model name and version. Earlier moving provider aliases remain
  `hidden` in the catalog so saved settings still reach the API unchanged; do
  not put them in `legacyIds`.
- Keep Responses storage disabled for all OpenAI models. Current Claude IDs
  are fixed snapshots, even without a date suffix; do not invent latest aliases.
- `~/.mimir/models.json` is migrated state. Refresh metadata without changing
  the provider or API model of an existing ID. Custom models survive. Bump the
  catalog version to migrate stored entries. Old built-in models use `hidden`
  to remain available to saved settings. Pickers offer current choices plus
  the user's active saved `hidden` model until the user selects a current one.
- Editor and Settings defaults are explicit concrete model IDs, never `auto`,
  and pickers always show the concrete model name. Legacy saved `auto` settings
  migrate once to a concrete model ID for the configured provider (or the
  explicit default when no key exists). Native background features such as
  Tracker may still resolve `auto` against configured provider keys.
- Explicit saved choices keep their exact API model and provider until the user
  selects another. Opening settings or changing keys must not rewrite that
  choice. Unknown models and provider failures must not select another remote
  model.
- `legacyIds` supports historical app nicknames with their original targets;
  it must not map API model IDs to newer versions. Exact catalog IDs take
  priority. Read the older `legacy_ids` storage key, but send `legacyIds` to
  the renderer. Hidden entries also support settings whose old catalog is absent.
- Model controls and request limits belong in the catalog. Omit temperature
  when `capabilities.temperature` is false. Apply `minOutputTokens` when set;
  reasoning must have room to finish before text or tool calls can be returned.
  Native `ghost` requests default to the model's lowest control option (`none`,
  `minimal`, or `low`) when no `controlId` is sent.
- Credentials: Keychain, then process env, then debug-only `keys.env`/`.env`.
  Status never returns the secret; release writes require Keychain.

Use the official [Anthropic](https://platform.claude.com/docs/en/models/overview),
[OpenAI](https://developers.openai.com/api/docs/models), and
[Google](https://ai.google.dev/gemini-api/docs/models) catalogs for model updates.
Pricing uses standard short-prompt rates. Cost estimates exclude long-context
surcharges and cache tokens that the provider adapter does not report. Prices
are not fetched at runtime; review catalog rates when promotions end or provider
aliases change.

## Transport

- Ghost: native non-streaming path (`ai_generate` in `ai.rs`).
- Inline AI: renderer SDK through `bridgeFetch`/`sdkAdapter.js`, while Rust
  (`ai_proxy_stream`) validates model/provider/host, adds authentication, and
  streams correlated events.
- The SDK adapter uses catalog reasoning capability for OpenAI models that
  the installed SDK does not recognize. It also restores Anthropic's explicit
  `thinking: disabled` when the SDK omits it for a model with a None option;
  omission can enable thinking by default. Keep these rules until an SDK update
  handles both.
- Register all stream listeners before starting the native request. Abort and
  completion remove both Rust session state and renderer listeners.
- `validate_url_host` accepts only approved provider hosts. Localhost is
  debug-only.
- Usage normalizes input, cache read/write, output, reasoning, total, and cost.

Native: `ai*.rs`. Renderer: `src/services/ai/`, Inline AI, CodeMirror ghost
extension. Interaction rules are in [inline-ai.md](inline-ai.md).
