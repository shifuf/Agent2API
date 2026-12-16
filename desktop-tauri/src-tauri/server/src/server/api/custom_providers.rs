//! 自定义提供商管理 API（设置页「自定义提供商」区域）：
//!
//! - `GET  /api/custom-providers`          → `{providers: [...]}`（按 createdAt 升序）
//! - `POST /api/custom-providers`          → 新建提供商，**同时**创建该家第一个账号
//! - `POST /api/custom-providers/update`   → `{id, name?, protocol?, baseUrl?, enabled?, keyGroups?}`
//! - `POST /api/custom-providers/remove`   → `{id}`，级联删除名下全部账号，
//!                                            保留各网关 Key 已配置的渠道范围限制
//! - `POST /api/custom-providers/models`   → `{providerId, models, mappings}`，整表保存
//! - `POST /api/custom-providers/fetch-models` → `{providerId}`，服务端代理拉取上游清单
//!
//! 本模块只做「HTTP 形状 ↔ core 调用」的翻译（core 的校验与存储语义见
//! `core::custom_providers` 与 `account_store::custom_accounts` 的模块头）。
//! 挂 protected（与 /api/models/manage 同级敏感：它们写配置、写账号库，
//! fetch-models 还会**真打上游**）。
//!
//! ── 为什么「新建」要一次带上第一个账号 ────────────────────────
//! 用户建一个自定义提供商的动机几乎总是「我要连这个上游」，凭证（apiKey）
//! 在同一个表单里；分开两个请求会让「建了提供商但没建账号」成为常态中间态
//! （它不报错、也不可用，界面上是一个空分组）。一次事务式地建齐，失败时
//! 回滚提供商（见 `create_custom_provider` 的说明），不留半成品。
//!
//! ── 模型清单的两步式（fetch → confirm → save）─────────────────
//! 模型管理获取清单时，同时把已验证的模型并入实际取数账号的模型范围。
//! 渠道模型清单仍由前端勾选后通过 /models 整表保存，获取不会发布对外模型。
//! 带草稿地址、accountId 或 apiKey 的分组编辑探测只返回候选，选择通过保存生效。

use axum::body::Bytes;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};

use crate::server::core::account_store::custom_accounts::key_groups;
use crate::server::core::capability;
use crate::server::core::custom_providers;
use crate::server::core::model_pricing::{self, ModelPricingSettings};
use crate::server::core::models::model_id;
use crate::server::errors;
use crate::server::http::{ok_json, parse_body};
use crate::server::logging;
use crate::server::ServerState;

/// 为管理接口返回的自定义提供商记录附加只读模型元信息（能力识别、思考档位、计价）。
///
/// 原始存储字段 `models[].capabilities`（用户手动覆盖的稀疏表）原样保留，避免前端
/// 整表提交时把 `models.dev` 补齐值误存为用户覆盖；管理页展示读取 `effectiveCapabilities`、
/// `capOverrides`、`capSources`、`reasoning*` 与 `pricing`，与内置提供商保持同一口径。
fn enrich_provider_with(provider: &mut Value, pricing: &ModelPricingSettings, now_ms: i64) {
    let provider_id = provider
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let provider_meta = json!({
        "protocol": provider.get("protocol").cloned().unwrap_or(Value::Null),
        "baseUrl": provider.get("baseUrl").cloned().unwrap_or(Value::Null),
        "presetKey": provider.get("presetKey").cloned().unwrap_or(Value::Null),
    });
    let Some(models) = provider.get_mut("models").and_then(Value::as_array_mut) else {
        return;
    };
    for model in models.iter_mut() {
        let mid = model_id(model);
        if mid.is_empty() {
            continue;
        }
        let explicit_protocol = model
            .get("protocol")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let effective_protocol = explicit_protocol
            .map(str::to_string)
            .unwrap_or_else(|| custom_providers::effective_protocol_of_provider(&provider_meta, Some(&mid)));
        let (enriched, cap_overrides) = custom_providers::enrich_model(model);
        let effective_caps = capability::effective(&enriched);
        let pricing_json = model_pricing::model_manage_pricing_json(pricing, &provider_id, &mid, now_ms);
        let Some(object) = model.as_object_mut() else {
            continue;
        };
        if effective_protocol == custom_providers::PROTOCOL_IMAGES {
            object.insert("kind".to_string(), json!("image"));
            object.insert("output_modalities".to_string(), json!(["image"]));
            object.insert("supports_image_generation".to_string(), json!(true));
            object.insert("supports_image_editing".to_string(), json!(true));
        } else if effective_protocol == custom_providers::PROTOCOL_EMBEDDINGS {
            object.insert("kind".to_string(), json!("embedding"));
            object.remove("output_modalities");
            object.remove("supports_image_generation");
            object.remove("supports_image_editing");
        } else if effective_protocol == custom_providers::PROTOCOL_RERANK {
            object.insert("kind".to_string(), json!("rerank"));
            object.remove("output_modalities");
            object.remove("supports_image_generation");
            object.remove("supports_image_editing");
        } else if effective_protocol == custom_providers::PROTOCOL_DECISIONS
            || effective_protocol == custom_providers::PROTOCOL_SYSTEMONE
        {
            object.insert("kind".to_string(), json!("decision"));
            object.remove("output_modalities");
            object.remove("supports_image_generation");
            object.remove("supports_image_editing");
        } else {
            object.remove("kind");
            object.remove("output_modalities");
            object.remove("supports_image_generation");
            object.remove("supports_image_editing");
        }
        object.insert("effectiveCapabilities".to_string(), effective_caps);
        object.insert("capOverrides".to_string(), json!(cap_overrides));
        for key in [
            "capSources",
            "reasoningLevels",
            "reasoningDefaultLevel",
            "reasoningFixedLevel",
            "reasoningBindingSupported",
            "reasoningSource",
            "modelsDevCanonical",
            "modelsDevLevelsProvider",
        ] {
            if let Some(value) = enriched.get(key) {
                if !value.is_null() {
                    object.insert(key.to_string(), value.clone());
                }
            }
        }
        object.insert("pricing".to_string(), pricing_json);
    }
}

fn enrich_provider(mut provider: Value) -> Value {
    let pricing = model_pricing::settings();
    let now_ms = logging::now_ms();
    enrich_provider_with(&mut provider, &pricing, now_ms);
    provider
}

/// 解析请求体（空 body 视为 `{}`）；非对象形态一律 400。
///
/// 与 `model_manage::body_object` 同一形状 —— 没有复用是刻意的：那个函数是
/// 该模块的私有实现，为一次复用把它提升成公共设施反而模糊了归属。
fn body_object(body: &Bytes) -> Result<serde_json::Map<String, Value>, Response> {
    let payload = parse_body(body).map_err(|error| errors::management_error(400, error.message))?;
    payload
        .as_object()
        .cloned()
        .ok_or_else(|| errors::management_error(400, "请求体必须是 JSON 对象"))
}

// ─── GET /api/custom-providers ──────────────────────────────

/// 列出全部自定义提供商（按 createdAt 升序，排序在存储层保证）。
pub async fn get_custom_providers(State(state): State<ServerState>) -> Response {
    let providers = crate::server::core::blocking::in_place(|| {
        let pricing = model_pricing::settings();
        let now_ms = logging::now_ms();
        let mut providers = custom_providers::list();
        for provider in &mut providers {
            enrich_provider_with(provider, &pricing, now_ms);
            let id = provider.get("id").and_then(Value::as_str).unwrap_or("");
            provider["keyGroups"] = json!(state.store().custom_key_groups_public(id));
        }
        providers
    });
    ok_json(json!({ "providers": providers }))
}

// ─── POST /api/custom-providers ─────────────────────────────

/// 新建提供商 + 该家第一个账号。
///
/// body：`{name, protocol, baseUrl, apiKey?}`（`apiKey` 落进账号记录，
/// `name` 同时作为账号的默认备注名 —— 界面上分组名与账号名相同是刻意的：
/// 单账号的家里两个名字一致最不容易混淆，用户可以随后在账号上改备注名）。
///
/// ── 两步写入的回滚 ────────────────────────────────────────
/// 提供商先落盘（账号记录的 `provider` 字段要指向它的 id），账号第二步写入
/// 可能失败（库不可用 / baseUrl 覆盖项非法）。此时**必须把刚建的提供商删掉**
/// 再返回错误 —— 否则用户重试时会在列表里看到一个空分组，且它不在这次
/// 请求的响应里，成了「看不见但存在」的幽灵数据。回滚此刻不可能删掉账号
/// （还没建），所以用同一个 `remove` 入口即可（级联删到 0 条）。
pub async fn create_custom_provider(State(state): State<ServerState>, body: Bytes) -> Response {
    let object = match body_object(&body) {
        Ok(object) => object,
        Err(response) => return response,
    };
    let payload = Value::Object(object);
    if let Err(error) =
        crate::server::core::account_store::AccountStore::validate_initial_settings_patch(
            "custom-pending",
            &payload,
        )
    {
        return crate::server::api::accounts::store_error(error);
    }
    let provider = match custom_providers::create(&payload) {
        Ok(provider) => provider,
        Err(message) => return errors::management_error(400, message),
    };
    let provider_id = provider
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let name = provider
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string);
    // 可选的首个账号备注名（如网页一键导入携带令牌名 `accountName`）：缺省仍沿用提供商名称。
    let account_name = payload
        .get("accountName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or(name);
    let store = state.store();
    if let Some(value) = payload.get("keyGroups") {
        let groups = match key_groups::parse_groups(value) {
            Ok(groups) => groups,
            Err(message) => {
                let _ = custom_providers::remove(&provider_id, store);
                return errors::management_error(400, message);
            }
        };
        return match store.save_custom_key_groups(&provider_id, &groups, &payload) {
            Ok(accounts) => ok_json(json!({ "provider": provider, "accounts": accounts, "created": true, "list": store.list_accounts() })),
            Err(error) => {
                if let Err(rollback) = custom_providers::remove(&provider_id, store) {
                    logging::log("[CustomProvider]", &format!("回滚渠道失败: {rollback}"));
                }
                crate::server::api::accounts::store_error(error)
            }
        };
    }
    // 首个账号**不抄提供商的 baseUrl**：账号记录上的 `baseUrl` 是**覆盖项**，
    // 转发时优先于提供商的值（见 `custom_accounts` 的模块头）。这里连同一次
    // 请求里把提供商地址抄一份到账号上，会让「以后改提供商地址」被账号里的旧值
    // 挡住 —— 界面显示新地址、实际请求打旧地址，且账号层那份界面上看不到也
    // 改不掉（issue #455 就是这个形状）。账号不写这个键 = 始终跟随提供商。
    let mut account_payload = payload.as_object().cloned().unwrap_or_default();
    account_payload.remove("baseUrl");
    account_payload.remove("accountName");
    let account_payload = Value::Object(account_payload);
    let upsert = match store.add_custom_account(&provider_id, &account_payload, account_name.as_deref()) {
        Ok(upsert) => upsert,
        Err(error) => {
            // 回滚提供商（此刻名下没有账号，级联删除计数为 0）；回滚本身
            // 失败不再叠加报错 —— 那种情况下日志里会有提供商创建与配置写入
            // 两条记录可查，重复报错只会让前端拿到第二条错误盖住第一条。
            if let Err(rollback) = custom_providers::remove(&provider_id, store) {
                logging::log(
                    "[CustomProvider]",
                    &format!("❌ 回滚新建的提供商 {provider_id} 失败: {rollback}"),
                );
            }
            return crate::server::api::accounts::store_error(error);
        }
    };
    let account_id = upsert
        .account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut account = upsert.account;
    let applied = match store.apply_initial_account_settings(&account_id, &payload, false) {
        Ok(Some(updated)) => {
            account = updated;
            true
        }
        Ok(None) => false,
        Err(error) => {
            if let Err(rollback) = custom_providers::remove(&provider_id, store) {
                logging::log(
                    "[CustomProvider]",
                    &format!("❌ 回滚新建的提供商 {provider_id} 失败: {rollback}"),
                );
            }
            return crate::server::api::accounts::store_error(error);
        }
    };
    if !applied && payload.get("balanceQuery").is_some_and(|v| !v.is_null()) {
        crate::server::core::usage_query::refresh_configuration(store);
    }
    let label = provider
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&provider_id);
    logging::log(
        "[CustomProvider]",
        &format!("✅ 新建自定义提供商「{label}」（{provider_id}），并添加了首个账号"),
    );
    ok_json(json!({
        "provider": enrich_provider(provider),
        "account": account,
        // 刚建的提供商名下不可能已有账号，这里恒为 true；带上它是为了让两条
        // 添加路径的响应形状一致（前端按同一份契约读）
        "created": upsert.created,
        "list": store.list_accounts(),
    }))
}

// ─── POST /api/custom-providers/update ──────────────────────

/// 更新提供商（字段缺省不动；校验在 core 层，改 protocol / baseUrl 同样新规）。
///
/// 响应只带更新后的提供商本身，不带账号 —— 改提供商不影响任何账号记录
/// （账号的 `baseUrl` 是覆盖项，缺省时**转发阶段**才回落到提供商的值，
/// 不需要在保存时同步）。
///
/// **唯一的例外是改 Base URL**：早先版本新建提供商时会把当时的地址抄进首个
/// 账号（历史行为，见 `create_custom_provider` 的说明），于是账号里那份旧值
/// 会一直压过提供商的新值 —— 界面显示 `/v1/responses`、实际请求打
/// `/responses`（issue #455）。这里在地址真的变化时，把名下**等于旧地址**的
/// 账号覆盖项清掉，让它们回到「跟随提供商」。值逐字相等才清：导入来的账号
/// 可能刻意指到另一个地址，那是有意的覆盖项。
pub async fn update_custom_provider(State(state): State<ServerState>, body: Bytes) -> Response {
    let object = match body_object(&body) {
        Ok(object) => object,
        Err(response) => return response,
    };
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return errors::management_error(400, "缺少提供商 id");
    }
    // 旧值只用于日志：报出「到底改了什么」（enabled 之外的字段都经 core 层
    // 校验，能到这一步的都是合法值）
    let before = custom_providers::get(&id);
    let groups = match object.get("keyGroups").map(key_groups::parse_groups).transpose() {
        Ok(groups) => groups,
        Err(message) => return errors::management_error(400, message),
    };
    let payload = Value::Object(object);
    let updated = match custom_providers::update(&id, &payload) {
        Ok(updated) => updated,
        // 不存在（404）与校验失败（400）在这里分流 —— core 层的错误文案
        // 已经是面向用户的一句话，按是否「不存在」区分状态码即可
        Err(message) if before.is_none() => return errors::management_error(404, message),
        Err(message) => return errors::management_error(400, message),
    };
    if let Some(groups) = groups {
        if let Err(error) = state.store().save_custom_key_groups(&id, &groups, &payload) {
            if let Some(previous) = &before {
                if let Err(rollback) = custom_providers::restore_after_failed_key_groups(&id, previous, &updated) {
                    logging::log("[CustomProvider]", &format!("保存分组失败后恢复配置失败: {rollback}"));
                    return errors::management_error(500, format!("{}；{rollback}", error.message));
                }
            }
            return crate::server::api::accounts::store_error(error);
        }
    }
    // 地址改了 → 清掉账号里那份「旧地址」的覆盖项（见函数头的说明）。
    // 清理失败不回滚提供商（地址本身已经存好了），只记一条日志：残留的
    // 旧覆盖项还能从账号设置里「改回跟随提供商」手动清。
    let before_base = before
        .as_ref()
        .and_then(|item| item.get("baseUrl"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    let after_base = updated
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    if !before_base.is_empty() && before_base != after_base {
        match state.store().clear_custom_base_url_overrides(&id, &before_base) {
            Ok(names) if !names.is_empty() => logging::log_with_level(
                "[CustomProvider]",
                &format!(
                    "🔗 已把 {} 个账号的旧地址覆盖项改回「跟随提供商」: {}",
                    names.len(),
                    names.join("、")
                ),
                "info",
            ),
            Ok(_) => {}
            Err(error) => logging::log(
                "[CustomProvider]",
                &format!("⚠️ 清理账号旧地址覆盖项失败（可手动「改回跟随提供商」）: {}", error.message),
            ),
        }
    }
    crate::server::core::usage_query::refresh_configuration(state.store());
    let changes = describe_changes(before.as_ref(), &updated);
    let label = updated
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id);
    logging::log_with_level(
        "[CustomProvider]",
        &format!("✏️  自定义提供商「{label}」已更新（{changes}）"),
        "info",
    );
    ok_json(json!({ "provider": enrich_provider(updated) }))
}

/// 两次快照之间**值确实变了**的字段名（只给日志用，不含值 —— apiKey 不在这里，
/// 这些字段名都可展示）
fn describe_changes(before: Option<&Value>, after: &Value) -> String {
    const FIELDS: &[&str] = &[
        "name",
        "protocol",
        "baseUrl",
        "enabled",
        "imagesEditStyle",
        "balanceScheme",
        "stripAssistantReasoning",
    ];
    let mut changed: Vec<&str> = Vec::new();
    for field in FIELDS {
        let old = before.and_then(|item| item.get(*field));
        let new = after.get(*field);
        if old != new {
            changed.push(field);
        }
    }
    if changed.is_empty() {
        "无变化".to_string()
    } else {
        changed.join("、")
    }
}

// ─── POST /api/custom-providers/remove ──────────────────────

/// 删除渠道及名下账号，保留网关 Key 的渠道限制，避免删除最后一个允许渠道时扩大权限。
/// keysUpdated / keysUnrestricted 保留响应兼容性，始终为零。
pub async fn remove_custom_provider(State(state): State<ServerState>, body: Bytes) -> Response {
    let object = match body_object(&body) {
        Ok(object) => object,
        Err(response) => return response,
    };
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return errors::management_error(400, "缺少提供商 id");
    }
    // 删除前取一次名字给日志（删掉之后就查不到了）；顺带用同一次查询做
    // 404 判定 —— 不去解析 core 层的错误文案（那是个字符串，靠它分流状态码
    // 太脆），「存在与否」在这一步就能确定
    if custom_providers::get(&id).is_none() {
        return errors::management_error(404, format!("自定义提供商不存在: {id}"));
    }
    let label = custom_providers::label_of(&id);
    let store = state.store();
    let accounts_removed = match custom_providers::remove(&id, store) {
        Ok(count) => count,
        Err(message) => return errors::management_error(400, message),
    };
    let note = format!("，连带清除 {accounts_removed} 个账号；保留网关 Key 的渠道限制");
    logging::log(
        "[CustomProvider]",
        &format!(
            "🗑️  自定义提供商「{}」（{id}）已删除{note}",
            label.as_deref().unwrap_or(&id),
        ),
    );
    ok_json(json!({
        "removed": 1,
        "accountsRemoved": accounts_removed,
        "keysUpdated": 0,
        "keysUnrestricted": 0,
        "list": store.list_accounts(),
    }))
}

// ─── POST /api/custom-providers/models ──────────────────────

/// 整表保存该家的模型清单与映射（`custom_providers::set_models` 的 HTTP 形状）。
///
/// body：`{providerId, models, mappings}` —— 两个数组是**整体替换**语义
/// （UI 弹窗「编辑副本 → 保存」的直译，见 core 侧函数的说明）。
/// 响应 `{provider: 更新后的完整记录}`：前端就地重绘该家的清单行，
/// 不必再拉一次全量列表。
pub async fn set_custom_models(State(_state): State<ServerState>, body: Bytes) -> Response {
    let object = match body_object(&body) {
        Ok(object) => object,
        Err(response) => return response,
    };
    let provider_id = object
        .get("providerId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if provider_id.is_empty() {
        return errors::management_error(400, "缺少提供商 id");
    }
    let label = custom_providers::label_of(&provider_id);
    let updated = match custom_providers::set_models(
        &provider_id,
        object.get("models").cloned().unwrap_or(Value::Null),
        object.get("mappings").cloned().unwrap_or(Value::Null),
    ) {
        Ok(updated) => updated,
        Err(error) => return errors::management_error(error.status_code, error.message),
    };
    let model_count = updated
        .get("models")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let mapping_count = updated
        .get("mappings")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    logging::log_with_level(
        "[CustomProvider]",
        &format!(
            "✅ 自定义提供商「{}」已保存模型清单（{model_count} 个模型、{mapping_count} 条映射）",
            label.as_deref().unwrap_or(&provider_id),
        ),
        "info",
    );
    ok_json(json!({ "provider": enrich_provider(updated) }))
}

// ─── POST /api/custom-providers/fetch-models ────────────────

/// 服务端代理拉取上游模型清单（`custom_providers::fetch_upstream_models`）。
///
/// body：`{providerId}`，或 `{providerId?, protocol?, baseUrl?, accountId?|apiKey?}`。
/// 后一种可用草稿 Key 探测，也可指定本渠道已经保存的账号。
/// 模型管理的 `{providerId}` 获取同步取数账号的模型范围，并返回 accountId 与新增数量。
/// 草稿探测只返回候选。渠道模型清单由前端确认后再调 /models 保存。
/// 会**真打上游**（一次 GET），所以挂 protected；失败正文截断并遮蔽当前 Key。
pub async fn fetch_custom_models(State(state): State<ServerState>, body: Bytes) -> Response {
    // Leave margin before clients/intermediaries that abandon management calls
    // at 15 seconds. Credential lookup and proxy preparation share this budget.
    let work = async move {
        let store = state.store().clone();
        let prepared = match tokio::task::spawn_blocking(move || prepare_model_fetch(state, body)).await {
            Ok(Ok(prepared)) => prepared,
            Ok(Err(response)) => return response,
            Err(error) => return errors::management_error(500, format!("模型列表请求准备失败: {error}")),
        };
        match custom_providers::fetch_models_with_headers_budget(
            &prepared.protocol, &prepared.base_url, &prepared.api_key,
            prepared.proxy.as_ref(), &prepared.user_agent, Some(&prepared.headers), prepared.system_proxy_when_unset,
        ).await {
            Ok(mut models) => {
                let mut account_id = None;
                let mut account_models_updated = 0;
                if let (Some((provider_id, _)), Some(credential)) = (&prepared.log_provider, prepared.model_sync) {
                    let current = custom_providers::get(provider_id);
                    let current_url = credential.base_url_override.as_deref().or_else(|| {
                        current.as_ref().and_then(|provider| provider.get("baseUrl")).and_then(Value::as_str)
                    });
                    let current_protocol = current.as_ref().and_then(|provider| provider.get("protocol"))
                        .and_then(Value::as_str).unwrap_or(custom_providers::PROTOCOL_CHAT_COMPLETIONS);
                    if current.is_none() || current_url != Some(prepared.base_url.as_str()) || current_protocol != prepared.protocol {
                        return errors::management_error(409, "渠道地址或协议已修改，请重新获取模型");
                    }
                    account_id = Some(credential.account_id.clone());
                    let provider_id = provider_id.clone();
                    let synchronized = tokio::task::spawn_blocking(move || {
                        store.sync_custom_account_models(&provider_id, &credential, &models)
                            .map(|added| (models, added))
                    }).await;
                    match synchronized {
                        Ok(Ok((fetched, added))) => { models = fetched; account_models_updated = added; }
                        Ok(Err(error)) => return crate::server::api::accounts::store_error(error),
                        Err(error) => return errors::management_error(500, format!("账号模型同步失败: {error}")),
                    }
                }
                if let Some((provider_id, label)) = &prepared.log_provider {
                    let message = format!(
                        "✅ 拉取模型清单「{label}」（{provider_id}）成功，共 {} 个模型；取数账号新增 {account_models_updated} 个模型，渠道清单待确认", models.len(),
                    );
                    let _ = tokio::task::spawn_blocking(move || logging::log("[CustomProvider]", &message)).await;
                }
                ok_json(json!({"models": models, "accountId": account_id, "accountModelsUpdated": account_models_updated}))
            }
            Err(error) if error.code.as_deref() == Some("model_fetch_timeout") => error.into_response(),
            Err(error) => errors::management_error(error.status_code, error.message),
        }
    };
    match tokio::time::timeout(std::time::Duration::from_millis(custom_providers::FETCH_MODELS_TIMEOUT_MS), work).await {
        Ok(response) => response,
        Err(_) => custom_providers::model_fetch_timeout().into_response(),
    }
}

struct PreparedModelFetch {
    headers: serde_json::Map<String, Value>,
    protocol: String,
    base_url: String,
    api_key: String,
    proxy: Option<crate::server::core::proxies::ResolvedProxy>,
    system_proxy_when_unset: bool,
    user_agent: String,
    log_provider: Option<(String, String)>,
    model_sync: Option<crate::server::core::account_store::custom_accounts::CustomCredential>,
}

fn prepare_model_fetch(state: ServerState, body: Bytes) -> Result<PreparedModelFetch, Response> {
    let object = match body_object(&body) {
        Ok(object) => object,
        Err(response) => return Err(response),
    };
    if object.contains_key("baseUrl") || object.contains_key("accountId") || object.contains_key("apiKey") {
        let provider_id = object.get("providerId").and_then(Value::as_str).unwrap_or("");
        let provider = custom_providers::get(provider_id);
        let protocol = object.get("protocol").and_then(Value::as_str)
            .or_else(|| provider.as_ref().and_then(|provider| provider.get("protocol")).and_then(Value::as_str))
            .unwrap_or(custom_providers::PROTOCOL_CHAT_COMPLETIONS);
        let base_url = object.get("baseUrl").and_then(Value::as_str)
            .or_else(|| provider.as_ref().and_then(|provider| provider.get("baseUrl")).and_then(Value::as_str)).unwrap_or("");
        let credential = if let Some(id) = object.get("accountId").and_then(Value::as_str) {
            if provider_id.is_empty() || state.store().custom_account_provider(id).as_deref() != Some(provider_id) {
                return Err(errors::management_error(400, "该 Key 不属于当前渠道"));
            }
            match state.store().custom_credential_by_id(id) {
                Some(value) => Some(value),
                None => return Err(errors::management_error(404, "Key 账号不存在")),
            }
        } else { None };
        let api_key = object.get("apiKey").and_then(Value::as_str)
            .or_else(|| credential.as_ref().map(|credential| credential.api_key.as_str())).unwrap_or("");
        if api_key.chars().count() > 8192 { return Err(errors::management_error(400, "API Key 过长")); }
        let resolved_url = credential.as_ref().and_then(|value| value.base_url_override.as_deref()).unwrap_or(base_url);
        if let Some(message) = credential.as_ref().and_then(|value| value.proxy_error.as_ref()) {
            return Err(errors::management_error(400, message));
        }
        let user_agent = credential.as_ref().map(|value| crate::server::core::user_agent::override_value(provider_id, &value.user_agent)).unwrap_or("");
        return Ok(PreparedModelFetch {
            headers: provider.as_ref().and_then(|value| value.get("headers")).and_then(Value::as_object).cloned().unwrap_or_default(),
            protocol: protocol.to_string(), base_url: resolved_url.to_string(), api_key: api_key.to_string(),
            proxy: credential.as_ref().and_then(|value| value.proxy.clone()), user_agent: user_agent.to_string(),
            system_proxy_when_unset: credential.as_ref().is_none_or(|value| !value.proxy_direct),
            log_provider: None,
            model_sync: None,
        });
    }
    let provider_id = object
        .get("providerId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if provider_id.is_empty() {
        return Err(errors::management_error(400, "缺少提供商 id"));
    }
    let provider = custom_providers::get(&provider_id)
        .ok_or_else(|| errors::management_error(404, format!("自定义提供商不存在: {provider_id}")))?;
    let base_url = provider.get("baseUrl").and_then(Value::as_str).unwrap_or("");
    if base_url.is_empty() { return Err(errors::management_error(502, "该提供商没有配置 baseUrl，无法拉取模型清单")); }
    let credential = state.store().first_custom_credential(&provider_id).ok_or_else(|| errors::management_error(
        502, "请先添加账号：拉取模型清单需要一条启用且可用（填了 apiKey，或声明了无需鉴权）的账号",
    ))?;
    if let Some(message) = &credential.proxy_error { return Err(errors::management_error(502, message)); }
    Ok(PreparedModelFetch {
        headers: provider.get("headers").and_then(Value::as_object).cloned().unwrap_or_default(),
        protocol: provider.get("protocol").and_then(Value::as_str).unwrap_or(custom_providers::PROTOCOL_CHAT_COMPLETIONS).to_string(),
        base_url: credential.base_url_override.as_deref().unwrap_or(base_url).to_string(),
        user_agent: crate::server::core::user_agent::override_value(&provider_id, &credential.user_agent).to_string(),
        system_proxy_when_unset: !credential.proxy_direct,
        api_key: credential.api_key.clone(), proxy: credential.proxy.clone(),
        log_provider: Some((provider_id.clone(), custom_providers::label_of(&provider_id).unwrap_or(provider_id))),
        model_sync: Some(credential),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::core::model_pricing::ProviderPricingRule;

    #[test]
    fn enrich_provider_populates_meta_and_pricing_without_mutating_user_overrides() {
        let mut provider = json!({
            "id": "custom-opencode001",
            "name": "OpenCode Go",
            "presetKey": "opencode-go",
            "baseUrl": "https://opencode.ai/zen/go/v1",
            "models": [
                { "id": "deepseek-v4.1-flash", "enabled": true, "reasoning": "" },
                {
                    "id": "glm-5.3",
                    "enabled": true,
                    "reasoning": "",
                    "capabilities": { "maxInputTokens": 256_000 }
                }
            ],
            "mappings": []
        });
        let mut settings = ModelPricingSettings::default();
        settings.provider_pricing.insert(
            "custom-opencode001".to_string(),
            ProviderPricingRule {
                price_rate: Some(0.5),
                rate_windows: Vec::new(),
            },
        );
        enrich_provider_with(&mut provider, &settings, 0);

        let models = provider["models"].as_array().expect("models");
        let ds = &models[0];
        assert!(ds.get("capabilities").is_none(), "未手动覆盖时不应伪造原始 capabilities 字段");
        assert_eq!(ds["effectiveCapabilities"]["maxInputTokens"], json!(1_000_000));
        assert_eq!(ds["effectiveCapabilities"]["supportsToolCall"], json!(true));
        assert_eq!(ds["capOverrides"], json!([]));
        assert_eq!(ds["capSources"]["maxInputTokens"], json!("modelsdev"));
        assert_eq!(ds["reasoningLevels"], json!(["low", "high", "max"]));
        assert!(ds["modelsDevCanonical"].is_string());
        assert_eq!(ds["pricing"]["priced"], json!(true));
        assert_eq!(ds["pricing"]["source"], json!("official"));
        assert_eq!(ds["pricing"]["priceRate"], json!(0.5));

        let glm = &models[1];
        assert_eq!(glm["capabilities"], json!({ "maxInputTokens": 256_000 }));
        assert_eq!(glm["effectiveCapabilities"]["maxInputTokens"], json!(256_000));
        assert_eq!(glm["effectiveCapabilities"]["maxOutputTokens"], json!(131_072));
        assert_eq!(glm["capOverrides"], json!(["maxInputTokens"]));
        assert_eq!(glm["capSources"]["maxInputTokens"], json!("user"));
        assert_eq!(glm["capSources"]["maxOutputTokens"], json!("modelsdev"));
        assert_eq!(glm["pricing"]["priced"], json!(true));
    }
}
