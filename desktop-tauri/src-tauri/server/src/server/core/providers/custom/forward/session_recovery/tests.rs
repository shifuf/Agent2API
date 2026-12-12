use super::*;
use axum::http::HeaderValue;
use serde_json::json;

fn configured() -> Value {
    json!({"enabled":true,"headerName":"session-id","maxAttempts":1})
}

const TARGET: &str = "https://api.xingchiapi.com/v1/responses";

fn request() -> (HeaderMap, Value) {
    let mut headers = HeaderMap::new();
    headers.insert("session-id", HeaderValue::from_static("client-session-fixture"));
    headers.insert("authorization", HeaderValue::from_static("Bearer synthetic-client-key"));
    headers.insert("user-agent", HeaderValue::from_static("codex_cli_rs/0.160.1"));
    (headers, json!({"messages":[{"role":"user","content":"continue"}]}))
}

#[test]
fn disabled_and_missing_identity_do_not_allocate_a_session() {
    let (headers, body) = request();
    for config in [json!({}), json!({"enabled":false})] {
        assert!(Attempt::prepare(&config, "p", "a", &headers, &body, TARGET).is_none());
    }
    let mut without_session = HeaderMap::new();
    without_session.insert("user-agent", HeaderValue::from_static("codex_cli_rs/0.160.1"));
    assert!(eligible_client(&without_session));
    assert!(Attempt::prepare(&configured(), "p", "a", &without_session, &body, TARGET).is_none());
}

#[test]
fn unsafe_headers_and_unbounded_attempts_are_rejected() {
    for name in ["authorization", "Cookie", "x-api-key", "host", "content-length", "sec-websocket-key", "x-forwarded-for", "bad header"] {
        assert!(validate_config(&json!({"enabled":true,"headerName":name})).is_err(), "{name}");
    }
    assert!(validate_config(&json!({"enabled":true,"headerName":"x-conversation-id"})).is_ok());
    assert!(validate_config(&json!({"enabled":true,"headerName":"session-id","maxAttempts":2})).is_err());
}

#[test]
fn structured_code_or_known_message_can_trigger_rotation() {
    // 星驰会把错误码脱敏成 [redacted]，只剩 message 里的“105 model turns / 达到上限”，
    // 因此 message 命中也要触发；状态码仍必须是 400。
    assert!(turn_limit(&GatewayError::with_status(400, "session_turn_limit_exceeded 已回复100轮")));
    assert!(turn_limit(&GatewayError::with_status(400, "Start a new session").with_code(TURN_LIMIT)));
    assert!(turn_limit(&GatewayError::with_status(400, "This conversation has reached 105 model turns.")));
    assert!(!turn_limit(&GatewayError::with_status(400, "limit").with_code("SESSION_TURN_LIMIT_EXCEEDED")));
    let mut error = GatewayError::with_status(400, "limit");
    error.plugin_metadata = Some(crate::server::errors::PluginErrorMetadata {
        reset_at: None, credential_scope: None, provider_code: Some(TURN_LIMIT.into()),
    });
    assert!(turn_limit(&error));
    for status in [401, 403, 429, 500] {
        assert!(!turn_limit(&GatewayError::with_status(status, "not a recoverable session rejection").with_code(TURN_LIMIT)));
    }
}

#[test]
fn stale_concurrent_failure_reuses_current_generation() {
    let mut cache = Cache::default();
    let first = cache.resolve("client-scope".into(), 1);
    let second = first.clone();
    let rotated = cache.rotate(&first, 2).unwrap();
    let stale_rotation = cache.rotate(&second, 3).unwrap();
    assert_ne!(first.id, rotated.id);
    assert_eq!(rotated.id, stale_rotation.id);
    assert_eq!(rotated.generation, stale_rotation.generation);
    assert_eq!(cache.entries.len(), 1);
}

#[test]
fn provider_account_and_client_credential_scopes_do_not_share_ids() {
    let (mut headers, body) = request();
    let p1 = Attempt::prepare(&configured(), "scope-p1", "a1", &headers, &body, TARGET).unwrap();
    let p2 = Attempt::prepare(&configured(), "scope-p2", "a1", &headers, &body, TARGET).unwrap();
    let a2 = Attempt::prepare(&configured(), "scope-p1", "a2", &headers, &body, TARGET).unwrap();
    headers.insert("authorization", HeaderValue::from_static("Bearer different-synthetic-key"));
    let k2 = Attempt::prepare(&configured(), "scope-p1", "a1", &headers, &body, TARGET).unwrap();
    for id in [p2.entry.id, a2.entry.id, k2.entry.id] { assert_ne!(p1.entry.id, id); }
}

#[test]
fn native_state_references_and_orphan_tools_refuse_recovery_without_mutation() {
    for body in [
        json!({"previous_response_id":"resp_prior","input":[{"role":"user","content":"continue"}]}),
        json!({"conversation":"conv_prior","input":"continue"}),
        json!({"input":[{"type":"item_reference","id":"item_prior"}]}),
        json!({"input":[{"type":"function_call_output","call_id":"missing","output":"done"}]}),
        json!({"messages":[{"role":"tool","tool_call_id":"missing","content":"done"}]}),
        json!({"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"missing","content":"done"}]}]}),
    ] {
        let original = body.clone();
        assert!(!self_contained(&body));
        assert!(Attempt::prepare(&configured(), "unsafe-history", "a", &request().0, &body, TARGET).is_none());
        assert_eq!(body, original);
    }
    let history = json!({"input":[{"role":"user","content":"lookup"},
        {"type":"function_call","call_id":"c","name":"lookup","arguments":"{}"},
        {"type":"function_call_output","call_id":"c","output":"done"}]});
    assert!(self_contained(&history));
}

#[test]
fn header_rewrite_preserves_payload_and_other_headers() {
    let (headers, body) = request();
    let attempt = Attempt::prepare(&configured(), "header-p", "a", &headers, &body, TARGET).unwrap();
    let mut outgoing = vec![("session-id".into(), "old".into()), ("Authorization".into(), "Bearer synthetic-upstream".into())];
    let mut outgoing_body = body.clone();
    attempt.apply(&mut outgoing, &mut outgoing_body);
    assert_eq!(outgoing.iter().filter(|(name, _)| name.eq_ignore_ascii_case("session-id")).count(), 1);
    assert_eq!(outgoing[1].1, attempt.entry.id);
    assert!(outgoing.iter().any(|(name, value)| name == "Authorization" && value == "Bearer synthetic-upstream"));
    assert_eq!(outgoing_body["prompt_cache_key"], attempt.entry.id);
    assert_eq!(body, request().1);
}

#[test]
fn return_error_and_retry_forbidden_do_not_consume_budget_or_rotate() {
    use crate::server::config::error_policy::ErrorAction;
    let (headers, body) = request();
    let attempt = Attempt::prepare(&configured(), "policy-p", "a", &headers, &body, TARGET).unwrap();
    let telemetry = Arc::new(RequestTelemetry::new());
    let mut policy = crate::server::config::error_policy::ErrorPolicySnapshot::default();
    policy.configured = true;
    for rule in policy.settings.rules.iter_mut() { rule.action = ErrorAction::ReturnError; }
    let mut budget = RetryBudget::from_snapshot(Arc::new(policy));
    let before = budget.remaining;
    let error = GatewayError::with_status(400, "continue").with_code(TURN_LIMIT);
    assert!(attempt.next(&body, &error, &telemetry, &mut budget).is_none());
    assert_eq!(budget.remaining, before);
    let mut error = error;
    error.retry_forbidden = true;
    assert!(attempt.next(&body, &error, &telemetry, &mut budget).is_none());
    assert_eq!(budget.remaining, before);
}

#[test]
fn non_xingchi_and_non_responses_endpoints_cannot_activate_the_plugin() {
    let (headers, body) = request();
    for endpoint in [
        "https://other.example/v1/responses", "https://api.xingchiapi.com/v1/chat/completions",
        "http://api.xingchiapi.com/v1/responses", "https://api.xingchiapi.com.evil.example/v1/responses",
        "https://api.xingchiapi.com:8443/v1/responses", "https://user@api.xingchiapi.com/v1/responses",
        "https://api.xingchiapi.com/v1/responses?endpoint=other", "https://api.xingchiapi.com/v1/responses#fragment",
    ] {
        assert!(!target_allowed(endpoint), "{endpoint}");
        assert!(Attempt::prepare(&configured(), "p", "a", &headers, &body, endpoint).is_none());
    }
    assert!(target_allowed(TARGET));
}

#[test]
fn registered_coding_clients_use_builtin_evidence_and_branding_headers() {
    for id in ["claude-code", "codex", "zcode", "github-copilot", "dsh", "hermes", "cline", "cursor", "opencode", "workbuddy"] {
        let client = crate::server::core::client::catalog::builtin(id).unwrap();
        let (mut headers, body) = request();
        headers.insert("user-agent", client.ua.parse().unwrap());
        assert!(eligible_client(&headers), "{id}");
        assert!(Attempt::prepare(&configured(), "coding-clients-p", "a", &headers, &body, TARGET).is_some(), "{id}");
    }
    let mut headers = HeaderMap::new();
    headers.insert("x-title", HeaderValue::from_static("Cline"));
    assert!(eligible_client(&headers));
}

#[test]
fn sdk_scripts_browsers_chat_apps_and_display_declarations_do_not_activate_recovery() {
    for ua in ["OpenAI/JS 6.0.0", "OpenAI/Python 2.0.0", "curl/8.0", "Mozilla/5.0", "CherryStudio/1.5", "Magpie/1.0", "unknown-agent/1.0", ""] {
        let (mut headers, body) = request();
        headers.insert("user-agent", ua.parse().unwrap());
        headers.insert("x-agent2api-client", HeaderValue::from_static("codex"));
        assert!(!eligible_client(&headers), "{ua}");
        assert!(Attempt::prepare(&configured(), "unsupported-client-p", "a", &headers, &body, TARGET).is_none(), "{ua}");
    }
    let (mut headers, body) = request();
    headers.append("user-agent", HeaderValue::from_static("claude-cli/2.0"));
    assert!(Attempt::prepare(&configured(), "duplicate-ua-p", "a", &headers, &body, TARGET).is_none());
    let (mut headers, body) = request();
    headers.insert("user-agent", format!("codex_cli_rs/{}", "a".repeat(2048)).parse().unwrap());
    assert!(Attempt::prepare(&configured(), "truncated-ua-p", "a", &headers, &body, TARGET).is_none());
}

#[test]
fn researched_roo_and_kilo_branding_is_recognized_without_guessing_other_user_agents() {
    for ua in ["roo-code/3.0.0 (linux 6.0; x64) node/22.0", "Kilo-Code/1.0.0", "pi/1.0.0", "omp/1.0.0"] {
        let (mut headers, body) = request();
        headers.insert("user-agent", ua.parse().unwrap());
        assert!(eligible_client(&headers), "{ua}");
        assert!(Attempt::prepare(&configured(), "researched-client-p", "a", &headers, &body, TARGET).is_some());
    }
    for ua in ["Qoder/1.0.0", "Minis/1.0.0", "Trae/1.0.0", "grok-cli/1.0.0"] {
        let (mut headers, _) = request();
        headers.insert("user-agent", ua.parse().unwrap());
        assert!(!eligible_client(&headers), "unverified product signature must not be invented: {ua}");
    }
}

#[test]
fn compatibility_contract_requires_an_exact_single_named_coding_client_declaration() {
    for id in ["qoder", "minis", "pi", "omp", "kilo", "roo", "trae", "grok-cli"] {
        let (mut headers, body) = request();
        headers.remove("user-agent");
        headers.insert("x-client-id", id.parse().unwrap());
        assert!(eligible_client(&headers), "explicit compatibility contract: {id}");
        assert!(Attempt::prepare(&configured(), "declared-client-p", "a", &headers, &body, TARGET).is_some());
    }
    let (mut headers, _) = request();
    headers.remove("user-agent");
    headers.insert("x-client-id", HeaderValue::from_static("cherry-studio"));
    assert!(!eligible_client(&headers));
    headers.insert("x-client-id", HeaderValue::from_static("pi"));
    headers.append("x-client-id", HeaderValue::from_static("omp"));
    assert!(!eligible_client(&headers));
    for ua in ["OpenAI/JS 6.0.0", "OpenAI/Python 2.0.0", "curl/8.0", "Mozilla/5.0", "CherryStudio/1.5"] {
        let (mut headers, _) = request();
        headers.insert("user-agent", ua.parse().unwrap());
        headers.insert("x-client-id", HeaderValue::from_static("pi"));
        assert!(!eligible_client(&headers), "generic SDK/script/browser/chat software remains excluded: {ua}");
    }
}

fn retry_budget(resends: u64) -> RetryBudget {
    use crate::server::config::error_policy::ErrorAction;
    let mut policy = crate::server::config::error_policy::ErrorPolicySnapshot::default();
    policy.settings.resends = resends;
    policy.settings.interval_seconds = 0;
    policy.settings.cooldown_floor_seconds = 0;
    for rule in &mut policy.settings.rules { rule.action = ErrorAction::RetryThenSwitch; }
    RetryBudget::from_snapshot(Arc::new(policy))
}

#[test]
fn spent_budget_partial_output_and_permanent_barrier_prevent_rotation() {
    let (headers, body) = request();
    let attempt = Attempt::prepare(&configured(), "barrier-p", "a", &headers, &body, TARGET).unwrap();
    let error = GatewayError::with_status(400, "continue").with_code(TURN_LIMIT);
    let telemetry = Arc::new(RequestTelemetry::new());
    assert!(attempt.next(&body, &error, &telemetry, &mut retry_budget(0)).is_none());
    telemetry.note_first_content(logging::now_ms());
    let mut budget = retry_budget(1);
    assert!(attempt.next(&body, &error, &telemetry, &mut budget).is_none());
    assert_eq!(budget.remaining, 1);
    let telemetry = Arc::new(RequestTelemetry::new());
    let call = telemetry.replay_guard().open_call().unwrap();
    let preparation = call.preparation();
    preparation.freeze().unwrap();
    preparation.lock_permanent_replay_block();
    call.close();
    assert!(telemetry.replay_guard().blocked(), "the barrier remains after the original call is closed");
    assert!(attempt.next(&body, &error, &telemetry, &mut budget).is_none());
    assert_eq!(budget.remaining, 1);
}

#[test]
fn recovery_consumes_shared_budget_once_and_cannot_loop_again() {
    let (headers, body) = request();
    let attempt = Attempt::prepare(&configured(), "budget-p", "a", &headers, &body, TARGET).unwrap();
    let error = GatewayError::with_status(400, "continue").with_code(TURN_LIMIT);
    let telemetry = Arc::new(RequestTelemetry::new());
    let mut budget = retry_budget(3);
    let (next, delay) = attempt.next(&body, &error, &telemetry, &mut budget).unwrap();
    assert_eq!(budget.remaining, 2);
    assert_eq!(delay, 0);
    assert_ne!(attempt.entry.id, next.entry.id);
    assert!(next.next(&body, &error, &telemetry, &mut budget).is_none());
    assert_eq!(budget.remaining, 2);
}

#[test]
fn sticky_and_parallel_budget_disables_ordinary_retries_but_preserves_confirmed_recovery() {
    let (headers, body) = request();
    let error = GatewayError::with_status(400, "continue").with_code(TURN_LIMIT);
    for resends in [0, 1] {
        let policy = retry_budget(resends).policy;
        let mut budget = RetryBudget::without_ordinary_resends(policy);
        assert!(!budget.can_wait(0));
        assert!(!budget.take_retry(0));
        assert_eq!(budget.remaining, resends as usize);
        let attempt = Attempt::prepare(&configured(), "restricted-retry-p", &format!("a-{resends}"), &headers, &body, TARGET).unwrap();
        let telemetry = Arc::new(RequestTelemetry::new());
        let next = attempt.next(&body, &error, &telemetry, &mut budget);
        assert_eq!(next.is_some(), resends == 1);
        assert_eq!(budget.remaining, 0);
    }
}

#[test]
fn plugin_default_can_recover_without_overriding_an_explicit_return_error() {
    use crate::server::config::error_policy::{ErrorAction, ErrorKind};
    let (headers, body) = request();
    let attempt = Attempt::prepare(&configured(), "default-policy-p", "a", &headers, &body, TARGET).unwrap();
    let error = GatewayError::with_status(400, "continue").with_code(TURN_LIMIT);
    let telemetry = Arc::new(RequestTelemetry::new());
    let mut policy = crate::server::config::error_policy::ErrorPolicySnapshot::default();
    policy.settings.resends = 1;
    policy.settings.interval_seconds = 0;
    let mut budget = RetryBudget::from_snapshot(Arc::new(policy.clone()));
    assert!(attempt.next(&body, &error, &telemetry, &mut budget).is_some());
    policy.configured = true;
    let mut rule = policy.settings.rules.iter().find(|rule| rule.kind == ErrorKind::BadRequest).unwrap().clone();
    rule.id = "explicit-do-not-replay".into();
    rule.code = TURN_LIMIT.into();
    rule.action = ErrorAction::ReturnError;
    policy.settings.overrides.push(rule);
    let mut budget = RetryBudget::from_snapshot(Arc::new(policy));
    let telemetry = Arc::new(RequestTelemetry::new());
    assert!(attempt.next(&body, &error, &telemetry, &mut budget).is_none());
    assert_eq!(budget.remaining, 1);
}

#[test]
fn bounded_cache_eviction_cannot_resurrect_a_stale_generation() {
    let mut cache = Cache::default();
    let stale = cache.resolve("old".into(), 1);
    for n in 0..MAX_ENTRIES { cache.resolve(format!("client-{n}"), 2 + n as i64); }
    assert_eq!(cache.entries.len(), MAX_ENTRIES);
    assert!(cache.rotate(&stale, MAX_ENTRIES as i64 + 5).is_none());
    let replacement = cache.resolve("old".into(), MAX_ENTRIES as i64 + 6);
    assert_ne!(replacement.generation, stale.generation);
    assert_eq!(cache.rotate(&stale, MAX_ENTRIES as i64 + 7).unwrap().id, replacement.id);
}

struct MockUpstream {
    base: String,
    requests: Arc<Mutex<Vec<(String, HeaderMap, Value)>>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for MockUpstream {
    fn drop(&mut self) { self.server.abort(); }
}

async fn mock_upstream(replies: Vec<(u16, &'static str, String)>) -> MockUpstream {
    use axum::{body::{Body, Bytes}, http::{Response, Uri}, Router};
    let requests = Arc::new(Mutex::new(Vec::new()));
    let replies = Arc::new(Mutex::new(std::collections::VecDeque::from(replies)));
    let seen = requests.clone();
    let handler = move |uri: Uri, headers: HeaderMap, body: Bytes| {
        let seen = seen.clone();
        let replies = replies.clone();
        async move {
            seen.lock().unwrap().push((uri.path().to_string(), headers, serde_json::from_slice(&body).unwrap()));
            let (status, mime, payload) = replies.lock().unwrap().pop_front()
                .unwrap_or((500, "application/json", "{}".into()));
            Response::builder().status(status).header("content-type", mime).body(Body::from(payload)).unwrap()
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(handler)).await.unwrap();
    });
    MockUpstream { base, requests, server }
}

async fn native_request(mock: &MockUpstream, body: &Value, recovery: Option<&Attempt>, telemetry: &Arc<RequestTelemetry>) -> Result<crate::server::core::upstream::ForwardOutcome, GatewayError> {
    use crate::server::core::{protocol::native::WireProtocol, upstream::connections::{ConnectionGuard, Connections}};
    let quirks = super::super::ProviderQuirks::from_provider(&json!({}));
    super::super::native::forward(WireProtocol::Responses, "mock-native", "mock-account", "synthetic-upstream-key",
        "", &mock.base, &quirks, body, Some("public-model"), false, false, &HeaderMap::new(), None, false, true, telemetry,
        &mut None, &mut ConnectionGuard::new(Connections::new()), recovery,
        &mut super::super::auto_protocol::Selection::manual("responses")).await
}

fn limit_response() -> String {
    json!({"error":{"code":TURN_LIMIT,"message":"Start a new session"}}).to_string()
}

fn successful_sse() -> String {
    "data: {\"type\":\"response.output_text.delta\",\"delta\":\"continued\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n".into()
}

#[tokio::test]
async fn native_http_rejection_rotates_actual_header_and_preserves_tool_history() {
    let mock = mock_upstream(vec![(400, "application/json", limit_response()), (200, "text/event-stream", successful_sse())]).await;
    let (headers, _) = request();
    let body = json!({"model":"wire-model","input":[{"role":"user","content":"lookup"},
        {"type":"function_call","call_id":"c","name":"lookup","arguments":"{}"},
        {"type":"function_call_output","call_id":"c","output":"done"}]});
    let attempt = Attempt::prepare(&configured(), "mock-native", "mock-account", &headers, &body, TARGET).unwrap();
    let telemetry = Arc::new(RequestTelemetry::new());
    let first = native_request(&mock, &body, Some(&attempt), &telemetry).await.err().unwrap();
    assert_eq!(first.code.as_deref(), Some(TURN_LIMIT));
    let mut budget = retry_budget(1);
    let (next, _) = attempt.next(&body, &first, &telemetry, &mut budget).unwrap();
    let outcome = native_request(&mock, &body, Some(&next), &telemetry).await.unwrap();
    drop(outcome);
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].0, "/v1/responses");
    assert_ne!(requests[0].1["session-id"], requests[1].1["session-id"]);
    let mut before = requests[0].2.clone();
    let mut after = requests[1].2.clone();
    assert_ne!(before["prompt_cache_key"], after["prompt_cache_key"]);
    before.as_object_mut().unwrap().remove("prompt_cache_key");
    after.as_object_mut().unwrap().remove("prompt_cache_key");
    assert_eq!(before, after);
    assert_eq!(requests[1].2["input"], body["input"]);
    assert_eq!(budget.remaining, 0);
}

#[tokio::test]
async fn native_history_reference_returns_original_error_without_a_second_request() {
    let mock = mock_upstream(vec![(400, "application/json", limit_response())]).await;
    let (headers, _) = request();
    let body = json!({"model":"wire-model","previous_response_id":"resp_prior","input":"continue"});
    assert!(Attempt::prepare(&configured(), "mock-history", "a", &headers, &body, TARGET).is_none());
    let attempt = Attempt::prepare(&configured(), "mock-history", "a", &headers, &request().1, TARGET).unwrap();
    let telemetry = Arc::new(RequestTelemetry::new());
    let error = native_request(&mock, &body, None, &telemetry).await.err().unwrap();
    let mut budget = retry_budget(1);
    assert!(attempt.next(&body, &error, &telemetry, &mut budget).is_none());
    assert_eq!(error.code.as_deref(), Some(TURN_LIMIT));
    assert_eq!(error.native_response.as_ref().unwrap().1, serde_json::from_str::<Value>(&limit_response()).unwrap());
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].2["previous_response_id"], "resp_prior");
    assert_eq!(budget.remaining, 1);
}

#[tokio::test]
async fn native_first_event_limit_is_recoverable_but_partial_output_stays_in_the_original_stream() {
    use futures::StreamExt;
    use crate::server::core::upstream::{ForwardOutcome, native::NativeBody};
    let limit_frame = format!("data: {}\n\n", json!({"type":"error","code":TURN_LIMIT,"message":"Start a new session"}));
    let mock = mock_upstream(vec![(200, "text/event-stream", limit_frame.clone()), (200, "text/event-stream", format!(
        "data: {{\"type\":\"response.output_text.delta\",\"delta\":\"already sent\"}}\n\n{limit_frame}"))]).await;
    let (headers, _) = request();
    let body = json!({"model":"wire-model","input":"continue"});
    let attempt = Attempt::prepare(&configured(), "mock-peek", "a", &headers, &body, TARGET).unwrap();
    let telemetry = Arc::new(RequestTelemetry::new());
    let error = native_request(&mock, &body, Some(&attempt), &telemetry).await.err().unwrap();
    assert_eq!(error.code.as_deref(), Some(TURN_LIMIT));
    assert!(attempt.next(&body, &error, &telemetry, &mut retry_budget(1)).is_some());
    let telemetry = Arc::new(RequestTelemetry::new());
    let outcome = native_request(&mock, &body, Some(&attempt), &telemetry).await.unwrap();
    let ForwardOutcome::Native(response) = outcome else { panic!("native response expected") };
    let NativeBody::Stream(mut stream) = response.body else { panic!("native stream expected") };
    let mut output = Vec::new();
    while let Some(chunk) = stream.next().await { output.extend_from_slice(&chunk.unwrap()); }
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("already sent"));
    assert!(text.contains(TURN_LIMIT));
    assert!(attempt.next(&body, &error, &telemetry, &mut retry_budget(1)).is_none());
    assert!(telemetry.try_claim_session_recovery(), "partial output must refuse before spending the request claim");
    assert_eq!(mock.requests.lock().unwrap().len(), 2);
}

#[test]
fn logical_request_child_and_parallel_branch_share_one_recovery_across_accounts() {
    use crate::server::core::upstream::cancellation;
    let (headers, body) = request();
    let parent = Arc::new(RequestTelemetry::with_id());
    let child = Arc::new(parent.child_with_id());
    let cancel_id = format!("session-recovery-test-{}", crate::server::core::upstream::new_recovery_session_id());
    let cancel = cancellation::register(&cancel_id).unwrap();
    let parallel = parent.for_parallel_branch(cancel);
    cancellation::unregister(&cancel_id);
    let error = GatewayError::with_status(400, "continue").with_code(TURN_LIMIT);
    let first = Attempt::prepare(&configured(), "request-wide-p", "selected-a", &headers, &body, TARGET).unwrap();
    let second = Attempt::prepare(&configured(), "request-wide-p", "selected-b", &headers, &body, TARGET).unwrap();
    let third = Attempt::prepare(&configured(), "request-wide-p", "selected-c", &headers, &body, TARGET).unwrap();
    let mut first_budget = retry_budget(1);
    assert!(first.next(&body, &error, &child, &mut first_budget).is_some());
    let mut parent_budget = retry_budget(1);
    let mut branch_budget = retry_budget(1);
    assert!(second.next(&body, &error, &parent, &mut parent_budget).is_none());
    assert!(third.next(&body, &error, &parallel, &mut branch_budget).is_none());
    assert_eq!(parent_budget.remaining, 1);
    assert_eq!(branch_budget.remaining, 1);
    assert!(!parent.try_claim_session_recovery());
    assert!(!child.try_claim_session_recovery());
    assert!(!parallel.try_claim_session_recovery());
    let independent = Arc::new(RequestTelemetry::new());
    assert!(second.next(&body, &error, &independent, &mut parent_budget).is_some());
}

async fn translated_request(mock: &MockUpstream, body: &Value, recovery: Option<&Attempt>, telemetry: &Arc<RequestTelemetry>) -> Result<crate::server::core::upstream::ForwardOutcome, GatewayError> {
    use crate::server::core::upstream::connections::{ConnectionGuard, Connections};
    let quirks = super::super::ProviderQuirks::from_provider(&json!({}));
    super::super::forward_translated(super::super::OutboundKind::Responses, "mock-translated", "mock-account",
        "synthetic-upstream-key", "", &mock.base, &quirks, body, Some("public-model"), false, false, None, false, true,
        telemetry, &mut None, &mut ConnectionGuard::new(Connections::new()), recovery,
        &mut super::super::auto_protocol::Selection::manual("responses")).await
}

#[tokio::test]
async fn translated_responses_uses_the_same_first_event_guard_and_preserves_request_history() {
    use futures::StreamExt;
    use crate::server::core::upstream::ForwardOutcome;
    let limit = format!("data: {}\n\n", json!({"type":"error","code":TURN_LIMIT,"message":"Start a new session"}));
    let mock = mock_upstream(vec![(200, "text/event-stream", limit), (200, "text/event-stream", successful_sse())]).await;
    let (headers, body) = request();
    let attempt = Attempt::prepare(&configured(), "mock-translated", "mock-account", &headers, &body, TARGET).unwrap();
    let telemetry = Arc::new(RequestTelemetry::new());
    let error = translated_request(&mock, &body, Some(&attempt), &telemetry).await.err().unwrap();
    assert_eq!(error.code.as_deref(), Some(TURN_LIMIT));
    let (next, _) = attempt.next(&body, &error, &telemetry, &mut retry_budget(1)).unwrap();
    let outcome = translated_request(&mock, &body, Some(&next), &telemetry).await.unwrap();
    let ForwardOutcome::Stream { mut stream, .. } = outcome else { panic!("translated stream expected") };
    let mut output = Vec::new();
    while let Some(chunk) = stream.next().await { output.extend_from_slice(&chunk.unwrap()); }
    assert!(String::from_utf8(output).unwrap().contains("continued"));
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_ne!(requests[0].1["session-id"], requests[1].1["session-id"]);
    let mut before = requests[0].2.clone();
    let mut after = requests[1].2.clone();
    assert_ne!(before["prompt_cache_key"], after["prompt_cache_key"]);
    before.as_object_mut().unwrap().remove("prompt_cache_key");
    after.as_object_mut().unwrap().remove("prompt_cache_key");
    assert_eq!(before, after);
    assert!(requests[0].2["input"].as_array().is_some_and(|input| !input.is_empty()));
}

#[tokio::test]
async fn translated_partial_output_cannot_be_replayed_as_a_fresh_session() {
    use futures::StreamExt;
    use crate::server::core::upstream::ForwardOutcome;
    let limit = format!("data: {}\n\n", json!({"type":"error","code":TURN_LIMIT,"message":"Start a new session"}));
    let mock = mock_upstream(vec![(200, "text/event-stream", format!(
        "data: {{\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}}\n\n{limit}"))]).await;
    let (headers, body) = request();
    let attempt = Attempt::prepare(&configured(), "mock-partial-translated", "a", &headers, &body, TARGET).unwrap();
    let telemetry = Arc::new(RequestTelemetry::new());
    let outcome = translated_request(&mock, &body, Some(&attempt), &telemetry).await.unwrap();
    let ForwardOutcome::Stream { mut stream, .. } = outcome else { panic!("translated stream expected") };
    let mut output = Vec::new();
    while let Some(chunk) = stream.next().await { output.extend_from_slice(&chunk.unwrap()); }
    assert!(String::from_utf8(output).unwrap().contains("partial"));
    let error = GatewayError::with_status(400, "continue").with_code(TURN_LIMIT);
    assert!(attempt.next(&body, &error, &telemetry, &mut retry_budget(1)).is_none());
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
}
