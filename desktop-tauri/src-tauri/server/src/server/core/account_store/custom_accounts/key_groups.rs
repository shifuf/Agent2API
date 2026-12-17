//! Channel credential groups. Keys remain ordinary encrypted account rows.

use std::collections::{HashMap, HashSet};
use serde_json::{json, Value};
use super::{identity, AccountStore, AccountStoreError, StoredAccount, sql, next_free_priority, token_tail_of};
use crate::server::logging;
use crate::server::core::account_store::read_rows;

#[derive(Clone, Debug)]
pub struct KeyEntry {
    pub api_key: String,
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub models: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct AccountEdit {
    pub account_id: String,
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub models: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct KeyGroup {
    pub id: String,
    pub name: String,
    pub key_entries: Vec<KeyEntry>,
    pub account_ids: Vec<String>,
    pub account_edits: Vec<AccountEdit>,
    pub models: Vec<String>,
    pub enabled: bool,
}

fn optional_name(object: &serde_json::Map<String, Value>, field: &str) -> Result<Option<String>, String> {
    object.get("name").map(|value| {
        let name = value.as_str().ok_or_else(|| format!("{field}.name 必须是字符串"))?.trim();
        if name.chars().count() > super::MAX_NAME_CHARS { return Err(format!("{field}.name 最多 {} 个字符", super::MAX_NAME_CHARS)); }
        Ok(name.to_string())
    }).transpose()
}

fn optional_enabled(object: &serde_json::Map<String, Value>, field: &str) -> Result<Option<bool>, String> {
    object.get("enabled").map(|value| value.as_bool().ok_or_else(|| format!("{field}.enabled 必须是布尔值"))).transpose()
}

fn key_entries(object: &serde_json::Map<String, Value>) -> Result<Vec<KeyEntry>, String> {
    let legacy = strings(object.get("apiKeys"), "apiKeys", super::MAX_API_KEY_LENGTH)?;
    let Some(value) = object.get("keyEntries") else {
        return Ok(legacy.into_iter().map(|api_key| KeyEntry { api_key, name: None, enabled: None, models: None }).collect());
    };
    if !legacy.is_empty() { return Err("apiKeys 与 keyEntries 不能同时提供 Key".into()); }
    let values = value.as_array().ok_or("keyEntries 必须是数组")?;
    if values.len() > 512 { return Err("keyEntries 最多 512 项".into()); }
    let mut result = Vec::new();
    for value in values {
        let entry = value.as_object().ok_or("keyEntries 每项必须是对象")?;
        let api_key = entry.get("apiKey").and_then(Value::as_str).ok_or("keyEntries.apiKey 必须是字符串")?.trim();
        if api_key.chars().count() > super::MAX_API_KEY_LENGTH { return Err("keyEntries.apiKey 过长".into()); }
        let name = optional_name(entry, "keyEntries")?.filter(|name| !name.is_empty());
        let enabled = optional_enabled(entry, "keyEntries")?;
        if api_key.is_empty() { continue; }
        let models = entry.get("models").map(|value| strings(Some(value), "keyEntries.models", 128)).transpose()?;
        result.push(KeyEntry { api_key: api_key.to_string(), name, enabled, models });
    }
    Ok(result)
}

fn account_edits(object: &serde_json::Map<String, Value>, account_ids: &[String]) -> Result<Vec<AccountEdit>, String> {
    let Some(value) = object.get("keys") else { return Ok(Vec::new()) };
    let values = value.as_array().ok_or("keys 必须是数组")?;
    if values.len() > 512 { return Err("keys 最多 512 项".into()); }
    let mut used = HashSet::new();
    let mut result = Vec::new();
    for value in values {
        let entry = value.as_object().ok_or("keys 每项必须是对象")?;
        let id = entry.get("accountId").and_then(Value::as_str).ok_or("keys.accountId 必须是字符串")?.trim();
        if !account_ids.iter().any(|account_id| account_id == id) { return Err("keys 只能修改该分组 accountIds 中保留的账号".into()); }
        if !used.insert(id.to_string()) { return Err("keys 不能重复修改同一账号".into()); }
        let name = optional_name(entry, "keys")?;
        if name.as_ref().is_some_and(|name| name.is_empty()) { return Err("keys.name 备注名不能为空".into()); }
        let models = entry.get("models").map(|value| strings(Some(value), "keys.models", 128)).transpose()?;
        result.push(AccountEdit { account_id: id.to_string(), name, enabled: optional_enabled(entry, "keys")?, models });
    }
    Ok(result)
}

fn strings(value: Option<&Value>, field: &str, max_len: usize) -> Result<Vec<String>, String> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let values = value.as_array().ok_or_else(|| format!("{field} 必须是数组"))?;
    if values.len() > 512 { return Err(format!("{field} 最多 512 项")); }
    let mut result = Vec::new();
    for value in values {
        let text = value.as_str().ok_or_else(|| format!("{field} 每项必须是字符串"))?.trim();
        if text.is_empty() { continue; }
        if text.chars().count() > max_len { return Err(format!("{field} 内容过长")); }
        if !result.iter().any(|item: &String| item == text) { result.push(text.to_string()); }
    }
    Ok(result)
}

pub fn parse_groups(value: &Value) -> Result<Vec<KeyGroup>, String> {
    let groups = value.as_array().ok_or("keyGroups 必须是数组")?;
    if groups.is_empty() || groups.len() > 64 { return Err("渠道需要 1–64 个 Key 分组".into()); }
    let mut result = Vec::new();
    let mut used_ids = HashSet::new();
    let mut used_keys = HashSet::new();
    let mut used_accounts = HashSet::new();
    for (index, value) in groups.iter().enumerate() {
        let object = value.as_object().ok_or("Key 分组必须是对象")?;
        let id = object.get("id").and_then(Value::as_str).filter(|id| !id.trim().is_empty())
            .map(|id| id.trim().to_string()).unwrap_or_else(|| format!("group-{}", index + 1));
        if id.len() > 128 || !used_ids.insert(id.clone()) { return Err("Key 分组 ID 重复或过长".into()); }
        let name = object.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if name.chars().count() > 100 { return Err("Key 分组名称过长".into()); }
        let key_entries = key_entries(object)?;
        let account_ids = strings(object.get("accountIds"), "accountIds", 128)?;
        let account_edits = account_edits(object, &account_ids)?;
        if key_entries.is_empty() && account_ids.is_empty() { return Err("每个 Key 分组至少需要一把 Key".into()); }
        for entry in &key_entries { if !used_keys.insert(entry.api_key.clone()) { return Err("同一把 Key 不能重复或属于多个分组".into()); } }
        for id in &account_ids { if !used_accounts.insert(id.clone()) { return Err("同一账号不能属于多个分组".into()); } }
        if !object.contains_key("models") { return Err("每个 Key 分组必须显式选择 models".into()); }
        let models = strings(object.get("models"), "models", 128)?;
        let enabled = match object.get("enabled") {
            None => true,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("enabled 必须是布尔值".into()),
        };
        result.push(KeyGroup { id, name, key_entries, account_ids, account_edits, models, enabled });
    }
    Ok(result)
}

/// Legacy accounts remain unrestricted. Explicit empty/malformed group metadata
/// never becomes a wildcard, including when every other candidate is exhausted.
pub fn allows_model(account: &Value, upstream_model: &str) -> bool {
    let Some(group) = account.get("keyGroup") else { return true };
    group.get("enabled").and_then(Value::as_bool) == Some(true)
        && group.get("keyModels").or_else(|| group.get("models")).and_then(Value::as_array).is_some_and(|models| {
            models.iter().any(|model| model.as_str().is_some_and(|model| model.eq_ignore_ascii_case(upstream_model.trim())))
        })
}

/// Routing-group candidates already contain a resolved upstream model. Ordinary
/// requests still need the channel alias mapping, exactly as forwarding does.
pub fn allows_request(account: &Value, requested: &str, selected_upstream: Option<&str>) -> bool {
    if account.get("keyGroup").is_none() { return true; }
    let upstream = selected_upstream.map(str::to_string).unwrap_or_else(|| {
        crate::server::core::custom_providers::wire_model_for(
            crate::server::core::routing::provider_of(account), requested).0
    });
    allows_model(account, &upstream)
}

/// Only these nonsecret fields may reach management responses and route snapshots.
pub fn public_metadata(group: &Value) -> Value {
    let models: Vec<&str> = group.get("models").and_then(Value::as_array).into_iter()
        .flatten().filter_map(Value::as_str).collect();
    let mut public = json!({
        "id": group.get("id").and_then(Value::as_str).unwrap_or(""),
        "name": group.get("name").and_then(Value::as_str).unwrap_or(""),
        "enabled": group.get("enabled").and_then(Value::as_bool) == Some(true),
        "models": models,
    });
    if let Some(models) = group.get("keyModels") {
        public["keyModels"] = json!(models.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>());
    }
    public
}

pub fn selected_models(groups: &[KeyGroup]) -> Vec<Value> {
    let mut models: Vec<Value> = Vec::new();
    for group in groups {
        for model in group.models.iter().chain(group.key_entries.iter().filter_map(|entry| entry.models.as_ref()).flatten())
            .chain(group.account_edits.iter().filter_map(|entry| entry.models.as_ref()).flatten()) {
            if !models.iter().any(|item| item.get("id").and_then(Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(model))) {
                models.push(json!({ "id": model, "enabled": true }));
            }
        }
    }
    models
}

fn load_channel_accounts(conn: &rusqlite::Connection, provider: &str) -> rusqlite::Result<Vec<StoredAccount>> {
    read_rows::provider(conn, provider)?.into_iter().map(|row| {
        read_rows::decode(row).map(|(_, record)| record).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text,
                format!("渠道账号读取失败，未修改任何分组：{}", error.describe()).into())
        })
    }).collect()
}

impl AccountStore {
    /// A saved channel's model discovery updates only the credential that made
    /// the request. The channel catalog still requires explicit import.
    pub(crate) fn sync_custom_account_models(
        &self,
        provider: &str,
        expected: &super::CustomCredential,
        fetched: &[String],
    ) -> Result<usize, AccountStoreError> {
        let guard = self.guard();
        let mut record = self.with_conn(&guard, |conn| sql::load_by_id(conn, &expected.account_id))?
            .ok_or_else(|| AccountStoreError::not_found("获取模型的账号已不存在，请重新获取"))?;
        let fields = record.fields();
        let base_url = fields.get("baseUrl").and_then(Value::as_str).filter(|value| !value.is_empty());
        if record.provider() != provider
            || fields.get("apiKey").and_then(Value::as_str).unwrap_or("") != expected.api_key
            || record.no_auth() != expected.no_auth
            || base_url != expected.base_url_override.as_deref()
            || fields.get("keyGroup") != expected.key_group.as_ref()
        {
            return Err(AccountStoreError::new("账号凭证或模型分组已修改，请重新获取模型", 409));
        }
        let Some(group) = fields.get("keyGroup") else { return Ok(0) };
        let mut group = group.as_object().cloned()
            .ok_or_else(|| AccountStoreError::bad_request("账号模型分组格式无效，请先修复分组"))?;
        let mut models = group.get("keyModels").or_else(|| group.get("models"))
            .and_then(Value::as_array).cloned()
            .ok_or_else(|| AccountStoreError::bad_request("账号模型列表格式无效，请先修复分组"))?;
        let mut known: HashSet<String> = models.iter().filter_map(Value::as_str)
            .map(|model| model.trim().to_ascii_lowercase()).collect();
        let mut added = 0;
        for model in fetched {
            let model = model.trim();
            if model.is_empty() || model.chars().count() > 128 || model.chars().any(char::is_control) {
                continue;
            }
            if known.insert(model.to_ascii_lowercase()) {
                models.push(json!(model));
                added += 1;
            }
        }
        if added == 0 { return Ok(0) }
        group.insert("keyModels".into(), Value::Array(models));
        record.set("keyGroup", Value::Object(group));
        record.set_updated_at(logging::now_ms());
        self.with_conn(&guard, |conn| sql::update_in_place(conn, &record))?;
        Ok(added)
    }

    /// Replace the complete channel credential groups atomically. Existing rows
    /// retain their IDs, proxy, cooldowns and individual enabled state.
    pub fn save_custom_key_groups(&self, provider: &str, groups: &[KeyGroup], defaults: &Value) -> Result<Vec<Value>, AccountStoreError> {
        if !provider.starts_with(crate::server::core::custom_providers::ID_PREFIX) {
            return Err(AccountStoreError::bad_request("不是自定义渠道"));
        }
        let guard = self.guard();
        let existing = self.with_conn(&guard, |conn| load_channel_accounts(conn, provider))?;
        let mut used = HashSet::new();
        let mut records = Vec::new();
        let mut priorities = self.with_conn(&guard, sql::priorities_all)?;
        for group in groups {
            let mut members = Vec::new();
            let mut model_edits = HashMap::new();
            for id in &group.account_ids {
                let record = existing.iter().find(|record| record.id() == id)
                    .ok_or_else(|| AccountStoreError::bad_request("分组引用的账号不存在或属于其他渠道"))?;
                let mut record = record.clone();
                if let Some(edit) = group.account_edits.iter().find(|edit| edit.account_id == *id) {
                    if let Some(name) = &edit.name {
                        if record.name() != *name {
                            record.set("name", name.clone().into());
                            record.set("nameCustom", true.into());
                        }
                    }
                    if let Some(enabled) = edit.enabled { record.set("enabled", enabled.into()); }
                    if let Some(models) = &edit.models { model_edits.insert(record.id().to_string(), json!(models)); }
                }
                members.push(record);
            }
            for entry in &group.key_entries {
                let key = &entry.api_key;
                let mut record = if let Some(record) = existing.iter().find(|record| record.fields().get("apiKey").and_then(Value::as_str) == Some(key.as_str())) {
                    record.clone()
                } else {
                    let id = identity::new_id(provider, key).map_err(AccountStoreError::bad_request)?;
                    if self.with_conn(&guard, |conn| sql::load_by_id(conn, &id))?.is_some() {
                        return Err(AccountStoreError::bad_request("账号 ID 已被占用"));
                    }
                    let priority = next_free_priority(&priorities);
                    if priorities.contains(&priority) { return Err(AccountStoreError::bad_request("账号优先级号段已满，无法添加更多 Key")); }
                    priorities.push(priority);
                    let mut fields = serde_json::Map::new();
                    fields.insert("id".into(), id.into());
                    fields.insert("provider".into(), provider.into());
                    let tail = token_tail_of(key);
                    let label = if group.name.is_empty() { &group.id } else { &group.name };
                    let label = super::truncate_chars(label, super::MAX_NAME_CHARS.saturating_sub(tail.chars().count() + 3));
                    fields.insert("name".into(), format!("{label} · {tail}").into());
                    fields.insert("apiKey".into(), key.clone().into());
                    fields.insert("tokenTail".into(), token_tail_of(key).into());
                    fields.insert("priority".into(), priority.into());
                    fields.insert("enabled".into(), true.into());
                    fields.insert("source".into(), "manual".into());
                    fields.insert("addedAt".into(), logging::now_ms().into());
                    if let Some(query) = defaults.get("balanceQuery").and_then(Value::as_object) {
                        let mut normalized = serde_json::Map::new();
                        super::normalize_balance_query_patch(&mut normalized, query).map_err(AccountStoreError::bad_request)?;
                        fields.insert("balanceQuery".into(), Value::Object(normalized));
                    }
                    StoredAccount::from_map(fields)
                };
                if let Some(name) = &entry.name {
                    if record.name() != *name {
                        record.set("name", name.clone().into());
                        record.set("nameCustom", true.into());
                    }
                }
                if let Some(enabled) = entry.enabled { record.set("enabled", enabled.into()); }
                if let Some(models) = &entry.models { model_edits.insert(record.id().to_string(), json!(models)); }
                members.push(record);
            }
            for mut record in members {
                crate::server::core::account_store::default_names::normalize(&mut record);
                if !used.insert(record.id().to_string()) { return Err(AccountStoreError::bad_request("同一把 Key 不能重复或属于多个分组")); }
                let key_models = model_edits.remove(record.id())
                    .or_else(|| record.fields().get("keyGroup").and_then(|value| value.get("keyModels")).cloned());
                let mut metadata = json!({ "id": group.id, "name": group.name, "models": group.models, "enabled": group.enabled });
                if let Some(models) = key_models { metadata["keyModels"] = models; }
                record.set("keyGroup", metadata);
                record.set_updated_at(logging::now_ms());
                records.push(record);
            }
        }
        self.with_conn_mut(&guard, |conn| {
            let tx = conn.transaction()?;
            for record in &existing {
                if !used.contains(record.id()) { sql::delete(&tx, record.id())?; }
            }
            for record in &records {
                if existing.iter().any(|old| old.id() == record.id()) { sql::update_in_place(&tx, record)?; }
                else { sql::put(&tx, record)?; }
            }
            tx.commit()
        })?;
        Ok(records.iter().map(|record| self.public_account(record)).collect())
    }

    pub fn custom_key_groups_public(&self, provider: &str) -> Vec<Value> {
        let legacy_models: Vec<Value> = crate::server::core::custom_providers::models_of(provider).iter()
            .filter_map(|model| model.get("id").cloned()).collect();
        let records = {
            let guard = self.guard();
            self.records_for_provider(&guard, provider)
        };
        let mut groups: Vec<Value> = Vec::new();
        for record in records {
            let value = record.to_value();
            let group = value.get("keyGroup").map(public_metadata).unwrap_or_else(|| json!({
                "id": format!("legacy-{}", record.id()), "name": record.name(), "enabled": record.enabled(), "models": legacy_models,
            }));
            let id = group.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()).unwrap_or(record.id());
            let index = groups.iter().position(|item| item.get("id").and_then(Value::as_str) == Some(id))
                .unwrap_or_else(|| {
                    groups.push(json!({"id":id,"name":group.get("name"),"enabled":group.get("enabled"),"models":group.get("models"),"accountIds":[],"keys":[]}));
                    groups.len() - 1
                });
            if let Some(ids) = groups[index].get_mut("accountIds").and_then(Value::as_array_mut) { ids.push(record.id().into()); }
            if let Some(keys) = groups[index].get_mut("keys").and_then(Value::as_array_mut) {
                let mut key = json!({"accountId":record.id(),"tail":value.get("tokenTail"),"name":record.name(),"enabled":record.enabled()});
                if let Some(models) = group.get("keyModels") { key["models"] = models.clone(); }
                keys.push(key);
            }
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn groups_require_explicit_models_and_unique_credentials() {
        assert!(parse_groups(&json!([{ "name":"A", "apiKeys":["a"], "models":[] }])).is_ok());
        assert!(parse_groups(&json!([{ "apiKeys":["a"], "models":["m"] }, {"apiKeys":["a"],"models":["n"]}])).is_err());
        assert!(parse_groups(&json!([{ "apiKeys":["a"], "models":"m" }])).is_err());
        assert!(parse_groups(&json!([{ "apiKeys":["a"] }])).is_err());
    }

    #[test]
    fn keys_in_one_group_keep_independent_models_after_save_and_reload() {
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("key-specific-models");
        let store = AccountStore::with_db(Some(db));
        let groups = parse_groups(&json!([{"id":"shared","models":["gpt","claude"],"keyEntries":[
            {"apiKey":"claude-test-key","name":"Claude","models":["claude"]},
            {"apiKey":"gpt-test-key","name":"GPT","models":["gpt"]}
        ]}])).unwrap();
        store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        let saved = records(&store);
        assert!(!allows_model(&saved[0], "gpt"));
        assert!(allows_model(&saved[0], "CLAUDE"));
        assert!(allows_model(&saved[1], "gpt"));
        assert!(!allows_model(&saved[1], "claude"));
        let public = store.custom_key_groups_public("custom-a");
        assert_eq!(public[0]["keys"][0]["models"], json!(["claude"]));
        let groups = parse_groups(&json!(public)).unwrap();
        store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        assert!(!allows_model(&records(&store)[0], "gpt"));
        let mut edit = json!(public);
        edit[0]["keys"][0]["models"] = json!([]);
        let groups = parse_groups(&edit).unwrap();
        store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        assert!(!allows_model(&records(&store)[0], "claude"));
        assert!(allows_model(&records(&store)[1], "gpt"));
    }

    #[test]
    fn explicit_empty_or_disabled_group_does_not_allow_any_model() {
        assert!(allows_model(&json!({}), "m"));
        assert!(!allows_model(&json!({"keyGroup":{"enabled":true,"models":[]}}), "m"));
        assert!(!allows_model(&json!({"keyGroup":{"enabled":false,"models":["m"]}}), "m"));
        assert!(allows_model(&json!({"keyGroup":{"enabled":true,"models":["m"]}}), "M"));
        assert!(!allows_model(&json!({"keyGroup":{"enabled":true,"models":["n"]}}), "m"));
    }

    #[test]
    fn retained_account_cannot_appear_in_two_groups() {
        assert!(parse_groups(&json!([
            {"id":"a","accountIds":["account"],"models":["m"]},
            {"id":"b","accountIds":["account"],"models":["n"]}
        ])).is_err());
    }

    #[test]
    fn disjoint_key_groups_only_allow_their_selected_upstream_models() {
        let accounts = [
            json!({"id":"a","keyGroup":{"enabled":true,"models":["gpt-upstream"]}}),
            json!({"id":"b","keyGroup":{"enabled":true,"models":["claude-upstream"]}}),
            json!({"id":"c","keyGroup":{"enabled":false,"models":["gpt-upstream"]}}),
        ];
        let allowed: Vec<_> = accounts.iter().filter(|account| allows_model(account, "gpt-upstream"))
            .map(|account| account["id"].as_str().unwrap()).collect();
        assert_eq!(allowed, vec!["a"]);
        assert!(accounts.iter().all(|account| !allows_model(account, "unselected")));
    }

    #[test]
    fn routing_group_selection_checks_upstream_model_instead_of_public_alias() {
        let account = json!({"provider":"custom-test","keyGroup":{"enabled":true,"models":["upstream"]}});
        assert!(allows_request(&account, "public-alias", Some("upstream")));
        assert!(!allows_request(&account, "upstream", Some("other-upstream")));
    }

    #[test]
    fn channel_reads_reject_corrupt_rows_before_replacement() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE accounts (provider TEXT, data TEXT)").unwrap();
        conn.execute("INSERT INTO accounts VALUES (?1, ?2)", rusqlite::params!["custom-a", r#"{"id":"old","provider":"custom-a"}"#]).unwrap();
        conn.execute("INSERT INTO accounts VALUES (?1, ?2)", rusqlite::params!["custom-a", "broken json"]).unwrap();
        assert!(load_channel_accounts(&conn, "custom-a").is_err());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM accounts", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
        assert!(load_channel_accounts(&conn, "custom-other").unwrap().is_empty());
    }

    #[test]
    fn public_group_metadata_does_not_expose_credentials_or_unknown_fields() {
        let public = public_metadata(&json!({"id":"g","name":"Test","enabled":true,"models":["m"],
            "apiKeys":["secret"],"apiKey":"secret","unknown":"private"}));
        assert_eq!(public, json!({"id":"g","name":"Test","enabled":true,"models":["m"]}));
        assert_eq!(public_metadata(&Value::Null)["models"], json!([]));
        assert_eq!(public_metadata(&Value::Null)["enabled"], false);
    }

    #[test]
    fn invalid_retained_account_aborts_before_removing_existing_accounts() {
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("key-groups-invalid-reference");
        let original = json!({"id":"old","provider":"custom-a","apiKey":"secret","enabled":true});
        db.with(|conn| conn.execute("INSERT INTO accounts (id,provider,priority,enabled,added_at,data) VALUES ('old','custom-a',1,1,0,?1)", [original.to_string()])).unwrap().unwrap();
        let store = AccountStore::with_db(Some(db.clone()));
        let groups = parse_groups(&json!([{ "id":"g", "accountIds":["missing"], "models":["m"] }])).unwrap();
        let error = store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap_err();
        assert_eq!(error.status_code, 400);
        let guard = store.guard();
        let records = store.with_conn(&guard, |conn| load_channel_accounts(conn, "custom-a")).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].to_value(), original);
    }

    fn records(store: &AccountStore) -> Vec<Value> {
        let guard = store.guard();
        store.with_conn(&guard, |conn| load_channel_accounts(conn, "custom-a")).unwrap()
            .into_iter().map(|record| record.to_value()).collect()
    }

    #[test]
    fn new_key_entries_persist_names_and_disabled_sql_projection() {
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("key-entry-metadata");
        let store = AccountStore::with_db(Some(db.clone()));
        let groups = parse_groups(&json!([{"id":"g", "name":"Group", "models":["m"], "keyEntries":[
            {"apiKey":"  credential-a-123456789  ","name":"  First account  ","enabled":false},
            {"apiKey":"credential-b-987654321","name":"Second account"},
            {"apiKey":"   ","name":"Empty draft","enabled":false}
        ]}])).expect("named key entries must be accepted");
        let public = store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        let saved = records(&store);
        assert_eq!(saved.len(), 2, "Blank rows must not create credentialless accounts");
        assert_eq!(saved[0]["apiKey"], "credential-a-123456789");
        assert_eq!(saved[0]["name"], "First account");
        assert_eq!(saved[0]["nameCustom"], true);
        assert_eq!(saved[0]["enabled"], false);
        assert_eq!(saved[1]["name"], "Second account");
        assert_eq!(saved[1]["enabled"], true);
        let disabled: i64 = db.with(|conn| conn.query_row("SELECT enabled FROM accounts WHERE id=?1", [saved[0]["id"].as_str().unwrap()], |row| row.get(0))).unwrap().unwrap();
        assert_eq!(disabled, 0, "SQL enabled projection must agree with the stored account");
        let groups = store.custom_key_groups_public("custom-a");
        assert_eq!(groups[0]["keys"][0]["enabled"], false);
        assert_eq!(groups[0]["keys"][1]["enabled"], true);
        for value in [json!(public), json!(groups)] {
            let serialized = value.to_string();
            assert!(!serialized.contains("credential-a-123456789"));
            assert!(!serialized.contains("apiKey"));
        }
    }

    #[test]
    fn legacy_append_preserves_existing_account_name_enabled_and_other_fields() {
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("key-entry-legacy-append");
        let old = json!({"id":"old","provider":"custom-a","apiKey":"credential-old","name":"Original",
            "enabled":false,"priority":1,"proxy":{"source":"direct"},"unknown":"keep",
            "keyGroup":{"id":"g","name":"Group","models":["m"],"enabled":true}});
        db.with(|conn| sql::put(conn, &StoredAccount::from_value(old.clone()).unwrap())).unwrap().unwrap();
        let store = AccountStore::with_db(Some(db));
        let groups = parse_groups(&json!([{"id":"g","name":"Group","models":["m"],
            "accountIds":["old"],"apiKeys":["credential-new"]}])).unwrap();
        store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        let saved = records(&store);
        let original = saved.iter().find(|account| account["id"] == "old").unwrap();
        for field in ["id","apiKey","name","enabled","priority","proxy","unknown","keyGroup"] {
            assert_eq!(original[field], old[field], "Append must preserve {field}");
        }
        assert_eq!(saved.len(), 2);
    }

    #[test]
    fn retained_keys_apply_only_explicit_name_and_enabled_edits() {
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("key-entry-existing-edits");
        let old = json!({"id":"old","provider":"custom-a","apiKey":"credential-old","name":"Original","enabled":false,"priority":1,"unknown":"keep"});
        db.with(|conn| sql::put(conn, &StoredAccount::from_value(old).unwrap())).unwrap().unwrap();
        let store = AccountStore::with_db(Some(db));
        let groups = parse_groups(&json!([{"id":"g","models":["m"],"accountIds":["old"],
            "keys":[{"accountId":"old","name":"  Renamed  "}]}])).unwrap();
        store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        assert_eq!(records(&store)[0]["name"], "Renamed");
        assert_eq!(records(&store)[0]["nameCustom"], true);
        assert_eq!(records(&store)[0]["enabled"], false);
        let groups = parse_groups(&json!([{"id":"g","models":["m"],"accountIds":["old"],
            "keys":[{"accountId":"old","enabled":true}]}])).unwrap();
        store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        assert_eq!(records(&store)[0]["name"], "Renamed");
        assert_eq!(records(&store)[0]["enabled"], true);
        assert_eq!(records(&store)[0]["unknown"], "keep");
    }

    #[test]
    fn key_entries_reject_conflicting_or_duplicate_credentials() {
        assert!(parse_groups(&json!([{"models":["m"],"apiKeys":["a"],"keyEntries":[{"apiKey":"b","name":"Wrong key"}]}])).is_err(), "Conflicting key representations must not silently drop metadata");
        assert!(parse_groups(&json!([{"models":["m"],"accountIds":["old"],"keyEntries":[{"apiKey":"a","name":"First"},{"apiKey":" a ","name":"Second"}]}])).is_err(), "Duplicate credential rows must not arbitrarily select a name");
        assert!(parse_groups(&json!([
            {"id":"a","models":["m"],"accountIds":["old"],"keyEntries":[{"apiKey":"a"}]},
            {"id":"b","models":["m"],"accountIds":["other"],"keyEntries":[{"apiKey":"a"}]}
        ])).is_err(), "A key cannot belong to multiple groups");
    }

    #[test]
    fn key_metadata_validates_types_lengths_and_retained_references() {
        for entries in [json!({}), json!([{"apiKey":123}]), json!([{"apiKey":"a","name":true}]),
            json!([{"apiKey":"a","name":"字".repeat(101)}]), json!([{"apiKey":"a","enabled":"false"}]),
            json!([{"apiKey":"a".repeat(super::super::MAX_API_KEY_LENGTH + 1)}])] {
            assert!(parse_groups(&json!([{"accountIds":["old"],"models":[],"keyEntries":entries}])).is_err(), "Invalid new key metadata must be rejected");
        }
        for keys in [json!({}), json!([{"accountId":"missing","name":"Rename"}]),
            json!([{"accountId":"old","name":true}]), json!([{"accountId":"old","name":"字".repeat(101)}]),
            json!([{"accountId":"old","name":"  "}]), json!([{"accountId":"old","enabled":null}]), json!([{"accountId":"old"},{"accountId":"old"}])] {
            assert!(parse_groups(&json!([{"accountIds":["old"],"models":[],"keys":keys}])).is_err(), "Invalid retained metadata must not be ignored");
        }
    }

    #[test]
    fn blank_entry_name_defaults_within_account_name_limit() {
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("key-entry-default-name");
        let store = AccountStore::with_db(Some(db));
        let groups = parse_groups(&json!([{"id":"g","name":"字".repeat(100),"models":[],
            "keyEntries":[{"apiKey":"credential-default-123456789","name":"  "}]}])).unwrap();
        store.save_custom_key_groups("custom-a", &groups, &json!({})).unwrap();
        let saved = records(&store);
        let name = saved[0]["name"].as_str().unwrap();
        assert!(!name.is_empty(), "Blank new names use a readable generated default");
        assert!(name.chars().count() <= 100, "Generated names obey the same limit as explicit names");
        assert!(name.ends_with("6789"), "Default names retain a credential summary");
        assert!(saved[0].get("nameCustom").is_none());
    }

    #[test]
    fn sqlite_failure_rolls_back_removals_and_metadata_changes() {
        let (db, _temp) = crate::server::db::test_temp::TempDb::open("key-entry-transaction-rollback");
        let old = json!({"id":"old","provider":"custom-a","apiKey":"credential-old","name":"Original","enabled":true,"priority":1});
        let removed = json!({"id":"removed","provider":"custom-a","apiKey":"credential-removed","name":"Keep on failure","enabled":true,"priority":2});
        db.with(|conn| {
            sql::put(conn, &StoredAccount::from_value(old.clone()).unwrap())?;
            sql::put(conn, &StoredAccount::from_value(removed.clone()).unwrap())?;
            conn.execute_batch("CREATE TRIGGER reject_new_key BEFORE INSERT ON accounts WHEN NEW.id NOT IN ('old','removed') BEGIN SELECT RAISE(ABORT,'test write failure'); END;")
        }).unwrap().unwrap();
        let store = AccountStore::with_db(Some(db));
        let groups = parse_groups(&json!([{"id":"g","models":["m"],"accountIds":["old"],
            "keys":[{"accountId":"old","name":"Must roll back","enabled":false}],
            "keyEntries":[{"apiKey":"credential-new","name":"New"}]}])).unwrap();
        assert!(store.save_custom_key_groups("custom-a", &groups, &json!({})).is_err());
        assert_eq!(records(&store), vec![old, removed], "A failing later insert must roll back earlier deletion and updates");
    }
}
