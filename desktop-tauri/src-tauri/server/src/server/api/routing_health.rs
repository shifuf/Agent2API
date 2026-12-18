//! Management of the real, process-local channel freezes (not account cooldowns).
use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::server::{access, config, errors, logging, ServerState};
use crate::server::core::{key_scope::{self, KeyScope}, providers, routing, routing_groups, upstream::FrozenChannel};
use crate::server::http::{ok_json, parse_body};

/// Recheck the sensitive API boundary even when the general local management
/// gate is disabled: a session or authenticated unrestricted gateway Key only.
fn management_scope(headers: &HeaderMap) -> Result<Option<KeyScope>, Response> {
    if access::session_valid(headers) { return Ok(None); }
    let authenticated = super::model_access::authenticate(headers, "").map_err(|error| error.payload_response())?;
    if authenticated.scope.as_ref().is_some_and(KeyScope::is_restricted) {
        return Err(errors::GatewayError::with_status(403, "受限 API Key 不能访问管理接口，请使用管理员会话登录")
            .with_code("management_access_denied").payload_response());
    }
    Ok(authenticated.scope)
}

fn identity(entry: &FrozenChannel) -> String {
    // A generation-specific token cannot clear a later freeze of the same member.
    let encoded = json!([entry.scope, entry.member, entry.generation]).to_string();
    format!("{:x}", Sha256::digest(encoded.as_bytes()))
}

fn manual_identity(group: &config::RoutingGroup, member: &config::RoutingMember) -> String {
    format!("{:x}", Sha256::digest(json!(["manual", group.id, member.id, config::routing_groups::revision(Some(group))]).to_string().as_bytes()))
}

fn manual_entries(profiles: &config::RoutingProfiles, model: Option<&str>, scope: Option<&KeyScope>) -> Vec<Value> {
    profiles.groups.values().filter(|group| model.map_or(true, |model| group.model.eq_ignore_ascii_case(model))
        && key_scope::allows_model(scope, &group.model)).flat_map(|group| group.members.iter()
        .filter(|member| member.frozen && key_scope::allows_provider(scope, &member.provider))
        .map(move |member| json!({"id":manual_identity(group,member),"model":group.model,"groupId":group.id,"groupName":group.name,
            "memberId":member.id,"memberPath":[member.id],"memberName":format!("{} · {}",providers::label_of(&member.provider),member.model),
            "provider":member.provider,"providerLabel":providers::label_of(&member.provider),"upstreamModel":member.model,
            "failures":0,"frozenUntil":0,"manual":true}))).collect()
}

fn member_projection(entry: &FrozenChannel, profiles: &config::RoutingProfiles, accounts: &[Value]) -> Option<config::RoutingMember> {
    let mut group = profiles.group_for_model(&entry.scope)?;
    let mut path = entry.member.split('/').peekable();
    while let Some(id) = path.next() {
        let member = routing_groups::expanded_members(group, accounts).into_iter().find(|member| member.id == id)?;
        if path.peek().is_none() { return Some(member); }
        group = profiles.groups.get(&member.group)?;
    }
    None
}

fn project(entry: &FrozenChannel, profiles: &config::RoutingProfiles, accounts: &[Value], model: Option<&str>, scope: Option<&KeyScope>) -> Option<Value> {
    if model.is_some_and(|model| !entry.scope.eq_ignore_ascii_case(model)) || !key_scope::allows_model(scope, &entry.scope) { return None; }
    let group = profiles.group_for_model(&entry.scope);
    let member = member_projection(entry, profiles, accounts);
    let provider = member.as_ref().map(|member| member.provider.as_str()).unwrap_or("");
    if !key_scope::allows_provider(scope, provider) { return None; }
    let upstream_model = member.as_ref().map(|member| member.model.as_str()).unwrap_or("");
    let member_id = entry.member.rsplit('/').next().unwrap_or("");
    Some(json!({
        "id": identity(entry), "model": entry.scope,
        "groupId": group.map(|group| group.id.as_str()), "groupName": group.map(|group| group.name.as_str()).unwrap_or(&entry.scope),
        "memberId": member_id, "memberPath": entry.member.split('/').collect::<Vec<_>>(),
        "memberName": if provider.is_empty() { member_id.to_string() } else { format!("{} · {upstream_model}", providers::label_of(provider)) },
        "provider": provider, "providerLabel": if provider.is_empty() { String::new() } else { providers::label_of(provider) },
        "upstreamModel": upstream_model, "failures": entry.failures, "frozenUntil": entry.frozen_until,
    }))
}

pub async fn get_health(State(state): State<ServerState>, headers: HeaderMap, Query(params): Query<HashMap<String, String>>) -> Response {
    let scope = match management_scope(&headers) { Ok(scope) => scope, Err(response) => return response };
    let model = params.get("model").map(|model| model.trim()).filter(|model| !model.is_empty());
    let now = logging::now_ms();
    let accounts = routing::accounts_of(&state.store().list_visible_accounts());
    let profiles = crate::server::core::routing_discovery::effective_profiles(&config::routing_profiles(), &accounts);
    let mut entries: Vec<_> = state.upstream().route_frozen_channels(now).iter()
        .filter_map(|entry| project(entry, &profiles, &accounts, model, scope.as_ref())).collect();
    entries.extend(manual_entries(&profiles, model, scope.as_ref()));
    ok_json(json!({ "entries": entries, "now": now }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recovery {
    id: String,
    model: String,
}

pub async fn recover_health(State(state): State<ServerState>, headers: HeaderMap, body: Bytes) -> Response {
    let scope = match management_scope(&headers) { Ok(scope) => scope, Err(response) => return response };
    let payload = match parse_body(&body) { Ok(payload) => payload, Err(error) => return errors::management_error(400, error.message) };
    let recovery: Recovery = match serde_json::from_value(payload) {
        Ok(recovery) => recovery, Err(_) => return errors::management_error(400, "请提供渠道冻结列表中的 id 和 model，单次只能解除一条冻结"),
    };
    if recovery.id.len() != 64 || !recovery.id.chars().all(|ch| ch.is_ascii_hexdigit()) || recovery.model.trim().is_empty() {
        return errors::management_error(400, "id 必须是冻结列表的完整标识，model 必须是公开路由模型名");
    }
    let now = logging::now_ms();
    let accounts = routing::accounts_of(&state.store().list_visible_accounts());
    let profiles = crate::server::core::routing_discovery::effective_profiles(&config::routing_profiles(), &accounts);
    if let Some(group) = profiles.groups.values().find(|group| group.model.eq_ignore_ascii_case(recovery.model.trim())
        && key_scope::allows_model(scope.as_ref(), &group.model)
        && group.members.iter().any(|member| member.frozen && manual_identity(group,member) == recovery.id
            && key_scope::allows_provider(scope.as_ref(),&member.provider))) {
        let revision = config::routing_groups::revision(Some(group));
        let mut updated = group.clone();
        for member in &mut updated.members {
            if manual_identity(group, member) == recovery.id { member.frozen = false; }
        }
        if let Err(error) = config::routing_groups::save_with_groups(&updated.id.clone(), Some(updated), &revision, &profiles.groups) {
            return errors::management_error(409,error);
        }
        providers::catalog::invalidate();
        state.upstream().clear_route_sticky(None,Some(&group.model));
        return ok_json(json!({"recovered":true,"manual":true,"now":now}));
    }
    let entries = state.upstream().route_frozen_channels(now);
    let visible: Vec<_> = entries.iter().filter(|entry| project(entry, &profiles, &accounts, Some(recovery.model.trim()), scope.as_ref()).is_some()).collect();
    let Some(entry) = visible.iter().find(|entry| identity(entry) == recovery.id) else {
        return errors::management_error(if visible.is_empty() { 404 } else { 409 }, "此冻结已过期、已解除或发生变化，请刷新后重试");
    };
    let recovery_now = logging::now_ms();
    if !state.upstream().recover_route_channel(entry, recovery_now) {
        return errors::management_error(409, "此冻结已过期或发生变化，请刷新后重试");
    }
    ok_json(json!({ "recovered": true, "now": recovery_now }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frozen() -> FrozenChannel { FrozenChannel { scope: "public-route".into(), member: "nested/leaf".into(), failures: 2, frozen_until: 61_002, generation: 7 } }

    #[test]
    fn frozen_public_projection_keeps_nested_member_and_never_serializes_raw_candidates() {
        let mut profiles = config::RoutingProfiles::default();
        for value in [
            json!({"id":"parent","name":"Public parent","model":"public-route","strategy":"order","sticky":"session","members":[{"id":"nested","group":"child","included":true}]}),
            json!({"id":"child","name":"Child","model":"child-route","strategy":"order","sticky":"session","members":[{"id":"leaf","provider":"custom-fixture","model":"gpt-4.1","included":true}]}),
        ] {
            let group: config::RoutingGroup = serde_json::from_value(value).unwrap();
            profiles.groups.insert(group.id.clone(), group);
        }
        let entry = frozen();
        let projected = project(&entry, &profiles, &[], Some("PUBLIC-ROUTE"), None).unwrap();
        assert_eq!(projected["groupName"], "Public parent");
        assert_eq!(projected["memberPath"], json!(["nested", "leaf"]));
        assert_eq!(projected["memberId"], "leaf");
        assert_eq!(projected["provider"], "custom-fixture");
        assert_eq!(projected["upstreamModel"], "gpt-4.1");
        assert!(projected.get("candidate").is_none());
        assert!(projected.get("accountId").is_none());
        assert!(project(&entry, &profiles, &[], Some("child-route"), None).is_none());
        assert!(project(&entry, &profiles, &[], None, Some(&KeyScope::provider_only("other"))).is_none());
        let raw = json!({"apiKeys":[{"id":"restricted","name":"Restricted","key":"scope-fixture-key","enabled":true,"allowedModels":["child-route"]}]});
        let keys = crate::server::core::api_keys::entries_from(raw.as_object().unwrap());
        let restricted = KeyScope::from_entry(&keys[0]);
        assert!(project(&entry, &profiles, &[], None, Some(&restricted)).is_none(), "public parent model permission cannot be replaced by child permission");
    }

    #[test]
    fn frozen_identity_changes_with_generation_scope_and_member() {
        let entry = frozen(); let original = identity(&entry);
        for changed in [FrozenChannel { generation: 8, ..entry.clone() }, FrozenChannel { scope: "other-route".into(), ..entry.clone() }, FrozenChannel { member: "other-member".into(), ..entry }] {
            assert_ne!(identity(&changed), original);
        }
    }
}
