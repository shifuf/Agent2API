//! 报表按来源筛选（网关 / 本机直连）的按天聚合流式查询与内存增量缓存。
//!
//! ── 解决什么问题 ──────────────────────────────────────────────
//! `request_daily` 表按日期存全量总日报，不区分 `origin`（`gateway` / `local_direct`）。
//! 原先按来源查看报表时每次请求都要通过 `REQUEST_REPRICE_COLUMNS` 把 42 列明细整批装进
//! `Vec<RequestEntry>`、解析 `route` / `client_evidence` 大 JSON，并在共享库锁内反复全量重算。
//!
//! 本模块采用两层优化：
//! 1. **冷加载流式折叠**：查询聚合需要的标量、计价凭证和最小辅助标记（跳过完整 `route`、
//!    `attempt_details`、`sensitive_hits`、`privacy_hits` 等大文本列），利用
//!    `idx_requests_origin_ts` 按 `(ts ASC, row_id ASC)` 逆序扫索引零临时排序，逐行流式累加
//!    进 `BTreeMap<String, DailyEntry>`，不构造中间大数组。
//! 2. **版本化内存增量缓存**：以 `(database_generation, PRAGMA data_version)` 守卫；
//!    同进程写入新终态请求时直接按 `fold_into_daily` O(1) 增量合并对应天，清理/裁剪/重算
//!    时整体失效重算。二次查询热力图与长周期统计直接命中内存，零扫表、不占库锁。

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection};

use super::aggregate::fold_into_daily;
use super::clock::{date_key, day_of};
use super::record::{DailyEntry, RequestEntry};

struct CachedOriginDaily {
    database: u64,
    external: i64,
    days: Arc<BTreeMap<String, DailyEntry>>,
}

#[derive(Default)]
pub(super) struct OriginDailyCache {
    entries: Mutex<HashMap<String, CachedOriginDaily>>,
}

impl OriginDailyCache {
    pub(super) fn invalidate(&self) {
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.clear();
    }

    /// 记账 / 补收尾 / 本机直连入库提交后增量折叠到已缓存的对应来源日报中。
    pub(super) fn note_recorded(&self, entry: &RequestEntry) {
        if entry.status == 0 || entry.is_test || entry.origin.is_empty() {
            return;
        }
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(cached) = map.get_mut(&entry.origin) else {
            return;
        };
        let key = date_key(day_of(entry.ts));
        let days = Arc::make_mut(&mut cached.days);
        let day = days
            .entry(key.clone())
            .or_insert_with(|| DailyEntry::new(key));
        fold_into_daily(day, entry);
    }

    pub(super) fn note_recorded_many(&self, entries: &[RequestEntry]) {
        if entries.is_empty() {
            return;
        }
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if map.is_empty() {
            return;
        }
        for entry in entries {
            if entry.status == 0 || entry.is_test || entry.origin.is_empty() {
                continue;
            }
            let Some(cached) = map.get_mut(&entry.origin) else {
                continue;
            };
            let key = date_key(day_of(entry.ts));
            let days = Arc::make_mut(&mut cached.days);
            let day = days
                .entry(key.clone())
                .or_insert_with(|| DailyEntry::new(key));
            fold_into_daily(day, entry);
        }
    }

    pub(super) fn get_or_load(
        &self,
        conn: &Connection,
        database: u64,
        origin: &str,
    ) -> rusqlite::Result<Arc<BTreeMap<String, DailyEntry>>> {
        let external: i64 = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
        {
            let map = self
                .entries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cached) = map.get(origin) {
                if cached.database == database && cached.external == external {
                    return Ok(Arc::clone(&cached.days));
                }
            }
        }
        let loaded = Arc::new(select_daily_for_origin_stream(conn, origin)?);
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.insert(
            origin.to_string(),
            CachedOriginDaily {
                database,
                external,
                days: Arc::clone(&loaded),
            },
        );
        Ok(loaded)
    }
}

/// 窄列流式聚合指定来源的按天日报，口径与 `fold_into_daily` 严格一致。
pub(super) fn select_daily_for_origin_stream(
    conn: &Connection,
    origin: &str,
) -> rusqlite::Result<BTreeMap<String, DailyEntry>> {
    let sql = format!(
        "SELECT {} FROM requests \
         WHERE origin = ?1 AND is_test = 0 AND status <> 0 AND stats_cleared = 0 \
         ORDER BY ts ASC, row_id ASC",
        super::sql::REQUEST_DAILY_FOLD_COLUMNS,
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![origin])?;
    let mut map: BTreeMap<String, DailyEntry> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let entry = super::sql::decode_request(row)?;
        let key = date_key(day_of(entry.ts));
        let day = map.entry(key.clone()).or_insert_with(|| DailyEntry::new(key));
        fold_into_daily(day, &entry);
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::db::schema;
    use crate::server::request_stats::record::{NewRequestEntry, ORIGIN_GATEWAY, ORIGIN_LOCAL_DIRECT};
    use crate::server::request_stats::source::{ApiKeyIdentity, RequestSource};
    use crate::server::request_stats::sql;

    #[test]
    fn stream_daily_matches_fold_into_daily_and_incremental_cache() {
        let conn = Connection::open_in_memory().unwrap();
        schema::migrate(&conn).unwrap();

        let mut gw = NewRequestEntry::new("gpt-4o", 200);
        gw.ts = Some(1_760_000_000_000);
        gw.id = "r-gw-1".to_string();
        gw.provider = Some("workbuddy".to_string());
        gw.account_id = "acc-1".to_string();
        gw.account_name = "主号".to_string();
        gw.upstream_model = "gpt-4o-real".to_string();
        gw.prompt_tokens = 120;
        gw.completion_tokens = 80;
        gw.total_tokens = 200;
        gw.cache_read_tokens = 40;
        gw.origin = ORIGIN_GATEWAY.to_string();
        gw.source = RequestSource {
            client: "codex".to_string(),
            api_key: ApiKeyIdentity {
                id: "k1".to_string(),
                name: "开发Key".to_string(),
                source: "key".to_string(),
            },
            ..Default::default()
        };
        let gw_entry = gw.normalize();
        sql::insert_request(&conn, &gw_entry).unwrap();

        let mut ld = NewRequestEntry::new("claude-sonnet", 200);
        ld.ts = Some(1_760_000_100_000);
        ld.id = "r-ld-1".to_string();
        ld.provider = Some("antigravity".to_string());
        ld.account_id = "local-direct:antigravity:desktop".to_string();
        ld.account_name = "桌面版".to_string();
        ld.prompt_tokens = 300;
        ld.completion_tokens = 100;
        ld.total_tokens = 400;
        ld.origin = ORIGIN_LOCAL_DIRECT.to_string();
        let ld_entry = ld.normalize();
        sql::insert_request(&conn, &ld_entry).unwrap();

        let cache = OriginDailyCache::default();
        let gw_daily = cache.get_or_load(&conn, 1, ORIGIN_GATEWAY).unwrap();
        let expected_key = date_key(day_of(gw_entry.ts));
        let mut expected = DailyEntry::new(expected_key.clone());
        fold_into_daily(&mut expected, &gw_entry);
        let got = gw_daily.get(&expected_key).unwrap();
        assert_eq!(got.requests, expected.requests);
        assert_eq!(got.successful, expected.successful);
        assert_eq!(got.tokens, expected.tokens);
        assert_eq!(got.cache_hit_tokens, expected.cache_hit_tokens);
        assert_eq!(got.cache_input_tokens, expected.cache_input_tokens);
        assert_eq!(got.model_tokens.len(), 1);
        assert_eq!(got.model_tokens[0].model, "gpt-4o-real");
        assert_eq!(got.provider_stats.len(), 1);
        assert_eq!(got.provider_stats[0].provider, "workbuddy");
        assert_eq!(got.api_key_stats.len(), 1);
        assert_eq!(got.api_key_stats[0].identity.id, "k1");

        // 增量追加一条新网关请求：命中内存缓存，结果立即可见。
        let mut gw2 = NewRequestEntry::new("gpt-4o", 500);
        gw2.ts = Some(1_760_000_200_000);
        gw2.id = "r-gw-2".to_string();
        gw2.error = Some("upstream err".to_string());
        gw2.origin = ORIGIN_GATEWAY.to_string();
        let gw2_entry = gw2.normalize();
        sql::insert_request(&conn, &gw2_entry).unwrap();
        cache.note_recorded(&gw2_entry);

        let gw_daily_after = cache.get_or_load(&conn, 1, ORIGIN_GATEWAY).unwrap();
        let got_after = gw_daily_after.get(&expected_key).unwrap();
        assert_eq!(got_after.requests, 2);
        assert_eq!(got_after.successful, 1);

        // 确认 SQL 走 idx_requests_origin_ts 避免临时排序
        let plan: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT ts FROM requests \
                 WHERE origin = 'gateway' AND is_test = 0 AND status <> 0 \
                 ORDER BY ts ASC, row_id ASC",
            )
            .unwrap()
            .query_map([], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            plan.iter().any(|step| step.contains("idx_requests_origin_ts")),
            "plan={plan:?}"
        );
        assert!(
            !plan.iter().any(|step| step.contains("USE TEMP B-TREE")),
            "plan={plan:?}"
        );
    }
}
