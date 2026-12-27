use super::*;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::server::core::plugin_host::{install, packages};

fn package(id: &str, version: &str, description: &str) -> packages::PreparedPack {
    let manifest = json!({
        "id": id, "name": id, "version": version, "description": description, "protocol": 1,
        "providers": [{ "id": id, "label": id, "order": 1, "default_enabled": true }],
        "entry": { "wasm32-unknown-unknown": "plugin.wasm" }
    });
    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut archive = zip::ZipWriter::new(&mut cursor);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in [
        ("pack.json", serde_json::to_vec(&manifest).unwrap()),
        ("wasm.json", serde_json::to_vec(&json!({ "abi": 1, "requires": [], "origins": [] })).unwrap()),
        ("plugin.wasm", b"\0asm\0\0\0".to_vec()),
    ] {
        archive.start_file(name, options).unwrap();
        archive.write_all(&bytes).unwrap();
    }
    archive.finish().unwrap();
    packages::prepare(&cursor.into_inner(), Some(id), Some(version), false).unwrap()
}

fn directory(id: &str, version: &str) -> PathBuf {
    install::plugins_dir().join(id).join(version)
}

fn package_files(directory: &Path) -> Vec<Vec<u8>> {
    ["pack.json", "wasm.json", "plugin.wasm"].into_iter()
        .map(|name| fs::read(directory.join(name)).unwrap()).collect()
}

fn journal_path(id: &str) -> PathBuf {
    install::plugins_dir().join(format!(".pending-{id}.json"))
}

fn pending_journal(id: &str) -> Value {
    let journal: Value = serde_json::from_slice(&fs::read(journal_path(id)).unwrap()).unwrap();
    assert_eq!(journal["phase"], "pending");
    journal
}

fn assert_registry(actual: &PackRegistry, expected: &PackRegistry) {
    assert_eq!(serde_json::to_value(actual).unwrap(), serde_json::to_value(expected).unwrap());
}

#[test]
fn prepared_install_rejects_invalid_registry_before_changing_files() {
    crate::test_support::isolated(concat!(module_path!(), "::prepared_install_rejects_invalid_registry_before_changing_files"), || {
        let id = "switch-invalid-registry";
        package(id, "0.1.0", "old").install().unwrap();
        let registry_path = install::registry_path();
        let previous_registry = fs::read(&registry_path).unwrap();
        let old_files = package_files(&directory(id, "0.1.0"));
        let prepared = package(id, "0.2.0", "candidate");
        let invalid = b"{ invalid registry";
        fs::write(&registry_path, invalid).unwrap();

        let error = prepared.install_pending().err().expect("invalid registry must reject installation");

        assert!(error.contains("JSON"), "{error}");
        assert_eq!(fs::read(&registry_path).unwrap(), invalid);
        assert_eq!(package_files(&directory(id, "0.1.0")), old_files);
        assert!(!directory(id, "0.2.0").exists());
        assert!(!journal_path(id).exists());
        fs::write(&registry_path, &previous_registry).unwrap();
        assert_eq!(fs::read(registry_path).unwrap(), previous_registry);
    });
}

#[test]
fn prepared_install_rejects_registry_read_errors_before_changing_files() {
    crate::test_support::isolated(concat!(module_path!(), "::prepared_install_rejects_registry_read_errors_before_changing_files"), || {
        let id = "switch-unreadable-registry";
        package(id, "0.1.0", "old").install().unwrap();
        let registry_path = install::registry_path();
        let saved_path = registry_path.with_extension("json.test-saved");
        let previous_registry = fs::read(&registry_path).unwrap();
        let old_files = package_files(&directory(id, "0.1.0"));
        let prepared = package(id, "0.2.0", "candidate");
        fs::rename(&registry_path, &saved_path).unwrap();
        fs::create_dir(&registry_path).unwrap();

        let error = prepared.install_pending().err().expect("registry read error must reject installation");

        assert!(error.contains("读取注册表失败"), "{error}");
        assert!(registry_path.is_dir());
        assert!(fs::read_dir(&registry_path).unwrap().next().is_none());
        assert_eq!(fs::read(&saved_path).unwrap(), previous_registry);
        assert_eq!(package_files(&directory(id, "0.1.0")), old_files);
        assert!(!directory(id, "0.2.0").exists());
        assert!(!journal_path(id).exists());
        fs::remove_dir(&registry_path).unwrap();
        fs::rename(&saved_path, &registry_path).unwrap();
        assert_eq!(fs::read(registry_path).unwrap(), previous_registry);
    });
}

#[test]
fn invalid_registry_after_install_cannot_start_or_commit_pending_transaction() {
    crate::test_support::isolated(concat!(module_path!(), "::invalid_registry_after_install_cannot_start_or_commit_pending_transaction"), || {
        crate::test_support::runtime().block_on(async {
            let id = "switch-invalid-pending";
            package(id, "0.1.0", "old").install().unwrap();
            let before = PackRegistry::load_checked().unwrap();
            let old_files = package_files(&directory(id, "0.1.0"));
            let transaction = package(id, "0.1.0", "same-version candidate").install_pending().unwrap();
            let expected = transaction.record().clone();
            let after = PackRegistry::load_checked().unwrap();
            let scope = ChangeScope::between(&before, &after, id, Some(&expected));
            let journal = pending_journal(id);
            let backup = install::plugins_dir().join(id).join(journal["backup"].as_str().unwrap());
            let candidate_files = package_files(&directory(id, "0.1.0"));
            assert_ne!(candidate_files, old_files);
            assert_eq!(package_files(&backup), old_files);
            let invalid = b"{ unreadable pending registry";
            fs::write(install::registry_path(), invalid).unwrap();
            let store = AccountStore::with_db(None);

            let error = scope.start_install(&store, &expected, None).await.err()
                .expect("empty registry fallback cannot count as a successful install start");
            assert!(error.contains("JSON"), "{error}");
            let error = transaction.commit().expect_err("invalid registry cannot commit the transaction");
            assert!(error.contains("JSON"), "{error}");

            assert_eq!(fs::read(install::registry_path()).unwrap(), invalid);
            assert_eq!(pending_journal(id), journal);
            assert_eq!(package_files(&directory(id, "0.1.0")), candidate_files);
            assert_eq!(package_files(&backup), old_files);
            assert!(runtime::host_for_pack(id).is_none());
        });
    });
}

#[test]
fn install_start_rejects_replaced_or_missing_target_registration() {
    crate::test_support::isolated(concat!(module_path!(), "::install_start_rejects_replaced_or_missing_target_registration"), || {
        crate::test_support::runtime().block_on(async {
            let id = "switch-target-identity";
            package(id, "0.1.0", "old").install().unwrap();
            package("switch-unrelated", "1.0.0", "unrelated").install().unwrap();
            let before = PackRegistry::load_checked().unwrap();
            let transaction = package(id, "0.2.0", "candidate").install_pending().unwrap();
            let expected = transaction.record().clone();
            let after = PackRegistry::load_checked().unwrap();
            let scope = ChangeScope::between(&before, &after, id, Some(&expected));
            let journal = pending_journal(id);
            let store = AccountStore::with_db(None);

            for field in ["version", "sha256", "enabled", "providers", "installed_at"] {
                let mut changed = after.clone();
                let target = changed.packs.iter_mut().find(|pack| pack.id == id).unwrap();
                match field {
                    "version" => target.version = "9.9.9".into(),
                    "sha256" => target.sha256 = "0".repeat(64),
                    "enabled" => target.enabled = false,
                    "providers" => { target.providers.insert("changed-provider".into(), false); }
                    "installed_at" => target.installed_at += 1,
                    _ => unreachable!(),
                }
                let changed_bytes = serde_json::to_vec(&changed).unwrap();
                fs::write(install::registry_path(), &changed_bytes).unwrap();

                let error = scope.start_install(&store, &expected, None).await.err()
                    .expect("replacement registration cannot satisfy this install");

                assert!(error.contains("与本次目标不一致"), "{field}: {error}");
                assert_eq!(fs::read(install::registry_path()).unwrap(), changed_bytes);
                assert_eq!(pending_journal(id), journal);
                assert!(runtime::host_for_pack(id).is_none());
            }

            let mut missing = after.clone();
            missing.packs.retain(|pack| pack.id != id);
            let missing_bytes = serde_json::to_vec(&missing).unwrap();
            fs::write(install::registry_path(), &missing_bytes).unwrap();
            let error = scope.start_install(&store, &expected, None).await.err()
                .expect("missing target cannot count as a successful install");
            assert!(error.contains("登记缺失"), "{error}");
            assert_eq!(fs::read(install::registry_path()).unwrap(), missing_bytes);
            assert_eq!(pending_journal(id), journal);

            fs::write(install::registry_path(), serde_json::to_vec(&after).unwrap()).unwrap();
            transaction.rollback().unwrap();
            assert_registry(&PackRegistry::load_checked().unwrap(), &before);
        });
    });
}

#[test]
fn disabled_install_and_uninstalled_scope_can_finish_without_starting_hosts() {
    crate::test_support::isolated(concat!(module_path!(), "::disabled_install_and_uninstalled_scope_can_finish_without_starting_hosts"), || {
        crate::test_support::runtime().block_on(async {
            let id = "switch-disabled-target";
            package(id, "0.1.0", "old").install().unwrap();
            package("switch-disabled-unrelated", "1.0.0", "unrelated").install().unwrap();
            install::set_pack_enabled(id, false).unwrap();
            install::set_pack_enabled("switch-disabled-unrelated", false).unwrap();
            let before = PackRegistry::load_checked().unwrap();
            let transaction = package(id, "0.2.0", "disabled candidate").install_pending().unwrap();
            let expected = transaction.record().clone();
            assert!(!expected.enabled);
            let installed = PackRegistry::load_checked().unwrap();
            let scope = ChangeScope::between(&before, &installed, id, Some(&expected));
            let store = AccountStore::with_db(None);

            assert!(scope.start_install(&store, &expected, None).await.unwrap().is_none());
            assert_registry(&PackRegistry::load_checked().unwrap(), &installed);
            assert!(runtime::host_for_pack(id).is_none());
            transaction.commit().unwrap();
            assert!(!journal_path(id).exists());
            assert_registry(&PackRegistry::load_checked().unwrap(), &installed);

            let mut removed = installed.clone();
            removed.packs.retain(|pack| pack.id != id);
            let scope = ChangeScope::between(&installed, &removed, id, None);
            install::uninstall(id).unwrap();
            scope.start(&store).await.unwrap();

            assert_registry(&PackRegistry::load_checked().unwrap(), &removed);
            assert_eq!(removed.packs.len(), 1);
            assert_eq!(removed.packs[0].id, "switch-disabled-unrelated");
            assert!(!install::plugins_dir().join(id).exists());
            assert!(runtime::host_for_pack(id).is_none());
        });
    });
}
