//! 安装提交点落盘后才回收旧文件；进程中断留下的 pending 在启动执行体前恢复。
//! 日志只恢复普通安装登记，不能创建或恢复 ZIP 验签见证。

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::super::install::{self, InstalledPack, PackRegistry};

const MAX_JOURNAL_BYTES: usize = 1024 * 1024;
const JOURNAL_PREFIX: &str = ".pending-";
static ACTIVE: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase { Pending, Committed }

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema: u32,
    phase: Phase,
    id: String,
    version: String,
    sha256: String,
    previous: Option<InstalledPack>,
    #[serde(default)]
    target: Option<InstalledPack>,
    ordinal: usize,
    target_existed: bool,
    backup: String,
    staging: String,
}

struct Paths {
    root: PathBuf,
    journal: PathBuf,
    pack: PathBuf,
    version: PathBuf,
    backup: PathBuf,
    staging: PathBuf,
}

struct Active(PathBuf);

impl Active {
    fn acquire(path: &Path) -> Result<Self, String> {
        let mut active = ACTIVE.lock().map_err(|_| "插件安装事务锁不可用")?;
        if !active.insert(path.to_path_buf()) { return Err("该插件已有安装事务，未覆盖原事务".into()); }
        Ok(Self(path.to_path_buf()))
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() { active.remove(&self.0); }
    }
}

pub(super) struct PendingInstall {
    journal: Journal,
    paths: Paths,
    _active: Active,
}

impl PendingInstall {
    pub(super) fn begin(record: &InstalledPack, registry: &PackRegistry, staging: &Path) -> Result<Self, String> {
        let root = root()?;
        let journal_path = journal_path(&root, &record.id)?;
        let active = Active::acquire(&journal_path)?;
        if journal_path.try_exists().map_err(|error| format!("读取插件安装事务失败：{error}"))? {
            let (journal, paths) = read_journal(&root, &journal_path)?;
            if journal.phase == Phase::Pending {
                return Err("该插件有尚未恢复的安装事务，请重启网关完成恢复后重试".into());
            }
            cleanup_committed(&journal, &paths).map_err(|error| format!("上次安装已提交，清理旧备份后才能再次安装：{error}"))?;
        }
        let ordinal = registry.packs.iter().position(|pack| pack.id == record.id).unwrap_or(registry.packs.len());
        let staging = staging.file_name().and_then(|name| name.to_str()).ok_or("插件暂存目录无效")?;
        let mut journal = Journal {
            schema: 2, phase: Phase::Pending, id: record.id.clone(), version: record.version.clone(),
            sha256: record.sha256.clone(), previous: registry.packs.get(ordinal).cloned(), ordinal,
            target: Some(record.clone()),
            target_existed: false, staging: staging.to_owned(),
            backup: format!(".previous-{}-{}", crate::server::logging::now_ms(), super::SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)),
        };
        let paths = journal.paths(&root)?;
        journal.target_existed = directory_exists(&paths.version, &root)?;
        if directory_exists(&paths.backup, &root)? { return Err("插件备份目录已存在，未覆盖旧备份".into()); }
        // 文件先同步，日志再同步；任何正式目录改名都发生在 pending 持久化之后。
        sync_tree(&paths.staging)?;
        journal.save(&paths.journal, true)?;
        Ok(Self { journal, paths, _active: active })
    }

    pub(super) fn replace_files(&self) -> Result<(), String> {
        if !directory_exists(&self.paths.pack, &self.paths.root)? {
            fs::create_dir(&self.paths.pack).map_err(|error| format!("创建插件目录失败：{error}"))?;
            sync_directory(&self.paths.root)?;
        }
        if self.journal.target_existed {
            install::move_dir_retrying(&self.paths.version, &self.paths.backup)
                .map_err(|error| format!("备份旧版本失败：{error}"))?;
            sync_directory(&self.paths.pack)?;
        }
        install::move_dir_retrying(&self.paths.staging, &self.paths.version)
            .map_err(|error| format!("插件文件落盘失败：{error}"))?;
        sync_directory(&self.paths.pack)?;
        sync_directory(self.paths.staging.parent().ok_or("插件暂存目录无效")?)
    }

    pub(super) fn mark_committed(&mut self) -> Result<(), String> {
        let registry = checked_registry(&self.journal)?;
        let target = self.journal.target.as_ref().ok_or("安装日志缺少完整目标登记，未提交事务")?;
        let current = registry.packs.iter().find(|pack| pack.id == self.journal.id);
        if !same_record(current, Some(target))? {
            return Err("当前插件登记与本次安装的完整目标不同，未提交事务并保留现场".into());
        }
        self.journal.phase = Phase::Committed;
        // 若 rename 后的目录同步报错，磁盘可能已经是 committed。调用方必须按磁盘阶段恢复。
        self.journal.save(&self.paths.journal, false)
    }

    pub(super) fn cleanup(self) -> Result<(), String> { cleanup_committed(&self.journal, &self.paths) }

    pub(super) fn version_dir(&self) -> &Path { &self.paths.version }

    pub(super) fn rollback(self) -> Result<(), String> {
        recover_file(&self.paths.root, &self.paths.journal)
    }
}

impl Journal {
    fn paths(&self, root: &Path) -> Result<Paths, String> {
        if !matches!(self.schema, 1 | 2) || !valid_id(&self.id) || !valid_version(&self.version)
            || self.sha256.len() != 64 || !self.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !numbered_name(&self.backup, ".previous-", 2) || !numbered_name(&self.staging, "pack-", 3)
            || self.ordinal > 65536
        { return Err("插件安装恢复日志字段无效，已保留现场".into()); }
        if let Some(previous) = &self.previous {
            if previous.id != self.id || !valid_version(&previous.version) {
                return Err("插件安装恢复日志的原登记无效，已保留现场".into());
            }
            super::provenance::validate_entry_path(&previous.entry)?;
        }
        match (self.schema, self.target.as_ref()) {
            (1, None) => {}
            (2, Some(target)) if target.id == self.id && target.version == self.version && target.sha256 == self.sha256 => {
                super::provenance::validate_entry_path(&target.entry)?;
            }
            _ => return Err("插件安装恢复日志的目标登记无效，已保留现场".into()),
        }
        let pack = root.join(&self.id);
        let paths = Paths {
            root: root.to_path_buf(), journal: journal_path(root, &self.id)?,
            version: pack.join(&self.version), backup: pack.join(&self.backup), pack,
            staging: root.join(".staging").join(&self.staging),
        };
        for directory in [&paths.pack, &paths.version, &paths.backup, &root.join(".staging"), &paths.staging] {
            directory_exists(directory, root)?;
        }
        Ok(paths)
    }

    fn save(&self, path: &Path, create: bool) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| format!("序列化插件安装事务失败：{error}"))?;
        if bytes.len() > MAX_JOURNAL_BYTES { return Err("插件安装事务元数据过大".into()); }
        write_atomic(path, &bytes, create)
    }
}

fn root() -> Result<PathBuf, String> {
    fs::create_dir_all(install::plugins_dir()).map_err(|error| format!("创建插件根目录失败：{error}"))?;
    fs::canonicalize(install::plugins_dir()).map_err(|error| format!("解析插件根目录失败：{error}"))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128
        && id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_version(version: &str) -> bool {
    !version.is_empty() && version.len() <= 128
        && version.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'+'))
        && crate::server::core::update::compare_versions(version, version).is_some()
}

fn numbered_name(name: &str, prefix: &str, count: usize) -> bool {
    let Some(suffix) = name.strip_prefix(prefix) else { return false; };
    let parts: Vec<_> = suffix.split('-').collect();
    name.len() <= 128 && parts.len() == count
        && parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn journal_path(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) { return Err("插件安装事务 id 无效".into()); }
    Ok(root.join(format!("{JOURNAL_PREFIX}{id}.json")))
}

fn directory_exists(path: &Path, root: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            let resolved = fs::canonicalize(path).map_err(|error| format!("解析插件目录失败：{error}"))?;
            if resolved.starts_with(root) { Ok(true) } else { Err("插件目录超出根目录，已拒绝恢复".into()) }
        }
        Ok(_) => Err(format!("插件恢复路径不是普通目录，已保留现场：{}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("读取插件恢复目录失败：{error}")),
    }
}

fn read_journal(root: &Path, path: &Path) -> Result<(Journal, Paths), String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| format!("读取插件安装事务失败：{error}"))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() { return Err("插件安装事务不是普通文件".into()); }
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(|error| format!("读取插件安装事务失败：{error}"))?;
    file.take((MAX_JOURNAL_BYTES + 1) as u64).read_to_end(&mut bytes)
        .map_err(|error| format!("读取插件安装事务失败：{error}"))?;
    if bytes.len() > MAX_JOURNAL_BYTES { return Err("插件安装事务过大，已保留现场".into()); }
    let journal: Journal = super::super::wasm::managed_task::declaration::parse_object(&bytes, MAX_JOURNAL_BYTES)
        .map_err(|_| "插件安装事务格式无效或含重复字段，已保留现场")?;
    let paths = journal.paths(root)?;
    if paths.journal != path { return Err("插件安装事务名称与 id 不符，已保留现场".into()); }
    Ok((journal, paths))
}

fn remove_directory(path: &Path, root: &Path) -> Result<(), String> {
    if directory_exists(path, root)? {
        install::remove_dir_retrying(path).map_err(|error| format!("清理插件事务目录失败：{error}"))?;
        sync_directory(path.parent().ok_or("插件事务目录无效")?)?;
    }
    Ok(())
}

fn restore_files(journal: &Journal, paths: &Paths) -> Result<(), String> {
    if journal.target_existed {
        if directory_exists(&paths.backup, &paths.root)? {
            remove_directory(&paths.version, &paths.root)?;
            install::move_dir_retrying(&paths.backup, &paths.version)
                .map_err(|error| format!("恢复插件旧文件失败，备份已保留：{error}"))?;
            sync_directory(&paths.pack)?;
        } else if !directory_exists(&paths.version, &paths.root)? {
            return Err("插件旧目录与备份均不存在，已保留待恢复登记".into());
        }
        // 备份已改名回原目录后，重复恢复只修登记，不能再次删除刚恢复的旧文件。
    } else {
        remove_directory(&paths.version, &paths.root)?;
    }
    Ok(())
}

fn checked_registry(journal: &Journal) -> Result<PackRegistry, String> {
    let path = install::registry_path();
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.is_file() || metadata.file_type().is_symlink() => {
            return Err("插件登记不是普通文件，已拒绝恢复并保留现场".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("读取插件登记失败，已保留现场：{error}")),
    }
    let registry = PackRegistry::load_checked()?;
    let mut records = registry.packs.iter().filter(|pack| pack.id == journal.id);
    let current = records.next();
    if records.next().is_some() { return Err("同一插件有重复登记，已拒绝恢复并保留现场".into()); }
    let target_matches = match journal.target.as_ref() {
        Some(target) => same_record(current, Some(target))?,
        None => false,
    };
    if target_matches { return Ok(registry); }
    if journal.phase == Phase::Pending && same_record(current, journal.previous.as_ref())? { return Ok(registry); }
    // schema 1 只记录了新版本与归档 SHA，无法证明整个登记仍属于本次安装。
    // pending 且旧登记相同时仍可恢复；候选或 committed 状态不完整时保留现场。
    if journal.schema == 1 {
        return Err("旧格式插件安装日志缺少完整目标登记，无法确认当前登记属于可恢复阶段；已保留现场，请核对登记与备份后恢复".into());
    }
    if journal.phase == Phase::Committed {
        return Err("已提交插件日志的当前登记与完整安装目标不同；已拒绝清理并保留现场".into());
    }
    Err("插件登记已被后续变更，既非原登记也非本次安装目标；已拒绝恢复并保留现场".into())
}

fn same_record(left: Option<&InstalledPack>, right: Option<&InstalledPack>) -> Result<bool, String> {
    let left = serde_json::to_value(left).map_err(|error| format!("比较插件登记失败：{error}"))?;
    let right = serde_json::to_value(right).map_err(|error| format!("比较插件登记失败：{error}"))?;
    Ok(left == right)
}

fn restore_registry(journal: &Journal) -> Result<(), String> {
    // 再读一次以保留文件恢复期间其他插件的登记变更，并复核目标身份。
    let mut registry = checked_registry(journal)?;
    let ordinal = registry.packs.iter().position(|pack| pack.id == journal.id).unwrap_or(journal.ordinal);
    registry.packs.retain(|pack| pack.id != journal.id);
    if let Some(previous) = &journal.previous {
        registry.packs.insert(ordinal.min(registry.packs.len()), previous.clone());
    }
    registry.save().map_err(|error| format!("恢复插件原登记失败：{error}"))
}

fn remove_journal(paths: &Paths) -> Result<(), String> {
    fs::remove_file(&paths.journal).map_err(|error| format!("清理插件安装事务失败：{error}"))?;
    sync_directory(&paths.root)
}

fn cleanup_committed(journal: &Journal, paths: &Paths) -> Result<(), String> {
    checked_registry(journal)?;
    remove_directory(&paths.backup, &paths.root)?;
    remove_directory(&paths.staging, &paths.root)?;
    remove_journal(paths)
}

fn recover_file(root: &Path, path: &Path) -> Result<(), String> {
    let (journal, paths) = read_journal(root, path)?;
    // 任何目录变更前先确认登记可读且仍属于本事务，过期日志不能回滚后来的同 ID 安装。
    checked_registry(&journal)?;
    // 包 JSON、摘要和日志都不能恢复进程内可信见证。
    super::provenance::begin_change(&journal.id);
    if journal.phase == Phase::Committed {
        // 上次提交可能在目录 sync 时返回错误；先补同步，再安全清理备份。
        sync_directory(&paths.root)?;
        return cleanup_committed(&journal, &paths);
    }
    restore_files(&journal, &paths)?;
    restore_registry(&journal)?;
    remove_directory(&paths.staging, root)?;
    remove_journal(&paths)
}

pub(in crate::server::core::plugin_host) fn recover(id: &str) -> Result<(), String> {
    let root = root()?;
    let path = journal_path(&root, id)?;
    let _active = Active::acquire(&path)?;
    if !path.try_exists().map_err(|error| format!("读取插件安装事务失败：{error}"))? { return Ok(()); }
    recover_file(&root, &path)
}

pub(in crate::server::core::plugin_host) fn recover_all() -> Result<(), String> {
    let root = root()?;
    let entries = fs::read_dir(&root).map_err(|error| format!("读取插件事务目录失败：{error}"))?;
    let mut failures = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取插件安装事务失败：{error}"))?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_prefix(JOURNAL_PREFIX)).and_then(|name| name.strip_suffix(".json")) else { continue; };
        if let Err(error) = recover(id) { failures.push(format!("{id}：{error}")); }
    }
    if failures.is_empty() { Ok(()) } else { Err(failures.join("；")) }
}

pub(in crate::server::core::plugin_host) fn start_error(id: &str) -> Option<String> {
    let check = || -> Result<(), String> {
        let root = root()?;
        let path = journal_path(&root, id)?;
        if ACTIVE.lock().map_err(|_| "插件安装事务锁不可用")?.contains(&path) { return Ok(()); }
        if !path.try_exists().map_err(|error| format!("读取插件安装事务失败：{error}"))? { return Ok(()); }
        let (journal, _) = read_journal(&root, &path)?;
        if journal.phase == Phase::Pending { return Err("插件有未提交的安装，恢复尚未完成；请重启网关重试".into()); }
        Ok(())
    };
    check().err()
}

/// 调用方持有变更锁，在停止宿主和修改包文件或登记前完成上次提交的清理。
/// pending 事务必须先恢复，committed 清理失败则保留可用版本并允许原操作重试。
pub(in crate::server::core::plugin_host) fn check_mutation(id: &str) -> Result<(), String> {
    let root = root()?;
    let path = journal_path(&root, id)?;
    let _active = Active::acquire(&path)?;
    if !path.try_exists().map_err(|error| format!("读取插件安装事务失败：{error}"))? { return Ok(()); }
    let (journal, paths) = read_journal(&root, &path)?;
    if journal.phase == Phase::Pending {
        return Err("插件安装事务未恢复，拒绝修改；请重启网关恢复后重试".into());
    }
    sync_directory(&root)?;
    cleanup_committed(&journal, &paths)
        .map_err(|error| format!("插件安装已提交，旧备份暂未清理，未执行本次变更；请解除文件占用或修复目录权限后重试：{error}"))
}

pub(in crate::server::core::plugin_host) fn write_atomic(path: &Path, bytes: &[u8], create: bool) -> Result<(), String> {
    let parent = path.parent().ok_or("插件事务文件路径无效")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|error| format!("创建插件事务临时文件失败：{error}"))?;
    temporary.write_all(bytes).and_then(|()| temporary.as_file().sync_all())
        .map_err(|error| format!("同步插件事务文件失败：{error}"))?;
    if create {
        temporary.persist_noclobber(path).map_err(|error| format!("保存插件安装事务失败：{error}"))?;
    } else {
        temporary.persist(path).map_err(|error| format!("替换插件事务文件失败：{error}"))?;
    }
    sync_directory(parent)
}

fn sync_tree(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| format!("读取插件暂存文件失败：{error}"))?;
    if metadata.file_type().is_symlink() { return Err("插件暂存目录含链接，已拒绝安装".into()); }
    if metadata.is_file() {
        return fs::OpenOptions::new().write(true).open(path).and_then(|file| file.sync_all())
            .map_err(|error| format!("同步插件文件失败：{error}"));
    }
    if !metadata.is_dir() { return Err("插件暂存文件类型无效".into()); }
    for entry in fs::read_dir(path).map_err(|error| format!("读取插件暂存目录失败：{error}"))? {
        sync_tree(&entry.map_err(|error| format!("读取插件暂存文件失败：{error}"))?.path())?;
    }
    sync_directory(path)
}

fn sync_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    File::open(path).and_then(|file| file.sync_all()).map_err(|error| format!("同步插件目录失败：{error}"))?;
    // Windows 标准库未提供目录 FlushFileBuffers；文件内容已同步且同卷改名对进程中断原子可见。
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests;
