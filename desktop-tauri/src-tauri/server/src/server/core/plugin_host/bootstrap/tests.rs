use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::sync::Arc;
use std::time::Duration;

use agent2api_provider_protocol as proto;
use serde_json::json;
use tokio::sync::Semaphore;

use crate::server::core::account_store::{plugin_accounts, AccountStore};
use crate::server::core::plugin_host::{
    install::{self, PackRegistry},
    operations, packages, registry, runtime, startup, Host,
};
use super::start;

struct QueueGate {
    ids: BTreeSet<String>,
    started: Mutex<Vec<String>>,
    entered: Semaphore,
    release: Semaphore,
}

fn gate() -> &'static Mutex<Option<Arc<QueueGate>>> {
    static GATE: OnceLock<Mutex<Option<Arc<QueueGate>>>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(None))
}

pub(super) async fn before_start(pack: &install::InstalledPack) {
    let current = gate().lock().unwrap().clone();
    let Some(current) = current.filter(|gate| gate.ids.contains(&pack.id) && pack.version == "0.1.0") else { return };
    current.started.lock().unwrap().push(pack.id.clone());
    current.entered.add_permits(1);
    current.release.acquire().await.unwrap().forget();
}

fn unsigned_leb(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        bytes.push(byte | if value == 0 { 0 } else { 0x80 });
        if value == 0 { return bytes; }
    }
}

fn section(module: &mut Vec<u8>, id: u8, payload: &[u8]) {
    module.push(id);
    module.extend(unsigned_leb(payload.len() as u64));
    module.extend(payload);
}

// 本地 ABI 1 来宾只返回固定元数据，不出网也不读账号。它走真实加载、握手和登记。
fn guest(provider: &str, version: &str) -> Vec<u8> {
    let reply = serde_json::to_vec(&json!({ "result": [{
        "id": provider, "label": format!("{provider} {version}"),
        "capabilities": { "chat": false }
    }] })).unwrap();
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    section(&mut module, 1, &[3, 0x60, 0, 1, 0x7f, 0x60, 1, 0x7f, 1, 0x7f, 0x60, 2, 0x7f, 0x7f, 1, 0x7e]);
    section(&mut module, 3, &[3, 0, 1, 2]);
    section(&mut module, 5, &[1, 0, 1]);
    let mut exports = vec![4];
    for (name, kind, index) in [("memory", 2, 0), ("a2a_abi_version", 0, 0), ("a2a_alloc", 0, 1), ("a2a_call", 0, 2)] {
        exports.extend(unsigned_leb(name.len() as u64));
        exports.extend(name.as_bytes());
        exports.extend([kind, index]);
    }
    section(&mut module, 7, &exports);
    let abi = vec![0, 0x41, 1, 0x0b];
    let allocation = vec![0, 0x41, 0x80, 0x20, 0x0b]; // 输入位于 4096，避免覆盖回复。
    let mut call = vec![0, 0x42];
    call.extend(unsigned_leb((reply.len() as u64) << 32));
    call.push(0x0b);
    let mut code = vec![3];
    for body in [abi, allocation, call] {
        code.extend(unsigned_leb(body.len() as u64));
        code.extend(body);
    }
    section(&mut module, 10, &code);
    let mut data = vec![1, 0, 0x41, 0, 0x0b];
    data.extend(unsigned_leb(reply.len() as u64));
    data.extend(reply);
    section(&mut module, 11, &data);
    module
}

fn package(provider: &str, version: &str) -> packages::PreparedPack {
    let manifest = json!({
        "id": provider, "name": provider, "version": version, "protocol": proto::PROTOCOL_VERSION,
        "providers": [{ "id": provider, "label": provider, "order": 0, "default_enabled": true }],
        "entry": { "wasm32-unknown-unknown": "plugin.wasm" }
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut archive = zip::ZipWriter::new(&mut bytes);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, content) in [
        ("pack.json", serde_json::to_vec(&manifest).unwrap()),
        ("wasm.json", serde_json::to_vec(&json!({ "abi": 1, "requires": ["accounts.cas.v1"], "origins": [] })).unwrap()),
        ("plugin.wasm", guest(provider, version)),
    ] {
        archive.start_file(name, options).unwrap();
        archive.write_all(&content).unwrap();
    }
    archive.finish().unwrap();
    packages::prepare(&bytes.into_inner(), Some(provider), Some(version), false).unwrap()
}

async fn queued_boot(store: AccountStore) -> (tokio::task::JoinHandle<Option<Arc<Host>>>, Arc<QueueGate>, String) {
    let ids: Vec<String> = (0..5).map(|index| format!("bootstrap-queue-{index}")).collect();
    for id in &ids { package(id, "0.1.0").install().unwrap(); }
    let current = Arc::new(QueueGate {
        ids: ids.iter().cloned().collect(), started: Mutex::new(Vec::new()),
        entered: Semaphore::new(0), release: Semaphore::new(0),
    });
    *gate().lock().unwrap() = Some(current.clone());
    let boot = tokio::spawn(start(store));
    tokio::time::timeout(Duration::from_secs(10), current.entered.acquire_many(4)).await.unwrap().unwrap().forget();
    let target = ids.last().unwrap().clone();
    assert_eq!(current.started.lock().unwrap().len(), 4);
    assert!(!current.started.lock().unwrap().contains(&target));
    assert_eq!(startup::status(&target).unwrap().phase, startup::Phase::Queued);
    (boot, current, target)
}

async fn finish_boot(boot: tokio::task::JoinHandle<Option<Arc<Host>>>, current: &QueueGate) {
    current.release.add_permits(5);
    let host = tokio::time::timeout(Duration::from_secs(30), boot).await.unwrap().unwrap().unwrap();
    assert!(host.ready(), "real Wasm fixture must finish the host handshake");
    assert_eq!(current.started.lock().unwrap().len(), 5);
    *gate().lock().unwrap() = None;
}

fn store() -> (AccountStore, crate::server::db::test_temp::TempDb) {
    let (database, guard) = crate::server::db::test_temp::TempDb::open("bootstrap-queue");
    crate::server::config::init(Some(database.clone()));
    crate::server::core::task_state::install(Some(database.clone()));
    let store = AccountStore::with_db(Some(database));
    plugin_accounts::install_shared(store.clone());
    (store, guard)
}

#[test]
fn queued_startup_finishes_before_concurrent_disable() {
    crate::test_support::isolated(concat!(module_path!(), "::queued_startup_finishes_before_concurrent_disable"), || {
        let (store, _database) = store();
        crate::test_support::runtime().block_on(async move {
            let (boot, current, target) = queued_boot(store).await;
            let disable = operations::change(target.clone(), operations::PackChange::Enabled(false));
            tokio::pin!(disable);
            assert!(tokio::time::timeout(Duration::from_millis(100), disable.as_mut()).await.is_err(),
                "disable must wait while the fifth startup task is still queued");
            assert!(PackRegistry::load_checked().unwrap().packs.iter().find(|pack| pack.id == target).unwrap().enabled);
            finish_boot(boot, &current).await;
            tokio::time::timeout(Duration::from_secs(10), disable).await.unwrap().unwrap();
            assert!(!PackRegistry::load_checked().unwrap().packs.iter().find(|pack| pack.id == target).unwrap().enabled);
            assert!(runtime::host_for_pack(&target).is_none());
            assert!(!registry::serves(&target));
            assert_eq!(startup::status(&target).unwrap().phase, startup::Phase::Disabled);
            runtime::shutdown_packs(&current.ids.iter().cloned().collect::<Vec<_>>()).await.unwrap();
        });
    });
}

#[test]
fn queued_startup_finishes_before_concurrent_update() {
    crate::test_support::isolated(concat!(module_path!(), "::queued_startup_finishes_before_concurrent_update"), || {
        let (store, _database) = store();
        crate::test_support::runtime().block_on(async move {
            let (boot, current, target) = queued_boot(store).await;
            let update = operations::install_prepared(package(&target, "0.2.0"));
            tokio::pin!(update);
            assert!(tokio::time::timeout(Duration::from_millis(100), update.as_mut()).await.is_err(),
                "update must wait while the fifth startup task is still queued");
            assert_eq!(PackRegistry::load_checked().unwrap().packs.iter().find(|pack| pack.id == target).unwrap().version, "0.1.0");
            finish_boot(boot, &current).await;
            tokio::time::timeout(Duration::from_secs(20), update).await.unwrap().unwrap();
            assert_eq!(PackRegistry::load_checked().unwrap().packs.iter().find(|pack| pack.id == target).unwrap().version, "0.2.0");
            assert!(runtime::host_for_pack(&target).unwrap().ready());
            assert_eq!(registry::provider_info(&target).unwrap().label, format!("{target} 0.2.0"));
            runtime::shutdown_packs(&current.ids.iter().cloned().collect::<Vec<_>>()).await.unwrap();
        });
    });
}

async fn cleanup_failure_preserves_ready_host(
    store: AccountStore,
    id: &str,
    change: fn() -> operations::PackChange,
) {
    package(id, "0.1.0").install().unwrap();
    // 同版本替换留下真实旧目录，以模拟提交成功但备份清理尚未完成。
    let transaction = package(id, "0.1.0").install_pending().unwrap();
    let record = transaction.record().clone();
    let pack_dir = install::plugins_dir().join(id);
    let version_dir = pack_dir.join("0.1.0");
    let journal_path = install::plugins_dir().join(format!(".pending-{id}.json"));
    let mut journal: serde_json::Value = serde_json::from_slice(&fs::read(&journal_path).unwrap()).unwrap();
    assert_eq!(journal["phase"], "pending");
    assert_eq!(journal["target_existed"], true);
    let backup_dir = pack_dir.join(journal["backup"].as_str().unwrap());
    journal["phase"] = json!("committed");
    fs::write(&journal_path, serde_json::to_vec_pretty(&journal).unwrap()).unwrap();
    drop(transaction);

    // 启动真实 Wasm 宿主后再注入故障，管理请求必须保留这个仍可用的执行体。
    let installed = PackRegistry::load_checked().unwrap();
    let owners = crate::server::core::plugin_host::ownership::owners(&installed);
    let (host, _) = tokio::time::timeout(
        Duration::from_secs(20),
        super::start_pack_with_source(store, &record, &owners, None),
    ).await.unwrap().expect("committed fixture must start a real Wasm host");
    assert!(host.ready());
    assert!(registry::serves(id));

    let saved_backup = pack_dir.join(".test-retained-backup");
    fs::rename(&backup_dir, &saved_backup).unwrap();
    fs::write(&backup_dir, b"backup path is temporarily a regular file").unwrap();
    let registry_before = fs::read(install::registry_path()).unwrap();
    let journal_before = fs::read(&journal_path).unwrap();
    let plugin_files = ["pack.json", "wasm.json", "plugin.wasm"].map(|name| {
        (name, fs::read(version_dir.join(name)).unwrap(), fs::read(saved_backup.join(name)).unwrap())
    });

    let error = operations::change(id.to_owned(), change()).await.unwrap_err();
    assert_eq!(error.status_code, 409);
    assert!(error.message.contains("普通目录"), "{}", error.message);
    let current = runtime::host_for_pack(id).expect("failed cleanup must retain the current host");
    assert!(Arc::ptr_eq(&host, &current));
    assert!(current.ready());
    assert!(registry::serves(id));
    assert_eq!(startup::status(id).unwrap().phase, startup::Phase::Ready);
    assert_eq!(fs::read(install::registry_path()).unwrap(), registry_before);
    assert_eq!(fs::read(&journal_path).unwrap(), journal_before);
    assert_eq!(fs::read(&backup_dir).unwrap(), b"backup path is temporarily a regular file");
    for (name, candidate, previous) in &plugin_files {
        assert_eq!(fs::read(version_dir.join(name)).unwrap(), *candidate);
        assert_eq!(fs::read(saved_backup.join(name)).unwrap(), *previous);
    }

    fs::remove_file(&backup_dir).unwrap();
    fs::rename(&saved_backup, &backup_dir).unwrap();
    let result = operations::change(id.to_owned(), change()).await.unwrap();
    assert!(result["hostError"].is_null());
    assert!(!journal_path.exists());
    assert!(!backup_dir.exists());
    assert!(runtime::host_for_pack(id).is_none());
    assert!(!registry::serves(id));
    let installed = PackRegistry::load_checked().unwrap();
    match change() {
        operations::PackChange::Enabled(false) => {
            assert!(!installed.packs.iter().find(|pack| pack.id == id).unwrap().enabled);
            assert!(version_dir.is_dir());
            operations::change(id.to_owned(), operations::PackChange::Uninstall).await.unwrap();
        }
        operations::PackChange::Uninstall => {
            assert!(!installed.packs.iter().any(|pack| pack.id == id));
            assert!(!pack_dir.exists());
        }
        _ => panic!("fixture only supports disable and uninstall"),
    }

    let reinstalled = operations::install_prepared(package(id, "0.2.0")).await.unwrap();
    assert!(reinstalled["hostError"].is_null());
    assert_eq!(PackRegistry::load_checked().unwrap().packs.iter().find(|pack| pack.id == id).unwrap().version, "0.2.0");
    assert!(runtime::host_for_pack(id).unwrap().ready());
    assert_eq!(registry::provider_info(id).unwrap().label, format!("{id} 0.2.0"));
    runtime::shutdown_packs(&[id.to_owned()]).await.unwrap();
}

#[test]
fn committed_cleanup_failure_rejects_disable_before_stopping_host() {
    crate::test_support::isolated(
        concat!(module_path!(), "::committed_cleanup_failure_rejects_disable_before_stopping_host"),
        || {
            let (store, _database) = store();
            crate::test_support::runtime().block_on(cleanup_failure_preserves_ready_host(
                store, "bootstrap-cleanup-disable", || operations::PackChange::Enabled(false),
            ));
        },
    );
}

#[test]
fn committed_cleanup_failure_rejects_uninstall_before_stopping_host() {
    crate::test_support::isolated(
        concat!(module_path!(), "::committed_cleanup_failure_rejects_uninstall_before_stopping_host"),
        || {
            let (store, _database) = store();
            crate::test_support::runtime().block_on(cleanup_failure_preserves_ready_host(
                store, "bootstrap-cleanup-uninstall", || operations::PackChange::Uninstall,
            ));
        },
    );
}
