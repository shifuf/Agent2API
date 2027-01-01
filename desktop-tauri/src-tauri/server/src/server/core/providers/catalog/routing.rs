//! 对外模型名到上游模型的解析。路由与发送侧共用本解析，避免选中一家后再换一套规则。

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::server::core::{custom_providers, model_rules};
use crate::server::core::models::model_id;

use super::{all_provider_ids, manifest_for_provider};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WireTarget {
    pub model: String,
    pub reasoning: Option<String>,
}

/// 当「供应商前缀模型名」开关开启时，识别安全前缀、ID 前缀和传统 ID 后缀。
///
/// - 开关关闭时直接返回 `None`（零开销、不改变既有行为）；
/// - 按每个斜线边界核对已知执行体和它的真实模型清单，保留模型名内的斜线；
/// - 只接受唯一的 provider/model 身份，避免同名展示渠道被首项顺序决定；
/// - 同时兼容提供商的英文标识（`provider_id`）与中文显示名（`providers::label_of`）；
/// - 第一段无法匹配任何已知提供商时返回 `None`，按普通模型名走原有路由，绝不误伤。
pub fn split_provider_prefixed_model(model: &str) -> Option<(String, String)> {
    if !crate::server::config::routing_settings().provider_prefixed_models {
        return None;
    }
    if !model.contains('/') || model.trim().is_empty() || model.trim().len() > 1024 {
        return None;
    }
    let custom_list = custom_providers::shared_list();
    let provider_ids = provider_ids_with_custom(&all_provider_ids(), &custom_list);
    let rules = model_rules::shared();
    let manifests: Vec<_> = provider_ids.iter()
        .filter(|provider| custom_provider(custom_list.as_slice(), provider).is_none())
        .map(|provider| (provider.clone(), manifest_for_provider(provider)))
        .collect();
    let catalog = DirectedCatalog::build(&provider_ids, &manifests, &custom_list, &rules);
    split_provider_prefixed_model_in(model, &catalog)
}

fn split_provider_prefixed_model_with(model: &str, custom_list: &[Value]) -> Option<(String, String)> {
    if !crate::server::config::routing_settings().provider_prefixed_models {
        return None;
    }
    if !model.contains('/') || model.trim().is_empty() || model.trim().len() > 1024 {
        return None;
    }
    let provider_ids = provider_ids_with_custom(&all_provider_ids(), custom_list);
    let rules = model_rules::shared();
    let manifests: Vec<_> = provider_ids.iter()
        .filter(|provider| custom_provider(custom_list, provider).is_none())
        .map(|provider| (provider.clone(), manifest_for_provider(provider)))
        .collect();
    let catalog = DirectedCatalog::build(&provider_ids, &manifests, custom_list, &rules);
    split_provider_prefixed_model_in(model, &catalog)
}

fn split_provider_prefixed_model_in(model: &str, catalog: &DirectedCatalog) -> Option<(String, String)> {
    if catalog.is_routing_group_model(model) {
        return None;
    }
    let model = model.trim();
    if model.is_empty() || model.len() > 1024 {
        return None;
    }
    if let Some((provider, inner)) = model.split_once('/') {
        if catalog.provider_matches(provider).iter().any(|id| catalog.model_id(id, inner).is_some()) {
            let mut candidates = catalog.provider_matches(provider).into_iter().filter_map(|id| {
                catalog.model_id(&id, inner).map(|model| (id, model))
            }).collect::<Vec<_>>();
            candidates.sort_by(|left, right| left.0.to_ascii_lowercase().cmp(&right.0.to_ascii_lowercase()));
            candidates.dedup_by(|left, right| left.0.eq_ignore_ascii_case(&right.0) && left.1.eq_ignore_ascii_case(&right.1));
            return match candidates.as_slice() { [(provider, model)] => Some((provider.clone(), model.clone())), _ => None };
        }
    }
    if let Some((inner, provider)) = model.rsplit_once('/') {
        let mut candidates = catalog.provider_matches(provider).into_iter().filter_map(|id| {
            catalog.model_id(&id, inner).map(|model| (id, model))
        }).collect::<Vec<_>>();
        candidates.sort_by(|left, right| left.0.to_ascii_lowercase().cmp(&right.0.to_ascii_lowercase()));
        candidates.dedup_by(|left, right| left.0.eq_ignore_ascii_case(&right.0) && left.1.eq_ignore_ascii_case(&right.1));
        if candidates.len() == 1 {
            return candidates.into_iter().next();
        }
        if !candidates.is_empty() {
            return None;
        }
    }
    let mut candidates = Vec::<(String, String)>::new();
    for (boundary, _) in model.match_indices('/') {
        let left = model[..boundary].trim();
        let right = model[boundary + 1..].trim();
        if left.is_empty() || right.is_empty() {
            continue;
        }
        let prefix_providers = catalog.provider_matches(left);
        let suffix_providers = catalog.provider_matches(right);
        let mut looks_like_provider_boundary = false;
        for provider in prefix_providers {
            if let Some(inner) = catalog.model_id(&provider, right) {
                candidates.push((provider, inner));
                looks_like_provider_boundary = true;
            }
        }
        if !looks_like_provider_boundary {
            for provider in suffix_providers {
                if let Some(inner) = catalog.model_id(&provider, left) {
                    candidates.push((provider, inner));
                }
            }
        }
    }
    candidates.sort_by(|left, right| {
        left.0.to_ascii_lowercase().cmp(&right.0.to_ascii_lowercase())
            .then_with(|| left.1.to_ascii_lowercase().cmp(&right.1.to_ascii_lowercase()))
    });
    candidates.dedup_by(|left, right| {
        left.0.eq_ignore_ascii_case(&right.0) && left.1.eq_ignore_ascii_case(&right.1)
    });
    match candidates.as_slice() {
        [(provider, inner)] => Some((provider.clone(), inner.clone())),
        _ => None,
    }
}

struct DirectedProvider {
    id: String,
    models: HashMap<String, String>,
}

struct DirectedCatalog {
    providers: HashMap<String, DirectedProvider>,
    by_token: HashMap<String, Vec<String>>,
    ordered_ids: Vec<String>,
    routing_group_models: HashSet<String>,
}

impl DirectedCatalog {
    fn build(
        provider_ids: &[String],
        manifests: &[(String, Vec<Value>)],
        custom_list: &[Value],
        rules: &model_rules::ModelRules,
    ) -> Self {
        let mut providers = HashMap::new();
        let mut by_token = HashMap::<String, Vec<String>>::new();
        let mut ordered_ids = Vec::new();
        let profiles = crate::server::config::routing_profiles();
        let routing_group_models = profiles.groups.values().flat_map(|group| {
            std::iter::once(group.model.to_ascii_lowercase())
                .chain(group.exact_aliases().map(str::to_ascii_lowercase))
        }).collect();
        for id in provider_ids {
            let Some(id) = canonical_provider_id(provider_ids, id) else { continue };
            if providers.contains_key(&id.to_ascii_lowercase()) { continue; }
            let model_index = if let Some(custom) = custom_provider(custom_list, &id) {
                custom_model_index(&id, custom)
            } else {
                manifests.iter()
                    .find(|(owner, _)| owner.eq_ignore_ascii_case(&id))
                    .map(|(_, manifest)| builtin_model_index(rules, &id, manifest))
                    .unwrap_or_default()
            };
            providers.insert(id.to_ascii_lowercase(), DirectedProvider { id: id.clone(), models: model_index });
            ordered_ids.push(id.clone());
            add_provider_token(&mut by_token, &id, &id);
            let label = super::super::label_of(&id);
            add_provider_token(&mut by_token, &label, &id);
        }
        Self { providers, by_token, ordered_ids, routing_group_models }
    }

    fn is_routing_group_model(&self, requested: &str) -> bool {
        self.routing_group_models.contains(&requested.trim().to_ascii_lowercase())
    }

    fn provider_matches(&self, token: &str) -> Vec<String> {
        let keys = provider_token_keys(token);
        let mut matches = Vec::new();
        for key in keys {
            if let Some(ids) = self.by_token.get(&key) {
                for id in ids {
                    if !matches.iter().any(|known: &String| known.eq_ignore_ascii_case(id)) {
                        matches.push(id.clone());
                    }
                }
            }
        }
        let explicit = token.trim().to_lowercase();
        if let Some(provider) = self.providers.get(&explicit) { return vec![provider.id.clone()]; }
        matches
    }

    fn model_id(&self, provider: &str, requested: &str) -> Option<String> {
        let provider = self.providers.get(&provider.to_ascii_lowercase())?;
        provider.models.get(&requested.trim().to_lowercase()).cloned()
    }

    fn model_names_for(&self, provider: &str, canonical: &str) -> Vec<String> {
        let Some(provider) = self.providers.get(&provider.to_ascii_lowercase()) else { return Vec::new() };
        provider.models.iter()
            .filter(|(_, target)| target.eq_ignore_ascii_case(canonical))
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn providers_for_model(&self, requested: &str) -> Vec<String> {
        let requested = requested.trim().to_lowercase();
        self.ordered_ids.iter().filter(|id| {
            self.providers.get(&id.to_lowercase())
                .is_some_and(|provider| provider.models.contains_key(&requested))
        }).cloned().collect()
    }

    fn provider_model_id(&self, provider: &str, requested: &str) -> Option<String> {
        self.model_id(provider, requested)
    }
}

fn provider_ids_with_custom(builtin: &[String], custom_list: &[Value]) -> Vec<String> {
    let mut ids = builtin.to_vec();
    for id in custom_list.iter().filter_map(|item| item.get("id").and_then(Value::as_str)) {
        if !id.trim().is_empty() && !ids.iter().any(|known| known.eq_ignore_ascii_case(id)) {
            ids.push(id.trim().to_string());
        }
    }
    ids
}

fn canonical_provider_id<'a>(provider_ids: &'a [String], provider: &str) -> Option<String> {
    provider_ids.iter().find(|id| id.eq_ignore_ascii_case(provider)).cloned()
}

fn custom_provider<'a>(custom_list: &'a [Value], provider: &str) -> Option<&'a Value> {
    custom_list.iter().find(|item| {
        item.get("id").and_then(Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(provider))
    })
}

fn custom_model_index(provider: &str, item: &Value) -> HashMap<String, String> {
    custom_providers::public_models(item).into_iter().filter_map(|entry| {
        let public_name = model_id(&entry);
        let canonical = custom_providers::resolve_binding(item, &public_name)?.0;
        (!public_name.is_empty() && !canonical.is_empty())
            .then(|| (public_name.to_lowercase(), canonical))
    }).collect()
}

fn builtin_model_index(
    rules: &model_rules::ModelRules,
    provider: &str,
    manifest: &[Value],
) -> HashMap<String, String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut add_name = |name: String| {
        if !name.trim().is_empty() && seen.insert(name.to_lowercase()) {
            names.push(name);
        }
    };
    for item in manifest {
        if rules.default_enabled(provider, &model_id(item)) {
            add_name(model_id(item));
        }
    }
    for item in manifest {
        if let Some(name) = item.get("name").map(crate::server::core::models::shape_value_text) {
            if rules.default_enabled(provider, &model_id(item)) {
                add_name(name);
            }
        }
    }
    for mapping in rules.mappings.iter().filter(|mapping| {
        mapping.enabled
            && mapping.provider.as_deref().map_or(true, |owner| owner.eq_ignore_ascii_case(provider))
    }) {
        add_name(mapping.alias.clone());
    }
    names.into_iter().filter_map(|requested| {
        let canonical = builtin_target(rules, provider, manifest, &requested)
            .map(|target| target.model)?;
        Some((requested.to_lowercase(), canonical))
    }).collect()
}

fn add_provider_token(tokens: &mut HashMap<String, Vec<String>>, token: &str, provider: &str) {
    for key in provider_token_keys(token) {
        let providers = tokens.entry(key).or_default();
        if !providers.iter().any(|id| id.eq_ignore_ascii_case(provider)) {
            providers.push(provider.to_string());
        }
    }
}

fn provider_token_keys(token: &str) -> Vec<String> {
    let token = token.trim();
    if token.is_empty() { return Vec::new(); }
    let mut keys = vec![token.to_lowercase()];
    let compact = token.chars().filter(|character| !character.is_whitespace()).collect::<String>().to_lowercase();
    if !compact.is_empty() && !keys.contains(&compact) { keys.push(compact); }
    let hermes = crate::server::core::hermes_models::collapse_whitespace_hyphen(token).to_lowercase();
    if !hermes.is_empty() && !keys.contains(&hermes) { keys.push(hermes); }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn safe_provider_prefix_requires_unique_real_model_identity() {
        crate::test_support::isolated(
            concat!(module_path!(), "::safe_provider_prefix_requires_unique_real_model_identity"),
            || {
                let dir = tempfile::tempdir().unwrap();
                let db = crate::server::db::Db::open(&dir.path().join("agent2api.db")).unwrap();
                crate::server::config::init(Some(db));
                assert!(crate::server::config::set_routing(crate::server::config::RoutingPatch {
                    provider_prefixed_models: Some(true),
                    ..Default::default()
                }));
                let providers = vec![
                    json!({"id":"custom-one","name":"Same Label","enabled":true,"protocol":"openai","baseUrl":"https://one.example/v1","models":[{"id":"model/with/slashes"}]}),
                    json!({"id":"custom-two","name":"Same Label","enabled":true,"protocol":"openai","baseUrl":"https://two.example/v1","models":[{"id":"model/with/slashes"}]}),
                ];
                assert_eq!(
                    split_provider_prefixed_model_with("custom-one/model/with/slashes", &providers),
                    Some(("custom-one".into(), "model/with/slashes".into()))
                );
                assert_eq!(
                    split_provider_prefixed_model_with("model/with/slashes/custom-one", &providers),
                    Some(("custom-one".into(), "model/with/slashes".into()))
                );
                assert_eq!(
                    split_provider_prefixed_model_with("Same-Label/model/with/slashes", &providers),
                    None
                );
            },
        );
    }

    #[test]
    fn split_disallows_ambiguous_hyphenated_provider_label() {
        crate::test_support::isolated(
            concat!(module_path!(), "::split_disallows_ambiguous_hyphenated_provider_label"),
            || {
                let dir = tempfile::tempdir().unwrap();
                let db = crate::server::db::Db::open(&dir.path().join("agent2api.db")).unwrap();
                crate::server::config::init(Some(db));
                assert!(crate::server::config::set_routing(crate::server::config::RoutingPatch {
                    provider_prefixed_models: Some(true),
                    ..Default::default()
                }));
                let providers = vec![
                    json!({"id":"custom-one","name":"Same Label","enabled":true,"protocol":"openai","baseUrl":"https://one.example/v1","models":[{"id":"model-a"}]}),
                    json!({"id":"custom-two","name":"Same Label","enabled":true,"protocol":"openai","baseUrl":"https://two.example/v1","models":[{"id":"model-b"}]}),
                ];
                assert_eq!(split_provider_prefixed_model_with("Same-Label/model-a", &providers), None);
            },
        );
    }

    #[test]
    fn explicit_provider_id_wins_collision_with_another_providers_display_label() {
        let ids = vec!["provider-a".to_string(), "provider-b".to_string()];
        let manifests = vec![
            ("provider-a".to_string(), vec![json!({"id":"a-model"})]),
            ("provider-b".to_string(), vec![json!({"id":"b-model"})]),
        ];
        let catalog = DirectedCatalog::build(&ids, &manifests, &[], &model_rules::ModelRules::default());
        assert_eq!(catalog.provider_matches("provider-a"), vec!["provider-a".to_string()]);
    }

    #[test]
    fn directed_catalog_indexes_custom_aliases_without_builtin_ids() {
        let custom = vec![json!({
            "id": "custom-one", "name": "Custom One", "enabled": true,
            "models": [{"id": "native/with/slashes", "enabled": true}],
            "mappings": [{"alias": "friendly", "target": "native/with/slashes", "enabled": true}]
        })];
        let ids = vec!["custom-one".to_string()];
        let catalog = DirectedCatalog::build(&ids, &[], &custom, &model_rules::ModelRules::default());
        assert_eq!(catalog.model_id("custom-one", "friendly"), Some("native/with/slashes".into()));
        assert_eq!(split_provider_prefixed_model_in("custom-one/friendly", &catalog),
            Some(("custom-one".into(), "native/with/slashes".into())));
        assert_eq!(split_provider_prefixed_model_in("friendly/custom-one", &catalog),
            Some(("custom-one".into(), "native/with/slashes".into())));
    }

    #[test]
    fn directed_catalog_uses_target_identity_for_builtin_aliases() {
        let provider_ids = vec!["example".to_string()];
        let manifests = vec![("example".to_string(), vec![
            json!({"id":"native-model","name":"Friendly Model"}),
        ])];
        let rules = model_rules::ModelRules {
            mappings: vec![model_rules::Mapping {
                alias: "public-alias".into(), target: "native-model".into(), provider: Some("example".into()),
                reasoning: None, owned_by: None, enabled: true,
            }],
            ..Default::default()
        };
        let catalog = DirectedCatalog::build(&provider_ids, &manifests, &[], &rules);
        assert_eq!(catalog.model_id("example", "public-alias"), Some("native-model".into()));
        assert_eq!(catalog.model_id("example", "native-model"), Some("native-model".into()));
        assert_eq!(catalog.model_id("example", "friendly model"), Some("native-model".into()));
    }

    #[test]
    fn directed_catalog_prefers_native_model_over_display_name_and_deduplicates_alias_targets() {
        let provider_ids = vec!["example".to_string()];
        let manifests = vec![("example".to_string(), vec![
            json!({"id":"native-id","name":"Friendly Name"}),
            json!({"id":"alias-target","name":"alias"}),
        ])];
        let rules = model_rules::ModelRules::default();
        let catalog = DirectedCatalog::build(&provider_ids, &manifests, &[], &rules);
        assert_eq!(catalog.model_id("example", "Friendly Name"), Some("native-id".into()));
        assert_eq!(catalog.model_id("example", "alias"), Some("alias-target".into()));
    }

    #[test]
    fn explicit_routing_group_id_with_slash_is_never_split_as_provider_model() {
        crate::test_support::isolated(
            concat!(module_path!(), "::explicit_routing_group_id_with_slash_is_never_split_as_provider_model"),
            || {
                let dir = tempfile::tempdir().unwrap();
                let db = crate::server::db::Db::open(&dir.path().join("agent2api.db")).unwrap();
                crate::server::config::init(Some(db));
                assert!(crate::server::config::set_routing(crate::server::config::RoutingPatch {
                    provider_prefixed_models: Some(true), ..Default::default()
                }));
                let group = crate::server::config::RoutingGroup {
                    id: "route-with-slash".into(), name: "Slash Route".into(), model: "custom-one/model".into(),
                    kind: crate::server::config::RoutingGroupKind::Chat, description: String::new(), owned_by: None, matchers: Vec::new(),
                    strategy: "order".into(), sticky: "off".into(), priority: None, members: Vec::new(), enabled: true, auto: false, hidden: false,
                    match_patterns: Vec::new(), pick: String::new(), sink: None, first_token: 0, patience: -1, rules: Vec::new(), classifier: String::new(),
                    classifier_timeout: 8, effort: String::new(), context: -1, levels: Vec::new(), family: String::new(), unlists: false,
                };
                let expected = crate::server::config::routing_groups::revision(None);
                let group_id = group.id.clone();
                crate::server::config::routing_groups::save(&group_id, Some(group), &expected).unwrap();
                let custom = vec![json!({
                    "id": "custom-one", "name": "Custom One", "enabled": true,
                    "models": [{"id":"model","enabled":true}], "mappings": []
                })];
                assert_eq!(split_provider_prefixed_model_with("custom-one/model", &custom), None);
            },
        );
    }

    #[test]
    fn multiple_slashes_inside_model_are_indexed_once_and_return_canonical_model_id() {
        let ids = vec!["provider".to_string()];
        let manifests = vec![("provider".to_string(), vec![
            json!({"id":"vendor/model/family-v2","name":"Vendor Model Family V2"}),
        ])];
        let catalog = DirectedCatalog::build(&ids, &manifests, &[], &model_rules::ModelRules::default());
        assert_eq!(split_provider_prefixed_model_in("provider/vendor/model/family-v2", &catalog),
            Some(("provider".into(), "vendor/model/family-v2".into())));
        assert_eq!(split_provider_prefixed_model_in("vendor/model/family-v2/provider", &catalog),
            Some(("provider".into(), "vendor/model/family-v2".into())));
    }
}

/// Resolve a public spelling against one explicitly selected provider.
pub fn provider_model_id(provider: &str, requested: &str) -> Option<String> {
    let custom_list = custom_providers::shared_list();
    if let Some(item) = custom_provider(&custom_list, provider) {
        return custom_model_index(provider, item).get(&requested.trim().to_lowercase()).cloned();
    }
    let provider = all_provider_ids().into_iter()
        .find(|id| id.eq_ignore_ascii_case(provider))?;
    let manifest = manifest_for_provider(&provider);
    let rules = model_rules::shared();
    builtin_model_index(&rules, &provider, &manifest).get(&requested.trim().to_lowercase()).cloned()
}

/// Resolve one catalog spelling in a provider context, accepting a provider prefix only
/// when it identifies that same provider. Exact provider-owned IDs keep precedence.
pub fn advertised_directed_model(provider: &str, requested: &str) -> bool {
    provider_model_id(provider, requested).is_some()
}

/// Shared snapshot for Hermes catalog conversion. Resolving each row against the complete
/// provider registry repeatedly would reload every provider manifest for every model.
pub(crate) struct PublicModelResolver {
    catalog: DirectedCatalog,
}

impl PublicModelResolver {
    pub(crate) fn build() -> Self {
        if !crate::server::config::routing_settings().provider_prefixed_models {
            return Self { catalog: DirectedCatalog::build(&[], &[], &[], &model_rules::ModelRules::default()) };
        }
        let custom_list = custom_providers::shared_list();
        let provider_ids = provider_ids_with_custom(&all_provider_ids(), &custom_list);
        let rules = model_rules::shared();
        let manifests: Vec<_> = provider_ids.iter()
            .filter(|provider| custom_provider(&custom_list, provider).is_none())
            .map(|provider| (provider.clone(), manifest_for_provider(provider)))
            .collect();
        Self { catalog: DirectedCatalog::build(&provider_ids, &manifests, &custom_list, &rules) }
    }

    pub(crate) fn split(&self, requested: &str) -> Option<(String, String)> {
        split_provider_prefixed_model_in(requested, &self.catalog)
    }

    pub(crate) fn model_id(&self, provider: &str, requested: &str) -> Option<String> {
        self.catalog.model_id(provider, requested)
    }

    pub(crate) fn catalog_model_id_for_provider(&self, provider: &str, requested: &str) -> Option<String> {
        if let Some(model) = self.catalog.model_id(provider, requested) {
            return Some(model);
        }
        let (target_provider, model) = self.split(requested)?;
        target_provider.eq_ignore_ascii_case(provider).then_some(model)
    }

    pub(crate) fn model_names_for(&self, provider: &str, canonical: &str) -> Vec<String> {
        self.catalog.model_names_for(provider, canonical)
    }

    pub(crate) fn providers_for_model(&self, requested: &str) -> Vec<String> {
        self.catalog.providers_for_model(requested)
    }

    pub(crate) fn provider_model_id(&self, provider: &str, requested: &str) -> Option<String> {
        self.catalog.provider_model_id(provider, requested)
    }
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
    let directed = crate::server::config::routing_settings().provider_prefixed_models
        .then(|| {
            let ids = manifests.iter().map(|(provider, _)| provider.clone()).collect::<Vec<_>>();
            let ids = provider_ids_with_custom(&ids, custom_list);
            let catalog = DirectedCatalog::build(&ids, manifests, custom_list, rules);
            split_provider_prefixed_model_in(model, &catalog)
        })
        .flatten();
    if let Some((target_provider, inner_model)) = directed {
        if let Some((provider, items)) = manifests
            .iter()
            .find(|(provider, _)| provider.eq_ignore_ascii_case(&target_provider))
        {
            return if builtin_target(rules, provider, items, &inner_model).is_some() {
                vec![provider.clone()]
            } else {
                Vec::new()
            };
        }
        if let Some(provider) = custom_list.iter().find(|provider| {
            provider
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.eq_ignore_ascii_case(&target_provider))
        }) {
            if custom_providers::resolve_binding(provider, &inner_model).is_some() {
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
