//! 生成任务模型与状态机（P5b）。
//!
//! 契约来源：`packages/contracts/index.ts:181-197`（`generationJobSchema` /
//! `GenerationAttention`）与 `packages/contracts/index.ts:201-215`（H3 安装/运行时状态）。
//!
//! 状态机与 `packages/generation/service.ts` 一致：
//!
//! ```text
//! queued ─┬─> preparing ──> running ─┬─> succeeded
//!         │       │                  ├─> cancelling ─> cancelled
//!         │       ├─> cancelling ────┘
//!         │       └─> failed
//!         ├─> cancelled
//!         └─> failed（上次运行被中断的恢复）
//! ```

use serde::{Deserialize, Serialize};

use crate::logic::generation::project::{require_text, require_uuid, H3GenerationRequest};
use crate::logic::generation::GenerationError;
use crate::logic::store::contracts::now_iso;

/// 任务阶段文案上限（`generationJobSchema.stage.max(200)`）。
pub const MAX_STAGE: usize = 200;
/// 任务错误文案上限（`generationJobSchema.error.max(2000)`）。
pub const MAX_JOB_ERROR: usize = 2000;
/// 合并描述上限（`preparation.prompt.max(40000)`）。
pub const MAX_PREPARATION_PROMPT: usize = 40_000;

/// 生成任务状态（`generationJobSchema.state`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GenerationJobState {
    /// 排队中。
    Queued,
    /// 准备本地生成。
    Preparing,
    /// 正在生成。
    Running,
    /// 已请求取消，等待引擎清理。
    Cancelling,
    /// 成功。
    Succeeded,
    /// 已取消。
    Cancelled,
    /// 失败。
    Failed,
}

impl GenerationJobState {
    /// JSON 字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Preparing => "preparing",
            Self::Running => "running",
            Self::Cancelling => "cancelling",
            Self::Succeeded => "succeeded",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    /// 是否处于「可取消/进行中」集合（`service.ts` 的 busy 判定）。
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Preparing | Self::Running | Self::Cancelling
        )
    }

    /// 是否终态。
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Cancelled | Self::Failed)
    }

    /// 状态机允许的迁移。
    pub const fn can_transition_to(self, next: Self) -> bool {
        match self {
            Self::Queued => matches!(
                next,
                Self::Preparing | Self::Cancelling | Self::Cancelled | Self::Failed
            ),
            Self::Preparing => matches!(
                next,
                Self::Running | Self::Cancelling | Self::Cancelled | Self::Failed
            ),
            Self::Running => matches!(
                next,
                Self::Cancelling | Self::Succeeded | Self::Cancelled | Self::Failed
            ),
            Self::Cancelling => matches!(next, Self::Cancelled | Self::Failed),
            Self::Succeeded | Self::Cancelled | Self::Failed => false,
        }
    }
}

/// H3 意图准备记录（`generationJobSchema.preparation`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreparationRecord {
    /// 版本（≤80）。
    pub version: String,
    /// 模型名（≤120）。
    pub model: String,
    /// 模型摘要（≤80）。
    pub digest: String,
    /// 编译后的描述（≤40000）。
    pub prompt: String,
    /// 缓存键（长度恰好 64）。
    pub key: String,
    /// 是否命中缓存。
    pub cached: bool,
    /// 耗时毫秒。
    pub duration_ms: f64,
}

impl PreparationRecord {
    /// 校验。
    pub fn validate(&self) -> Result<(), GenerationError> {
        require_text(&self.version, "preparation.version", 80)?;
        require_text(&self.model, "preparation.model", 120)?;
        require_text(&self.digest, "preparation.digest", 80)?;
        require_text(&self.prompt, "preparation.prompt", MAX_PREPARATION_PROMPT)?;
        if self.key.chars().count() != 64 {
            return Err(GenerationError::invalid("preparation.key 长度需为 64"));
        }
        if !self.duration_ms.is_finite() || self.duration_ms < 0.0 {
            return Err(GenerationError::invalid(
                "preparation.durationMs 需为非负数",
            ));
        }
        Ok(())
    }
}

/// 生成包版本引用（`generationJobSchema.package`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationPackageRef {
    /// 包 id（≤120）。
    pub id: String,
    /// 包版本（≤120）。
    pub version: String,
}

/// 生成任务（`generationJobSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationJob {
    /// 任务 id（uuid）。
    pub id: String,
    /// 工程 id（uuid）。
    pub project_id: String,
    /// 生成节点 id（uuid）。
    pub node_id: String,
    /// 状态。
    pub state: GenerationJobState,
    /// 进度 0–1。
    pub progress: f64,
    /// 阶段文案（≤200）。
    pub stage: String,
    /// 创建时间。
    pub created_at: String,
    /// 更新时间。
    pub updated_at: String,
    /// 输出素材 id（uuid）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_asset_id: Option<String>,
    /// 失败文案（≤2000）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 提交时的输入快照。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<H3GenerationRequest>,
    /// 本地意图准备记录。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preparation: Option<PreparationRecord>,
    /// 所用生成包。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<GenerationPackageRef>,
}

impl GenerationJob {
    /// 新建排队任务（`service.ts:124`）。
    pub fn queued(
        project_id: impl Into<String>,
        node_id: impl Into<String>,
        input: H3GenerationRequest,
        package: GenerationPackageRef,
        stage: impl Into<String>,
    ) -> Self {
        let now = now_iso();
        Self {
            id: crate::logic::store::contracts::new_uuid(),
            project_id: project_id.into(),
            node_id: node_id.into(),
            state: GenerationJobState::Queued,
            progress: 0.0,
            stage: truncate_chars(&stage.into(), MAX_STAGE),
            created_at: now.clone(),
            updated_at: now,
            output_asset_id: None,
            error: None,
            input: Some(input),
            preparation: None,
            package: Some(package),
        }
    }

    /// 状态迁移（非法迁移拒绝；同时刷新 `updatedAt`）。
    pub fn transition(
        &mut self,
        next: GenerationJobState,
        stage: impl Into<String>,
    ) -> Result<(), GenerationError> {
        if !self.state.can_transition_to(next) {
            return Err(GenerationError::invalid(format!(
                "生成任务状态不能从 {} 变为 {}",
                self.state.as_str(),
                next.as_str()
            )));
        }
        self.state = next;
        self.stage = truncate_chars(&stage.into(), MAX_STAGE);
        self.updated_at = now_iso();
        Ok(())
    }

    /// 更新进度/阶段（不校验迁移；调用方先 [`GenerationJob::transition`]）。
    pub fn set_progress(
        &mut self,
        progress: f64,
        stage: impl Into<String>,
    ) -> Result<(), GenerationError> {
        if !progress.is_finite() || !(0.0..=1.0).contains(&progress) {
            return Err(GenerationError::invalid("生成进度需在 0–1 之间"));
        }
        self.progress = progress;
        self.stage = truncate_chars(&stage.into(), MAX_STAGE);
        self.updated_at = now_iso();
        Ok(())
    }

    /// 完成：`succeeded / 1.0 / 输出素材`。
    pub fn finish_succeeded(
        &mut self,
        output_asset_id: impl Into<String>,
    ) -> Result<(), GenerationError> {
        self.transition(GenerationJobState::Succeeded, "已加入素材库")?;
        self.progress = 1.0;
        self.output_asset_id = Some(output_asset_id.into());
        self.error = None;
        Ok(())
    }

    /// 失败：保留进度上限 0.99，阶段加 `· 失败`（`service.ts:197`）。
    pub fn finish_failed(&mut self, error: impl Into<String>) -> Result<(), GenerationError> {
        let stage = truncate_chars(&format!("{} · 失败", self.stage), MAX_STAGE);
        self.transition(GenerationJobState::Failed, stage)?;
        self.progress = self.progress.min(0.99);
        self.error = Some(truncate_chars(&error.into(), MAX_JOB_ERROR));
        Ok(())
    }

    /// 取消：进度归零，错误清空。
    pub fn finish_cancelled(&mut self) -> Result<(), GenerationError> {
        self.transition(GenerationJobState::Cancelled, "已取消")?;
        self.progress = 0.0;
        self.error = None;
        Ok(())
    }

    /// 校验（`generationJobSchema.parse` 语义）。
    pub fn validate(&self) -> Result<(), GenerationError> {
        require_uuid(&self.id, "任务 id")?;
        require_uuid(&self.project_id, "projectId")?;
        require_uuid(&self.node_id, "nodeId")?;
        if !self.progress.is_finite() || !(0.0..=1.0).contains(&self.progress) {
            return Err(GenerationError::invalid("progress 需在 0–1 之间"));
        }
        require_text(&self.stage, "stage", MAX_STAGE)?;
        if !is_iso_datetime(&self.created_at) {
            return Err(GenerationError::invalid("createdAt 不是 ISO-8601 时间"));
        }
        if !is_iso_datetime(&self.updated_at) {
            return Err(GenerationError::invalid("updatedAt 不是 ISO-8601 时间"));
        }
        if let Some(output) = &self.output_asset_id {
            require_uuid(output, "outputAssetId")?;
        }
        if let Some(error) = &self.error {
            require_text(error, "error", MAX_JOB_ERROR)?;
        }
        if let Some(input) = &self.input {
            input.validate()?;
        }
        if let Some(preparation) = &self.preparation {
            preparation.validate()?;
        }
        if let Some(package) = &self.package {
            require_text(&package.id, "package.id", 120)?;
            require_text(&package.version, "package.version", 120)?;
        }
        Ok(())
    }
}

/// 生成任务长时间没有进展时的注意事件（`GenerationAttention`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationAttention {
    /// 任务 id。
    pub job_id: String,
    /// 本事件检出时间。
    pub detected_at: String,
    /// 最后一次观察到进展的时间。
    pub last_activity_at: String,
    /// 当时阶段。
    pub stage: String,
    /// 原因。
    pub reason: GenerationAttentionReason,
}

/// 注意事件原因（`GenerationAttention.reason`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GenerationAttentionReason {
    /// 长时间没有新进展。
    NoProgress,
    /// 引擎状态查询连续失败。
    StatusUnavailable,
}

/// 阶段文案按字符截断（zod `.max(200)` 会拒绝而不是截断；服务层写状态时截断）。
pub(crate) fn truncate_chars(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    value.chars().take(max).collect()
}

/// zod `.datetime()` 的等价校验（必须有 `T` 与时区偏移）。
pub(crate) fn is_iso_datetime(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    let digits = |start: usize, end: usize| -> Option<u32> {
        let slice = value.get(start..end)?;
        if slice.bytes().all(|byte| byte.is_ascii_digit()) {
            slice.parse().ok()
        } else {
            None
        }
    };
    let Some(year) = digits(0, 4) else {
        return false;
    };
    if bytes[4] != b'-' {
        return false;
    }
    let Some(month) = digits(5, 7) else {
        return false;
    };
    if bytes[7] != b'-' {
        return false;
    }
    let Some(day) = digits(8, 10) else {
        return false;
    };
    if bytes[10] != b'T' {
        return false;
    }
    let Some(hour) = digits(11, 13) else {
        return false;
    };
    if bytes[13] != b':' {
        return false;
    }
    let Some(minute) = digits(14, 16) else {
        return false;
    };
    if bytes[16] != b':' {
        return false;
    }
    let Some(second) = digits(17, 19) else {
        return false;
    };
    if year == 0 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return false;
    }
    let mut index = 19;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == start {
            return false;
        }
    }
    match bytes.get(index) {
        Some(b'Z') => index + 1 == bytes.len(),
        Some(b'+') | Some(b'-') => {
            if bytes.len() != index + 6 || bytes[index + 3] != b':' {
                return false;
            }
            let Some(offset_hour) = digits(index + 1, index + 3) else {
                return false;
            };
            let Some(offset_minute) = digits(index + 4, index + 6) else {
                return false;
            };
            offset_hour <= 23 && offset_minute <= 59
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::project::{
        AspectRatio, H3Reference, H3Variant, ReferenceKind, Resolution,
    };
    use serde_json::json;

    fn request() -> H3GenerationRequest {
        H3GenerationRequest {
            project_id: "77777777-7777-4777-8777-777777777777".into(),
            node_id: "22222222-2222-4222-8222-222222222222".into(),
            prompt: "一只猫".into(),
            variant: H3Variant::Ref2va,
            duration_seconds: 6,
            aspect_ratio: AspectRatio::Ratio16x9,
            resolution: Some(Resolution::P768),
            seed: 1,
            references: vec![H3Reference {
                kind: ReferenceKind::Image,
                asset_id: "66666666-6666-4666-8666-666666666666".into(),
                role: None,
            }],
        }
    }

    fn make_job() -> GenerationJob {
        GenerationJob::queued(
            "77777777-7777-4777-8777-777777777777",
            "22222222-2222-4222-8222-222222222222",
            request(),
            GenerationPackageRef {
                id: "minimax-h3-native".into(),
                version: "1.0.7".into(),
            },
            "等待本地生成引擎",
        )
    }

    #[test]
    fn queued_to_running_to_succeeded() {
        let mut job = make_job();
        assert_eq!(job.state, GenerationJobState::Queued);
        job.transition(GenerationJobState::Preparing, "准备本地生成")
            .unwrap();
        job.set_progress(0.01, "准备本地生成").unwrap();
        job.transition(GenerationJobState::Running, "引擎正在生成")
            .unwrap();
        job.set_progress(0.45, "H3 采样 9 / 20").unwrap();
        job.finish_succeeded("88888888-8888-4888-8888-888888888888")
            .unwrap();
        assert_eq!(job.state, GenerationJobState::Succeeded);
        assert_eq!(job.progress, 1.0);
        assert_eq!(job.stage, "已加入素材库");
        assert_eq!(
            job.output_asset_id.as_deref(),
            Some("88888888-8888-4888-8888-888888888888")
        );
        assert!(job.validate().is_ok());
        assert!(job.state.is_terminal());
    }

    #[test]
    fn queued_cancel_and_running_cancel() {
        let mut queued = make_job();
        queued.finish_cancelled().unwrap();
        assert_eq!(queued.state, GenerationJobState::Cancelled);
        assert_eq!(queued.progress, 0.0);

        let mut running = make_job();
        running
            .transition(GenerationJobState::Preparing, "准备本地生成")
            .unwrap();
        running
            .transition(GenerationJobState::Running, "引擎正在生成")
            .unwrap();
        running
            .transition(GenerationJobState::Cancelling, "正在取消，等待引擎清理")
            .unwrap();
        running.finish_cancelled().unwrap();
        assert_eq!(running.state, GenerationJobState::Cancelled);
    }

    #[test]
    fn running_failure_keeps_progress_below_one() {
        let mut job = make_job();
        job.transition(GenerationJobState::Preparing, "准备本地生成")
            .unwrap();
        job.transition(GenerationJobState::Running, "引擎正在生成")
            .unwrap();
        job.set_progress(1.0, "生成完成").unwrap();
        job.finish_failed("执行 H3 工作流失败").unwrap();
        assert_eq!(job.state, GenerationJobState::Failed);
        assert_eq!(job.progress, 0.99);
        assert!(job.stage.ends_with("· 失败"));
        assert_eq!(job.error.as_deref(), Some("执行 H3 工作流失败"));
    }

    #[test]
    fn illegal_transitions_are_rejected() {
        let mut job = make_job();
        assert!(job.transition(GenerationJobState::Running, "x").is_err());
        assert!(job.transition(GenerationJobState::Succeeded, "x").is_err());
        job.transition(GenerationJobState::Preparing, "准备")
            .unwrap();
        job.transition(GenerationJobState::Running, "生成").unwrap();
        job.finish_succeeded("88888888-8888-4888-8888-888888888888")
            .unwrap();
        assert!(job.transition(GenerationJobState::Running, "x").is_err());
        assert!(job.set_progress(1.5, "x").is_err());
        assert!(job.set_progress(f64::NAN, "x").is_err());
    }

    #[test]
    fn job_round_trips_with_preparation() {
        let mut job = make_job();
        job.preparation = Some(PreparationRecord {
            version: "h3-intent-1".into(),
            model: "qwen".into(),
            digest: "abc".into(),
            prompt: "subject_definitions:\n".into(),
            key: "a".repeat(64),
            cached: false,
            duration_ms: 12.5,
        });
        job.validate().unwrap();
        let value = serde_json::to_value(&job).unwrap();
        assert_eq!(value["state"], "queued");
        assert_eq!(value["preparation"]["durationMs"], 12.5);
        let back: GenerationJob = serde_json::from_value(value).unwrap();
        assert_eq!(back, job);

        let mut value = serde_json::to_value(&job).unwrap();
        value["unknown"] = json!(1);
        assert!(serde_json::from_value::<GenerationJob>(value).is_err());
    }

    #[test]
    fn validate_rejects_bad_fields() {
        let mut job = make_job();
        job.state = GenerationJobState::Running;
        job.progress = 2.0;
        assert!(job.validate().is_err());

        let mut job = make_job();
        job.stage = "x".repeat(MAX_STAGE + 1);
        assert!(job.validate().is_err());

        let mut job = make_job();
        job.error = Some("x".repeat(MAX_JOB_ERROR + 1));
        assert!(job.validate().is_err());

        let mut job = make_job();
        job.output_asset_id = Some("not-a-uuid".into());
        assert!(job.validate().is_err());

        let mut job = make_job();
        job.created_at = "2026-11-28 10:00:00".into();
        assert!(job.validate().is_err());
    }

    #[test]
    fn datetime_validation_matches_zod_shape() {
        assert!(is_iso_datetime("2026-11-28T10:00:00.000Z"));
        assert!(is_iso_datetime("2026-11-28T10:00:00Z"));
        assert!(is_iso_datetime("2026-11-28T10:00:00.1+08:00"));
        assert!(!is_iso_datetime("2026-11-28T10:00:00"));
        assert!(!is_iso_datetime("2026-13-28T10:00:00Z"));
        assert!(!is_iso_datetime("2026-11-28T24:00:00Z"));
        assert!(!is_iso_datetime("not-a-date"));
    }

    #[test]
    fn attention_serializes_camel_case() {
        let attention = GenerationAttention {
            job_id: "22222222-2222-4222-8222-222222222222".into(),
            detected_at: "2026-11-28T10:00:00.000Z".into(),
            last_activity_at: "2026-11-28T09:00:00.000Z".into(),
            stage: "引擎正在生成".into(),
            reason: GenerationAttentionReason::NoProgress,
        };
        let value = serde_json::to_value(&attention).unwrap();
        assert_eq!(value["jobId"], attention.job_id);
        assert_eq!(value["lastActivityAt"], attention.last_activity_at);
        assert_eq!(value["reason"], "no-progress");
        assert_eq!(
            serde_json::from_value::<GenerationAttentionReason>(json!("status-unavailable"))
                .unwrap(),
            GenerationAttentionReason::StatusUnavailable
        );
    }
}
