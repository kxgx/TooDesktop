//! ComfyUI 生成后端（P5b）：环回 HTTP 协议 + 生成包/引擎清单 + 任务轮询。
//!
//! 规范来源：`packages/integrations/comfyui-generation.ts`（412 行）与
//! `packages/generation/comfy-workflow.ts`。这一层用 `std::net::TcpStream` 手写
//! HTTP/1.1（只允许环回地址），不引入 tokio/reqwest，默认测试用同进程假服务器。
//!
//! # P5b 边界（明确未做）
//!
//! - **不启动/监督 ComfyUI 进程**：`EngineManifest` 的 `python`/`main` 只做存在性检查；
//!   引擎需由外部启动。默认 [`ComfyUIBackendOptions::allow_unmanaged`] 为 `false`，
//!   即与 TS 一样拒绝复用来源不明的 ComfyUI；测试/联调可显式放开。
//! - **不实现 WebSocket 进度**：只轮询 `/history`、`/queue`、`/system_stats`；
//!   采样步骤进度（`progress_state`）留给后续（P5b.2）。
//! - **不做视频合成**：`CreateVideo`/`SaveVideo` 由 ComfyUI 工作流完成，本层只复制结果。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::logic::generation::backend::{
    CancelToken, GenerationBackend, GenerationInput, GenerationProgress, GenerationResult,
};
use crate::logic::generation::project::H3Variant;
use crate::logic::generation::runtime::{
    GenerationPackageInfo, H3Installation, H3RuntimeState, H3RuntimeStatus, H3SetupStatus,
};
use crate::logic::generation::workflow::{compile_comfy_h3_workflow, ComfyPrompt, GenerationFiles};
use crate::logic::generation::{
    is_identifier, is_relative_file, within, GenerationError, GenerationPaths, DEFAULT_ENDPOINT,
    MANAGED_PORT,
};
use crate::logic::store::contracts::now_iso;

/// 引擎清单文件名（`comfyui-generation.ts:15`）。
pub const ENGINE_MANIFEST_FILE: &str = "engine.json";
/// 生成包清单文件名。
pub const PACKAGE_MANIFEST_FILE: &str = "package.json";
/// 当前启用配置文件名。
pub const ACTIVE_FILE: &str = "active.json";
/// 单次 HTTP 响应体上限（结果只含 JSON/路径，不含视频内容）。
pub const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

/// 生成包里的引擎清单（`engineManifestSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EngineManifest {
    /// 固定 1。
    pub schema_version: u8,
    /// 引擎 id。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 固定 `comfyui`。
    pub kind: String,
    /// 引擎目录内的 Python。
    pub python: String,
    /// 引擎目录内的入口。
    pub main: String,
}

/// 工作流描述（`{ template: relativeFile }`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowDescriptor {
    /// 模板相对路径。
    pub template: String,
}

/// 生成包支持的工作流（缺省表示不支持该能力）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackageWorkflows {
    /// 首尾帧。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fl2va: Option<WorkflowDescriptor>,
    /// 全参考。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref2va: Option<WorkflowDescriptor>,
}

impl PackageWorkflows {
    /// 某能力的工作流。
    pub fn for_variant(&self, variant: H3Variant) -> Option<&WorkflowDescriptor> {
        match variant {
            H3Variant::Fl2va => self.fl2va.as_ref(),
            H3Variant::Ref2va => self.ref2va.as_ref(),
        }
    }

    /// 已支持的能力（顺序固定）。
    pub fn variants(&self) -> Vec<H3Variant> {
        [H3Variant::Fl2va, H3Variant::Ref2va]
            .into_iter()
            .filter(|variant| self.for_variant(*variant).is_some())
            .collect()
    }
}

/// 生成包清单（`packageManifestSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackageManifest {
    /// 固定 1。
    pub schema_version: u8,
    /// 包 id。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 模型（`MiniMax-H3`）。
    pub model: String,
    /// 兼容引擎 id。
    pub compatible_engine_ids: Vec<String>,
    /// 工作流。
    pub workflows: PackageWorkflows,
    /// 额外模型路径配置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_model_paths: Option<String>,
}

/// 当前启用配置（`activeSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActiveConfig {
    /// 固定 1。
    pub schema_version: u8,
    /// 引擎 id。
    pub engine_id: String,
    /// 生成包 id。
    pub package_id: String,
    /// 端口（默认 8189）。
    #[serde(default = "default_port")]
    pub port: u16,
}

fn default_port() -> u16 {
    MANAGED_PORT
}

/// 已安装生成包。
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledPackage {
    /// 包根目录。
    pub root: PathBuf,
    /// 清单。
    pub manifest: PackageManifest,
}

/// 已安装引擎。
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledEngine {
    /// 引擎根目录。
    pub root: PathBuf,
    /// 清单。
    pub manifest: EngineManifest,
}

/// 当前启用选择。
#[derive(Debug, Clone)]
pub struct ActiveSelection {
    /// 配置。
    pub config: ActiveConfig,
    /// 生成包。
    pub package: InstalledPackage,
    /// 引擎。
    pub engine: InstalledEngine,
    /// 环回地址。
    pub endpoint: Endpoint,
}

/// 后端选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComfyUIBackendOptions {
    /// 是否允许连接非本进程启动的 ComfyUI（默认 `false`，与 TS 的安全语义一致）。
    pub allow_unmanaged: bool,
    /// 状态探测超时。
    pub probe_timeout: Duration,
    /// 提交/查询的超时。
    pub request_timeout: Duration,
    /// 任务轮询间隔。
    pub poll_interval: Duration,
    /// 状态查询连续失败多少次后报告不可用。
    pub max_unavailable_polls: usize,
}

impl Default for ComfyUIBackendOptions {
    fn default() -> Self {
        Self {
            allow_unmanaged: false,
            probe_timeout: Duration::from_millis(1_200),
            request_timeout: Duration::from_secs(10),
            poll_interval: Duration::from_millis(1_500),
            max_unavailable_polls: 3,
        }
    }
}

/// ComfyUI 生成后端（环回 HTTP；不持有子进程）。
#[derive(Debug, Clone)]
pub struct ComfyUIBackend {
    paths: GenerationPaths,
    installation: H3Installation,
    options: ComfyUIBackendOptions,
    active_job: Option<String>,
}

impl ComfyUIBackend {
    /// 使用内嵌 `config/h3-*.json` 与默认选项。
    pub fn new(paths: GenerationPaths) -> Self {
        Self::with_options(paths, ComfyUIBackendOptions::default())
    }

    /// 显式选项。
    pub fn with_options(paths: GenerationPaths, options: ComfyUIBackendOptions) -> Self {
        Self::with_installation(H3Installation::from_embedded(paths), options)
    }

    /// 显式安装视图（测试注入临时目录）。
    pub fn with_installation(installation: H3Installation, options: ComfyUIBackendOptions) -> Self {
        Self {
            paths: installation.paths().clone(),
            installation,
            options,
            active_job: None,
        }
    }

    /// 生成数据目录。
    pub fn paths(&self) -> &GenerationPaths {
        &self.paths
    }

    /// 只读安装视图。
    pub fn installation(&self) -> &H3Installation {
        &self.installation
    }

    /// 选项。
    pub fn options(&self) -> &ComfyUIBackendOptions {
        &self.options
    }

    /// 当前任务 id。
    pub fn active_job(&self) -> Option<&str> {
        self.active_job.as_deref()
    }

    fn read_json(path: &Path) -> Result<Value, GenerationError> {
        let raw = std::fs::read_to_string(path)
            .map_err(|error| GenerationError::io(format!("无法读取生成包清单：{error}")))?;
        serde_json::from_str(&raw)
            .map_err(|error| GenerationError::invalid(format!("生成包清单格式不正确：{error}")))
    }

    /// 扫描已安装生成包（忽略无效清单，`installedPackages`）。
    pub fn installed_packages(&self) -> Vec<InstalledPackage> {
        let Ok(entries) = std::fs::read_dir(self.paths.packages()) else {
            return Vec::new();
        };
        let mut packages = Vec::new();
        for entry in entries.flatten() {
            let root = entry.path();
            if !root.is_dir() {
                continue;
            }
            let file = root.join(PACKAGE_MANIFEST_FILE);
            let Ok(raw) = std::fs::read_to_string(&file) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_str::<PackageManifest>(&raw) else {
                continue;
            };
            packages.push(InstalledPackage { root, manifest });
        }
        packages.sort_by(|left, right| left.manifest.id.cmp(&right.manifest.id));
        packages
    }

    /// 读取引擎清单（`engine(id)`）。
    pub fn engine(&self, id: &str) -> Result<InstalledEngine, GenerationError> {
        let root = self.paths.engine_root(id);
        let raw = std::fs::read_to_string(root.join(ENGINE_MANIFEST_FILE))
            .map_err(|error| GenerationError::invalid(format!("ComfyUI 引擎不可用：{error}")))?;
        let manifest: EngineManifest = serde_json::from_str(&raw).map_err(|error| {
            GenerationError::invalid(format!("ComfyUI 引擎清单不正确：{error}"))
        })?;
        if manifest.schema_version != 1 || manifest.id != id || manifest.kind != "comfyui" {
            return Err(GenerationError::invalid("ComfyUI 引擎目录与清单 ID 不一致"));
        }
        Ok(InstalledEngine { root, manifest })
    }

    fn validate_package_files(&self, package: &InstalledPackage) -> Result<(), GenerationError> {
        for descriptor in [
            &package.manifest.workflows.fl2va,
            &package.manifest.workflows.ref2va,
        ]
        .into_iter()
        .flatten()
        {
            let path = within(&package.root, &descriptor.template)?;
            if !path.is_file() {
                return Err(GenerationError::invalid(format!(
                    "H3 生成包缺少工作流 {}",
                    descriptor.template
                )));
            }
        }
        if let Some(extra) = &package.manifest.extra_model_paths {
            if !within(&package.root, extra)?.is_file() {
                return Err(GenerationError::invalid(format!(
                    "H3 生成包缺少模型路径配置 {extra}"
                )));
            }
        }
        Ok(())
    }

    /// 当前启用选择（`active()`）。
    pub fn active(&self) -> Result<ActiveSelection, GenerationError> {
        let config: ActiveConfig =
            serde_json::from_str(&std::fs::read_to_string(self.paths.active_file()).map_err(
                |error| GenerationError::invalid(format!("尚未选择 H3 生成包：{error}")),
            )?)
            .map_err(|error| GenerationError::invalid(format!("H3 启用配置不正确：{error}")))?;
        if config.schema_version != 1 || !(1024..=65535).contains(&config.port) {
            return Err(GenerationError::invalid("H3 启用配置不正确"));
        }
        let package = self
            .installed_packages()
            .into_iter()
            .find(|package| package.manifest.id == config.package_id)
            .ok_or_else(|| {
                GenerationError::invalid(format!("当前 H3 生成包 {} 不存在", config.package_id))
            })?;
        self.validate_package_files(&package)?;
        let engine = self.engine(&config.engine_id)?;
        if !package
            .manifest
            .compatible_engine_ids
            .contains(&engine.manifest.id)
        {
            return Err(GenerationError::invalid(
                "当前 H3 生成包与所选 ComfyUI 引擎不兼容",
            ));
        }
        let endpoint = Endpoint::new_loopback(config.port);
        Ok(ActiveSelection {
            config,
            package,
            engine,
            endpoint,
        })
    }

    fn package_info(&self, active_package_id: Option<&str>) -> Vec<GenerationPackageInfo> {
        self.installed_packages()
            .into_iter()
            .map(|package| GenerationPackageInfo {
                id: package.manifest.id.clone(),
                name: package.manifest.name.clone(),
                version: package.manifest.version.clone(),
                model: package.manifest.model.clone(),
                variants: package.manifest.workflows.variants(),
                active: active_package_id == Some(package.manifest.id.as_str()),
            })
            .collect()
    }

    fn active_package_id(&self) -> Option<String> {
        let raw = std::fs::read_to_string(self.paths.active_file()).ok()?;
        serde_json::from_str::<ActiveConfig>(&raw)
            .ok()
            .map(|config| config.package_id)
    }

    fn setup_status(&self) -> H3SetupStatus {
        self.installation.setup_status()
    }

    /// 状态（`ComfyUIGenerationBackend.status`）。
    pub fn probe_status(&self) -> H3RuntimeStatus {
        let active_id = self.active_package_id();
        let packages = self.package_info(active_id.as_deref());
        let setup = Some(self.setup_status());
        if !self.paths.active_file().is_file() {
            return H3RuntimeStatus {
                status: H3RuntimeState::Missing,
                label: if packages.is_empty() {
                    "未安装 H3 生成包".into()
                } else {
                    "尚未选择 H3 生成包".into()
                },
                detail: "生成引擎、共享模型与工作流包独立安装，画布项目可以先编辑和保存。".into(),
                endpoint: DEFAULT_ENDPOINT.into(),
                active_package_id: None,
                packages,
                setup,
            };
        }
        match self.active() {
            Err(error) => H3RuntimeStatus {
                status: H3RuntimeState::Error,
                label: "H3 生成包不可用".into(),
                detail: error.message,
                endpoint: DEFAULT_ENDPOINT.into(),
                active_package_id: active_id,
                packages,
                setup,
            },
            Ok(active) => {
                let engine_root = &active.engine.root;
                let python = within(engine_root, &active.engine.manifest.python);
                let main = within(engine_root, &active.engine.manifest.main);
                let incomplete = !python.is_ok_and(|path| path.is_file())
                    || !main.is_ok_and(|path| path.is_file());
                let endpoint = active.endpoint.base();
                let listed = self.package_info(Some(&active.package.manifest.id));
                if incomplete {
                    return H3RuntimeStatus {
                        status: H3RuntimeState::Error,
                        label: "ComfyUI 引擎文件不完整".into(),
                        detail: "请重新安装 ComfyUI H3 运行时".into(),
                        endpoint,
                        active_package_id: Some(active.package.manifest.id.clone()),
                        packages: listed,
                        setup,
                    };
                }
                let online = ComfyUIClient::new(&endpoint)
                    .map(|client| client.probe(self.options.probe_timeout))
                    .unwrap_or(false);
                if !online {
                    return H3RuntimeStatus {
                        status: H3RuntimeState::Stopped,
                        label: "H3 生成引擎未启动".into(),
                        detail: format!(
                            "{} {} 已安装；P5b 不启动/监督 ComfyUI 进程，请先启动引擎后重试。",
                            active.package.manifest.name, active.package.manifest.version
                        ),
                        endpoint,
                        active_package_id: Some(active.package.manifest.id.clone()),
                        packages: listed,
                        setup,
                    };
                }
                if !self.options.allow_unmanaged {
                    return H3RuntimeStatus {
                        status: H3RuntimeState::Error,
                        label: "检测到非托管 ComfyUI".into(),
                        detail: format!(
                            "{endpoint} 已被其他进程占用。TooDesktop 不会接管或复用来源不明的推理服务。"
                        ),
                        endpoint,
                        active_package_id: Some(active.package.manifest.id.clone()),
                        packages: listed,
                        setup,
                    };
                }
                H3RuntimeStatus {
                    status: if self.active_job.is_some() {
                        H3RuntimeState::Busy
                    } else {
                        H3RuntimeState::Ready
                    },
                    label: if self.active_job.is_some() {
                        "H3 正在生成".into()
                    } else {
                        "H3 本地生成已就绪".into()
                    },
                    detail: format!(
                        "{} {} · ComfyUI {}",
                        active.package.manifest.name,
                        active.package.manifest.version,
                        active.engine.manifest.version
                    ),
                    endpoint,
                    active_package_id: Some(active.package.manifest.id.clone()),
                    packages: listed,
                    setup,
                }
            }
        }
    }

    fn run_inner(
        &self,
        active: &ActiveSelection,
        job_id: &str,
        input: &GenerationInput,
        on_progress: &mut dyn FnMut(GenerationProgress),
        cancel: &CancelToken,
    ) -> Result<GenerationResult, GenerationError> {
        let client = ComfyUIClient::new(&active.endpoint.base())?;
        if !client.probe(self.options.probe_timeout) {
            return Err(GenerationError::new(
                crate::logic::generation::CODE_H3_RUNTIME_ERROR,
                "H3 生成引擎未启动；P5b 不启动/监督 ComfyUI 进程，请先启动引擎后重试",
            ));
        }
        if !self.options.allow_unmanaged {
            return Err(GenerationError::new(
                crate::logic::generation::CODE_H3_RUNTIME_ERROR,
                format!(
                    "{} 已被非托管进程占用；TooDesktop 不会接管或复用来源不明的推理服务",
                    active.endpoint.base()
                ),
            ));
        }
        on_progress(GenerationProgress::new(0.03, "检查本地生成引擎"));
        let exchange_input = self.paths.exchange_input();
        let exchange_output = self.paths.exchange_output();
        let job_dir = exchange_input.join("too-desktop").join(job_id);
        std::fs::create_dir_all(&job_dir).map_err(GenerationError::io)?;
        std::fs::create_dir_all(&exchange_output).map_err(GenerationError::io)?;
        let mut files = GenerationFiles::default();
        for (index, reference) in input.references.iter().enumerate() {
            cancel.check()?;
            let name = reference
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| GenerationError::invalid("参考素材文件名不合法"))?;
            let file = format!("{:02}-{name}", index + 1);
            let destination = job_dir.join(&file);
            std::fs::copy(&reference.path, &destination).map_err(GenerationError::io)?;
            let relative = format!("too-desktop/{job_id}/{file}");
            match reference.kind {
                crate::logic::generation::ReferenceKind::Image => files.image.push(relative),
                crate::logic::generation::ReferenceKind::Video => files.video.push(relative),
                crate::logic::generation::ReferenceKind::Audio => files.audio.push(relative),
            }
        }
        cancel.check()?;
        on_progress(GenerationProgress::new(0.08, "编译 H3 工作流"));
        let descriptor = active
            .package
            .manifest
            .workflows
            .for_variant(input.variant)
            .ok_or_else(|| {
                GenerationError::new(
                    crate::logic::generation::CODE_H3_WORKFLOW_MISSING,
                    format!("当前生成包不支持 {} 模式", input.variant.label()),
                )
            })?;
        let template_path = within(&active.package.root, &descriptor.template)?;
        let template = Self::read_json(&template_path)?;
        let workflow =
            compile_comfy_h3_workflow(&template, input, &files, &format!("TooDesktop/{job_id}"))?;
        cancel.check()?;
        let client_id = format!("too-desktop-{job_id}");
        let prompt_id =
            client.submit_prompt(&workflow, &client_id, self.options.request_timeout)?;
        on_progress(GenerationProgress::new(0.1, "等待生成引擎执行"));
        let mut absent_checks = 0usize;
        let mut unavailable = 0usize;
        let mut status_unavailable = false;
        loop {
            cancel.check()?;
            let history = match client.history(&prompt_id, self.options.request_timeout) {
                Ok(history) => {
                    unavailable = 0;
                    if status_unavailable {
                        status_unavailable = false;
                        on_progress(GenerationProgress::unavailable(
                            false,
                            0.1,
                            "引擎状态查询已恢复",
                        ));
                    }
                    history
                }
                Err(error) => {
                    if error.code != crate::logic::generation::CODE_H3_ENGINE {
                        return Err(error);
                    }
                    unavailable += 1;
                    if unavailable >= self.options.max_unavailable_polls && !status_unavailable {
                        status_unavailable = true;
                        on_progress(GenerationProgress::unavailable(
                            true,
                            0.1,
                            "暂时无法确认生成状态",
                        ));
                    }
                    cancel.sleep(Duration::from_millis(500))?;
                    continue;
                }
            };
            match interpret_history(&history, &prompt_id, &exchange_output)? {
                ComfyHistory::Failed(message) => {
                    return Err(GenerationError::engine(map_engine_failure(&message)));
                }
                ComfyHistory::Completed(source) => {
                    on_progress(GenerationProgress::new(0.96, "导入生成结果"));
                    let extension = source
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .map(|extension| extension.to_ascii_lowercase())
                        .unwrap_or_else(|| "mp4".into());
                    std::fs::create_dir_all(self.paths.results()).map_err(GenerationError::io)?;
                    let destination = self.paths.results().join(format!("{job_id}.{extension}"));
                    std::fs::copy(&source, &destination).map_err(GenerationError::io)?;
                    std::fs::remove_file(&source).ok();
                    return Ok(GenerationResult {
                        path: destination,
                        disposable: true,
                    });
                }
                ComfyHistory::Pending => {
                    let queue = match client.queue(self.options.request_timeout) {
                        Ok(queue) => {
                            unavailable = 0;
                            if status_unavailable {
                                status_unavailable = false;
                                on_progress(GenerationProgress::unavailable(
                                    false,
                                    0.1,
                                    "引擎状态查询已恢复",
                                ));
                            }
                            queue
                        }
                        Err(error) => {
                            if error.code != crate::logic::generation::CODE_H3_ENGINE {
                                return Err(error);
                            }
                            unavailable += 1;
                            if unavailable >= self.options.max_unavailable_polls
                                && !status_unavailable
                            {
                                status_unavailable = true;
                                on_progress(GenerationProgress::unavailable(
                                    true,
                                    0.1,
                                    "暂时无法确认生成状态",
                                ));
                            }
                            cancel.sleep(Duration::from_millis(500))?;
                            continue;
                        }
                    };
                    let state = queue.state(&prompt_id);
                    match state {
                        QueueState::Pending => {
                            absent_checks = 0;
                            on_progress(GenerationProgress::new(0.1, "等待生成引擎执行"));
                        }
                        QueueState::Running => {
                            absent_checks = 0;
                            if !status_unavailable {
                                on_progress(GenerationProgress::new(
                                    0.1,
                                    "引擎正在生成，暂未收到步骤进度",
                                ));
                            }
                        }
                        QueueState::Absent => {
                            absent_checks += 1;
                            if absent_checks >= 3 {
                                return Err(GenerationError::engine(
                                    "生成任务已从引擎队列消失，且没有完成结果，请复制诊断信息后重试",
                                ));
                            }
                        }
                    }
                }
            }
            cancel.sleep(self.options.poll_interval)?;
        }
    }
}

impl GenerationBackend for ComfyUIBackend {
    fn status(&mut self) -> Result<H3RuntimeStatus, GenerationError> {
        Ok(self.probe_status())
    }

    fn activate(&mut self, package_id: &str) -> Result<H3RuntimeStatus, GenerationError> {
        if self.active_job.is_some() {
            return Err(GenerationError::busy("H3 生成引擎正在处理另一项任务"));
        }
        let package = self
            .installed_packages()
            .into_iter()
            .find(|package| package.manifest.id == package_id)
            .ok_or_else(|| GenerationError::invalid("要切换的 H3 生成包不存在"))?;
        self.validate_package_files(&package)?;
        let engine_id = package
            .manifest
            .compatible_engine_ids
            .iter()
            .find(|id| self.engine(id).is_ok())
            .cloned()
            .ok_or_else(|| GenerationError::invalid("没有安装与该生成包兼容的 ComfyUI 引擎"))?;
        self.paths.ensure_layout()?;
        let config = ActiveConfig {
            schema_version: 1,
            engine_id,
            package_id: package.manifest.id.clone(),
            port: MANAGED_PORT,
        };
        let target = self.paths.active_file();
        let partial = target.with_extension("json.partial");
        let json = serde_json::to_string_pretty(&config)
            .map_err(|error| GenerationError::invalid(error.to_string()))?;
        std::fs::write(&partial, json).map_err(GenerationError::io)?;
        std::fs::rename(&partial, &target).map_err(GenerationError::io)?;
        Ok(self.probe_status())
    }

    fn run(
        &mut self,
        job_id: &str,
        input: &GenerationInput,
        on_progress: &mut dyn FnMut(GenerationProgress),
        cancel: &CancelToken,
    ) -> Result<GenerationResult, GenerationError> {
        if self.active_job.is_some() {
            return Err(GenerationError::busy("H3 生成引擎正在处理另一项任务"));
        }
        let active = self.active()?;
        self.active_job = Some(job_id.to_string());
        let result = self.run_inner(&active, job_id, input, on_progress, cancel);
        if cancel.is_cancelled() {
            if let Ok(client) = ComfyUIClient::new(&active.endpoint.base()) {
                let _ = client.interrupt(job_id, Duration::from_millis(1_500));
            }
        }
        let _ =
            std::fs::remove_dir_all(self.paths.exchange_input().join("too-desktop").join(job_id));
        self.active_job = None;
        result
    }

    fn close(&mut self) -> Result<(), GenerationError> {
        self.active_job = None;
        Ok(())
    }

    fn setup_status(&self) -> Option<H3SetupStatus> {
        Some(self.setup_status())
    }
}

/// 历史查询结果（`outputFromHistory` + `status.completed` 的判定结果）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComfyHistory {
    /// 仍在执行/尚未入历史。
    Pending,
    /// 已完成，返回共享输出目录里的视频文件。
    Completed(PathBuf),
    /// 执行失败（节点/异常信息）。
    Failed(String),
}

/// 解析 `/history/<prompt_id>` 响应。
pub fn interpret_history(
    history: &Value,
    prompt_id: &str,
    output_root: &Path,
) -> Result<ComfyHistory, GenerationError> {
    let Some(record) = history.get(prompt_id).filter(|record| record.is_object()) else {
        return Ok(ComfyHistory::Pending);
    };
    let status = record.get("status");
    let status_string = status
        .and_then(|status| status.get("status_str"))
        .and_then(Value::as_str);
    let messages = status
        .and_then(|status| status.get("messages"))
        .and_then(Value::as_array);
    let failed = status_string == Some("error")
        || messages.is_some_and(|messages| {
            messages
                .iter()
                .any(|message| message.get(0).and_then(Value::as_str) == Some("execution_error"))
        });
    if failed {
        let detail = messages
            .and_then(|messages| {
                messages.iter().find(|message| {
                    message.get(0).and_then(Value::as_str) == Some("execution_error")
                })
            })
            .map(|message| {
                let data = message.get(1);
                let node = data
                    .and_then(|data| data.get("node_type"))
                    .and_then(Value::as_str)
                    .unwrap_or("未知节点");
                let error = data
                    .and_then(|data| data.get("exception_message"))
                    .and_then(Value::as_str)
                    .unwrap_or("执行失败");
                format!("{node}: {error}")
            })
            .unwrap_or_else(|| "执行失败".to_string());
        return Ok(ComfyHistory::Failed(detail));
    }
    if !status
        .and_then(|status| status.get("completed"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Ok(ComfyHistory::Pending);
    }
    let mut files = Vec::new();
    collect_files(record.get("outputs").unwrap_or(&Value::Null), &mut files);
    let Some(output) = files.into_iter().find(|item| {
        item.get("filename")
            .and_then(Value::as_str)
            .and_then(|filename| extension(filename))
            .is_some_and(|extension| matches!(extension.as_str(), "mp4" | "webm" | "mov"))
    }) else {
        return Err(GenerationError::engine(
            "ComfyUI 已完成，但工作流没有返回视频文件",
        ));
    };
    let filename = output
        .get("filename")
        .and_then(Value::as_str)
        .ok_or_else(|| GenerationError::engine("ComfyUI 返回了无效输出路径"))?;
    let subfolder = output
        .get("subfolder")
        .and_then(Value::as_str)
        .unwrap_or("");
    if filename.contains('/') || filename.contains('\\') {
        return Err(GenerationError::engine("ComfyUI 返回了无效输出路径"));
    }
    let relative = if subfolder.is_empty() {
        filename.to_string()
    } else {
        format!("{}/{}", subfolder.trim_end_matches(['/', '\\']), filename)
    };
    if !is_relative_file(&relative) {
        return Err(GenerationError::engine("ComfyUI 返回了无效输出路径"));
    }
    let source = within(output_root, &relative)?;
    if !source.is_file() {
        return Err(GenerationError::engine("ComfyUI 返回的视频文件不存在"));
    }
    Ok(ComfyHistory::Completed(source))
}

fn collect_files(value: &Value, files: &mut Vec<Value>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_files(item, files);
            }
        }
        Value::Object(map) => {
            if map.get("filename").is_some_and(Value::is_string) {
                files.push(Value::Object(map.clone()));
            } else {
                for item in map.values() {
                    collect_files(item, files);
                }
            }
        }
        _ => {}
    }
}

fn extension(filename: &str) -> Option<String> {
    Path::new(filename)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
}

fn map_engine_failure(detail: &str) -> String {
    format!("ComfyUI 执行 H3 工作流失败，请复制诊断信息（{detail}）")
}

/// ComfyUI `/queue` 响应。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ComfyQueue {
    /// 运行中队列。
    #[serde(default)]
    pub queue_running: Vec<Value>,
    /// 等待队列。
    #[serde(default)]
    pub queue_pending: Vec<Value>,
}

impl ComfyQueue {
    /// 某 prompt 在队列里的位置。
    pub fn state(&self, prompt_id: &str) -> QueueState {
        let matches = |item: &Value| item.get(1).and_then(Value::as_str) == Some(prompt_id);
        if self.queue_running.iter().any(matches) {
            QueueState::Running
        } else if self.queue_pending.iter().any(matches) {
            QueueState::Pending
        } else {
            QueueState::Absent
        }
    }
}

/// 队列位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueState {
    /// 运行中。
    Running,
    /// 等待中。
    Pending,
    /// 不在队列（可能已完成或丢失）。
    Absent,
}

/// 环回 HTTP 端点（只允许 `127.0.0.1` / `localhost` / `[::1]`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    host: String,
    port: u16,
}

impl Endpoint {
    /// 本机端口。
    pub fn new_loopback(port: u16) -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port,
        }
    }

    /// 解析 `http://host:port`（拒绝非环回地址与非 http 协议）。
    pub fn parse(value: &str) -> Result<Self, GenerationError> {
        let Some(rest) = value.strip_prefix("http://") else {
            return Err(GenerationError::invalid(
                "本地生成引擎地址必须是 http://127.0.0.1",
            ));
        };
        let rest = rest.trim_end_matches('/');
        let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
            let Some((host, tail)) = inner.split_once(']') else {
                return Err(GenerationError::invalid("本地生成引擎地址不正确"));
            };
            let port = tail
                .strip_prefix(':')
                .filter(|port| !port.is_empty())
                .map(|port| port.parse::<u16>())
                .transpose()
                .map_err(|_| GenerationError::invalid("本地生成引擎端口不正确"))?
                .unwrap_or(80);
            (host.to_string(), port)
        } else if let Some((host, port)) = rest.rsplit_once(':') {
            let port = port
                .parse::<u16>()
                .map_err(|_| GenerationError::invalid("本地生成引擎端口不正确"))?;
            (host.to_string(), port)
        } else {
            (rest.to_string(), 80)
        };
        if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
            return Err(GenerationError::invalid(
                "本地生成引擎只能是环回地址（127.0.0.1 / localhost）",
            ));
        }
        if port == 0 {
            return Err(GenerationError::invalid("本地生成引擎端口不正确"));
        }
        Ok(Self { host, port })
    }

    /// 主机。
    pub fn host(&self) -> &str {
        &self.host
    }

    /// 端口。
    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://host:port`。
    pub fn base(&self) -> String {
        if self.host.contains(':') {
            format!("http://[{}]:{}", self.host, self.port)
        } else {
            format!("http://{}:{}", self.host, self.port)
        }
    }
}

/// ComfyUI 环回 HTTP 客户端（只用 std）。
#[derive(Debug, Clone)]
pub struct ComfyUIClient {
    endpoint: Endpoint,
}

impl ComfyUIClient {
    /// 连接默认环回端口（8189）。
    pub fn default_port() -> Result<Self, GenerationError> {
        Self::new(DEFAULT_ENDPOINT)
    }

    /// 解析端点并构造。
    pub fn new(endpoint: &str) -> Result<Self, GenerationError> {
        Ok(Self {
            endpoint: Endpoint::parse(endpoint)?,
        })
    }

    /// 端点。
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<HttpResponse, GenerationError> {
        http_request(&self.endpoint, method, path, body, timeout)
    }

    /// `GET /system_stats` 是否成功（只用于探测；失败返回 `false`）。
    pub fn probe(&self, timeout: Duration) -> bool {
        self.system_stats(timeout).is_ok()
    }

    /// `GET /system_stats`。
    pub fn system_stats(&self, timeout: Duration) -> Result<Value, GenerationError> {
        self.request("GET", "/system_stats", None, timeout)?.json()
    }

    /// `POST /prompt`，返回 `prompt_id`。
    pub fn submit_prompt(
        &self,
        prompt: &ComfyPrompt,
        client_id: &str,
        timeout: Duration,
    ) -> Result<String, GenerationError> {
        let body = serde_json::to_vec(&json!({ "prompt": prompt, "client_id": client_id }))
            .map_err(|error| GenerationError::invalid(error.to_string()))?;
        let response = self.request("POST", "/prompt", Some(&body), timeout)?;
        let value: Value = response.json()?;
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            return Err(GenerationError::engine(format!(
                "ComfyUI 拒绝了工作流：{}",
                truncate(&error.to_string(), 800)
            )));
        }
        value
            .get("prompt_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                GenerationError::engine(format!(
                    "ComfyUI 拒绝了工作流：{}",
                    truncate(&value.to_string(), 800)
                ))
            })
    }

    /// `GET /history/<id>`。
    pub fn history(&self, prompt_id: &str, timeout: Duration) -> Result<Value, GenerationError> {
        let path = format!("/history/{}", encode_path_segment(prompt_id));
        self.request("GET", &path, None, timeout)?.json()
    }

    /// `GET /queue`。
    pub fn queue(&self, timeout: Duration) -> Result<ComfyQueue, GenerationError> {
        self.request("GET", "/queue", None, timeout)?.json()
    }

    /// `POST /interrupt`（尽力而为；失败由调用方忽略）。
    pub fn interrupt(&self, prompt_id: &str, timeout: Duration) -> Result<(), GenerationError> {
        let body = serde_json::to_vec(&json!({ "prompt_id": prompt_id }))
            .map_err(|error| GenerationError::invalid(error.to_string()))?;
        self.request("POST", "/interrupt", Some(&body), timeout)?;
        Ok(())
    }
}

/// HTTP 响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// 状态码。
    pub status: u16,
    /// 原因短语。
    pub reason: String,
    /// 响应头（小写名）。
    pub headers: Vec<(String, String)>,
    /// 响应体。
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// 取响应头。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// 解析 JSON（非 2xx 报引擎错误，附响应片段）。
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, GenerationError> {
        if !(200..300).contains(&self.status) {
            return Err(GenerationError::engine(format!(
                "本地生成引擎返回 HTTP {}：{}",
                self.status,
                truncate(&String::from_utf8_lossy(&self.body), 800)
            )));
        }
        serde_json::from_slice(&self.body).map_err(|error| {
            GenerationError::engine(format!("本地生成引擎返回的内容不是 JSON：{error}"))
        })
    }
}

fn truncate(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn encode_path_segment(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn http_request(
    endpoint: &Endpoint,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<HttpResponse, GenerationError> {
    let address = format!("{}:{}", endpoint.host, endpoint.port);
    let addresses = address
        .to_socket_addrs()
        .map_err(|error| GenerationError::engine(format!("无法解析生成引擎地址：{error}")))?;
    let mut stream = None;
    let mut last_error = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, timeout) {
            Ok(value) => {
                stream = Some(value);
                break;
            }
            Err(error) => last_error = Some(error),
        }
    }
    let Some(mut stream) = stream else {
        return Err(GenerationError::engine(format!(
            "无法连接本地生成引擎：{}",
            last_error
                .map(|error| error.to_string())
                .unwrap_or_else(|| "没有可用地址".to_string())
        )));
    };
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|error| GenerationError::engine(format!("设置读取超时失败：{error}")))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|error| GenerationError::engine(format!("设置写入超时失败：{error}")))?;
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nAccept: application/json\r\nConnection: close\r\n",
        endpoint.host, endpoint.port
    );
    if let Some(body) = body {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|error| GenerationError::engine(format!("发送请求失败：{error}")))?;
    if let Some(body) = body {
        stream
            .write_all(body)
            .map_err(|error| GenerationError::engine(format!("发送请求失败：{error}")))?;
    }
    stream
        .flush()
        .map_err(|error| GenerationError::engine(format!("发送请求失败：{error}")))?;

    let mut buffer = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let header_end = loop {
        if let Some(index) = find_subsequence(&buffer, b"\r\n\r\n") {
            break index;
        }
        let read = stream
            .read(&mut chunk)
            .map_err(|error| GenerationError::engine(format!("读取响应失败：{error}")))?;
        if read == 0 {
            return Err(GenerationError::engine("本地生成引擎提前关闭连接"));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > MAX_RESPONSE_BYTES {
            return Err(GenerationError::engine("本地生成引擎响应过大"));
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header_text.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or_default();
    if !version.starts_with("HTTP/") {
        return Err(GenerationError::engine(
            "本地生成引擎返回了无效的 HTTP 响应",
        ));
    }
    let status = parts
        .next()
        .and_then(|status| status.parse::<u16>().ok())
        .ok_or_else(|| GenerationError::engine("本地生成引擎返回了无效的状态行"))?;
    let reason = parts.next().unwrap_or_default().to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let header_end = header_end + 4;
    let mut rest = buffer[header_end..].to_vec();
    let chunked = headers.iter().any(|(name, value)| {
        name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked")
    });
    let content_length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok());
    let body = if chunked {
        read_chunked(&mut stream, rest)?
    } else if let Some(length) = content_length {
        while rest.len() < length {
            let read = stream
                .read(&mut chunk)
                .map_err(|error| GenerationError::engine(format!("读取响应失败：{error}")))?;
            if read == 0 {
                break;
            }
            rest.extend_from_slice(&chunk[..read]);
            if rest.len() > MAX_RESPONSE_BYTES {
                return Err(GenerationError::engine("本地生成引擎响应过大"));
            }
        }
        rest.truncate(length.min(rest.len()));
        rest
    } else {
        loop {
            let read = stream
                .read(&mut chunk)
                .map_err(|error| GenerationError::engine(format!("读取响应失败：{error}")))?;
            if read == 0 {
                break;
            }
            rest.extend_from_slice(&chunk[..read]);
            if rest.len() > MAX_RESPONSE_BYTES {
                return Err(GenerationError::engine("本地生成引擎响应过大"));
            }
        }
        rest
    };
    Ok(HttpResponse {
        status,
        reason,
        headers,
        body,
    })
}

fn read_chunked(stream: &mut TcpStream, mut buffer: Vec<u8>) -> Result<Vec<u8>, GenerationError> {
    let mut body = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let line_end = loop {
            if let Some(index) = find_subsequence(&buffer, b"\r\n") {
                break index;
            }
            let read = stream
                .read(&mut chunk)
                .map_err(|error| GenerationError::engine(format!("读取响应失败：{error}")))?;
            if read == 0 {
                return Err(GenerationError::engine("本地生成引擎提前关闭连接"));
            }
            buffer.extend_from_slice(&chunk[..read]);
        };
        let line = String::from_utf8_lossy(&buffer[..line_end]).to_string();
        buffer.drain(..line_end + 2);
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| GenerationError::engine("本地生成引擎返回了无效的分块响应"))?;
        if size == 0 {
            // 跳到空行（trailer 结束）。
            loop {
                let Some(index) = find_subsequence(&buffer, b"\r\n") else {
                    break;
                };
                let empty = index == 0;
                buffer.drain(..index + 2);
                if empty {
                    break;
                }
            }
            return Ok(body);
        }
        while buffer.len() < size + 2 {
            let read = stream
                .read(&mut chunk)
                .map_err(|error| GenerationError::engine(format!("读取响应失败：{error}")))?;
            if read == 0 {
                return Err(GenerationError::engine("本地生成引擎提前关闭连接"));
            }
            buffer.extend_from_slice(&chunk[..read]);
            if buffer.len() + body.len() > MAX_RESPONSE_BYTES {
                return Err(GenerationError::engine("本地生成引擎响应过大"));
            }
        }
        body.extend_from_slice(&buffer[..size]);
        buffer.drain(..size + 2);
    }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// 生成包的 `package.json` 校验（`packageManifestSchema` 的 1:1 子集）。
pub fn validate_package_manifest(manifest: &PackageManifest) -> Result<(), GenerationError> {
    if manifest.schema_version != 1 {
        return Err(GenerationError::invalid("H3 生成包清单版本不支持"));
    }
    if !is_identifier(&manifest.id) {
        return Err(GenerationError::invalid("H3 生成包 id 不合法"));
    }
    if manifest.name.is_empty() || manifest.name.chars().count() > 100 {
        return Err(GenerationError::invalid("H3 生成包名称需为 1–100 字"));
    }
    if manifest.version.is_empty() || manifest.version.chars().count() > 50 {
        return Err(GenerationError::invalid("H3 生成包版本过长"));
    }
    if manifest.model != "MiniMax-H3" {
        return Err(GenerationError::invalid("H3 生成包模型不受支持"));
    }
    if manifest.compatible_engine_ids.is_empty() || manifest.compatible_engine_ids.len() > 20 {
        return Err(GenerationError::invalid("H3 生成包需要 1–20 个兼容引擎"));
    }
    for id in &manifest.compatible_engine_ids {
        if !is_identifier(id) {
            return Err(GenerationError::invalid("H3 兼容引擎 id 不合法"));
        }
    }
    for descriptor in [&manifest.workflows.fl2va, &manifest.workflows.ref2va]
        .into_iter()
        .flatten()
    {
        if !is_relative_file(&descriptor.template) {
            return Err(GenerationError::invalid("H3 工作流模板路径不合法"));
        }
    }
    if let Some(extra) = &manifest.extra_model_paths {
        if !is_relative_file(extra) {
            return Err(GenerationError::invalid("H3 模型路径配置不合法"));
        }
    }
    Ok(())
}

/// 生成包清单读取（供安装/同步流程复用；P5b 不安装内置包）。
pub fn read_package_manifest(path: &Path) -> Result<PackageManifest, GenerationError> {
    let raw = std::fs::read_to_string(path).map_err(GenerationError::io)?;
    serde_json::from_str(&raw)
        .map_err(|error| GenerationError::invalid(format!("生成包清单格式不正确：{error}")))
}

/// 引擎清单读取。
pub fn read_engine_manifest(path: &Path) -> Result<EngineManifest, GenerationError> {
    let raw = std::fs::read_to_string(path).map_err(GenerationError::io)?;
    serde_json::from_str(&raw)
        .map_err(|error| GenerationError::invalid(format!("引擎清单格式不正确：{error}")))
}

/// 引擎清单校验（`engineManifestSchema`）。
pub fn validate_engine_manifest(manifest: &EngineManifest) -> Result<(), GenerationError> {
    if manifest.schema_version != 1
        || manifest.kind != "comfyui"
        || !is_identifier(&manifest.id)
        || manifest.name.is_empty()
        || manifest.version.is_empty()
        || !is_relative_file(&manifest.python)
        || !is_relative_file(&manifest.main)
    {
        return Err(GenerationError::invalid("ComfyUI 引擎清单不正确"));
    }
    Ok(())
}

/// 时间戳（供后端调试/清单写回复用；与 TS `new Date().toISOString()` 一致）。
pub fn timestamp() -> String {
    now_iso()
}

/// 兼容性辅助：`BTreeMap` 模板到 JSON。
pub fn prompt_to_value(prompt: &ComfyPrompt) -> Value {
    serde_json::to_value(prompt).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::backend::{
        GenerationBackend, GenerationInput, GenerationReference,
    };
    use crate::logic::generation::project::{AspectRatio, ReferenceKind, Resolution};
    use crate::logic::generation::runtime::h3_runtime_catalog;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;

    #[derive(Debug, Clone)]
    struct Request {
        method: String,
        path: String,
        body: String,
    }

    struct FakeServer {
        port: u16,
        requests: Arc<std::sync::Mutex<Vec<Request>>>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeServer {
        fn start<F>(handler: F) -> Self
        where
            F: Fn(&Request) -> (u16, String, String) + Send + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_requests = requests.clone();
            let thread_stop = stop.clone();
            let handle = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // Windows 的 accept 会继承监听套接字的非阻塞模式，这里改回阻塞。
                            let _ = stream.set_nonblocking(false);
                            if let Some(request) = read_request(&mut stream) {
                                thread_requests.lock().unwrap().push(request.clone());
                                let (status, content_type, body) = handler(&request);
                                let _ = write_response(stream, status, &content_type, &body);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                port,
                requests,
                stop,
                handle: Some(handle),
            }
        }

        fn base(&self) -> String {
            format!("http://127.0.0.1:{}", self.port)
        }

        fn requests(&self) -> Vec<Request> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Drop for FakeServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> Option<Request> {
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 8 * 1024];
        let header_end = loop {
            if let Some(index) = find_subsequence(&buffer, b"\r\n\r\n") {
                break index;
            }
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                return None;
            }
            buffer.extend_from_slice(&chunk[..read]);
        };
        let headers = String::from_utf8_lossy(&buffer[..header_end]).to_string();
        let mut lines = headers.split("\r\n");
        let request_line = lines.next()?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next()?.to_string();
        let path = parts.next()?.to_string();
        let content_length = lines
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = buffer[header_end + 4..].to_vec();
        while body.len() < content_length {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read]);
        }
        body.truncate(content_length);
        Some(Request {
            method,
            path,
            body: String::from_utf8_lossy(&body).to_string(),
        })
    }

    fn write_response(
        mut stream: TcpStream,
        status: u16,
        content_type: &str,
        body: &str,
    ) -> std::io::Result<()> {
        let head = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(body.as_bytes())?;
        stream.flush()
    }

    fn json_handler(request: &Request) -> (u16, String, String) {
        let body = if request.path == "/system_stats" {
            json!({ "system": { "comfyui_version": "0.34.0" } })
        } else if request.path == "/prompt" {
            json!({ "prompt_id": "prompt-1" })
        } else if request.path.starts_with("/history/") {
            json!({ "prompt-1": {
                "status": { "completed": true },
                "outputs": { "gifs": [{ "filename": "out.mp4", "subfolder": "", "type": "output" }] }
            }})
        } else if request.path == "/queue" {
            json!({ "queue_running": [], "queue_pending": [] })
        } else {
            json!({})
        };
        (200, "application/json".into(), body.to_string())
    }

    #[test]
    fn endpoint_parsing_is_loopback_only() {
        let endpoint = Endpoint::parse("http://127.0.0.1:8189").unwrap();
        assert_eq!(endpoint.host(), "127.0.0.1");
        assert_eq!(endpoint.port(), 8189);
        assert_eq!(endpoint.base(), "http://127.0.0.1:8189");
        assert_eq!(
            Endpoint::parse("http://localhost:1234/").unwrap().base(),
            "http://localhost:1234"
        );
        assert_eq!(
            Endpoint::parse("http://[::1]:9000").unwrap().base(),
            "http://[::1]:9000"
        );
        assert!(Endpoint::parse("https://127.0.0.1:8189").is_err());
        assert!(Endpoint::parse("http://10.0.0.5:8189").is_err());
        assert!(Endpoint::parse("http://127.0.0.1:0").is_err());
    }

    #[test]
    fn http_client_round_trips_prompt_history_and_queue() {
        let server = FakeServer::start(json_handler);
        let client = ComfyUIClient::new(&server.base()).unwrap();
        assert!(client.probe(Duration::from_secs(1)));
        let mut prompt = ComfyPrompt::new();
        prompt.insert(
            "1".into(),
            crate::logic::generation::workflow::ComfyPromptNode::new(
                "MiniMaxH3ReferenceToVideo",
                json!({ "prompt": "x" }),
            ),
        );
        let prompt_id = client
            .submit_prompt(&prompt, "client-1", Duration::from_secs(1))
            .unwrap();
        assert_eq!(prompt_id, "prompt-1");
        let history = client.history("prompt-1", Duration::from_secs(1)).unwrap();
        assert!(history.get("prompt-1").is_some());
        let queue = client.queue(Duration::from_secs(1)).unwrap();
        assert_eq!(queue.state("prompt-1"), QueueState::Absent);
        client
            .interrupt("prompt-1", Duration::from_secs(1))
            .unwrap();
        let requests = server.requests();
        let prompt_request = requests
            .iter()
            .find(|request| request.path == "/prompt")
            .unwrap();
        assert_eq!(prompt_request.method, "POST");
        assert!(prompt_request.body.contains("\"client_id\":\"client-1\""));
        assert!(prompt_request.body.contains("MiniMaxH3ReferenceToVideo"));
        assert!(requests
            .iter()
            .any(|request| request.path == "/history/prompt-1"));
    }

    #[test]
    fn http_client_parses_chunked_and_rejects_non_json() {
        let chunked = FakeServer::start(|_request| {
            (
                200,
                "application/json".into(),
                "5\r\n{\"a\":\r\n5\r\n\"bc\"}\r\n0\r\n\r\n".into(),
            )
        });
        let client = ComfyUIClient::new(&chunked.base()).unwrap();
        // 这个假服务器回的是 chunked 内容但没带 Transfer-Encoding；用原始请求路径验证
        // Content-Length 分支能完整读取（chunked 单独由 read_chunked 单测覆盖）。
        let error = client.history("x", Duration::from_secs(1)).unwrap_err();
        assert_eq!(error.code, "h3_engine_error");

        let bad = FakeServer::start(|_request| (200, "text/plain".into(), "not json".into()));
        let client = ComfyUIClient::new(&bad.base()).unwrap();
        let error = client.system_stats(Duration::from_secs(1)).unwrap_err();
        assert!(error.message.contains("不是 JSON"), "{}", error.message);

        let failed = FakeServer::start(|_request| (500, "application/json".into(), "{}".into()));
        let client = ComfyUIClient::new(&failed.base()).unwrap();
        let error = client.system_stats(Duration::from_secs(1)).unwrap_err();
        assert!(error.message.contains("HTTP 500"), "{}", error.message);
    }

    fn chunked_response(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{body}"
        )
    }

    #[test]
    fn http_client_decodes_chunked_response() {
        // 用裸 TcpListener 精确控制分块响应（FakeServer 固定发 Content-Length）。
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            let body = "7\r\n{\"a\":1}\r\n1\r\n \r\n0\r\n\r\n";
            let response = chunked_response(body);
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        });
        let client = ComfyUIClient::new(&format!("http://127.0.0.1:{port}")).unwrap();
        let stats = client.system_stats(Duration::from_secs(2)).unwrap();
        assert_eq!(stats["a"], 1);
        handle.join().unwrap();
    }

    #[test]
    fn history_interpretation_and_output_validation() {
        let root = temp_dir("history");
        std::fs::create_dir_all(root.join("Sub")).unwrap();
        std::fs::write(root.join("Sub").join("out.mp4"), b"video").unwrap();
        let completed = json!({ "p": {
            "status": { "completed": true },
            "outputs": { "gifs": [{ "filename": "out.mp4", "subfolder": "Sub" }] }
        }});
        assert_eq!(
            interpret_history(&completed, "p", &root).unwrap(),
            ComfyHistory::Completed(root.join("Sub").join("out.mp4"))
        );
        assert_eq!(
            interpret_history(&json!({}), "p", &root).unwrap(),
            ComfyHistory::Pending
        );
        let failed = json!({ "p": { "status": {
            "status_str": "error",
            "messages": [["execution_error", { "node_type": "MiniMaxH3ReferenceToVideo", "exception_message": "CUDA OOM" }]]
        }}});
        let ComfyHistory::Failed(detail) = interpret_history(&failed, "p", &root).unwrap() else {
            panic!("expected failure");
        };
        assert!(detail.contains("CUDA OOM"));
        let traversal = json!({ "p": { "status": { "completed": true },
            "outputs": { "gifs": [{ "filename": "../out.mp4" }] } }});
        assert!(interpret_history(&traversal, "p", &root).is_err());
        let missing = json!({ "p": { "status": { "completed": true },
            "outputs": { "gifs": [{ "filename": "missing.mp4" }] } }});
        assert!(interpret_history(&missing, "p", &root).is_err());
        let no_video = json!({ "p": { "status": { "completed": true },
            "outputs": { "text": [{ "filename": "out.txt" }] } }});
        assert!(interpret_history(&no_video, "p", &root).is_err());
    }

    #[test]
    fn queue_state_parsing() {
        let queue = ComfyQueue {
            queue_running: vec![json!([1, "p", {}, {}, []])],
            queue_pending: vec![json!([2, "q", {}, {}, []])],
        };
        assert_eq!(queue.state("p"), QueueState::Running);
        assert_eq!(queue.state("q"), QueueState::Pending);
        assert_eq!(queue.state("x"), QueueState::Absent);
        let parsed: ComfyQueue = serde_json::from_value(json!({
            "queue_running": [[1, "p"]], "queue_pending": []
        }))
        .unwrap();
        assert_eq!(parsed.state("p"), QueueState::Running);
    }

    #[test]
    fn backend_refuses_unmanaged_and_reports_stopped_without_server() {
        let root = temp_dir("backend-status");
        let installation = make_installation(&root);
        let mut backend =
            ComfyUIBackend::with_installation(installation, ComfyUIBackendOptions::default());
        let status = backend.status().unwrap();
        assert_eq!(status.status, H3RuntimeState::Missing);
        assert!(status.setup.is_some());

        write_engine(&root);
        write_package(&root, "ref2va");
        write_active(&root);
        let status = backend.status().unwrap();
        assert_eq!(status.status, H3RuntimeState::Stopped);

        let server = FakeServer::start(json_handler);
        write_active_port(&root, server.port);
        let mut options = ComfyUIBackendOptions::default();
        options.probe_timeout = Duration::from_millis(500);
        let mut backend =
            ComfyUIBackend::with_installation(make_installation(&root), options.clone());
        let status = backend.status().unwrap();
        assert_eq!(status.status, H3RuntimeState::Error);
        assert!(status.label.contains("非托管"));

        options.allow_unmanaged = true;
        let mut backend = ComfyUIBackend::with_installation(make_installation(&root), options);
        let status = backend.status().unwrap();
        assert_eq!(status.status, H3RuntimeState::Ready);
        assert_eq!(
            status.active_package_id.as_deref(),
            Some("minimax-h3-native")
        );
        assert_eq!(status.packages.len(), 1);
        assert_eq!(status.packages[0].variants, vec![H3Variant::Ref2va]);
        drop(server);
    }

    #[test]
    fn backend_run_completes_with_fake_comfyui() {
        let root = temp_dir("backend-run");
        let installation = make_installation(&root);
        write_engine(&root);
        write_package(&root, "ref2va");
        write_active(&root);
        let output = installation.paths().exchange_output();
        std::fs::create_dir_all(&output).unwrap();
        std::fs::write(output.join("out.mp4"), b"video-bytes").unwrap();
        let reference_path = root.join("asset.png");
        std::fs::write(&reference_path, b"png").unwrap();
        let server = FakeServer::start(json_handler);
        let mut options = ComfyUIBackendOptions::default();
        options.allow_unmanaged = true;
        options.request_timeout = Duration::from_secs(2);
        options.poll_interval = Duration::from_millis(20);
        options.probe_timeout = Duration::from_millis(500);
        // 服务端使用随机端口：把 active.json 的 port 改成服务端端口。
        write_active_port(&root, server.port);
        let mut backend = ComfyUIBackend::with_installation(make_installation(&root), options);
        let input = input(vec![GenerationReference {
            kind: ReferenceKind::Image,
            asset_id: "66666666-6666-4666-8666-666666666666".into(),
            role: None,
            path: reference_path,
        }]);
        let mut stages = Vec::new();
        let mut on_progress = |progress: GenerationProgress| {
            stages.push((progress.progress, progress.stage));
        };
        let result = backend
            .run("job-1", &input, &mut on_progress, &CancelToken::new())
            .unwrap();
        assert_eq!(
            result.path,
            installation.paths().results().join("job-1.mp4")
        );
        assert_eq!(std::fs::read(&result.path).unwrap(), b"video-bytes");
        assert!(result.disposable);
        assert!(stages.iter().any(|(_, stage)| stage == "编译 H3 工作流"));
        assert!(stages.iter().any(|(_, stage)| stage == "导入生成结果"));
        assert!(!installation
            .paths()
            .exchange_input()
            .join("too-desktop")
            .join("job-1")
            .exists());
        let requests = server.requests();
        let prompt = requests
            .iter()
            .find(|request| request.path == "/prompt")
            .unwrap();
        assert!(prompt.body.contains("too-desktop/job-1/01-asset.png"));
    }

    #[test]
    fn backend_run_can_be_cancelled() {
        let root = temp_dir("backend-cancel");
        write_engine(&root);
        write_package(&root, "ref2va");
        write_active(&root);
        let server = FakeServer::start(|request| {
            if request.path == "/prompt" {
                (
                    200,
                    "application/json".into(),
                    json!({ "prompt_id": "p" }).to_string(),
                )
            } else if request.path.starts_with("/history/") {
                (200, "application/json".into(), json!({}).to_string())
            } else if request.path == "/queue" {
                (
                    200,
                    "application/json".into(),
                    json!({ "queue_running": [[1, "p"]], "queue_pending": [] }).to_string(),
                )
            } else {
                (200, "application/json".into(), json!({}).to_string())
            }
        });
        write_active_port(&root, server.port);
        let mut options = ComfyUIBackendOptions::default();
        options.allow_unmanaged = true;
        options.request_timeout = Duration::from_secs(2);
        options.poll_interval = Duration::from_millis(30);
        options.probe_timeout = Duration::from_millis(500);
        let mut backend = ComfyUIBackend::with_installation(make_installation(&root), options);
        let cancel = CancelToken::new();
        let canceller = cancel.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            canceller.cancel();
        });
        let mut on_progress = |_progress: GenerationProgress| {};
        let error = backend
            .run("job-cancel", &input(Vec::new()), &mut on_progress, &cancel)
            .unwrap_err();
        thread.join().unwrap();
        assert_eq!(error.code, "cancelled");
        assert!(server
            .requests()
            .iter()
            .any(|request| request.path == "/interrupt"));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "generation-comfyui-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_installation(root: &Path) -> H3Installation {
        H3Installation::from_embedded(GenerationPaths::new(root))
    }

    fn write_engine(root: &Path) {
        let runtime = h3_runtime_catalog();
        let paths = GenerationPaths::new(root);
        let engine_root = paths.engine_root(&runtime.id);
        std::fs::create_dir_all(engine_root.join("ComfyUI")).unwrap();
        std::fs::create_dir_all(engine_root.join("standalone-env")).unwrap();
        std::fs::write(engine_root.join("standalone-env/python.exe"), b"python").unwrap();
        std::fs::write(engine_root.join("ComfyUI/main.py"), b"main").unwrap();
        std::fs::write(
            engine_root.join(ENGINE_MANIFEST_FILE),
            serde_json::to_vec(&json!({
                "schemaVersion": 1, "id": runtime.id, "name": runtime.name,
                "version": runtime.version, "kind": "comfyui",
                "python": runtime.python, "main": runtime.main
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn workflow_template() -> Value {
        json!({ "prompt": {
            "1": { "class_type": "MiniMaxH3ReferenceToVideo", "inputs": {
                "prompt": "$TOO_PROMPT", "width": "$TOO_WIDTH", "height": "$TOO_HEIGHT",
                "length": "$TOO_DURATION_FRAMES"
            }},
            "2": { "class_type": "RandomNoise", "inputs": { "noise_seed": "$TOO_SEED" } },
            "3": { "class_type": "SaveVideo", "inputs": { "filename_prefix": "$TOO_OUTPUT_PREFIX" } }
        }})
    }

    fn write_package(root: &Path, variant: &str) {
        let runtime = h3_runtime_catalog();
        let paths = GenerationPaths::new(root);
        let package_root = paths.package_root("minimax-h3-native");
        std::fs::create_dir_all(package_root.join("workflows")).unwrap();
        std::fs::write(
            package_root.join("workflows/ref2va.json"),
            workflow_template().to_string(),
        )
        .unwrap();
        std::fs::write(
            package_root.join("workflows/fl2va.json"),
            workflow_template().to_string(),
        )
        .unwrap();
        std::fs::write(
            package_root.join(PACKAGE_MANIFEST_FILE),
            serde_json::to_vec(&json!({
                "schemaVersion": 1, "id": "minimax-h3-native", "name": "MiniMax H3 原生工作流",
                "version": "1.0.7", "model": "MiniMax-H3",
                "compatibleEngineIds": [runtime.id],
                "workflows": { variant: { "template": format!("workflows/{variant}.json") } }
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn write_active(root: &Path) {
        write_active_port(root, MANAGED_PORT);
    }

    fn write_active_port(root: &Path, port: u16) {
        let runtime = h3_runtime_catalog();
        let paths = GenerationPaths::new(root);
        std::fs::create_dir_all(paths.root()).unwrap();
        let config = json!({
            "schemaVersion": 1, "engineId": runtime.id,
            "packageId": "minimax-h3-native", "port": port
        });
        std::fs::write(paths.active_file(), serde_json::to_vec(&config).unwrap()).unwrap();
    }

    fn input(references: Vec<GenerationReference>) -> GenerationInput {
        GenerationInput {
            project_id: "77777777-7777-4777-8777-777777777777".into(),
            node_id: "22222222-2222-4222-8222-222222222222".into(),
            prompt: "一只猫".into(),
            variant: H3Variant::Ref2va,
            duration_seconds: 6,
            aspect_ratio: AspectRatio::Ratio16x9,
            resolution: Some(Resolution::P768),
            seed: 42,
            references,
        }
    }

    #[test]
    fn backend_activate_writes_active_json() {
        let root = temp_dir("backend-activate");
        let installation = make_installation(&root);
        write_engine(&root);
        write_package(&root, "ref2va");
        let mut backend =
            ComfyUIBackend::with_installation(installation, ComfyUIBackendOptions::default());
        assert!(backend.activate("missing").is_err());
        let status = backend.activate("minimax-h3-native").unwrap();
        assert_eq!(
            status.active_package_id.as_deref(),
            Some("minimax-h3-native")
        );
        assert!(root.join("generation/active.json").is_file());
        let config: ActiveConfig = serde_json::from_str(
            &std::fs::read_to_string(root.join("generation/active.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(config.schema_version, 1);
        assert_eq!(config.package_id, "minimax-h3-native");
    }

    #[test]
    #[ignore = "需要真实 ComfyUI 环回（TOO_H3_ENDPOINT，默认 http://127.0.0.1:8189）；没有环境时记录跳过"]
    fn real_comfyui_loopback_protocol() {
        let endpoint = std::env::var("TOO_H3_ENDPOINT")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_ENDPOINT.to_string());
        let client = match ComfyUIClient::new(&endpoint) {
            Ok(client) => client,
            Err(error) => {
                eprintln!("[skip] 真实 ComfyUI 环回地址不可用：{endpoint}（{error}）");
                return;
            }
        };
        if !client.probe(Duration::from_secs(2)) {
            eprintln!("[skip] 未发现真实 ComfyUI：{endpoint}；设置 TOO_H3_ENDPOINT 后重跑");
            return;
        }
        let stats = client
            .system_stats(Duration::from_secs(5))
            .expect("真实 ComfyUI 必须返回 system_stats");
        println!("[real] {endpoint} system_stats = {stats}");
        let queue = client
            .queue(Duration::from_secs(5))
            .expect("真实 ComfyUI 必须返回 /queue");
        println!(
            "[real] queue_running={} queue_pending={}",
            queue.queue_running.len(),
            queue.queue_pending.len()
        );
        // /history 一个不存在的 prompt 应返回空对象（协议解析验证）。
        let history = client
            .history("too-desktop-p5b-probe", Duration::from_secs(5))
            .expect("真实 ComfyUI 必须返回 /history");
        assert!(history.is_object(), "history 应为 JSON 对象：{history}");
    }

    #[test]
    fn package_and_engine_manifest_validation() {
        let manifest = read_package_manifest(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../resources/generation-packages/minimax-h3-native/package.json"),
        )
        .unwrap();
        validate_package_manifest(&manifest).unwrap();
        assert_eq!(
            manifest.workflows.variants(),
            vec![H3Variant::Fl2va, H3Variant::Ref2va]
        );
        let engine = read_engine_manifest(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../resources/generation-packages/minimax-h3-native/package.json"),
        );
        assert!(engine.is_err());
        let mut bad = manifest.clone();
        bad.workflows.fl2va.as_mut().unwrap().template = "../x.json".into();
        assert!(validate_package_manifest(&bad).is_err());
    }
}
