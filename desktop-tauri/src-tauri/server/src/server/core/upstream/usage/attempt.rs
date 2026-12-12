use serde_json::Value;

use super::{truncate_chars, ActiveAttempt, LogPhase, RequestTelemetry, TelemetrySnapshot};

pub const MAX_ATTEMPT_DETAILS: usize = 24;
pub const MAX_ATTEMPT_ERROR_CHARS: usize = 200;
pub const MAX_ATTEMPT_ACCOUNT_CHARS: usize = 60;
pub const MAX_ATTEMPT_RETRY_REASON_CHARS: usize = 120;
pub const MAX_ATTEMPT_NOTICE_CHARS: usize = 200;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AttemptDetail {
    pub provider: String,
    #[serde(default)]
    pub account: String,
    #[serde(rename = "accountId", default)]
    pub account_id: String,
    #[serde(rename = "candidateId", default)]
    pub candidate_id: String,
    #[serde(rename = "memberId", default)]
    pub member_id: String,
    #[serde(default)]
    pub model: String,
    #[serde(rename = "responseModels", default)]
    pub response_models: Vec<String>,
    #[serde(rename = "responseModelSource", default)]
    pub response_model_source: String,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub reason: String,
    #[serde(rename = "stickyHit", default)]
    pub sticky_hit: bool,
    #[serde(rename = "startedAt", default)]
    pub started_at: Option<i64>,
    /// 响应头或会话式转发接收结果，不代表流式响应已经结束。
    #[serde(rename = "responseAt", default)]
    pub response_at: Option<i64>,
    #[serde(rename = "finishedAt", default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub status: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub retries: Vec<RetryEvent>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(rename = "bodyBytes", default)]
    pub body_bytes: Option<i64>,
    #[serde(rename = "errorPolicy", default, skip_serializing_if = "Option::is_none")]
    pub error_policy: Option<Value>,
    #[serde(rename = "parallelBatch", default, skip_serializing_if = "Option::is_none")]
    pub parallel_batch: Option<String>,
    #[serde(rename = "parallelOutcome", default, skip_serializing_if = "Option::is_none")]
    pub parallel_outcome: Option<String>,
    #[serde(rename = "proxyMode", default, skip_serializing_if = "Option::is_none")]
    pub proxy_mode: Option<String>,
    #[serde(rename = "proxyLabel", default, skip_serializing_if = "Option::is_none")]
    pub proxy_label: Option<String>,
    #[serde(rename = "proxyAddr", default, skip_serializing_if = "Option::is_none")]
    pub proxy_addr: Option<String>,
}

#[cfg(test)]
mod merged_attempt_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn started_attempt_keeps_queue_facts_dispatch_and_response_model_origins() {
        let telemetry = RequestTelemetry::new();
        telemetry.set_route_decision(json!({"parallel":{"enabled":true},"pickedCandidate":"member\0account"}));
        telemetry.note_local_queue_wait("RPM", 250);
        telemetry.note_attempt(Some("account"), "fixture", "provider");
        telemetry.note_attempt_started("provider", "fixture");
        telemetry.observe_response_model(&json!({"model":"Wire-Model"}), "upstream");
        telemetry.note_attempt_response();
        telemetry.set_route_decision(json!({"pickedCandidate":"member\0account"}));
        let snapshot = telemetry.snapshot();
        let detail = snapshot.attempts_detail.last().unwrap();
        assert_eq!(detail.response_models, ["Wire-Model"]);
        assert_eq!(detail.response_model_source, "upstream");
        assert!(detail.notice.as_deref().unwrap().contains("RPM"));
        assert!(detail.response_at.is_some());
        assert_eq!(snapshot.route.as_ref().unwrap()["parallel"]["enabled"], true);
        assert_eq!(telemetry.active_attempt().unwrap().candidate_id, "member\0account");
        assert!(!telemetry.dispatch_tracker().dispatched());
    }

    #[test]
    fn bounded_attempt_details_keep_tracking_the_actual_latest_dispatch() {
        let telemetry = RequestTelemetry::new();
        for index in 0..=MAX_ATTEMPT_DETAILS {
            telemetry.set_route_decision(json!({"pickedCandidate":format!("candidate-{index}")}));
            telemetry.note_attempt(Some("account"), "fixture", "provider");
            telemetry.note_attempt_started("provider", "fixture");
        }
        assert_eq!(telemetry.snapshot().attempts_detail.len(), MAX_ATTEMPT_DETAILS);
        assert_eq!(telemetry.active_attempt().unwrap().candidate_id, format!("candidate-{MAX_ATTEMPT_DETAILS}"));
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RetryEvent {
    pub reason: String,
    #[serde(default)]
    pub status: Option<i64>,
    #[serde(rename = "delayMs", default)]
    pub delay_ms: u64,
}

impl TelemetrySnapshot {
    pub(super) fn current_attempt_mut(&mut self) -> Option<&mut AttemptDetail> {
        if self.attempts > MAX_ATTEMPT_DETAILS as i64 { return None; }
        self.attempts_detail.last_mut()
    }

    pub fn finish_trace(&mut self, finished_at: i64, error: Option<&str>) {
        let Some(last) = self.current_attempt_mut() else { return };
        if last.finished_at.is_none() {
            last.finished_at = Some(finished_at.max(last.started_at.unwrap_or(finished_at)));
        }
        if let Some(error) = error.filter(|text| !text.is_empty()) {
            if last.error.is_none() {
                last.error = Some(truncate_chars(error, MAX_ATTEMPT_ERROR_CHARS));
            }
        }
    }
}

impl RequestTelemetry {
    /// 写入这次请求的选路快照。
    ///
    /// 有些键**不属于选路**，但同住这份快照：图片兼容（`visionCompatibility`）
    /// 与特殊请求路由的改写记录（`compactRoute` / `titleRoute`）。它们在选路
    /// 之前就已确定，而选路会在每轮重试时整份覆盖 —— 不在这里搬过去，
    /// 回放页就只剩最后一次的选路结果，看不到「这条请求被改写过模型」。
    const PRESERVED: &'static [&'static str] = &["visionCompatibility", "compactRoute", "titleRoute", "errorPolicyConfig", "parallel"];

    pub fn set_route_decision(&self, mut decision: Value) {
        let mut guard = self.lock();
        if let (Some(object), Some(previous)) = (decision.as_object_mut(), guard.route.as_ref()) {
            for key in ["titleRoute", "promptRuleId", "visionRoute", "visionParent", "visionCompatibility", "compactRoute", "errorPolicyConfig", "parallel"] {
                if let Some(value) = previous.get(key) { object.entry(key).or_insert_with(|| value.clone()); }
            }
        }
        if guard.route.as_ref() == Some(&decision) { return; }
        guard.route = Some(decision);
        guard.route_revision = guard.route_revision.wrapping_add(1);
        self.flush_live(&guard);
    }

    pub fn route_decision(&self) -> Option<Value> {
        self.lock().route.clone()
    }

    pub fn set_prompt_rule(&self, id: Option<&str>) {
        let mut guard = self.lock();
        if guard.route.as_ref().and_then(|route| route["promptRuleId"].as_str()) == id { return; }
        let route = guard.route.get_or_insert_with(|| serde_json::json!({}));
        if let Some(object) = route.as_object_mut() {
            if let Some(id) = id { object.insert("promptRuleId".into(), id.into()); } else { object.remove("promptRuleId"); }
            guard.route_revision = guard.route_revision.wrapping_add(1);
            self.flush_live(&guard);
        }
    }

    pub fn note_attempt_response(&self) {
        let mut guard = self.lock();
        let Some(last) = guard.current_attempt_mut() else { return };
        if last.response_at.is_none() {
            last.response_at = Some(crate::server::logging::now_ms());
            self.flush_live(&guard);
        }
    }

    pub fn note_attempt_started(&self, provider: &str, account: &str) {
        self.upstream_stream_end.store(0, std::sync::atomic::Ordering::Release);
        let mut guard = self.lock();
        let account_id = guard.account_id.clone();
        let candidate_id = guard.route.as_ref().and_then(|route| route.get("pickedCandidate")).and_then(Value::as_str).unwrap_or(&account_id).to_string();
        let started_at = crate::server::logging::now_ms();
        *self.active_attempt.lock().unwrap_or_else(|error| error.into_inner()) = Some(ActiveAttempt { candidate_id: candidate_id.clone(), started_at, dispatch: Default::default() });
        if guard.attempts_detail.len() >= MAX_ATTEMPT_DETAILS { return; }
        let member_id = crate::server::core::routing_groups::member_key(&candidate_id).unwrap_or("").to_string();
        let reason = guard.route.as_ref()
            .and_then(|route| route.get("ordered")).and_then(Value::as_array)
            .and_then(|entries| entries.iter().find(|entry| entry.get("candidateId").and_then(Value::as_str).unwrap_or_else(|| entry.get("id").and_then(Value::as_str).unwrap_or("")) == candidate_id))
            .and_then(|entry| entry.get("reason")).and_then(Value::as_str).unwrap_or("");
        let reason = truncate_chars(reason, MAX_ATTEMPT_NOTICE_CHARS);
        let sticky_hit = guard.route.as_ref().and_then(|route| route.get("stickyHit")).and_then(Value::as_bool).unwrap_or(false);
        let pending_notice = self.take_pending_queue_notice().map(|text| truncate_chars(&text, MAX_ATTEMPT_NOTICE_CHARS));
        guard.attempts_detail.push(AttemptDetail {
            provider: provider.to_string(), account: truncate_chars(account, MAX_ATTEMPT_ACCOUNT_CHARS),
            account_id, candidate_id, member_id, model: String::new(), reasoning: String::new(), reason, sticky_hit,
            started_at: Some(started_at), response_at: None, finished_at: None,
            status: None, error: None, retries: Vec::new(), notice: pending_notice, body_bytes: None, error_policy: None,
            response_models: Vec::new(), response_model_source: String::new(),
            parallel_batch: None, parallel_outcome: None,
            proxy_mode: None, proxy_label: None, proxy_addr: None,
        });
        self.enter_phase(&mut guard, LogPhase::Waiting);
        self.flush_live(&guard);
    }

    pub fn note_error_policy(&self, policy: Value) {
        let mut guard = self.lock();
        if let Some(last) = guard.current_attempt_mut() {
            let mut next = last.error_policy.take().filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}));
            if let (Some(object), Some(patch)) = (next.as_object_mut(), policy.as_object()) {
                for (key, value) in patch { object.insert(key.clone(), value.clone()); }
            }
            last.error_policy = Some(next);
        }
        self.flush_live(&guard);
    }

    pub fn note_attempt_proxy(&self, proxy: Option<&crate::server::core::proxies::ResolvedProxy>) {
        let mut guard = self.lock();
        let Some(last) = guard.current_attempt_mut() else { return };
        match proxy {
            None => {
                last.proxy_mode = Some("direct".to_string());
                last.proxy_label = None;
                last.proxy_addr = None;
            }
            Some(resolved) => {
                let mode = match resolved.source.as_str() {
                    "global" | "system" => "global",
                    _ => "account",
                };
                last.proxy_mode = Some(mode.to_string());
                let label = resolved.label.trim();
                last.proxy_label = (!label.is_empty()).then(|| truncate_chars(label, MAX_ATTEMPT_ACCOUNT_CHARS));
                let host = resolved.host.trim();
                if !host.is_empty() {
                    let proto = if resolved.protocol.trim().is_empty() { "http" } else { resolved.protocol.trim() };
                    let addr = match resolved.port {
                        Some(port) => format!("{proto}://{host}:{port}"),
                        None => format!("{proto}://{host}"),
                    };
                    last.proxy_addr = Some(truncate_chars(&addr, MAX_ATTEMPT_NOTICE_CHARS));
                } else {
                    last.proxy_addr = None;
                }
            }
        }
    }
}
