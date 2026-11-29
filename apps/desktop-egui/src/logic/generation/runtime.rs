//! H3 运行时 / 权重仓库（P5b）：目录布局、回执校验、安装计划与 too-core CLI 桥。
//!
//! 规范来源：
//! - `packages/generation/runtime-installer.ts`（`H3RuntimeCatalog`、回执、下载分片、
//!   解压/依赖/校验阶段、`status()` 的 `instdBytes` 计算）；
//! - `packages/generation/model-repository.ts`（`H3ModelCatalog`、`trusted()`、
//!   `licenseAccepted()`、`status()` 的 `installedBytes` 截断）；
//! - `packages/generation/setup.ts`（`refresh()` 的 state/stage/progress 组合）；
//! - `config/h3-runtime.json` / `config/h3-models.json`（编译期内嵌，打包后无需仓库 `config/`）。
//!
//! # P5b 边界
//!
//! - **状态检查是真实的**：读真实目录/回执/文件大小与许可回执，不联网。
//! - **安装动作后置**：只产出 [`H3InstallPlan`]（下载/解压/依赖/校验步骤 + too-core 参数），
//!   `install()` 明确报 [`CODE_H3_INSTALL_DEFERRED`]；下载/解压/解压后的 Python 校验
//!   留给后续版本（可复用 [`TooCoreBridge`] / `CliTooCore`）。
//! - 不 spawn 任何子进程（`CliTooCore::run` 只有在后续安装动作真正执行时才会被调用）。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::logic::generation::job::is_iso_datetime;
use crate::logic::generation::project::H3Variant;
use crate::logic::generation::{
    is_identifier, is_relative_file, within, GenerationError, GenerationPaths,
    CODE_H3_INSTALL_DEFERRED, DEFAULT_ENDPOINT,
};
use crate::logic::store::contracts::now_iso;

/// 运行时/模型 catalog 只支持 schemaVersion 1。
pub const CATALOG_SCHEMA_VERSION: u8 = 1;
/// 安装 ComfyUI 运行时至少需要的可用空间（`runtime-installer.ts:162`）。
pub const RUNTIME_MIN_FREE_BYTES: u64 = 12 * 1024 * 1024 * 1024;
/// 模型仓库额外保留空间（`model-repository.ts:131` 的 2 GiB）。
pub const MODEL_RESERVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// 引擎安装目录里的清单文件名（`runtime-installer.ts:199`）。
pub const ENGINE_MANIFEST_FILE: &str = "engine.json";
/// 引擎安装回执文件名（`runtime-installer.ts:200`）。
pub const ENGINE_RECEIPT_FILE: &str = "runtime-receipt.json";
/// 模型配置回执文件名主体（`model-repository.ts:63`）。
pub const MODEL_RECEIPT_SUFFIX: &str = ".json";

/// 运行时归档分片（`h3RuntimeCatalogSchema.archive.chunks[]`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3ArchiveChunk {
    /// 起始偏移。
    pub offset: u64,
    /// 分片字节数。
    pub bytes: u64,
    /// 分片 SHA-256。
    pub sha256: String,
}

/// 运行时归档（`h3RuntimeCatalogSchema.archive`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3RuntimeArchive {
    /// 下载文件名。
    pub file_name: String,
    /// 总字节数。
    pub bytes: u64,
    /// 镜像地址（https）。
    pub urls: Vec<String>,
    /// 校验分片。
    pub chunks: Vec<H3ArchiveChunk>,
}

/// 运行时核心（`h3RuntimeCatalogSchema.core`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3RuntimeCore {
    /// 下载文件名。
    pub file_name: String,
    /// 字节数。
    pub bytes: u64,
    /// SHA-256。
    pub sha256: String,
    /// 解压后的顶层目录。
    pub directory: String,
    /// 镜像地址（https）。
    pub urls: Vec<String>,
}

/// ComfyUI 运行时目录清单（`h3RuntimeCatalogSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3RuntimeCatalog {
    /// 固定 1。
    pub schema_version: u8,
    /// 引擎 id（`comfyui-0.34.0-win-cu130`）。
    pub id: String,
    /// 展示名。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 平台（只支持 `win32-x64-nvidia`）。
    pub platform: String,
    /// 独立 CUDA 运行时归档。
    pub archive: H3RuntimeArchive,
    /// ComfyUI 核心 zip。
    pub core: H3RuntimeCore,
    /// 引擎目录内的 Python 相对路径。
    pub python: String,
    /// 引擎目录内的 uv 相对路径。
    pub uv: String,
    /// 引擎目录内的 ComfyUI 入口相对路径。
    pub main: String,
    /// 生成包 id。
    pub package_id: String,
    /// pip 镜像。
    pub python_indexes: Vec<String>,
}

impl H3RuntimeCatalog {
    /// 校验（`h3RuntimeCatalogSchema` 的字段约束 + superRefine）。
    pub fn validate(&self) -> Result<(), GenerationError> {
        if self.schema_version != CATALOG_SCHEMA_VERSION {
            return Err(GenerationError::invalid("H3 运行时清单版本不支持"));
        }
        if !is_identifier(&self.id) {
            return Err(GenerationError::invalid("H3 运行时 id 不合法"));
        }
        require_len(&self.name, "H3 运行时名称", 1, 120)?;
        require_len(&self.version, "H3 运行时版本", 1, 50)?;
        if self.platform != "win32-x64-nvidia" {
            return Err(GenerationError::invalid("H3 运行时平台不受支持"));
        }
        validate_file_name(&self.archive.file_name, "运行时归档文件名")?;
        if self.archive.bytes == 0 {
            return Err(GenerationError::invalid("运行时归档字节数需为正数"));
        }
        if self.archive.urls.is_empty() || self.archive.urls.len() > 5 {
            return Err(GenerationError::invalid("运行时归档需要 1–5 个下载地址"));
        }
        for url in &self.archive.urls {
            require_https(url, "运行时归档地址")?;
        }
        if self.archive.chunks.is_empty() || self.archive.chunks.len() > 20 {
            return Err(GenerationError::invalid("运行时校验分片需要 1–20 个"));
        }
        let mut offset = 0u64;
        for chunk in &self.archive.chunks {
            if chunk.offset != offset || chunk.bytes == 0 {
                return Err(GenerationError::invalid(
                    "运行时校验分片必须连续且从 0 开始",
                ));
            }
            require_sha256(&chunk.sha256, "运行时校验分片")?;
            offset = offset
                .checked_add(chunk.bytes)
                .ok_or_else(|| GenerationError::invalid("运行时校验分片大小溢出"))?;
        }
        if offset != self.archive.bytes {
            return Err(GenerationError::invalid("运行时校验分片大小与归档不一致"));
        }
        validate_file_name(&self.core.file_name, "ComfyUI 核心文件名")?;
        if self.core.bytes == 0 {
            return Err(GenerationError::invalid("ComfyUI 核心字节数需为正数"));
        }
        require_sha256(&self.core.sha256, "ComfyUI 核心")?;
        if self.core.directory.is_empty()
            || self.core.directory.len() > 120
            || !self
                .core
                .directory
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(GenerationError::invalid("ComfyUI 核心目录名不合法"));
        }
        if self.core.urls.is_empty() || self.core.urls.len() > 5 {
            return Err(GenerationError::invalid("ComfyUI 核心需要 1–5 个下载地址"));
        }
        for url in &self.core.urls {
            require_https(url, "ComfyUI 核心地址")?;
        }
        for (value, what) in [
            (&self.python, "python"),
            (&self.uv, "uv"),
            (&self.main, "main"),
        ] {
            if !is_relative_file(value) {
                return Err(GenerationError::invalid(format!(
                    "{what} 必须是引擎目录内的相对路径"
                )));
            }
        }
        if !is_identifier(&self.package_id) {
            return Err(GenerationError::invalid("生成包 id 不合法"));
        }
        if self.python_indexes.is_empty() || self.python_indexes.len() > 5 {
            return Err(GenerationError::invalid("pip 镜像需要 1–5 个"));
        }
        for index in &self.python_indexes {
            require_https(index, "pip 镜像")?;
        }
        Ok(())
    }
}

/// 模型文件（`h3ModelCatalogSchema.artifacts[]`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3ModelArtifact {
    /// 文件 id（identifier）。
    pub id: String,
    /// 共享权重仓库内的相对路径。
    pub path: String,
    /// 字节数。
    pub bytes: u64,
    /// SHA-256。
    pub sha256: String,
    /// 镜像地址（https）。
    pub urls: Vec<String>,
}

/// 模型配置（`h3ModelCatalogSchema.profiles[]`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3ModelProfile {
    /// 配置 id（identifier）。
    pub id: String,
    /// 展示名。
    pub name: String,
    /// 能力。
    pub variant: H3Variant,
    /// 引用的文件 id。
    pub artifact_ids: Vec<String>,
}

/// H3 权重仓库清单（`h3ModelCatalogSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3ModelCatalog {
    /// 固定 1。
    pub schema_version: u8,
    /// 仓库名。
    pub repository: String,
    /// 许可名。
    pub license: String,
    /// 文件清单。
    pub artifacts: Vec<H3ModelArtifact>,
    /// 模型配置。
    pub profiles: Vec<H3ModelProfile>,
}

impl H3ModelCatalog {
    /// 校验（`h3ModelCatalogSchema` 的字段约束 + superRefine）。
    pub fn validate(&self) -> Result<(), GenerationError> {
        if self.schema_version != CATALOG_SCHEMA_VERSION {
            return Err(GenerationError::invalid("H3 模型清单版本不支持"));
        }
        require_len(&self.repository, "H3 仓库名", 1, 200)?;
        require_len(&self.license, "H3 许可名", 1, 200)?;
        if self.artifacts.is_empty() || self.artifacts.len() > 100 {
            return Err(GenerationError::invalid("H3 模型文件需要 1–100 个"));
        }
        if self.profiles.is_empty() || self.profiles.len() > 20 {
            return Err(GenerationError::invalid("H3 模型配置需要 1–20 个"));
        }
        let mut ids = std::collections::HashSet::new();
        let mut paths = std::collections::HashSet::new();
        for artifact in &self.artifacts {
            if !is_identifier(&artifact.id) {
                return Err(GenerationError::invalid("H3 模型文件 id 不合法"));
            }
            if !is_relative_file(&artifact.path) {
                return Err(GenerationError::invalid("模型路径必须是仓库内的相对路径"));
            }
            if artifact.path.len() > 300 {
                return Err(GenerationError::invalid("模型路径过长"));
            }
            if artifact.bytes == 0 {
                return Err(GenerationError::invalid("模型文件字节数需为正数"));
            }
            require_sha256(&artifact.sha256, "模型文件")?;
            if artifact.urls.is_empty() || artifact.urls.len() > 5 {
                return Err(GenerationError::invalid("模型文件需要 1–5 个下载地址"));
            }
            for url in &artifact.urls {
                require_https(url, "模型文件地址")?;
            }
            if !ids.insert(artifact.id.as_str()) {
                return Err(GenerationError::invalid("H3 模型文件 ID 重复"));
            }
            if !paths.insert(artifact.path.to_ascii_lowercase()) {
                return Err(GenerationError::invalid("H3 模型目标路径重复"));
            }
        }
        let mut profiles = std::collections::HashSet::new();
        for profile in &self.profiles {
            if !is_identifier(&profile.id) {
                return Err(GenerationError::invalid("H3 模型配置 id 不合法"));
            }
            require_len(&profile.name, "H3 模型配置名称", 1, 100)?;
            if !profiles.insert(profile.id.as_str()) {
                return Err(GenerationError::invalid("H3 模型配置 ID 重复"));
            }
            if profile.artifact_ids.is_empty() || profile.artifact_ids.len() > 20 {
                return Err(GenerationError::invalid("H3 模型配置需要 1–20 个文件"));
            }
            for id in &profile.artifact_ids {
                if !ids.contains(id.as_str()) {
                    return Err(GenerationError::invalid(format!(
                        "H3 模型配置引用了不存在的文件 {id}"
                    )));
                }
            }
        }
        Ok(())
    }

    /// 按 id 找配置（附完整文件列表）。
    pub fn profile(&self, id: &str) -> Result<H3ModelProfileFiles<'_>, GenerationError> {
        let profile = self
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .ok_or_else(|| GenerationError::invalid(format!("未知的 H3 模型配置 {id}")))?;
        let artifacts = profile
            .artifact_ids
            .iter()
            .filter_map(|artifact_id| {
                self.artifacts
                    .iter()
                    .find(|artifact| &artifact.id == artifact_id)
            })
            .collect::<Vec<_>>();
        let bytes = artifacts.iter().map(|artifact| artifact.bytes).sum();
        Ok(H3ModelProfileFiles {
            profile,
            artifacts,
            bytes,
        })
    }

    /// 按能力找配置。
    pub fn profile_for(&self, variant: H3Variant) -> Option<&H3ModelProfile> {
        self.profiles
            .iter()
            .find(|profile| profile.variant == variant)
    }
}

/// 模型配置 + 它引用的完整文件（`model-repository.ts` 的 `profile()`）。
#[derive(Debug, Clone, PartialEq)]
pub struct H3ModelProfileFiles<'a> {
    /// 配置。
    pub profile: &'a H3ModelProfile,
    /// 文件。
    pub artifacts: Vec<&'a H3ModelArtifact>,
    /// 总字节数。
    pub bytes: u64,
}

/// 编译期内嵌的运行时清单（`config/h3-runtime.json`）。
pub fn h3_runtime_catalog() -> &'static H3RuntimeCatalog {
    static CATALOG: OnceLock<H3RuntimeCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let raw = include_str!("../../../../../config/h3-runtime.json");
        let catalog: H3RuntimeCatalog =
            serde_json::from_str(raw).expect("config/h3-runtime.json 必须可解析");
        catalog
            .validate()
            .expect("config/h3-runtime.json 必须通过校验");
        catalog
    })
}

/// 编译期内嵌的权重仓库清单（`config/h3-models.json`）。
pub fn h3_model_catalog() -> &'static H3ModelCatalog {
    static CATALOG: OnceLock<H3ModelCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let raw = include_str!("../../../../../config/h3-models.json");
        let catalog: H3ModelCatalog =
            serde_json::from_str(raw).expect("config/h3-models.json 必须可解析");
        catalog
            .validate()
            .expect("config/h3-models.json 必须通过校验");
        catalog
    })
}

/// 引擎安装状态（`runtime-installer.ts:98-108`）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    /// 是否就绪（回执 + python/main 存在）。
    pub ready: bool,
    /// 是否正在安装（P5b 恒为 false）。
    pub installing: bool,
    /// 引擎 id。
    pub engine_id: String,
    /// 名称。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 已安装/已下载字节。
    pub installed_bytes: u64,
    /// 总字节。
    pub total_bytes: u64,
}

/// 模型配置状态（`H3ModelProfileStatus`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProfileStatus {
    /// 配置 id。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 能力。
    pub variant: H3Variant,
    /// 是否就绪。
    pub ready: bool,
    /// 已安装字节。
    pub installed_bytes: u64,
    /// 总字节。
    pub total_bytes: u64,
}

/// H3 安装状态（`H3SetupStatus`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct H3SetupStatus {
    /// 状态。
    pub state: H3SetupState,
    /// 阶段文案。
    pub stage: String,
    /// 进度 0–1。
    pub progress: f64,
    /// 已安装字节。
    pub completed_bytes: u64,
    /// 总字节。
    pub total_bytes: u64,
    /// 引擎是否就绪。
    pub engine_ready: bool,
    /// 引擎名。
    pub engine_name: String,
    /// 是否已接受许可。
    pub license_accepted: bool,
    /// 许可名。
    pub license_name: String,
    /// 正在安装的配置。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
    /// 各配置状态。
    pub profiles: Vec<ModelProfileStatus>,
    /// 错误文案。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 安装状态机（`H3SetupStatus['state']`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum H3SetupState {
    /// 尚未安装。
    Missing,
    /// 部分安装。
    Partial,
    /// 安装中。
    Installing,
    /// 就绪。
    Ready,
    /// 失败。
    Failed,
    /// 已取消。
    Cancelled,
}

/// H3 运行时状态（`H3RuntimeStatus`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct H3RuntimeStatus {
    /// 状态。
    pub status: H3RuntimeState,
    /// 标题。
    pub label: String,
    /// 详情。
    pub detail: String,
    /// 环回地址。
    pub endpoint: String,
    /// 当前生成包 id。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_package_id: Option<String>,
    /// 已安装的生成包。
    pub packages: Vec<GenerationPackageInfo>,
    /// 安装状态。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<H3SetupStatus>,
}

/// 运行时状态枚举（`H3RuntimeStatus['status']`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum H3RuntimeState {
    /// 未安装/未选择。
    Missing,
    /// 已安装但引擎未启动。
    Stopped,
    /// 就绪。
    Ready,
    /// 正在生成。
    Busy,
    /// 错误。
    Error,
}

/// 已安装生成包信息（`GenerationPackageInfo`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationPackageInfo {
    /// 包 id。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 模型。
    pub model: String,
    /// 支持的能力。
    pub variants: Vec<H3Variant>,
    /// 是否当前启用。
    pub active: bool,
}

impl Default for H3RuntimeStatus {
    fn default() -> Self {
        Self::missing()
    }
}

impl H3RuntimeStatus {
    /// `service.ts:14` 的缺省状态。
    pub fn missing() -> Self {
        Self {
            status: H3RuntimeState::Missing,
            label: "正在检查 H3 生成环境".to_string(),
            detail: "画布可以离线编辑和保存。".to_string(),
            endpoint: DEFAULT_ENDPOINT.to_string(),
            active_package_id: None,
            packages: Vec::new(),
            setup: None,
        }
    }
}

/// 引擎安装回执（`runtime-installer.ts:36`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineReceipt {
    /// 固定 1。
    pub schema_version: u8,
    /// 引擎 id。
    pub engine_id: String,
    /// 版本。
    pub version: String,
    /// 安装时间。
    pub installed_at: String,
    /// 运行时归档。
    pub archive: EngineReceiptArchive,
    /// 核心。
    pub core: EngineReceiptCore,
}

/// 回执里的运行时归档。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineReceiptArchive {
    /// 字节数。
    pub bytes: u64,
    /// 分片。
    pub chunks: Vec<H3ArchiveChunk>,
}

/// 回执里的核心。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineReceiptCore {
    /// 字节数。
    pub bytes: u64,
    /// SHA-256。
    pub sha256: String,
}

/// 模型配置回执（`model-repository.ts:29`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReceipt {
    /// 固定 1。
    pub schema_version: u8,
    /// 配置 id。
    pub profile_id: String,
    /// 校验时间。
    pub verified_at: String,
    /// 文件。
    pub artifacts: Vec<ModelReceiptArtifact>,
}

/// 回执里的模型文件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReceiptArtifact {
    /// 文件 id。
    pub id: String,
    /// 相对路径。
    pub path: String,
    /// 字节数。
    pub bytes: u64,
    /// SHA-256。
    pub sha256: String,
}

/// 许可接受回执（`model-repository.ts:30`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseAcceptance {
    /// 固定 1。
    pub schema_version: u8,
    /// 许可名。
    pub license: String,
    /// 接受时间。
    pub accepted_at: String,
}

/// H3 运行时 + 权重仓库的只读状态视图。
#[derive(Debug, Clone, PartialEq)]
pub struct H3Installation {
    paths: GenerationPaths,
    runtime: H3RuntimeCatalog,
    models: H3ModelCatalog,
}

impl H3Installation {
    /// 显式目录清单。
    pub fn new(
        paths: GenerationPaths,
        runtime: H3RuntimeCatalog,
        models: H3ModelCatalog,
    ) -> Result<Self, GenerationError> {
        runtime.validate()?;
        models.validate()?;
        if runtime.id.is_empty() {
            return Err(GenerationError::invalid("H3 运行时 id 不能为空"));
        }
        Ok(Self {
            paths,
            runtime,
            models,
        })
    }

    /// 使用编译期内嵌的 `config/h3-*.json`。
    pub fn from_embedded(paths: GenerationPaths) -> Self {
        Self::new(
            paths,
            h3_runtime_catalog().clone(),
            h3_model_catalog().clone(),
        )
        .expect("config/h3-*.json 必须通过校验")
    }

    /// 生成数据目录。
    pub fn paths(&self) -> &GenerationPaths {
        &self.paths
    }

    /// 运行时清单。
    pub fn runtime_catalog(&self) -> &H3RuntimeCatalog {
        &self.runtime
    }

    /// 权重仓库清单。
    pub fn model_catalog(&self) -> &H3ModelCatalog {
        &self.models
    }

    /// 生成包 id（`h3-runtime.json.packageId`）。
    pub fn package_id(&self) -> &str {
        &self.runtime.package_id
    }

    /// 引擎状态（真实读取回执与文件；不联网）。
    pub fn engine_status(&self) -> EngineStatus {
        let ready = self.engine_ready();
        let installed_bytes = if ready {
            self.runtime.archive.bytes + self.runtime.core.bytes
        } else {
            let archive_partial = self
                .paths
                .downloads()
                .join(format!("{}.partial", self.runtime.archive.file_name));
            let core_partial = self
                .paths
                .downloads()
                .join(format!("{}.partial", self.runtime.core.file_name));
            partial_size(&archive_partial, self.runtime.archive.bytes)
                + partial_size(&core_partial, self.runtime.core.bytes)
        };
        EngineStatus {
            ready,
            installing: false,
            engine_id: self.runtime.id.clone(),
            name: self.runtime.name.clone(),
            version: self.runtime.version.clone(),
            installed_bytes,
            total_bytes: self.runtime.archive.bytes + self.runtime.core.bytes,
        }
    }

    fn engine_ready(&self) -> bool {
        let Ok(raw) = std::fs::read_to_string(self.paths.engine_receipt(&self.runtime.id)) else {
            return false;
        };
        let Ok(receipt) = serde_json::from_str::<EngineReceipt>(&raw) else {
            return false;
        };
        if receipt.schema_version != CATALOG_SCHEMA_VERSION
            || receipt.engine_id != self.runtime.id
            || receipt.version != self.runtime.version
        {
            return false;
        }
        let engine_root = self.paths.engine_root(&self.runtime.id);
        let Ok(python) = within(&engine_root, &self.runtime.python) else {
            return false;
        };
        let Ok(main) = within(&engine_root, &self.runtime.main) else {
            return false;
        };
        python.is_file() && main.is_file()
    }

    /// 某个模型配置的状态（`model-repository.ts:109-116`）。
    pub fn model_status(&self, profile_id: &str) -> Result<ModelProfileStatus, GenerationError> {
        let profile = self.models.profile(profile_id)?;
        let ready = self.trusted(&profile);
        let installed_bytes = profile
            .artifacts
            .iter()
            .map(|artifact| {
                let Ok(target) = within(&self.paths.models(), &artifact.path) else {
                    return 0;
                };
                std::fs::metadata(target)
                    .map(|metadata| metadata.len().min(artifact.bytes))
                    .unwrap_or(0)
            })
            .sum();
        Ok(ModelProfileStatus {
            id: profile.profile.id.clone(),
            name: profile.profile.name.clone(),
            variant: profile.profile.variant,
            ready,
            installed_bytes,
            total_bytes: profile.bytes,
        })
    }

    fn trusted(&self, files: &H3ModelProfileFiles<'_>) -> bool {
        let Ok(raw) = std::fs::read_to_string(self.paths.model_receipt(&files.profile.id)) else {
            return false;
        };
        let Ok(receipt) = serde_json::from_str::<ModelReceipt>(&raw) else {
            return false;
        };
        if receipt.schema_version != CATALOG_SCHEMA_VERSION
            || receipt.profile_id != files.profile.id
        {
            return false;
        }
        files.artifacts.iter().all(|artifact| {
            let Some(saved) = receipt
                .artifacts
                .iter()
                .find(|saved| saved.id == artifact.id)
            else {
                return false;
            };
            if saved.path != artifact.path
                || saved.bytes != artifact.bytes
                || saved.sha256 != artifact.sha256
            {
                return false;
            }
            let Ok(target) = within(&self.paths.models(), &artifact.path) else {
                return false;
            };
            std::fs::metadata(target).is_ok_and(|metadata| metadata.len() == artifact.bytes)
        })
    }

    /// 是否已接受许可（`model-repository.ts:66-71`）。
    pub fn license_accepted(&self) -> bool {
        let Ok(raw) = std::fs::read_to_string(self.paths.license_receipt()) else {
            return false;
        };
        let Ok(receipt) = serde_json::from_str::<LicenseAcceptance>(&raw) else {
            return false;
        };
        receipt.schema_version == CATALOG_SCHEMA_VERSION
            && receipt.license == self.models.license
            && is_iso_datetime(&receipt.accepted_at)
    }

    /// 所有模型配置的状态。
    pub fn profiles(&self) -> Vec<ModelProfileStatus> {
        self.models
            .profiles
            .iter()
            .filter_map(|profile| self.model_status(&profile.id).ok())
            .collect()
    }

    /// 按能力找配置状态。
    pub fn profile_for(&self, variant: H3Variant) -> Option<ModelProfileStatus> {
        self.models
            .profile_for(variant)
            .and_then(|profile| self.model_status(&profile.id).ok())
    }

    /// `setup.ts:26-41` 的 `refresh()`：组合引擎/模型/许可的安装状态。
    pub fn setup_status(&self) -> H3SetupStatus {
        let engine = self.engine_status();
        let license_accepted = self.license_accepted();
        let profiles = self.profiles();
        let any_models = profiles.iter().any(|profile| profile.ready);
        let components_ready = engine.ready && any_models;
        let ready = components_ready && license_accepted;
        let completed_bytes = engine.installed_bytes
            + profiles
                .iter()
                .map(|profile| profile.installed_bytes)
                .max()
                .unwrap_or(0);
        let total_bytes = engine.total_bytes
            + profiles
                .iter()
                .map(|profile| profile.total_bytes)
                .max()
                .unwrap_or(0);
        let (state, stage) = if ready {
            (H3SetupState::Ready, "本地生成组件已就绪")
        } else if components_ready {
            (H3SetupState::Partial, "请阅读并接受 MiniMax H3 社区许可")
        } else if engine.ready {
            (H3SetupState::Partial, "请选择并安装一种 H3 模型")
        } else if completed_bytes > 0 {
            (H3SetupState::Partial, "安装尚未完成，可继续下载")
        } else {
            (H3SetupState::Missing, "尚未安装本地生成组件")
        };
        H3SetupStatus {
            state,
            stage: stage.to_string(),
            progress: if total_bytes > 0 {
                completed_bytes as f64 / total_bytes as f64
            } else {
                0.0
            },
            completed_bytes,
            total_bytes,
            engine_ready: engine.ready,
            engine_name: engine.name,
            license_accepted,
            license_name: self.models.license.clone(),
            active_profile_id: None,
            profiles,
            error: None,
        }
    }

    /// 生成安装计划（只算步骤，不下载；`runtime-installer.ts` / `model-repository.ts` 的
    /// 下载/解压/依赖/校验路径）。
    pub fn install_plan(&self, profile_id: &str) -> Result<H3InstallPlan, GenerationError> {
        let profile = self.models.profile(profile_id)?;
        let engine = self.engine_status();
        let downloads = self.paths.downloads();
        let engine_root = self.paths.engine_root(&self.runtime.id);
        let staging = self
            .paths
            .engines()
            .join(format!(".{}.staging", self.runtime.id));
        let mut steps = Vec::new();
        if !engine.ready {
            let archive_target = downloads.join(&self.runtime.archive.file_name);
            steps.push(H3InstallStep {
                kind: H3InstallStepKind::DownloadRuntime,
                detail: "下载 ComfyUI CUDA 运行时".into(),
                target: archive_target.clone(),
                bytes: self.runtime.archive.bytes,
                args: download_args(&DownloadRequest {
                    out: archive_target.clone(),
                    bytes: self.runtime.archive.bytes,
                    sha256: None,
                    urls: self.runtime.archive.urls.clone(),
                }),
            });
            steps.push(H3InstallStep {
                kind: H3InstallStepKind::Verify,
                detail: "校验运行时分片".into(),
                target: archive_target,
                bytes: self.runtime.archive.bytes,
                args: Vec::new(),
            });
            let core_target = downloads.join(&self.runtime.core.file_name);
            steps.push(H3InstallStep {
                kind: H3InstallStepKind::DownloadCore,
                detail: "下载 ComfyUI 核心".into(),
                target: core_target.clone(),
                bytes: self.runtime.core.bytes,
                args: download_args(&DownloadRequest {
                    out: core_target.clone(),
                    bytes: self.runtime.core.bytes,
                    sha256: Some(self.runtime.core.sha256.clone()),
                    urls: self.runtime.core.urls.clone(),
                }),
            });
            steps.push(H3InstallStep {
                kind: H3InstallStepKind::Extract,
                detail: "解压独立 CUDA 运行时到 staging".into(),
                target: staging.clone(),
                bytes: self.runtime.archive.bytes,
                args: extract_args(&downloads.join(&self.runtime.archive.file_name), &staging),
            });
            steps.push(H3InstallStep {
                kind: H3InstallStepKind::InstallDependencies,
                detail: "更新 ComfyUI 0.34.0 依赖".into(),
                target: engine_root.clone(),
                bytes: 0,
                args: vec![
                    within(&staging, &self.runtime.uv)
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                    "pip".into(),
                    "install".into(),
                    "--python".into(),
                    within(&staging, &self.runtime.python)
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                    "--index-url".into(),
                    self.runtime
                        .python_indexes
                        .first()
                        .cloned()
                        .unwrap_or_default(),
                    "--requirements".into(),
                    within(&staging, &self.runtime.main)
                        .ok()
                        .and_then(|path| path.parent().map(|root| root.join("requirements.txt")))
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                ],
            });
            steps.push(H3InstallStep {
                kind: H3InstallStepKind::Validate,
                detail: "验证 CUDA、PyTorch 与 H3 原生节点".into(),
                target: staging,
                bytes: 0,
                args: Vec::new(),
            });
        }
        for artifact in &profile.artifacts {
            let target = within(&self.paths.models(), &artifact.path)?;
            steps.push(H3InstallStep {
                kind: H3InstallStepKind::DownloadModel,
                detail: format!("下载模型文件 {}", artifact.id),
                target: target.clone(),
                bytes: artifact.bytes,
                args: download_args(&DownloadRequest {
                    out: target,
                    bytes: artifact.bytes,
                    sha256: Some(artifact.sha256.clone()),
                    urls: artifact.urls.clone(),
                }),
            });
        }
        let total_bytes = self.runtime.archive.bytes + self.runtime.core.bytes + profile.bytes;
        Ok(H3InstallPlan {
            profile_id: profile.profile.id.clone(),
            steps,
            total_bytes,
            deferred: true,
        })
    }

    /// 安装动作（P5b 只产出计划；执行留给后续版本）。
    pub fn install(
        &self,
        _profile_id: &str,
        _accepted_license: bool,
    ) -> Result<(), GenerationError> {
        Err(GenerationError::new(
            CODE_H3_INSTALL_DEFERRED,
            "P5b 只生成 H3 安装计划，下载/解压执行留给后续版本",
        ))
    }

    /// 写许可接受回执（与 `model-repository.ts:73-77` 相同结构；原子改名）。
    ///
    /// 供 `generation.license.accept` 之类的显式用户动作调用；安装仍后置。
    pub fn accept_license(&self) -> Result<(), GenerationError> {
        std::fs::create_dir_all(self.paths.receipts()).map_err(GenerationError::io)?;
        let target = self.paths.license_receipt();
        let partial = target.with_extension("json.partial");
        let acceptance = LicenseAcceptance {
            schema_version: CATALOG_SCHEMA_VERSION,
            license: self.models.license.clone(),
            accepted_at: now_iso(),
        };
        let json = serde_json::to_string_pretty(&acceptance)
            .map_err(|error| GenerationError::invalid(error.to_string()))?;
        std::fs::write(&partial, json).map_err(GenerationError::io)?;
        std::fs::rename(&partial, &target).map_err(GenerationError::io)?;
        Ok(())
    }
}

/// 安装步骤类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum H3InstallStepKind {
    /// 下载运行时归档。
    DownloadRuntime,
    /// 下载 ComfyUI 核心。
    DownloadCore,
    /// 校验归档/分片。
    Verify,
    /// 解压运行时。
    Extract,
    /// 安装 Python 依赖。
    InstallDependencies,
    /// 验证 CUDA/PyTorch/H3 节点。
    Validate,
    /// 下载模型文件。
    DownloadModel,
}

/// 安装计划里的一步（含可直接交给 [`CliTooCore`] 的参数）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct H3InstallStep {
    /// 步骤类型。
    pub kind: H3InstallStepKind,
    /// 用户可见描述。
    pub detail: String,
    /// 目标文件/目录。
    pub target: PathBuf,
    /// 字节数（下载步骤）。
    pub bytes: u64,
    /// too-core 子命令参数（不含可执行文件）。
    pub args: Vec<String>,
}

/// 安装计划（P5b 只产出计划，`deferred = true`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct H3InstallPlan {
    /// 模型配置 id。
    pub profile_id: String,
    /// 步骤。
    pub steps: Vec<H3InstallStep>,
    /// 总字节。
    pub total_bytes: u64,
    /// 执行动作是否后置（恒为 `true`）。
    pub deferred: bool,
}

/// `too-core download` 请求（`native/too-core/README.md:19-30`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRequest {
    /// 目标文件。
    pub out: PathBuf,
    /// 期望字节。
    pub bytes: u64,
    /// 期望 SHA-256（运行时归档按分片校验，可为空）。
    pub sha256: Option<String>,
    /// 镜像地址。
    pub urls: Vec<String>,
}

/// `too-core verify` 请求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyRequest {
    /// 文件。
    pub file: PathBuf,
    /// 期望字节。
    pub bytes: u64,
    /// 期望 SHA-256。
    pub sha256: String,
}

/// too-core 下载参数（不含可执行文件；安装动作执行时交给 [`CliTooCore`]）。
pub fn download_args(request: &DownloadRequest) -> Vec<String> {
    let mut args = vec![
        "download".to_string(),
        "--out".to_string(),
        request.out.display().to_string(),
        "--bytes".to_string(),
        request.bytes.to_string(),
    ];
    if let Some(sha256) = &request.sha256 {
        args.push("--sha256".to_string());
        args.push(sha256.clone());
    }
    for url in &request.urls {
        args.push("--url".to_string());
        args.push(url.clone());
    }
    args
}

/// too-core 校验参数。
pub fn verify_args(request: &VerifyRequest) -> Vec<String> {
    vec![
        "verify".to_string(),
        "--file".to_string(),
        request.file.display().to_string(),
        "--bytes".to_string(),
        request.bytes.to_string(),
        "--sha256".to_string(),
        request.sha256.clone(),
    ]
}

/// too-core 解压参数。
pub fn extract_args(archive: &Path, into: &Path) -> Vec<String> {
    vec![
        "extract".to_string(),
        "--archive".to_string(),
        archive.display().to_string(),
        "--into".to_string(),
        into.display().to_string(),
    ]
}

/// too-core CLI 桥（`native/too-core/README.md`）。
pub trait TooCoreBridge {
    /// 可执行文件。
    fn executable(&self) -> &Path;
    /// 断点续传下载 + 校验 + 原子改名。
    fn download(&self, request: &DownloadRequest) -> Result<Value, GenerationError>;
    /// 安全解压。
    fn extract(&self, archive: &Path, into: &Path) -> Result<Value, GenerationError>;
    /// 校验文件大小/SHA-256。
    fn verify(&self, request: &VerifyRequest) -> Result<Value, GenerationError>;
}

/// `too-core.exe` 的进程桥（NDJSON 结果行解析与 README 契约一致）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliTooCore {
    executable: PathBuf,
}

impl CliTooCore {
    /// 指定可执行文件。
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
        }
    }

    /// 查找 `too-core.exe`：`TOO_CORE_EXE` 覆盖 → 开发态
    /// `native/too-core/target/release/too-core.exe` → 打包态 `可执行文件目录/resources/too-core/too-core.exe`。
    pub fn discover() -> Self {
        if let Some(path) = std::env::var_os("TOO_CORE_EXE").filter(|value| !value.is_empty()) {
            return Self::new(PathBuf::from(path));
        }
        if let Some(root) = crate::logic::repo_root() {
            let development = root.join("native/too-core/target/release/too-core.exe");
            if development.is_file() {
                return Self::new(development);
            }
        }
        let exe = crate::logic::current_exe();
        let bundled = exe
            .parent()
            .map(|parent| parent.join("resources/too-core/too-core.exe"))
            .unwrap_or_else(|| PathBuf::from("too-core.exe"));
        Self::new(bundled)
    }

    /// 运行一个子命令并解析最后一行 NDJSON。
    pub fn run(&self, args: &[String]) -> Result<Value, GenerationError> {
        let output = Command::new(&self.executable)
            .args(args)
            .output()
            .map_err(|error| GenerationError::io(format!("无法启动 too-core：{error}")))?;
        let text = String::from_utf8_lossy(&output.stdout);
        parse_ndjson_result(&text).ok_or_else(|| {
            let tail = String::from_utf8_lossy(&output.stderr);
            GenerationError::engine(format!(
                "too-core 没有返回结果：{}",
                tail.lines().last().unwrap_or("")
            ))
        })?
    }
}

impl TooCoreBridge for CliTooCore {
    fn executable(&self) -> &Path {
        &self.executable
    }

    fn download(&self, request: &DownloadRequest) -> Result<Value, GenerationError> {
        self.run(&download_args(request))
    }

    fn extract(&self, archive: &Path, into: &Path) -> Result<Value, GenerationError> {
        self.run(&extract_args(archive, into))
    }

    fn verify(&self, request: &VerifyRequest) -> Result<Value, GenerationError> {
        self.run(&verify_args(request))
    }
}

/// 解析 too-core 的 NDJSON 结果行（成功返回 `data`，失败返回契约错误）。
///
/// 返回 `None` 表示输出里没有结果行（调用方按进程失败处理）。
pub(crate) fn parse_ndjson_result(output: &str) -> Option<Result<Value, GenerationError>> {
    let line = output
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))?;
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("ok") == Some(&Value::Bool(true)) {
        return Some(Ok(value.get("data").cloned().unwrap_or(Value::Null)));
    }
    let error = value.get("error");
    let code = error
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("error");
    let message = error
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("本地组件处理失败");
    Some(Err(GenerationError::new(code, message)))
}

fn partial_size(path: &Path, expected: u64) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len().min(expected))
        .unwrap_or(0)
}

fn require_len(value: &str, what: &str, min: usize, max: usize) -> Result<(), GenerationError> {
    let length = value.chars().count();
    if (min..=max).contains(&length) {
        Ok(())
    } else {
        Err(GenerationError::invalid(format!(
            "{what} 长度需在 {min}–{max} 之间"
        )))
    }
}

fn require_https(value: &str, what: &str) -> Result<(), GenerationError> {
    if value.starts_with("https://") && value.len() > 8 {
        Ok(())
    } else {
        Err(GenerationError::invalid(format!(
            "{what} 必须是无凭据的 https 地址"
        )))
    }
}

fn require_sha256(value: &str, what: &str) -> Result<(), GenerationError> {
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(GenerationError::invalid(format!("{what}的 SHA-256 不合法")))
    }
}

fn validate_file_name(value: &str, what: &str) -> Result<(), GenerationError> {
    if !value.is_empty()
        && value.len() <= 120
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        Ok(())
    } else {
        Err(GenerationError::invalid(format!("{what}不合法")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "generation-runtime-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 测试用小模型清单：结构与真实清单一致，但文件只有 KB 级。
    ///
    /// 真实 H3 权重是几十 GB；若测试按清单大小造文件，一次 `cargo test` 会写出
    /// ~79 GB（实测），在 CI runner（14 GB SSD）上直接 ENOSPC。清单只影响
    /// 「按字节数校验是否就绪」的逻辑，用 KB 级大小即可完整覆盖。
    fn small_models_catalog() -> H3ModelCatalog {
        let sha = |byte: char| byte.to_string().repeat(64);
        let artifacts = vec![
            H3ModelArtifact {
                id: "weights-a".into(),
                path: "weights/a.bin".into(),
                bytes: 1024,
                sha256: sha('a'),
                urls: vec!["https://example.com/a.bin".into()],
            },
            H3ModelArtifact {
                id: "weights-b".into(),
                path: "weights/b.bin".into(),
                bytes: 2048,
                sha256: sha('b'),
                urls: vec!["https://example.com/b.bin".into()],
            },
        ];
        let profile = |id: &str, name: &str, variant: H3Variant| H3ModelProfile {
            id: id.into(),
            name: name.into(),
            variant,
            artifact_ids: vec!["weights-a".into(), "weights-b".into()],
        };
        H3ModelCatalog {
            schema_version: 1,
            repository: "test/models".into(),
            license: "测试许可（仅单测）".into(),
            artifacts,
            profiles: vec![
                profile("fl2va-int8", "测试 FL2VA", H3Variant::Fl2va),
                profile("ref2va-int8", "测试 REF2VA", H3Variant::Ref2va),
            ],
        }
    }

    fn make_installation(root: &Path) -> H3Installation {
        // 用真实引擎清单 + 测试用小模型清单：避免按几十 GB 的真实大小造文件。
        let base = H3Installation::from_embedded(GenerationPaths::new(root));
        H3Installation::new(
            base.paths().clone(),
            base.runtime_catalog().clone(),
            small_models_catalog(),
        )
        .unwrap()
    }

    fn write_engine_receipt(installation: &H3Installation) {
        let runtime = installation.runtime_catalog();
        let root = installation.paths().engine_root(&runtime.id);
        let python = within(&root, &runtime.python).unwrap();
        let main = within(&root, &runtime.main).unwrap();
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::create_dir_all(main.parent().unwrap()).unwrap();
        std::fs::write(&python, b"python").unwrap();
        std::fs::write(&main, b"main").unwrap();
        let receipt = serde_json::json!({
            "schemaVersion": 1,
            "engineId": runtime.id,
            "version": runtime.version,
            "installedAt": "2026-11-28T10:00:00.000Z",
            "archive": { "bytes": runtime.archive.bytes, "chunks": runtime.archive.chunks },
            "core": { "bytes": runtime.core.bytes, "sha256": runtime.core.sha256 }
        });
        std::fs::write(
            installation.paths().engine_receipt(&runtime.id),
            serde_json::to_vec(&receipt).unwrap(),
        )
        .unwrap();
    }

    fn write_model(installation: &H3Installation, profile_id: &str, sizes: &[u64]) {
        std::fs::create_dir_all(installation.paths().receipts()).unwrap();
        let catalog = installation.model_catalog();
        let profile = catalog.profile(profile_id).unwrap();
        let receipt = serde_json::json!({
            "schemaVersion": 1,
            "profileId": profile_id,
            "verifiedAt": "2026-11-28T10:00:00.000Z",
            "artifacts": profile.artifacts.iter().map(|artifact| serde_json::json!({
                "id": artifact.id, "path": artifact.path, "bytes": artifact.bytes, "sha256": artifact.sha256
            })).collect::<Vec<_>>()
        });
        std::fs::write(
            installation.paths().model_receipt(profile_id),
            serde_json::to_vec(&receipt).unwrap(),
        )
        .unwrap();
        for (artifact, size) in profile.artifacts.iter().zip(sizes) {
            let target = within(&installation.paths().models(), &artifact.path).unwrap();
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            // 测试清单的字节数是 KB 级，直接按大小造文件即可（不要用真实清单的几十 GB）。
            let file = std::fs::File::create(&target).unwrap();
            file.set_len(*size).unwrap();
        }
    }

    fn accept_license(installation: &H3Installation) {
        installation.accept_license().unwrap();
    }

    #[test]
    fn embedded_catalogs_are_valid_and_match_ts_config() {
        let runtime = h3_runtime_catalog();
        assert_eq!(runtime.id, "comfyui-0.34.0-win-cu130");
        assert_eq!(runtime.package_id, "minimax-h3-native");
        assert!(runtime.python.ends_with("python.exe"));
        assert!(
            runtime.archive.chunks.iter().map(|c| c.bytes).sum::<u64>() == runtime.archive.bytes
        );

        let models = h3_model_catalog();
        assert_eq!(models.profiles.len(), 2);
        assert_eq!(models.artifacts.len(), 5);
        let fl2va = models.profile("fl2va-int8").unwrap();
        assert_eq!(fl2va.profile.variant, H3Variant::Fl2va);
        assert_eq!(fl2va.artifacts.len(), 4);
        assert!(fl2va.bytes > 0);
        assert!(models.profile("ref2va-int8").is_ok());
        assert!(models.profile("missing").is_err());
    }

    #[test]
    fn engine_status_reads_receipt_and_files() {
        let root = temp_dir("engine");
        let installation = make_installation(&root);
        let status = installation.engine_status();
        assert!(!status.ready);
        assert_eq!(status.installed_bytes, 0);
        assert_eq!(
            status.total_bytes,
            installation.runtime_catalog().archive.bytes
                + installation.runtime_catalog().core.bytes
        );

        write_engine_receipt(&installation);
        let status = installation.engine_status();
        assert!(status.ready);
        assert_eq!(status.installed_bytes, status.total_bytes);
        assert_eq!(status.engine_id, installation.runtime_catalog().id);

        // 引擎文件缺失 → 回到未就绪。
        let main = within(
            &installation
                .paths()
                .engine_root(&installation.runtime_catalog().id),
            &installation.runtime_catalog().main,
        )
        .unwrap();
        std::fs::remove_file(main).unwrap();
        assert!(!installation.engine_status().ready);
    }

    #[test]
    fn partial_downloads_count_toward_progress() {
        let root = temp_dir("partial");
        let installation = make_installation(&root);
        let runtime = installation.runtime_catalog();
        std::fs::create_dir_all(installation.paths().downloads()).unwrap();
        std::fs::write(
            installation
                .paths()
                .downloads()
                .join(format!("{}.partial", runtime.archive.file_name)),
            vec![0u8; 1024],
        )
        .unwrap();
        std::fs::write(
            installation
                .paths()
                .downloads()
                .join(format!("{}.partial", runtime.core.file_name)),
            vec![0u8; 512],
        )
        .unwrap();
        let status = installation.engine_status();
        assert!(!status.ready);
        assert_eq!(status.installed_bytes, 1536);
        let setup = installation.setup_status();
        assert_eq!(setup.state, H3SetupState::Partial);
        assert!(setup.progress > 0.0);
        assert_eq!(setup.stage, "安装尚未完成，可继续下载");
    }

    #[test]
    fn model_status_and_license_combine_into_setup_state() {
        let root = temp_dir("setup");
        let installation = make_installation(&root);
        let profiles = installation.profiles();
        assert_eq!(profiles.len(), 2);
        assert!(profiles.iter().all(|profile| !profile.ready));
        assert_eq!(installation.setup_status().state, H3SetupState::Missing);

        write_engine_receipt(&installation);
        let setup = installation.setup_status();
        assert_eq!(setup.state, H3SetupState::Partial);
        assert!(setup.engine_ready);
        assert_eq!(setup.stage, "请选择并安装一种 H3 模型");

        let catalog = installation.model_catalog();
        let profile = catalog.profile("fl2va-int8").unwrap();
        let sizes = profile
            .artifacts
            .iter()
            .map(|artifact| artifact.bytes)
            .collect::<Vec<_>>();
        write_model(&installation, "fl2va-int8", &sizes);
        let status = installation.model_status("fl2va-int8").unwrap();
        assert!(status.ready);
        assert_eq!(status.installed_bytes, profile.bytes);
        let setup = installation.setup_status();
        assert_eq!(setup.state, H3SetupState::Partial);
        assert_eq!(setup.stage, "请阅读并接受 MiniMax H3 社区许可");
        assert!(!setup.license_accepted);

        accept_license(&installation);
        assert!(installation.license_accepted());
        let setup = installation.setup_status();
        assert_eq!(setup.state, H3SetupState::Ready);
        assert_eq!(setup.stage, "本地生成组件已就绪");
        assert!((setup.progress - 1.0).abs() < f64::EPSILON);
        assert_eq!(setup.profiles.len(), 2);
        assert_eq!(setup.license_name, catalog.license);
        assert!(setup.error.is_none());
    }

    #[test]
    fn model_receipt_size_mismatch_is_not_trusted() {
        let root = temp_dir("model-size");
        let installation = make_installation(&root);
        let catalog = installation.model_catalog();
        let profile = catalog.profile("ref2va-int8").unwrap();
        let sizes = profile
            .artifacts
            .iter()
            .map(|artifact| artifact.bytes - 1)
            .collect::<Vec<_>>();
        write_model(&installation, "ref2va-int8", &sizes);
        let status = installation.model_status("ref2va-int8").unwrap();
        assert!(!status.ready);
        assert!(status.installed_bytes > 0);
    }

    #[test]
    fn install_plan_matches_catalog_and_is_deferred() {
        let root = temp_dir("plan");
        let installation = make_installation(&root);
        let plan = installation.install_plan("fl2va-int8").unwrap();
        assert!(plan.deferred);
        assert_eq!(plan.profile_id, "fl2va-int8");
        let kinds = plan.steps.iter().map(|step| step.kind).collect::<Vec<_>>();
        assert!(kinds.contains(&H3InstallStepKind::DownloadRuntime));
        assert!(kinds.contains(&H3InstallStepKind::DownloadCore));
        assert!(kinds.contains(&H3InstallStepKind::Extract));
        assert!(kinds.contains(&H3InstallStepKind::InstallDependencies));
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == H3InstallStepKind::DownloadModel)
                .count(),
            installation
                .model_catalog()
                .profile("fl2va-int8")
                .unwrap()
                .artifacts
                .len()
        );
        let runtime = installation.runtime_catalog();
        let download = plan
            .steps
            .iter()
            .find(|step| step.kind == H3InstallStepKind::DownloadRuntime)
            .unwrap();
        assert!(download.args.contains(&"--url".to_string()));
        assert!(download.args.contains(&runtime.archive.urls[0]));
        assert_eq!(download.bytes, runtime.archive.bytes);
        assert!(download.target.ends_with(&runtime.archive.file_name));
        assert_eq!(
            plan.total_bytes,
            runtime.archive.bytes
                + runtime.core.bytes
                + installation
                    .model_catalog()
                    .profile("fl2va-int8")
                    .unwrap()
                    .bytes
        );
        assert_eq!(
            installation.install("fl2va-int8", true).unwrap_err().code,
            CODE_H3_INSTALL_DEFERRED
        );
    }

    #[test]
    fn cli_bridge_builds_too_core_arguments() {
        let executable = CliTooCore::new("too-core.exe");
        assert_eq!(executable.executable(), Path::new("too-core.exe"));
        let request = DownloadRequest {
            out: PathBuf::from("model.safetensors"),
            bytes: 10,
            sha256: Some("a".repeat(64)),
            urls: vec![
                "https://example.com/a".into(),
                "https://example.com/b".into(),
            ],
        };
        let args = download_args(&request);
        assert_eq!(args[0], "download");
        assert_eq!(args.iter().filter(|arg| *arg == "--url").count(), 2);
        assert!(args.contains(&"a".repeat(64)));
        let verify = verify_args(&VerifyRequest {
            file: PathBuf::from("model.safetensors"),
            bytes: 10,
            sha256: "b".repeat(64),
        });
        assert_eq!(verify[0], "verify");
        assert_eq!(
            extract_args(Path::new("runtime.7z"), Path::new("staging"))[0],
            "extract"
        );
    }

    #[test]
    fn ndjson_result_parsing() {
        let ok = parse_ndjson_result(
            "{\"progress\":{\"completedBytes\":1}}\n{\"ok\":true,\"op\":\"download\",\"data\":{\"bytes\":3}}\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(ok["bytes"], 3);
        let error = parse_ndjson_result(
            "{\"ok\":false,\"op\":\"download\",\"error\":{\"code\":\"checksum_mismatch\",\"message\":\"文件校验不一致\"}}\n",
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(error.code, "checksum_mismatch");
        assert_eq!(error.message, "文件校验不一致");
        assert!(parse_ndjson_result("not json").is_none());
    }

    #[test]
    fn catalogs_reject_bad_licenses_and_relative_paths() {
        let mut runtime = h3_runtime_catalog().clone();
        runtime.archive.chunks[1].offset += 1;
        assert!(runtime.validate().is_err());

        let mut runtime = h3_runtime_catalog().clone();
        runtime.python = "../python.exe".into();
        assert!(runtime.validate().is_err());

        let mut models = h3_model_catalog().clone();
        models.profiles[0].artifact_ids.push("missing".into());
        assert!(models.validate().is_err());

        let mut models = h3_model_catalog().clone();
        models.artifacts[0].path = "C:\\models\\x.safetensors".into();
        assert!(models.validate().is_err());

        let mut models = h3_model_catalog().clone();
        models.artifacts[0].urls = vec!["http://example.com/x".into()];
        assert!(models.validate().is_err());
    }

    #[test]
    fn within_rejects_traversal() {
        let root = Path::new("C:\\root");
        assert!(within(root, "models/a.bin").is_ok());
        assert!(within(root, "../a.bin").is_err());
        assert!(within(root, "C:\\a.bin").is_err());
        assert!(within(root, "").is_err());
        assert!(within(root, "./a.bin").is_err());
        assert!(is_relative_file("diffusion_models/a.safetensors"));
        assert!(!is_relative_file("..\\a"));
    }
}

