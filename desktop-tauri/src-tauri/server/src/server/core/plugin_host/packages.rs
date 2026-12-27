//! 包在停止旧宿主之前完成解包与验签；登记失败时恢复同版本重装的原目录。

pub(super) mod provenance;
pub(super) mod recovery;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use agent2api_provider_protocol as proto;

use super::install::{self, InstalledPack, PackInstallSource, PackRegistry, PackSummary, SignatureState};

// 安装与下载共用有限的 ZIP 硬上限；解压总量与文件数仍由 install 独立限制。
pub(crate) const MAX_PACK_BYTES: usize = 24 * 1024 * 1024;

static SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub(super) fn ensure_entry_executable(path: &Path) -> Result<(), String> {
    let metadata = std::fs::metadata(path).map_err(|error| format!("读取插件入口失败：{error}"))?;
    if !metadata.is_file() { return Err("插件入口不是普通文件".into()); }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        if mode & 0o100 == 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o100))
                .map_err(|error| format!("设置插件入口执行权限失败：{error}"))?;
        }
    }
    Ok(())
}

pub struct PreparedPack {
    staging: PathBuf,
    manifest: proto::PackManifest,
    entry: String,
    sha256: String,
    signed: bool,
    artifact: Option<Arc<provenance::VerifiedArtifact>>,
    source: Option<PackInstallSource>,
}

impl Drop for PreparedPack {
    fn drop(&mut self) {
        if self.staging.exists() {
            let _ = std::fs::remove_dir_all(&self.staging);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PrepareFailure {
    /// 签名缺失、算法不支持、公钥不在信任列表或签名与内容不匹配。
    Signature(String),
    /// 解包、清单、版本、权限或托管来源等非签名类安全/兼容性校验失败。
    Validation(String),
}

impl PrepareFailure {
    pub(super) fn into_message(self) -> String {
        match self {
            Self::Signature(message) | Self::Validation(message) => message,
        }
    }
}

pub fn prepare(
    bytes: &[u8],
    expected_id: Option<&str>,
    expected_version: Option<&str>,
    require_signed: bool,
) -> Result<PreparedPack, String> {
    prepare_detailed(bytes, expected_id, expected_version, require_signed)
        .map_err(PrepareFailure::into_message)
}

pub(super) fn prepare_detailed(
    bytes: &[u8],
    expected_id: Option<&str>,
    expected_version: Option<&str>,
    require_signed: bool,
) -> Result<PreparedPack, PrepareFailure> {
    if bytes.is_empty() || bytes.len() > MAX_PACK_BYTES {
        return Err(PrepareFailure::Validation(format!(
            "插件包必须为非空且不超过 {} MiB 的 zip",
            MAX_PACK_BYTES / (1024 * 1024)
        )));
    }
    let staging = install::plugins_dir().join(".staging").join(format!(
        "pack-{}-{}-{}",
        std::process::id(),
        crate::server::logging::now_ms(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(&staging)
        .map_err(|error| PrepareFailure::Validation(format!("创建临时目录失败：{error}")))?;
    let prepared: Result<PreparedPack, PrepareFailure> = (|| {
        let extracted = install::extract_zip(bytes, &staging).map_err(PrepareFailure::Validation)?;
        let manifest = extracted.manifest().map_err(PrepareFailure::Validation)?;
        install::validate_manifest(&manifest, proto::PROTOCOL_VERSION)
            .map_err(PrepareFailure::Validation)?;
        if manifest.id == super::script::HOST_ID || super::script::is_package(&manifest.id) {
            return Err(PrepareFailure::Validation(
                "该插件标识保留给脚本运行环境，不能安装为原生插件".to_string(),
            ));
        }
        let is_wasm = extracted
            .validate(&staging, &manifest)
            .map_err(PrepareFailure::Validation)?;
        if manifest.id.is_empty() || manifest.id.len() > 128
            || !manifest
                .id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(PrepareFailure::Validation(
                "插件包 id 只能包含小写字母、数字和连字符".to_string(),
            ));
        }
        if manifest.version.is_empty() || manifest.version.len() > 128
            || !manifest
                .version
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'+'))
            || crate::server::core::update::compare_versions(&manifest.version, &manifest.version)
                .is_none()
        {
            return Err(PrepareFailure::Validation(
                "插件包版本号不是合法的语义化版本".to_string(),
            ));
        }
        if expected_id.is_some_and(|id| id != manifest.id)
            || expected_version.is_some_and(|version| version != manifest.version)
        {
            return Err(PrepareFailure::Validation(
                "下载包的 id 或版本与所选发行版不一致，已拒绝安装".to_string(),
            ));
        }
        let target = install::target_for_manifest(&manifest, &super::host_target())
            .ok_or_else(|| PrepareFailure::Validation("插件包没有为当前平台提供入口".to_string()))?;
        let entry = install::entry_for_target(&manifest, &target)
            .ok_or_else(|| PrepareFailure::Validation(format!("插件包没有为当前平台（{target}）提供入口")))?;
        if !staging.join(&entry).is_file() {
            return Err(PrepareFailure::Validation(format!("包里的入口二进制不存在：{entry}")));
        }
        let signature = extracted.signature(&manifest, &target).map_err(|_| {
            PrepareFailure::Signature(
                "签名算法不受支持、公钥不在信任列表或签名与包内容不匹配".to_string(),
            )
        })?;
        if require_signed && signature != SignatureState::Verified {
            return Err(PrepareFailure::Signature(
                "此下载方式只接受通过可信签名校验的插件包；未签名包请从原来源下载后手动安装"
                    .to_string(),
            ));
        }
        if !is_wasm {
            ensure_entry_executable(&staging.join(&entry)).map_err(PrepareFailure::Validation)?;
        }
        let artifact = provenance::VerifiedArtifact::from_prepared(
            extracted, &manifest, &entry, &target, signature, &staging,
        )
        .map_err(PrepareFailure::Validation)?;
        Ok(PreparedPack {
            staging: staging.clone(),
            manifest,
            entry,
            sha256: install::sha256_hex(bytes),
            signed: signature.is_signed(),
            artifact,
            source: None,
        })
    })();
    if prepared.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    prepared
}

impl PreparedPack {
    pub fn id(&self) -> &str { &self.manifest.id }
    pub fn name(&self) -> &str { super::pack_view::display_name(&self.manifest.name) }
    pub fn version(&self) -> &str { &self.manifest.version }
    pub fn sha256(&self) -> &str { &self.sha256 }
    pub fn signed(&self) -> bool { self.signed }
    pub fn homepage(&self) -> Option<String> { self.manifest.homepage.clone() }
    pub fn providers(&self) -> &[proto::PackProvider] { &self.manifest.providers }

    pub fn with_source(mut self, source: PackInstallSource) -> Self {
        self.source = Some(source);
        self
    }

    pub fn description(&self) -> String {
        std::fs::read_to_string(self.staging.join("pack.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value["description"].as_str().map(str::to_string))
            .unwrap_or_default()
    }

    pub fn wasm_permissions(&self) -> (Vec<String>, Vec<String>, bool) {
        match super::wasm::manifest::read(&self.staging, &self.manifest) {
            Ok(Some(options)) => (
                options.manifest.origins,
                options.manifest.requires,
                options.manifest.verified,
            ),
            _ => (Vec::new(), Vec::new(), false),
        }
    }

    pub(crate) fn preview(&self) -> serde_json::Value {
        let registry = PackRegistry::load();
        let previous = registry.packs.iter().find(|pack| pack.id == self.manifest.id);
        let record = self.record(&registry);
        let (origins, requires, verified) = self.wasm_permissions();
        serde_json::json!({
            "id": self.manifest.id,
            "name": super::pack_view::display_name(&self.manifest.name),
            "version": self.manifest.version,
            "signed": self.signed,
            "sha256": self.sha256,
            "previousVersion": previous.map(|pack| &pack.version),
            "enabled": record.enabled,
            "providers": self.manifest.providers,
            "origins": origins,
            "requires": requires,
            "verified": verified,
        })
    }

    pub(super) fn record(&self, registry: &PackRegistry) -> InstalledPack {
        let previous = registry.packs.iter().find(|pack| pack.id == self.manifest.id);
        let providers = self.manifest.providers.iter().map(|provider| {
            let id = provider.id.0.clone();
            let enabled = previous.and_then(|pack| pack.providers.get(&id)).copied()
                .or_else(|| registry.packs.iter().find_map(|pack| {
                    pack.manifest_providers.iter().any(|provider| provider.id.as_str() == id)
                        .then(|| pack.enabled && pack.providers.get(&id).copied().unwrap_or(true))
                }))
                .unwrap_or(provider.default_enabled);
            (id, enabled)
        }).collect();
        let source = self.source.clone().or_else(|| {
            if self.signed {
                Some(PackInstallSource::Official)
            } else {
                Some(PackInstallSource::Local)
            }
        });
        let mut pack = InstalledPack {
            id: self.manifest.id.clone(), version: self.manifest.version.clone(),
            enabled: previous.map(|pack| pack.enabled).unwrap_or(true)
                && self.manifest.providers.iter().any(|provider|
                    !crate::server::core::providers::availability::is_suspended(provider.id.as_str())),
            providers,
            entry: self.entry.clone(), sha256: self.sha256.clone(), signed: self.signed,
            installed_at: crate::server::logging::now_ms(),
            manifest_providers: self.manifest.providers.clone(),
            source,
        };
        pack.normalize_single_provider();
        pack
    }

    pub fn install(self) -> Result<PackSummary, String> {
        let transaction = self.install_pending()?;
        let id = transaction.id.clone();
        transaction.commit()?;
        install::list_packs().into_iter().find(|pack| pack.id == id)
            .ok_or_else(|| "安装后读不到注册表条目".to_string())
    }

    pub(super) fn install_pending(self) -> Result<InstalledTransaction, String> {
        self.install_pending_inner(None)
    }

    pub(super) fn install_pending_changed(self, change: provenance::FileChange) -> Result<InstalledTransaction, String> {
        self.install_pending_inner(Some(change))
    }

    fn install_pending_inner(self, change: Option<provenance::FileChange>) -> Result<InstalledTransaction, String> {
        recovery::check_mutation(&self.manifest.id)?;
        let mut registry = PackRegistry::load_checked()?;
        if registry.packs.iter().filter(|pack| pack.id == self.manifest.id).count() > 1 {
            return Err(format!("注册表含有重复的插件登记：{}，未开始安装", self.manifest.id));
        }
        if super::wasm::manifest::is_wasm(&self.manifest) {
            let replacement = self.record(&registry);
            if let Some(other) = registry.packs.iter().find(|pack| pack.id != self.manifest.id
                && super::support::installed_state(pack) == super::PackSupportState::Supported
                && !super::ownership::replaces_legacy(&replacement, pack, true) && pack.manifest_providers.iter()
                    .any(|provider| self.manifest.providers.iter().any(|item| item.id == provider.id))) {
                return Err(format!("该提供商已由独立插件「{}」接管，请先卸载对应插件", other.id));
            }
        }
        if let Some(provider) = self.manifest.providers.iter()
            .find(|provider| super::script::package_for_provider(provider.id.as_str()).is_some()) {
            return Err(format!("提供商 {} 已由脚本插件接管，请先停用对应脚本插件", provider.id));
        }
        let record = self.record(&registry);
        if let Some(previous) = registry.packs.iter().find(|pack| pack.id == self.manifest.id) {
            let existing_source = previous.effective_source();
            let incoming_source = record.effective_source();
            if matches!(existing_source, PackInstallSource::Official)
                && !matches!(incoming_source, PackInstallSource::Official | PackInstallSource::Local)
            {
                return Err("该插件已由官方来源安装，不能从第三方来源覆盖更新；如需更换来源请先卸载原插件".to_string());
            }
            if !matches!(incoming_source, PackInstallSource::Local)
                && !matches!(existing_source, PackInstallSource::Local)
                && !existing_source.same_origin(&incoming_source)
            {
                return Err("该插件已由其他来源安装，不能跨来源直接覆盖；如需更换来源请先卸载原插件".to_string());
            }
        }
        // 准备失败不撤销；开始目录/登记变更前再次核对原ZIP事实，并永久关闭旧代次。
        if let Some(artifact) = &self.artifact { artifact.recheck(&self.staging)?; }
        let change = change.unwrap_or_else(|| provenance::begin_file_change(&self.manifest.id));
        let ordinal = registry.packs.iter().position(|pack| pack.id == record.id).unwrap_or(registry.packs.len());
        let mut witness = self.artifact.as_ref().and_then(|artifact| provenance::begin_install(artifact.clone(), &record, ordinal, &change));
        let pending = recovery::PendingInstall::begin(&record, &registry, &self.staging)?;
        if let Err(error) = pending.replace_files() {
            pending.rollback().map_err(|restore| format!("{error}；恢复插件安装事务失败：{restore}"))?;
            return Err(error);
        }
        match registry.packs.iter_mut().find(|pack| pack.id == record.id) {
            Some(slot) => *slot = record.clone(),
            None => registry.packs.push(record.clone()),
        }
        let save = provenance::begin_registry_save(&registry, Some(&self.manifest.id));
        let save = match registry.save_with_witness(save) {
            Ok(save) => save,
            Err(error) => {
                pending.rollback().map_err(|restore| format!("保存插件登记失败：{error}；恢复安装事务失败：{restore}"))?;
                return Err(error);
            }
        };
        if let Some(witness) = &mut witness { witness.saved_by(&save); }
        Ok(InstalledTransaction {
            id: self.manifest.id.clone(), record, pending, witness, change,
        })
    }
}

pub(super) struct InstalledTransaction {
    id: String,
    record: InstalledPack,
    pending: recovery::PendingInstall,
    witness: Option<provenance::PendingInstall>,
    change: provenance::FileChange,
}

impl InstalledTransaction {
    pub(super) fn record(&self) -> &InstalledPack { &self.record }

    pub(super) fn take_start_source(&mut self) -> Option<provenance::StartSource> {
        self.witness.as_mut()?.take_start_source(self.pending.version_dir())
    }

    pub(super) fn accept_start(&mut self, receipt: provenance::StartReceipt) -> Result<(), &'static str> {
        self.witness.as_mut().ok_or("本次安装没有可信启动来源")?.accept_start(receipt)
    }

    pub fn commit(mut self) -> Result<(), String> {
        self.pending.mark_committed()?;
        if let Some(witness) = self.witness { witness.commit(self.pending.version_dir(), &mut self.change); }
        if let Err(error) = self.pending.cleanup() {
            crate::server::logging::log("[Plugin]", &format!("插件安装已提交，临时备份清理待重试：{error}"));
        }
        Ok(())
    }

    pub fn rollback(self) -> Result<(), String> {
        self.pending.rollback()
    }
}
