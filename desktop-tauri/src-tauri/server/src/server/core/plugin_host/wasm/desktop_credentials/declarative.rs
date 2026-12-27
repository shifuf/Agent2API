//! 只校验桌面插件声明。服务器不解析本机目录、连接数据库或读取系统凭据。
use std::collections::HashSet;
use serde::Deserialize;

pub const CAPABILITY: &str = "desktop.credentials.declarative.v1";

const MAX_SOURCES: usize = 8;
const MAX_FIELDS: usize = 32;
const MAX_SQL_KEYS: usize = 32;
const BLOCKED_FIRST_SEGMENTS: &[&str] = &[
    "microsoft",
    "windows",
    "programs",
    "temp",
    ".ssh",
    ".aws",
    ".azure",
    ".gnupg",
    ".kube",
    ".docker",
    ".npmrc",
    ".netrc",
    ".git-credentials",
    ".agent2api",
    "google",
    "mozilla",
    "brave",
    "edge",
    "chromium",
    "apple",
    "keychains",
];

const BLOCKED_KEYRING_PREFIXES: &[&str] = &[
    "windowslive",
    "microsoftaccount",
    "legacygeneric:target=git:",
    "git:",
    "agent2api",
    "gh:",
    "github:",
    "aws:",
    "azure:",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub version: u32,
    pub sources: Vec<Source>,
    #[serde(default, rename = "remote_snapshot")]
    _remote_snapshot: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    #[serde(default)]
    pub platforms: Vec<String>,
    pub storage: ReadStorage,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Root {
    Home,
    AppData,
    LocalAppData,
    XdgDataHome,
    XdgConfigHome,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    #[serde(rename = "root")]
    _root: Root,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileGlob {
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReadStorage {
    JsonFile {
        location: Location,
        #[serde(default)]
        file_glob: Option<FileGlob>,
        fields: Vec<String>,
    },
    Sqlite {
        location: Location,
        table: String,
        key_column: String,
        value_column: String,
        keys: Vec<String>,
    },
    Keyring {
        target: String,
        #[serde(default)]
        username: Option<String>,
    },
}

fn valid_source_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !matches!(id, "__proto__" | "prototype" | "constructor")
}

fn valid_sql_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn valid_field_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 256 || path.chars().any(char::is_control) {
        return false;
    }
    path.split('.').all(|segment| {
        !segment.is_empty()
            && segment.len() <= 128
            && segment.trim() == segment
            && !matches!(segment, "__proto__" | "prototype" | "constructor")
    })
}

fn valid_glob_part(part: &str) -> bool {
    part.len() <= 64
        && !part.contains(['/', '\\', '\0', '*', '?'])
        && !part.contains("..")
        && !part.chars().any(char::is_control)
}

fn valid_relative_location(location: &Location) -> Result<(), String> {
    let path = &location.path;
    if path.is_empty()
        || path.len() > 1024
        || path.contains(['\\', ':', '\0', '<', '>', '"', '|', '?', '*'])
        || path.chars().any(char::is_control)
    {
        return Err("本机凭据声明路径包含非法字符或过长".into());
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 2 {
        return Err("本机凭据声明路径至少需要两级相对目录".into());
    }
    for part in &parts {
        let base = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if part.is_empty()
            || *part == "."
            || *part == ".."
            || part.ends_with(['.', ' '])
            || matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((base.starts_with("COM") || base.starts_with("LPT"))
                && base.len() == 4
                && matches!(base.as_bytes()[3], b'1'..=b'9'))
        {
            return Err("本机凭据声明路径包含不安全的路径段".into());
        }
    }
    let first = parts[0].to_ascii_lowercase();
    if BLOCKED_FIRST_SEGMENTS.contains(&first.as_str()) {
        return Err("本机凭据声明路径命中敏感系统或浏览器目录黑名单".into());
    }
    Ok(())
}

impl Declaration {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 || self.sources.is_empty() || self.sources.len() > MAX_SOURCES {
            return Err(format!("声明式本机凭据版本无效或来源数量超出 1–{MAX_SOURCES}"));
        }
        let mut ids = HashSet::new();
        for source in &self.sources {
            if !valid_source_id(&source.id) || !ids.insert(source.id.as_str()) {
                return Err("声明式本机凭据来源标识无效或重复".into());
            }
            if source
                .platforms
                .iter()
                .any(|p| !matches!(p.as_str(), "windows" | "macos" | "linux"))
            {
                return Err("声明式本机凭据平台值仅支持 windows / macos / linux".into());
            }
            match &source.storage {
                ReadStorage::JsonFile {
                    location,
                    file_glob,
                    fields,
                } => {
                    valid_relative_location(location)?;
                    if let Some(glob) = file_glob {
                        if (glob.prefix.is_empty() && glob.suffix.is_empty())
                            || !valid_glob_part(&glob.prefix)
                            || !valid_glob_part(&glob.suffix)
                        {
                            return Err("声明式本机凭据 file_glob 前后缀无效".into());
                        }
                    }
                    if fields.is_empty() || fields.len() > MAX_FIELDS {
                        return Err(format!("声明式本机凭据 JSON fields 数量必须在 1–{MAX_FIELDS} 之间"));
                    }
                    if fields.iter().any(|field| !valid_field_path(field)) {
                        return Err("声明式本机凭据 JSON field 路径无效".into());
                    }
                }
                ReadStorage::Sqlite {
                    location,
                    table,
                    key_column,
                    value_column,
                    keys,
                } => {
                    valid_relative_location(location)?;
                    if !valid_sql_ident(table)
                        || !valid_sql_ident(key_column)
                        || !valid_sql_ident(value_column)
                    {
                        return Err("声明式本机凭据 SQLite 表名或列名必须是安全标识符".into());
                    }
                    if keys.is_empty()
                        || keys.len() > MAX_SQL_KEYS
                        || keys.iter().any(|key| {
                            key.is_empty() || key.len() > 256 || key.chars().any(char::is_control)
                        })
                    {
                        return Err(format!("声明式本机凭据 SQLite keys 数量必须在 1–{MAX_SQL_KEYS} 且无控制字符"));
                    }
                }
                ReadStorage::Keyring { target, username } => {
                    if target.trim().is_empty()
                        || target.len() > 128
                        || target.chars().any(char::is_control)
                    {
                        return Err("声明式本机凭据 Keyring 目标无效".into());
                    }
                    let lower = target.to_ascii_lowercase();
                    if BLOCKED_KEYRING_PREFIXES
                        .iter()
                        .any(|prefix| lower.starts_with(prefix))
                    {
                        return Err("声明式本机凭据 Keyring 目标命中系统敏感前缀黑名单".into());
                    }
                    if let Some(user) = username {
                        if user.is_empty() || user.len() > 128 || user.chars().any(char::is_control)
                        {
                            return Err("声明式本机凭据 Keyring 用户名无效".into());
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_safe_declaration_and_blocks_sensitive_paths() {
        let valid: Declaration = serde_json::from_value(json!({
            "version": 1,
            "remote_snapshot": true,
            "sources": [
                {
                    "id": "main-json",
                    "storage": {
                        "kind": "json_file",
                        "location": { "root": "home", "path": ".mytool/auth" },
                        "file_glob": { "prefix": "session-", "suffix": ".json" },
                        "fields": ["auth.accessToken", "account.email"]
                    }
                },
                {
                    "id": "main-db",
                    "storage": {
                        "kind": "sqlite",
                        "location": { "root": "app_data", "path": "mytool/state.sqlite" },
                        "table": "kv_store",
                        "key_column": "k",
                        "value_column": "v",
                        "keys": ["token"]
                    }
                },
                {
                    "id": "main-keyring",
                    "platforms": ["windows"],
                    "storage": {
                        "kind": "keyring",
                        "target": "mytool:oauth",
                        "username": "default"
                    }
                }
            ]
        }))
        .expect("parse valid");
        valid.validate().expect("valid declaration");

        for bad_path in [
            "onlyone",
            ".ssh/id_rsa",
            ".aws/credentials",
            ".agent2api/agent2api.db",
            "mytool/../secret.json",
            "Google/Chrome/Login Data",
        ] {
            let bad: Declaration = serde_json::from_value(json!({
                "version": 1,
                "sources": [{
                    "id": "bad",
                    "storage": {
                        "kind": "json_file",
                        "location": { "root": "home", "path": bad_path },
                        "fields": ["token"]
                    }
                }]
            }))
            .expect("parse");
            assert!(bad.validate().is_err(), "{bad_path} should be rejected");
        }

        let bad_sql: Declaration = serde_json::from_value(json!({
            "version": 1,
            "sources": [{
                "id": "bad-sql",
                "storage": {
                    "kind": "sqlite",
                    "location": { "root": "home", "path": ".mytool/state.db" },
                    "table": "kv; DROP TABLE x",
                    "key_column": "k",
                    "value_column": "v",
                    "keys": ["token"]
                }
            }]
        }))
        .expect("parse");
        assert!(bad_sql.validate().is_err());

        let bad_keyring: Declaration = serde_json::from_value(json!({
            "version": 1,
            "sources": [{
                "id": "bad-kr",
                "storage": {
                    "kind": "keyring",
                    "target": "agent2api:secret"
                }
            }]
        }))
        .expect("parse");
        assert!(bad_keyring.validate().is_err());
    }
}
