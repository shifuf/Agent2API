//! Hermes Agent 模型 ID 无空格化与模型列表视图转换。
//!
//! Hermes Agent 在模型切换与顶栏展示时会按空白拆分或将 `<模型名>/<含空格供应商名>`
//! 误切为仅剩供应商名。本模块负责：
//!   1. 将供应商展示名中的连续空白与 `/` 折叠为单个 `-`，去掉首尾 `-`；
//!   2. 将网关带供应商定向条目无状态转换为 Hermes 期望的 `<safe_provider>/<model>`；
//!   3. 在 Hermes 专属模型列表端点（或命中 Hermes UA 的 `/v1/models`）中去除被
//!      定向条目覆盖的重复裸名条目，同时保留独有裸名与路由组；
//!   4. 保持普通无供应商后缀的裸名（如 `claude-opus-4-6`、`gpt-5.4`）原样透传。

use std::collections::HashSet;

use axum::http::{header, HeaderMap};
use serde_json::Value;

use crate::server::core::{
    models::model_id,
    providers::{self, catalog},
};

/// 将连续空白字符与 `/` 折叠为单个 `-`，并去掉首尾 `-`。
pub fn collapse_whitespace_hyphen(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_sep = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch == '/' {
            if !out.is_empty() {
                pending_sep = true;
            }
        } else {
            if pending_sep {
                out.push('-');
                pending_sep = false;
            }
            out.push(ch);
        }
    }
    out.trim_matches('-').to_string()
}

/// 将网关模型 ID 转换为 Hermes 友好的无空格 `<safe_provider>/<model>`。
///
/// - 命中 `split_provider_prefixed_model` 时，取提供商展示名（为空则回落 `provider_id`），
///   经 [`collapse_whitespace_hyphen`] 去空白与 `/`（仍为空则回落 `provider_id`），
///   返回 `{safe_provider}/{inner_model}`；
/// - 未命中时原样返回 `raw_id.trim()`，绝不改写普通裸名模型。
pub fn to_hermes_model_id(raw_id: &str) -> String {
    let trimmed = raw_id.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    to_hermes_model_id_with(trimmed, &catalog::PublicModelResolver::build())
}

fn to_hermes_model_id_with(raw_id: &str, resolver: &catalog::PublicModelResolver) -> String {
    let trimmed = raw_id.trim();
    if let Some((provider_id, inner_model)) = resolver.split(trimmed) {
        let label = providers::label_of(&provider_id);
        let label_trimmed = label.trim();
        let base_label = if label_trimmed.is_empty() {
            provider_id.as_str()
        } else {
            label_trimmed
        };
        let collapsed = collapse_whitespace_hyphen(base_label);
        let safe_provider = if collapsed.is_empty() {
            provider_id.as_str()
        } else {
            collapsed.as_str()
        };
        return format!("{safe_provider}/{inner_model}");
    }
    trimmed.to_string()
}

/// 判断请求头 `User-Agent` 是否为 Hermes 客户端（ASCII 忽略大小写包含 `"hermes"`）。
pub fn is_hermes_user_agent(headers: &HeaderMap) -> bool {
    const NEEDLE: &[u8] = b"hermes";
    headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ua| {
            ua.as_bytes()
                .windows(NEEDLE.len())
                .any(|window| window.eq_ignore_ascii_case(NEEDLE))
        })
}

/// 构造适合 Hermes Agent 的模型列表响应：
/// - 识别所有命中 `split_provider_prefixed_model` 的定向条目，将 `id` 与 `name`
///   转为 `to_hermes_model_id(&id)`（按小写去重）；
/// - 跳过已被定向条目覆盖的非路由组裸名条目（消除同一模型出现两行重复）；
/// - 原样保留独有裸名与路由组（`routing_group == true`），并保留其余顶层字段。
pub fn hermes_models_view(body: &Value) -> Value {
    let Some(root) = body.as_object() else {
        return body.clone();
    };
    let Some(items) = root.get("data").and_then(Value::as_array) else {
        return body.clone();
    };

    let resolver = catalog::PublicModelResolver::build();
    let mut covered_bare = HashSet::new();
    for item in items {
        let raw_id = model_id(item);
        let raw_id = raw_id.trim();
        if let Some((_, inner_model)) = resolver.split(raw_id) {
            covered_bare.insert(inner_model.to_lowercase());
        }
    }

    let mut seen = HashSet::new();
    let mut data = Vec::with_capacity(items.len());
    for item in items {
        let raw_id = model_id(item);
        let raw_id = raw_id.trim();
        if raw_id.is_empty() {
            continue;
        }
        let is_group = item.get("routing_group").and_then(Value::as_bool) == Some(true);
        if is_group {
            if seen.insert(raw_id.to_lowercase()) {
                data.push(item.clone());
            }
            continue;
        }
        if resolver.split(raw_id).is_some() {
            let hermes_id = to_hermes_model_id_with(raw_id, &resolver);
            if hermes_id.is_empty() || !seen.insert(hermes_id.to_lowercase()) {
                continue;
            }
            let mut entry = item.clone();
            if let Some(object) = entry.as_object_mut() {
                object.insert("id".to_string(), Value::String(hermes_id.clone()));
                object.insert("name".to_string(), Value::String(hermes_id));
            }
            data.push(entry);
        } else {
            if covered_bare.contains(&raw_id.to_lowercase()) {
                continue;
            }
            if !seen.insert(raw_id.to_lowercase()) {
                continue;
            }
            data.push(item.clone());
        }
    }

    let mut out = root.clone();
    out.insert("data".to_string(), Value::Array(data));
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use serde_json::json;

    #[test]
    fn collapses_whitespace_and_slashes_to_single_hyphen() {
        assert_eq!(collapse_whitespace_hyphen("WorkBuddy 国内版"), "WorkBuddy-国内版");
        assert_eq!(
            collapse_whitespace_hyphen("Today AI（国内站）"),
            "Today-AI（国内站）"
        );
        assert_eq!(collapse_whitespace_hyphen("腾讯 Marvis"), "腾讯-Marvis");
        assert_eq!(
            collapse_whitespace_hyphen("  WorkBuddy  /  国内版  "),
            "WorkBuddy-国内版"
        );
        assert_eq!(collapse_whitespace_hyphen("-foo/bar-"), "foo-bar");
        assert_eq!(collapse_whitespace_hyphen("  /  "), "");
        assert_eq!(collapse_whitespace_hyphen("WorkBuddy-国内版"), "WorkBuddy-国内版");
    }

    #[test]
    fn detects_hermes_user_agent_case_insensitively() {
        let mut headers = HeaderMap::new();
        assert!(!is_hermes_user_agent(&headers));

        headers.insert(header::USER_AGENT, HeaderValue::from_static("curl/8.0.0"));
        assert!(!is_hermes_user_agent(&headers));

        headers.insert(header::USER_AGENT, HeaderValue::from_static("Hermes-Agent/1.2"));
        assert!(is_hermes_user_agent(&headers));

        headers.insert(header::USER_AGENT, HeaderValue::from_static("openai-python hermes/2"));
        assert!(is_hermes_user_agent(&headers));
    }

    #[test]
    fn converts_and_deduplicates_hermes_models_view_for_spaced_providers() {
        crate::test_support::isolated(
            concat!(
                module_path!(),
                "::converts_and_deduplicates_hermes_models_view_for_spaced_providers"
            ),
            || {
                let dir = tempfile::tempdir().expect("创建临时目录失败");
                let db = crate::server::db::Db::open(&dir.path().join("agent2api.db"))
                    .expect("打开库失败");
                crate::server::config::init(Some(db));
                assert!(crate::server::config::set_routing(
                    crate::server::config::RoutingPatch {
                        provider_prefixed_models: Some(true),
                        ..Default::default()
                    }
                ));
                let today = crate::server::core::custom_providers::create(&json!({
                    "name": "Today AI（国内站）",
                    "protocol": crate::server::core::custom_providers::PROTOCOL_CHAT_COMPLETIONS,
                    "baseUrl": "https://today.example.com/v1",
                }))
                .expect("创建 Today AI 自定义提供商失败");
                let today_id = today["id"].as_str().unwrap();
                crate::server::core::custom_providers::set_models(
                    today_id,
                    json!([
                        {"id":"hermes-test-deepseek","enabled":true},
                        {"id":"hermes-test-kimi","enabled":true}
                    ]),
                    json!([]),
                )
                .expect("登记 Today AI Hermes 测试模型失败");

                let marvis = crate::server::core::custom_providers::create(&json!({
                    "name": "腾讯 Marvis",
                    "protocol": crate::server::core::custom_providers::PROTOCOL_CHAT_COMPLETIONS,
                    "baseUrl": "https://marvis.example.com/v1",
                }))
                .expect("创建 腾讯 Marvis 自定义提供商失败");
                let marvis_id = marvis["id"].as_str().unwrap();
                crate::server::core::custom_providers::set_models(
                    marvis_id,
                    json!([{"id":"hermes-test-official","enabled":true}]),
                    json!([]),
                )
                .expect("登记腾讯 Marvis Hermes 测试模型失败");

                assert_eq!(
                    to_hermes_model_id("hermes-test-deepseek/Today AI（国内站）"),
                    "Today-AI（国内站）/hermes-test-deepseek"
                );
                assert_eq!(
                    to_hermes_model_id(&format!("{today_id}/hermes-test-deepseek")),
                    "Today-AI（国内站）/hermes-test-deepseek"
                );
                assert_eq!(
                    catalog::split_provider_prefixed_model(&format!("Today-AI（国内站）/hermes-test-deepseek")),
                    Some((today_id.to_string(), "hermes-test-deepseek".to_string()))
                );
                assert_eq!(
                    to_hermes_model_id("hermes-test-kimi/today ai（国内站）"),
                    "Today-AI（国内站）/hermes-test-kimi"
                );
                assert_eq!(
                    to_hermes_model_id(&format!("hermes-test-kimi/{today_id}")),
                    "Today-AI（国内站）/hermes-test-kimi"
                );
                assert_eq!(
                    to_hermes_model_id("hermes-test-official/腾讯 marvis"),
                    "腾讯-Marvis/hermes-test-official"
                );
                assert_eq!(
                    to_hermes_model_id(&format!("hermes-test-official/{marvis_id}")),
                    "腾讯-Marvis/hermes-test-official"
                );
                assert_eq!(to_hermes_model_id("claude-opus-4-6"), "claude-opus-4-6");
                assert_eq!(to_hermes_model_id("gpt-5.4"), "gpt-5.4");

                let body = json!({
                    "object": "list",
                    "meta": { "source": "aggregate", "lastRefreshedAt": 1700000000000i64 },
                    "data": [
                        { "id": "hermes-test-deepseek", "name": "hermes-test-deepseek" },
                        { "id": "hermes-test-deepseek/Today AI（国内站）", "name": "hermes-test-deepseek/Today AI（国内站）" },
                        { "id": "Today-AI（国内站）/hermes-test-deepseek", "name": "duplicate" },
                        { "id": "hermes-test-kimi", "name": "hermes-test-kimi" },
                        { "id": "hermes-test-kimi/today ai（国内站）", "name": "hermes-test-kimi/today ai（国内站）" },
                        { "id": "hermes-test-official", "name": "hermes-test-official" },
                        { "id": "hermes-test-official/腾讯 Marvis", "name": "hermes-test-official/腾讯 Marvis" },
                        { "id": "claude-opus-4-6", "name": "Claude Opus 4.6" },
                        { "id": "deepseek-v4.1-flash", "name": "路由组同名", "routing_group": true }
                    ]
                });
                let view = hermes_models_view(&body);
                assert_eq!(view["object"], json!("list"));
                assert_eq!(view["meta"]["source"], json!("aggregate"));
                let ids: Vec<&str> = view["data"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item["id"].as_str().unwrap())
                    .collect();
                assert_eq!(
                    ids,
                    vec![
                        "Today-AI（国内站）/hermes-test-deepseek",
                        "Today-AI（国内站）/hermes-test-kimi",
                        "腾讯-Marvis/hermes-test-official",
                        "claude-opus-4-6",
                        "deepseek-v4.1-flash",
                    ]
                );
                assert_eq!(
                    view["data"][0]["name"],
                    json!("Today-AI（国内站）/hermes-test-deepseek")
                );
                assert_eq!(view["data"][3]["name"], json!("Claude Opus 4.6"));
                assert_eq!(view["data"][4]["routing_group"], json!(true));
                let group_priority = json!({"object":"list","data":[
                    {"id":"custom/model-a","name":"source label"},
                    {"id":"custom/model-a","name":"duplicate label"},
                    {"id":"deepseek-v4.1-flash","name":"special group","routing_group":true}
                ]});
                let preserved = hermes_models_view(&group_priority);
                assert_eq!(preserved["data"][0]["id"], "custom/model-a");
                assert_eq!(preserved["data"].as_array().unwrap().len(), 2);
                assert_eq!(preserved["data"][1]["id"], "deepseek-v4.1-flash");
            },
        );
    }
}
