//! 对外模型名到上游模型的解析。路由与发送侧共用本解析，避免选中一家后再换一套规则。

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::server::core::{custom_providers, model_rules};
use crate::server::core::models::model_id;

use super::{all_provider_ids, manifest_for_provider};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WireTarget {
    pub model: String,
    pub reasoning: Option<String>,
}

/// 当「供应商前缀模型名」开关开启时，按第一道 `/` 拆解 `<供应商名或ID>/<模型名>`。
///
/// - 开关关闭时直接返回 `None`（零开销、不改变既有行为）；
/// - 仅按第一道 `/` 拆分，保留模型名自身可能携带的 `/`（如 `小浣熊/deepseek-ai/DeepSeek-V3`）；
/// - 同时兼容提供商的英文标识（`provider_id`）与中文显示名（`providers::label_of`）；
/// - 第一段无法匹配任何已知提供商时返回 `None`，按普通模型名走原有路由，绝不误伤。
pub fn split_provider_prefixed_model(model: &str) -> Option<(String, String)> {
    if !crate::server::config::routing_settings().provider_prefixed_models {
        return None;
    }
    let custom_list = custom_providers::shared_list();
    split_provider_prefixed_model_with(model, &custom_list)
}

fn split_provider_prefixed_model_with(model: &str, custom_list: &[Value]) -> Option<(String, String)> {
    if !crate::server::config::routing_settings().provider_prefixed_models {
        return None;
    }
    let (prefix, rest) = model.trim().split_once('/')?;
    let prefix = prefix.trim();
    let rest = rest.trim();
    if prefix.is_empty() || rest.is_empty() {
        return None;
    }
    let mut all_ids = all_provider_ids();
    for provider in custom_list {
        if let Some(id) = provider.get("id").and_then(Value::as_str) {
            if !id.is_empty() && !all_ids.iter().any(|existing| existing.eq_ignore_ascii_case(id)) {
                all_ids.push(id.to_string());
            }
        }
    }
    // 先匹配英文 provider_id，再匹配中文显示名
    if let Some(matched) = all_ids.iter().find(|id| id.eq_ignore_ascii_case(prefix)) {
        return Some((matched.clone(), rest.to_string()));
    }
    for id in &all_ids {
        let label = super::super::label_of(id);
        let label = label.trim();
        if !label.is_empty() && label.eq_ignore_ascii_case(prefix) {
            return Some((id.clone(), rest.to_string()));
        }
    }
    None
}

pub(crate) fn entry_id_in_manifest(manifest: &[Value], requested: &str) -> Option<String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return None;
    }
    // 保留展示名兼容，但必须先匹配原始 ID；返回清单里的实际大小写。
    manifest.iter().find(|entry| model_id(entry).eq_ignore_ascii_case(requested))
        .or_else(|| manifest.iter().find(|entry| {
            entry.get("name")
                .map(crate::server::core::models::shape_value_text)
                .is_some_and(|name| name.eq_ignore_ascii_case(requested))
        }))
        .map(model_id)
}

pub(super) fn builtin_target(
    rules: &model_rules::ModelRules,
    provider: &str,
    manifest: &[Value],
    requested: &str,
) -> Option<WireTarget> {
    let requested = requested.trim();
    let exact = manifest.iter()
        .find(|entry| model_id(entry).eq_ignore_ascii_case(requested))
        .map(model_id);
    let mappings: Vec<_> = rules.mappings.iter()
        .filter(|mapping| mapping.alias.eq_ignore_ascii_case(requested))
        .filter(|mapping| mapping.provider.as_deref()
            .map_or(true, |id| id.eq_ignore_ascii_case(provider)))
        .collect();
    let default = exact.or_else(|| {
        if mappings.is_empty() { entry_id_in_manifest(manifest, requested) } else { None }
    });
    if let Some(id) = default {
        if rules.default_enabled(provider, &id) {
            return Some(WireTarget {
                reasoning: rules.binding(provider, &id, &id).and_then(|m| m.reasoning.clone()),
                model: id,
            });
        }
    }
    let mapping = rules.selected_mapping(provider, requested, manifest)?;
    entry_id_in_manifest(manifest, &mapping.target).map(|model| WireTarget {
        model,
        reasoning: mapping.reasoning.clone(),
    })
}

/// 原始能力查询不应用开关，供管理 API 展开旧版全局规则。
/// 别名也算登记过的名字，但必须能解析到该家的真实上游记录。
pub fn providers_for_model(model: &str) -> Vec<String> {
    let model = model.trim();
    if model.is_empty() {
        return Vec::new();
    }
    let rules = model_rules::shared();
    let manifests: Vec<_> = all_provider_ids().into_iter()
        .map(|provider| {
            let manifest = manifest_for_provider(&provider);
            (provider, manifest)
        })
        .collect();
    let custom_list = custom_providers::shared_list();
    providers_for_model_with(&rules, &manifests, &custom_list, model)
}

/// 复用已构建好的内置清单与自定义提供商快照执行同口径查询，避免在批量循环中重复构建所有提供商清单。
pub(super) fn providers_for_model_with(
    rules: &model_rules::ModelRules,
    manifests: &[(String, Vec<Value>)],
    custom_list: &[Value],
    model: &str,
) -> Vec<String> {
    let model = model.trim();
    if model.is_empty() {
        return Vec::new();
    }
    if let Some((target_provider, inner_model)) = split_provider_prefixed_model_with(model, custom_list) {
        if let Some((provider, items)) = manifests
            .iter()
            .find(|(provider, _)| provider.eq_ignore_ascii_case(&target_provider))
        {
            let declared = entry_id_in_manifest(items, &inner_model).is_some();
            let mapped = rules.mappings.iter().any(|mapping| {
                mapping.alias.eq_ignore_ascii_case(&inner_model)
                    && mapping.provider.as_deref().map_or(true, |owner| owner.eq_ignore_ascii_case(provider))
                    && entry_id_in_manifest(items, &mapping.target).is_some()
            });
            return if declared || mapped { vec![provider.clone()] } else { Vec::new() };
        }
        if let Some(provider) = custom_list.iter().find(|provider| {
            provider
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.eq_ignore_ascii_case(&target_provider))
        }) {
            let declared = provider
                .get("models")
                .and_then(Value::as_array)
                .is_some_and(|models| models.iter().any(|entry| model_id(entry).eq_ignore_ascii_case(&inner_model)));
            let mapped = provider
                .get("mappings")
                .and_then(Value::as_array)
                .is_some_and(|mappings| {
                    mappings.iter().any(|mapping| {
                        mapping
                            .get("alias")
                            .and_then(Value::as_str)
                            .is_some_and(|alias| alias.eq_ignore_ascii_case(&inner_model))
                    })
                });
            if declared || mapped {
                if let Some(id) = provider.get("id").and_then(Value::as_str) {
                    return vec![id.to_string()];
                }
            }
        }
        return Vec::new();
    }
    let exact = manifests.iter().any(|(_, items)| {
        items.iter().any(|item| model_id(item).eq_ignore_ascii_case(model))
    });
    let mut result: Vec<_> = manifests.iter().filter(|(provider, items)| {
        let declared = if exact {
            items.iter().any(|item| model_id(item).eq_ignore_ascii_case(model))
        } else {
            entry_id_in_manifest(items, model).is_some()
        };
        let mapped = rules.mappings.iter().any(|mapping| {
            mapping.alias.eq_ignore_ascii_case(model)
                && mapping.provider.as_deref().map_or(true, |owner| owner.eq_ignore_ascii_case(provider))
                && entry_id_in_manifest(items, &mapping.target).is_some()
        });
        declared || mapped
    }).map(|(provider, _)| provider.clone()).collect();
    result.extend(custom_list.iter().filter_map(|provider| {
        let models = provider.get("models")?.as_array()?;
        let declared = models.iter().any(|entry| model_id(entry).eq_ignore_ascii_case(model));
        let mapped = provider
            .get("mappings")
            .and_then(Value::as_array)
            .is_some_and(|mappings| {
                mappings.iter().any(|mapping| {
                    mapping
                        .get("alias")
                        .and_then(Value::as_str)
                        .is_some_and(|alias| alias.eq_ignore_ascii_case(model))
                })
            });
        (declared || mapped)
            .then(|| provider.get("id").and_then(Value::as_str).unwrap_or("").to_string())
    }));
    result
}

/// 只返回有开启绑定的提供商，不把关闭的 ID 回落给默认提供商。
pub fn forwarding_providers(model: &str) -> Vec<String> {
    fn collect(group: &crate::server::config::RoutingGroup, profiles: &crate::server::config::RoutingProfiles,
        seen: &mut std::collections::HashSet<String>, providers: &mut Vec<String>) {
        if !group.enabled || group.hidden || !seen.insert(group.id.clone()) { return; }
        for member in group.members.iter().filter(|member| member.included) {
            if let Some(child) = profiles.groups.get(&member.group) { collect(child, profiles, seen, providers); }
            else if member.group.is_empty() && !providers.contains(&member.provider)
                && crate::server::core::routing_groups::catalog_model(&member.provider, &member.model).is_some() {
                providers.push(member.provider.clone());
            }
        }
    }
    let profiles = crate::server::config::routing_profiles();
    let mut providers = Vec::new();
    if let Some(group) = profiles.group_for_model(model) { collect(group, &profiles, &mut Default::default(), &mut providers); }
    providers
}

/// 「这个名字是不是被关掉了」—— 只在广告里没有它时用来区分「承载家全被关闭」
/// 与「根本没有这个名字」两种 404 文案（`pipeline::resolve_model` 与
/// `provider_loop::forward_with_providers` 各判一次）。
///
/// ── 判据为什么只剩 `providers_for_model`（两条别名兜底已删）──────
/// 曾经这里还兜着两条「只要**存在**同名的映射条目就算被关闭」：内建家的
/// `has_alias(model)` 与自定义家 mappings 的 alias 扫描。它们在「上游把某个
/// 模型下线、映射的目标已经不在任何清单里」时会**误命中** —— 别名确实还在
/// 配置里，但它指向的上游已经没了，既调不通，也不该报「已在网关中关闭」：
/// 那句文案会把用户引去模型管理页找一个**已经不在列表里**的开关。
/// 它本来想覆盖的「别名在、目标也仍在清单里、只是开关关了」已经被
/// [`providers_for_model`] 覆盖 —— 那个函数**不过滤 `enabled`**（见它的注释），
/// 只要有承载者就非空，所以这两条兜底整条删掉也不会漏判；剩下的悬空别名
/// 据此归入「模型不存在」，与它实际的处境一致。
pub fn model_blocked_everywhere(model: &str) -> bool {
    if !forwarding_providers(model).is_empty() {
        return false;
    }
    !providers_for_model(model).is_empty()
}

pub fn wire_target_for_provider(model: &str, provider_id: &str, _account: Option<&Value>) -> WireTarget {
    let stripped = split_provider_prefixed_model(model)
        .filter(|(target_provider, _)| target_provider.eq_ignore_ascii_case(provider_id))
        .map(|(_, inner)| inner);
    source_wire_target_for_provider(stripped.as_deref().unwrap_or(model), provider_id)
}

/// Source-model tests retain the exact upstream name and its original binding.
pub fn source_wire_target_for_provider(model: &str, provider_id: &str) -> WireTarget {
    let requested = model.trim();
    let resolved = if custom_providers::is_custom_provider_id(provider_id) {
        None
    } else {
        builtin_target(&model_rules::shared(), provider_id, &manifest_for_provider(provider_id), requested)
    };
    resolved.unwrap_or_else(|| WireTarget { model: requested.to_string(), reasoning: None })
}

/// 路由分组已选定上游目标模型时的直接解析（不经别名重定向）：
/// 保留模型清单中的精确大小写，并继承该默认模型在模型管理中绑定的思考等级。
pub fn direct_wire_target_for_provider(model: &str, provider_id: &str) -> WireTarget {
    let requested = model.trim();
    if requested.is_empty() || custom_providers::is_custom_provider_id(provider_id) {
        return WireTarget { model: requested.to_string(), reasoning: None };
    }
    let rules = model_rules::shared();
    let manifest = manifest_for_provider(provider_id);
    let id = manifest
        .iter()
        .find(|entry| model_id(entry).eq_ignore_ascii_case(requested))
        .map(model_id)
        .unwrap_or_else(|| requested.to_string());
    let reasoning = rules
        .binding(provider_id, &id, &id)
        .and_then(|mapping| mapping.reasoning.clone());
    WireTarget { model: id, reasoning }
}

/// 某一家实际会收到的上游模型真名（内置 / 插件与自定义提供商统一口径，供提示词规则与命中测试使用）。
pub fn effective_upstream_model(model: &str, provider_id: &str, account: Option<&Value>) -> String {
    let requested = model.trim();
    if requested.is_empty() {
        return String::new();
    }
    if custom_providers::is_custom_provider_id(provider_id) {
        custom_providers::wire_model_for(provider_id, requested).0
    } else {
        wire_target_for_provider(requested, provider_id, account).model
    }
}

/// 批量查询「哪些提供商可将某对话模型纳入转发」的一次性倒排索引。
///
/// 供管理面批量遍历全量模型（如并发请求配置页）复用：只构建一次全部提供商的
/// 模型清单与自定义提供商快照，并按小写对外模型名建立倒排表，查询复杂度为 O(1)。
pub struct ChatRoutingIndex {
    by_model: HashMap<String, Vec<String>>,
}

impl ChatRoutingIndex {
    pub fn build() -> Self {
        let accounts: Vec<Value> = crate::server::core::account_store::plugin_accounts::shared()
            .map(|store| store.routing_snapshot().accounts.iter().map(|account| (**account).clone()).collect())
            .unwrap_or_default();
        let profiles = crate::server::core::routing_discovery::effective_profiles(&crate::server::config::routing_profiles(), &accounts);
        let by_model = crate::server::core::routing_groups::chat_provider_index(&accounts, &profiles);
        Self { by_model }
    }

    /// 返回开启了绑定且属于对话模型的提供商列表（O(1) 查表，口径与 `forwarding_providers` + 排除非对话模型一致）。
    pub fn eligible_providers(&self, model: &str) -> &[String] {
        let key = model.trim().to_ascii_lowercase();
        self.by_model.get(&key).map(Vec::as_slice).unwrap_or(&[])
    }
}
