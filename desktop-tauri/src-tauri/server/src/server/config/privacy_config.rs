use std::sync::Arc;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::server::core::privacy::{CompiledPrivacySettings, PrivacySettings};

use super::{try_update_raw_field, RuntimeConfig};

pub const KEY_PRIVACY_REDACTION: &str = "privacyRedaction";

pub(crate) fn compile_raw(raw: &Map<String, Value>) -> Result<CompiledPrivacySettings, String> {
    let Some(value) = raw.get(KEY_PRIVACY_REDACTION).filter(|value| !value.is_null()) else {
        return CompiledPrivacySettings::compile(PrivacySettings::default());
    };
    let settings = if let Some(envelope) = value.get("rulesEnc") {
        let envelope = envelope.as_str().ok_or("隐私规则密文格式无效")?;
        let bytes = zeroize::Zeroizing::new(crate::server::core::crypto::open(
            envelope, crate::server::core::crypto::SecretScope::Accounts,
        )?);
        let mut settings: PrivacySettings = serde_json::from_slice(&bytes)
            .map_err(|_| "隐私规则密文内容无效".to_owned())?;
        settings.enabled = value.get("enabled").and_then(Value::as_bool).unwrap_or(settings.enabled);
        if value.get("version").and_then(Value::as_u64) == Some(1) {
            settings.personal = true;
        }
        settings
    } else {
        serde_json::from_value(value.clone()).map_err(|_| "隐私规则格式无效".to_owned())?
    };
    CompiledPrivacySettings::compile(settings)
}

#[derive(Clone, Debug)]
pub(crate) struct PrivacyConfigSnapshot {
    pub compiled: Arc<CompiledPrivacySettings>,
    pub revision: String,
}

impl Default for PrivacyConfigSnapshot {
    fn default() -> Self {
        Self {
            compiled: Arc::new(CompiledPrivacySettings::default()),
            revision: revision(&Value::Null),
        }
    }
}

#[derive(Debug)]
pub enum PrivacySaveError {
    Invalid(String),
    Conflict,
    Storage,
}

pub fn revision(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}

pub(super) fn from_raw(raw: &Map<String, Value>) -> PrivacyConfigSnapshot {
    let stored = raw.get(KEY_PRIVACY_REDACTION).unwrap_or(&Value::Null);
    PrivacyConfigSnapshot {
        compiled: Arc::new(compile_raw(raw).unwrap_or_default()),
        revision: revision(stored),
    }
}

impl RuntimeConfig {
    pub fn privacy_settings(&self) -> Arc<CompiledPrivacySettings> {
        self.privacy.compiled.clone()
    }

    pub fn privacy_revision(&self) -> &str {
        &self.privacy.revision
    }
}

pub fn save_privacy_settings(
    settings: PrivacySettings,
    expected_revision: Option<&str>,
) -> Result<(Arc<CompiledPrivacySettings>, String), PrivacySaveError> {
    let compiled =
        Arc::new(CompiledPrivacySettings::compile(settings).map_err(PrivacySaveError::Invalid)?);
    let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&compiled.settings)
        .map_err(|error| PrivacySaveError::Invalid(format!("隐私脱敏配置序列化失败：{error}")))?);
    let serialized = serde_json::json!({
        "version": 2, "enabled": compiled.settings.enabled,
        "rulesEnc": crate::server::core::crypto::seal(&bytes, crate::server::core::crypto::SecretScope::Accounts)
            .map_err(PrivacySaveError::Invalid)?,
    });
    let next_revision = revision(&serialized);
    let expected = expected_revision.map(str::to_owned);
    try_update_raw_field(
        KEY_PRIVACY_REDACTION,
        move |stored| {
            if let Some(ref exp) = expected {
                if revision(stored) != *exp {
                    return Err(PrivacySaveError::Conflict);
                }
            }
            *stored = serialized;
            Ok(())
        },
        || PrivacySaveError::Storage,
    )?;
    Ok((compiled, next_revision))
}

pub fn set_privacy_settings(settings: PrivacySettings) -> Result<(bool, Arc<CompiledPrivacySettings>), String> {
    save_privacy_settings(settings, None).map(|(compiled, _)| (true, compiled)).map_err(|error| match error {
        PrivacySaveError::Invalid(message) => message,
        PrivacySaveError::Conflict => "隐私设置已更改，请刷新后重试".into(),
        PrivacySaveError::Storage => "隐私设置保存失败".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::core::crypto::{self, SecretScope};
    use serde_json::json;

    #[test]
    fn legacy_encrypted_words_keep_personal_detectors() {
        crate::test_support::isolated(concat!(module_path!(), "::legacy_encrypted_words_keep_personal_detectors"), || {
            let envelope = crypto::seal(br#"{"words":["private-fixture"]}"#, SecretScope::Accounts).unwrap();
            let raw = Map::from_iter([(KEY_PRIVACY_REDACTION.into(), json!({"version":1,"enabled":true,"rulesEnc":envelope}))]);
            let compiled = compile_raw(&raw).unwrap();
            assert!(compiled.settings.enabled);
            assert!(compiled.settings.personal);
            assert_eq!(compiled.settings.words, ["private-fixture"]);
            let preview = crate::server::core::privacy::preview_text("private-fixture", &compiled);
            assert_ne!(preview["maskedText"], "private-fixture");
            assert_eq!(preview["restoredText"], "private-fixture");
            assert!(!preview["matches"].as_array().unwrap().is_empty());
        });
    }

    #[test]
    fn encrypted_upstream_settings_preserve_reversible_and_provider_rules() {
        crate::test_support::isolated(concat!(module_path!(), "::encrypted_upstream_settings_preserve_reversible_and_provider_rules"), || {
            let plain = json!({"enabled":true,"reversible":false,"personal":false,"words":["fixture"],"providerMode":"include","providers":["custom:test"]});
            let envelope = crypto::seal(&serde_json::to_vec(&plain).unwrap(), SecretScope::Accounts).unwrap();
            let raw = Map::from_iter([(KEY_PRIVACY_REDACTION.into(), json!({"version":2,"enabled":true,"rulesEnc":envelope}))]);
            let compiled = compile_raw(&raw).unwrap();
            assert!(!compiled.settings.reversible);
            assert!(!compiled.settings.personal);
            assert_eq!(compiled.settings.providers, ["custom:test"]);
        });
    }

    #[test]
    fn unreadable_encrypted_rules_never_compile_as_disabled() {
        for envelope in [json!("enc1:invalid"), json!(null), json!(false), json!({})] {
            let raw = Map::from_iter([(KEY_PRIVACY_REDACTION.into(), json!({"enabled":true,"rulesEnc":envelope}))]);
            assert!(compile_raw(&raw).is_err());
        }
    }
}
