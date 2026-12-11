//! Xingchi host request plugin: session-header recovery without persisted conversation state.
//!
//! The host plugin selects accounts and authorizes remapping its configured session header.
//! A stable client session identity and a self-contained history are also required.
//! The map is bounded, credential-scoped and rotates the failed generation atomically.
//! Activation additionally requires the exact Xingchi Responses endpoint.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use axum::http::{HeaderMap, HeaderName};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::server::core::upstream::{error_policy, RetryBudget};
use crate::server::core::upstream::usage::RequestTelemetry;
use crate::server::errors::GatewayError;
use crate::server::logging;

const TURN_LIMIT: &str = "session_turn_limit_exceeded";
const MAX_ENTRIES: usize = 4096;
const TTL_MS: i64 = 30 * 60_000;

pub(crate) fn validate_config(value: &Value) -> Result<(), String> {
    if value.is_null() { return Ok(()); }
    let object = value.as_object().ok_or("sessionRecovery 必须是对象")?;
    if object.keys().any(|key| !matches!(key.as_str(), "enabled" | "headerName" | "maxAttempts")) {
        return Err("sessionRecovery 含未知字段".into());
    }
    if object.get("enabled").is_some_and(|v| !v.is_boolean()) {
        return Err("sessionRecovery.enabled 必须是布尔值".into());
    }
    if object.get("maxAttempts").is_some_and(|v| v.as_u64() != Some(1)) {
        return Err("sessionRecovery.maxAttempts 只能为 1".into());
    }
    let enabled = object.get("enabled") == Some(&Value::Bool(true));
    if !enabled && !object.contains_key("headerName") { return Ok(()); }
    let name = object.get("headerName").and_then(Value::as_str)
        .ok_or("启用 sessionRecovery 时必须指定 headerName")?;
    let lower = name.to_ascii_lowercase();
    if name.is_empty() || name.len() > 128 || HeaderName::from_bytes(name.as_bytes()).is_err()
        || matches!(lower.as_str(), "authorization" | "proxy-authorization" | "x-api-key" | "api-key"
            | "x-goog-api-key" | "cookie" | "set-cookie" | "host" | "connection" | "upgrade"
            | "content-length" | "transfer-encoding" | "content-type" | "accept" | "user-agent"
            | "forwarded" | "te" | "trailer" | "expect" | "keep-alive")
        || lower.starts_with("x-forwarded-") || lower.starts_with("sec-") || lower.starts_with("proxy-")
    {
        return Err("sessionRecovery.headerName 必须是会话标识头，不能改写凭证或传输头".into());
    }
    Ok(())
}

#[derive(Clone)]
struct Entry {
    key: String,
    id: String,
    generation: u64,
    at: i64,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<String, Entry>,
    generation: u64,
}

impl Cache {
    fn resolve(&mut self, key: String, now: i64) -> Entry {
        self.entries.retain(|_, entry| now >= entry.at && now.saturating_sub(entry.at) < TTL_MS);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.at = now;
            return entry.clone();
        }
        if self.entries.len() >= MAX_ENTRIES {
            if let Some(oldest) = self.entries.values().min_by_key(|entry| entry.at).map(|entry| entry.key.clone()) {
                self.entries.remove(&oldest);
            }
        }
        self.generation = self.generation.wrapping_add(1);
        let entry = Entry { key: key.clone(), id: crate::server::core::upstream::new_recovery_session_id(), generation: self.generation, at: now };
        self.entries.insert(key, entry.clone());
        entry
    }

    fn rotate(&mut self, failed: &Entry, now: i64) -> Option<Entry> {
        let current = self.entries.get_mut(&failed.key)?;
        if now < current.at || now.saturating_sub(current.at) >= TTL_MS { return None; }
        if current.generation == failed.generation && current.id == failed.id {
            self.generation = self.generation.wrapping_add(1);
            current.id = crate::server::core::upstream::new_recovery_session_id();
            current.generation = self.generation;
        }
        // A concurrent request already rotated this failed generation. Reuse it.
        current.at = now;
        Some(current.clone())
    }
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

pub(super) struct Attempt {
    header: String,
    provider: String,
    entry: Entry,
    used: bool,
}

impl Attempt {
    pub(super) fn prepare(config: &Value, provider_id: &str, account_id: &str, headers: &HeaderMap, body: &Value, endpoint: &str) -> Option<Self> {
        if !target_allowed(endpoint) || !eligible_client(headers) || !self_contained(body) { return None; }
        if config["enabled"] != true || validate_config(config).is_err() { return None; }
        let header = config["headerName"].as_str()?.to_ascii_lowercase();
        let explicit = headers.get(&header).and_then(|value| value.to_str().ok()).map(str::to_string)
            .filter(|value| !value.is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control));
        let client_session = explicit.unwrap_or_else(|| crate::server::core::upstream::plugin_session_id(headers, body));
        if client_session.is_empty() { return None; }
        let mut scope = Sha256::new();
        for value in [provider_id, account_id, &header, &client_session] {
            scope.update(value.len().to_le_bytes()); scope.update(value.as_bytes());
        }
        for name in ["authorization", "x-api-key", "x-goog-api-key", "x-client-id"] {
            scope.update(name.as_bytes());
            if let Some(value) = headers.get(name) { scope.update(value.as_bytes()); }
            scope.update([0]);
        }
        if let Some(user) = body.get("user") { scope.update(user.to_string().as_bytes()); }
        let key = format!("{:x}", scope.finalize());
        let entry = cache().lock().ok()?.resolve(key, logging::now_ms());
        Some(Self { header, provider: provider_id.into(), entry, used: false })
    }

    pub(super) fn apply(&self, headers: &mut Vec<(String, String)>, body: &mut Value) {
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case(&self.header));
        headers.push((self.header.clone(), self.entry.id.clone()));
        // 星驰按 Responses 请求体里的 `prompt_cache_key` 计会话轮次；只换会话头
        // 不会改变它，重发时必须同时换掉这个键（它是客户端带来的会话键）。
        if body.is_object() {
            body["prompt_cache_key"] = Value::String(self.entry.id.clone());
        }
        // 星驰真正用来判定「105 轮」的是 input 里累计的助手轮次，而不是会话键；
        // 换键只能换掉缓存命名空间，轮次照算。重发时保留 system/developer 与
        // 最近若干轮，丢掉中间历史 —— 既保留客户端识别（系统提示词），又把
        // 输入里的助手轮次降回上限以内。
        if self.used {
            compact_input(body);
        }
    }

    pub(super) fn matches(&self, config: &Value) -> bool {
        config["enabled"] == true && validate_config(config).is_ok()
            && config["headerName"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(&self.header))
    }

    pub(super) fn attach_policy(&self, error: &mut GatewayError, budget: &RetryBudget) {
        if turn_limit(error) {
            error_policy::attach(error, &self.decision(error, budget));
        }
    }

    fn decision(&self, error: &GatewayError, budget: &RetryBudget) -> error_policy::ErrorDecision {
        use crate::server::config::error_policy::{CooldownMode, CooldownScope, ErrorAction, ErrorKind, ErrorRule, PluginErrorClassification, PluginErrorRule};
        use crate::server::core::providers::adapter::UpstreamErrorClass;
        let base = error.routing_error.clone().unwrap_or_else(|| {
            error_policy::for_error_with(&budget.policy, &self.provider, &budget.model, error, error.retry_forbidden)
        });
        if base.hard_stop || error.retry_forbidden
            || base.action == ErrorAction::ReturnError && (budget.policy.configured || budget.policy.legacy)
        { return base; }
        let mut declared = crate::server::core::plugin_host::error_rules::for_provider(&self.provider);
        declared.classifications.push(PluginErrorClassification {
            kind: ErrorKind::BadRequest, statuses: vec![400], codes: vec![TURN_LIMIT.into()],
            scope: Some(CooldownScope::Model), hard_stop: false,
        });
        declared.rules.push(PluginErrorRule {
            rule: ErrorRule {
                id: "xingchi-session-handoff:session-turn-limit".into(), name: "星驰单会话轮次上限".into(),
                kind: ErrorKind::BadRequest, extra_kinds: Vec::new(), statuses: vec![400], code: TURN_LIMIT.into(), provider: self.provider.clone(),
                model: String::new(), enabled: true, action: ErrorAction::RetryThenSwitch, cooldown: CooldownMode::None,
                fallback_seconds: 1, exponential: false, fallback_cap_seconds: 1, scope: CooldownScope::Model,
                resends: None, interval_seconds: None,
            },
            plugin_rule_id: "session-turn-limit".into(), reason: "星驰续接插件仅在完整历史、输出前及统一预算内轮换已确认的会话头".into(),
        });
        let class = error.conversation_class.clone().unwrap_or_else(|| UpstreamErrorClass::Fatal {
            status: error.status_code as u16, message: error.message.clone(), upstream_code: error.upstream_code,
        });
        let mut detail = serde_json::json!({"code":TURN_LIMIT});
        if let Some(reset) = base.reset_at { detail["resetAt"] = reset.into(); }
        error_policy::decide_with_declared(&budget.policy, &declared, &self.provider, &budget.model,
            &class, error.status_code as u16, &detail, false, false)
    }

    pub(super) fn next(&self, body: &Value, error: &GatewayError, telemetry: &Arc<RequestTelemetry>, budget: &mut RetryBudget) -> Option<(Self, u64)> {
        if self.used || !turn_limit(error) || error.retry_forbidden || !self_contained(body)
            || telemetry.is_cancelled() || telemetry.response_started() || telemetry.replay_guard().blocked()
        { return None; }
        let decision = self.decision(error, budget);
        if !decision.retries() { return None; }
        let delay = decision.retry_delay(0);
        if !budget.can_recover(delay) { return None; }
        let mut cache = cache().lock().ok()?;
        // Do not change the shared mapping unless this retry is actually allowed.
        let current = cache.entries.get(&self.entry.key)?;
        let now = logging::now_ms();
        if now < current.at || now.saturating_sub(current.at) >= TTL_MS { return None; }
        if !telemetry.try_claim_session_recovery() || !budget.take_recovery(delay) { return None; }
        let entry = cache.rotate(&self.entry, now)?;
        Some((Self { header: self.header.clone(), provider: self.provider.clone(), entry, used: true }, delay))
    }
}

/// 星驰的轮次上限按 `input` 里累计的助手轮次计；重发时保留系统提示词与最近
/// 若干轮，丢掉中间历史。输入很短（<= 24 项）时不动，避免破坏正常请求。
fn compact_input(body: &mut Value) {
    const KEEP_TAIL: usize = 16;
    const MIN_ITEMS: usize = 24;
    let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) else { return };
    if input.len() <= MIN_ITEMS { return; }
    let mut system = Vec::new();
    let mut rest = Vec::new();
    for item in input.iter() {
        if matches!(item.get("role").and_then(Value::as_str), Some("system" | "developer")) {
            system.push(item.clone());
        } else {
            rest.push(item.clone());
        }
    }
    let mut tail: Vec<Value> = rest.into_iter().rev().take(KEEP_TAIL).collect();
    tail.reverse();
    // 丢掉被截断的 function_call 对应的孤立输出，以及开头的助手/工具项，
    // 让重发历史从一条用户消息开始。
    while let Some(first) = tail.first() {
        let role = first.get("role").and_then(Value::as_str).unwrap_or("");
        let kind = first.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "function_call_output" || matches!(role, "assistant" | "tool") {
            tail.remove(0);
        } else {
            break;
        }
    }
    if tail.is_empty() { return; }
    system.extend(tail);
    *input = system;
}

/// Builtin evidence never follows reporting overrides. Missing client branding
/// may use the explicit gateway compatibility contract, not guessed UA names.
fn eligible_client(headers: &HeaderMap) -> bool {
    use crate::server::core::client;
    let (_, evidence) = client::identify(client::ClientEvidence::capture(headers), &client::ClientSettings::default());
    if evidence.method == "ambiguous" || evidence.user_agent_truncated || !evidence.invalid_headers.is_empty() { return false; }
    if matches!(evidence.method.as_str(), "builtin_ua" | "builtin_header") {
        return matches!(evidence.client_id.as_str(), "claude-code" | "codex" | "zcode" | "github-copilot"
            | "dsh" | "hermes" | "cline" | "cursor" | "opencode" | "workbuddy");
    }
    let ua = evidence.user_agent.trim().to_ascii_lowercase();
    // Pinned public outbound source: Roo-Code b867ec9145750d0ae1ff7f02d35406e9bf2a0b16,
    // src/api/providers/openai-native.ts; kilocode 06645885fbf95283e43095ee46ba9e4ce0b9093a,
    // packages/opencode/src/kilocode/const.ts. These are actual sent product names.
    if ["roo-code/", "kilo-code/", "pi/", "omp/"].iter().any(|product| ua.strip_prefix(*product).is_some_and(|version| !version.is_empty())) { return true; }
    if ["openai/", "anthropic/", "curl/", "wget/", "mozilla/", "python-httpx/", "python-requests/",
        "node-fetch/", "undici/", "axios/", "go-http-client/", "reqwest/"].iter().any(|product| ua.starts_with(*product)) {
        return false;
    }
    // Explicit configuration from a named coding client. This is a gateway
    // compatibility header, not a claim that these programs send it by default.
    let mut declarations = headers.get_all("x-client-id").iter();
    let Some(declaration) = declarations.next().and_then(|value| value.to_str().ok()) else { return false; };
    declarations.next().is_none() && matches!(declaration, "qoder" | "minis" | "pi" | "omp" | "kilo" | "roo" | "trae" | "grok-cli")
}

/// Host plugin scope is an exact origin and Responses endpoint, not a host substring.
pub(crate) fn target_allowed(endpoint: &str) -> bool {
    crate::server::core::request_plugins::xingchi::accepts_endpoint(endpoint)
}

fn turn_limit(error: &GatewayError) -> bool {
    if error.status_code != 400 { return false; }
    let text = error.message.to_ascii_lowercase();
    error.code.as_deref() == Some(TURN_LIMIT)
        || error.plugin_metadata.as_ref().and_then(|metadata| metadata.provider_code.as_deref()) == Some(TURN_LIMIT)
        || text.contains(TURN_LIMIT)
        || (text.contains("model turns") && (text.contains("reached") || text.contains("limit")))
        || (error.message.contains("达到上限") && error.message.contains('轮'))
}

fn self_contained(body: &Value) -> bool {
    if ["previous_response_id", "conversation", "prompt"].iter().any(|key| {
        body.get(key).is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
    }) || body["background"] == true { return false; }
    let mut calls = HashSet::new();
    if let Some(input) = body["input"].as_array() {
        for item in input {
            match item["type"].as_str() {
                Some("item_reference") => return false,
                Some("function_call") => { if let Some(id) = item["call_id"].as_str() { calls.insert(id.to_string()); } }
                Some("function_call_output") if !item["call_id"].as_str().is_some_and(|id| calls.contains(id)) => return false,
                _ => {}
            }
        }
        return !input.is_empty();
    }
    if let Some(input) = body["input"].as_str() { return !input.is_empty(); }
    if let Some(messages) = body["messages"].as_array() {
        for message in messages {
            if message["role"] == "tool" && !message["tool_call_id"].as_str().is_some_and(|id| calls.contains(id)) { return false; }
            if let Some(tools) = message["tool_calls"].as_array() {
                for tool in tools { if let Some(id) = tool["id"].as_str() { calls.insert(id.to_string()); } }
            }
            if let Some(blocks) = message["content"].as_array() {
                for block in blocks {
                    if block["type"] == "tool_use" { if let Some(id) = block["id"].as_str() { calls.insert(id.to_string()); } }
                    if block["type"] == "tool_result" && !block["tool_use_id"].as_str().is_some_and(|id| calls.contains(id)) { return false; }
                }
            }
        }
        return !messages.is_empty();
    }
    if let Some(contents) = body["contents"].as_array() {
        for content in contents {
            if let Some(parts) = content["parts"].as_array() {
                for part in parts {
                    if let Some(name) = part.pointer("/functionCall/name").and_then(Value::as_str) { calls.insert(name.to_string()); }
                    if let Some(name) = part.pointer("/functionResponse/name").and_then(Value::as_str) {
                        if !calls.contains(name) { return false; }
                    }
                }
            }
        }
        return !contents.is_empty();
    }
    false
}

/// Reuse the native Responses prefix guard for translated Xingchi Responses too.
/// Raw capture happens on the original source, including refused prefixes; the
/// downstream translator must disable its own capture to avoid duplicate bytes.
pub(super) async fn preflight(response: reqwest::Response, telemetry: &Arc<RequestTelemetry>) -> Result<reqwest::Response, GatewayError> {
    use futures::StreamExt;
    use crate::server::core::upstream::{cancellation, native, stall};
    let status = response.status();
    let headers = response.headers().clone();
    let reset = crate::server::core::upstream::retry_after::reset_at(&headers);
    let capture = telemetry.capture();
    if let Some(capture) = &capture { capture.attach_response(status.as_u16(), &headers); }
    let source = response.bytes_stream().map(move |chunk| {
        chunk.map(|bytes| {
            if let Some(capture) = &capture { capture.push(&bytes); }
            bytes
        }).map_err(|error| std::io::Error::other(crate::server::core::egress::describe_error_detail(&error)))
    }).boxed();
    let timeouts = crate::server::config::timeout_settings();
    let source = stall::idle_guard(source, std::time::Duration::from_millis(timeouts.stream_idle_ms()));
    let source = cancellation::cancellable(source, telemetry.cancel_token());
    let source = native::responses_start::check(source, status.as_u16(), reset,
        std::time::Duration::from_millis(timeouts.headers_ms())).await?;
    // The preflight returned bytes beyond a discardable prelude. Even when the
    // translated parser later reports an error, this submission cannot restart.
    telemetry.note_transport_frame();
    let mut rebuilt = axum::http::Response::new(reqwest::Body::wrap_stream(source));
    *rebuilt.status_mut() = status;
    *rebuilt.headers_mut() = headers;
    Ok(reqwest::Response::from(rebuilt))
}

#[cfg(test)]
mod tests;
