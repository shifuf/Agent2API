use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::server::{config, errors::GatewayError};

pub const ID: &str = "xingchi-session-handoff";
pub const KEY: &str = "xingchiSessionRecoveryPlugin";
pub const TARGET: &str = "https://api.xingchiapi.com/v1/responses";

/// Match the actual Responses sender, including account overrides and suffixes.
pub(crate) fn responses_endpoint(base: &str, suffix: &str) -> String {
    format!("{}/responses{}", base.trim_end_matches('/'), suffix)
}

pub(crate) fn accepts_endpoint(endpoint: &str) -> bool {
    let Ok(parsed) = url::Url::parse(endpoint) else { return false; };
    parsed.scheme() == "https" && parsed.host_str() == Some("api.xingchiapi.com")
        && parsed.port_or_known_default() == Some(443) && parsed.username().is_empty()
        && parsed.password().is_none() && parsed.path() == "/v1/responses"
        && parsed.query().is_none() && parsed.fragment().is_none()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    #[serde(default)] pub enabled: bool,
    #[serde(default)] pub account_ids: Vec<String>,
    #[serde(default = "default_header")] pub header_name: String,
    #[serde(default = "one")] pub max_attempts: u8,
}

fn default_header() -> String { "session_id".into() }
fn one() -> u8 { 1 }
impl Default for Settings {
    fn default() -> Self { Self { enabled: false, account_ids: Vec::new(), header_name: default_header(), max_attempts: 1 } }
}

impl Settings {
    fn for_account(&self, account_id: &str) -> Option<Value> {
        (self.enabled && self.account_ids.iter().any(|id|id==account_id)).then(||
            json!({"enabled":true,"headerName":self.header_name,"maxAttempts":self.max_attempts}))
    }
}

pub fn revision(raw: &Value) -> String { format!("{:x}", Sha256::digest(raw.to_string().as_bytes())) }
pub fn raw() -> Value { config::request_plugin_raw() }
pub fn current() -> Settings { serde_json::from_value(raw()).unwrap_or_default() }

pub fn descriptor() -> Value {
    json!({"id":ID,"name":"星驰会话续接","description":"仅对已选择账号的星驰 Responses 请求处理会话轮次上限；保留已有请求上下文。",
        "runtime":"host","builtin":true,"enabled":current().enabled,"target":TARGET})
}

pub(crate) fn settings_for(account_id: &str) -> Option<Value> {
    current().for_account(account_id)
}

pub fn validate(settings: &Settings, allowed: &[String]) -> Result<(), GatewayError> {
    if settings.max_attempts != 1 || !["session_id", "session-id", "x-conversation-id"].contains(&settings.header_name.as_str()) {
        return Err(GatewayError::bad_request("会话续接仅允许一次恢复及受支持的会话头"));
    }
    if settings.account_ids.len() > 512 || settings.account_ids.iter().any(|id| !allowed.contains(id)) {
        return Err(GatewayError::bad_request("只能选择已添加的星驰 Responses 账号"));
    }
    if settings.enabled && settings.account_ids.is_empty() {
        return Err(GatewayError::bad_request("请先选择需要启用续接的账号"));
    }
    Ok(())
}

pub fn save(mut settings: Settings, expected: &str) -> Result<(), GatewayError> {
    settings.account_ids.sort();settings.account_ids.dedup();
    let value = serde_json::to_value(settings).map_err(|_| GatewayError::new("会话续接配置序列化失败"))?;
    config::try_update_raw_field(KEY, |stored| {
        if revision(stored) != expected { return Err(GatewayError::with_status(409,"插件配置已变化，请重新读取后保存")); }
        *stored=value; Ok(())
    }, || GatewayError::new("插件配置未能保存，原配置已保留"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_contract_keeps_suffix_and_does_not_accept_a_prebuilt_path() {
        assert_eq!(responses_endpoint("https://api.xingchiapi.com/v1/", ""), TARGET);
        assert_ne!(responses_endpoint("https://api.xingchiapi.com/v1", "?beta=true"), TARGET);
        assert_ne!(responses_endpoint(TARGET, ""), TARGET);
        assert_ne!(responses_endpoint("https://example.invalid/v1", ""), TARGET);
    }

    #[test]
    fn recovery_is_opt_in_and_only_selected_accounts_receive_the_contract() {
        let mut settings=Settings::default();settings.account_ids=vec!["selected".into()];
        assert!(settings.for_account("selected").is_none());
        settings.enabled=true;
        assert_eq!(settings.for_account("selected").unwrap()["maxAttempts"],1);
        assert!(settings.for_account("another").is_none());
    }

    #[test]
    fn config_cannot_select_other_channels_or_rewrite_credentials() {
        let mut settings=Settings {enabled:true,account_ids:vec!["selected".into()],..Default::default()};
        assert!(validate(&settings,&["selected".into()]).is_ok());
        assert!(validate(&settings,&["other".into()]).is_err());
        settings.header_name="authorization".into();
        assert!(validate(&settings,&["selected".into()]).is_err());
        settings.header_name="session_id".into();settings.max_attempts=2;
        assert!(validate(&settings,&["selected".into()]).is_err());
    }
}
