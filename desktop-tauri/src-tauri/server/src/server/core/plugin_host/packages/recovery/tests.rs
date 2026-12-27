use super::*;
use crate::server::core::plugin_host::packages::prepare;
use serde_json::json;
use std::io::Write;

fn package(id: &str, version: &str, description: &str) -> super::super::PreparedPack {
    let pack = json!({
        "id": id, "name": id, "version": version, "description": description, "protocol": 1,
        "providers": [{ "id": id, "label": id, "order": 1, "default_enabled": true }],
        "entry": { "wasm32-unknown-unknown": "plugin.wasm" }
    });
    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(&mut cursor);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in [
        ("pack.json", serde_json::to_vec(&pack).unwrap()),
        ("wasm.json", serde_json::to_vec(&json!({ "abi": 1, "requires": [], "origins": [] })).unwrap()),
        ("plugin.wasm", b"\0asm\x01\0\0\0".to_vec()),
    ] {
        writer.start_file(name, options).unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap();
    prepare(&cursor.into_inner(), Some(id), Some(version), false).unwrap()
}

fn registered(id: &str) -> InstalledPack {
    PackRegistry::load_checked().unwrap().packs.into_iter().find(|pack| pack.id == id).unwrap()
}

fn assert_record(actual: &InstalledPack, expected: &InstalledPack) {
    assert_eq!(serde_json::to_value(actual).unwrap(), serde_json::to_value(expected).unwrap());
}

fn committed_replacement(id: &str) -> (PathBuf, PathBuf) {
    package(id, "0.1.0", "old").install().unwrap();
    let mut transaction = package(id, "0.1.0", "committed replacement").install_pending().unwrap();
    transaction.pending.mark_committed().unwrap();
    let journal = transaction.pending.paths.journal.clone();
    let backup = transaction.pending.paths.backup.clone();
    drop(transaction);
    assert!(journal.is_file());
    assert!(backup.is_dir());
    (journal, backup)
}

#[test]
fn uncommitted_first_install_is_removed_before_start() {
    crate::test_support::isolated(concat!(module_path!(), "::uncommitted_first_install_is_removed_before_start"), || {
        let id = "recovery-first";
        let transaction = package(id, "0.1.0", "first").install_pending().unwrap();
        assert_eq!(registered(id).version, "0.1.0");
        drop(transaction); // 丢失进程内事务，磁盘日志仍是 pending。
        assert!(start_error(id).is_some());
        recover_all().unwrap();
        assert!(PackRegistry::load_checked().unwrap().packs.is_empty());
        assert!(!install::plugins_dir().join(id).join("0.1.0").exists());
        assert!(start_error(id).is_none());
        recover_all().unwrap();
    });
}

#[test]
fn uncommitted_cross_version_restores_flags_and_keeps_other_registry_edits() {
    crate::test_support::isolated(concat!(module_path!(), "::uncommitted_cross_version_restores_flags_and_keeps_other_registry_edits"), || {
        let id = "recovery-update";
        package(id, "0.1.0", "old").install().unwrap();
        let mut registry = PackRegistry::load_checked().unwrap();
        registry.packs[0].enabled = false;
        registry.packs[0].providers.insert("preserved-disabled".into(), false);
        registry.save().unwrap();
        let previous = registered(id);
        let transaction = package(id, "0.2.0", "new").install_pending().unwrap();
        assert_eq!(registered(id).version, "0.2.0");
        // 另一个插件在本次等待激活期间被安装/修改，其条目不得被全表快照覆盖。
        package("recovery-unrelated", "1.0.0", "unrelated").install().unwrap();
        let other = registered("recovery-unrelated");
        drop(transaction);
        recover_all().unwrap();
        assert_record(&registered(id), &previous);
        assert_record(&registered("recovery-unrelated"), &other);
        assert!(!install::plugins_dir().join(id).join("0.2.0").exists());
        assert!(install::plugins_dir().join(id).join("0.1.0/pack.json").is_file());
    });
}

#[test]
fn same_version_recovery_can_resume_after_restoring_files() {
    crate::test_support::isolated(concat!(module_path!(), "::same_version_recovery_can_resume_after_restoring_files"), || {
        let id = "recovery-same";
        package(id, "0.1.0", "old").install().unwrap();
        let previous = registered(id);
        let version = install::plugins_dir().join(id).join("0.1.0");
        let previous_bytes = fs::read(version.join("pack.json")).unwrap();
        let transaction = package(id, "0.1.0", "replacement").install_pending().unwrap();
        assert_ne!(registered(id).sha256, previous.sha256);
        drop(transaction);
        let root = root().unwrap();
        let path = journal_path(&root, id).unwrap();
        let (journal, paths) = read_journal(&root, &path).unwrap();
        restore_files(&journal, &paths).unwrap();
        assert_eq!(fs::read(version.join("pack.json")).unwrap(), previous_bytes);
        // 模拟恢复文件完成后再次中断，登记仍指向新 SHA，下一次恢复不能再删旧文件。
        recover_all().unwrap();
        recover_all().unwrap();
        assert_record(&registered(id), &previous);
        assert_eq!(fs::read(version.join("pack.json")).unwrap(), previous_bytes);
        assert!(!path.exists());
    });
}

#[test]
fn committed_update_survives_restart_and_retries_backup_cleanup() {
    crate::test_support::isolated(concat!(module_path!(), "::committed_update_survives_restart_and_retries_backup_cleanup"), || {
        let id = "recovery-committed";
        package(id, "0.1.0", "old").install().unwrap();
        let mut transaction = package(id, "0.1.0", "new").install_pending().unwrap();
        let updated = registered(id);
        transaction.pending.mark_committed().unwrap();
        let backup = transaction.pending.paths.backup.clone();
        assert!(backup.is_dir());
        drop(transaction);
        recover_all().unwrap();
        assert_record(&registered(id), &updated);
        assert!(!backup.exists());
        package(id, "0.2.0", "success").install().unwrap();
        let committed = registered(id);
        recover_all().unwrap();
        assert_record(&registered(id), &committed);
    });
}

#[test]
fn pending_before_directory_switch_recovers_and_invalid_paths_stay_blocked() {
    crate::test_support::isolated(concat!(module_path!(), "::pending_before_directory_switch_recovers_and_invalid_paths_stay_blocked"), || {
        let id = "recovery-before-switch";
        package(id, "0.1.0", "old").install().unwrap();
        let previous = registered(id);
        let prepared = package(id, "0.1.0", "new");
        let registry = PackRegistry::load_checked().unwrap();
        let pending = PendingInstall::begin(&prepared.record(&registry), &registry, &prepared.staging).unwrap();
        install::move_dir_retrying(&pending.paths.version, &pending.paths.backup).unwrap();
        drop(pending);
        drop(prepared);
        recover_all().unwrap();
        assert_record(&registered(id), &previous);
        let prepared = package(id, "0.2.0", "new");
        let pending = PendingInstall::begin(&prepared.record(&registry), &registry, &prepared.staging).unwrap();
        let path = pending.paths.journal.clone();
        let mut invalid = serde_json::to_value(&pending.journal).unwrap();
        drop(pending);
        invalid["backup"] = json!("../../outside");
        fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(recover_all().is_err());
        assert!(start_error(id).is_some());
        assert!(path.exists());
        assert_record(&registered(id), &previous);
    });
}

#[test]
fn pending_transaction_blocks_direct_uninstall_without_touching_files() {
    crate::test_support::isolated(concat!(module_path!(), "::pending_transaction_blocks_direct_uninstall_without_touching_files"), || {
        let id = "recovery-uninstall-guard";
        package(id, "0.1.0", "old").install().unwrap();
        let prepared = package(id, "0.2.0", "pending");
        let transaction = prepared.install_pending().unwrap();
        let root = root().unwrap();
        let journal = journal_path(&root, id).unwrap();
        let version = install::plugins_dir().join(id).join("0.2.0");
        drop(transaction);
        let error = install::uninstall(id).expect_err("未恢复事务不能卸载");
        assert!(error.contains("未恢复"));
        assert!(journal.is_file());
        assert!(version.is_dir());
        assert_eq!(registered(id).version, "0.2.0");
        recover_all().unwrap();
        assert_eq!(registered(id).version, "0.1.0");
    });
}

#[test]
fn conflicting_same_id_registration_keeps_pending_files_and_unrelated_pack() {
    crate::test_support::isolated(concat!(module_path!(), "::conflicting_same_id_registration_keeps_pending_files_and_unrelated_pack"), || {
        let id = "recovery-conflicting-registration";
        package(id, "0.1.0", "old").install().unwrap();
        package("recovery-conflict-unrelated", "1.0.0", "unrelated").install().unwrap();
        let transaction = package(id, "0.1.0", "pending replacement").install_pending().unwrap();
        let root = root().unwrap();
        let path = journal_path(&root, id).unwrap();
        let (_, paths) = read_journal(&root, &path).unwrap();
        let candidate = fs::read(paths.version.join("pack.json")).unwrap();
        let backup = fs::read(paths.backup.join("pack.json")).unwrap();
        drop(transaction);
        let mut registry = PackRegistry::load_checked().unwrap();
        registry.packs.iter_mut().find(|pack| pack.id == id).unwrap().installed_at += 1;
        registry.packs.iter_mut().find(|pack| pack.id == "recovery-conflict-unrelated").unwrap().enabled = false;
        registry.save().unwrap();
        let conflict = registered(id);
        let unrelated = registered("recovery-conflict-unrelated");
        assert!(recover_all().unwrap_err().contains("后续变更"));
        assert_record(&registered(id), &conflict);
        assert_record(&registered("recovery-conflict-unrelated"), &unrelated);
        assert_eq!(fs::read(paths.version.join("pack.json")).unwrap(), candidate);
        assert_eq!(fs::read(paths.backup.join("pack.json")).unwrap(), backup);
        assert!(path.is_file());
        let mut registry = PackRegistry::load_checked().unwrap();
        registry.packs.iter_mut().find(|pack| pack.id == id).unwrap().version = "0.3.0".into();
        registry.save().unwrap();
        let later = registered(id);
        assert!(recover_all().unwrap_err().contains("后续变更"));
        assert_record(&registered(id), &later);
        assert_record(&registered("recovery-conflict-unrelated"), &unrelated);
        assert_eq!(fs::read(paths.version.join("pack.json")).unwrap(), candidate);
        assert_eq!(fs::read(paths.backup.join("pack.json")).unwrap(), backup);
    });
}

#[test]
fn unreadable_registry_recovery_leaves_all_transaction_files_untouched() {
    crate::test_support::isolated(concat!(module_path!(), "::unreadable_registry_recovery_leaves_all_transaction_files_untouched"), || {
        let id = "recovery-corrupt-registry";
        package(id, "0.1.0", "old").install().unwrap();
        let transaction = package(id, "0.1.0", "pending replacement").install_pending().unwrap();
        let root = root().unwrap();
        let path = journal_path(&root, id).unwrap();
        let (_, paths) = read_journal(&root, &path).unwrap();
        let candidate = fs::read(paths.version.join("pack.json")).unwrap();
        let backup = fs::read(paths.backup.join("pack.json")).unwrap();
        let journal = fs::read(&path).unwrap();
        drop(transaction);
        let broken = b"{ broken registration";
        fs::write(install::registry_path(), broken).unwrap();
        assert!(recover_all().is_err());
        assert_eq!(fs::read(install::registry_path()).unwrap(), broken);
        assert_eq!(fs::read(&path).unwrap(), journal);
        assert_eq!(fs::read(paths.version.join("pack.json")).unwrap(), candidate);
        assert_eq!(fs::read(paths.backup.join("pack.json")).unwrap(), backup);
    });
}

#[test]
fn committed_journal_does_not_clean_files_after_same_id_state_changes() {
    crate::test_support::isolated(concat!(module_path!(), "::committed_journal_does_not_clean_files_after_same_id_state_changes"), || {
        let id = "recovery-committed-conflict";
        package(id, "0.1.0", "old").install().unwrap();
        let mut transaction = package(id, "0.1.0", "new").install_pending().unwrap();
        transaction.pending.mark_committed().unwrap();
        let backup = transaction.pending.paths.backup.clone();
        let path = transaction.pending.paths.journal.clone();
        drop(transaction);
        let mut registry = PackRegistry::load_checked().unwrap();
        registry.packs[0].installed_at += 1;
        registry.save().unwrap();
        let conflict = registered(id);
        assert!(recover_all().is_err());
        assert!(backup.is_dir());
        assert!(path.is_file());
        assert_record(&registered(id), &conflict);
    });
}

#[test]
fn legacy_pending_journal_only_recovers_an_unchanged_previous_registration() {
    crate::test_support::isolated(concat!(module_path!(), "::legacy_pending_journal_only_recovers_an_unchanged_previous_registration"), || {
        let id = "recovery-legacy-journal";
        package(id, "0.1.0", "old").install().unwrap();
        let previous = registered(id);
        let transaction = package(id, "0.2.0", "pending").install_pending().unwrap();
        let root = root().unwrap();
        let path = journal_path(&root, id).unwrap();
        let (journal, paths) = read_journal(&root, &path).unwrap();
        let mut legacy = serde_json::to_value(&journal).unwrap();
        legacy["schema"] = json!(1);
        legacy.as_object_mut().unwrap().remove("target");
        drop(transaction);
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert!(recover_all().unwrap_err().contains("缺少完整目标登记"));
        assert!(paths.version.is_dir());
        assert!(path.is_file());
        let mut registry = PackRegistry::load_checked().unwrap();
        registry.packs[0] = previous.clone();
        registry.save().unwrap();
        recover_all().unwrap();
        assert_record(&registered(id), &previous);
        assert!(!paths.version.exists());
        assert!(!path.exists());
    });
}

#[test]
fn commit_rechecks_complete_target_and_keeps_journal_pending_on_mismatch() {
    crate::test_support::isolated(concat!(module_path!(), "::commit_rechecks_complete_target_and_keeps_journal_pending_on_mismatch"), || {
        let id = "recovery-commit-target-check";
        package(id, "0.1.0", "old").install().unwrap();
        let previous = registered(id);
        let mut transaction = package(id, "0.2.0", "new").install_pending().unwrap();
        let target = registered(id);
        let path = transaction.pending.paths.journal.clone();
        let root = root().unwrap();
        let mut registry = PackRegistry::load_checked().unwrap();
        registry.packs[0] = previous;
        registry.save().unwrap();
        assert!(transaction.pending.mark_committed().is_err());
        assert!(read_journal(&root, &path).unwrap().0.phase == Phase::Pending);
        registry.packs[0] = target;
        registry.packs[0].installed_at += 1;
        registry.save().unwrap();
        assert!(transaction.pending.mark_committed().is_err());
        assert!(read_journal(&root, &path).unwrap().0.phase == Phase::Pending);
        fs::write(install::registry_path(), b"{ damaged").unwrap();
        assert!(transaction.pending.mark_committed().is_err());
        assert!(read_journal(&root, &path).unwrap().0.phase == Phase::Pending);
        assert!(transaction.pending.paths.version.is_dir());
        drop(transaction);
    });
}

#[test]
fn committed_residue_is_cleaned_before_direct_pack_toggle_and_reinstall() {
    crate::test_support::isolated(concat!(module_path!(), "::committed_residue_is_cleaned_before_direct_pack_toggle_and_reinstall"), || {
        let id = "recovery-toggle-committed";
        let (journal, backup) = committed_replacement(id);
        install::set_pack_enabled(id, false).unwrap();
        assert!(!registered(id).enabled);
        assert!(!journal.exists());
        assert!(!backup.exists());
        package(id, "0.2.0", "reinstall").install().unwrap();
        let reinstalled = registered(id);
        assert_eq!(reinstalled.version, "0.2.0");
        assert!(!reinstalled.enabled);
        recover_all().unwrap();
        assert_record(&registered(id), &reinstalled);
    });
}

#[test]
fn committed_residue_is_cleaned_before_direct_provider_toggle_and_reinstall() {
    crate::test_support::isolated(concat!(module_path!(), "::committed_residue_is_cleaned_before_direct_provider_toggle_and_reinstall"), || {
        let id = "recovery-provider-committed";
        let (journal, backup) = committed_replacement(id);
        install::set_provider_enabled(id, id, false).unwrap();
        let disabled = registered(id);
        assert!(!disabled.enabled);
        assert_eq!(disabled.providers.get(id), Some(&true));
        assert!(!journal.exists());
        assert!(!backup.exists());
        package(id, "0.2.0", "reinstall").install().unwrap();
        let reinstalled = registered(id);
        assert_eq!(reinstalled.version, "0.2.0");
        assert!(!reinstalled.enabled);
        recover_all().unwrap();
        assert_record(&registered(id), &reinstalled);
    });
}

#[test]
fn committed_residue_is_cleaned_before_direct_uninstall_and_reinstall() {
    crate::test_support::isolated(concat!(module_path!(), "::committed_residue_is_cleaned_before_direct_uninstall_and_reinstall"), || {
        let id = "recovery-remove-committed";
        let (journal, backup) = committed_replacement(id);
        install::uninstall(id).unwrap();
        assert!(!journal.exists());
        assert!(!backup.exists());
        assert!(!install::plugins_dir().join(id).exists());
        assert!(PackRegistry::load_checked().unwrap().packs.iter().all(|pack| pack.id != id));
        package(id, "0.2.0", "reinstall").install().unwrap();
        let reinstalled = registered(id);
        assert_eq!(reinstalled.version, "0.2.0");
        recover_all().unwrap();
        assert_record(&registered(id), &reinstalled);
    });
}

#[test]
fn committed_cleanup_failure_blocks_direct_changes_and_allows_retry_after_repair() {
    crate::test_support::isolated(concat!(module_path!(), "::committed_cleanup_failure_blocks_direct_changes_and_allows_retry_after_repair"), || {
        let changes: [(&str, fn(&str) -> Result<(), String>); 3] = [
            ("pack", |id| install::set_pack_enabled(id, false)),
            ("provider", |id| install::set_provider_enabled(id, id, false)),
            ("uninstall", install::uninstall),
        ];
        for (name, change) in changes {
            let id = format!("recovery-cleanup-failure-{name}");
            let (journal, backup) = committed_replacement(&id);
            let parked = backup.with_file_name(format!(".held-backup-{name}"));
            fs::rename(&backup, &parked).unwrap();
            let obstruction = b"cleanup obstruction";
            fs::write(&backup, obstruction).unwrap();
            let registry = fs::read(install::registry_path()).unwrap();
            let journal_bytes = fs::read(&journal).unwrap();
            let version = install::plugins_dir().join(&id).join("0.1.0/pack.json");
            let candidate = fs::read(&version).unwrap();
            let original = fs::read(parked.join("pack.json")).unwrap();
            for _ in 0..2 {
                assert!(change(&id).is_err());
                assert_eq!(fs::read(install::registry_path()).unwrap(), registry);
                assert_eq!(fs::read(&journal).unwrap(), journal_bytes);
                assert_eq!(fs::read(&version).unwrap(), candidate);
                assert_eq!(fs::read(parked.join("pack.json")).unwrap(), original);
                assert_eq!(fs::read(&backup).unwrap(), obstruction);
            }
            fs::remove_file(&backup).unwrap();
            fs::rename(&parked, &backup).unwrap();
            change(&id).unwrap();
            assert!(!journal.exists());
            assert!(!backup.exists());
            package(&id, "0.2.0", "reinstall after cleanup repair").install().unwrap();
            assert_eq!(registered(&id).version, "0.2.0");
        }
    });
}

#[test]
fn active_pending_transaction_blocks_direct_mutations_and_preserves_activation_read() {
    crate::test_support::isolated(concat!(module_path!(), "::active_pending_transaction_blocks_direct_mutations_and_preserves_activation_read"), || {
        let id = "recovery-active-mutation";
        package(id, "0.1.0", "old").install().unwrap();
        let transaction = package(id, "0.2.0", "pending").install_pending().unwrap();
        let journal = transaction.pending.paths.journal.clone();
        let journal_bytes = fs::read(&journal).unwrap();
        let registry = fs::read(install::registry_path()).unwrap();
        let version = transaction.pending.paths.version.join("pack.json");
        let candidate = fs::read(&version).unwrap();
        assert!(start_error(id).is_none());
        assert!(install::set_pack_enabled(id, false).is_err());
        assert!(install::set_provider_enabled(id, id, false).is_err());
        assert!(install::uninstall(id).is_err());
        assert_eq!(fs::read(install::registry_path()).unwrap(), registry);
        assert_eq!(fs::read(&journal).unwrap(), journal_bytes);
        assert_eq!(fs::read(&version).unwrap(), candidate);
        drop(transaction);
        recover_all().unwrap();
        assert_eq!(registered(id).version, "0.1.0");
    });
}
