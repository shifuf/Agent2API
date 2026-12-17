use pinyin::ToPinyin;
use serde_json::Value;

use super::state::StoredAccount;
use super::store_util::token_tail_of;
use crate::server::core::custom_providers;

fn format_name(label: &str, tail: &str) -> String {
    let label = label.trim();
    let label = label.strip_suffix("公益站").or_else(|| label.strip_suffix("公益")).unwrap_or(label);
    let label = label.trim().trim_end_matches(['-', '·', '|']).trim();
    let has_chinese = label.chars().any(|character| character.to_pinyin().is_some());
    let mut name = String::new();
    for character in label.chars().filter(|character| !character.is_whitespace()) {
        if let Some(reading) = character.to_pinyin() {
            if let Some(initial) = reading.plain().chars().next() {
                name.push(initial.to_ascii_uppercase());
            }
        } else {
            name.push(character);
        }
    }
    if !has_chinese {
        name = label.to_string();
    }
    if name.is_empty() {
        name = "账号".to_string();
    }
    if !tail.is_empty() {
        name.push_str(" · ");
        name.push_str(tail);
    }
    name
}

pub(super) fn of(record: &StoredAccount) -> Option<String> {
    let provider = record.provider();
    if !provider.starts_with("custom-") {
        return None;
    }
    let label = custom_providers::label_of(&provider)?;
    let original = record.get("name").and_then(Value::as_str).unwrap_or("");
    if record.get("nameCustom").and_then(Value::as_bool) == Some(true) && original.trim() != label.trim() {
        return None;
    }
    let tail = token_tail_of(record.get("apiKey").and_then(Value::as_str).unwrap_or(""));
    Some(format_name(&label, &tail))
}

pub(super) fn normalize(record: &mut StoredAccount) -> bool {
    let Some(name) = of(record) else {
        return false;
    };
    if record.get("name").and_then(Value::as_str) == Some(name.as_str())
        && record.get("nameCustom").and_then(Value::as_bool) != Some(true)
    {
        return false;
    }
    record.set("name", name.into());
    record.remove("nameCustom");
    true
}

#[cfg(test)]
mod tests {
    use super::format_name;

    #[test]
    fn default_names_use_provider_initials_and_preserve_key_tails() {
        assert_eq!(format_name("贾克斯公益站", "bc99"), "JKS · bc99");
        assert_eq!(format_name("贾维斯公益站", "bc99"), "JWS · bc99");
        assert_eq!(format_name("OmniAi公益站", "0419"), "OmniAi · 0419");
        assert_eq!(format_name("openminds公益站", "97b5"), "openminds · 97b5");
        assert_eq!(format_name("Open Minds 公益站", "97b5"), "Open Minds · 97b5");
        assert_eq!(format_name("星驰API", "fdef"), "XCAPI · fdef");
        assert_eq!(format_name(" Apikeycasa公益 ", "3562"), "Apikeycasa · 3562");
        assert_eq!(format_name("贾克斯公益站", ""), "JKS");
    }
}
