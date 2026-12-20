use std::collections::{HashMap, HashSet};
use serde_json::{json, Value};
use crate::server::{config, core::{account_order, routing, routing_groups::{self, GroupProjection, RequestNeeds}}};

#[derive(Clone)]
pub(crate) struct RequestRouting {
    pub settings: config::RoutingSettings,
    pub profile: Option<config::RoutingProfile>,
    pub scope: String,
    pub captured_at: i64,
    pub group: Option<config::RoutingGroup>,
    pub group_projection: GroupProjection,
    /// Set only by ForwardRequest::ignore_model_gate, never by client body fields.
    pub source_test: Option<String>,
    pub profiles: config::RoutingProfiles,
    pub excluded: Vec<String>,
    pub rule_trace: Vec<Value>,
    pub turn_id: String,
    pub account_snapshot: Vec<Value>,
    pub classifier_stack: Vec<String>,
    pub(super) vision_target: Option<String>,
    pub(super) retry_candidate: Option<String>,
    pub(super) retry_exact: bool,
    pub(super) switches_remaining: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub(super) failed_candidates: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    pub(super) attempt_health: std::sync::Arc<std::sync::Mutex<Option<super::route_health::ChannelLease>>>,
    /// Shared by this request's clones: a fallback consumes a pool only on its
    /// first visit, while unvisited sibling pools retain their next position.
    pub(super) rotation_cursors: std::sync::Arc<std::sync::Mutex<HashMap<String, usize>>>,
    configuration_profiles: std::sync::Arc<config::RoutingProfiles>,
    configuration_settings: config::RoutingSettings,
    positions: HashMap<String, usize>,
    account_id: Option<String>,
    allowed_accounts: Option<HashSet<String>>,
    require_account: bool,
    pub strict_vision: bool,
    vision_model: Option<String>,
    image_model: Option<String>,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
}

impl RequestRouting {
    /// Settlement takes locks in configuration -> health -> affinity order.
    /// Callbacks must only change memory and must not reacquire CONFIG.
    pub(super) fn with_current_configuration<T>(&self, settle: impl FnOnce() -> T) -> Option<T> {
        config::with_routing_snapshot(|profiles, settings| {
            if std::sync::Arc::ptr_eq(profiles, &self.configuration_profiles) && settings == self.configuration_settings {
                Some(settle())
            } else { None }
        }).flatten()
    }

    pub(super) fn with_current_completion_configuration<T>(&self, provider: &str,
        expected_provider: Option<&Value>, expected_policy: &std::sync::Arc<config::error_policy::ErrorPolicySnapshot>,
        settle: impl FnOnce() -> T) -> Option<T> {
        config::with_completion_snapshot(provider, |profiles, settings, policy, provider| {
            if std::sync::Arc::ptr_eq(profiles, &self.configuration_profiles) && settings == self.configuration_settings
                && std::sync::Arc::ptr_eq(policy, expected_policy) && provider == expected_provider {
                Some(settle())
            } else { None }
        }).flatten()
    }

    pub(super) fn sticky_faults(&self) -> bool {
        self.group.is_some() && (self.settings.sticky != config::StickyMode::Off
            || self.group_projection.accounts.iter().any(|account| account.get("routingStrategyPath").and_then(Value::as_array)
                .is_some_and(|path| path.iter().any(|policy| policy.get("sticky").and_then(Value::as_str).is_some_and(|mode| mode != "off")))))
    }
    pub fn conversation_key(&self, headers: &axum::http::HeaderMap, body: &Value) -> String {
        let base = super::route_state::RouteState::conversation_key(headers, body);
        if self.settings.sticky != config::StickyMode::Turn { return base; }
        let turn = turn_identity(body);
        if turn.is_empty() { String::new() } else { format!("{base}:turn:{turn}") }
    }

    pub fn sticky_ttl(&self) -> i64 {
        if self.settings.sticky == config::StickyMode::Turn { 6 * 60 * 60 * 1000 }
        else { self.settings.sticky.ttl_ms().unwrap_or(0) }
    }
    fn capture_with(model: &str, accounts: &[Value],
        profiles: &config::RoutingProfiles, base: config::RoutingSettings,
        configuration_profiles: std::sync::Arc<config::RoutingProfiles>) -> Self {
        let account_refs: Vec<&Value> = accounts.iter().collect();
        let now = crate::server::logging::now_ms();
        let sorting = account_order::sorting_for_routing(&account_refs, now);
        let positions: HashMap<String, usize> = if let Some(profile) = profiles.model_profile(model) {
            crate::server::core::routing_scope::project_account_ids(&account_refs, &sorting, profile)
                .into_iter()
                .enumerate()
                .map(|(index, id)| (id, index))
                .collect()
        } else {
            account_order::ordered_account_refs(&account_refs, &sorting)
                .into_iter()
                .filter(|account| profiles.global.as_ref().map_or(true, |profile|
                    profile.includes_provider(routing::provider_of(account))
                        && !routing::account_id(account).is_some_and(|id| profile.excluded_accounts.iter().any(|excluded| excluded == id))))
                .enumerate()
                .filter_map(|(index, account)| routing::account_id(account).map(|id| (id.to_string(), index)))
                .collect()
        };
        Self { settings: profiles.settings_without_group(model, base), profile: profiles.effective(model).cloned(),
            scope: profiles.scope(model).to_string(), captured_at: now, group: None,
            account_id: None, allowed_accounts: None, require_account: false, strict_vision: false, vision_model: None, image_model: None,
            api_key_id: None, api_key_name: None,
            group_projection: Default::default(), vision_target: None, source_test: None, profiles: profiles.clone(), excluded: Vec::new(), rule_trace: Vec::new(), turn_id: String::new(),
            account_snapshot: accounts.to_vec(), classifier_stack: Vec::new(), retry_candidate: None, retry_exact: false,
            switches_remaining: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX)), failed_candidates: Default::default(),
            attempt_health: Default::default(), rotation_cursors: Default::default(), configuration_profiles, configuration_settings: base, positions }
    }

    pub fn capture_request(model: &str, store: &crate::server::core::account_store::store::AccountStore,
        body: &Value, scope: Option<&crate::server::core::key_scope::KeyScope>, ignore: bool,
        images: Option<crate::server::core::providers::images::ImageOperation>) -> Result<Self, crate::server::errors::GatewayError> {
        Self::capture_request_with_vision(model, store, body, scope, ignore, None, images)
    }

    pub(super) fn capture_request_with_vision(model: &str, store: &crate::server::core::account_store::store::AccountStore,
        body: &Value, scope: Option<&crate::server::core::key_scope::KeyScope>, ignore: bool,
        vision: Option<&config::vision_compat::VisionSettings>,
        images: Option<crate::server::core::providers::images::ImageOperation>) -> Result<Self, crate::server::errors::GatewayError> {
        let (configuration_profiles, base) = config::routing_snapshot();
        let snapshot = store.routing_snapshot();
        let accounts: Vec<Value> = snapshot.accounts.iter()
            .filter(|account| crate::server::core::account_store::store_view::account_visible(routing::provider_of(account)))
            .map(|account| account.as_ref().clone()).collect();
        let profiles = crate::server::core::routing_discovery::effective_profiles(&configuration_profiles, &accounts);
        if !ignore && body.get("_wb_route_group_id").and_then(Value::as_str).is_some_and(|id|
            !profiles.group_for_model(model).is_some_and(|group| group.id == id)) {
            return Err(crate::server::errors::GatewayError::with_status(409, "路由组已删除或入口已变更，请重新发起请求；未回退其他路由"));
        }
        let mut routing = Self::capture_with(model, &accounts, &profiles, base, configuration_profiles);
        routing.turn_id = turn_identity(body);
        routing.account_id = scope.and_then(|scope| scope.account_id()).map(str::to_string);
        routing.allowed_accounts = scope
            .map(|scope| scope.allowed_account_ids())
            .filter(|ids| !ids.is_empty())
            .map(|ids| ids.into_iter().collect());
        routing.require_account = scope.is_some_and(|scope| scope.requires_account());
        routing.api_key_id = scope.and_then(|scope| scope.key_id()).map(str::to_string);
        routing.api_key_name = scope.and_then(|scope| scope.key_name()).map(str::to_string);
        if let Some(id) = &routing.account_id { routing.positions.retain(|account, _| account == id); }
        if images.is_some() && routing.require_account {
            routing.image_model = Some(model.to_owned());
        }
        if let Some(allowed) = &routing.allowed_accounts {
            routing.positions.retain(|account, _| allowed.contains(account));
        }
        if ignore { routing.source_test = Some(model.to_string()); }
        if !ignore && routing.image_model.is_none() {
            if let Some(group) = profiles.group_for_model(model).cloned() {
                if group.kind.is_image() != images.is_some() {
                    return Err(crate::server::errors::GatewayError::bad_request("路由组类型与请求端点不匹配"));
                }
                if !crate::server::core::key_scope::allows_routing_group(scope, &group.id, &group.model) {
                    return Err(crate::server::errors::GatewayError::with_status(404, "此路由组不在网关 Key 的可用模型列表里").with_code("model_not_found"));
                }
                let needs = RequestNeeds::from_body(body);
                routing.group_projection = routing_groups::project_with_groups_and_vision(&group, &profiles.groups, &accounts, &needs, scope, vision);
                if let Some(operation) = images {
                    let projection = &mut routing.group_projection;
                    projection.accounts.retain(|account| {
                        if crate::server::core::providers::images::candidate_supports_operation(account, operation) { return true; }
                        projection.blocked.push(json!({"id":routing::account_id(account),"candidateId":routing_groups::attempt_key(account),
                            "memberId":account.get("routingMemberId"),"provider":routing::provider_of(account),"model":routing_groups::candidate_model(account),
                            "state":"unavailable","reason":format!("该成员不支持{}", operation.label())}));
                        false
                    });
                }
                routing.apply_candidate_prices();
                if let Some(continuation) = body.get("_wb_route_continue") {
                    routing.group_projection.accounts.retain(|account| {
                        continuation.get("candidateId").and_then(Value::as_str) == Some(routing_groups::attempt_key(account).as_str())
                            && continuation.get("accountId").and_then(Value::as_str) == routing::account_id(account)
                            && continuation.get("model").and_then(Value::as_str) == routing_groups::candidate_model(account)
                    });
                }
                routing.settings = group.settings(profiles.settings_for("", base));
                routing.profile = Some(group.profile());
                routing.scope = group.model.clone();
                routing.group = Some(group);
            }
        }
        Ok(routing)
    }

    pub(super) fn apply_candidate_prices(&mut self) {
        for candidate in &mut self.group_projection.accounts {
            if let Some(item) = routing_groups::candidate_model(candidate).and_then(|model| routing_groups::catalog_model(routing::provider_of(candidate), model)) {
                if let Some(cost) = item.get("cost").filter(|cost| cost.is_object()) { candidate["routingCost"] = cost.clone(); }
                if let Some(free) = item.get("free").and_then(Value::as_bool) { candidate["routingFree"] = free.into(); }
            }
        }
    }

    pub fn providers(&self, available: Vec<String>) -> Vec<String> {
        if self.group.is_some() {
            let mut providers = Vec::new();
            for account in &self.group_projection.accounts {
                let provider = routing::provider_of(account).to_string();
                if !providers.contains(&provider) { providers.push(provider); }
            }
            return providers;
        }
        let Some(profile) = &self.profile else { return available };
        let mut ordered = if self.scope.is_empty() { available.clone() } else { profile.providers.clone() };
        if profile.scope() == config::RoutingProviderScope::All {
            for id in &available { if !ordered.contains(id) { ordered.push(id.clone()); } }
        }
        ordered.retain(|id| available.contains(id) && profile.includes_provider(id));
        ordered
    }

    pub fn requires_account(&self) -> bool {
        self.require_account
    }

    pub fn restricts_accounts(&self) -> bool {
        self.require_account || self.account_id.is_some() || self.allowed_accounts.is_some()
    }

    pub fn account_id(&self) -> Option<&str> {
        self.account_id.as_deref()
    }

    pub fn accounts(&self, accounts: Vec<Value>) -> Vec<Value> {
        let accounts: Vec<_> = accounts
            .into_iter()
            .filter(|account| {
                self.account_id
                    .as_deref()
                    .is_none_or(|id| routing::account_id(account) == Some(id))
                    && self.allowed_accounts.as_ref().is_none_or(|allowed| {
                        routing::account_id(account).is_some_and(|id| allowed.contains(id))
                    })
            })
            .collect();
        if let Some(model) = &self.source_test {
            return accounts.into_iter().map(|mut account| {
                let provider = routing::provider_of(&account);
                let wire = if crate::server::core::custom_providers::is_custom_provider_id(provider) {
                    crate::server::core::custom_providers::source_wire_model_for(provider, model).0
                } else {
                    crate::server::core::providers::catalog::source_wire_target_for_provider(model, provider).model
                };
                // Reuse the trusted upstream target for group eligibility and cooldown keys.
                account["routingModel"] = wire.into();
                account
            }).collect();
        }
        if self.group.is_some() {
            return self.group_projection.accounts.iter().filter_map(|candidate| {
                if self.excluded.contains(&routing_groups::attempt_key(candidate)) { return None; }
                let mut current = accounts.iter().find(|account| routing::account_id(account) == routing::account_id(candidate)
                    && routing::provider_of(account) == routing::provider_of(candidate)
                    && self.account_id.as_deref().map_or(true, |id| routing::account_id(account) == Some(id)))?.clone();
                for (key, value) in candidate.as_object().into_iter().flatten().filter(|(key, _)| key.starts_with("routing")) { current[key] = value.clone(); }
                Some(current)
            }).collect();
        }
        let mut accounts: Vec<_> = accounts.into_iter().filter(|account| routing::account_id(account)
            .is_some_and(|id| self.positions.contains_key(id))).collect();
        accounts.sort_by_key(|account| routing::account_id(account).and_then(|id| self.positions.get(id)).copied().unwrap_or(usize::MAX));
        for (index, account) in accounts.iter_mut().enumerate() {
            if let Some(object) = account.as_object_mut() {
                object.insert("routingPriority".to_string(), index.into());
                if let Some(model) = &self.vision_model { object.insert("routingModel".into(), model.clone().into()); }
                if let Some(model) = &self.image_model { object.insert("routingModel".into(), model.clone().into()); }
            }
        }
        accounts
    }

    pub(super) fn for_vision_target(&self, store: &crate::server::core::account_store::AccountStore,
        provider: &str, model: &str, scope: Option<&crate::server::core::key_scope::KeyScope>,
        pinned: Option<&str>, candidate: Option<&str>, needs: Option<&RequestNeeds>) -> Result<Self, crate::server::errors::GatewayError> {
        use crate::server::errors::GatewayError;
        let mut next = self.clone();
        if let Some(current_group) = &self.group {
            let profiles = config::routing_profiles();
            if profiles.group_for_model(&current_group.model).is_none_or(|group| group.id != current_group.id) {
                return Err(GatewayError::with_status(409, "所选路由组已删除或入口已变更，图片兼容已停止"));
            }
        }
        next.strict_vision = true;
        next.vision_model = Some(model.to_string());
        if let Some(group) = &self.group {
            if let Some(needs) = needs {
                let snapshot = store.routing_snapshot();
                let accounts: Vec<_> = snapshot.accounts.iter().map(|account| account.as_ref().clone()).collect();
                next.group_projection = routing_groups::project_with_groups(group, &next.profiles.groups, &accounts, needs, scope);
            }
            next.group_projection.accounts.retain(|account| routing::provider_of(account) == provider
                && routing_groups::candidate_model(account).is_some_and(|value| value.eq_ignore_ascii_case(model))
                && pinned.is_none_or(|id| routing::account_id(account) == Some(id))
                && candidate.is_none_or(|id| routing_groups::attempt_key(account) == id));
            if next.group_projection.accounts.is_empty() {
                return Err(GatewayError::with_status(403, "视觉目标不在所选路由组的参与成员内")
                    .with_code("vision_target_outside_route"));
            }
        } else {
            if !self.providers(vec![provider.to_string()]).contains(&provider.to_string()) {
                return Err(GatewayError::with_status(403, "视觉提供商未参与所选路由，请检查目标模型的路由配置")
                    .with_code("vision_target_outside_route"));
            }
            next.positions.retain(|id, _| pinned.is_none_or(|pinned| pinned == id));
            if next.positions.is_empty() {
                return Err(GatewayError::with_status(503, "当前权限和目标路由内没有参与图片处理的账号")
                    .with_code("vision_target_unavailable"));
            }
        }
        Ok(next)
    }

    pub(super) fn cache_identity(&self) -> String {
        let mut accounts: Vec<_> = self.positions.iter().map(|(id, position)| (id, position)).collect();
        accounts.sort_by_key(|(id, _)| *id);
        let candidates: Vec<_> = self.group_projection.accounts.iter().map(|account| routing_groups::attempt_key(account)).collect();
        let mut allowed: Vec<&str> = self
            .allowed_accounts
            .iter()
            .flatten()
            .map(String::as_str)
            .collect();
        allowed.sort_unstable();
        json!({ "scope": self.scope, "accounts": accounts, "group": self.group, "candidates": candidates,
            "account": self.account_id, "allowedAccounts": allowed, "requireAccount": self.require_account }).to_string()
    }

    pub fn json(&self) -> Value {
        json!({ "capturedAt": self.captured_at, "scope": self.scope,
            "strategy": self.settings.strategy.as_str(), "sticky": self.settings.sticky.as_str(),
            "priority": self.settings.priority.as_str(),
            "providerScope": self.profile.as_ref().map(|profile| profile.scope()).unwrap_or(config::RoutingProviderScope::All),
            "providerCount": self.profile.as_ref().map(|profile| profile.providers.len()),
            "accountCount": if self.group.is_some() { self.group_projection.accounts.len() } else { self.positions.len() },
            "groupId": self.group.as_ref().map(|group| &group.id), "groupName": self.group.as_ref().map(|group| &group.name),
            "rules": self.rule_trace,
            "members": self.group.as_ref().map(|group| group.members.iter().map(|member| {
                let account_count = self.group_projection.accounts.iter()
                    .filter(|account| account.get("routingMemberId").and_then(Value::as_str) == Some(member.id.as_str()))
                    .count();
                json!({
                    "id": member.id, "provider": member.provider, "model": member.model, "included": member.included,
                    "accountScope": member.account_scope, "excludedAccounts": member.excluded_accounts,
                    "accountCount": account_count,
                })
            }).collect::<Vec<_>>()) })
    }
}

/// Tool results continue the latest genuine user turn. Include its position so
/// repeating identical text in a later turn does not reuse an earlier binding.
pub(crate) fn turn_identity(body: &Value) -> String {
    use sha2::{Digest, Sha256};
    let Some(messages) = body.get("messages").and_then(Value::as_array) else { return String::new(); };
    let user = messages.iter().enumerate().rev().find(|(_, message)| {
        message.get("role").and_then(Value::as_str) == Some("user") && !message.get("content").and_then(Value::as_array)
            .is_some_and(|content| !content.is_empty() && content.iter().all(|item| item.get("type").and_then(Value::as_str) == Some("tool_result")))
    });
    let Some((index, message)) = user else { return String::new(); };
    let mut hash = Sha256::new(); hash.update(index.to_le_bytes());
    hash.update(serde_json::to_vec(message).unwrap_or_default());
    format!("{:x}", hash.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_image_accounts(run: impl FnOnce(&crate::server::core::account_store::AccountStore)) {
        use crate::server::core::account_store::{AccountStore, state::{AccountState, StoredAccount}};
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("restricted-image-route");
        config::init(Some(db.clone()));
        let store = AccountStore::with_db(Some(db));
        let accounts = ["fixed-image-account", "other-image-account"].into_iter().map(|id| {
            StoredAccount::from_value(json!({"id":id,"provider":"custom-image-fixture","enabled":true})).unwrap()
        }).collect();
        store.with_lock(|guard| store.save_locked(&AccountState { accounts, priority_scope: None }, guard)).unwrap();
        run(&store);
    }

    #[test]
    fn restricted_image_target_keeps_its_fixed_account_and_raw_model() {
        crate::test_support::isolated(concat!(module_path!(), "::restricted_image_target_keeps_its_fixed_account_and_raw_model"), || {
            with_image_accounts(|store| {
                use crate::server::core::{key_scope::KeyScope, providers::images::ImageOperation};
                let scope = KeyScope::provider_only("custom-image-fixture")
                    .restrict_image_target("custom-image-fixture", "fixed-image-account").unwrap();
                let body = json!({"model":"Internal-Pixels"});
                let route = RequestRouting::capture_request("Internal-Pixels", store, &body,
                    Some(&scope), false, Some(ImageOperation::Generate)).unwrap();
                let accounts = store.routing_snapshot().accounts.iter().map(|row| row.as_ref().clone()).collect();
                let selected = route.accounts(accounts);
                assert_eq!(selected.len(), 1);
                assert_eq!(selected[0]["id"], "fixed-image-account");
                assert_eq!(selected[0]["routingModel"], "Internal-Pixels");
                assert!(route.source_test.is_none(), "image targets must retain normal model and Key gates");
            });
        });
    }

    #[test]
    fn ordinary_image_key_scope_does_not_select_an_internal_target() {
        crate::test_support::isolated(concat!(module_path!(), "::ordinary_image_key_scope_does_not_select_an_internal_target"), || {
            with_image_accounts(|store| {
                use crate::server::core::{key_scope::KeyScope, providers::images::ImageOperation};
                let scope = KeyScope::provider_only("custom-image-fixture");
                let body = json!({"model":"Internal-Pixels"});
                let route = RequestRouting::capture_request("Internal-Pixels", store, &body,
                    Some(&scope), false, Some(ImageOperation::Generate)).unwrap();
                let accounts = store.routing_snapshot().accounts.iter().map(|row| row.as_ref().clone()).collect();
                let selected = route.accounts(accounts);
                assert_eq!(selected.len(), 2);
                assert!(selected.iter().all(|row| row.get("routingModel").is_none()));
            });
        });
    }

    #[test]
    fn tool_results_keep_a_turn_but_a_repeated_user_message_starts_a_new_one() {
        let mut body = json!({"messages":[{"role":"user","content":"again"}]});
        let first = turn_identity(&body);
        body["messages"].as_array_mut().unwrap().extend([json!({"role":"assistant","tool_calls":[{"id":"a"}]}), json!({"role":"tool","tool_call_id":"a","content":"done"})]);
        assert_eq!(first, turn_identity(&body));
        body["messages"].as_array_mut().unwrap().push(json!({"role":"user","content":"again"}));
        assert_ne!(first, turn_identity(&body));
    }
}
