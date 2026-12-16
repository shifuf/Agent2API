//! 并发请求单分支执行、首包探测与胜出成功钩子。

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::pin::Pin;
use std::task::{Context, Poll};
use futures::{Future, Stream, StreamExt};

use bytes::Bytes;
use serde_json::{json, Value};

use crate::server::core::custom_providers;
use crate::server::core::protocol::strip_internal_fields;
use crate::server::core::providers::adapter::{
    adapter_by_id_ready, UpstreamErrorClass, UpstreamResponse,
};
use crate::server::core::providers::readiness;
use crate::server::errors::{parse_quota_reset_at, GatewayError};
use crate::server::logging;

use super::cancellation::{self, CancelToken};
use super::connections::ConnectionGuard;
use super::error_policy_finish::StickyContext;
use super::payload::{send_body, ProviderContext, SendBody};
use super::provider_loop::{
    attempt_custom, attempt_stateful, recovered_event_messages, frame_policy_of, limit_model_label,
    log_aggregated, model_of, RetryBudget,
};
use super::request::TransportRequest;
use super::usage::RequestTelemetry;
use super::{
    account_label, describe_proxy, refusal, rotate, ForwardOutcome, RouteTarget, UpstreamService,
};

/// 单个并发分支成功就绪后的返回载荷。
pub(super) struct ParallelTargetSuccess {
    pub outcome: ForwardOutcome,
    pub target: RouteTarget,
    pub provider_id: String,
    pub wire_model: String,
    pub branch_telemetry: Arc<RequestTelemetry>,
    pub branch_connections: ConnectionGuard,
    pub is_custom: bool,
    pub is_stateful: bool,
    #[allow(dead_code)]
    pub adapter_supports_refresh: bool,
    pub completion: Option<super::route_completion::RouteCompletion>,
    pub cleanup: Option<ParallelWinnerCleanup>,
}

pub(super) fn isolated_parallel_routing(routing: &super::route_context::RequestRouting) -> super::route_context::RequestRouting {
    let mut routing = routing.clone();
    routing.attempt_health = Default::default();
    routing
}

fn arm_parallel_health(service: &UpstreamService, routing: &super::route_context::RequestRouting, target: &RouteTarget) -> Result<(), GatewayError> {
    if !routing.sticky_faults() { return Ok(()); }
    let mut lease = routing.attempt_health.lock().unwrap_or_else(|error| error.into_inner());
    if lease.is_some() { return Ok(()); }
    let candidate = target.attempt_key().unwrap_or_default();
    let now = logging::now_ms();
    *lease = Some(service.route.health.begin(&routing.scope, &candidate, now).map_err(|until| rotate::cooling_error(until, now))?);
    Ok(())
}

fn reserve_parallel_pools(service: &UpstreamService, routing: &super::route_context::RequestRouting, target: &RouteTarget, model: &str, conversation: &str) {
    if routing.group.is_none() { return; }
    let Some(account) = &target.account else { return; };
    let mut accounts = routing.group_projection.accounts.clone();
    if let Some(original) = accounts.iter_mut().find(|row| crate::server::core::routing_groups::attempt_key(row) == target.attempt_key().unwrap_or_default()) {
        *original = account.clone();
    }
    // Read RouteState before entering its cursor callback; the callback is pure.
    let sticky = service.route.snapshot_for_model(conversation, model, logging::now_ms(), routing.sticky_ttl()).sticky_hit;
    let pools = crate::server::core::routing::rotation_pools(&accounts);
    let entered = crate::server::core::routing::entered_rotation_pools(account, &accounts, sticky.as_deref());
    service.route.rotate_group(model, &pools, &routing.rotation_cursors, |_| ((), entered));
}

fn take_dispatched_lease(routing: &super::route_context::RequestRouting, telemetry: &RequestTelemetry) -> Option<super::route_health::ChannelLease> {
    routing.attempt_health.lock().unwrap_or_else(|error| error.into_inner()).take()
        .filter(|lease| telemetry.active_attempt().is_some_and(|attempt| attempt.candidate_id == lease.candidate && attempt.dispatch.dispatched()))
}

fn settle_parallel_failure(service: &UpstreamService, routing: &super::route_context::RequestRouting,
    telemetry: &RequestTelemetry, lease: Option<&super::route_health::ChannelLease>, error: &GatewayError) {
    if !telemetry.is_cancelled() && super::route_content::channel_fault(error) {
        if let Some(lease) = lease { routing.with_current_configuration(|| {
            service.route.channel_failure(lease, routing.settings.breaker_timeout_seconds, logging::now_ms());
        }); }
    }
}

pub(super) async fn execute_single_target_for_parallel(
    service: &UpstreamService, parent_ctx: &ProviderContext<'_>, target: RouteTarget,
    branch_telemetry: Arc<RequestTelemetry>, branch_cancel: Arc<CancelToken>,
    branch_connections: ConnectionGuard, degraded: bool,
) -> Result<ParallelTargetSuccess, GatewayError> {
    if branch_cancel.is_cancelled() { return Err(cancellation::cancelled_error()); }
    let mut ctx = parent_ctx.clone();
    if ctx.images.is_some() || ctx.embeddings || ctx.rerank || ctx.decision.is_some() {
        return Err(GatewayError::with_status(409, "并发请求目前仅适用于对话模型").with_code("parallel_mode_conflict"));
    }
    ctx.routing = isolated_parallel_routing(&parent_ctx.routing);
    let _pending = super::route_completion::PendingAttempt::new(service, &ctx.routing, branch_telemetry.clone());
    let sticky_generation = service.route.sticky_generation();
    let model = model_of(ctx.body);
    let wire_model = target.account.as_ref().map(|account| rotate::CooldownKeys::new(&model).for_account(account))
        .unwrap_or_else(|| rotate::CooldownKeys::new(&model).for_provider(&target.provider));
    let cleanup_source = target.account_id.as_deref().and_then(|id| service.store.capture_completion_cleanup(id, &wire_model));
    let provider_configuration = crate::server::config::with_completion_snapshot(&target.provider, |_, _, _, provider| provider.cloned()).flatten();
    let result = execute_single_target_inner(service, &ctx, target.clone(), branch_telemetry.clone(), branch_cancel, branch_connections, degraded).await;
    let lease = take_dispatched_lease(&ctx.routing, &branch_telemetry);
    match result {
        Ok(mut success) => {
            // A selected-only or locally generated result never commits remote health.
            if branch_telemetry.active_attempt().is_some_and(|attempt| attempt.dispatch.dispatched()) {
                let conversation = ctx.routing.conversation_key(ctx.client_headers, ctx.body);
                let candidate = target.attempt_key().unwrap_or_default();
                success.completion = Some(super::route_completion::RouteCompletion::new(service, &ctx.routing,
                    &conversation, &model_of(ctx.body), &candidate, target.account_id.as_deref().unwrap_or(""),
                    target.account.as_ref(), super::route_state::RouteState::conversation_source(ctx.client_headers, ctx.body),
                    sticky_generation, lease.clone()));
                success.cleanup = cleanup_source.map(|source| ParallelWinnerCleanup { service:service.clone(), target:target.clone(),
                    provider:success.provider_id.clone(), wire_model:success.wire_model.clone(), model,
                    is_custom:success.is_custom, is_stateful:success.is_stateful, routing:ctx.routing.clone(),
                    sticky_generation, lease, source, provider_configuration, error_policy:ctx.error_policy.clone(), #[cfg(test)] before_write:None });
            }
            Ok(success)
        }
        Err(mut error) => {
            if branch_telemetry.replay_guard().blocked() { error.retry_forbidden = true; }
            settle_parallel_failure(service, &ctx.routing, &branch_telemetry, lease.as_ref(), &error);
            Err(error)
        }
    }
}

/// 在独立分支遥测与独立连接凭证下，向单个候选目标发起一次完整请求（不内部换号）。
///
/// 并发期间不提前执行 `sticky_bind` / `backoff_clear` / `breaker_success` 等成功钩子，
/// 防止未胜出或被取消的分支污染会话粘滞与账号健康状态；确认胜出后由调度器统一落账。
async fn execute_single_target_inner(
    service: &UpstreamService,
    parent_ctx: &ProviderContext<'_>,
    target: RouteTarget,
    branch_telemetry: Arc<RequestTelemetry>,
    branch_cancel: Arc<CancelToken>,
    mut branch_connections: ConnectionGuard,
    degraded: bool,
) -> Result<ParallelTargetSuccess, GatewayError> {
    let mut ctx = parent_ctx.clone();
    ctx.telemetry = &branch_telemetry;

    let model = model_of(ctx.body);
    let model_label = if model.is_empty() { "(默认)".to_string() } else { model.clone() };
    let selected_model = target
        .account
        .as_ref()
        .and_then(crate::server::core::routing_groups::candidate_model)
        .map(str::to_string)
        .unwrap_or_else(|| model.clone());

    if let Some(decision) = target.decision.clone() {
        branch_telemetry.set_route_decision(decision);
    }
    if target.proxy_notice.is_some() && ctx.proxy_override.is_none() {
        return Err(GatewayError::with_status(
            400,
            "指定账号的代理不可用；未回退直连、系统代理或其他账号",
        )
        .with_code("account_proxy_unavailable"));
    }

    let direct = match ctx.proxy_override {
        Some(override_proxy) => override_proxy.is_direct(),
        None => target.account.as_ref().is_some_and(|account| {
            crate::server::core::proxies::is_direct_config(account.get("proxy"))
        }),
    };
    let egress_direct = match ctx.proxy_override {
        Some(override_proxy) => override_proxy.is_direct(),
        None => direct || (target.proxy.is_none()
            && !crate::server::core::custom_providers::is_custom_provider_id(&target.provider)
            && crate::server::core::providers::kind_from_id(&target.provider)
                .is_some_and(|kind| !crate::server::core::providers::adapter::adapter_for(kind).system_proxy_when_unset())),
    };
    crate::server::core::plugin_host::account_egress::select(
        &target.provider,
        target.account_id.as_deref().unwrap_or(""),
        target.proxy.as_ref(),
        egress_direct,
    );

    // 并发分支不做原地睡眠重发，快速失败交由并发窗口立即补位。
    let mut budget = RetryBudget::without_ordinary_resends(ctx.error_policy.clone());
    budget.model = selected_model.clone();
    let mut no_slot = None;

    // 1. 自定义提供商路径
    if custom_providers::is_custom_provider_id(&target.provider) {
        let provider_id = target.provider.clone();
        arm_parallel_health(service, &ctx.routing, &target)?;
        reserve_parallel_pools(service, &ctx.routing, &target, &model, &ctx.routing.conversation_key(ctx.client_headers, ctx.body));
        let outcome = attempt_custom(
            service,
            &ctx,
            target.clone(),
            &mut no_slot,
            &mut branch_connections,
            degraded,
            &mut budget,
            true,
        )
        .await?;
        let outcome = peek_ready_outcome(outcome, &branch_cancel, first_content_deadline(&target, &branch_telemetry)).await?;
        let wire_model = branch_telemetry.snapshot().upstream_model;
        return Ok(ParallelTargetSuccess {
            outcome,
            target,
            provider_id,
            wire_model,
            branch_telemetry,
            branch_connections,
            is_custom: true,
            is_stateful: false,
            adapter_supports_refresh: false,
            completion: None, cleanup: None,
        });
    }

    // 2. 获取适配器租约
    let ready = adapter_by_id_ready(&target.provider);
    let adapter_handle = tokio::select! {
        biased;
        _ = branch_cancel.cancelled() => return Err(cancellation::cancelled_error()),
        result = ready => result?,
    }
    .ok_or_else(|| {
        GatewayError::with_status(
            503,
            format!("账号所属提供商「{}」未知，无法转发", target.provider),
        )
    })?;
    let adapter = adapter_handle.as_ref();
    let provider_id = adapter.provider_id();

    // 3. 有状态（会话式）提供商路径
    if adapter.forwards_response() {
        arm_parallel_health(service, &ctx.routing, &target)?;
        reserve_parallel_pools(service, &ctx.routing, &target, &model, &ctx.routing.conversation_key(ctx.client_headers, ctx.body));
        let outcome = attempt_stateful(
            service,
            &ctx,
            provider_id,
            adapter,
            target.clone(),
            &mut no_slot,
            &mut branch_connections,
            degraded,
            &mut budget,
            true,
        )
        .await?;
        let outcome = crate::server::core::plugin_host::hold_adapter(outcome, adapter_handle);
        let outcome = peek_ready_outcome(outcome, &branch_cancel, first_content_deadline(&target, &branch_telemetry)).await?;
        let wire_model = branch_telemetry.snapshot().upstream_model;
        return Ok(ParallelTargetSuccess {
            outcome,
            target,
            provider_id: provider_id.to_string(),
            wire_model,
            branch_telemetry,
            branch_connections,
            is_custom: false,
            is_stateful: true,
            adapter_supports_refresh: false,
            completion: None, cleanup: None,
        });
    }

    // 4. 无状态提供商路径
    if target.account_id.is_none() && !adapter.allows_anonymous_default_session() {
        return Err(GatewayError::with_status(
            503,
            "没有可用账号，无账号可转发：请在账号页添加并启用账号",
        ));
    }
    let mut session = rotate::session_for(service, provider_id, target.account_id.as_deref()).await?;
    if let Some(account_id) = target.account_id.clone() {
        match adapter.ensure_access_token(&service.store, &account_id).await {
            Ok(_) => {
                if let Ok(fresh) = rotate::session_for(service, provider_id, Some(&account_id)).await {
                    session = fresh;
                }
            }
            Err(error) if crate::server::core::providers::subscriptions::contains(provider_id) => {
                let name = account_label(target.account.as_ref(), &account_id, &session);
                branch_telemetry.note_attempt(Some(&account_id), &name, provider_id);
                branch_telemetry.note_attempt_started(provider_id, &name);
                branch_telemetry
                    .finish_last_attempt(Some(i64::from(error.status_code)), Some(&error.message));
                return Err(error);
            }
            Err(_) => {}
        }
    }

    let attempt_account = account_label(
        target.account.as_ref(),
        target.account_id.as_deref().unwrap_or(""),
        &session,
    );
    branch_telemetry.note_quota_channel(target.account.as_ref());
    branch_telemetry.note_attempt(target.account_id.as_deref(), &attempt_account, provider_id);
    branch_telemetry.note_attempt_started(provider_id, &attempt_account);
    branch_telemetry.note_attempt_proxy(target.proxy.as_ref());
    if let Some(notice) = target.proxy_notice.as_deref() {
        branch_telemetry.note_attempt_notice(notice);
    }

    let subscription_native = ctx.native.filter(|native| {
        crate::server::core::providers::subscriptions::native_protocol(provider_id)
            == Some(native.protocol)
    });
    let account_pool = target
        .account
        .as_ref()
        .and_then(|account| account.get("pool"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let mut send_cache: HashMap<(&'static str, String, String, bool), SendBody<'_>> = HashMap::new();
    let mut conversation_ids = None;
    let started_at = logging::now_ms();
    let mut refreshed = false;
    let mut native_tools;

    let (response, wire_model, response_protocol, antigravity_session) = loop {
        if branch_cancel.is_cancelled() {
            return Err(cancellation::cancelled_error());
        }
        let cache_key = (provider_id, account_pool.clone(), selected_model.clone(), degraded);
        if !send_cache.contains_key(&cache_key) {
            let built = if let Some(native) = subscription_native {
                let mut prepared = super::native_payload::prepare(
                    &ctx,
                    native,
                    provider_id,
                    target.account.as_ref(),
                    degraded,
                )
                .map_err(|error| {
                    branch_telemetry
                        .finish_last_attempt(Some(i64::from(error.status_code)), Some(&error.message));
                    error
                })?;
                if ctx.direct_model.is_none() {
                    let requested = model_of(ctx.body);
                    let candidate = target
                        .account
                        .as_ref()
                        .and_then(crate::server::core::routing_groups::candidate_model);
                    let wire = match candidate {
                        Some(model) => crate::server::core::providers::catalog::direct_wire_target_for_provider(
                            model,
                            provider_id,
                        ),
                        None => crate::server::core::providers::catalog::wire_target_for_provider(
                            &requested,
                            provider_id,
                            target.account.as_ref(),
                        ),
                    };
                    prepared.wire_model = wire.model;
                    prepared.body.to_mut()["model"] = json!(prepared.wire_model);
                    prepared.wire_reasoning = super::payload::apply_reasoning(
                        &mut prepared.body,
                        provider_id,
                        &requested,
                        &prepared.wire_model,
                        wire.reasoning.as_deref(),
                    )
                    .await;
                }
                prepared
            } else {
                send_body(&ctx, provider_id, target.account.as_ref(), degraded)
                    .await
                    .map_err(|error| {
                        branch_telemetry.finish_last_attempt(
                            Some(i64::from(error.status_code)),
                            Some(&error.message),
                        );
                        error
                    })?
            };
            send_cache.insert(cache_key.clone(), built);
        }
        let send = send_cache
            .get(&cache_key)
            .ok_or_else(|| GatewayError::with_status(500, "发送体缓存异常"))?;
        let stripped = if crate::server::core::providers::subscriptions::native_protocol(provider_id).is_some() {
            std::borrow::Cow::Borrowed(send.body.as_ref())
        } else {
            strip_internal_fields(&send.body)
        };
        let body: &Value = &stripped;
        let wire_model = send.wire_model.clone();
        branch_telemetry.note_upstream_model(&wire_model);
        branch_telemetry.note_upstream_reasoning(send.wire_reasoning.clone());

        let planned = if subscription_native.is_some() {
            crate::server::core::providers::subscriptions::build_native_request(
                provider_id,
                &session,
                body,
                ctx.client_headers,
            )
        } else {
            adapter
                .build_chat_request_async(&session, body, ctx.client_headers)
                .await
        };
        let mut plan = match planned {
            Ok(plan) => plan,
            Err(error) => {
                branch_telemetry
                    .finish_last_attempt(Some(i64::from(error.status_code)), Some(&error.message));
                if i32::from(readiness::LOCAL_PRECONDITION_STATUS) == error.status_code {
                    return Err(error);
                }
                return Err(error);
            }
        };

        branch_telemetry.note_upstream_protocol(match plan.response {
            UpstreamResponse::Chat => "chat_completions",
            UpstreamResponse::Responses => "responses",
            UpstreamResponse::Anthropic => "anthropic",
            UpstreamResponse::AiSdkNdjson => "ai_sdk_ndjson",
            UpstreamResponse::AntigravityGemini => "gemini",
            UpstreamResponse::ChatglmSnapshot => "chatglm_snapshot",
            UpstreamResponse::Images(_) => "images",
        });
        if crate::server::core::providers::subscriptions::native_protocol(provider_id).is_some() {
            plan.body = strip_internal_fields(&plan.body).into_owned();
        }
        if plan.policy.respect_model_cooldown {
            let reset = target
                .account_id
                .as_deref()
                .map(|account_id| rotate::account_limit_reset_at(service, account_id, &wire_model))
                .unwrap_or(0);
            if reset > logging::now_ms() {
                let error = super::retry_after::with_reset(
                    GatewayError::with_status(
                        429,
                        format!(
                            "上游要求等待，当前账号对模型 {wire_model} 仍在冷却期，{} 后可重试",
                            crate::server::errors::format_reset_at_text(reset),
                        ),
                    )
                    .with_code("model_cooling_down"),
                    Some(reset),
                );
                branch_telemetry.finish_last_attempt(Some(429), Some(&error.message));
                return Err(error);
            }
        }
        if plan.policy.stable_conversation {
            if conversation_ids.is_none() {
                conversation_ids = Some(
                    super::conversation_ids::resolve(ctx.client_headers, ctx.body).map_err(|error| {
                        branch_telemetry.finish_last_attempt(
                            Some(i64::from(error.status_code)),
                            Some(&error.message),
                        );
                        error
                    })?,
                );
            }
            if let Some(ids) = &conversation_ids {
                ids.apply(&mut plan.headers);
            }
        }
        let user_agent = crate::server::core::user_agent::override_value(
            provider_id,
            session.get("userAgent").and_then(Value::as_str).unwrap_or(""),
        );
        crate::server::core::user_agent::apply(&mut plan.headers, user_agent);
        native_tools = if plan.policy.repair_native_tools {
            super::native_tools::declared_tools(&plan.body)
        } else {
            Vec::new()
        };
        let reasoning = plan.reasoning.clone().unwrap_or_else(|| {
            super::payload::outbound_reasoning_of(provider_id, &plan.body)
                .or_else(|| send.wire_reasoning.clone())
        });
        branch_telemetry.note_upstream_reasoning(reasoning);

        let payload = serde_json::to_string(&plan.body).map_err(|error| {
            let gateway = GatewayError::new(format!("请求体序列化失败: {error}"));
            branch_telemetry
                .finish_last_attempt(Some(i64::from(gateway.status_code)), Some(&gateway.message));
            gateway
        })?;
        logging::verbose(
            "[Parallel]",
            &format!(
                "并发发送 POST {} model={} provider={provider_id} 出口={}",
                plan.url,
                model_label,
                describe_proxy(target.proxy.as_ref()),
            ),
        );
        let transport = TransportRequest {
            url: plan.url,
            headers: plan.headers,
            payload,
            proxy: target.proxy.clone(),
            system_proxy_when_unset: target.proxy.is_none()
                && !direct
                && adapter.system_proxy_when_unset(),
        };
        budget.model = wire_model.clone();
        arm_parallel_health(service, &ctx.routing, &target)?;
        reserve_parallel_pools(service, &ctx.routing, &target, &model, &ctx.routing.conversation_key(ctx.client_headers, ctx.body));
        match super::error_policy_send::send_with_retry(
            adapter,
            &transport,
            &mut budget,
            None,
            &branch_telemetry,
            None,
            plan.policy.network.as_ref(),
        )
        .await
        {
            Ok(response) => {
                branch_telemetry
                    .finish_last_attempt(Some(i64::from(response.status().as_u16())), None);
                let antigravity_session = if plan.response == UpstreamResponse::AntigravityGemini {
                    plan.body
                        .pointer("/request/sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                } else {
                    String::new()
                };
                break (response, wire_model, plan.response, antigravity_session);
            }
            Err(failure) => {
                if branch_cancel.is_cancelled() {
                    return Err(cancellation::cancelled_error());
                }
                if let Some(account_id) = target.account_id.as_deref() {
                    let cooldown_until = if !failure.policy.suspend_account && failure.stop {
                        failure.policy.account_cooldown_until
                    } else {
                        None
                    };
                    super::error_policy_finish::persist_account_action(
                        &service.store,
                        account_id,
                        failure.policy.suspend_account,
                        cooldown_until,
                        &failure.policy.reason,
                    );
                }
                if !failure.stop
                    && !refreshed
                    && adapter.supports_refresh()
                    && matches!(failure.class, UpstreamErrorClass::TokenExpired { .. })
                {
                    refreshed = true;
                    let account_id = target.account_id.clone().unwrap_or_default();
                    let refresh_before = crate::server::core::blocking::in_place(|| {
                        service.store.credential_stamp(&account_id)
                    });
                    let refresh = adapter.refresh_access_token(&service.store, &account_id);
                    let refresh_result = tokio::select! {
                        biased;
                        _ = branch_cancel.cancelled() => return Err(cancellation::cancelled_error()),
                        result = refresh => result,
                    };
                    if refresh_result.is_ok() {
                        crate::server::core::blocking::in_place(|| {
                            crate::server::core::credential_maintenance::note_refresh_success(
                                &service.store,
                                &account_id,
                            );
                        });
                        if let Ok(fresh) =
                            rotate::session_for(service, provider_id, target.account_id.as_deref())
                                .await
                        {
                            branch_telemetry
                                .note_attempt_retry("登录凭证已刷新，在原账号重试一次", Some(401), 0);
                            session = fresh;
                            continue;
                        }
                    } else if let Err(refresh_error) = &refresh_result {
                        crate::server::core::blocking::in_place(|| {
                            crate::server::core::credential_maintenance::note_refresh_failure(
                                &service.store,
                                &account_id,
                                refresh_before,
                                refresh_error,
                            );
                        });
                    }
                }
                if matches!(failure.class, UpstreamErrorClass::TokenExpired { .. })
                    && !adapter.supports_refresh()
                {
                    if let Some(account_id) = target.account_id.as_deref() {
                        if !crate::server::core::blocking::in_place(|| {
                            service.store.needs_relogin(account_id)
                        }) {
                            crate::server::core::blocking::in_place(|| {
                                service.store.set_needs_relogin(
                                    account_id,
                                    Some("上游拒绝了这个登录态（会话已失效）"),
                                );
                            });
                        }
                    }
                }
                branch_telemetry.finish_last_attempt(
                    Some(i64::from(failure.error.status_code)),
                    Some(&failure.error.message),
                );
                return Err(failure.error);
            }
        }
    };

    logging::verbose(
        "[Parallel]",
        &format!(
            "并发分支收到上游响应 HTTP {}（{}ms）provider={provider_id}",
            response.status().as_u16(),
            logging::now_ms() - started_at,
        ),
    );
    let response = match response {
        super::images::ImageResponse::Complete(body) => {
            return Ok(ParallelTargetSuccess {
                outcome: ForwardOutcome::Completion { body },
                target,
                provider_id: provider_id.to_string(),
                wire_model,
                branch_telemetry,
                branch_connections,
                is_custom: false,
                is_stateful: false,
                adapter_supports_refresh: adapter.supports_refresh(),
                completion: None, cleanup: None,
            });
        }
        super::images::ImageResponse::Live(response) => response,
    };

    // 拒答门控
    enum ParallelGate {
        Live(reqwest::Response),
        Held(refusal::HeldHead),
        ResponsesChecked(super::native::CheckedResponsesStream),
    }
    let refusal_finishes = adapter.stream_refusal_finishes();
    let refusal_markers = adapter.stream_refusal_markers();
    let gate = if (!refusal_finishes.is_empty() || !refusal_markers.is_empty())
        && response_protocol == UpstreamResponse::Chat
        && response.status().is_success()
    {
        let head = refusal::hold_head(response, branch_telemetry.clone()).await;
        let refusal_hit = match refusal::matched_refusal_marker(&head.buffered, refusal_markers) {
            Some(marker) => Some((
                format!("上游以正文拒绝本次答复（命中标记「{marker}」）：本次答复不采纳"),
                true,
            )),
            None => head
                .finish_reason
                .as_deref()
                .filter(|finish| refusal::is_refusal(refusal_finishes, finish))
                .map(|finish| {
                    (
                        format!("上游拒答（finish_reason={finish}，疑似内容策略拦截）：本次答复不采纳"),
                        false,
                    )
                }),
        };
        if let Some((message, is_quota)) = refusal_hit {
            let reset = if is_quota {
                parse_quota_reset_at(&String::from_utf8_lossy(&head.buffered))
            } else {
                0
            };
            let class = if is_quota {
                UpstreamErrorClass::QuotaLimited {
                    status: 429,
                    message: message.clone(),
                    upstream_code: None,
                    reset_at: (reset > 0).then_some(reset),
                }
            } else {
                UpstreamErrorClass::ContentBlocked {
                    status: 502,
                    message: message.clone(),
                    upstream_code: None,
                }
            };
            let body = json!({
                "code": if is_quota { "quota_exhausted" } else { "content_blocked" },
                "message": message,
            });
            let decision = super::error_policy::decide_with(
                &budget.policy,
                provider_id,
                &wire_model,
                &class,
                if is_quota { 429 } else { 502 },
                &body,
                false,
                false,
            );
            let mut error = super::error_policy::classified_error(&class, &body);
            super::error_policy::attach(&mut error, &decision);
            branch_telemetry
                .finish_last_attempt(Some(i64::from(error.status_code)), Some(&error.message));
            return Err(error);
        }
        ParallelGate::Held(head)
    } else if response_protocol == UpstreamResponse::Responses
        && response.status().is_success()
        && super::native::is_event_stream_response(response.headers())
    {
        match super::native::check_responses_start(response, adapter, &branch_telemetry).await {
            Ok(checked) => ParallelGate::ResponsesChecked(checked),
            Err(failure) => {
                let status = u16::try_from(failure.error.status_code).unwrap_or(502);
                let decision = super::error_policy::decide_with(
                    &budget.policy,
                    provider_id,
                    &wire_model,
                    &failure.class,
                    status,
                    &failure.body,
                    false,
                    false,
                );
                let mut error = failure.error;
                super::error_policy::attach(&mut error, &decision);
                branch_telemetry.finish_last_attempt(
                    Some(i64::from(error.status_code)),
                    Some(&error.message),
                );
                return Err(error);
            }
        }
    } else {
        ParallelGate::Live(response)
    };

    let mut response_policy = frame_policy_of(adapter, &model);
    if ctx.routing.group.is_some() {
        response_policy.rewrite = Some(super::sse::ModelRewrite {
            requested: model.clone(),
        });
    }
    response_policy.native_tools = native_tools;

    let adapter_supports_refresh = adapter.supports_refresh();
    let outcome = match gate {
        ParallelGate::Held(head) => {
            let status = head.status;
            let source = head.into_stream(None);
            if ctx.stream {
                crate::server::core::plugin_host::hold_adapter(
                    ForwardOutcome::Stream {
                        status,
                        stream: Box::new(super::ForwardStream::from_translated(
                            source,
                            None,
                            branch_connections.handoff(),
                            branch_telemetry.clone(),
                            response_policy,
                        )),
                    },
                    adapter_handle,
                )
            } else {
                let aggregated = super::aggregate::aggregate_frame_stream(
                    source,
                    branch_telemetry.clone(),
                    response_policy,
                )
                .await?;
                log_aggregated(&aggregated);
                ForwardOutcome::Completion {
                    body: aggregated.body,
                }
            }
        }
        ParallelGate::ResponsesChecked(checked) => {
            if subscription_native.is_some() && response_protocol == UpstreamResponse::Responses {
                ForwardOutcome::Native(
                    super::native::receive_checked(
                        checked,
                        crate::server::core::protocol::native::WireProtocol::Responses,
                        &model,
                        ctx.stream,
                        branch_telemetry.clone(),
                        &mut no_slot,
                        &mut branch_connections,
                    )
                    .await?,
                )
            } else {
                let status = checked.status;
                let translated: futures::stream::BoxStream<'static, Result<Bytes, io::Error>> =
                    Box::pin(
                        super::responses_translate::ResponsesToChatStream::from_stream(
                            checked.source,
                            &wire_model,
                            &branch_telemetry,
                        ),
                    );
                if ctx.stream {
                    crate::server::core::plugin_host::hold_adapter(
                        ForwardOutcome::Stream {
                            status,
                            stream: Box::new(super::ForwardStream::from_translated(
                                translated,
                                None,
                                branch_connections.handoff(),
                                branch_telemetry.clone(),
                                response_policy,
                            )),
                        },
                        adapter_handle,
                    )
                } else {
                    let aggregated = super::aggregate::aggregate_frame_stream(
                        translated,
                        branch_telemetry.clone(),
                        response_policy,
                    )
                    .await?;
                    ForwardOutcome::Completion {
                        body: aggregated.body,
                    }
                }
            }
        }
        ParallelGate::Live(response) => {
            if subscription_native.is_some() && response_protocol == UpstreamResponse::Responses {
                ForwardOutcome::Native(
                    super::native::receive(
                        response,
                        crate::server::core::protocol::native::WireProtocol::Responses,
                        &model,
                        ctx.stream,
                        super::native::StreamStart::Immediate,
                        branch_telemetry.clone(),
                        &mut no_slot,
                        &mut branch_connections,
                    )
                    .await?,
                )
            } else if response_protocol != UpstreamResponse::Chat {
                let status = response.status().as_u16();
                let translated: futures::stream::BoxStream<'static, Result<Bytes, io::Error>> =
                    match response_protocol {
                        UpstreamResponse::Responses => Box::pin(
                            super::responses_translate::ResponsesToChatStream::new(
                                response,
                                &wire_model,
                                &branch_telemetry,
                            ),
                        ),
                        UpstreamResponse::Anthropic => {
                            Box::pin(super::translate::AnthropicToChatStream::new(
                                response,
                                &wire_model,
                                &branch_telemetry,
                            ))
                        }
                        UpstreamResponse::AiSdkNdjson => {
                            Box::pin(super::translate::AiSdkNdjsonToChatStream::new(
                                response,
                                &wire_model,
                                &branch_telemetry,
                            ))
                        }
                        UpstreamResponse::AntigravityGemini => {
                            Box::pin(super::translate::AntigravityToChatStream::new(
                                response,
                                &wire_model,
                                &antigravity_session,
                                &branch_telemetry,
                            ))
                        }
                        UpstreamResponse::ChatglmSnapshot => {
                            Box::pin(super::translate::ChatglmToChatStream::new(
                                response,
                                &wire_model,
                                &branch_telemetry,
                            ))
                        }
                        UpstreamResponse::Chat | UpstreamResponse::Images(_) => {
                            return Err(GatewayError::with_status(500, "内部协议分派异常"));
                        }
                    };
                if ctx.stream {
                    crate::server::core::plugin_host::hold_adapter(
                        ForwardOutcome::Stream {
                            status,
                            stream: Box::new(super::ForwardStream::from_translated(
                                translated,
                                None,
                                branch_connections.handoff(),
                                branch_telemetry.clone(),
                                response_policy,
                            )),
                        },
                        adapter_handle,
                    )
                } else {
                    let aggregated = super::aggregate::aggregate_frame_stream(
                        translated,
                        branch_telemetry.clone(),
                        response_policy,
                    )
                    .await?;
                    ForwardOutcome::Completion {
                        body: aggregated.body,
                    }
                }
            } else if ctx.stream {
                crate::server::core::plugin_host::hold_adapter(
                    ForwardOutcome::Stream {
                        status: response.status().as_u16(),
                        stream: Box::new(super::ForwardStream::new(
                            response,
                            None,
                            branch_connections.handoff(),
                            branch_telemetry.clone(),
                            response_policy,
                        )),
                    },
                    adapter_handle,
                )
            } else {
                let aggregated = super::aggregate::aggregate_sse_completion(
                    response,
                    branch_telemetry.clone(),
                    response_policy,
                )
                .await?;
                log_aggregated(&aggregated);
                ForwardOutcome::Completion {
                    body: aggregated.body,
                }
            }
        }
    };

    let outcome = peek_ready_outcome(outcome, &branch_cancel, first_content_deadline(&target, &branch_telemetry)).await?;
    Ok(ParallelTargetSuccess {
        outcome,
        target,
        provider_id: provider_id.to_string(),
        wire_model,
        branch_telemetry,
        branch_connections,
        is_custom: false,
        is_stateful: false,
        adapter_supports_refresh,
        completion: None, cleanup: None,
    })
}

pub(super) struct ParallelWinnerCleanup {
    service: UpstreamService, target: RouteTarget, provider: String, wire_model: String, model: String,
    is_custom: bool, is_stateful: bool, routing:super::route_context::RequestRouting, sticky_generation:u64,
    lease:Option<super::route_health::ChannelLease>, source:crate::server::core::account_store::policy_cooldowns::CompletionCleanupSource,
    provider_configuration:Option<Value>, error_policy:Arc<crate::server::config::error_policy::ErrorPolicySnapshot>,
    #[cfg(test)] before_write:Option<(tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>)>,
}
impl ParallelWinnerCleanup {
    async fn run(self) {
        #[cfg(test)] if let Some((ready, release)) = self.before_write { let _ = ready.send(()); let _ = release.await; }
        let label = account_label(self.target.account.as_ref(), self.target.account_id.as_deref().unwrap_or(""), &Value::Null);
        let clear_relogin = !self.is_custom && !self.is_stateful && self.provider != "codearts"
            && !crate::server::core::providers::subscriptions::contains(&self.provider);
        let store = self.service.store.clone(); let service = self.service.clone();
        let routing = self.routing; let generation = self.sticky_generation; let lease = self.lease; let source = self.source;
        let config_provider = self.provider.clone(); let provider_configuration = self.provider_configuration; let error_policy = self.error_policy;
        let cleared = crate::server::core::blocking::run(move || routing.with_current_completion_configuration(&config_provider, provider_configuration.as_ref(), &error_policy, || {
            let consume = || {
                if service.route.sticky_generation() != generation { return None; }
                store.finish_completion_cleanup(&source, clear_relogin)
            };
            if let Some(lease) = &lease { service.route.health.with_current_lease(lease, consume).flatten() }
            else { consume() }
        }).flatten()).await;
        let Ok(Some((cooldown, model_limit))) = cleared else { return; };
        let model_label = limit_model_label(&self.model, &self.wire_model);
        for message in recovered_event_messages(cooldown, model_limit, &label, &model_label, &self.provider) {
            rotate::report_limit_event("info", &message, None, Some(&label), &self.wire_model,
                None, 0, 0, None, &self.provider);
        }
    }
}

pub(super) async fn finish_selected_branch(
    _service: &UpstreamService, ctx: &ProviderContext<'_>, outcome: ForwardOutcome,
    _target: &RouteTarget, provider: &str, wire_model: &str, is_custom: bool, is_stateful: bool,
    telemetry: Arc<RequestTelemetry>, completion: Option<super::route_completion::RouteCompletion>, cleanup: Option<ParallelWinnerCleanup>,
) -> Result<ForwardOutcome, GatewayError> {
    let accepted = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let completion = completion.map(|completion| completion
        .with_success_policy((ctx.error_policy.settings.breaker && !is_custom && !is_stateful).then_some(ctx.error_policy.settings.breaker_successes as i64), provider, wire_model)
        .with_success_observer(accepted.clone()));
    let now = std::time::Instant::now();
    let elapsed = telemetry.active_attempt().map(|attempt| logging::now_ms().saturating_sub(attempt.started_at).max(0) as u64).unwrap_or(0);
    let started = now.checked_sub(std::time::Duration::from_millis(elapsed)).unwrap_or(now);
    let outcome = super::route_content::deliver(outcome, telemetry, started, Some(elapsed as f64), None, true, completion).await?;
    match outcome {
        ForwardOutcome::Stream { status, stream } => Ok(ForwardOutcome::Stream { status,
            stream: Box::new(CompletionCleanupStream::new(stream, accepted, cleanup)) }),
        ForwardOutcome::Native(mut native) => {
            if let super::native::NativeBody::Stream(stream) = native.body {
                native.body = super::native::NativeBody::Stream(Box::new(CompletionCleanupStream::new(stream, accepted, cleanup)));
            } else if accepted.load(std::sync::atomic::Ordering::Acquire) { if let Some(cleanup) = cleanup { cleanup.run().await; } }
            Ok(ForwardOutcome::Native(native))
        }
        other => { if accepted.load(std::sync::atomic::Ordering::Acquire) { if let Some(cleanup) = cleanup { cleanup.run().await; } } Ok(other) }
    }
}

struct CompletionCleanupStream {
    inner: super::route_content::ByteStream, accepted: Arc<std::sync::atomic::AtomicBool>,
    cleanup: Option<ParallelWinnerCleanup>, finishing: Option<Pin<Box<dyn Future<Output = ()> + Send>>>, ended: bool,
}
impl CompletionCleanupStream {
    fn new(inner: super::route_content::ByteStream, accepted: Arc<std::sync::atomic::AtomicBool>, cleanup: Option<ParallelWinnerCleanup>) -> Self {
        Self { inner, accepted, cleanup, finishing: None, ended: false }
    }
}
impl Stream for CompletionCleanupStream {
    type Item = Result<Bytes, io::Error>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.ended { return Poll::Ready(None); }
        if self.finishing.is_none() {
            match self.inner.poll_next_unpin(cx) {
                Poll::Ready(None) => {
                    let cleanup = self.cleanup.take();
                    if self.accepted.load(std::sync::atomic::Ordering::Acquire) {
                        self.finishing = cleanup.map(|cleanup| Box::pin(cleanup.run()) as Pin<Box<dyn Future<Output = ()> + Send>>);
                    }
                }
                other => return other,
            }
        }
        if let Some(finishing) = self.finishing.as_mut() { if finishing.as_mut().poll(cx).is_pending() { return Poll::Pending; } }
        self.ended = true;
        Poll::Ready(None)
    }
}

/// Wait for semantic output before selecting the winning branch. The common
/// probe preserves control frames, rejects empty terminals and bounds the prefix.
fn first_content_deadline(target: &RouteTarget, telemetry: &Arc<RequestTelemetry>) -> Option<std::time::Instant> {
    let seconds = target.account.as_ref().and_then(|account| account.get("routingFirstToken")).and_then(Value::as_u64).unwrap_or(0);
    if seconds == 0 { return None; }
    let elapsed = telemetry.active_attempt().map(|attempt| logging::now_ms().saturating_sub(attempt.started_at).max(0) as u64).unwrap_or(0);
    let remaining = seconds.saturating_mul(1000).saturating_sub(elapsed);
    Some(std::time::Instant::now() + std::time::Duration::from_millis(remaining))
}

async fn peek_ready_outcome(
    outcome: ForwardOutcome,
    branch_cancel: &Arc<CancelToken>,
    deadline: Option<std::time::Instant>,
) -> Result<ForwardOutcome, GatewayError> {
    match outcome {
        ForwardOutcome::Stream { status, stream } => Ok(ForwardOutcome::Stream {
            status, stream: hold_semantic_content(stream, branch_cancel, deadline).await?,
        }),
        ForwardOutcome::Native(mut native) => {
            if let super::native::NativeBody::Stream(stream) = native.body {
                native.body = super::native::NativeBody::Stream(hold_semantic_content(stream, branch_cancel, deadline).await?);
            }
            Ok(ForwardOutcome::Native(native))
        }
        other => Ok(other),
    }
}

async fn hold_semantic_content(
    stream: super::route_content::ByteStream,
    branch_cancel: &Arc<CancelToken>,
    deadline: Option<std::time::Instant>,
) -> Result<super::route_content::ByteStream, GatewayError> {
    tokio::select! {
        biased;
        _ = branch_cancel.cancelled() => Err(cancellation::cancelled_error()),
        result = super::route_content::hold(stream, deadline) => result,
    }
}

/// 给最终胜出的流挂上主请求的取消令牌（确保用户后续点「手动终止」仍能中断胜出流）。
pub(super) fn wrap_parent_cancel(
    outcome: ForwardOutcome,
    parent_cancel: Option<Arc<CancelToken>>,
) -> ForwardOutcome {
    let Some(token) = parent_cancel else {
        return outcome;
    };
    match outcome {
        ForwardOutcome::Stream { status, stream } => ForwardOutcome::Stream {
            status,
            stream: Box::new(cancellation::cancellable(Box::pin(stream), Some(token))),
        },
        ForwardOutcome::Native(mut native) => {
            if let super::native::NativeBody::Stream(stream) = native.body {
                native.body = super::native::NativeBody::Stream(Box::new(
                    cancellation::cancellable(Box::pin(stream), Some(token)),
                ));
            }
            ForwardOutcome::Native(native)
        }
        other => other,
    }
}

#[cfg(test)]
mod semantic_content_tests {
    use super::*;
    use futures::{Stream, StreamExt};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn heartbeat_and_role_prefix_wait_for_content_and_are_preserved() {
        let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(4);
        let source = futures::stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|item| (item, receiver))
        });
        let cancel = Arc::new(CancelToken::new());
        let mut task = tokio::spawn(async move { hold_semantic_content(Box::new(Box::pin(source)), &cancel, None).await });
        let prefix = b": keepalive\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n";
        sender.send(Ok(Bytes::from_static(prefix))).await.unwrap();
        assert!(tokio::time::timeout(std::time::Duration::from_millis(20), &mut task).await.is_err());
        let content = b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"reason\"}}]}\n\n";
        sender.send(Ok(Bytes::from_static(content))).await.unwrap();
        drop(sender);
        let mut stream = task.await.unwrap().unwrap();
        let mut output = Vec::new();
        while let Some(chunk) = stream.next().await { output.extend_from_slice(&chunk.unwrap()); }
        assert_eq!(output, [prefix.as_slice(), content.as_slice()].concat());
    }

    #[tokio::test]
    async fn empty_terminal_and_native_failure_cannot_win() {
        for bytes in [
            b": keepalive\n\ndata: [DONE]\n\n".as_slice(),
            b"data: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n".as_slice(),
            b"data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"fixture failure\"}}}\n\n".as_slice(),
        ] {
            let result = hold_semantic_content(Box::new(futures::stream::iter([Ok(Bytes::copy_from_slice(bytes))])), &Arc::new(CancelToken::new()), None).await;
            assert!(result.is_err());
        }
        let failure = GatewayError::with_status(429, "typed failure").with_retry_after_seconds(17);
        let result = hold_semantic_content(Box::new(futures::stream::iter([Err(io::Error::other(failure))])), &Arc::new(CancelToken::new()), None).await;
        let Err(error) = result else { panic!("typed error cannot win") };
        assert_eq!(error.status_code, 429);
        assert_eq!(error.retry_after_secs, Some(17));
    }

    #[tokio::test]
    async fn fragmented_native_tool_content_waits_for_a_complete_event() {
        let chunks = vec![
            Bytes::from_static(b"data: {\"type\":\"response.created\"}\n\n"),
            Bytes::from_static(b"data: {\"type\":\"response.function_call_arguments.delta\",\"delta\":\"{"),
            Bytes::from_static(b"}\"}\n\n"),
        ];
        let expected = chunks.iter().flat_map(|chunk| chunk.iter().copied()).collect::<Vec<_>>();
        let native = super::super::native::NativeResponse {
            protocol: crate::server::core::protocol::native::WireProtocol::Responses,
            status: 200, headers: Default::default(),
            body: super::super::native::NativeBody::Stream(Box::new(futures::stream::iter(chunks.into_iter().map(Ok)))),
        };
        let outcome = peek_ready_outcome(ForwardOutcome::Native(native), &Arc::new(CancelToken::new()), None).await.unwrap();
        let ForwardOutcome::Native(super::super::native::NativeResponse { body: super::super::native::NativeBody::Stream(mut stream), .. }) = outcome else { panic!("native stream expected") };
        let mut actual = Vec::new();
        while let Some(chunk) = stream.next().await { actual.extend_from_slice(&chunk.unwrap()); }
        assert_eq!(actual, expected);
    }

    struct PendingSource(Arc<AtomicUsize>);
    impl Stream for PendingSource {
        type Item = Result<Bytes, io::Error>;
        fn poll_next(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> { std::task::Poll::Pending }
    }
    impl Drop for PendingSource { fn drop(&mut self) { self.0.fetch_add(1, Ordering::SeqCst); } }

    #[tokio::test]
    async fn cancel_and_content_deadline_drop_the_waiting_upstream() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(CancelToken::new());
        cancel.cancel();
        let result = hold_semantic_content(Box::new(PendingSource(dropped.clone())), &cancel, None).await;
        let Err(error) = result else { panic!("cancelled branch cannot win") };
        assert_eq!(error.status_code, 408);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        let result = hold_semantic_content(Box::new(PendingSource(dropped.clone())), &Arc::new(CancelToken::new()), Some(std::time::Instant::now())).await;
        let Err(error) = result else { panic!("timed out branch cannot win") };
        assert_eq!(error.code.as_deref(), Some("route_first_content_timeout"));
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
    }
}

#[cfg(test)]
mod parallel_health_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use crate::server::core::{account_store::AccountStore, auth::AuthService};
    use super::super::route_context::RequestRouting;

    fn fixture() -> (tempfile::TempDir, UpstreamService, RequestRouting) {
        crate::server::config::init(None);
        let dir = tempfile::tempdir().unwrap();
        let store = AccountStore::with_db(Some(crate::server::db::Db::open(&dir.path().join("fixture.db")).unwrap()));
        let service = UpstreamService::new(store.clone(), AuthService::for_store(store));
        let mut route = RequestRouting::capture_request("Public-Mixed", &service.store, &json!({}), None, false, None).unwrap();
        route.settings.sticky = crate::server::config::StickyMode::Auto;
        route.group = Some(serde_json::from_value(json!({"id":"fixture","name":"fixture","model":"Public-Mixed","strategy":"order","sticky":"auto","members":[]})).unwrap());
        (dir, service, route)
    }

    fn context<'a>(route: RequestRouting, body: &'a Value, telemetry: &'a Arc<RequestTelemetry>,
        headers: &'a axum::http::HeaderMap, sanitize: &'a crate::server::config::SanitizeSettings,
        prompt_providers: &'a std::collections::BTreeMap<String, crate::server::config::ProviderPrompt>) -> ProviderContext<'a> {
        ProviderContext { body, native:None, routing:route, error_policy:crate::server::config::error_policy::snapshot(),
            parallel_policy:crate::server::config::parallel_policy::snapshot(), vision:None, direct_provider:None, direct_model:None,
            compact_routed:false, title_routed:false, stream:true, images:None, embeddings:false, rerank:false, decision:None,
            client_headers:headers, telemetry, sanitize, developer_role_compat:false,
            privacy:Arc::new(crate::server::core::privacy::CompiledPrivacySettings::compile(Default::default()).unwrap()),
            privacy_vault:crate::server::core::privacy::RequestVault::ephemeral_opaque(), image_compress:Default::default(),
            prompt:crate::server::core::prompt::PromptPlan::new(crate::server::core::prompt::PromptChoice {
                mode:crate::server::core::prompt::PromptMode::Passthrough, text:"", source:crate::server::core::prompt::PromptSource::None }, prompt_providers, &[], false),
            preserve_system_prompt:true, key_scope:None, pinned_account:None, ignore_model_gate:false, proxy_override:None }
    }

    #[test]
    fn parallel_failure_honors_preparation_and_typed_replay_barriers_even_with_a_switch_policy() {
        crate::test_support::isolated(concat!(module_path!(), "::parallel_failure_honors_preparation_and_typed_replay_barriers_even_with_a_switch_policy"), || {
            let (_dir, service, route) = fixture();
            let target = target("one");
            let parent = Arc::new(RequestTelemetry::new());
            let headers = axum::http::HeaderMap::new(); let sanitize = Default::default(); let prompts = Default::default();
            let body = json!({"model":"Public-Mixed","messages":[{"role":"user","content":"fixture"}]});
            let ctx = context(route, &body, &parent, &headers, &sanitize, &prompts);
            for barrier in ["typed", "preparation", "response"] {
                let branch = Arc::new(RequestTelemetry::new());
                let guard = branch.replay_guard();
                let call = guard.open_call().unwrap();
                if barrier == "preparation" { call.preparation().freeze().unwrap(); }
                if barrier == "response" { branch.note_first_content(logging::now_ms()); }
                let mut error = GatewayError::with_status(502, "unsafe fixture failure");
                error.retry_forbidden = barrier == "typed";
                let decision = super::super::error_policy::for_error_with(&ctx.error_policy, "fixture", "Wire-Model", &error, false);
                assert!(decision.switches()); assert!(!decision.hard_stop);
                error.routing_error = Some(decision);
                let result = super::super::error_policy_finish::record_parallel_failure(&service, &ctx, &["fixture"],
                    &rotate::CooldownKeys::new("Public-Mixed"), &target, &mut error, &branch,
                    StickyContext { key:"", model:"Public-Mixed", generation:service.route.sticky_generation() });
                assert!(result.stop_dispatch); assert!(!result.can_refill); assert!(error.retry_forbidden);
                assert!(!parent.replay_guard().blocked(), "the scheduler must consult the failed branch guard");
            }
            let branch = Arc::new(RequestTelemetry::new());
            let mut invalid = GatewayError::with_status(400, "invalid request field");
            let result = super::super::error_policy_finish::record_parallel_failure(&service, &ctx, &["fixture"],
                &rotate::CooldownKeys::new("Public-Mixed"), &target, &mut invalid, &branch,
                StickyContext { key:"", model:"Public-Mixed", generation:service.route.sticky_generation() });
            assert!(result.hard_stop); assert!(!result.can_refill); assert!(!result.stop_dispatch);
            assert!(!invalid.routing_error.as_ref().unwrap().deprioritizes());
        });
    }

    #[test]
    fn queued_eof_cleanup_cannot_clear_reconfigured_or_new_account_state() {
        crate::test_support::isolated(concat!(module_path!(), "::queued_eof_cleanup_cannot_clear_reconfigured_or_new_account_state"), || {
            crate::test_support::runtime().block_on(async {
                for change in ["account", "routing", "provider", "policy"] {
                    let (_dir, service, _) = fixture();
                    let provider = "custom-queued-cleanup";
                    crate::server::config::update_raw_field(custom_providers::KEY_CUSTOM_PROVIDERS, json!([{
                        "id":provider,"name":provider,"protocol":"openai","baseUrl":"http://127.0.0.1:1/v1","enabled":true,
                        "models":[{"id":"Wire-Model","enabled":true}]
                    }]));
                    let account = service.store.add_custom_account(provider, &json!({"apiKey":"synthetic-upstream"}), Some("fixture")).unwrap().account;
                    let id = account["id"].as_str().unwrap().to_string();
                    service.store.mark_rate_limited(&id, "Wire-Model", 429, None, Some((logging::now_ms()+60_000) as f64), "old cooldown").unwrap();
                    service.store.set_needs_relogin(&id, Some("old login state"));
                    let mut route = RequestRouting::capture_request("Public-Mixed", &service.store, &json!({}), None, false, None).unwrap();
                    route.settings.sticky = crate::server::config::StickyMode::Auto;
                    let target = RouteTarget { provider:provider.into(), account_id:Some(id.clone()), account:Some(account),
                        proxy:None, priority:None, proxy_notice:None, decision:None };
                    let source = service.store.capture_completion_cleanup(&id, "Wire-Model").unwrap();
                    let (ready, started) = tokio::sync::oneshot::channel(); let (release, released) = tokio::sync::oneshot::channel();
                    let cleanup = ParallelWinnerCleanup { service:service.clone(), target, provider:provider.into(), wire_model:"Wire-Model".into(),
                        model:"Public-Mixed".into(), is_custom:false, is_stateful:false, routing:route.clone(),
                        sticky_generation:service.route.sticky_generation(), lease:None, source,
                        provider_configuration:crate::server::config::with_completion_snapshot(provider, |_, _, _, provider| provider.cloned()).flatten(),
                        error_policy:crate::server::config::error_policy::snapshot(), before_write:Some((ready, released)) };
                    let mut stream = CompletionCleanupStream::new(Box::new(futures::stream::empty()), Arc::new(AtomicBool::new(true)), Some(cleanup));
                    let task = tokio::spawn(async move { assert!(stream.next().await.is_none()); });
                    started.await.unwrap();
                    if change == "routing" {
                        crate::server::config::set_routing(crate::server::config::RoutingPatch { sink:Some(!route.settings.sink), ..Default::default() });
                    } else if change == "provider" {
                        let mut providers = custom_providers::list(); providers[0]["baseUrl"] = "http://127.0.0.1:2/v1".into();
                        crate::server::config::update_raw_field(custom_providers::KEY_CUSTOM_PROVIDERS, json!(providers));
                        assert!(route.with_current_configuration(|| ()).is_some(), "provider-only changes retain routing identity");
                    } else if change == "policy" {
                        let policy = crate::server::config::error_policy::snapshot();
                        crate::server::config::set_retry(crate::server::config::RetryPatch { count:Some(policy.settings.resends as i64 + 1), ..Default::default() });
                        assert!(!Arc::ptr_eq(&policy, &crate::server::config::error_policy::snapshot()), "the public retry update replaces the effective policy snapshot");
                        assert!(route.with_current_configuration(|| ()).is_some(), "retry-only changes retain routing identity");
                    } else {
                        service.store.mark_rate_limited(&id, "Wire-Model", 429, None, Some((logging::now_ms()+120_000) as f64), "new cooldown").unwrap();
                        service.store.set_needs_relogin(&id, Some("new login state"));
                    }
                    release.send(()).unwrap(); task.await.unwrap();
                    let account = service.store.public_account_snapshot(&id).unwrap();
                    assert!(account["rateLimits"]["Wire-Model"].is_object(), "queued cleanup crossed the {change} mutation"); assert_eq!(account["needsRelogin"], true);
                    if change == "account" { assert_eq!(account["needsReloginReason"], "new login state"); }
                }
            });
        });
    }

    #[test]
    fn real_custom_ready_loser_and_prefix_failure_keep_cooldown_until_completed_winner() {
        crate::test_support::isolated(concat!(module_path!(), "::real_custom_ready_loser_and_prefix_failure_keep_cooldown_until_completed_winner"), || {
            crate::test_support::runtime().block_on(async {
                let (_dir, service, _) = fixture();
                let hits = Arc::new(AtomicUsize::new(0)); let received = hits.clone();
                let app = axum::Router::new().fallback(move || {
                    let attempt = received.fetch_add(1, Ordering::SeqCst);
                    async move {
                        let text = if attempt == 1 { "data: {\"error\":{\"message\":\"fixture stream failed\"}}\n\n" }
                            else { "data: {\"choices\":[{\"delta\":{\"content\":\"answer\"}}]}\n\ndata: [DONE]\n\n" };
                        ([ (axum::http::header::CONTENT_TYPE, "text/event-stream") ], text)
                    }
                });
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); let address = listener.local_addr().unwrap();
                let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
                let provider = "custom-parallel-cooldown";
                crate::server::config::update_raw_field(custom_providers::KEY_CUSTOM_PROVIDERS, json!([{
                    "id":provider,"name":provider,"protocol":"openai","baseUrl":format!("http://{address}/v1"),"enabled":true,
                    "models":[{"id":"Wire-Model","enabled":true}],"mappings":[{"alias":"Public-Mixed","target":"Wire-Model","enabled":true}]
                }]));
                let account = service.store.add_custom_account(provider, &json!({"apiKey":"synthetic-upstream","proxy":{"source":"direct"}}), Some("fixture")).unwrap().account;
                let id = account["id"].as_str().unwrap().to_string();
                let candidate = format!("member\0{id}");
                let mut account = account; account["routingCandidateId"] = candidate.clone().into(); account["routingModel"] = "Wire-Model".into();
                let target = RouteTarget { provider:provider.into(), account_id:Some(id.clone()), account:Some(account), proxy:None,
                    priority:None, proxy_notice:None, decision:Some(json!({"pickedCandidate":candidate})) };
                let mut route = RequestRouting::capture_request("Public-Mixed", &service.store, &json!({}), None, false, None).unwrap();
                route.settings.sticky = crate::server::config::StickyMode::Auto;
                route.group = Some(serde_json::from_value(json!({"id":"fixture","name":"fixture","model":"Public-Mixed","strategy":"order","sticky":"auto","members":[]})).unwrap());
                route.group_projection.accounts = vec![target.account.clone().unwrap()];
                let parent = Arc::new(RequestTelemetry::new()); let headers = axum::http::HeaderMap::new();
                let sanitize = Default::default(); let prompts = Default::default();
                let body = json!({"model":"Public-Mixed","stream":true,"messages":[{"role":"user","content":"fixture"}]});
                let ctx = context(route, &body, &parent, &headers, &sanitize, &prompts);
                for attempt in 0..3 {
                    service.store.mark_rate_limited(&id, "Wire-Model", 429, None, Some((logging::now_ms()+60_000) as f64), "fixture cooldown").unwrap();
                    let cancel = Arc::new(CancelToken::new()); let telemetry = parent.for_parallel_branch(cancel.clone());
                    let result = execute_single_target_for_parallel(&service, &ctx, target.clone(), telemetry, cancel,
                        ConnectionGuard::new(service.connections.clone()), false).await;
                    assert!(service.store.public_account_snapshot(&id).unwrap()["rateLimits"]["Wire-Model"].is_object(), "helper must not clear a ready or failing branch");
                    if attempt == 1 { assert!(result.is_err()); continue; }
                    let success = result.unwrap();
                    if attempt == 0 { drop(success); continue; }
                    let mut outcome = finish_selected_branch(&service, &ctx, success.outcome, &success.target, &success.provider_id,
                        &success.wire_model, true, false, success.branch_telemetry, success.completion, success.cleanup).await.unwrap();
                    let ForwardOutcome::Stream { stream, .. } = &mut outcome else { panic!("stream") };
                    assert!(stream.next().await.unwrap().is_ok());
                    assert!(service.store.public_account_snapshot(&id).unwrap()["rateLimits"]["Wire-Model"].is_object());
                    while stream.next().await.is_some() {}
                    assert!(service.store.public_account_snapshot(&id).unwrap()["rateLimits"]["Wire-Model"].is_null(), "only the completed winning response clears cooldown");
                }
                assert_eq!(hits.load(Ordering::SeqCst), 3); server.abort();
            });
        });
    }

    fn target(id: &str) -> RouteTarget {
        let candidate = format!("member\0{id}");
        RouteTarget { provider: "fixture".into(), account_id: Some(id.into()),
            account: Some(json!({"id":id,"provider":"fixture","routingCandidateId":candidate,"routingModel":"Wire-Model"})),
            proxy: None, priority: None, proxy_notice: None, decision: Some(json!({"pickedCandidate":candidate})) }
    }

    fn telemetry(target: &RouteTarget) -> Arc<RequestTelemetry> {
        let telemetry = Arc::new(RequestTelemetry::new());
        telemetry.set_route_decision(target.decision.clone().unwrap());
        telemetry.note_attempt(target.account_id.as_deref(), "fixture", "fixture");
        telemetry.note_attempt_started("fixture", "fixture");
        telemetry
    }

    fn completion(service: &UpstreamService, route: &RequestRouting, target: &RouteTarget,
        lease: Option<super::super::route_health::ChannelLease>) -> super::super::route_completion::RouteCompletion {
        super::super::route_completion::RouteCompletion::new(service, route, "conversation", &route.scope,
            &target.attempt_key().unwrap(), target.account_id.as_deref().unwrap(), target.account.as_ref(),
            "fixture", service.route.sticky_generation(), lease)
    }

    #[test]
    fn branch_lease_slots_are_isolated_but_scope_and_request_budgets_stay_shared() {
        crate::test_support::isolated(concat!(module_path!(), "::branch_lease_slots_are_isolated_but_scope_and_request_budgets_stay_shared"), || {
            let (_dir, _service, route) = fixture();
            let first = isolated_parallel_routing(&route);
            let second = isolated_parallel_routing(&route);
            assert!(!Arc::ptr_eq(&first.attempt_health, &second.attempt_health));
            assert!(!Arc::ptr_eq(&first.attempt_health, &route.attempt_health));
            assert!(Arc::ptr_eq(&first.switches_remaining, &second.switches_remaining));
            assert!(Arc::ptr_eq(&first.failed_candidates, &second.failed_candidates));
            assert_eq!(first.scope, route.scope);
        });
    }

    #[test]
    fn simultaneous_nested_pool_entries_reserve_each_pool_only_once() {
        crate::test_support::isolated(concat!(module_path!(), "::simultaneous_nested_pool_entries_reserve_each_pool_only_once"), || {
            let (_dir, service, mut route) = fixture();
            let mut first = target("one");
            let mut second = target("two");
            for (target, child, member) in [(&mut first, "child-a", "leaf-a"), (&mut second, "child-b", "leaf-b")] {
                let account = target.account.as_mut().unwrap();
                account["routingCandidateId"] = format!("{member}\0{}", target.account_id.as_deref().unwrap()).into();
                account["routingStrategyPath"] = json!([
                    {"groupId":"outer","memberId":child,"strategy":"rotate","sticky":"off"},
                    {"groupId":child,"memberId":member,"strategy":"rotate","sticky":"off"}
                ]);
            }
            route.group_projection.accounts = vec![first.account.clone().unwrap(), second.account.clone().unwrap()];
            let one = isolated_parallel_routing(&route);
            let two = isolated_parallel_routing(&route);
            std::thread::scope(|scope| {
                scope.spawn(|| reserve_parallel_pools(&service, &one, &first, "Public-Mixed", ""));
                scope.spawn(|| reserve_parallel_pools(&service, &two, &second, "Public-Mixed", ""));
            });
            reserve_parallel_pools(&service, &one, &first, "Public-Mixed", "");
            let pools = crate::server::core::routing::rotation_pools(&route.group_projection.accounts);
            let fresh = std::sync::Mutex::new(HashMap::new());
            let counters = service.route.rotate_group("Public-Mixed", &pools, &fresh, |counters| (counters.clone(), Vec::new()));
            assert_eq!(counters.get("outer"), Some(&1));
            assert_eq!(counters.get("child-a"), Some(&1));
            assert_eq!(counters.get("child-b"), Some(&1));
            assert_eq!(counters.get("\0leaf:leaf-a"), Some(&1));
            assert_eq!(counters.get("\0leaf:leaf-b"), Some(&1));
        });
    }

    #[test]
    fn two_real_http_failures_freeze_the_member_but_cancel_and_preparation_do_not() {
        crate::test_support::isolated(concat!(module_path!(), "::two_real_http_failures_freeze_the_member_but_cancel_and_preparation_do_not"), || {
            crate::test_support::runtime().block_on(async {
                let (_dir, service, route) = fixture();
                let hits = Arc::new(AtomicUsize::new(0));
                let received = hits.clone();
                let app = axum::Router::new().fallback(move || { received.fetch_add(1, Ordering::SeqCst); async { (axum::http::StatusCode::BAD_GATEWAY, "fixture") } });
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
                let first = target("one");
                let local_route = isolated_parallel_routing(&route);
                let local = telemetry(&first);
                arm_parallel_health(&service, &local_route, &first).unwrap();
                drop(super::super::route_completion::PendingAttempt::new(&service, &local_route, local));
                assert_eq!(service.route.health.failed_candidate(&route.scope, &first.attempt_key().unwrap()), None);
                for (id, cancel) in [("cancel", true), ("one", false), ("two", false)] {
                    let target = target(id);
                    let branch = isolated_parallel_routing(&route);
                    let telemetry = telemetry(&target);
                    let token = Arc::new(CancelToken::new()); telemetry.set_cancel_token(token.clone());
                    arm_parallel_health(&service, &branch, &target).unwrap();
                    let request = TransportRequest { url: format!("http://{address}/"), headers: vec![], payload: "{}".into(), proxy: None, system_proxy_when_unset: false };
                    let response = super::super::request::send_chat_request_tracked(&request, Some(&telemetry.dispatch_tracker())).await.unwrap();
                    assert_eq!(response.status().as_u16(), 502);
                    if cancel { token.cancel(); }
                    let lease = take_dispatched_lease(&branch, &telemetry);
                    settle_parallel_failure(&service, &branch, &telemetry, lease.as_ref(), &GatewayError::with_status(502, "fixture"));
                    let frozen = service.route.health.frozen_until(&route.scope, "member\0another-key", logging::now_ms());
                    assert_eq!(frozen.is_some(), id == "two");
                }
                assert_eq!(hits.load(Ordering::SeqCst), 3);
                assert_eq!(service.route.health.frozen_until("other-scope", "member\0one", logging::now_ms()), None);
                assert!(arm_parallel_health(&service, &isolated_parallel_routing(&route), &target("three")).is_err());
                server.abort();
            });
        });
    }

    #[test]
    fn winner_first_content_does_not_commit_before_the_completed_stream() {
        crate::test_support::isolated(concat!(module_path!(), "::winner_first_content_does_not_commit_before_the_completed_stream"), || {
            crate::test_support::runtime().block_on(async {
                let (_dir, service, route) = fixture();
                let target = target("one");
                let branch = isolated_parallel_routing(&route);
                let telemetry = telemetry(&target);
                arm_parallel_health(&service, &branch, &target).unwrap();
                telemetry.dispatch_tracker().mark();
                let lease = take_dispatched_lease(&branch, &telemetry).unwrap();
                service.route.channel_failure(&lease, 60, logging::now_ms());
                let accepted = Arc::new(AtomicBool::new(false));
                let completion = completion(&service, &branch, &target, Some(lease)).with_success_observer(accepted.clone());
                let content = Bytes::from_static(b"data: {\"choices\":[{\"delta\":{\"content\":\"answer\"}}]}\n\n");
                let terminal = Bytes::from_static(b"data: [DONE]\n\n");
                let outcome = super::super::route_content::deliver(ForwardOutcome::Stream { status:200, stream:Box::new(futures::stream::iter([Ok(content), Ok(terminal)])) },
                    telemetry, std::time::Instant::now(), None, None, true, Some(completion)).await.unwrap();
                let ForwardOutcome::Stream { mut stream, .. } = outcome else { panic!("stream") };
                assert!(stream.next().await.unwrap().is_ok());
                assert!(!accepted.load(Ordering::SeqCst));
                assert_eq!(service.route.snapshot_for_model("conversation", &route.scope, logging::now_ms(), 60_000).sticky_hit, None);
                assert!(service.route.health.failed_candidate(&route.scope, &target.attempt_key().unwrap()).is_some());
                while stream.next().await.is_some() {}
                assert!(accepted.load(Ordering::SeqCst));
                assert_eq!(service.route.snapshot_for_model("conversation", &route.scope, logging::now_ms(), 60_000).sticky_hit, target.attempt_key());
                assert_eq!(service.route.health.failed_candidate(&route.scope, &target.attempt_key().unwrap()), None);
            });
        });
    }

    #[test]
    fn completion_accepts_only_once_and_recovered_or_cancelled_leases_never_bind() {
        crate::test_support::isolated(concat!(module_path!(), "::completion_accepts_only_once_and_recovered_or_cancelled_leases_never_bind"), || {
            let (_dir, service, route) = fixture();
            let target = target("one");
            let telemetry = telemetry(&target);
            let lease = service.route.health.begin(&route.scope, &target.attempt_key().unwrap(), logging::now_ms()).unwrap();
            let completed = completion(&service, &route, &target, Some(lease.clone()));
            assert!(completed.finish(&telemetry, true));
            service.route.channel_failure(&lease, 60, logging::now_ms());
            assert!(!completed.finish(&telemetry, true));
            assert!(service.route.health.failed_candidate(&route.scope, &target.attempt_key().unwrap()).is_some());
            service.route.channel_failure(&lease, 60, logging::now_ms());
            let entry = service.route.health.snapshot(logging::now_ms()).pop().unwrap();
            assert!(service.route.channel_recover(&entry, logging::now_ms()));
            let stale = completion(&service, &route, &target, Some(lease));
            assert!(!stale.finish(&telemetry, true));
            assert_eq!(service.route.snapshot_for_model("conversation", &route.scope, logging::now_ms(), 60_000).sticky_hit, None);
            let fresh = service.route.health.begin(&route.scope, &target.attempt_key().unwrap(), logging::now_ms()).unwrap();
            let cancelled = completion(&service, &route, &target, Some(fresh));
            let token = Arc::new(CancelToken::new()); token.cancel(); telemetry.set_cancel_token(token);
            assert!(!cancelled.finish(&telemetry, true));
            assert_eq!(service.route.health.failed_candidate(&route.scope, &target.attempt_key().unwrap()), None);
        });
    }

    #[test]
    fn changed_configuration_cannot_accept_old_completion() {
        crate::test_support::isolated(concat!(module_path!(), "::changed_configuration_cannot_accept_old_completion"), || {
            let (_dir, service, route) = fixture();
            let target = target("one");
            let telemetry = telemetry(&target);
            let lease = service.route.health.begin(&route.scope, &target.attempt_key().unwrap(), logging::now_ms()).unwrap();
            let completed = completion(&service, &route, &target, Some(lease));
            crate::server::config::set_routing(crate::server::config::RoutingPatch { sink:Some(!route.settings.sink), ..Default::default() });
            assert!(!completed.finish(&telemetry, true));
            assert_eq!(service.route.snapshot_for_model("conversation", &route.scope, logging::now_ms(), 60_000).sticky_hit, None);
        });
    }
}
