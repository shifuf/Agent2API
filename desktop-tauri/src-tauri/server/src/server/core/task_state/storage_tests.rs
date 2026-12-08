use super::*;

#[test]
fn completed_plugin_operations_compact_large_fields_without_losing_results() {
    let mut state = TaskState { value: Some(json!({"result":{"pack":{"id":"fixture","version":"1.0","icon":"large-data","wasmOrigins":["https://example.com"],"description":"large-description"},"installed":true}})), ..Default::default() };
    assert!(compact_operation_entry("pluginOperation:fixture", &mut state));
    assert_eq!(state.value.as_ref().unwrap()["result"]["pack"]["id"], "fixture");
    assert_eq!(state.value.as_ref().unwrap()["result"]["installed"], true);
    assert!(state.value.as_ref().unwrap()["result"]["pack"].get("icon").is_none());
    assert!(!compact_operation_entry("pluginOperation:fixture", &mut state));
    let mut unrelated = TaskState { value: Some(json!({"result":{"pack":{"icon":"keep"}}})), ..Default::default() };
    assert!(!compact_operation_entry("other:fixture", &mut unrelated));
    assert_eq!(unrelated.value.as_ref().unwrap()["result"]["pack"]["icon"], "keep");
}
use crate::server::db::test_temp::TempDb;

#[test]
fn unchanged_task_in_large_snapshot_does_not_rewrite_the_kv_row() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT)").unwrap();
    let raw = json!({"catalog": {"value": "x".repeat(6 * 1024 * 1024)}, "tick": {"nextRunAt": 123}}).to_string();
    conn.execute("INSERT INTO kv VALUES (?1, ?2)", params![KV_KEY, raw]).unwrap();
    let before = conn.total_changes();
    let (unchanged, _) = change_in(&mut conn, "tick", |_| {}).unwrap();
    assert_eq!(unchanged.next_run_at, 123);
    assert_eq!(conn.total_changes(), before);
    change_in(&mut conn, "tick", |state| state.next_run_at = 456).unwrap();
    assert_eq!(conn.total_changes(), before + 1);
}

#[test]
fn cached_snapshot_tracks_external_changes_and_repairs_damage() {
    let (db, temp) = TempDb::open("task-state-snapshot");
    let external = Connection::open(temp.path()).unwrap();
    let cache = SnapshotCache::default();
    let raw = json!({"catalog": {"value": "x".repeat(6 * 1024 * 1024)}, "tick": {"nextRunAt": 123}}).to_string();
    external.execute("INSERT INTO kv VALUES (?1, ?2)", params![KV_KEY, raw]).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..10 {
        let states = db.with(|conn| decode_states(load_text(conn).unwrap().as_deref()).states).unwrap();
        assert_eq!(states["tick"].next_run_at, 123);
    }
    let uncached = start.elapsed();
    let snapshot = cache.read(&db).unwrap();
    let start = std::time::Instant::now();
    for _ in 0..10 {
        let next = cache.read(&db).unwrap();
        assert!(Arc::ptr_eq(&snapshot, &next));
    }
    eprintln!("10 reads of {} bytes: full decode {uncached:?}, cached {:?}", raw.len(), start.elapsed());

    db.with(|conn| conn.execute("INSERT INTO kv VALUES ('unrelated', '1')", []).unwrap()).unwrap();
    assert!(Arc::ptr_eq(&snapshot, &cache.read(&db).unwrap()));
    db.with(|conn| conn.execute("UPDATE kv SET value = ?1 WHERE key = ?2", params![r#"{"tick":{"nextRunAt":222}}"#, KV_KEY]).unwrap()).unwrap();
    assert_eq!(cache.read(&db).unwrap()["tick"].next_run_at, 222);

    let damaged = r#"{"tick":{"nextRunAt":321},"invalidTask":false,"updateCheck:main":{"retryAt":100}}"#;
    external.execute("UPDATE kv SET value = ?1 WHERE key = ?2", params![damaged, KV_KEY]).unwrap();
    let restored = cache.read(&db).unwrap();
    assert_eq!(restored["tick"].next_run_at, 321);
    assert_eq!(restored["updateCheck:main"].retry_at, 0);
    assert!(!restored.contains_key("invalidTask"));
    let backup: String = external.query_row("SELECT value FROM kv WHERE key=?1", [RECOVERY_KEY], |row| row.get(0)).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&backup).unwrap()["raw"], damaged);
    assert_eq!(snapshot["tick"].next_run_at, 123);
}
