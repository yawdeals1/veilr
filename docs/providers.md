# LLM providers

**Owner: Track B.** How Veilr talks to AI providers: the adapters in `crates/veilr-llm`, their endpoints and headers, the shared timeout and retry policy, the `ProviderService`, the test fixtures, and how to check a provider by hand with `veilr-dev`.

Requirements: LLM-001 to LLM-011, SEC-007, MNT-001, SRS §4.10 and §5.4.

## Layout

| Module | What it does |
|---|---|
| `provider.rs` | `LlmProvider` trait (SRS §4.10.1), `ApiKey` (never printed), base-URL check (SEC-007), shared request/error helpers. |
| `types.rs` | `ChatRequest`, `ChatMessage` (role plus text/image parts), `ChatDelta` (`Text`, `Usage`, `Done`). `Debug` never prints transcript text or image bytes. |
| `http.rs` | The one `reqwest` client: rustls, OS certificate store, Veilr user agent, `HTTPS_PROXY`/`NO_PROXY`, connect timeout. |
| `sse.rs` | SSE framing (`eventsource-stream`) and the per-adapter `EventParser` hook. |
| `openai_compat.rs` | OpenAI Chat Completions, used by OpenAI and every OpenAI-compatible provider, plus presets. |
| `azure.rs` | Azure AI Foundry config on top of `openai_compat` (`api-key` header, deployment URLs). |
| `anthropic.rs` | Anthropic Messages API. |
| `gemini.rs` | Google Gemini `streamGenerateContent`. |
| `policy.rs` | `stream_with_policy`: first-token and idle timeouts, one retry before the first token. |
| `service.rs` | `LlmProviderService`, the real `ProviderService` (configs, keys, "Test connection", model cache). |

OpenCode Go (`opencode_go.rs`) is milestone B3 and will wrap `openai_compat`. Until then `provider_for` returns a configuration error for `ProviderKind::OpencodeGo`.

## Adapters

Endpoint paths, headers and versions are constants at the top of each adapter file. Change them there when a provider changes its API. Each file's header comment says when it was last checked against the provider's docs.

| Provider | Kind / id | Chat endpoint | Auth | Models list | Images |
|---|---|---|---|---|---|
| OpenAI | `openai` / `openai` | `POST {base}/chat/completions`, base `https://api.openai.com/v1` | `Authorization: Bearer` | `GET {base}/models` | `image_url` part with a `data:` URL |
| OpenAI-compatible | `openai_compat` / `openai_compat:<name>` | `POST {base}/chat/completions` | Bearer, or none for local servers | `GET {base}/models` | as OpenAI |
| Azure AI Foundry | `azure` / `azure` | `POST {endpoint}/openai/deployments/{deployment}/chat/completions?api-version=2024-10-21`, or `POST {endpoint}/openai/v1/chat/completions` | `api-key` header | v1 endpoint only (`/openai/v1/models`); none for deployment URLs | as OpenAI |
| Anthropic | `anthropic` / `anthropic` | `POST https://api.anthropic.com/v1/messages` | `x-api-key`, plus `anthropic-version: 2023-06-01` | `GET /v1/models?limit=1000` | `image` block, `source.type = base64` |
| Google Gemini | `gemini` / `gemini` | `POST https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse` | `x-goog-api-key` (never in the URL) | `GET /v1beta/models` (paged, filtered to `generateContent`) | `inlineData {mimeType, data}` |

Every adapter:

- streams and emits each text chunk as soon as it arrives (LLM-002);
- reports token usage as `ChatDelta::Usage` before `ChatDelta::Done`, when the provider sends it;
- treats provider refusals (`finish_reason: content_filter`, Anthropic `stop_reason: refusal`, Gemini `promptFeedback.blockReason` or a `SAFETY`-type `finishReason`) as `ContentRefused`;
- passes provider error messages through the redaction layer and caps them at 300 characters;
- checks model or deployment ids before putting them in a URL path (Gemini, Azure).

### Notes per provider

- **OpenAI.** Uses `max_completion_tokens`, since `max_tokens` is deprecated and rejected by reasoning models. Uses `stream_options.include_usage`, which adds one final chunk with empty `choices` and totals before `data: [DONE]`.
- **Anthropic.** `2023-06-01` is pinned because it accepts `temperature`. Anthropic's docs list a newer version, `2026-10-21`, that removes `temperature`, `top_p` and `top_k`. Moving to it means changing `API_VERSION` and dropping `temperature` from the request body. Usage in `message_delta` is cumulative. Every model in the list is marked vision-capable.
- **Gemini.** A bad key comes back as HTTP 400 `INVALID_ARGUMENT` with reason `API_KEY_INVALID`; the adapter maps it to `InvalidKey`. Thought parts (`"thought": true`) are skipped. Thinking tokens count as output tokens. `gemini-*` models are marked vision-capable; others, such as Gemma, are not.
- **Azure.** The user enters the resource endpoint (`https://<resource>.openai.azure.com` or `https://<resource>.services.ai.azure.com`). A base URL ending in `/openai/v1` selects the v1 API. In both cases the model id is the deployment name. Deployment URLs have no key-authenticated deployment list, so models are entered by hand (F-PR-04) and "Test connection" sends a tiny chat to the tier's deployment.

## OpenAI-compatible presets

A new OpenAI-compatible provider needs no code (MNT-001). Save a `ProviderConfig` with `kind: openai_compat`, an id `openai_compat:<name>` and a base URL. For the presets below, the base URL is filled in automatically when the provider is saved.

| Id | Base URL | Key | Output cap field | Usage in stream |
|---|---|---|---|---|
| `openai` | `https://api.openai.com/v1` | yes | `max_completion_tokens` | yes |
| `openai_compat:groq` | `https://api.groq.com/openai/v1` | yes | `max_completion_tokens` | yes |
| `openai_compat:deepseek` | `https://api.deepseek.com/v1` | yes | `max_tokens` | yes |
| `openai_compat:cerebras` | `https://api.cerebras.ai/v1` | yes | `max_completion_tokens` | yes |
| `openai_compat:openrouter` | `https://openrouter.ai/api/v1` | yes | `max_tokens` | yes |
| `openai_compat:ollama` | `http://localhost:11434/v1` | no | `max_tokens` | yes |
| `openai_compat:lmstudio` | `http://localhost:1234/v1` | no | `max_tokens` | no |
| any other `openai_compat:<name>` | user-supplied | optional | `max_tokens` | no |

The preset base URLs and per-provider options have **not** yet been re-checked against each provider's current docs; they were last confirmed in a live call only for Ollama. Check them when touching a preset.

**Plain HTTP (SEC-007).** `http://` is accepted only for `localhost`, `127.0.0.1` and `::1`. Any other host needs `allowInsecureHttp: true`, which Settings sets only after the user confirms. Without it, saving or using the provider fails with a plain-English error.

## Network

- **TLS.** `reqwest` with rustls. Certificates are verified by `rustls-platform-verifier`, which uses the Windows certificate store, so corporate proxies with a custom root CA work (SRS §5.4). The crypto provider is `ring`, which needs no cmake or nasm to build.
- **Proxy.** `HTTPS_PROXY` / `https_proxy` (falling back to `ALL_PROXY`) and `NO_PROXY` are honoured.
- **User agent.** Every request sends `Veilr/<version> (+https://github.com/yawdeals1/veilr)` (also required by OCG-004).
- Keys go only in headers, never in URLs, logs, errors or fixtures.

## Timeouts, retry, cancel

`stream_with_policy(provider, request, StreamPolicy::for_tier(&settings.timeouts, tier), cancel)` is the call the Assistant (B4) uses.

| Rule | Default | Source |
|---|---|---|
| Connect | 10 s | `timeouts.connectSec`, on the HTTP client |
| First text token, Fast tier | 30 s, counted from the start of the attempt (connect and headers included) | `timeouts.firstTokenFastSec` |
| First text token, Smart tier | 60 s | `timeouts.firstTokenSmartSec` |
| Idle between deltas after the first token | 30 s | `timeouts.idleSec` |
| Retry | Once, on HTTP 429/5xx or an in-stream server/rate-limit error, **only before the first text token**. Waits `Retry-After`, or 2 s if none is sent. A `Retry-After` over 20 s is reported to the user instead of waited out. | LLM-009 |
| Cancel | Cancelling the token, or dropping the stream, ends it with `LlmError::Cancelled` and closes the HTTP connection within 200 ms | LLM-004 |

Error categories (LLM-008) come from `LlmError::code()`, and `LlmError::to_user_error(provider_name)` builds the message the user sees, plus a one-click action (Open settings or Retry).

| Category | Typical cause |
|---|---|
| `invalid_key` | 401/403; Gemini 400 `API_KEY_INVALID`; Anthropic `authentication_error` |
| `rate_limited` | 429; Anthropic `rate_limit_error`; Gemini `RESOURCE_EXHAUSTED` |
| `model_not_found` | 404; Azure `DeploymentNotFound`; "model ... does not exist" |
| `content_refused` | Content filter, refusal stop reason, Gemini safety block |
| `network` | DNS, connection refused, TLS |
| `server` | 5xx, Anthropic 529 / `overloaded_error` |
| `timeout` | Connect, first-token or idle timeout; 408/504 |
| `not_configured` | Missing key or base URL, refused plain HTTP, unknown provider id |

## ProviderService

`LlmProviderService` implements the contract `ProviderService`. It also gives the Assistant (B4) ready adapters through `provider(id)`, and policies through `policy(tier)`.

- `list`: providers from settings, with `hasKey` only. The key itself is never returned.
- `save`: validates the id and base URL (SEC-007), fills in preset base URLs, and upserts into settings. It also drops that provider's cached model list.
- `test` (LLM-011, F-PR-03): lists models, timed. For providers that can't list models (Azure deployment URLs), it sends a 16-token chat to the model of the tier that uses this provider. It returns `ok`, `latencyMs` and the mapped error.
- `models` (F-PR-04): fetched lists are cached for 24 hours; `refresh` bypasses the cache. An empty list means "enter the model id by hand".
- `go_usage`: arrives with OpenCode Go in B3.

Keys are read with `KeyringSecretsService::read_key`. That method exists only on the concrete store type, never on the contract `SecretsService` trait, so the UI can't read keys.

## Tests and fixtures

Run `cargo test -p veilr-llm`. No live keys are used in tests or CI; test keys are fake (`sk-test-000`).

| Test file | Covers |
|---|---|
| `src/sse.rs` (unit) | SSE events split at every byte, at every pair of bytes, and in 1-byte chunks; CRLF and CR line endings; comments; multi-line data; multi-byte UTF-8 |
| `tests/openai_compat.rs` | Streaming, images, keyless local servers, error categories, in-stream errors, content filter, model list, config-only new provider, SEC-007 |
| `tests/azure.rs` | Deployment and v1 URLs, `api-key` header, prompt-filter first chunk, `DeploymentNotFound`, content filter, path-injection guard |
| `tests/anthropic.rs` | Headers, body, images, usage, HTTP error types, in-stream `error` event, refusal, model list |
| `tests/gemini.rs` | URL, `alt=sse`, header-only key, images, usage, error shapes including `API_KEY_INVALID`, blocked prompt and answer, paged model list |
| `tests/policy.rs` | Each timeout (paused clock), retry rules, every error category over HTTP |
| `tests/cancel.rs` | Raw TCP drip server: cancel and drop close the connection within 200 ms, for every SSE format |
| `tests/service.rs` | `ProviderService` against the mock and the real SQLite settings store |
| `tests/fixtures_hygiene.rs` | Fixtures contain nothing key-like, every fixture is valid SSE and JSON, and every adapter has fixtures |
| `crates/veilr-dev/tests/chat_cli.rs` | `veilr-dev provider add`, `key set` and `chat` end to end, for every adapter (OpenAI, an OpenAI-compatible preset, Anthropic, Gemini, Azure, keyless local), against mock servers. Keyed cases store the fake key `sk-test-000` under a throwaway Credential Manager service and delete it afterwards (Windows only). |

**Fixture origin.** The files in `crates/veilr-llm/tests/fixtures/` were written by hand from each provider's documented stream format (event names, field names, ordering). They were **not** captured from live traffic. To replace one with a real recording, capture a response with your own key, for example with `curl -N` against the chat endpoint. Strip ids and anything account-specific, keep the event framing exactly as received, and run `cargo test -p veilr-llm --test fixtures_hygiene` before committing.

## Checking a provider by hand (`veilr-dev`)

`veilr-dev` uses a sandboxed database in `%TEMP%\veilr-dev` and the Credential Manager service `veilr-dev`, so it never touches a real install.

```powershell
cargo build -p veilr-dev
$d = "target\debug\veilr-dev.exe"

# Hosted providers: store the key (hidden prompt), then chat.
& $d provider add openai --kind openai
& $d key set openai
& $d provider test openai
& $d chat --provider openai --model <model-id> "Say hello in five words."

& $d provider add anthropic --kind anthropic;  & $d key set anthropic
& $d provider add gemini --kind gemini;        & $d key set gemini
& $d provider add azure --kind azure --base-url https://<resource>.openai.azure.com;  & $d key set azure
& $d provider add openai_compat:groq --kind openai-compat;  & $d key set openai_compat:groq

# Local, no key.
& $d provider add openai_compat:ollama --kind openai-compat --no-key
& $d chat --provider openai_compat:ollama --model gemma3:270m "Say hello."

# Images, Smart-tier timeouts, model list.
& $d chat --provider gemini --model <model-id> --image screen.png --tier smart "What's on screen?"
& $d provider models anthropic --refresh
```

`chat` prints the answer as it streams. It then writes token usage, time to first token and total time to stderr. Errors print the same plain-English message the app shows.
