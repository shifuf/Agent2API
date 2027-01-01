# Provider Plugin Reference (Standalone WASM — Agent & Web)

## 1. Architecture & Constraints

- **Target**: `wasm32-unknown-unknown` only; zero WASI imports (`wasi_snapshot_preview1` / `wasi:*` are rejected by the host).
- **Single provider per package**: `pack.json` `providers` array must contain **exactly 1** provider. Separate regions or incompatible quota pools must be separate provider packages.
- **No custom UI**: Never include a `ui/` directory or `pack.json.ui`. Declare login forms via `login.forms.v1` / `login.interaction.v1` so Agent2API renders them natively across desktop, web, and mobile.
- **Size & memory limits**:
  - ZIP archive ≤ **24 MiB**
  - `.wasm` binary ≤ **16 MiB**
  - `wasm.json` `memory_mib`: **8–256** (default `128`; host may boost chat calls to `256`)
  - **Single message** between host and plugin, in all four directions (inbound request, plugin output, plugin→host call, host reply): **128 MiB**. The SDK reports this limit through the `a2a_message_limit` export, emitted automatically by `sdk::export_provider!`. Plugins built with an older SDK that lacks this export are still limited to **16 MiB** by the host.
  - **Per-call resource pool** for chunked bodies sent via `resources.v1`: **128 MiB**
  - **Runtime memory**: host floors are 128 MiB for ordinary calls and 256 MiB for chat calls, raised in proportion to the inbound message (8 MiB of memory per 1 MiB of message, capped at 1 GiB). The cap does not pre-allocate; send large bodies through `resources.v1` chunking instead of copying whole payloads in linear memory.
- **ZIP root layout**: `pack.json`, `wasm.json`, `<entry>.wasm`, and optional `assets/` must sit directly at the ZIP root (do not nest inside an extra top-level folder).

## 2. Manifest Files

### `pack.json`

```json
{
  "id": "agent2api-wasm-myprovider",
  "name": "MyProvider",
  "description": "Brief summary of chat, sign-in, models, refresh, usage, or check-in capabilities.",
  "version": "0.1.0",
  "protocol": 1,
  "license": "MIT",
  "provider_category": "agent",
  "providers": [
    {
      "id": "myprovider",
      "label": "MyProvider",
      "order": 100,
      "default_enabled": true
    }
  ],
  "entry": {
    "wasm32-unknown-unknown": "myprovider.wasm"
  },
  "icons": "assets",
  "homepage": "https://github.com/owner/repo"
}
```

- Set `"provider_category": "web"` for web-session / cookie-based providers (omit or `"agent"` for Agent CLI / IDE providers).
- `id` must be lowercase alphanumeric + hyphens (`^[a-z0-9][a-z0-9-]*$`, ≤ 64 chars).
- `funding` (optional from host `3.8.0`): one URL, an object with `url` and optional `label`, or an array of up to 3 links. Only GitHub Sponsors, Afdian, Ko-fi, Buy Me a Coffee, Open Collective, Patreon, Liberapay, and Polar URLs are accepted. The hosted server management panel displays valid links in the provider details dialog.

### `wasm.json`

```json
{
  "abi": 1,
  "verified": false,
  "requires": [
    "http.v1",
    "http.timeout.v1",
    "accounts.cas.v1",
    "accounts.identity.v1",
    "clock.v1",
    "catalog.v1",
    "chat.stream.v1",
    "login.forms.v1",
    "errors.v1"
  ],
  "origins": [
    "https://api.example.com"
  ],
  "memory_mib": 128,
  "concurrency": 4
}
```

- `origins`: exact `https://host[:port]` origins or constrained single-label subdomain wildcards (`https://*.<registrable-domain>`, default port 443 only; no multi-level wildcards, no paths/queries/credentials, no reserved/local/public-suffix/shared multi-tenant hosting domains; direct connections block private/loopback IPs and redirects remain disabled).
- `sanitize_rules` (optional, after `3.6.11`): static outbound keyword-replacement rules that apply **only** to this plugin's own provider (never affecting global rules or other providers). Up to **32** rules per plugin; `id` (1–64 ASCII `[A-Za-z0-9_-]`, unique within the plugin), `name` (1–128 chars), `enabled` (default `true`), `matchType` (`"literal"` or `"regex"`), `pattern` (1–1024 chars), `replacement` (0–1024 chars; empty string deletes matches), `repeat` (boolean; `true` only allowed for regex deletions), `roles` (optional subset of `system`/`developer`/`user`/`assistant`/`tool`/`function`). Users can toggle, edit, delete, or restore defaults in **Settings → Security → Keyword Replacement**, and user edits/deletions persist across plugin upgrades.
- Keep `"verified": false` until live-account verification passes.

## 3. Common Host Capabilities (`requires`)

| Capability | Purpose |
| --- | --- |
| `http.v1` / `http.timeout.v1` / `http.account-origin.v1` | Perform HTTP requests to allowlisted `origins` (or per-account `account_origin` declared in `wasm.json`) with timeout control |
| `websocket.v1` | Open allowlisted WebSocket connections |
| `accounts.cas.v1` / `accounts.identity.v1` | Atomic compare-and-swap (CAS) credential updates and account identity |
| `chat.stream.v1` | Stream text, reasoning, tool calls, images, and usage to the gateway |
| `catalog.v1` / `catalog.accounts.v1` | Static/online model catalogs and per-account model buckets |
| `login.forms.v1` / `login.interaction.v1` / `login.callback.v1` / `login.device.v1` / `login.sms.v1` | Cross-platform login forms, interactive steps (including universal QR via `text` / `imageDataUrl` / allowlisted `url`), gateway callbacks (`callback_url`, `callback_origin`, and path-bound `callback_url_with_flow` → `/api/session/login/wasm-callback/{flow}` after `3.6.8`), device code, and SMS login |
| `login.captcha.aliyun.v1` / `login.captcha.geetest.v1` / `login.captcha.alicom4.v1` / `login.sms.alicom4.v1` | Cross-platform interactive CAPTCHA during login & SMS flows (Aliyun V2/V3, Geetest, Alicom4 with custom `captchaId`) |
| `login.managed.v1` / `login.loopback.v1` | Sandboxed OAuth loopback callbacks via `wasm.json` `managed_login.custom_loopback_profiles` (up to 8 profiles; `127.0.0.1`/`localhost`; ports `0` or `1024–65535`; public HTTPS `authorization_origins`; after `3.6.8` also supports `callback_method: "get" \| "post_form"`, optional stateless mode `require_state: false` with `ports: [0]`, custom `state_param`/`code_param`/`redirect_param`/`redirect_in_query`, chained multi-stage browser callbacks up to 6 transitions, and dual-channel `allow_poll_completion: true`) |
| `verification.claim.v1` / `verification.account.v1` | Interactive Aliyun V2/V3 CAPTCHA for check-in/claim flows (`claim.status`/`claim`/`checkin.claim`) and per-account/model-request CAPTCHA token pool (auto-wired into desktop, web, and mobile UIs) |
| `resources.v1` / `resources.inbound-images.v1` / `resources.fetch-public.v1` | Handle large payloads & inbound chat images outside WASM linear memory (single message ≤ 128 MiB, per-call resource pool ≤ 128 MiB; open to all providers); fetch public image URLs without leaking account cookies or hitting private IPs |
| `tasks.v1` / `desktop.launch.v1` | Register plugin-scoped scheduled background tasks; switch or launch local desktop/CLI credentials (`desktop_launch`) |
| `runtime.platform.v1` / `runtime.install_root.v1` / `runtime.version.v1` / `request.context.v1` / `client_headers.v1` | Query host runtime metadata, per-request context, and safe client header metadata |
| `locks.v1` / `state.v1` / `sessions.v1` / `settings.v1` / `settings.schema.v1` / `clock.v1` / `random.v1` / `errors.v1` | Per-account locks, persisted state/sessions, plugin settings UI, clock, RNG, structured errors |

> **Security redline (official-only)**: Capabilities such as `desktop.credentials.v1`, `resources.cookie-file.v1`, `antigravity.acp.v1`, vendor-private protocols, and hardware device IDs remain restricted to official providers and are rejected for third-party plugins.

## 4. Web Provider Specific Rules (`provider_category: "web"`)

- **Web credentials only**: Do not silently accept paid API keys if incompatible with the web protocol; validate and return a clear error.
- **Gateway text-tool emulation**: If the web endpoint has no native tool-calling API, declare per-model text-tool emulation metadata and prompt character budget. When emulation is disabled or unsupported, explicitly reject tool definitions/histories instead of silently dropping them.
- **Honest refresh**: If the web JWT/cookie has no real refresh endpoint, set `supports_refresh: false` and instruct the user to re-sign-in/re-import upon expiry.
- **Image safety**: Read inbound images via `resources.inbound-images.v1` and fetch remote URLs via `resources.fetch-public.v1` (never attach account cookies to external image requests).

## 5. Minimal Rust Skeleton

### `Cargo.toml`

```toml
[package]
name = "agent2api-wasm-myprovider"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[dependencies]
agent2api-wasm-sdk = { git = "https://github.com/ProvidersPlugin/Agent2Providers.git", package = "agent2api-wasm-sdk" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"

[profile.release]
opt-level = "s"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

### `src/lib.rs`

```rust
use agent2api_wasm_sdk as sdk;
use serde_json::{json, Value};

fn handle(method: &str, params: Value) -> Result<Value, sdk::Error> {
    match method {
        "provider.manifest" => Ok(json!({
            "id": "myprovider",
            "label": "MyProvider",
            "supports_chat": true,
            "supports_models": true,
            "supports_refresh": false,
            "supports_usage": false,
            "supports_checkin": false,
            "supports_claims": false
        })),
        "models.list" => Ok(json!({
            "models": [
                { "id": "my-model-1", "label": "My Model 1" }
            ]
        })),
        "chat.stream" => {
            let _ = params;
            // Call upstream via sdk::http, emit deltas via sdk::chat
            Ok(json!({ "finish_reason": "stop" }))
        }
        _ => Err(sdk::Error::unsupported(method)),
    }
}

sdk::export_provider!(handle);
```

## 6. Build & Verification

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
```

Rename `target/wasm32-unknown-unknown/release/<crate>.wasm` to match `pack.json.entry["wasm32-unknown-unknown"]`, zip it together with `pack.json`, `wasm.json`, and `assets/` at ZIP root as `{id}-{version}-wasm32-unknown-unknown.zip`, and test via Agent2API **Plugins → More actions → Install from file**.

## 7. Protocol Change Log

### `3.8.0` — Funding Links and Login Prompt Enhancements

- **What changed**: Provider packs may declare optional allowlisted `funding` links. Login form prompts accept an optional `description` field, also read as `hint`. SMS login methods may declare up to 8 static non-secret prompts, excluding dynamic prompts, files, and reserved SMS field names. The server validates values at login start and passes non-empty values as `params.inputs` to `login.sms.send` and `login.sms.verify`. Optional, non-secret text inputs can be cleared or restored to their declared defaults in the hosted management panel.
- **Effective from**: Agent2API server `3.8.0`, built-in plugin-builder Skill `1.0.18`.
- **Compatibility and migration**: Existing plugins are compatible without changes. Older hosts ignore `funding` and prompt `description`. Older hosts reject SMS methods with `prompts`, so plugins using SMS extras must declare `min_app_version: 3.8.0` and require the upgraded host.

### Upstream 3.7.7 compatibility preflight and provider error declarations

Upstream introduced these contracts in 3.7.7. This custom server adopts them in builds containing the compatibility sync. Provider pack protocol and Wasm ABI retain version 1. Added fields are optional, so existing plugin archives remain readable.

- Provider `pack.json` accepts optional `min_app_version` with alias `minAppVersion`, for example `"3.7.7"`. Installation and loading compare it against the running host version, including native packages and manual ZIP imports.
- The host validates bounded UTF-8 JSON, nesting and duplicate keys before checking minimum version, ABI and capabilities, then validates every manifest field. `requires` accepts up to 256 entries. Unsupported capabilities and future fields return an explicit host upgrade message. Retired capabilities request a plugin update.
- Catalog metadata accepts `minAppVersion`, `abi` and `requires`. Official multi-release catalogs select the highest compatible release in the active channel. Catalog views expose `hostCompatible`, `upgradeAppRequired`, `missingCapabilities` and `compatibilityReason`, and exclude incompatible releases from install and update actions.
- `ProviderInfo` in the `init` response accepts optional `error_classifications` and `error_rules`, both defaulting to empty arrays. Classification entries declare `kind`, optional `statuses`, `codes`, `scope` and `hard_stop`. Rule entries declare the default routing error exceptions. SDK users constructing `ProviderInfo` directly must initialize the added fields.
- Existing `protocol: 1` / `abi: 1` packages remain readable. Set an actual minimum version when using new host features and mirror it in the catalog. Distribute original signed archives. Server support for desktop declaration previews follows the rules below.

### Custom 3.7.5 server with this fix — upstream 3.7.6 provider manifests

- Pair each optional `wasm.json` declaration with its capability in `requires`. For `desktop_credentials` declare `desktop.credentials.declarative.v1`, `accounts.cas.v1` and `login.forms.v1`. For `webview_capture` declare `login.webview-capture.v1` and `login.forms.v1`. The server strictly validates the declarations and origin scope. Credential reads and embedded WebView capture require a compatible desktop host. Offer an alternative login method on servers.
- Packages requiring `crypto.pow.v1` cannot be installed or updated on this server. An installed compatible version can continue to run.
- In `managed_login.custom_loopback_profiles`, only exact built-in IDs are reserved. For example, `trae.pkce.v1` is reserved and `trae.pkce.v2` may be custom. The host still checks method indices, authorization origins, callback addresses and ports.
- Existing `protocol: 1` and `abi: 1` plugins need no changes. Deploy the patched gateway before installing original signed packages that use the new declarations.

### After `3.6.11` — Static Outbound Keyword Replacement Rules in `wasm.json` (`sanitize_rules`)

- **What changed**:
  - Added optional static `sanitize_rules` array in `wasm.json` (no extra `requires` capability needed; up to 32 rules per plugin, `pattern` / `replacement` up to 1024 chars each, same schema as `/api/sanitize` rules).
  - Rules declared by a plugin are strictly scoped to that plugin's own provider only (applied after global rules if global rules also target this provider; disabled whenever the global Keyword Replacement switch is turned off).
  - Users can inspect, toggle, edit, delete, or restore defaults per plugin under **Settings → Security → Keyword Replacement**; user edits and deletions are persisted by rule ID and are never overwritten by plugin upgrades or restarts, and are cleaned up automatically on uninstall.
- **Effective from**: First Agent2API host release after `3.6.11` (built-in Skill `1.0.10`).
- **Compatibility & migration**:
  - **Existing plugins**: 100% backward-compatible; `pack.json` (`protocol: 1`) and `wasm.json` (`abi: 1`) remain unchanged and `sanitize_rules` defaults to `[]`.
  - **Plugins declaring `sanitize_rules` on an older host (`<= 3.6.11`)**: Rejected at manifest load time because `wasm.json` uses strict field validation — upgrade the Agent2API host before installing plugins that declare `sanitize_rules`.

### After `3.6.8` — Flexible Generic Web Auth Callbacks (`managed_login.custom_loopback_profiles` & `login.callback.v1`)

- **What changed**:
  - **Expanded `wasm.json` `managed_login.custom_loopback_profiles`** (up to 8 profiles; top-level `authorization_origins` may be omitted when only custom profiles are declared):
    - `callback_method`: `"get"` (default) or `"post_form"` (CORS-pinned `POST application/x-www-form-urlencoded` + `OPTIONS` preflight restricted strictly to the profile's declared `authorization_origins`; requires `manualCallback: false`).
    - `require_state` (default `true`; setting `false` requires ephemeral port `ports: [0]` for CSRF protection) and custom `state_param` (default `"state"`), `code_param` (default `"code"`), `redirect_in_query` (default `true`), `redirect_param` (default `"redirect_uri"`).
    - `allow_poll_completion` (default `false`): when `true`, `login.poll` may atomically complete login once the browser step is published (supporting dual-channel loopback + upstream polling).
  - **Chained multi-stage callbacks**: After consuming input via `login.input.take` inside `login.callback`, plugins may call `login.loopback.open` and `login.step.publish` to chain a subsequent browser or CAPTCHA step (up to 6 transitions per flow); unpublished leases are reclaimed automatically when a call finishes.
  - **Path-bound gateway callback (`login.callback.v1`)**: Added `GET /api/session/login/wasm-callback/{flow}` alongside `/api/session/login/wasm-callback?state={flow}`, and injected `callback_url_with_flow` and `callback_origin` into `login.start` so providers whose upstream strips or rewrites `state` can still reuse the gateway's loopback port.
  - **SDK (`agent2api-wasm-sdk`)**: Added `login::managed::publish_browser_with_options`, `CallbackInput`, and `take_callback_input`.
- **Effective from**: First Agent2API host release after `3.6.8` (paired with updated `agent2api-wasm-sdk` and Skill `1.0.9`).
- **Compatibility & migration**:
  - **Existing plugins**: 100% backward-compatible (`protocol: 1`, `abi: 1`, all new fields optional with legacy defaults; existing `/api/session/login/wasm-callback?state=<flow>` unchanged).
  - **Plugins using the new fields or path-bound callback on an older host (`<= 3.6.8`)**: Older hosts reject new `custom_loopback_profiles` keys at manifest load time and lack `/api/session/login/wasm-callback/{flow}` — upgrade the Agent2API host first.

### After `3.6.6` — Broad Third-Party Capability Opening (CAPTCHA, Universal QR, Inbound Images, Verification Pool & Custom Loopback OAuth)

- **What changed**:
  - **Inbound chat image resources (`resources.inbound-images.v1`)**: Removed the `deepseek-web`-only restriction; any Agent or Web provider declaring `resources.v1` + `resources.inbound-images.v1` can receive inbound chat images as host resource handles outside WASM linear memory.
  - **Universal QR code login (`login.interaction.v1`)**: Removed the `codar`-only and fixed-domain restriction on `qr` steps. Plugins can pass offline-rendered `text` (≤ 450 bytes), validated `imageDataUrl` (PNG/JPEG/WebP ≤ 128 KiB), or an HTTPS `url` matching `wasm.json` `origins` (retaining `mp.weixin.qq.com` compatibility).
  - **Login & SMS CAPTCHA (`login.captcha.aliyun.v1`, `login.captcha.alicom4.v1`, `login.sms.alicom4.v1`)**: Decoupled `login.captcha.aliyun.v1` from `login.managed.v1` so any plugin with `login.managed.v1`, `login.interaction.v1`, or `login.sms.v1` can trigger Aliyun V2/V3 CAPTCHA across desktop, web, and mobile; removed `codar`-only and hardcoded `captchaId` checks on Alicom4. Updated `agent2api-wasm-sdk` `login` helpers (`AliyunCaptcha`, `Alicom4`, `Captcha`, `Qr`, `sms::Challenge::Aliyun`).
  - **Account/model-request CAPTCHA token pool (`verification.account.v1`)**: Removed the `zcode`-only restriction. Any provider declaring `verification.account.v1` is automatically surfaced in `/api/session` (`accountVerificationProviders`), universal endpoints (`/api/verification/captcha`, `/api/accounts/{id}/verification/captcha-config`, keeping `/api/zcode/captcha` compatible), and desktop/web/mobile pool & account settings UIs (supporting V2/V3).
  - **Sandboxed custom loopback OAuth (`login.managed.v1` + `login.loopback.v1`)**: Added `wasm.json` `managed_login.custom_loopback_profiles` (up to 4 profiles; `127.0.0.1`/`localhost`; ports `0` or `1024–65535`; public HTTPS `authorization_origins`; standard OAuth2 `code`+`state` validation) plus mobile UI support for managed login steps.
  - **Formally documented already-open capabilities**: `verification.claim.v1` (check-in/claim Aliyun V2/V3 CAPTCHA), `login.sms.v1`, `login.device.v1`, `login.captcha.geetest.v1`, `login.callback.v1`, `tasks.v1`, `http.account-origin.v1`, `desktop.launch.v1`, `runtime.*`, and `request.context.v1`.
- **Effective from**: First Agent2API host release after `3.6.6` (paired with updated `agent2api-wasm-sdk`).
- **Compatibility & migration**:
  - **Existing plugins**: 100% backward-compatible; no manifest or code changes required (`pack.json` `protocol: 1`, `wasm.json` `abi: 1` unchanged; legacy `codar` QR and `zcode` CAPTCHA routes remain supported).
  - **Plugins using newly opened capabilities on an older host (`<= 3.6.6`)**: Older hosts reject newly relaxed capabilities (e.g. `resources.inbound-images.v1`, `login.captcha.alicom4.v1`, `verification.account.v1` on third-party IDs, `login.captcha.aliyun.v1` without `login.managed.v1`, or `managed_login.custom_loopback_profiles`) at manifest load time — upgrade the Agent2API host before installing such plugins.

### After `3.6.6` — Constrained Single-Label Subdomain Wildcards in `wasm.json` `origins`

- **What changed**:
  - `wasm.json` `origins` now accepts constrained single-label subdomain wildcards of the form `https://*.<registrable-domain>` alongside exact `https://host[:port]` origins, unblocking providers whose primary gateway dynamically mints short-lived session endpoints on sibling subdomains (e.g. `https://*.qwenwork.ai` for `api1.qwenwork.ai`).
  - Strict security guardrails enforced at manifest load time and runtime: default port 443 only; matches only a single DNS label (`api1.example.com`, never bare `example.com` or multi-level `a.b.example.com`); rejects reserved/local TLDs, common 2-level public suffixes (`com.cn`, `co.uk`, etc.), and shared multi-tenant hosting/cloud domains (`github.io`, `workers.dev`, `amazonaws.com`, `aliyuncs.com`, etc.); forbids overlap with `account_origin`; keeps HTTP redirects disabled; blocks loopback/private/link-local/reserved IPs on direct connections (while preserving explicit/system proxy remote DNS resolution and TUN FakeIP compatibility).
  - Third-party catalog normalization and `#agent2api-plugin` community inspection now recognize the same constrained single-label subdomain syntax.
- **Effective from**: First Agent2API host release after `3.6.6` (paired with updated `agent2api-wasm-qwenwork-intl` adding `chat-modes` catalog + MaaS session routing).
- **Compatibility & migration**:
  - **Existing plugins using exact `origins`**: 100% backward-compatible; no manifest or code changes required.
  - **Plugins declaring `https://*.<domain>` on an older host (`<= 3.6.6`)**: Rejected by `wasm.json` manifest validation at load time — upgrade the Agent2API host before installing a plugin that declares single-label subdomain wildcards.

### 2026-12 — `desktop.launch.v1` Windows Signed Identity, Switch-Only Clients & Linux Switching

- **What changed**:
  - Windows clients may declare `"switch_only": true` to update credentials without launching the client; this mode cannot also declare `hot_switch` or `proxy_launch`. The new `"identity": { "kind": "authenticode", "signers": ["Google LLC"] }` checks the executable's signature and declared signer identities. Use the actual client's signer identities rather than trusting its filename.
  - Extended `wasm.json` `desktop_launch.clients[]` validation to accept `"platform": "linux"` (currently restricted to `"switch_only": true`, `"root": "home"` / `"installation"` locations, `json_file` / `sqlite` credential resources, and `"identity": { "kind": "elf_executable" }` or `"json_product"`).
  - Updated `desktop.launch.check` / `desktop.launch.prepare` host context `platform` field to reflect the selected client's declared platform (`"windows"` or `"linux"`) instead of always `"windows"`.
  - Desktop clients connected to a remote server can now choose whether to switch accounts on the local machine or on the remote server itself (Linux systemd/foreground or Windows interactive desktop/foreground).
- **Effective from**: Windows `switch_only` and `authenticode` declarations are supported upstream since `3.6.2`; Linux declarations since upstream `3.6.3`. This fork adopts both in `3.6.3`; update the corresponding plugin manifests when using the new fields (such as Antigravity `cli` / `cli-linux`).
- **Compatibility & migration**:
  - **Existing plugins declaring only Windows clients (or no `desktop_launch`)**: 100% backward-compatible; no manifest or code changes required.
  - **New Windows declarations on an older host**: The old declaration parser rejects the unknown `switch_only` field or `authenticode` identity type during installation/loading. Upgrade the host before the plugin. Existing plugins omitting `switch_only` retain `false`; existing `json_product` / `pe_product` identities remain valid. `desktop.launch.v1`, `protocol: 1`, and `abi: 1` are unchanged.
  - **Plugins declaring `"platform": "linux"` on an older host**: Rejected by `desktop_launch` manifest validation at load time — upgrade the Agent2API host before installing a plugin that adds Linux `desktop_launch` clients.

### After `3.6.2-beta.2` — Official Antigravity ACP Host Capability (`antigravity.acp.v1`)

- **What changed**:
  - Added provider-restricted host capability `antigravity.acp.v1` (exclusive to the official `antigravity` provider; requires `accounts.cas.v1`, `chat.stream.v1`, `catalog.v1`, `login.forms.v1`) and matching `agent2api_wasm_sdk::antigravity_acp` helpers.
  - The official Antigravity WASM plugin now delegates chat streaming, client tool calls (via the host's built-in loopback MCP bridge), model listing, usage/quota queries, token refresh, and official login (`agy acp --login`) to the verified, unmodified official `agy` CLI with per-account isolated `--gemini_dir` directories, dropping direct CloudCode reverse-proxy origins (`origins: []`) and direct image generation/editing while seamlessly reusing stored OAuth credentials.
  - Unchanged: `pack.json` / `wasm.json` formats, `protocol: 1`, `abi: 1`, package size caps, and all generic host capabilities.
- **Effective from**: Upstream host `3.6.2`; this fork `3.6.3`. Rebuild the Antigravity plugin with an `agent2api-wasm-sdk` containing the `antigravity_acp` module.
- **Compatibility & migration**:
  - **Existing third-party and other official plugins**: 100% backward-compatible; no manifest, code, or build changes needed. Third-party plugins must not declare `antigravity.acp.v1` (rejected by host allowlist).
  - **New Antigravity plugin on an older host**: Rejected at load time because `antigravity.acp.v1` is unknown — update the Agent2API host before updating the Antigravity plugin. Stored Antigravity accounts are reused automatically; if Google enforces the `aicode` OAuth scope on a legacy 6-scope token (`antigravity_scope_relogin`), re-signing in once upgrades the credential.

### After `3.6.2-beta.2` — Unified `community-plugins.json` & `schemaVersion: 2` Custom Sources

- **What changed**: Community auto-discovery (`#agent2api-plugin`) and Custom Plugin Sources now support all three plugin categories (`agent`/`web`, `scheduled_task`, `local_collector`) via `community-plugins.json` (`schemaVersion: 2`). Legacy `community-wasm.json` (`schemaVersion: 1`) continues serving provider-only plugins for older clients.
- **Effective from**: Upstream host `3.6.2-beta.3`; this fork `3.6.3`.
- **Compatibility & migration**: 100% backward-compatible for all provider plugins (`protocol: 1`, `abi: 1`) and existing `schemaVersion: 1` custom sources; no changes required for provider repositories or builds.

### 2026-11 — Single message limit raised from 16 MiB to 128 MiB

- **What changed**
  - Host ↔ plugin single message cap: 16 MiB → **128 MiB** (inbound request, plugin output, plugin→host calls, host replies).
  - `agent2api-wasm-sdk`: own cap raised to 128 MiB, auto-resource body cap 64 → 128 MiB, and a new `a2a_message_limit` export (generated by `sdk::export_provider!`).
  - Host: per-call resource pool 96 → 128 MiB; instance memory and compute budget now scale with the inbound message (memory up to 1 GiB, fuel up to 64e9) so large messages are processed instead of failing with a resource error.
  - Official plugins: transport guards that were derived from the old 16 MiB cap now reference `agent2api_wasm_sdk::MAX_MESSAGE`.
  - Unchanged: `pack.json` / `wasm.json` formats, ABI (`1`), the `requires` capability list, package size caps (ZIP 24 MiB / `.wasm` 16 MiB), image generation/edit entry limits, the CatPaw fixed-turn protocol budgets, and the DeepSeek web inbound image channel (32 MiB per image / 64 MiB total).
- **Effective from**: Upstream host `3.6.2-beta.1`; this fork `3.6.3`. Plugins need an `agent2api-wasm-sdk` with the automatically generated `a2a_message_limit` export to use the 128 MiB cap.
- **Compatibility**
  - Old plugin + new host: unchanged behavior at 16 MiB. Larger requests are rejected before entering the instance with HTTP 413 / `plugin_request_too_large` and a message telling the user to update the plugin.
  - New plugin + old host: unchanged behavior. The old host ignores the extra export and keeps enforcing its own 16 MiB cap.
- **Migration**: rebuild against the updated `agent2api-wasm-sdk`; no code changes are required and `a2a_message_limit` must not be hand-written. Derive your own transport guards from `agent2api_wasm_sdk::MAX_MESSAGE` instead of hard-coding 14/16 MiB, and keep sending large bodies through `resources.v1` chunking (the SDK switches automatically above 1 MiB).
