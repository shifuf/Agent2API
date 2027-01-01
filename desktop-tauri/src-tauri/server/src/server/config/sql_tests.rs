use super::*;
use serde_json::json;

fn database() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    schema::migrate(&conn).unwrap();
    conn
}

#[test]
fn reading_oauth_migration_inside_an_existing_transaction_keeps_its_boundary() {
    let conn = database();
    let previous = json!({"publicBaseUrl":"https://panel.test","google":{"enabled":true}});
    conn.execute("INSERT INTO kv(key,value) VALUES ('panelOauth',?1)", [previous.to_string()]).unwrap();
    conn.execute_batch("BEGIN").unwrap();
    let raw = read_conn(&conn).unwrap();
    assert_eq!(raw.get("panelOauthExternal"), Some(&previous));
    assert!(!raw.contains_key("panelOauth"));
    assert!(!conn.is_autocommit());
    conn.execute_batch("ROLLBACK").unwrap();
    assert_eq!(conn.query_row("SELECT value FROM kv WHERE key='panelOauth'", [], |row| row.get::<_, String>(0)).unwrap(), previous.to_string());
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM kv WHERE key='panelOauthExternal'", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn saving_settings_removes_deleted_settings_but_preserves_reserved_state() {
    let conn = database();
    for key in schema::RESERVED_KV_KEYS {
        conn.execute("INSERT INTO kv(key,value) VALUES (?1,'\"keep\"') ON CONFLICT(key) DO UPDATE SET value=excluded.value", [key])
            .unwrap();
    }
    conn.execute(
        "INSERT INTO kv(key,value) VALUES ('old-setting','true')",
        [],
    )
    .unwrap();
    let raw = json!({"new-setting":42}).as_object().unwrap().clone();
    write_conn(&conn, &raw).unwrap();
    assert_eq!(read_conn(&conn).unwrap(), raw);
    for key in schema::RESERVED_KV_KEYS {
        let value: String = conn
            .query_row("SELECT value FROM kv WHERE key=?1", [key], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "\"keep\"", "{key}");
    }
}

#[test]
fn reserved_key_collision_rolls_back_all_setting_changes() {
    let conn = database();
    conn.execute("INSERT INTO kv(key,value) VALUES ('original','true')", [])
        .unwrap();
    let mut raw = json!({"a-new-setting":42}).as_object().unwrap().clone();
    raw.insert("panelAdmin".into(), json!({"username":"overwrite"}));
    assert!(write_conn(&conn, &raw).is_err());
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({"original":true}).as_object().unwrap().clone()
    );
    assert!(conn.is_autocommit());
}

#[test]
fn partial_write_failure_does_not_leave_half_saved_configuration() {
    let conn = database();
    conn.execute_batch("INSERT INTO kv(key,value) VALUES ('original','true'); CREATE TRIGGER reject_setting BEFORE INSERT ON kv WHEN NEW.key='b-fail' BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
    let raw = json!({"a-first":1,"b-fail":2}).as_object().unwrap().clone();
    assert!(write_conn(&conn, &raw).is_err());
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({"original":true}).as_object().unwrap().clone()
    );
}

#[test]
fn migration_data_and_completion_marker_commit_together() {
    let conn = database();
    conn.execute_batch("INSERT INTO kv(key,value) VALUES ('existing','true'); CREATE TRIGGER reject_marker BEFORE INSERT ON kv WHEN NEW.key='configMigrated' BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
    let raw = json!({"imported":1}).as_object().unwrap().clone();
    assert!(import_conn(&conn, &raw, KEY_CONFIG_MIGRATED).is_err());
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({"existing":true}).as_object().unwrap().clone()
    );
    assert!(!marker_present_conn(&conn, KEY_CONFIG_MIGRATED).unwrap());
    conn.execute_batch("DROP TRIGGER reject_marker;").unwrap();
    import_conn(&conn, &raw, KEY_CONFIG_MIGRATED).unwrap();
    assert!(marker_present_conn(&conn, KEY_CONFIG_MIGRATED).unwrap());
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({"existing":true,"imported":1})
            .as_object()
            .unwrap()
            .clone()
    );
}

#[test]
fn single_key_upsert_updates_target_without_touching_other_or_reserved_keys() {
    let conn = database();
    conn.execute_batch(
        "INSERT INTO kv(key,value) VALUES ('panelAdmin','\"keep\"'), ('port','3065'), ('debugMode','false');",
    )
    .unwrap();
    upsert(&conn, "debugMode", &json!(true)).unwrap();
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({"port": 3065, "debugMode": true}).as_object().unwrap().clone()
    );
    let reserved: String = conn
        .query_row("SELECT value FROM kv WHERE key='panelAdmin'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(reserved, "\"keep\"");
}

#[test]
fn stale_keys_never_deletes_protected_keys_but_allows_explicit_empty_update() {
    let conn = database();
    let api_keys = json!([{"id": "k1", "key": "enc1:secret"}]);
    let custom_providers = json!([{"id": "p1", "name": "Custom"}]);
    let initial = json!({
        "apiKeys": api_keys,
        "customProviders": custom_providers,
        "old-setting": true
    })
    .as_object()
    .unwrap()
    .clone();
    write_conn(&conn, &initial).unwrap();

    // 残缺快照缺失受保护键：只删除普通过期键并返回，受保护键完好保留
    let partial = json!({"new-setting": 42}).as_object().unwrap().clone();
    let deleted = write_conn(&conn, &partial).unwrap();
    assert_eq!(deleted, vec!["old-setting".to_string()]);
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({
            "apiKeys": api_keys,
            "customProviders": custom_providers,
            "new-setting": 42
        })
        .as_object()
        .unwrap()
        .clone()
    );

    // 显式写入 apiKeys: [] 时允许正常覆盖清空
    let explicit_empty = json!({"apiKeys": []}).as_object().unwrap().clone();
    let deleted = write_conn(&conn, &explicit_empty).unwrap();
    assert_eq!(deleted, vec!["new-setting".to_string()]);
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({
            "apiKeys": [],
            "customProviders": custom_providers
        })
        .as_object()
        .unwrap()
        .clone()
    );
}

#[test]
fn write_key_and_remove_updates_api_keys_and_cleans_legacy_key_without_touching_others() {
    let conn = database();
    conn.execute_batch(
        "INSERT INTO kv(key,value) VALUES ('panelAdmin','\"keep\"'), ('port','3065'), ('apiKey','\"enc1:legacy\"'), ('apiKeys','[]');",
    )
    .unwrap();
    let new_list = json!([{"id": "k1", "key": "enc1:new"}]);
    write_key_and_remove_conn(&conn, "apiKeys", &new_list, "apiKey").unwrap();
    assert_eq!(
        read_conn(&conn).unwrap(),
        json!({"port": 3065, "apiKeys": new_list})
            .as_object()
            .unwrap()
            .clone()
    );
    let reserved: String = conn
        .query_row("SELECT value FROM kv WHERE key='panelAdmin'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(reserved, "\"keep\"");

    // 若 remove_key 为保留键则拒绝删除
    write_key_and_remove_conn(&conn, "apiKeys", &new_list, "panelAdmin").unwrap();
    let reserved_after: String = conn
        .query_row("SELECT value FROM kv WHERE key='panelAdmin'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(reserved_after, "\"keep\"");
}

#[test]
fn read_conn_report_decodes_sqlite_values_and_reports_only_bad_config_rows() {
    let conn = database();
    // Normal schema requires TEXT NOT NULL. Use a nullable compatibility table here to
    // verify defensive handling of databases created with older schemas.
    conn.execute_batch(
        "ALTER TABLE kv RENAME TO kv_not_null;
         CREATE TABLE kv(key TEXT PRIMARY KEY, value TEXT);
         INSERT INTO kv SELECT key, value FROM kv_not_null;
         DROP TABLE kv_not_null;",
    )
    .unwrap();
    conn.execute_batch(
        "INSERT INTO kv(key,value) VALUES ('text-setting','true'), ('null-setting',NULL), ('integer-setting',7), ('real-setting',1.5);",
    ).unwrap();
    conn.execute(
        "INSERT INTO kv(key,value) VALUES ('utf8-blob-setting',?1)",
        [br#"{"enabled":true}"#.to_vec()],
    ).unwrap();
    conn.execute(
        "INSERT INTO kv(key,value) VALUES ('invalid-blob-setting',?1)",
        [vec![0xFFu8, 0xFE]],
    ).unwrap();
    conn.execute(
        "INSERT INTO kv(key,value) VALUES ('panelAdmin',?1)",
        [vec![0xFFu8, 0xFE]],
    ).unwrap();

    let (raw, skipped) = read_conn_report(&conn).unwrap();

    assert_eq!(raw.get("text-setting"), Some(&json!(true)));
    assert_eq!(raw.get("integer-setting"), Some(&json!(7)));
    assert_eq!(raw.get("real-setting"), Some(&json!(1.5)));
    assert_eq!(raw.get("utf8-blob-setting"), Some(&json!({"enabled": true})));
    assert!(!raw.contains_key("null-setting"));
    assert_eq!(skipped, vec!["invalid-blob-setting"]);
}

#[test]
fn full_write_preserves_skipped_malformed_values_while_applying_other_changes() {
    let conn = database();
    conn.execute_batch(
        "INSERT INTO kv(key,value) VALUES ('valid-setting','1'), ('removed-setting','true'), ('broken-json','{invalid');",
    )
    .unwrap();
    let invalid_blob = vec![0xFFu8, 0xFE, 0x00];
    conn.execute(
        "INSERT INTO kv(key,value) VALUES ('invalid-blob',?1)",
        [invalid_blob.clone()],
    )
    .unwrap();

    let (mut raw, skipped) = read_conn_report(&conn).unwrap();
    assert_eq!(skipped, vec!["broken-json", "invalid-blob"]);
    raw.remove("removed-setting");
    raw.insert("valid-setting".into(), json!(2));
    raw.insert("new-setting".into(), json!("saved"));

    let deleted = write_conn(&conn, &raw).unwrap();

    assert_eq!(deleted, vec!["removed-setting"]);
    let valid: String = conn
        .query_row("SELECT value FROM kv WHERE key='valid-setting'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(valid, "2");
    let new_value: String = conn
        .query_row("SELECT value FROM kv WHERE key='new-setting'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(new_value, r#""saved""#);

    let broken_json: String = conn
        .query_row("SELECT value FROM kv WHERE key='broken-json'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(broken_json, "{invalid");
    let blob_type: String = conn
        .query_row("SELECT typeof(value) FROM kv WHERE key='invalid-blob'", [], |row| row.get(0))
        .unwrap();
    let blob: Vec<u8> = conn
        .query_row("SELECT value FROM kv WHERE key='invalid-blob'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(blob_type, "blob");
    assert_eq!(blob, invalid_blob);
    assert!(!read_conn(&conn).unwrap().contains_key("removed-setting"));
}

#[test]
fn healing_utf8_blob_storage_is_idempotent_and_preserves_non_utf8_blob() {
    let conn = database();
    conn.execute(
        "INSERT INTO kv(key,value) VALUES ('utf8-blob',?1)",
        [br#"{"ok":true}"#.to_vec()],
    ).unwrap();
    conn.execute(
        "INSERT INTO kv(key,value) VALUES ('binary-blob',?1)",
        [vec![0xFFu8, 0x00]],
    ).unwrap();

    assert_eq!(crate::server::db::heal_kv_utf8_blobs(&conn).unwrap(), 1);
    assert_eq!(crate::server::db::heal_kv_utf8_blobs(&conn).unwrap(), 0);
    let utf8_type: String = conn.query_row("SELECT typeof(value) FROM kv WHERE key='utf8-blob'", [], |row| row.get(0)).unwrap();
    let binary_type: String = conn.query_row("SELECT typeof(value) FROM kv WHERE key='binary-blob'", [], |row| row.get(0)).unwrap();
    let binary: Vec<u8> = conn.query_row("SELECT value FROM kv WHERE key='binary-blob'", [], |row| row.get(0)).unwrap();
    assert_eq!(utf8_type, "text");
    assert_eq!(binary_type, "blob");
    assert_eq!(binary, vec![0xFFu8, 0x00]);
}
