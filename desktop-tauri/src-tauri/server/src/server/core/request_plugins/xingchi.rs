use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rquickjs::{Context, Function, Runtime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::server::{config, errors::GatewayError, logging};
use crate::server::core::upstream::usage::RequestTelemetry;

pub const ID: &str = "xingchi-session-handoff";
pub const KEY: &str = "xingchiSessionRecoveryPlugin";
pub const SOURCE: &str = "https://github.com/q80480305/xingchi-turn-guard";
pub const SOURCE_REVISION: &str = "30bcbcadda9373ce6117608cc4834d90439ecaed";
const SCRIPT: &str = include_str!("turn_guard_assets/turn-guard.middleware.js");
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContextLimit { Turns, Tokens }

pub(crate) fn context_limit(error: &GatewayError) -> Option<ContextLimit> {
    if !matches!(error.status_code, 400 | 413)
        || matches!(error.code.as_deref(), Some("bad_params" | "invalid_prompt" | "web_tools_invalid_request"))
    { return None; }
    let message: String = error.message.chars().take(4096).collect::<String>().to_lowercase();
    if matches!(error.code.as_deref(), Some("conversation_turn_limit_exceeded" | "model_turn_limit_exceeded"))
        || message.contains("this conversation has reached") && message.contains("model turns")
        || message.contains("会话") && message.contains("轮")
            && (message.contains("达到上限") || message.contains("超过上限")) && message.contains("/compact")
    { return Some(ContextLimit::Turns); }
    if matches!(error.code.as_deref(), Some("context_length_exceeded" | "context_window_exceeded" | "model_context_window_exceeded"))
        || message.contains("context window") && (message.contains("exceed") || message.contains("too long"))
        || message.contains("会话") && message.contains("token")
            && (message.contains("上限") || message.contains("超过") || message.contains("超出"))
        || message.contains("上下文") && (message.contains("超过") || message.contains("超出"))
    { return Some(ContextLimit::Tokens); }
    None
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub account_ids: Vec<String>,
    pub token_account_ids: Vec<String>,
    pub mode: String,
    pub max_turns: u32,
    pub keep_recent_turns: u32,
    pub handoff_keep_turns: u32,
    pub turn_guard_enabled: bool,
    pub open_minds_enabled: bool,
    pub open_minds_token_budget: u32,
    pub open_minds_fold_step: u32,
    pub rotate_cache_key: bool,
    pub max_digest_chars: u32,
    pub log_compactions: bool,
    // Retain old saved fields so upgrades keep selected accounts and the switch.
    pub header_name: String,
    pub max_attempts: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false, account_ids: Vec::new(), token_account_ids: Vec::new(),
            mode: "checkpoint".into(), max_turns: 85, keep_recent_turns: 30,
            handoff_keep_turns: 12, turn_guard_enabled: true, open_minds_enabled: true,
            open_minds_token_budget: 260_000, open_minds_fold_step: 50_000,
            rotate_cache_key: true, max_digest_chars: 18_000, log_compactions: true,
            header_name: "session_id".into(), max_attempts: 1,
        }
    }
}

pub fn revision(raw: &Value) -> String { format!("{:x}", Sha256::digest(raw.to_string().as_bytes())) }
pub fn raw() -> Value { config::request_plugin_raw() }
pub fn current() -> Settings { serde_json::from_value(raw()).unwrap_or_default() }

pub fn descriptor() -> Value {
    json!({"id":ID,"name":"星驰会话续接 · 百轮守护",
        "description":"使用百轮守护原始算法按轮数和预估 token 折叠历史，会话上限错误可触发压缩恢复重试。",
        "runtime":"host","builtin":true,"enabled":current().enabled,
        "sourceUrl":SOURCE,"sourceRevision":SOURCE_REVISION,"sourceVersion":"1.2.0",
        "protocols":["responses","chat_completions","anthropic"]})
}

pub fn validate(settings: &Settings, allowed: &[String]) -> Result<(), GatewayError> {
    if settings.max_attempts != 1 || !["session_id", "session-id", "x-conversation-id"].contains(&settings.header_name.as_str()) {
        return Err(GatewayError::bad_request("旧版会话字段格式无效"));
    }
    if settings.account_ids.len() > 512 || settings.account_ids.iter().any(|id| !allowed.contains(id)) {
        return Err(GatewayError::bad_request("请选择已添加且使用兼容协议的账号"));
    }
    if settings.enabled && settings.account_ids.is_empty() {
        return Err(GatewayError::bad_request("请选择至少一个现有账号"));
    }
    if settings.token_account_ids.iter().any(|id| !settings.account_ids.contains(id)) {
        return Err(GatewayError::bad_request("token 压缩账号必须包含在适用账号中"));
    }
    if !["checkpoint", "handoff", "paused"].contains(&settings.mode.as_str())
        || !(20..=98).contains(&settings.max_turns)
        || !(4..=settings.max_turns - 5).contains(&settings.keep_recent_turns)
        || !(4..=settings.max_turns - 5).contains(&settings.handoff_keep_turns)
        || !(100_000..=300_000).contains(&settings.open_minds_token_budget)
        || !(10_000..=80_000).contains(&settings.open_minds_fold_step)
        || !(2_000..=60_000).contains(&settings.max_digest_chars)
    {
        return Err(GatewayError::bad_request("百轮守护参数超出支持范围"));
    }
    Ok(())
}

pub fn save(mut settings: Settings, expected: &str) -> Result<(), GatewayError> {
    settings.account_ids.sort();
    settings.account_ids.dedup();
    settings.token_account_ids.sort();
    settings.token_account_ids.dedup();
    let value = serde_json::to_value(settings).map_err(|_| GatewayError::new("百轮守护配置序列化失败"))?;
    config::try_update_raw_field(KEY, |stored| {
        if revision(stored) != expected { return Err(GatewayError::with_status(409,"插件配置已变化，请重新读取后保存")); }
        *stored = value;
        Ok(())
    }, || GatewayError::new("插件配置未能保存，原配置已保留"))
}

fn options(settings: &Settings, provider: &str, account: &str) -> Value {
    let mut value = serde_json::to_value(settings).unwrap_or(Value::Null);
    // Agent2API routes to actual account IDs. The original middleware still
    // matches the final provider, with the chosen account's strategy projected.
    value["providers"] = json!([provider]);
    value["hostPatterns"] = json!([]);
    value["tokenProviders"] = if settings.token_account_ids.iter().any(|id| id == account) { json!([provider]) } else { json!([]) };
    value
}

fn execute(body: Value, context: Value, cancel: Option<Arc<crate::server::core::upstream::cancellation::CancelToken>>) -> Result<Value, GatewayError> {
    let run = || -> Result<String, rquickjs::Error> {
        let runtime = Runtime::new()?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(1024 * 1024);
        let deadline = Instant::now() + Duration::from_secs(2);
        runtime.set_interrupt_handler(Some(Box::new(move || {
            Instant::now() >= deadline || cancel.as_ref().is_some_and(|token| token.is_cancelled())
        })));
        let js = Context::full(&runtime)?;
        js.with(|ctx| {
            ctx.eval::<(), _>("globalThis.console={log:()=>{}};")?;
            ctx.eval::<(), _>(SCRIPT.replace("export function onProvider", "function onProvider"))?;
            ctx.eval::<(), _>(r#"globalThis.runGuard = function(body, context) {
                const logs = [];
                console.log = (...args) => { if (logs.length < 8) logs.push(args.join(' ')); };
                const original = JSON.parse(body);
                const scope = JSON.parse(context);
                let updated;
                if (scope.recovery) {
                    const options = resolveOptions(scope.options);
                    const responses = Array.isArray(original.input);
                    if (scope.recovery === 'turns') {
                        const items = responses ? original.input : original.messages;
                        let turns = 0;
                        let previousModel = false;
                        for (const item of items ?? []) {
                            const model = responses ? isResponsesModelItem(item) : item?.role === 'assistant';
                            if (model && !previousModel) turns++;
                            previousModel = model;
                        }
                        if (turns >= options.keepRecentTurns + 5) options.maxTurns = turns - 1;
                        else return JSON.stringify({body: null, logs});
                    } else {
                        if (responses) {
                            options.openMindsTokenBudget = Math.floor(0.65 * Math.min(
                                options.openMindsTokenBudget, estimateTokens(original)));
                            updated = compactResponsesBody(original, options, scope, true);
                        }
                        options.maxTurns = 0;
                    }
                    if (!updated) {
                        if (responses) updated = compactResponsesBody(original, options, scope, false);
                        else if (scope.protocol === 'anthropic') updated = compactAnthropicBody(original, options, scope);
                        else updated = compactChatBody(original, options, scope);
                    }
                } else {
                    const turnScope = { ...scope, options: { ...scope.options, tokenProviders: [] } };
                    const turns = onProvider(original, turnScope);
                    const tokens = scope.options.tokenProviders?.length
                        ? onProvider(turns ?? original, scope) : undefined;
                    updated = tokens ?? turns;
                }
                return JSON.stringify({body: updated ?? null, logs});
            };"#)?;
            let function: Function = ctx.globals().get("runGuard")?;
            function.call((body.to_string(), context.to_string()))
        })
    };
    let raw = run().map_err(|_| {
        let mut error = GatewayError::with_status(503, "百轮守护执行失败或超时，未发送上游请求");
        error.retry_forbidden = true;
        error
    })?;
    serde_json::from_str(&raw).map_err(|_| GatewayError::new("百轮守护返回格式异常"))
}

pub(crate) async fn recover(provider: &str, account: &str, protocol: &str, body: &Value,
    error: &GatewayError, telemetry: &Arc<RequestTelemetry>) -> Result<Option<(Value, String)>, GatewayError> {
    let Some(limit) = context_limit(error) else { return Ok(None); };
    let snapshot = raw();
    let expected = revision(&snapshot);
    let settings: Settings = serde_json::from_value(snapshot).unwrap_or_default();
    if !settings.enabled || settings.mode == "paused" || !settings.account_ids.iter().any(|id| id == account)
        || limit == ContextLimit::Turns && !settings.turn_guard_enabled
        || limit == ContextLimit::Tokens && !settings.open_minds_enabled
        || body.get("previous_response_id").is_some_and(|value| value.as_str().is_some_and(|id| !id.is_empty()))
    { return Ok(None); }
    if telemetry.is_cancelled() { return Err(crate::server::core::upstream::cancellation::cancelled_error()); }
    let recovery = match limit { ContextLimit::Turns => "turns", ContextLimit::Tokens => "tokens" };
    let context = json!({"provider":{"id":provider},"protocol":protocol,"recovery":recovery,
        "options":options(&settings,provider,account)});
    let result = match execute_bounded(body,context,telemetry).await {
        Ok(result) => result,
        Err(error) if !telemetry.is_cancelled() => {
            logging::log("[百轮守护]",&format!("会话上限压缩恢复失败，继续按路由规则处理：{}",error.message));
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    if revision(&raw()) != expected { return Ok(None); }
    let Some(mut updated) = result.get("body").filter(|value| value.is_object()).cloned() else { return Ok(None); };
    if updated == *body { return Ok(None); }
    if settings.rotate_cache_key && (updated.get("input").is_some() || updated.get("prompt_cache_key").is_some()) {
        let identity = json!([provider,account,body]).to_string();
        updated["prompt_cache_key"] = format!("xingchi-recovery-{:x}",Sha256::digest(identity.as_bytes())).into();
    }
    Ok(Some((updated, expected)))
}

async fn execute_bounded(body: &Value, context: Value, telemetry: &RequestTelemetry) -> Result<Value, GatewayError> {
    static LIMIT: OnceLock<Arc<Semaphore>> = OnceLock::new();
    let permits = LIMIT.get_or_init(|| Arc::new(Semaphore::new(2))).clone();
    let cancel = telemetry.cancel_token();
    let acquire = permits.acquire_owned();
    let permit = if let Some(token) = &cancel {
        tokio::select! {
            biased;
            _ = token.cancelled() => return Err(crate::server::core::upstream::cancellation::cancelled_error()),
            permit = acquire => permit,
        }
    } else { acquire.await }.map_err(|_| GatewayError::new("百轮守护不可用"))?;
    let original = body.clone();
    let result = crate::server::core::blocking::run(move || {
        let _permit = permit;
        execute(original,context,cancel)
    }).await??;
    if telemetry.is_cancelled() { return Err(crate::server::core::upstream::cancellation::cancelled_error()); }
    Ok(result)
}

pub(crate) async fn apply(provider: &str, account: &str, endpoint: &str, protocol: &str,
    body: &mut Value, telemetry: &Arc<RequestTelemetry>) -> Result<(), GatewayError> {
    let settings = current();
    if !settings.enabled || !settings.account_ids.iter().any(|id| id == account)
        || !["responses", "chat", "chat_completions", "anthropic"].contains(&protocol)
    { return Ok(()); }
    if telemetry.is_cancelled() { return Err(crate::server::core::upstream::cancellation::cancelled_error()); }
    let context = json!({"provider":{"id":provider,"origin":endpoint},"path":endpoint,
        "protocol":protocol,"options":options(&settings,provider,account)});
    let result = execute_bounded(body,context,telemetry).await?;
    if result["body"].is_object() { *body = result["body"].clone(); }
    if let Some(logs) = result["logs"].as_array() {
        for message in logs.iter().filter_map(Value::as_str) { logging::log("[百轮守护]", message); }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
