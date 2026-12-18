//! Opt-in text protocol selection using actual, complete HTTP rejection evidence.

use std::sync::Arc;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::server::core::account_store::{custom_accounts::CustomCredential, AccountStore};
use crate::server::core::custom_providers;
use crate::server::core::upstream::request::UpstreamErrorDetail;
use crate::server::errors::GatewayError;

const TEXT_PROTOCOLS: &[&str] = &["chat_completions", "responses", "anthropic", "gemini"];

pub(super) struct Selection {
    provider: Value,
    account: Option<Arc<Value>>,
    credential: Option<Vec<u8>>,
    protocols: Vec<String>,
    index: usize,
    pub(super) rejected: bool,
    recovering: bool,
}

impl Selection {
    #[cfg(test)]
    pub(super) fn manual(protocol: &str) -> Self {
        Self { provider: Value::Null, account: None, credential: None,
            protocols: vec![protocol.to_string()], index: 0, rejected: false, recovering: false }
    }

    pub(super) fn new(provider: Value, store: &AccountStore, account_id: &str, model: &str) -> Self {
        let initial = custom_providers::effective_protocol_of_provider(&provider, Some(model));
        let mut protocols = vec![initial.clone()];
        if provider.get("autoDetectProtocol") == Some(&Value::Bool(true))
            && TEXT_PROTOCOLS.contains(&initial.as_str())
            && custom_providers::explicit_model_protocol(&provider, model).is_none()
        {
            protocols.extend(TEXT_PROTOCOLS.iter().filter(|protocol| **protocol != initial).map(|protocol| (*protocol).to_string()));
        }
        Self { provider, account: store.route_account(account_id), credential: None, protocols, index: 0, rejected: false, recovering: false }
    }

    pub(super) fn protocol(&self) -> &str { &self.protocols[self.index] }
    pub(super) fn automatic(&self) -> bool { self.protocols.len() > 1 }
    pub(super) fn switched(&self) -> bool { self.index > 0 }
    pub(super) fn has_next(&self) -> bool { self.index + 1 < self.protocols.len() }
    pub(super) fn next_protocol(&self) -> &str { &self.protocols[self.index + 1] }
    pub(super) fn advance(&mut self) { self.index += 1; self.rejected = false; }
    pub(super) fn recover(&mut self) { self.recovering = true; }

    pub(super) fn verify(&self, provider: &Value, store: &AccountStore, account_id: &str) -> Result<(), GatewayError> {
        if (self.automatic() || self.recovering) && (provider != &self.provider || store.route_account(account_id) != self.account) {
            let mut error = GatewayError::with_status(409, "渠道或账号配置已改变，未重发请求")
                .with_code("auto_protocol_configuration_changed");
            error.retry_forbidden = self.recovering;
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn verify_credential(&mut self, fingerprint: Vec<u8>) -> Result<(), GatewayError> {
        if (self.automatic() || self.recovering) && self.credential.as_ref().is_some_and(|previous| previous != &fingerprint) {
            let mut error = GatewayError::with_status(409, "渠道账号凭证或出口已改变，未重发请求")
                .with_code("auto_protocol_configuration_changed");
            error.retry_forbidden = self.recovering;
            return Err(error);
        }
        self.credential = Some(fingerprint);
        Ok(())
    }

    pub(super) fn observe_rejection(&mut self, status: u16, detail: &UpstreamErrorDetail) {
        self.rejected = self.automatic() && endpoint_rejected(status, detail);
    }
}

/// Read configured credentials and proxy without advancing a rotating proxy cursor.
pub(super) fn credential(store: &AccountStore, account_id: &str,
    pinned_proxy: Option<crate::server::core::proxies::ResolvedProxy>) -> Option<(CustomCredential, Vec<u8>)> {
    let guard = store.guard();
    let record = store.record_by_id(&guard, account_id)?;
    let fields = record.fields();
    let raw_proxy = record.proxy();
    let api_key = fields.get("apiKey").and_then(Value::as_str).unwrap_or("").to_string();
    let base_url_override = fields.get("baseUrl").and_then(Value::as_str).filter(|value| !value.is_empty()).map(str::to_string);
    let user_agent = fields.get("userAgent").and_then(Value::as_str).unwrap_or("").to_string();
    let fingerprint = Sha256::digest(serde_json::to_vec(&(&api_key, &base_url_override, &raw_proxy,
        record.no_auth(), &user_agent)).ok()?).to_vec();
    let credential = CustomCredential {
        account_id: record.id().to_string(), account_name: record.name(), api_key, no_auth: record.no_auth(),
        base_url_override, proxy: pinned_proxy, proxy_unavailable: false,
        proxy_direct: crate::server::core::proxies::is_direct_config(Some(&raw_proxy)), proxy_error: None, user_agent,
        key_group: fields.get("keyGroup").cloned(),
    };
    Some((credential, fingerprint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_endpoint_rejections_allow_another_protocol() {
        for (status, message, allowed) in [(503, "No available channel for model gpt-6.1-sol", true),
            (503, "暂无可用渠道", true), (400, "Model does not support this protocol", true),
            (400, "not supported in /v1/chat/completions", true), (401, "No available channel", false),
            (429, "No available channel", false), (503, "temporarily overloaded", false),
            (400, "invalid request field", false), (503, "", false), (200, "wrong endpoint", false)] {
            let detail = UpstreamErrorDetail { code: None, message: message.to_string(), payload: None };
            assert_eq!(endpoint_rejected(status, &detail), allowed, "{status} {message}");
        }
        let content = UpstreamErrorDetail { code: None, message: "No available channel".into(),
            payload: Some(serde_json::json!({"error":{"code":"content_policy_violation"}})) };
        assert!(!endpoint_rejected(503, &content));
    }
}

fn endpoint_rejected(status: u16, detail: &UpstreamErrorDetail) -> bool {
    if !matches!(status, 400 | 404 | 405 | 415 | 422 | 501 | 503) || detail.message.is_empty() { return false; }
    let code = detail.payload.as_ref().and_then(|body| body.pointer("/error/code").and_then(Value::as_str).or_else(|| body.pointer("/error/type").and_then(Value::as_str))
        .or_else(|| body.get("code").and_then(Value::as_str)).or_else(|| body.get("type").and_then(Value::as_str))).unwrap_or("").to_ascii_lowercase();
    let message = detail.message.to_ascii_lowercase();
    if ["content_policy", "content_filter", "content_blocked", "invalid_api_key", "authentication", "rate_limit", "insufficient_quota",
        "content policy", "content blocked", "invalid api key", "rate limit", "insufficient quota", "invalid request field"]
        .iter().any(|reason| code.contains(reason) || message.contains(reason)) { return false; }
    matches!(code.as_str(), "unsupported_endpoint" | "endpoint_not_found" | "invalid_endpoint" | "wrong_endpoint" | "no_available_channel")
        || matches!(status, 404 | 503) && ["no available channel", "无可用渠道", "没有可用渠道"]
            .iter().any(|phrase| message.contains(phrase))
        || message.contains("wrong endpoint")
        || message.contains("unsupported endpoint")
        || message.contains("endpoint is not supported")
        || message.contains("endpoint not found")
        || status < 500 && ["not a chat model", "not supported in /v1/chat/completions", "not supported in the v1/chat/completions",
            "not supported in /v1/responses", "only supported in /v1/responses", "requires responses",
            "unsupported_api_for_model", "is not supported for format", "does not support this protocol",
            "不支持 /v1/chat/completions 接口", "不支持 /v1/responses 接口"]
            .iter().any(|phrase| message.contains(phrase))
}
