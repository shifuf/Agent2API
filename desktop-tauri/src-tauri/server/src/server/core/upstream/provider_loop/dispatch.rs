use std::time::Duration;
use super::budget::{RetryBudget, SharedSwitchBudget, take_switch};
use upstream::{rotate, cancellation, MAX_ROUTE_ATTEMPTS};
use serde_json::{json, Value};

use crate::server::config;
use crate::server::errors::GatewayError;
use crate::server::logging;

use super::super as upstream;
use super::helpers::model_of;
use super::queue::attempt_queue;
use upstream::connections::ConnectionGuard;
use upstream::payload::ProviderContext;
use upstream::{ForwardOutcome, InFlightGuard, UpstreamService};

/// 成功转流式时移交给响应流。
/// 转发入口：在候选家的全部账号里按全局优先级逐个尝试。
///
/// `slot` 是在途槽位凭证（`&mut` 是因为它只在**成功转为流式**时才被取走，
/// 失败重试时仍由本函数持有；见 `InFlightGuard` 的说明）。
/// `connections` 同理是账号级活跃连接的凭证：本函数按选中的账号改绑它，
pub(in super::super) async fn forward_with_providers(
    service: &UpstreamService,
    mut ctx: ProviderContext<'_>,
    slot: &mut Option<InFlightGuard>,
    connections: &mut ConnectionGuard,
) -> Result<ForwardOutcome, GatewayError> {
    upstream::route_rules_runtime::prepare(service, &mut ctx).await;
    let model = model_of(ctx.body);
    if ctx.routing.group.is_some() {
        let mut by_reason = serde_json::Map::new();
        for entry in &ctx.routing.group_projection.blocked {
            let Some(state) = entry.get("state").and_then(Value::as_str) else { continue; };
            let count = by_reason.get(state).and_then(Value::as_u64).unwrap_or(0) + 1;
            by_reason.insert(state.to_string(), Value::from(count));
        }
        ctx.telemetry.set_route_decision(json!({ "scope": ctx.routing.scope, "configSnapshot": ctx.routing.json(),
            "strategy": ctx.routing.settings.strategy.as_str(), "sticky": ctx.routing.settings.sticky.as_str(),
            "ordered": [], "blocked": ctx.routing.group_projection.blocked.iter().take(12).collect::<Vec<_>>(),
            "blockedByReason": by_reason,
            "orderedTotal": ctx.routing.group_projection.accounts.len(), "blockedTotal": ctx.routing.group_projection.blocked.len() }));
    }
    // 候选家来自 `route_for_forward`（目录里没有这个模型名时会回落成默认
    // provider 一家；模型有家承载但全被禁用时**不回落**，见那个函数）——
    // 本函数是唯一消费方，日志也打在这里。
    //
    // 例外：`ignore_model_gate`（模型测试的直达跳）不走按模型路由 —— 被测的行
    // 可能还没启用（先测通、再决定启不启用是测试的用法），「全被关闭 → 空链」
    // 的门禁会把被测对象挡在门外。候选直接取 Key 白名单（测试恒带
    // `provider_only`，就是被钉住的那一家）；发送侧的按家改写照常走生产语义，
    // 关闭的默认绑定解析不出目标、名字原样直发，见 `ForwardRequest` 的说明。
    let candidates = if let Some(provider) = &ctx.direct_provider {
        vec![provider.clone()]
    } else if ctx.routing.group.is_some() {
        ctx.routing.providers(Vec::new())
    } else if ctx.ignore_model_gate {
        ctx.key_scope
            .map(crate::server::core::key_scope::KeyScope::allowed_provider_ids)
            .unwrap_or_default()
    } else if let Some(operation) = ctx.images {
        ctx.routing.providers(crate::server::core::providers::images::operation_providers_for_scope(&model, ctx.key_scope, operation))
    } else if ctx.embeddings {
        ctx.routing.providers(crate::server::core::providers::embeddings::embedding_providers(&model))
    } else if ctx.rerank {
        ctx.routing.providers(crate::server::core::providers::rerank::rerank_providers(&model))
    } else if ctx.decision.is_some() {
        ctx.routing.providers(crate::server::core::providers::decisions::decision_providers(&model))
    } else {
        let available = crate::server::core::providers::catalog::forwarding_providers(&model);
        // 压缩目标在入口校验后被删除时应报错，不能落到普通请求的默认提供商兜底。
        ctx.routing.providers(available)
    };
    let candidates: Vec<_> = if ctx.images.is_some() || ctx.embeddings || ctx.rerank || ctx.decision.is_some() || ctx.routing.group.is_some() {
        candidates
    } else {
        candidates.into_iter().filter(|provider| {
            !crate::server::core::providers::images::provider_model_is_image(provider, &model)
                && !crate::server::core::providers::embeddings::provider_model_is_embedding(provider, &model)
                && !crate::server::core::providers::rerank::provider_model_is_rerank(provider, &model)
                && !crate::server::core::providers::decisions::provider_model_is_decision(provider, &model)
        }).collect()
    };
    if !ctx.compact_routed && ctx.routing.group.is_none() && crate::server::core::providers::catalog::providers_for_model(&model).is_empty() {
        logging::verbose(
            "[Upstream]",
            &format!(
                "模型 {} 不在聚合目录中，按默认提供商转发",
                if model.is_empty() { "(未指定)" } else { &model },
            ),
        );
    }
    if candidates.is_empty() {
        if ctx.routing.group.is_some() {
            return Err(GatewayError::with_status(503, "此路由组没有参与成员，请在路由页加入模型；未回退全局或默认提供商").with_code("route_empty"));
        }
        // 空链有两条来源（见 `route_for_forward`）：注册表里连默认 provider 都
        // 没有，或者这个名字的承载家**全被关闭**（那时不回落默认家）。后者是
        // 用户可操作的，文案要指出去哪儿改，不能只说「没有可用的提供商」。
        if crate::server::core::providers::catalog::model_blocked_everywhere(&model) {
            return Err(GatewayError::with_status(
                404,
                format!(
                    "模型已在网关中关闭: {model}。完整列表见 GET /v1/models"
                ),
            )
            .with_code("model_not_found"));
        }
        if let Some(profile) = &ctx.routing.profile {
            let hint = if !ctx.routing.scope.is_empty() {
                "请在路由页该模型的独立配置中添加或启用提供商"
            } else if profile.scope() == config::RoutingProviderScope::Selected {
                "请在路由页「全局配置 → 参与范围」中改为自动参与，或将提供商加入指定名单"
            } else {
                "请在路由页「全局配置」中恢复已停用的提供商"
            };
            return Err(GatewayError::with_status(
                503,
                format!("模型 {model} 没有可参与转发的提供商：当前路由的参与范围将候选全部排除。{hint}"),
            ));
        }
        if ctx.compact_routed {
            return Err(GatewayError::with_status(404, format!(
                "压缩目标模型 {model} 已不可用，未回退默认提供商或原模型"
            )).with_code("model_not_found"));
        }
        return Err(GatewayError::new("没有可用的提供商，无法转发"));
    }
    // ── Key 的可用提供商白名单（R9，参考 OmniProxy 的 `filterRoutesForKey`）──
    // 位置照抄 OmniProxy：**在候选链与选路之间**过滤 —— 候选链仍然是「哪些家
    // 能提供这个模型」（能力事实），白名单只把其中不被允许的那几家剔除。
    // 过滤与「全被排除时的错误」都在 `filter_by_key_scope` 里（它要能提前返回
    // 错误，所以返回 Result）。
    let candidates = filter_by_key_scope(
        candidates,
        ctx.key_scope,
        &model,
        &service.store,
        ctx.routing.group.is_some(),
    )?;
    let candidates = upstream::native_payload::filter_candidates(&ctx, candidates)?;
    // 候选链已是 id 空间（`route_for_forward` 的返回值，见 router 的模块头）：
    // 内置家与自定义家的 id 同列，自定义 id 直接透传给选路与分派。
    let provider_ids: Vec<&str> = candidates.iter().map(String::as_str).collect();
    // 映射扩池的提示：链比本名承载家长，说明追加了映射的提供商（选路顺序仍是
    // 原生优先）。用户看到请求落到映射家时，这里与发送侧的改写日志对得上。
    let with_mapping = crate::server::core::model_rules::shared()
        .mappings_of(&model)
        .len() > 0;
    logging::verbose(
        "[Upstream]",
        &format!(
            "候选提供商 {}（按账号全局优先级选路{}）",
            provider_ids.join(" / "),
            if with_mapping { "，含映射" } else { "" },
        ),
    );
    if ctx.images.is_none()
        && !ctx.embeddings
        && !ctx.rerank
        && ctx.decision.is_none()
        && ctx.pinned_account.is_none()
        && !ctx.ignore_model_gate
        && !ctx.compact_routed
        && !ctx.title_routed
        && !ctx.routing.requires_account()
        && ctx.direct_provider.is_none()
        && ctx.vision.is_none()
    {
        let group_id = ctx.routing.group.as_ref().map(|group| group.id.as_str());
        if let Some(parallel) = ctx.parallel_policy.settings.resolve_for(group_id, &model) {
            if let Some(outcome) = upstream::parallel_loop::try_forward_parallel(
                service,
                &ctx,
                &provider_ids,
                &parallel,
                slot,
                connections,
            )
            .await?
            {
                return Ok(outcome);
            }
        }
    }
    if ctx.routing.group.is_none() {
        let started = std::time::Instant::now();
        let work = Box::pin(attempt_queue(service, &ctx, &provider_ids, slot, connections));
        let outcome = crate::server::core::plugin_host::account_egress::scope(ctx.telemetry, work).await?;
        return upstream::route_content::deliver(outcome, ctx.telemetry.clone(), started, None, None, ctx.stream, None).await;
    }
    let client_stream = ctx.stream;
    ctx.stream = true;
    let held_slot = slot.take();
    let patience = ctx.routing.group.as_ref().map(|group| group.patience_ms()).unwrap_or(0);
    let mut patience_until = None;
    let sticky_generation = service.route.sticky_generation();
    let conv_key = ctx.routing.conversation_key(ctx.client_headers, ctx.body);
    let mut rounds = 0usize;
    let sticky_faults = ctx.routing.sticky_faults();
    // Only the no-switch boundary uses this request-wide exact-account resend
    // budget. The normal candidate queue keeps its own shared switch budget.
    let mut same_account_budget = RetryBudget::from_snapshot(ctx.error_policy.clone());
    same_account_budget.bind_usage(ctx.telemetry.retry_usage());
    let max_rounds = if sticky_faults {
        // Quota failures exclude accounts without freezing their channel. Count
        // candidates so a large account pool cannot exhaust the outer budget
        // before its remaining accounts or the next channel are considered.
        let candidates: std::collections::HashSet<_> = ctx.routing.group_projection.accounts.iter()
            .map(|account| crate::server::core::routing_groups::attempt_key(account)).collect();
        candidates.len().saturating_mul(2).saturating_add(1).max(3)
    } else { MAX_ROUTE_ATTEMPTS };
    loop {
        if ctx.telemetry.replay_guard().blocked() {
            return Err(upstream::replay_guard::blocked_error());
        }
        rounds += 1;
        let attempt_started = std::time::Instant::now();
        let previous_attempts = ctx.telemetry.snapshot().attempts_detail.len();
        ctx.telemetry.clear_active_attempt();
        *ctx.routing.attempt_health.lock().unwrap_or_else(|error| error.into_inner()) = None;
        let _pending_attempt = upstream::route_completion::PendingAttempt::new(service, &ctx.routing, ctx.telemetry.clone());
        // Heap the queue before task-local and timeout wrappers are constructed;
        // nested vision forwarding must not copy its large future on the stack.
        let work = Box::pin(attempt_queue(service, &ctx, &provider_ids, slot, connections));
        let result = upstream::route_content::during_send(crate::server::core::plugin_host::account_egress::scope(ctx.telemetry, work),
            &ctx.routing, ctx.telemetry, patience_until).await;
        let snapshot = ctx.telemetry.snapshot();
        let active_attempt = ctx.telemetry.active_attempt();
        let candidate_elapsed = active_attempt.as_ref().map(|attempt| attempt.started_at)
            .map(|at| logging::now_ms().saturating_sub(at).max(0) as u64).unwrap_or(0);
        let candidate_started = std::time::Instant::now().checked_sub(std::time::Duration::from_millis(candidate_elapsed)).unwrap_or(attempt_started);
        let candidate_id = active_attempt.map(|attempt| attempt.candidate_id).unwrap_or_default();
        let candidate = ctx.routing.group_projection.accounts.iter().find(|account| crate::server::core::routing_groups::attempt_key(account) == candidate_id);
        let first_seconds = candidate.and_then(|account| account.get("routingFirstToken")).and_then(Value::as_u64).unwrap_or(0);
        let patience = candidate.and_then(|account| account.get("routingPatience")).and_then(Value::as_i64)
            .map(|seconds| match seconds { n if n < 0 => 0, 0 => 60_000, n => n.min(240) as u64 * 1000 }).unwrap_or(patience);
        let has_alternative = upstream::route_content::has_alternative(ctx.telemetry, &ctx.routing.excluded);
        let deadline = if sticky_faults || (has_alternative && ctx.routing.settings.sticky != config::StickyMode::Strict) {
            (first_seconds > 0).then(|| std::time::Instant::now() + std::time::Duration::from_millis(first_seconds.saturating_mul(1000).saturating_sub(candidate_elapsed)))
        } else { None };
        let deadline = match (deadline, patience_until) { (Some(a), Some(b)) => Some(a.min(b)), (None, b) => b, (a, None) => a };
        let result = match result {
            Ok(ForwardOutcome::Stream { status, stream }) => upstream::route_content::hold(stream, deadline).await.map(|stream| ForwardOutcome::Stream { status, stream }),
            Ok(ForwardOutcome::Native(mut response)) => {
                let body = std::mem::replace(&mut response.body, upstream::native::NativeBody::Json(Value::Null));
                match body {
                    upstream::native::NativeBody::Stream(stream) => upstream::route_content::hold(stream, deadline).await.map(|stream| {
                        response.body = upstream::native::NativeBody::Stream(stream);
                        ForwardOutcome::Native(response)
                    }),
                    body => { response.body = body; Ok(ForwardOutcome::Native(response)) },
                }
            }
            other => other,
        };
        let lease = ctx.routing.attempt_health.lock().unwrap_or_else(|error| error.into_inner()).take();
        match result {
            Ok(outcome) => {
                let completion = upstream::route_completion::RouteCompletion::new(service, &ctx.routing, &conv_key, &model,
                    &candidate_id, &snapshot.account_id, candidate,
                    upstream::route_state::RouteState::conversation_source(ctx.client_headers, ctx.body), sticky_generation, lease);
                return upstream::route_content::deliver(outcome, ctx.telemetry.clone(), candidate_started,
                    Some(candidate_started.elapsed().as_secs_f64() * 1000.0), held_slot, client_stream, Some(completion)).await;
            }
            Err(mut error) => {
                ctx.telemetry.record_protocol_error(snapshot.provider.as_deref().unwrap_or(""),
                    &snapshot.account_id, &snapshot.upstream_model, &snapshot.upstream_protocol, &error, false);
                connections.rebind(None);
                if ctx.telemetry.cancel_token().is_some_and(|token| token.is_cancelled()) { return Err(error); }
                // Preserve the original failure and its channel-health accounting.
                // An armed request cannot enter another candidate or sticky retry.
                if ctx.telemetry.replay_guard().blocked() { error.retry_forbidden = true; }
                ctx.telemetry.finish_last_attempt(Some(error.status_code as i64), Some(&error.message));
                if sticky_faults && upstream::route_content::channel_fault(&error) {
                    // Local request construction can return a gateway error without
                    // contacting the channel. Settle only its actual dispatched attempt.
                    if let Some(lease) = lease.as_ref().filter(|lease|
                        ctx.telemetry.active_attempt().is_some_and(|attempt|
                            attempt.candidate_id == lease.candidate && attempt.dispatch.dispatched())) {
                        if let Some(failure) = ctx.routing.with_current_configuration(||
                            service.route.channel_failure(lease, ctx.routing.settings.breaker_timeout_seconds, logging::now_ms())) {
                            if error.routing_error.is_none() {
                                let decision = upstream::error_policy::for_error_with(&ctx.error_policy, snapshot.provider.as_deref().unwrap_or(""), &snapshot.upstream_model, &error, false);
                                upstream::error_policy::attach(&mut error, &decision);
                            }
                            if !upstream::route_content::transient(&error) || rounds >= max_rounds { return Err(error); }
                            let switch_total = ctx.error_policy.settings.switches as usize;
                            if ctx.routing.retry_exact || ctx.pinned_account.is_some() || ctx.routing.requires_account()
                                || switch_total == 0 || !rotate::allows_route_skip(service, &lease.candidate) {
                                error.routing_retry_same_account = true;
                            }
                            if error.routing_retry_same_account {
                                if ctx.telemetry.previous_protocol_error(snapshot.provider.as_deref().unwrap_or(""),
                                    &snapshot.account_id, &snapshot.upstream_model).is_some() { return Err(error); }
                                if failure.frozen_until.is_some() || !error.routing_error.as_ref().is_some_and(|decision| decision.retries()) {
                                    return Err(error);
                                }
                                let wait_ms = error.retry_after_secs.unwrap_or(0).saturating_mul(1000)
                                    .max(ctx.error_policy.settings.interval_seconds.saturating_mul(1000));
                                if !same_account_budget.take_retry(wait_ms) { return Err(error); }
                                ctx.routing.retry_candidate = Some(lease.candidate.clone());
                                ctx.routing.retry_exact = true;
                                if wait_ms > 0 {
                                    ctx.telemetry.note_attempt_retry("禁止换号，按预算重试原账号", Some(error.status_code as i64), wait_ms);
                                    let wait = Duration::from_millis(wait_ms);
                                    if let Some(cancel) = ctx.telemetry.cancel_token() {
                                        tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = cancel.cancelled() => return Err(cancellation::cancelled_error()) }
                                    } else { tokio::time::sleep(wait).await; }
                                }
                                ctx.telemetry.clear_uncommitted_error();
                                continue;
                            }
                            // First-content failures are discovered outside the
                            // queue. Carry every failed dispatch (not the bounded
                            // public attempt log) forward before choosing a next.
                            let failed = {
                                let mut failed = ctx.routing.failed_candidates.lock().unwrap_or_else(|error| error.into_inner());
                                if !failed.contains(&lease.candidate) { failed.push(lease.candidate.clone()); }
                                if let Some(decision) = error.routing_error.as_ref() {
                                    for account in &ctx.routing.group_projection.accounts {
                                        let matches = if decision.skips_provider() {
                                            crate::server::core::routing::provider_of(account) == snapshot.provider.as_deref().unwrap_or("")
                                        } else if decision.scope == config::error_policy::CooldownScope::Account {
                                            crate::server::core::routing::account_id(account) == Some(snapshot.account_id.as_str())
                                        } else { false };
                                        if matches {
                                            let candidate = crate::server::core::routing_groups::attempt_key(account);
                                            if !failed.contains(&candidate) { failed.push(candidate); }
                                        }
                                    }
                                }
                                failed.clone()
                            };
                            let mut next_routing = ctx.routing.clone();
                            for failed in &failed {
                                if !next_routing.excluded.contains(failed) { next_routing.excluded.push(failed.clone()); }
                            }
                            let keys = rotate::CooldownKeys::new(&model);
                            let mut switches_left = SharedSwitchBudget::capture(ctx.routing.switches_remaining.clone(), switch_total);
                            if rotate::pick_next_account(service, &provider_ids, &keys, &failed, ctx.pinned_account, &next_routing).is_some() {
                                if !take_switch(&mut switches_left, switch_total) { error.retry_forbidden = true; return Err(error); }
                                ctx.routing.excluded = next_routing.excluded;
                                ctx.routing.retry_candidate = None;
                                ctx.telemetry.clear_uncommitted_error();
                                continue;
                            }
                            if switches_left.remaining() == 0 { error.retry_forbidden = true; return Err(error); }
                            // An explicit switch action cannot replay the failed
                            // provider/account when no eligible next remains.
                            if error.routing_error.as_ref().is_some_and(|decision| !decision.retries()) { return Err(error); }
                            if failure.frozen_until.is_some() {
                                debug_assert!(failure.failures >= 2);
                                ctx.routing.retry_candidate = None;
                                ctx.telemetry.clear_uncommitted_error();
                                continue;
                            }
                            if !ctx.error_policy.settings.rules.iter().any(|rule| rule.statuses.contains(&(error.status_code as u16)) && rule.action == config::error_policy::ErrorAction::SwitchAccount) {
                                ctx.routing.retry_candidate = Some(lease.candidate.clone());
                                let wait = Duration::from_millis(error.retry_after_secs.unwrap_or(0).saturating_mul(1000)
                                    .max(config::retry_settings().delay_ms()));
                                if !wait.is_zero() {
                                    ctx.telemetry.note_attempt_retry("粘滞渠道首次失败，等待后重试当前渠道", Some(error.status_code as i64), wait.as_millis().min(u64::MAX as u128) as u64);
                                    if let Some(cancel) = ctx.telemetry.cancel_token() {
                                        tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = cancel.cancelled() => return Err(cancellation::cancelled_error()) }
                                    } else { tokio::time::sleep(wait).await; }
                                }
                                ctx.telemetry.clear_uncommitted_error();
                                continue;
                            }
                        }
                    }
                }
                if error.routing_retry_same_account { return Err(error); }
                ctx.routing.retry_candidate = None;
                if !upstream::route_content::transient(&error) || rounds >= max_rounds || ctx.routing.settings.sticky == config::StickyMode::Strict { return Err(error); }
                for attempt in snapshot.attempts_detail.iter().skip(previous_attempts) {
                    if !attempt.candidate_id.is_empty() && !ctx.routing.excluded.contains(&attempt.candidate_id) { ctx.routing.excluded.push(attempt.candidate_id.clone()); }
                }
                if !candidate_id.is_empty() && !ctx.routing.excluded.contains(&candidate_id) { ctx.routing.excluded.push(candidate_id); }
                if upstream::route_content::has_alternative(ctx.telemetry, &ctx.routing.excluded) {
                    ctx.telemetry.clear_uncommitted_error();
                    continue;
                }
                let until = *patience_until.get_or_insert_with(|| std::time::Instant::now() + std::time::Duration::from_millis(patience));
                if patience == 0 || std::time::Instant::now() >= until { return Err(error); }
                let wait = upstream::route_content::retry_delay(&error, rounds, until.saturating_duration_since(std::time::Instant::now()));
                ctx.telemetry.note_attempt_retry("路由成员暂时繁忙，等待后重试", Some(error.status_code as i64), wait.as_millis() as u64);
                if let Some(cancel) = ctx.telemetry.cancel_token() {
                    tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = cancel.cancelled() => return Err(cancellation::cancelled_error()) }
                } else { tokio::time::sleep(wait).await; }
                if std::time::Instant::now() >= until { return Err(error); }
                ctx.routing.excluded.clear();
                ctx.telemetry.clear_uncommitted_error();
            }
        }
    }
}

/// 按网关 Key 的**可用提供商**白名单过滤候选链（R9，照抄 OmniProxy 的
/// `filterRoutesForKey` 在「候选链与选路之间」的位置）。
///
/// 不把这个过滤塞进 `route_for_forward`：那个函数的返回值还背着别的语义
///（「未知模型」与「全被禁用」的区分，见它的模块头），而白名单是**逐请求**的
/// 东西，混进去会让「路由结果」变成与请求相关的量。
///
/// 候选链是 id 空间（内置家 + 自定义家同列）：`KeyScope` 的提供商白名单本来
/// 就是 id 字符串数组（见 `core::key_scope`），两种 id 直接可比 —— 自定义 id
/// 在这里不需要任何转换，勾了就放行、没勾就被剔除，与内置家同一判据。
///
/// ── 白名单把候选全部排除时给一条**可读错误**（本需求明确要求的一条）──
/// 照抄 OmniProxy「空候选必有明确 404」的做法（它那里也是
/// `fail(res, ..., 404, 'model_not_found')`），但文案要点出真正的原因：
/// 不是模型不存在，而是这把 Key 不允许提供它的那些家 —— 后者会让人去查
/// 「模型管理」页的启停，而真正要改的是 Key 的可用提供商。
///
/// 与同文件其它错误路径一样：**绝不静默失败、绝不 panic**
///（release 是 panic=abort，落到那个分支会带走整个桌面应用）。
pub(super) fn filter_by_key_scope(
    candidates: Vec<String>,
    scope: Option<&crate::server::core::key_scope::KeyScope>,
    model: &str,
    store: &crate::server::core::account_store::AccountStore,
    is_routing_group: bool,
) -> Result<Vec<String>, GatewayError> {
    let Some(scope) = scope.filter(|scope| scope.restricts_providers() || scope.restricts_accounts()) else {
        // 没有 scope / 提供商与账号维度均不限制 —— 原样放行
        return Ok(candidates);
    };
    let mut kept = candidates;
    if scope.restricts_providers() {
        kept.retain(|id| scope.allows_provider(id));
        if kept.is_empty() {
            logging::console_line(
                "[Security]",
                &format!(
                    "🚫 请求被网关 Key 的可用提供商拒绝: 模型 {model}（{}）",
                    scope.describe()
                ),
            );
            return Err(GatewayError::with_status(
                404,
                format!(
                    "模型 '{model}' 不可用：提供它的提供商都不在这把网关 Key 的可用提供商列表里（{}）",
                    scope.describe()
                ),
            )
            .with_code("model_not_found"));
        }
    }
    if !is_routing_group && scope.restricts_accounts() {
        let allowed_providers: std::collections::HashSet<String> = store
            .routing_snapshot()
            .accounts
            .iter()
            .filter(|account| {
                crate::server::core::routing::account_id(account)
                    .is_some_and(|id| scope.allows_account(id))
            })
            .map(|account| {
                crate::server::core::routing::provider_of(account).to_ascii_lowercase()
            })
            .collect();
        kept.retain(|id| allowed_providers.contains(&id.to_ascii_lowercase()));
        if kept.is_empty() {
            logging::console_line(
                "[Security]",
                &format!(
                    "🚫 请求被网关 Key 的指定账号拒绝: 模型 {model}（{}）",
                    scope.describe()
                ),
            );
            return Err(GatewayError::with_status(
                404,
                format!(
                    "模型 '{model}' 不可用：提供它的账号都不在这把网关 Key 的指定账号列表里（{}）",
                    scope.describe()
                ),
            )
            .with_code("model_not_found"));
        }
    }
    Ok(kept)
}
