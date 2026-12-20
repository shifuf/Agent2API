use super::*;
use crate::server::core::upstream::usage::RequestTelemetry;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

async fn mock_upstream(
    status: u16,
    content_type: &'static str,
    body: &'static str,
) -> (
    TransportRequest,
    Arc<AtomicUsize>,
    tokio::task::JoinHandle<()>,
) {
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let app = axum::Router::new().route(
        "/messages",
        axum::routing::post(move || {
            count.fetch_add(1, Ordering::SeqCst);
            async move {
                (
                    axum::http::StatusCode::from_u16(status).unwrap(),
                    [(axum::http::header::CONTENT_TYPE, content_type)],
                    body,
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/messages", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        TransportRequest {
            url,
            headers: vec![("Content-Type".into(), "application/json".into())],
            payload: r#"{"stream":true}"#.into(),
            proxy: None,
            // 测试替身按默认能力位（false = 直连），与生产里不带这一步的家同款
            system_proxy_when_unset: false,
        },
        hits,
        task,
    )
}

// ── ZCode 的响应判定与错误分类（测试随实现搬到插件）────────────────────────
//
// 这里原有五条用例钉的是 ZCode 适配器的两件事：
//   · `is_error_response`：HTTP 200 + `application/json` 是**业务拒绝**而不是
//     SSE 正文（`1005 exceed quota limit` 走 200 回来），网关必须先读错误体；
//   · `classify_error`：401 → TokenExpired、429 / 业务码 1005 → QuotaLimited。
//
// 这两条判据都跟着 ZCode 的实现搬到 `agent2api-providers` 了，因此用例也一起
// 搬走 —— 留在网关只会编译不过（`ZCODE_ADAPTER` 已不存在）。插件侧的同名用例
// 在 `zcode::mod` 的 `classify` 附近。
//
// 顺带说明**为什么这段注释留着**：`provider_loop` 的「HTTP 200 也可能是错误」
// 与「401/429 各自的动作」这两条**编排层**语义没有变，下面几条用例
// （会话式路径的限额记账）仍在验证它们。

// ── 会话式路径的限额记账（`mark_conversation_limited`）──────────────────────
//
// 这四条钉的是同一处缺陷：改造前该分支内联调用 `rotate::mark_account_limited`，
// `reset_at` 实参写死 `None` ⇒ 适配器算好的恢复时刻被丢在函数参数上，存储层落到
// 「缺失即 10 分钟」的兜底冷却（`account_store::store_admin::mark_rate_limited`）。
// 症状不是报错，而是**同一个已耗尽的账号按兜底常量的节拍被反复重新撞**：CodeArts
// 的福利日池要到第二天零点才有额度，生产实测两小时内白撞 8 次（每次 0.2–0.3 秒、
// 被拒不计费、整条请求仍 200 —— 只看响应看不出来）。
//
// 因此在改前的代码上第 1、4 条必红；第 2、3 条是「修复没有过头」的对照组。

/// 一份临时库 + 挂在其上的 [`UpstreamService`] + 里面唯一那条账号的 id。
///
/// 不发任何网络请求：记账与读回都只碰存储层，与转发选路用的是同一份读写口径。
fn temp_service() -> (tempfile::TempDir, UpstreamService, String) {
    use crate::server::core::account_store::AccountStore;
    use crate::server::core::auth::AuthService;
    use crate::server::db::Db;

    let dir = tempfile::tempdir().expect("应当能创建临时数据库目录");
    let store = AccountStore::with_db(Some(Db::open(&dir.path().join("agent2api.db")).expect("临时库应当能建起来")));
    let saved = store
        .add_account(
            &json!({"auth": {"accessToken": "at"}, "account": {"uid": "quota-1"}}),
            None,
            None,
        )
        .expect("临时账号应当能建起来");
    let id = saved["id"].as_str().expect("公开形态应带 id").to_string();
    let service = UpstreamService::new(store.clone(), AuthService::for_store(store));
    (dir, service, id)
}

#[test]
fn sticky_pending_preparation_drop_does_not_fail_an_unsent_channel() {
    crate::server::config::init(None);
    let (_dir, service, _) = temp_service();
    let routing = super::super::route_context::RequestRouting::capture_request(
        "unsent-sticky", &service.store, &json!({}), None, false, None).unwrap();
    let candidate = "member-a\0key-one";
    let telemetry = Arc::new(RequestTelemetry::new());
    telemetry.set_route_decision(json!({"pickedCandidate":candidate}));
    telemetry.note_attempt_started("workbuddy", "preparing");
    // Preparation can close replay admission without dispatching any HTTP call.
    let replay = telemetry.replay_guard();
    let call = replay.open_call().unwrap();
    call.preparation().freeze().unwrap();
    let lease = service.route.health.begin(&routing.scope, candidate, logging::now_ms()).unwrap();
    *routing.attempt_health.lock().unwrap() = Some(lease);
    drop(super::super::route_completion::PendingAttempt::new(&service, &routing, telemetry));
    assert_eq!(service.route.health.failed_candidate(&routing.scope, candidate), None,
        "dropping async provider preparation must not penalize an unsent channel");
}

#[test]
fn sticky_nested_strict_finds_an_enabled_sibling_after_a_disabled_bound_account() {
    let (_dir, service, _) = temp_service();
    let routing = super::super::route_context::RequestRouting::capture_request(
        "nested-disabled-sticky", &service.store, &json!({}), None, false, None).unwrap();
    let path = json!([{"groupId":"parent","sticky":"auto"},{"groupId":"child","sticky":"strict"}]);
    let mut accounts = vec![
        json!({"id":"key-one","routingMemberId":"member-a","routingCandidateId":"member-a\0key-one","enabled":false,"hasCredentials":true,"routingStrategyPath":path}),
        json!({"id":"key-two","routingMemberId":"member-a","routingCandidateId":"member-a\0key-two","enabled":true,"hasCredentials":true,"routingStrategyPath":path}),
    ];
    let candidate = crate::server::core::routing_groups::attempt_key(&accounts[0]);
    super::super::route_affinity::bind(&service, &routing, "session", &accounts[0], "test", service.route.sticky_generation());
    let lease = service.route.health.begin(&routing.scope, &candidate, logging::now_ms()).unwrap();
    service.route.health.failure(&lease, 60, logging::now_ms(), || {});
    super::super::route_affinity::decorate(&service, &routing, "session", &mut accounts, &[])
        .expect("a usable sibling in the same channel must keep nested strict routing available");
}

#[test]
fn sticky_strict_failed_binding_does_not_select_a_cooled_sibling() {
    crate::test_support::isolated(concat!(module_path!(), "::sticky_strict_failed_binding_does_not_select_a_cooled_sibling"), || {
    crate::test_support::runtime().block_on(async {
    crate::server::config::init(None);
    let (_dir, service, _) = temp_service();
    let provider = "custom-sticky-cooldown-fixture";
    let mut accounts = Vec::new();
    for key in ["one", "two"] {
        let saved = service.store.add_custom_account(provider, &json!({"apiKey":key}), None).unwrap();
        let mut account = saved.account;
        account["routingMemberId"] = "member-a".into();
        account["routingCandidateId"] = format!("member-a\0{}", account["id"].as_str().unwrap()).into();
        account["routingModel"] = "wire-fixture".into();
        accounts.push(account);
    }
    let model = "sticky/cooldown-fixture";
    let mut route = super::super::route_context::RequestRouting::capture_request(
        model, &service.store, &json!({}), None, false, None).unwrap();
    route.settings.sticky = crate::server::config::StickyMode::Strict;
    route.group = Some(serde_json::from_value(json!({"id":"cooldown-fixture","model":model,"name":"fixture","strategy":"order","sticky":"strict","members":[]})).unwrap());
    route.group_projection.accounts = accounts.clone();
    let bound = crate::server::core::routing_groups::attempt_key(&accounts[0]);
    let id = accounts[0]["id"].as_str().unwrap();
    let sibling = accounts[1]["id"].as_str().unwrap();
    service.route.sticky_bind("session", model, &bound, "fixture", None, None, logging::now_ms(), route.sticky_ttl(), service.route.sticky_generation());
    service.store.cooldown_upstream_account(id, logging::now_ms() + 60_000, "fixture").unwrap();
    service.store.cooldown_upstream_account(sibling, logging::now_ms() + 60_000, "fixture").unwrap();
    let keys = rotate::CooldownKeys::new(model);
    let target = rotate::select_target_account(&service, &[provider], &keys, &[], None, "session", &route).await.unwrap();
    let target=match target {rotate::SelectOutcome::Target(target)=>target,_=>panic!("healthy binding must remain selectable")};
    assert_eq!(target.account_id.as_deref(), Some(id), "the healthy exact strict binding can bypass soft cooldown");
    let lease = service.route.health.begin(&route.scope, &bound, logging::now_ms()).unwrap();
    service.route.health.failure(&lease, 60, logging::now_ms(), || {});
    let result = rotate::select_target_account(&service, &[provider], &keys, &[], None, "session", &route).await;
    assert!(result.is_err(), "after failure, strict replacement must honor account-level cooldown");
    });
    });
}

#[tokio::test]
async fn sticky_pending_drop_after_http_dispatch_fails_unless_explicitly_cancelled() {
    crate::server::config::init(None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (accepted, mut incoming) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route("/messages", axum::routing::post(move || {
        let accepted = accepted.clone();
        async move { accepted.send(()).unwrap(); std::future::pending::<String>().await }
    }));
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for cancel in [false, true] {
        let (_dir, service, _) = temp_service();
        let route = super::super::route_context::RequestRouting::capture_request(
            "dispatch-fixture", &service.store, &json!({}), None, false, None).unwrap();
        let candidate = "member-a\0one";
        let telemetry = Arc::new(RequestTelemetry::new());
        let request_id = format!("sticky-dispatch-{cancel}");
        let token = cancellation::register(&request_id).unwrap();
        telemetry.set_cancel_token(token.clone());
        telemetry.set_route_decision(json!({"pickedCandidate":candidate}));
        telemetry.note_attempt_started("fixture", "one");
        *route.attempt_health.lock().unwrap() = Some(service.route.health.begin(&route.scope, candidate, logging::now_ms()).unwrap());
        let pending = super::super::route_completion::PendingAttempt::new(&service, &route, telemetry.clone());
        let transport = TransportRequest { url: format!("http://{address}/messages"), headers: vec![], payload: "{}".into(), proxy: None, system_proxy_when_unset: false };
        let dispatch = telemetry.dispatch_tracker();
        {
            let send = crate::server::core::upstream::request::send_chat_request_tracked(&transport, Some(&dispatch));
            tokio::pin!(send);
            tokio::select! {
                result = &mut send => panic!("headers must remain pending: {}", result.is_ok()),
                accepted = incoming.recv() => assert_eq!(accepted, Some(())),
                _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => panic!("local fixture did not receive request"),
            }
        }
        if cancel { token.cancel(); }
        drop(pending);
        assert_eq!(service.route.health.failed_candidate(&route.scope, candidate), if cancel { None } else { Some(candidate.into()) });
        cancellation::unregister(&request_id);
    }
    task.abort();
}

#[tokio::test]
async fn sticky_invalid_request_preparation_and_old_dispatch_do_not_mark_the_new_attempt() {
    let telemetry = RequestTelemetry::new();
    telemetry.note_attempt_started("fixture", "one");
    let dispatch = telemetry.dispatch_tracker();
    let transport = TransportRequest { url: "http://127.0.0.1:1".into(), headers: vec![("invalid\nheader".into(), "value".into())], payload: "{}".into(), proxy: None, system_proxy_when_unset: false };
    assert!(crate::server::core::upstream::request::send_chat_request_tracked(&transport, Some(&dispatch)).await.is_err());
    assert!(!dispatch.dispatched(), "invalid headers never dispatch");
    telemetry.clear_active_attempt();
    telemetry.note_attempt_started("fixture", "two");
    dispatch.mark();
    assert!(!telemetry.dispatch_tracker().dispatched(), "late old calls must not taint the new attempt");
}

/// 本家分类结果 → 记账名单（只取本次这一个键，绕开目录缓存的全局态）。
fn single(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

#[test]
fn stateful_quota_bookkeeping_keeps_the_adapter_reset_at() {
    let (_dir, service, id) = temp_service();
    let now = logging::now_ms();
    // 可辨恢复时刻：3 小时后。刻意与 10 分钟兜底不同量级 —— 改前这里落的是
    // now+600000，等值断言必红；而文案里没有任何日期形态，兜底的第二次机会
    // （`errors::parse_quota_reset_at`）也救不出这个值，差异只能来自透传。
    let reset_at = now + 3 * 60 * 60 * 1000;
    let class = UpstreamErrorClass::QuotaLimited {
        reset_at: Some(reset_at),
        message: "上游返回 403: insufficient quota".to_string(),
        upstream_code: Some(4291200),
        status: 403,
    };
    // 整组（福利池按账号记账）与单键走的是同一个循环，这里给两个名字覆盖循环体
    let group = vec!["m-benefit-a".to_string(), "m-benefit-b".to_string()];
    mark_conversation_limited(&service, &id, &group, &class, "上游返回 403: insufficient quota");
    for name in &group {
        let stored = rotate::account_limit_reset_at(&service, &id, name);
        assert_eq!(stored, reset_at, "{name} 的 resetAt 应当是适配器给的恢复时刻");
        let minutes = (stored - now) / 60_000;
        assert!(
            (stored - (now + 10 * 60 * 1000)).abs() > 60_000,
            "{name} 落到了 10 分钟兜底冷却：{minutes} 分钟"
        );
    }
    // 同一份分类里的另两个字段也照原样落地（写死 None 的那版同样丢掉过它们吗 ——
    // 没有，但这里是唯一一处能一次钉住「记账四元组一致」的地方）
    let limits = {
        let snapshot = service.store.list_accounts();
        snapshot["accounts"].as_array().unwrap()[0]["rateLimits"].clone()
    };
    assert_eq!(limits["m-benefit-a"]["status"], json!(403));
    assert_eq!(limits["m-benefit-a"]["code"], json!(4291200));
}

#[test]
fn stateful_quota_bookkeeping_falls_back_when_adapter_gives_no_reset_at() {
    let (_dir, service, id) = temp_service();
    let now = logging::now_ms();
    // 429 是分钟级限流，CodeArts 的 classify 那边就给 None（给它零点会把一个只是
    // 暂时繁忙的账号打死一整天）—— 兜底冷却是它应得的行为，修复不许把它抹掉。
    // 文案取无日期形态：解析兜底（`parse_quota_reset_at`）也救不出时刻。
    let message = "上游返回 429: too many requests";
    let class = UpstreamErrorClass::QuotaLimited {
        reset_at: None,
        message: message.to_string(),
        upstream_code: None,
        status: 429,
    };
    mark_conversation_limited(&service, &id, &single("m-429"), &class, message);
    let stored = rotate::account_limit_reset_at(&service, &id, "m-429");
    let seconds = (stored - now) / 1000;
    assert!(
        stored > now + 9 * 60 * 1000 && stored <= now + 11 * 60 * 1000,
        "无恢复时刻时应落 10 分钟兜底，实际 {seconds} 秒"
    );
}

#[test]
fn stateful_quota_bookkeeping_ignores_non_quota_classes() {
    let (_dir, service, id) = temp_service();
    // 对照组：调用方的 `if let` 已经拦下非 QuotaLimited，函数自己也不该动手 ——
    // 内容闸门/权限那一类失败本来就不该罚账号（冷却一整天尤其不能给它们）
    let message = "上游返回 403: permission denied";
    let class = UpstreamErrorClass::Fatal {
        status: 403,
        message: message.to_string(),
        upstream_code: None,
    };
    mark_conversation_limited(&service, &id, &single("m-fatal"), &class, message);
    assert_eq!(rotate::account_limit_reset_at(&service, &id, "m-fatal"), 0, "非限额分类不该落冷却");
}

#[test]
fn missing_provider_does_not_classify_provider_specific_quota_envelope() {
    use crate::server::errors::GatewayError;

    let (_dir, service, id) = temp_service();
    // CodeArts 的分类逻辑已迁到插件。静态入口只返回缺失插件占位，不能再
    // 根据提供商专属文案猜日额度并惩罚账号；恢复时刻透传另由通用记账测试覆盖。
    let error = GatewayError::with_status(403, "上游报告 InferHub.4291.200：insufficient quota");
    let class = adapter_for(ProviderKind::CodeArts).classify_conversation_error(&error);
    let UpstreamErrorClass::Fatal { status, message, upstream_code } = &class else {
        panic!("缺失插件的占位适配器应保留 Fatal，实际 {class:?}");
    };
    assert_eq!(*status, 403);
    assert_eq!(message, &error.message);
    assert_eq!(*upstream_code, error.upstream_code);
    mark_conversation_limited(&service, &id, &single("glm-5.3-flash"), &class, &error.message);
    assert_eq!(
        rotate::account_limit_reset_at(&service, &id, "glm-5.3-flash"),
        0,
        "缺失插件时不能根据提供商专属文案写入额度冷却"
    );
}

#[test]
fn that_one_argument_is_the_divider_between_a_day_and_ten_minutes() {
    let (_dir, service, id) = temp_service();
    // 同一个账号库里放两条账号：一条按「改后的写法」记账，一条按「改前的写法」
    // （同一个 rotate::mark_account_limited，只是恢复时刻写死 None）。
    // 同一份分类、同一句文案 —— 差别只有那一行实参。
    let pre_fix = service
        .store
        .add_account(
            &json!({"auth": {"accessToken": "at2"}, "account": {"uid": "quota-2"}}),
            None,
            None,
        )
        .expect("对照账号应当能建起来");
    let pre_fix_id = pre_fix["id"].as_str().expect("公开形态应带 id").to_string();

    let now = logging::now_ms();
    let reset_at = now + 3 * 60 * 60 * 1000;
    let message = "上游返回 403: insufficient quota";
    let class = UpstreamErrorClass::QuotaLimited {
        reset_at: Some(reset_at),
        message: message.to_string(),
        upstream_code: Some(4291200),
        status: 403,
    };
    mark_conversation_limited(&service, &id, &single("m-after"), &class, message);
    // 改前的那一发：另三个字段照旧，恢复时刻写成 None
    rotate::mark_account_limited(&service, &pre_fix_id, "m-before", 403, Some(4291200), None, message);

    let after = rotate::account_limit_reset_at(&service, &id, "m-after");
    let before = rotate::account_limit_reset_at(&service, &pre_fix_id, "m-before");
    assert_eq!(after, reset_at, "改后应透传适配器给的恢复时刻");
    let before_minutes = (before - now) / 60_000;
    assert!(
        before_minutes >= 9 && before_minutes <= 11,
        "改前落的是存储层兜底冷却（10 分钟），实际 {before_minutes} 分钟"
    );
    // 分水岭本身：同一份分类结果，两种写法差出 2 小时以上 —— 白撞节拍就是从这里来的
    assert!(
        after - before > 2 * 60 * 60 * 1000,
        "透传与写死 None 的差距应当是「一整天 vs 10 分钟」量级，实际差 {} 分钟",
        (after - before) / 60_000
    );
}

const APIG_TOO_LARGE_BODY: &str = r#"{"error_msg":"Request entity too large","error_code":"APIG.0201","request_id":"apig-test"}"#;

fn fatal(status: u16) -> UpstreamErrorClass {
    UpstreamErrorClass::Fatal {
        status,
        message: format!("上游返回 {status}"),
        upstream_code: None,
    }
}

/// 413 说的是「这份字节太大」，重发一遍没有任何会变的量 ⇒ 不消耗原地重发预算。
/// 改造前它落到兜底那一档，三次 ×5 秒间隔 + 每次约 13 秒往返 = 客户端的 60 秒
/// 等待墙先到，面板只剩「408 客户端在响应完成前断开」，真因（413）埋在明细里。
#[test]
fn a_payload_size_rejection_gets_no_in_place_retry() {
    assert!(
        PAYLOAD_SIZE_REJECTION_STATUSES.contains(&413),
        "413 应当在「按体积拒收」名单里"
    );
    assert!(
        fallback_retry_advice(&fatal(413), 3, 413).is_none(),
        "预算还剩 3 次也不该给 413 提原地重发"
    );
}

/// 反对照：其它 4xx/未知失败照旧走兜底原地重发（这条改动只放开"体积拒收"那一格，
/// 没有把 400 这类"含义由上游决定"的码一并排除）。404 已于 issue #255 单独豁免
/// （路由 / 模型名类确定性失败，见 `DETERMINISTIC_NOT_FOUND_STATUSES`），不在此列。
#[test]
fn other_fatal_statuses_still_get_the_fallback_resend() {
    for status in [400u16, 409] {
        assert!(
            fallback_retry_advice(&fatal(status), 3, status).is_some(),
            "HTTP {status} 的语义由上游决定，兜底原地重发的既有行为不该变"
        );
    }
    assert!(
        !TRANSIENT_RETRY_STATUSES.contains(&413),
        "413 不该被当成瞬时抖动（否则瞬时那一档会把它重发回去）"
    );
}

/// 端到端：打到真实返回 413 的替身上身，**只发一次**（改造前是 1 + 3 次）。
#[tokio::test]
async fn a_real_413_response_is_sent_once_and_handed_back() {
    let (transport, hits, task) =
        mock_upstream(413, "application/json; charset=utf-8", APIG_TOO_LARGE_BODY).await;
    let mut budget = RetryBudget::new(3);
    let capture = crate::server::core::debug_traffic::TrafficCapture::begin("payload-too-large");
    let telemetry = Arc::new(RequestTelemetry::new());
    // 适配器只提供「怎么判上游错误」这一半；413 的处置在**编排层**
    // （`transport::RetryBudget` + `fallback_retry_advice`），因此随便挑一个
    // 内置家即可。原先这里用 ZCode 的实例，它随实现搬到插件了 —— 换成本家
    // 走得通的 WorkBuddy，断言的仍是同一处语义。
    let result = send_with_retry(
        adapter_for(ProviderKind::WorkBuddy),
        &transport,
        &mut budget,
        Some(&capture),
        &std::sync::Arc::new(RequestTelemetry::new()),
        false,
        None,
        None,
    )
    .await;
    task.abort();
    let failure = match result {
        Ok(_) => panic!("HTTP 413 不该被当成成功流"),
        Err(failure) => failure,
    };
    assert_eq!(
        1,
        hits.load(Ordering::SeqCst),
        "体积拒收的失败应当一次就交回，不该原地重发"
    );
    assert!(
        matches!(failure.class, UpstreamErrorClass::Fatal { status: 413, .. }),
        "状态码 413 要原样带回，不该被折成别的失败"
    );
}

#[tokio::test]
async fn explicit_adapter_stop_survives_the_outer_group_retry_layer() {
    struct StoppingAdapter;
    impl ProviderAdapter for StoppingAdapter {
        fn kind(&self) -> ProviderKind { ProviderKind::WorkBuddy }
        fn list_models(&self) -> Vec<Value> { Vec::new() }
        fn build_chat_request(&self, account: &Value, body: &Value, headers: &axum::http::HeaderMap)
            -> Result<crate::server::core::providers::adapter::ChatRequestPlan, GatewayError> {
            adapter_for(self.kind()).build_chat_request(account, body, headers)
        }
        fn ensure_access_token<'a>(&'a self, store: &'a crate::server::core::account_store::AccountStore, id: &'a str)
            -> std::pin::Pin<Box<dyn std::future::Future<Output=Result<String, GatewayError>> + Send + 'a>> {
            adapter_for(self.kind()).ensure_access_token(store, id)
        }
        fn refresh_models<'a>(&'a self, store: &'a crate::server::core::account_store::AccountStore, id: &'a str, force: bool)
            -> std::pin::Pin<Box<dyn std::future::Future<Output=crate::server::core::providers::adapter::ModelRefreshOutcome> + Send + 'a>> {
            adapter_for(self.kind()).refresh_models(store, id, force)
        }
        fn classify_error(&self, status: u16, _body: &Value) -> UpstreamErrorClass { fatal(status) }
        fn retry_decision_async<'a>(&'a self, _status: u16, _body: &'a Value, _attempt: usize, _budget: usize)
            -> std::pin::Pin<Box<dyn std::future::Future<Output=RetryDecision> + Send + 'a>> {
            Box::pin(async { RetryDecision::Stop { reason: "upstream explicitly stopped".into() } })
        }
    }
    let (transport, hits, task) = mock_upstream(503, "application/json", "{\"error\":\"stop\"}").await;
    let result = send_with_retry(&StoppingAdapter, &transport, &mut RetryBudget::new(3), None,
        &Arc::new(RequestTelemetry::new()), false, None, None).await;
    task.abort();
    let failure = result.err().expect("503 is not a success");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(failure.error.retry_forbidden);
    assert!(!super::super::route_content::transient(&failure.error));
}

#[test]
fn a_deterministic_404_skips_the_in_place_resend() {
    // issue #255 的形状：OfficeAce 对目录里有、套餐里没有的名字回
    // `404 {"code":null,"message":"Invalid model."}`，旧判据把它当普通 Fatal，
    // 原地重发 3 次 × 5 秒才换号——客户端白等 15 秒，换来的还是同一个 404。
    let not_found = UpstreamErrorClass::Fatal {
        status: 404,
        upstream_code: None,
        message: "上游返回 404: {\"code\":null,\"message\":\"Invalid model.\"}".to_string(),
    };
    assert!(
        fallback_retry_advice(&not_found, 3, 404).is_none(),
        "名字类确定性失败不该再原地重发"
    );
    // 对照：普通 400 仍走原地重发（400 的语义由上游定，重发是安全默认）
    let bad_request = UpstreamErrorClass::Fatal {
        status: 400,
        upstream_code: None,
        message: "上游返回 400: whatever".to_string(),
    };
    assert!(
        fallback_retry_advice(&bad_request, 3, 400).is_some(),
        "404 的豁免不许顺手把 400 也豁免了"
    );
}

#[tokio::test]
async fn request_replay_guard_prevents_a_new_real_http_send() {
    let (transport, hits, task) = mock_upstream(503, "application/json", "{\"error\":\"busy\"}").await;
    let telemetry = Arc::new(RequestTelemetry::new());
    let guard = telemetry.replay_guard();
    let lease = guard.open_call().expect("fresh request admits one call");
    lease.preparation().freeze().expect("real preparation closes replay admission");
    lease.close();
    let failure = send_with_retry(adapter_for(ProviderKind::WorkBuddy), &transport,
        &mut RetryBudget::new(0), None, &telemetry, false, None, None)
        .await.err().expect("blocked request must return an error");
    task.abort();
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a blocked request must not send even once");
    assert_eq!(failure.error.code.as_deref(), Some("request_replay_blocked"));
    assert!(failure.error.retry_forbidden, "outer route retries must stop too");
}

#[tokio::test]
async fn request_replay_guard_is_retained_after_the_first_http_response() {
    let (transport, hits, task) = mock_upstream(200, "text/event-stream", "data: [DONE]\n\n").await;
    let telemetry = Arc::new(RequestTelemetry::new());
    let first = send_with_retry(adapter_for(ProviderKind::WorkBuddy), &transport,
        &mut RetryBudget::new(0), None, &telemetry, false, None, None).await;
    assert!(first.is_ok());
    drop(first);
    let guard = telemetry.replay_guard();
    let lease = guard.open_call().expect("fresh request admits one call");
    lease.preparation().freeze().expect("preparation closes replay admission");
    lease.close();
    telemetry.clear_active_attempt();
    telemetry.clear_uncommitted_error();
    let second = send_with_retry(adapter_for(ProviderKind::WorkBuddy), &transport,
        &mut RetryBudget::new(0), None, &telemetry, false, None, None).await;
    task.abort();
    assert_eq!(hits.load(Ordering::SeqCst), 1, "candidate/telemetry cleanup must not reset replay permission");
    let failure = second.err().expect("another call in the same request must fail");
    assert!(failure.error.retry_forbidden);
}

mod upstream_added_tests {
    use super::*;

/// 恢复事件要说清解除的是哪一层：共享冷却挡的是这一家的全部账号，只解除它时
/// 不能报成「这个账号对模型已恢复可用」。
#[test]
fn cooldown_cap_recovery_events_name_the_scope_that_was_cleared() {
    use crate::server::core::providers::{label_of, DEFAULT_PROVIDER_ID};

    let cleared = |account, model, provider| ClearedCooldown { account, model, provider };
    let events = |cleared, model_limit| {
        recovered_event_messages(cleared, model_limit, "主号", "m-cap", DEFAULT_PROVIDER_ID)
    };
    let provider = label_of(DEFAULT_PROVIDER_ID);

    // 账号自己的冷却、该模型的限额标记：文案与改动前逐字一致
    let account = ["账号「主号」对模型 m-cap 已恢复可用".to_string()];
    assert_eq!(events(cleared(true, false, false), false), account);
    assert_eq!(events(cleared(false, false, false), true), account);

    // 只解除了本家对这个模型的共享冷却
    let model_shared = format!("提供商「{provider}」对模型 m-cap 的共享冷却已解除（账号「主号」请求成功）");
    assert_eq!(events(cleared(false, true, false), false), [model_shared.clone()]);

    // 整家的共享条目被解除：说的是「对全部模型的那一条」；不说「全部模型恢复可用」——
    // 按模型的共享条目或账号级冷却可能还在
    let whole = format!("提供商「{provider}」对全部模型的共享冷却已解除（账号「主号」请求成功）");
    assert_eq!(events(cleared(false, false, true), false), [whole.clone()]);

    // 清掉几样就报几条：整家的与本模型的两条共享条目同时在（旧数据 / 导入才有的形状）
    assert_eq!(events(cleared(false, true, true), false), [whole.clone(), model_shared.clone()]);
    // 账号级与整家的同时解除
    assert_eq!(events(cleared(true, false, true), false), [account[0].clone(), whole.clone()]);
    // 三样同时解除
    assert_eq!(events(cleared(true, true, true), false), [account[0].clone(), whole, model_shared]);

    // 什么都没解除：不发事件
    assert!(events(cleared(false, false, false), false).is_empty());
}

}
