//! AI 创作工程模型（P5b）：项目 / 节点 / 边 / 端口 / 参数。
//!
//! 与 `packages/contracts/index.ts:137-196` 的 zod schema 一一对应：
//!
//! - 节点是 `kind` 判别联合（serde 内部 tag = `kind`，字段 camelCase）；
//! - `.strict()` → 显式拒绝未知字段（节点用逐 kind 的字段结构 + `deny_unknown_fields`）；
//! - `.optional()` 的字段缺失允许、显式 `null` 拒绝；`assetId` 是「必填但可空」；
//! - `.superRefine()`（节点/连线 ID 唯一、连线端点存在且非自环）由 [`GenerationProject::validate`] 实现；
//! - `.trim()` 由 [`GenerationProject::normalize`] 在解析/保存时归一化。
//!
//! 数值字段用整数类型（`durationSeconds` / `seed` / `width` 等），与 TS 落盘时的
//! `JSON.stringify` 形式一致；位置/缩放用 `f64` 并校验有限性。

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::logic::generation::GenerationError;
use crate::logic::store::contracts::{is_uuid, trim};

/// 画布节点上限（`generationProjectSchema.nodes.max(64)`）。
pub const MAX_NODES: usize = 64;
/// 画布连线上限（`generationProjectSchema.edges.max(128)`）。
pub const MAX_EDGES: usize = 128;
/// 画布坐标范围（`canvasPositionSchema`）。
pub const CANVAS_LIMIT: f64 = 50_000.0;
/// 节点名长度（`z.string().trim().max(120)`）。
pub const MAX_NAME: usize = 120;
/// 文字节点/生成节点描述长度（`z.string().max(12000)`）。
pub const MAX_NODE_TEXT: usize = 12_000;
/// 生成任务输入里的合并描述长度（`h3InputSchema.prompt.max(800000)`）。
pub const MAX_INPUT_PROMPT: usize = 800_000;
/// 参考素材上限（`generationInputSchema.references.max(12)`）。
pub const MAX_REFERENCES: usize = 12;
/// 种子上限（`generationNodeSchema.seed.max(2147483647)`）。
pub const MAX_SEED: i64 = 2_147_483_647;
/// H3 时长下限（`durationSeconds.min(4)`）。
pub const MIN_DURATION_SECONDS: i64 = 4;
/// H3 时长上限（`durationSeconds.max(15)`）。
pub const MAX_DURATION_SECONDS: i64 = 15;
/// 视口缩放范围（`viewport.zoom.min(0.2).max(2)`）。
pub const MIN_ZOOM: f64 = 0.2;
/// 视口缩放范围。
pub const MAX_ZOOM: f64 = 2.0;

/// 节点种类（`generationNodeSchema` 的 `kind`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GenerationNodeKind {
    /// 文字提示。
    Prompt,
    /// 图片参考。
    ImageReference,
    /// 视频参考。
    VideoReference,
    /// 音频参考。
    AudioReference,
    /// H3 视频生成。
    H3Generate,
    /// 结果输出。
    Output,
}

impl GenerationNodeKind {
    /// 与 JSON 字面量一致的 id。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::ImageReference => "image-reference",
            Self::VideoReference => "video-reference",
            Self::AudioReference => "audio-reference",
            Self::H3Generate => "h3-generate",
            Self::Output => "output",
        }
    }

    /// 从 JSON 字面量解析。
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "prompt" => Some(Self::Prompt),
            "image-reference" => Some(Self::ImageReference),
            "video-reference" => Some(Self::VideoReference),
            "audio-reference" => Some(Self::AudioReference),
            "h3-generate" => Some(Self::H3Generate),
            "output" => Some(Self::Output),
            _ => None,
        }
    }

    /// 是否参考素材节点（带 `assetId`）。
    pub const fn is_reference(self) -> bool {
        matches!(
            self,
            Self::ImageReference | Self::VideoReference | Self::AudioReference
        )
    }
}

/// 连线角色（`generationEdgeSchema.role`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeRole {
    /// 普通参考。
    Reference,
    /// 首帧。
    FirstFrame,
    /// 尾帧。
    LastFrame,
}

impl EdgeRole {
    /// JSON 字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::FirstFrame => "first-frame",
            Self::LastFrame => "last-frame",
        }
    }

    /// 首/尾帧。
    pub const fn is_frame(self) -> bool {
        matches!(self, Self::FirstFrame | Self::LastFrame)
    }

    /// 中文标签（错误文案用）。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Reference => "参考",
            Self::FirstFrame => "首帧",
            Self::LastFrame => "尾帧",
        }
    }
}

/// H3 能力（`variant`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum H3Variant {
    /// 首尾帧。
    Fl2va,
    /// 全参考。
    Ref2va,
}

impl H3Variant {
    /// JSON 字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fl2va => "fl2va",
            Self::Ref2va => "ref2va",
        }
    }

    /// 中文标签（错误文案用）。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fl2va => "首尾帧",
            Self::Ref2va => "全参考",
        }
    }
}

/// 画幅比例（`generationNodeSchema.aspectRatio`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectRatio {
    /// 21:9。
    #[serde(rename = "21:9")]
    Ratio21x9,
    /// 16:9。
    #[serde(rename = "16:9")]
    Ratio16x9,
    /// 4:3。
    #[serde(rename = "4:3")]
    Ratio4x3,
    /// 1:1。
    #[serde(rename = "1:1")]
    Ratio1x1,
    /// 3:4。
    #[serde(rename = "3:4")]
    Ratio3x4,
    /// 9:16。
    #[serde(rename = "9:16")]
    Ratio9x16,
}

impl AspectRatio {
    /// JSON 字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ratio21x9 => "21:9",
            Self::Ratio16x9 => "16:9",
            Self::Ratio4x3 => "4:3",
            Self::Ratio1x1 => "1:1",
            Self::Ratio3x4 => "3:4",
            Self::Ratio9x16 => "9:16",
        }
    }

    /// 分子/分母。
    pub const fn pair(self) -> (f64, f64) {
        match self {
            Self::Ratio21x9 => (21.0, 9.0),
            Self::Ratio16x9 => (16.0, 9.0),
            Self::Ratio4x3 => (4.0, 3.0),
            Self::Ratio1x1 => (1.0, 1.0),
            Self::Ratio3x4 => (3.0, 4.0),
            Self::Ratio9x16 => (9.0, 16.0),
        }
    }
}

/// 分辨率（`generationResolutionSchema`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    /// 512p。
    #[serde(rename = "512p")]
    P512,
    /// 768p。
    #[serde(rename = "768p")]
    P768,
    /// 1024p。
    #[serde(rename = "1024p")]
    P1024,
}

impl Resolution {
    /// JSON 字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::P512 => "512p",
            Self::P768 => "768p",
            Self::P1024 => "1024p",
        }
    }

    /// 短边像素。
    pub const fn short_edge(self) -> f64 {
        match self {
            Self::P512 => 512.0,
            Self::P768 => 768.0,
            Self::P1024 => 1024.0,
        }
    }
}

/// 参考素材种类（`generationInputSchema.references[].kind`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReferenceKind {
    /// 图片。
    Image,
    /// 视频。
    Video,
    /// 音频。
    Audio,
}

impl ReferenceKind {
    /// JSON 字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }

    /// 中文标签（错误文案用，与 TS `compileH3Project` 的 `${kind} 素材` 一致）。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Image => "图片",
            Self::Video => "视频",
            Self::Audio => "音频",
        }
    }

    /// 参考节点种类 → 素材种类。
    pub const fn from_node_kind(kind: GenerationNodeKind) -> Option<Self> {
        match kind {
            GenerationNodeKind::ImageReference => Some(Self::Image),
            GenerationNodeKind::VideoReference => Some(Self::Video),
            GenerationNodeKind::AudioReference => Some(Self::Audio),
            _ => None,
        }
    }
}

/// 画布坐标（`canvasPositionSchema`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CanvasPosition {
    /// x（-50000..=50000）。
    pub x: f64,
    /// y（-50000..=50000）。
    pub y: f64,
}

impl CanvasPosition {
    /// 构造（不做范围校验）。
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// 夹到画布范围（`newGenerationNode` / `duplicateGenerationBranch`）。
    pub fn clamped(x: f64, y: f64) -> Self {
        Self {
            x: x.clamp(-CANVAS_LIMIT, CANVAS_LIMIT),
            y: y.clamp(-CANVAS_LIMIT, CANVAS_LIMIT),
        }
    }

    /// 校验有限性与范围。
    pub fn validate(&self, what: &str) -> Result<(), GenerationError> {
        for (name, value) in [("x", self.x), ("y", self.y)] {
            if !value.is_finite() || !(-CANVAS_LIMIT..=CANVAS_LIMIT).contains(&value) {
                return Err(GenerationError::invalid(format!(
                    "{what}.{name} 需在 -50000–50000 之间"
                )));
            }
        }
        Ok(())
    }
}

/// 画布视口（`generationProjectSchema.viewport`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Viewport {
    /// 平移 x。
    pub x: f64,
    /// 平移 y。
    pub y: f64,
    /// 缩放（0.2–2）。
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Viewport {
    /// 校验。
    pub fn validate(&self) -> Result<(), GenerationError> {
        if !self.x.is_finite() || !self.y.is_finite() {
            return Err(GenerationError::invalid("viewport 的平移量需为有限数"));
        }
        if !self.zoom.is_finite() || !(MIN_ZOOM..=MAX_ZOOM).contains(&self.zoom) {
            return Err(GenerationError::invalid("viewport.zoom 需在 0.2–2 之间"));
        }
        Ok(())
    }
}

/// 画布节点（`generationNodeSchema`，`kind` 判别联合）。
///
/// 序列化用 serde 的内部 tag；反序列化走 [`GenerationNode::from_value`] 的逐 kind
/// 严格校验（未知字段/未知 kind/缺字段都拒绝）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum GenerationNode {
    /// 文字提示。
    #[serde(rename = "prompt")]
    Prompt {
        /// id（uuid）。
        id: String,
        /// 画布位置。
        position: CanvasPosition,
        /// 展示名（trim 后 ≤120）。
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// 最近一次生成任务。
        #[serde(skip_serializing_if = "Option::is_none")]
        result_job_id: Option<String>,
        /// 文字（≤12000）。
        text: String,
    },
    /// 图片参考。
    #[serde(rename = "image-reference")]
    ImageReference {
        /// id（uuid）。
        id: String,
        /// 画布位置。
        position: CanvasPosition,
        /// 展示名（trim 后 ≤120）。
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// 最近一次生成任务。
        #[serde(skip_serializing_if = "Option::is_none")]
        result_job_id: Option<String>,
        /// 素材 id（必填，可为 null；兼容旧节点角色）。
        asset_id: Option<String>,
        /// 旧版素材角色（新连线用途在边上）。
        #[serde(skip_serializing_if = "Option::is_none")]
        role: Option<EdgeRole>,
    },
    /// 视频参考。
    #[serde(rename = "video-reference")]
    VideoReference {
        /// id（uuid）。
        id: String,
        /// 画布位置。
        position: CanvasPosition,
        /// 展示名（trim 后 ≤120）。
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// 最近一次生成任务。
        #[serde(skip_serializing_if = "Option::is_none")]
        result_job_id: Option<String>,
        /// 素材 id（必填，可为 null）。
        asset_id: Option<String>,
    },
    /// 音频参考。
    #[serde(rename = "audio-reference")]
    AudioReference {
        /// id（uuid）。
        id: String,
        /// 画布位置。
        position: CanvasPosition,
        /// 展示名（trim 后 ≤120）。
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// 最近一次生成任务。
        #[serde(skip_serializing_if = "Option::is_none")]
        result_job_id: Option<String>,
        /// 素材 id（必填，可为 null）。
        asset_id: Option<String>,
    },
    /// H3 视频生成。
    #[serde(rename = "h3-generate")]
    H3Generate {
        /// id（uuid）。
        id: String,
        /// 画布位置。
        position: CanvasPosition,
        /// 展示名（trim 后 ≤120）。
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// 最近一次生成任务。
        #[serde(skip_serializing_if = "Option::is_none")]
        result_job_id: Option<String>,
        /// 本节点自己的描述（≤12000，可与上游文字节点叠加）。
        #[serde(skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
        /// 能力。
        variant: H3Variant,
        /// 时长 4–15 秒。
        duration_seconds: i64,
        /// 画幅比例。
        aspect_ratio: AspectRatio,
        /// 分辨率（可选，缺省沿用旧项目行为）。
        #[serde(skip_serializing_if = "Option::is_none")]
        resolution: Option<Resolution>,
        /// 随机种子 0–2147483647。
        seed: i64,
    },
    /// 结果输出。
    #[serde(rename = "output")]
    Output {
        /// id（uuid）。
        id: String,
        /// 画布位置。
        position: CanvasPosition,
        /// 展示名（trim 后 ≤120）。
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// 最近一次生成任务。
        #[serde(skip_serializing_if = "Option::is_none")]
        result_job_id: Option<String>,
    },
}

impl<'de> Deserialize<'de> for GenerationNode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}

impl GenerationNode {
    /// 从 JSON 值严格解析（逐 kind 字段白名单）。
    pub fn from_value(value: Value) -> Result<Self, String> {
        let Value::Object(mut map) = value else {
            return Err("画布节点必须是 JSON 对象".to_string());
        };
        let kind = match map.remove("kind") {
            Some(Value::String(kind)) => kind,
            Some(_) => return Err("画布节点 kind 必须是字符串".to_string()),
            None => return Err("画布节点缺少 kind".to_string()),
        };
        let object = Value::Object(map);
        match kind.as_str() {
            "prompt" => {
                let fields: PromptFields = serde_json::from_value(object)
                    .map_err(|error| format!("文字节点字段不正确：{error}"))?;
                Ok(Self::Prompt {
                    id: fields.id,
                    position: fields.position,
                    name: fields.name,
                    result_job_id: fields.result_job_id,
                    text: fields.text,
                })
            }
            "image-reference" => {
                let fields: ImageReferenceFields = serde_json::from_value(object)
                    .map_err(|error| format!("图片参考节点字段不正确：{error}"))?;
                Ok(Self::ImageReference {
                    id: fields.id,
                    position: fields.position,
                    name: fields.name,
                    result_job_id: fields.result_job_id,
                    asset_id: fields.asset_id,
                    role: fields.role,
                })
            }
            "video-reference" => {
                let fields: AssetReferenceFields = serde_json::from_value(object)
                    .map_err(|error| format!("视频参考节点字段不正确：{error}"))?;
                Ok(Self::VideoReference {
                    id: fields.id,
                    position: fields.position,
                    name: fields.name,
                    result_job_id: fields.result_job_id,
                    asset_id: fields.asset_id,
                })
            }
            "audio-reference" => {
                let fields: AssetReferenceFields = serde_json::from_value(object)
                    .map_err(|error| format!("音频参考节点字段不正确：{error}"))?;
                Ok(Self::AudioReference {
                    id: fields.id,
                    position: fields.position,
                    name: fields.name,
                    result_job_id: fields.result_job_id,
                    asset_id: fields.asset_id,
                })
            }
            "h3-generate" => {
                let fields: H3GenerateFields = serde_json::from_value(object)
                    .map_err(|error| format!("视频生成节点字段不正确：{error}"))?;
                Ok(Self::H3Generate {
                    id: fields.id,
                    position: fields.position,
                    name: fields.name,
                    result_job_id: fields.result_job_id,
                    prompt: fields.prompt,
                    variant: fields.variant,
                    duration_seconds: fields.duration_seconds,
                    aspect_ratio: fields.aspect_ratio,
                    resolution: fields.resolution,
                    seed: fields.seed,
                })
            }
            "output" => {
                let fields: OutputFields = serde_json::from_value(object)
                    .map_err(|error| format!("结果节点字段不正确：{error}"))?;
                Ok(Self::Output {
                    id: fields.id,
                    position: fields.position,
                    name: fields.name,
                    result_job_id: fields.result_job_id,
                })
            }
            other => Err(format!("未知的节点类型 {other}")),
        }
    }

    /// 种类。
    pub fn kind(&self) -> GenerationNodeKind {
        match self {
            Self::Prompt { .. } => GenerationNodeKind::Prompt,
            Self::ImageReference { .. } => GenerationNodeKind::ImageReference,
            Self::VideoReference { .. } => GenerationNodeKind::VideoReference,
            Self::AudioReference { .. } => GenerationNodeKind::AudioReference,
            Self::H3Generate { .. } => GenerationNodeKind::H3Generate,
            Self::Output { .. } => GenerationNodeKind::Output,
        }
    }

    /// id。
    pub fn id(&self) -> &str {
        match self {
            Self::Prompt { id, .. }
            | Self::ImageReference { id, .. }
            | Self::VideoReference { id, .. }
            | Self::AudioReference { id, .. }
            | Self::H3Generate { id, .. }
            | Self::Output { id, .. } => id,
        }
    }

    /// 画布位置。
    pub fn position(&self) -> CanvasPosition {
        match self {
            Self::Prompt { position, .. }
            | Self::ImageReference { position, .. }
            | Self::VideoReference { position, .. }
            | Self::AudioReference { position, .. }
            | Self::H3Generate { position, .. }
            | Self::Output { position, .. } => *position,
        }
    }

    /// 展示名。
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Prompt { name, .. }
            | Self::ImageReference { name, .. }
            | Self::VideoReference { name, .. }
            | Self::AudioReference { name, .. }
            | Self::H3Generate { name, .. }
            | Self::Output { name, .. } => name.as_deref(),
        }
    }

    /// 展示名（可变；[`GenerationProject::normalize`] 用）。
    pub fn name_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Prompt { name, .. }
            | Self::ImageReference { name, .. }
            | Self::VideoReference { name, .. }
            | Self::AudioReference { name, .. }
            | Self::H3Generate { name, .. }
            | Self::Output { name, .. } => name.as_mut(),
        }
    }

    /// 最近一次生成任务。
    pub fn result_job_id(&self) -> Option<&str> {
        match self {
            Self::Prompt { result_job_id, .. }
            | Self::ImageReference { result_job_id, .. }
            | Self::VideoReference { result_job_id, .. }
            | Self::AudioReference { result_job_id, .. }
            | Self::H3Generate { result_job_id, .. }
            | Self::Output { result_job_id, .. } => result_job_id.as_deref(),
        }
    }

    /// 参考节点的素材 id（其它节点返回 `None`）。
    pub fn asset_id(&self) -> Option<&str> {
        match self {
            Self::ImageReference { asset_id, .. }
            | Self::VideoReference { asset_id, .. }
            | Self::AudioReference { asset_id, .. } => asset_id.as_deref(),
            _ => None,
        }
    }

    /// 旧版图片节点角色。
    pub fn image_role(&self) -> Option<EdgeRole> {
        match self {
            Self::ImageReference { role, .. } => *role,
            _ => None,
        }
    }

    /// 文字节点的内容。
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Prompt { text, .. } => Some(text),
            _ => None,
        }
    }

    /// H3 生成节点的参数。
    pub fn h3_params(&self) -> Option<H3NodeParams<'_>> {
        match self {
            Self::H3Generate {
                prompt,
                variant,
                duration_seconds,
                aspect_ratio,
                resolution,
                seed,
                ..
            } => Some(H3NodeParams {
                prompt: prompt.as_deref(),
                variant: *variant,
                duration_seconds: *duration_seconds,
                aspect_ratio: *aspect_ratio,
                resolution: *resolution,
                seed: *seed,
            }),
            _ => None,
        }
    }

    /// 修改 H3 能力（`changeGenerationCapability` 用）。
    pub fn set_variant(&mut self, variant: H3Variant) -> bool {
        match self {
            Self::H3Generate {
                variant: current, ..
            } => {
                *current = variant;
                true
            }
            _ => false,
        }
    }
}

/// H3 生成节点参数（只读视图）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H3NodeParams<'a> {
    /// 节点自己的描述。
    pub prompt: Option<&'a str>,
    /// 能力。
    pub variant: H3Variant,
    /// 时长。
    pub duration_seconds: i64,
    /// 画幅。
    pub aspect_ratio: AspectRatio,
    /// 分辨率。
    pub resolution: Option<Resolution>,
    /// 种子。
    pub seed: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PromptFields {
    id: String,
    position: CanvasPosition,
    #[serde(default, deserialize_with = "non_null_option")]
    name: Option<String>,
    #[serde(default, deserialize_with = "non_null_option")]
    result_job_id: Option<String>,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImageReferenceFields {
    id: String,
    position: CanvasPosition,
    #[serde(default, deserialize_with = "non_null_option")]
    name: Option<String>,
    #[serde(default, deserialize_with = "non_null_option")]
    result_job_id: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    asset_id: Option<String>,
    #[serde(default, deserialize_with = "non_null_option")]
    role: Option<EdgeRole>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AssetReferenceFields {
    id: String,
    position: CanvasPosition,
    #[serde(default, deserialize_with = "non_null_option")]
    name: Option<String>,
    #[serde(default, deserialize_with = "non_null_option")]
    result_job_id: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    asset_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct H3GenerateFields {
    id: String,
    position: CanvasPosition,
    #[serde(default, deserialize_with = "non_null_option")]
    name: Option<String>,
    #[serde(default, deserialize_with = "non_null_option")]
    result_job_id: Option<String>,
    #[serde(default, deserialize_with = "non_null_option")]
    prompt: Option<String>,
    variant: H3Variant,
    duration_seconds: i64,
    aspect_ratio: AspectRatio,
    #[serde(default, deserialize_with = "non_null_option")]
    resolution: Option<Resolution>,
    seed: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OutputFields {
    id: String,
    position: CanvasPosition,
    #[serde(default, deserialize_with = "non_null_option")]
    name: Option<String>,
    #[serde(default, deserialize_with = "non_null_option")]
    result_job_id: Option<String>,
}

/// `.optional()` 语义：字段缺失 → `None`；显式 `null` 拒绝。
fn non_null_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Err(serde::de::Error::custom("该字段不能为 null"));
    }
    T::deserialize(value)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

/// 「必填但可空」：字段缺失报错，显式 `null` → `None`。
fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// 画布连线（`generationEdgeSchema`，strict）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationEdge {
    /// id（uuid）。
    pub id: String,
    /// 源节点 id。
    pub source: String,
    /// 目标节点 id。
    pub target: String,
    /// 连线角色（首/尾帧）。
    #[serde(default, deserialize_with = "non_null_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<EdgeRole>,
}

impl GenerationEdge {
    /// 连接两个节点（role 为空）。
    pub fn new(source: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            id: crate::logic::store::contracts::new_uuid(),
            source: source.into(),
            target: target.into(),
            role: None,
        }
    }
}

/// AI 创作工程（`generationProjectSchema`，strict + superRefine）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationProject {
    /// id（uuid）。
    pub id: String,
    /// 名称（trim 后 ≤120；可为空串）。
    pub name: String,
    /// 节点（≤64）。
    pub nodes: Vec<GenerationNode>,
    /// 连线（≤128）。
    pub edges: Vec<GenerationEdge>,
    /// 视口。
    pub viewport: Viewport,
}

/// 工程落盘记录（`GenerationProjectRecord`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationProjectRecord {
    /// 工程。
    pub project: GenerationProject,
    /// 更新时间（ISO-8601）。
    pub updated_at: String,
}

impl GenerationProject {
    /// 从 JSON 值解析（zod `.parse` 等价：结构校验 + normalize + validate）。
    pub fn from_json(value: &Value) -> Result<Self, GenerationError> {
        let mut project: Self = serde_json::from_value(value.clone())
            .map_err(|error| GenerationError::invalid(format!("AI 创作项目格式不正确：{error}")))?;
        project.normalize();
        project.validate()?;
        Ok(project)
    }

    /// 转 JSON。
    pub fn to_json(&self) -> Result<Value, GenerationError> {
        serde_json::to_value(self)
            .map_err(|error| GenerationError::invalid(format!("AI 创作项目序列化失败：{error}")))
    }

    /// 按 id 找节点。
    pub fn node(&self, id: &str) -> Option<&GenerationNode> {
        self.nodes.iter().find(|node| node.id() == id)
    }

    /// 按 id 找节点（可变）。
    pub fn node_mut(&mut self, id: &str) -> Option<&mut GenerationNode> {
        self.nodes.iter_mut().find(|node| node.id() == id)
    }

    /// 按 id 找 H3 生成节点。
    pub fn generator(&self, id: &str) -> Option<&GenerationNode> {
        self.node(id)
            .filter(|node| node.kind() == GenerationNodeKind::H3Generate)
    }

    /// `.trim()` 归一化（工程名、节点名；与 zod transform 一致）。
    ///
    /// 描述文本不 trim（TS 只在拼接时 `.trim()` 过滤空提示）。
    pub fn normalize(&mut self) {
        self.name = trim(&self.name).to_string();
        for node in &mut self.nodes {
            if let Some(name) = node.name_mut() {
                *name = trim(name).to_string();
            }
        }
    }

    /// 校验（`generationProjectSchema.parse` 的结构 + superRefine）。
    pub fn validate(&self) -> Result<(), GenerationError> {
        require_uuid(&self.id, "工程 id")?;
        require_trimmed(&self.name, "工程名", MAX_NAME)?;
        if self.nodes.len() > MAX_NODES {
            return Err(GenerationError::invalid("每个画布最多包含 64 个节点"));
        }
        if self.edges.len() > MAX_EDGES {
            return Err(GenerationError::invalid("每个画布最多包含 128 条连线"));
        }
        for (index, node) in self.nodes.iter().enumerate() {
            validate_node(node, index)?;
        }
        let mut node_ids = std::collections::HashSet::new();
        for node in &self.nodes {
            if !node_ids.insert(node.id()) {
                return Err(GenerationError::invalid("画布节点 ID 重复"));
            }
        }
        let mut edge_ids = std::collections::HashSet::new();
        for edge in &self.edges {
            require_uuid(&edge.id, "连线 id")?;
            require_uuid(&edge.source, "连线 source")?;
            require_uuid(&edge.target, "连线 target")?;
            if !edge_ids.insert(edge.id.as_str()) {
                return Err(GenerationError::invalid("画布连线 ID 重复"));
            }
            if !node_ids.contains(edge.source.as_str())
                || !node_ids.contains(edge.target.as_str())
                || edge.source == edge.target
            {
                return Err(GenerationError::invalid("画布连线引用了无效节点"));
            }
        }
        self.viewport.validate()?;
        Ok(())
    }
}

fn validate_node(node: &GenerationNode, index: usize) -> Result<(), GenerationError> {
    let what = format!("nodes[{index}]");
    require_uuid(node.id(), &format!("{what}.id"))?;
    node.position().validate(&format!("{what}.position"))?;
    if let Some(name) = node.name() {
        require_trimmed(name, &format!("{what}.name"), MAX_NAME)?;
    }
    if let Some(result) = node.result_job_id() {
        require_uuid(result, &format!("{what}.resultJobId"))?;
    }
    match node {
        GenerationNode::Prompt { text, .. } => {
            require_text(text, &format!("{what}.text"), MAX_NODE_TEXT)?;
        }
        GenerationNode::ImageReference { asset_id, role, .. } => {
            if let Some(asset) = asset_id {
                require_uuid(asset, &format!("{what}.assetId"))?;
            }
            // 旧版角色只在图片节点上，值域由枚举保证。
            let _ = role;
        }
        GenerationNode::VideoReference { asset_id, .. }
        | GenerationNode::AudioReference { asset_id, .. } => {
            if let Some(asset) = asset_id {
                require_uuid(asset, &format!("{what}.assetId"))?;
            }
        }
        GenerationNode::H3Generate {
            prompt,
            duration_seconds,
            seed,
            ..
        } => {
            if let Some(prompt) = prompt {
                require_text(prompt, &format!("{what}.prompt"), MAX_NODE_TEXT)?;
            }
            require_int(
                *duration_seconds,
                MIN_DURATION_SECONDS,
                MAX_DURATION_SECONDS,
                &format!("{what}.durationSeconds"),
            )?;
            require_int(*seed, 0, MAX_SEED, &format!("{what}.seed"))?;
        }
        GenerationNode::Output { .. } => {}
    }
    Ok(())
}

/// 校验 uuid 字段。
pub(crate) fn require_uuid(value: &str, what: &str) -> Result<(), GenerationError> {
    if is_uuid(value) {
        Ok(())
    } else {
        Err(GenerationError::invalid(format!("{what} 不是有效的 UUID")))
    }
}

/// 校验字符串长度（字符数，与 P2 契约层一致）。
pub(crate) fn require_text(value: &str, what: &str, max: usize) -> Result<(), GenerationError> {
    if value.chars().count() <= max {
        Ok(())
    } else {
        Err(GenerationError::invalid(format!(
            "{what} 最多 {max} 个字符"
        )))
    }
}

fn require_trimmed(value: &str, what: &str, max: usize) -> Result<(), GenerationError> {
    require_text(trim(value), what, max)
}

/// 校验整数范围。
pub(crate) fn require_int(
    value: i64,
    min: i64,
    max: i64,
    what: &str,
) -> Result<(), GenerationError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(GenerationError::invalid(format!(
            "{what} 需在 {min}–{max} 之间"
        )))
    }
}

/// 生成任务输入快照里的一条参考素材（`h3InputSchema.references[]`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3Reference {
    /// 素材种类。
    pub kind: ReferenceKind,
    /// 素材 id（uuid）。
    pub asset_id: String,
    /// 用途（首/尾帧）。
    #[serde(default, deserialize_with = "non_null_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<EdgeRole>,
}

/// 生成任务输入/编译结果（`H3GenerationRequest` + `h3InputSchema`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct H3GenerationRequest {
    /// 工程 id。
    pub project_id: String,
    /// 生成节点 id。
    pub node_id: String,
    /// 合并后的描述。
    pub prompt: String,
    /// 能力。
    pub variant: H3Variant,
    /// 时长 4–15 秒。
    pub duration_seconds: i64,
    /// 画幅比例。
    pub aspect_ratio: AspectRatio,
    /// 分辨率（可选）。
    #[serde(default, deserialize_with = "non_null_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<Resolution>,
    /// 随机种子。
    pub seed: i64,
    /// 参考素材（≤12）。
    pub references: Vec<H3Reference>,
}

impl H3GenerationRequest {
    /// 校验（`h3InputSchema.parse` 语义；存储层读旧任务时使用）。
    pub fn validate(&self) -> Result<(), GenerationError> {
        require_uuid(&self.project_id, "projectId")?;
        require_uuid(&self.node_id, "nodeId")?;
        require_text(&self.prompt, "prompt", MAX_INPUT_PROMPT)?;
        require_int(
            self.duration_seconds,
            MIN_DURATION_SECONDS,
            MAX_DURATION_SECONDS,
            "durationSeconds",
        )?;
        require_int(self.seed, 0, MAX_SEED, "seed")?;
        if self.references.len() > MAX_REFERENCES {
            return Err(GenerationError::invalid("references 最多 12 项"));
        }
        for reference in &self.references {
            require_uuid(&reference.asset_id, "references[].assetId")?;
        }
        Ok(())
    }
}

/// 新建默认工程（`createGenerationProject`）。
pub fn create_generation_project(name: impl Into<String>) -> GenerationProject {
    let prompt_id = crate::logic::store::contracts::new_uuid();
    let generator_id = crate::logic::store::contracts::new_uuid();
    let output_id = crate::logic::store::contracts::new_uuid();
    let seed = (uuid::Uuid::new_v4().as_u128() % MAX_SEED as u128) as i64;
    GenerationProject {
        id: crate::logic::store::contracts::new_uuid(),
        name: name.into(),
        nodes: vec![
            GenerationNode::Prompt {
                id: prompt_id.clone(),
                position: CanvasPosition::new(60.0, 110.0),
                name: None,
                result_job_id: None,
                text: String::new(),
            },
            GenerationNode::H3Generate {
                id: generator_id.clone(),
                position: CanvasPosition::new(350.0, 76.0),
                name: None,
                result_job_id: None,
                prompt: None,
                variant: H3Variant::Fl2va,
                duration_seconds: 6,
                aspect_ratio: AspectRatio::Ratio16x9,
                resolution: Some(Resolution::P768),
                seed,
            },
            GenerationNode::Output {
                id: output_id.clone(),
                position: CanvasPosition::new(680.0, 100.0),
                name: None,
                result_job_id: None,
            },
        ],
        edges: vec![
            GenerationEdge {
                id: crate::logic::store::contracts::new_uuid(),
                source: prompt_id,
                target: generator_id.clone(),
                role: None,
            },
            GenerationEdge {
                id: crate::logic::store::contracts::new_uuid(),
                source: generator_id,
                target: output_id,
                role: None,
            },
        ],
        viewport: Viewport::default(),
    }
}

/// 新建节点（`newGenerationNode`；位置夹到画布范围，新生成节点默认全参考）。
pub fn new_generation_node(kind: GenerationNodeKind, position: CanvasPosition) -> GenerationNode {
    let id = crate::logic::store::contracts::new_uuid();
    let position = CanvasPosition::clamped(position.x, position.y);
    match kind {
        GenerationNodeKind::Prompt => GenerationNode::Prompt {
            id,
            position,
            name: None,
            result_job_id: None,
            text: String::new(),
        },
        GenerationNodeKind::ImageReference => GenerationNode::ImageReference {
            id,
            position,
            name: None,
            result_job_id: None,
            asset_id: None,
            role: None,
        },
        GenerationNodeKind::VideoReference => GenerationNode::VideoReference {
            id,
            position,
            name: None,
            result_job_id: None,
            asset_id: None,
        },
        GenerationNodeKind::AudioReference => GenerationNode::AudioReference {
            id,
            position,
            name: None,
            result_job_id: None,
            asset_id: None,
        },
        GenerationNodeKind::H3Generate => {
            let seed = (uuid::Uuid::new_v4().as_u128() % MAX_SEED as u128) as i64;
            GenerationNode::H3Generate {
                id,
                position,
                name: None,
                result_job_id: None,
                prompt: None,
                variant: H3Variant::Ref2va,
                duration_seconds: 6,
                aspect_ratio: AspectRatio::Ratio16x9,
                resolution: Some(Resolution::P768),
                seed,
            }
        }
        GenerationNodeKind::Output => GenerationNode::Output {
            id,
            position,
            name: None,
            result_job_id: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PROMPT: &str = "11111111-1111-4111-8111-111111111111";
    const GENERATOR: &str = "22222222-2222-4222-8222-222222222222";
    const OUTPUT: &str = "33333333-3333-4333-8333-333333333333";
    const EDGE_PROMPT: &str = "44444444-4444-4444-8444-444444444444";
    const EDGE_OUTPUT: &str = "55555555-5555-4555-8555-555555555555";
    const ASSET: &str = "66666666-6666-4666-8666-666666666666";

    fn project_value() -> Value {
        json!({
            "id": "77777777-7777-4777-8777-777777777777",
            "name": "新的创作",
            "nodes": [
                { "id": PROMPT, "kind": "prompt", "position": { "x": 60, "y": 110 }, "text": "一只猫" },
                { "id": GENERATOR, "kind": "h3-generate", "position": { "x": 350, "y": 76 },
                  "prompt": "在窗边", "variant": "fl2va", "durationSeconds": 6,
                  "aspectRatio": "16:9", "resolution": "768p", "seed": 42 },
                { "id": OUTPUT, "kind": "output", "position": { "x": 680, "y": 100 } }
            ],
            "edges": [
                { "id": EDGE_PROMPT, "source": PROMPT, "target": GENERATOR },
                { "id": EDGE_OUTPUT, "source": GENERATOR, "target": OUTPUT }
            ],
            "viewport": { "x": 0, "y": 0, "zoom": 1 }
        })
    }

    #[test]
    fn round_trips_all_node_kinds() {
        let mut value = project_value();
        value["nodes"].as_array_mut().unwrap().push(json!({
            "id": ASSET, "kind": "image-reference", "position": { "x": -10, "y": 20 },
            "assetId": null, "role": "first-frame", "name": " 参考图 "
        }));
        value["edges"].as_array_mut().unwrap().push(json!({
            "id": "88888888-8888-4888-8888-888888888888",
            "source": ASSET, "target": GENERATOR, "role": "first-frame"
        }));
        let project = GenerationProject::from_json(&value).unwrap();
        let node = project.node(ASSET).unwrap();
        assert_eq!(node.kind(), GenerationNodeKind::ImageReference);
        assert_eq!(node.asset_id(), None);
        assert_eq!(node.image_role(), Some(EdgeRole::FirstFrame));
        assert_eq!(node.name(), Some("参考图"));
        let back = project.to_json().unwrap();
        assert_eq!(GenerationProject::from_json(&back).unwrap(), project);
        let edge = project
            .edges
            .iter()
            .find(|edge| edge.source == ASSET)
            .unwrap();
        assert_eq!(edge.role, Some(EdgeRole::FirstFrame));
    }

    #[test]
    fn new_and_create_helpers_are_valid() {
        let project = create_generation_project("新的创作");
        project.validate().unwrap();
        assert_eq!(project.nodes.len(), 3);
        assert_eq!(project.edges.len(), 2);
        assert!(project.generator(&project.id).is_none());
        let generator = project
            .nodes
            .iter()
            .find(|node| node.kind() == GenerationNodeKind::H3Generate)
            .unwrap();
        let params = generator.h3_params().unwrap();
        assert_eq!(params.variant, H3Variant::Fl2va);
        assert_eq!(params.duration_seconds, 6);
        assert!((0..=MAX_SEED).contains(&params.seed));

        let node = new_generation_node(
            GenerationNodeKind::H3Generate,
            CanvasPosition::new(99_999.0, -99_999.0),
        );
        assert_eq!(node.position().x, CANVAS_LIMIT);
        assert_eq!(node.position().y, -CANVAS_LIMIT);
        assert_eq!(node.h3_params().unwrap().variant, H3Variant::Ref2va);
    }

    #[test]
    fn rejects_missing_required_fields() {
        let mut value = project_value();
        value["nodes"][0].as_object_mut().unwrap().remove("text");
        assert!(GenerationProject::from_json(&value).is_err());

        let mut value = project_value();
        value["nodes"][1].as_object_mut().unwrap().remove("variant");
        assert!(GenerationProject::from_json(&value).is_err());

        let mut value = project_value();
        value["edges"][0].as_object_mut().unwrap().remove("target");
        assert!(GenerationProject::from_json(&value).is_err());

        let mut value = project_value();
        value.as_object_mut().unwrap().remove("viewport");
        assert!(GenerationProject::from_json(&value).is_err());
    }

    #[test]
    fn rejects_missing_but_required_nullable_asset_id() {
        let mut value = project_value();
        value["nodes"].as_array_mut().unwrap().push(json!({
            "id": ASSET, "kind": "image-reference",
            "position": { "x": 0, "y": 0 }
        }));
        let error = GenerationProject::from_json(&value).unwrap_err();
        assert_eq!(error.code, crate::logic::generation::CODE_INVALID_REQUEST);
        assert!(error.message.contains("assetId"), "{}", error.message);
    }

    #[test]
    fn rejects_null_optional_and_unknown_fields() {
        let mut value = project_value();
        value["nodes"][1]["prompt"] = Value::Null;
        assert!(GenerationProject::from_json(&value).is_err());

        let mut value = project_value();
        value["nodes"][1]["surprise"] = json!(1);
        assert!(GenerationProject::from_json(&value).is_err());

        let mut value = project_value();
        value["nodes"][0]["kind"] = json!("unknown-kind");
        let error = GenerationProject::from_json(&value).unwrap_err();
        assert!(
            error.message.contains("未知的节点类型"),
            "{}",
            error.message
        );
    }

    #[test]
    fn rejects_duplicate_ids_and_bad_edges() {
        let mut value = project_value();
        value["edges"].as_array_mut().unwrap().push(json!({
            "id": EDGE_OUTPUT, "source": PROMPT, "target": OUTPUT
        }));
        let error = GenerationProject::from_json(&value).unwrap_err();
        assert_eq!(error.message, "画布连线 ID 重复");

        let mut value = project_value();
        value["edges"][0]["target"] = json!(ASSET);
        let error = GenerationProject::from_json(&value).unwrap_err();
        assert_eq!(error.message, "画布连线引用了无效节点");

        let mut value = project_value();
        value["edges"][0]["target"] = json!(PROMPT);
        let error = GenerationProject::from_json(&value).unwrap_err();
        assert_eq!(error.message, "画布连线引用了无效节点");

        let mut value = project_value();
        value["nodes"].as_array_mut().unwrap().push(json!({
            "id": PROMPT, "kind": "prompt", "position": { "x": 0, "y": 0 }, "text": ""
        }));
        let error = GenerationProject::from_json(&value).unwrap_err();
        assert_eq!(error.message, "画布节点 ID 重复");
    }

    #[test]
    fn enforces_limits_and_numeric_ranges() {
        for (path, replacement) in [
            ("durationSeconds", json!(3)),
            ("durationSeconds", json!(16)),
            ("seed", json!(-1)),
            ("seed", json!(MAX_SEED + 1)),
            ("position", json!({ "x": 50001, "y": 0 })),
            ("aspectRatio", json!("2:1")),
            ("resolution", json!("4k")),
        ] {
            let mut value = project_value();
            value["nodes"][1][path] = replacement;
            assert!(
                GenerationProject::from_json(&value).is_err(),
                "{path} 应被拒绝"
            );
        }
        let mut value = project_value();
        value["viewport"]["zoom"] = json!(0.1);
        assert!(GenerationProject::from_json(&value).is_err());

        let mut value = project_value();
        value["nodes"][1]["text"] = json!("x".repeat(MAX_NODE_TEXT + 1));
        assert!(GenerationProject::from_json(&value).is_err());

        let mut value = project_value();
        value["nodes"] = json!(Vec::<Value>::new());
        value["edges"] = json!(Vec::<Value>::new());
        for _ in 0..MAX_NODES + 1 {
            value["nodes"].as_array_mut().unwrap().push(json!({
                "id": crate::logic::store::contracts::new_uuid(),
                "kind": "output", "position": { "x": 0, "y": 0 }
            }));
        }
        assert!(GenerationProject::from_json(&value).is_err());
    }

    #[test]
    fn normalizes_names_like_zod_trim() {
        let mut value = project_value();
        value["name"] = json!("  我的画布  ");
        value["nodes"][0]["name"] = json!("  文字节点 ");
        let project = GenerationProject::from_json(&value).unwrap();
        assert_eq!(project.name, "我的画布");
        assert_eq!(project.nodes[0].name(), Some("文字节点"));
    }

    #[test]
    fn generation_request_validates_and_round_trips() {
        let request = H3GenerationRequest {
            project_id: "77777777-7777-4777-8777-777777777777".into(),
            node_id: GENERATOR.into(),
            prompt: "一只猫".into(),
            variant: H3Variant::Ref2va,
            duration_seconds: 6,
            aspect_ratio: AspectRatio::Ratio16x9,
            resolution: Some(Resolution::P768),
            seed: 7,
            references: vec![H3Reference {
                kind: ReferenceKind::Video,
                asset_id: ASSET.into(),
                role: None,
            }],
        };
        request.validate().unwrap();
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["references"][0]["kind"], "video");
        assert!(value["references"][0].get("role").is_none());
        let back: H3GenerationRequest = serde_json::from_value(value).unwrap();
        assert_eq!(back, request);

        let mut bad = request.clone();
        bad.seed = -1;
        assert!(bad.validate().is_err());
        let mut bad = request;
        bad.references = (0..MAX_REFERENCES + 1)
            .map(|_| H3Reference {
                kind: ReferenceKind::Image,
                asset_id: ASSET.into(),
                role: None,
            })
            .collect();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn node_kind_and_role_literals_match_contracts() {
        assert_eq!(GenerationNodeKind::H3Generate.as_str(), "h3-generate");
        assert_eq!(
            serde_json::to_value(GenerationNodeKind::ImageReference).unwrap(),
            json!("image-reference")
        );
        assert_eq!(
            serde_json::from_value::<EdgeRole>(json!("last-frame")).unwrap(),
            EdgeRole::LastFrame
        );
        assert_eq!(
            serde_json::from_value::<H3Variant>(json!("fl2va")).unwrap(),
            H3Variant::Fl2va
        );
        assert_eq!(
            serde_json::from_value::<AspectRatio>(json!("21:9")).unwrap(),
            AspectRatio::Ratio21x9
        );
        assert_eq!(
            serde_json::from_value::<Resolution>(json!("1024p")).unwrap(),
            Resolution::P1024
        );
    }
}
