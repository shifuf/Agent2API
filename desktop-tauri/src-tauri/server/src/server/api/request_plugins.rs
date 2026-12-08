use axum::{body::Bytes, extract::State, http::HeaderMap, response::Response};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::server::{core::{blocking, custom_providers, request_plugins::xingchi}, errors::{management_error, GatewayError}, http::{ok_json, parse_body}, ServerState};

fn authorized(headers: &HeaderMap) -> bool { crate::server::access::session_valid(headers) }

fn accounts(state: &ServerState) -> Vec<Value> {
    let snapshot=state.store().routing_snapshot();
    snapshot.public_accounts.iter().filter_map(|account| {
        let provider=crate::server::core::routing::provider_of(account);
        let config=custom_providers::get(provider)?;
        let base=account.get("baseUrl").and_then(Value::as_str).map(str::trim).filter(|value|!value.is_empty())
            .or_else(||config["baseUrl"].as_str())?;
        let target=xingchi::responses_endpoint(base,config["urlSuffix"].as_str().unwrap_or(""));
        if !xingchi::accepts_endpoint(&target) || config["protocol"].as_str()!=Some("responses") { return None; }
        Some(json!({"id":account["id"],"provider":provider,"enabled":account["enabled"],
            "name":account.get("displayName").or_else(||account.get("name")).unwrap_or(&Value::Null)}))
    }).collect()
}

pub async fn list(headers: HeaderMap) -> Response {
    if !authorized(&headers) { return management_error(403,"需要管理员登录"); }
    ok_json(json!({"plugins":[xingchi::descriptor()]}))
}

fn view(state: &ServerState) -> Value {
    let raw=xingchi::raw();
    json!({"plugin":xingchi::descriptor(),"config":xingchi::current(),"revision":xingchi::revision(&raw),"accounts":accounts(state)})
}

pub async fn get(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    if !authorized(&headers) { return management_error(403,"需要管理员登录"); }
    match blocking::run(move || view(&state)).await {
        Ok(data)=>ok_json(data), Err(error)=>management_error(error.status_code,error.message),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save { config:xingchi::Settings, revision:String }

pub async fn put(State(state): State<ServerState>, headers: HeaderMap, body: Bytes) -> Response {
    if !authorized(&headers) { return management_error(403,"需要管理员登录"); }
    let input=match parse_body(&body).and_then(|v| serde_json::from_value::<Save>(v).map_err(|_|GatewayError::bad_request("插件配置格式无效"))) {
        Ok(input)=>input,Err(error)=>return management_error(error.status_code,error.message),
    };
    match blocking::run(move || {
        let allowed=accounts(&state).iter().filter_map(|a|a["id"].as_str().map(str::to_string)).collect::<Vec<_>>();
        xingchi::validate(&input.config,&allowed)?;xingchi::save(input.config,&input.revision)?;
        Ok::<_,GatewayError>(view(&state))
    }).await {
        Ok(Ok(data))=>ok_json(data),Ok(Err(error))|Err(error)=>management_error(error.status_code,error.message),
    }
}
