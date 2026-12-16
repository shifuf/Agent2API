use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use super::{database, Db, TaskState};
use crate::server::logging;

const KV_KEY: &str = "backgroundTaskState";
// 本机诊断快照不参与配置或云同步；只保留最近一次，避免无限增长。
const RECOVERY_KEY: &str = "backgroundTaskStateRecovery";

type States = HashMap<String, TaskState>;

fn compact_operation_entry(key: &str, state: &mut TaskState) -> bool {
    if !key.starts_with("pluginOperation:") { return false; }
    let Some(pack) = state.value.as_mut().and_then(|v| v.get_mut("result"))
        .and_then(|v| v.get_mut("pack")).and_then(Value::as_object_mut) else { return false; };
    let mut changed = false;
    for heavy in ["icon", "wasmOrigins", "wasmRequires", "description", "startup", "host", "ui"] {
        changed |= pack.remove(heavy).is_some();
    }
    changed
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;

#[derive(Default)]
struct StoredStates {
    states: States,
    damaged: Option<Damage>,
    migrated: bool,
}

struct Damage {
    raw: String,
    error: String,
}

fn load_text(conn: &Connection) -> Result<Option<String>, String> {
    conn.query_row("SELECT value FROM kv WHERE key = ?1", [KV_KEY], |row| row.get(0))
        .optional()
        .map_err(|error| format!("读取任务状态失败: {error}"))
}

fn decode_states(text: Option<&str>) -> StoredStates {
    let Some(text) = text else { return StoredStates::default() };
    let mut stored = match serde_json::from_str::<States>(text) {
        Ok(states) => StoredStates { states, ..StoredStates::default() },
        Err(error) => {
            let states = match serde_json::from_str::<serde_json::Map<String, Value>>(text) {
                Ok(entries) => entries
                    .into_iter()
                    .filter_map(|(key, value)| {
                        serde_json::from_value::<TaskState>(value).ok().map(|state| (key, state))
                    })
                    .collect(),
                Err(_) => States::new(),
            };
            StoredStates { states, damaged: Some(Damage { raw: text.to_owned(), error: error.to_string() }), migrated: false }
        }
    };
    for (key, state) in &mut stored.states {
        if source_managed(key) {
            stored.migrated |= state.use_source_backoff();
        }
        stored.migrated |= compact_operation_entry(key, state);
    }
    stored
}

fn source_managed(key: &str) -> bool {
    ["updateCheck:", "pluginCatalog:", "pluginRequirement:", "pluginGithub:"]
        .iter().any(|prefix| key.starts_with(prefix))
}

fn write_states(conn: &Connection, states: &States) -> Result<(), String> {
    let text = serde_json::to_string(states)
        .map_err(|error| format!("编码任务状态失败: {error}"))?;
    conn.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![KV_KEY, text],
    )
    .map_err(|error| format!("保存任务状态失败: {error}"))?;
    Ok(())
}

fn preserve_damage(tx: &Transaction<'_>, stored: &StoredStates) -> Result<Option<String>, String> {
    let Some(damage) = &stored.damaged else { return Ok(None) };
    let snapshot = serde_json::to_string(&json!({
        "recoveredAt": logging::now_ms(),
        "error": damage.error,
        "raw": damage.raw,
        "retainedTasks": stored.states.len(),
    }))
    .map_err(|error| format!("编码损坏任务状态备份失败: {error}"))?;
    tx.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![RECOVERY_KEY, snapshot],
    )
    .map_err(|error| format!("备份损坏任务状态失败，未重置原数据: {error}"))?;
    Ok(Some(format!(
        "后台任务状态格式异常，已自动恢复，保留 {} 条有效任务；原文已备份至 kv.{RECOVERY_KEY}",
        stored.states.len(),
    )))
}

fn log_recovery(message: Option<String>) {
    if let Some(message) = message {
        logging::log_with_level("[Tasks]", &message, "warn");
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Revision {
    local: u64,
    external: i64,
    restore: u64,
}

#[derive(Clone)]
struct Snapshot {
    revision: Revision,
    text: Option<Arc<String>>,
    states: Arc<States>,
}

#[derive(Default)]
struct SnapshotCache(Mutex<Option<Snapshot>>);

impl SnapshotCache {
    fn read(&self, db: &Db) -> Result<Arc<States>, String> {
        enum Read {
            Unchanged(Arc<States>),
            Loaded(Revision, Option<String>),
        }
        let previous = self.0.lock().unwrap_or_else(|err| err.into_inner()).clone();
        let read = db.with(|conn| {
            let revision = Revision {
                local: conn.total_changes(),
                external: conn.pragma_query_value(None, "data_version", |row| row.get(0))
                    .map_err(|error| format!("读取任务状态版本失败: {error}"))?,
                restore: crate::server::db::query_cache_generation(),
            };
            if let Some(cached) = previous.as_ref().filter(|item| item.revision == revision) {
                return Ok::<_, String>(Read::Unchanged(Arc::clone(&cached.states)));
            }
            Ok(Read::Loaded(revision, load_text(conn)?))
        }).ok_or("任务状态数据库不可用")??;
        let (revision, text) = match read {
            Read::Unchanged(states) => return Ok(states),
            Read::Loaded(revision, text) => (revision, text),
        };
        // 任意表的写入都会改变 revision；只有此行的内容改变时才重新解析。
        let states = match previous {
            Some(cached) if cached.text.as_deref() == text.as_ref() => cached.states,
            _ => {
                let stored = decode_states(text.as_deref());
                if stored.damaged.is_some() || stored.migrated {
                    return repair(db);
                }
                Arc::new(stored.states)
            }
        };
        {
            let mut cached = self.0.lock().unwrap_or_else(|err| err.into_inner());
            *cached = Some(Snapshot { revision, text: text.map(Arc::new), states: Arc::clone(&states) });
        }
        Ok(states)
    }
}

pub(super) fn read_all() -> Result<Arc<States>, String> {
    static CACHE: OnceLock<SnapshotCache> = OnceLock::new();
    CACHE.get_or_init(SnapshotCache::default).read(database()?)
}

fn repair(db: &Db) -> Result<Arc<States>, String> {
    let (states, recovered) = db
        .with_mut(|conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| format!("锁定任务状态失败: {error}"))?;
            // 读锁交还后其他实例可能已修复或更新，必须在写事务内重新读取。
            let stored = decode_states(load_text(&tx)?.as_deref());
            let recovered = preserve_damage(&tx, &stored)?;
            if recovered.is_some() || stored.migrated {
                write_states(&tx, &stored.states)?;
            }
            tx.commit().map_err(|error| format!("提交任务状态失败: {error}"))?;
            Ok::<_, String>((stored.states, recovered))
        })
        .ok_or_else(|| "任务状态数据库不可用".to_string())??;
    log_recovery(recovered);
    Ok(Arc::new(states))
}

pub(super) fn change(
    key: &str,
    mutate: impl FnOnce(&mut TaskState),
) -> Result<TaskState, String> {
    let (result, recovered) = database()?
        .with_mut(|conn| change_in(conn, key, mutate))
        .ok_or_else(|| "任务状态数据库不可用".to_string())??;
    log_recovery(recovered);
    Ok(result)
}

fn change_in(conn: &mut Connection, key: &str, mutate: impl FnOnce(&mut TaskState)) -> Result<(TaskState, Option<String>), String> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| format!("锁定任务状态失败: {error}"))?;
    let mut stored = decode_states(load_text(&tx)?.as_deref());
    let recovered = preserve_damage(&tx, &stored)?;
    let previous = stored.states.get(key).cloned();
    let state = stored.states.entry(key.to_string()).or_default();
    if source_managed(key) {
        state.use_source_backoff();
    }
    mutate(state);
    compact_operation_entry(key, state);
    if previous.as_ref() != Some(&*state) || stored.migrated || recovered.is_some() {
        write_states(&tx, &stored.states)?;
    }
    tx.commit().map_err(|error| format!("提交任务状态失败: {error}"))?;
    Ok((stored.states.remove(key).unwrap_or_default(), recovered))
}

pub(super) fn mutate_all(mutate: impl FnOnce(&mut States) -> bool) -> Result<bool, String> {
    let db = database()?;
    let (changed, recovered) = db
        .with_mut(|conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| format!("锁定任务状态失败: {error}"))?;
            let mut stored = decode_states(load_text(&tx)?.as_deref());
            let recovered = preserve_damage(&tx, &stored)?;
            let changed = mutate(&mut stored.states);
            if recovered.is_some() || stored.migrated || changed {
                write_states(&tx, &stored.states)?;
                tx.commit().map_err(|error| format!("提交任务状态失败: {error}"))?;

            }
            Ok::<_, String>((changed, recovered))
        })
        .ok_or_else(|| "任务状态数据库不可用".to_string())??;
    log_recovery(recovered);
    Ok(changed)
}
