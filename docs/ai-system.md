# AI system

Rust owns model metadata, credentials, provider validation, requests, and usage
normalization. Renderer owns feature prompts, selection UI, inline tools, and
stream consumption.

## Models and credentials

- Providers: `anthropic`, `openai`, `google` (`ai_providers.rs`). Unknown
  providers are rejected.
- Product defaults: `src-tauri/resources/ai-models.json` (embedded at build).
  Feature defaults (`chat`, `agent`, `rewrite`, `ghost`, `extract`) are ordered
  model lists.
- Google defaults use `gemini-flash-latest` and `gemini-flash-lite-latest`.
  Keep the fixed models selectable, including Flash-Lite in the ghost list.
  Explicit fixed choices stay fixed. Provider aliases must reach the API
  unchanged; do not put them in `legacyIds`. Alias controls and cost estimates
  require review when the provider changes the underlying model.
- OpenAI `chat-latest` follows ChatGPT Instant and has no reasoning control.
  Keep Responses storage disabled for all OpenAI models. Current Claude IDs
  are fixed snapshots, even without a date suffix; do not invent latest aliases.
- `~/.mimir/models.json` is migrated state: embedded changes replace known
  models; unknown custom models survive. Stored `auto` stays a policy; it resolves the
  current feature default per request.
- `legacyIds` maps retired catalog IDs to current models in both request paths.
  Read the older `legacy_ids` storage key, but send `legacyIds` to the renderer.
  Resolve saved ghost choices before selecting a fallback provider.
- Model controls and request limits belong in the catalog. Omit temperature
  when `capabilities.temperature` is false. Apply `minOutputTokens` when set;
  Argon needs room for thinking before it can return text or tool calls.
- Credentials: Keychain, then process env, then debug-only `keys.env`/`.env`.
  Status never returns the secret; release writes require Keychain.

Use the official [Anthropic](https://platform.claude.com/docs/en/models/overview),
[OpenAI](https://developers.openai.com/api/docs/models), and
[Google](https://ai.google.dev/gemini-api/docs/models) catalogs for model updates.
Pricing uses standard short-prompt rates. Cost estimates exclude long-context
surcharges and cache tokens that the provider adapter does not report.
Google's catalog rates include promotions: Argon rates double on December 1,
2026; Flash 3.8 rates double on January 1, 2027. Check
[Google pricing](https://ai.google.dev/gemini-api/docs/pricing) before changing them.

## Transport

- Ghost: native non-streaming path (`ai_generate` in `ai.rs`).
- Inline AI: renderer SDK through `bridgeFetch`/`sdkAdapter.js`, while Rust
  (`ai_proxy_stream`) validates model/provider/host, adds authentication, and
  streams correlated events.
- The SDK adapter uses catalog reasoning capability for OpenAI models that
  the installed SDK does not recognize. It also restores Anthropic's explicit
  `thinking: disabled` when the SDK omits it; new Haiku enables thinking when
  this field is absent. Keep these rules until an SDK update handles both.
- Register all stream listeners before starting the native request. Abort and
  completion remove both Rust session state and renderer listeners.
- `validate_url_host` accepts only approved provider hosts. Localhost is
  debug-only.
- Usage normalizes input, cache read/write, output, reasoning, total, and cost.

Native: `ai*.rs`. Renderer: `src/services/ai/`, Inline AI, CodeMirror ghost
extension. Interaction rules are in [inline-ai.md](inline-ai.md).
