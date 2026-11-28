//! ComfyUI H3 工作流编译（P5b）：纯逻辑，逐条对齐 `packages/generation/comfy-workflow.ts`。
//!
//! - 工作流模板是 ComfyUI API JSON（`{ "prompt": { "<id>": { class_type, inputs } } }` 或直接节点表）；
//! - `$TOO_PROMPT` / `$TOO_SEED` / `$TOO_DURATION_FRAMES` 是必需绑定
//!   （`$TOO_DURATION_SECONDS` 可替代帧数绑定）；
//! - 首尾帧模式使用 `MiniMaxH3ImageToVideo` + `LoadImage`；全参考模式使用
//!   `MiniMaxH3ReferenceToVideo` 并动态追加图片/视频/音频装载节点；
//! - 画布尺寸与帧数来自 `settings.ts`（`h3CanvasForRatio` / `h3Frames`）。
//!
//! 这一层不联网、不落盘；后端把编译结果 POST 给 ComfyUI。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::logic::generation::backend::GenerationInput;
use crate::logic::generation::project::{AspectRatio, EdgeRole, ReferenceKind, Resolution};
use crate::logic::generation::GenerationError;

/// 必需绑定（`comfy-workflow.ts:9`）。
pub const REQUIRED_MARKERS: [&str; 3] = ["$TOO_PROMPT", "$TOO_SEED", "$TOO_DURATION_FRAMES"];

/// ComfyUI 工作流节点（`ComfyPromptNode`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComfyPromptNode {
    /// 节点类型。
    #[serde(rename = "class_type")]
    pub class_type: String,
    /// 输入（可能是值、节点连线 `[id, index]` 或绑定占位符）。
    pub inputs: Value,
    /// 可视化元信息（标题等）。
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl ComfyPromptNode {
    /// 构造节点。
    pub fn new(class_type: impl Into<String>, inputs: Value) -> Self {
        Self {
            class_type: class_type.into(),
            inputs,
            meta: None,
        }
    }

    /// 带标题。
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.meta = Some(serde_json::json!({ "title": title.into() }));
        self
    }
}

/// ComfyUI 工作流（节点 id → 节点；`BTreeMap` 保证稳定的序列化顺序）。
pub type ComfyPrompt = BTreeMap<String, ComfyPromptNode>;

/// 参考素材在 ComfyUI 输入目录里的相对文件名（`comfyui-generation.ts:332-335`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GenerationFiles {
    /// 图片。
    pub image: Vec<String>,
    /// 视频。
    pub video: Vec<String>,
    /// 音频。
    pub audio: Vec<String>,
}

/// 画布尺寸（`settings.ts:13-23`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasSize {
    /// 宽（32 的倍数）。
    pub width: i64,
    /// 高（32 的倍数）。
    pub height: i64,
}

/// H3 帧数（`comfy-workflow.ts:41-44`：24 fps，对齐到 17 的倍数余 5）。
pub fn h3_frames(duration_seconds: f64) -> i64 {
    let frames = ((duration_seconds * 24.0).round() as i64).max(5);
    frames + (5 - frames % 17 + 17) % 17
}

/// H3 画布尺寸（`settings.ts:13-23`）。
///
/// 显式分辨率设置短边；未设置分辨率的旧项目沿用 768 短边并限制面积不超过 768×1344。
pub fn h3_canvas_for_ratio(
    aspect_ratio: AspectRatio,
    resolution: Option<Resolution>,
) -> CanvasSize {
    let (numerator, denominator) = aspect_ratio.pair();
    let ratio = numerator / denominator;
    let short_edge = resolution.map(Resolution::short_edge).unwrap_or(768.0);
    let mut width = if ratio >= 1.0 {
        short_edge * ratio
    } else {
        short_edge
    };
    let mut height = if ratio >= 1.0 {
        short_edge
    } else {
        short_edge / ratio
    };
    if resolution.is_none() && width * height > 768.0 * 1344.0 {
        let scale = (768.0 * 1344.0 / (width * height)).sqrt();
        width *= scale;
        height *= scale;
    }
    CanvasSize {
        width: ((width / 32.0).round() * 32.0).max(32.0) as i64,
        height: ((height / 32.0).round() * 32.0).max(32.0) as i64,
    }
}

/// 编译 H3 工作流（`compileComfyH3Workflow`）。
pub fn compile_comfy_h3_workflow(
    raw: &Value,
    input: &GenerationInput,
    files: &GenerationFiles,
    output_prefix: &str,
) -> Result<ComfyPrompt, GenerationError> {
    for (kind, list) in [
        (ReferenceKind::Image, &files.image),
        (ReferenceKind::Video, &files.video),
        (ReferenceKind::Audio, &files.audio),
    ] {
        let expected = input
            .references
            .iter()
            .filter(|reference| reference.kind == kind)
            .count();
        if list.len() != expected {
            return Err(GenerationError::invalid(
                "参考素材传入数量不一致，请重新提交并复制诊断信息",
            ));
        }
    }
    let canvas = h3_canvas_for_ratio(input.aspect_ratio, input.resolution);
    let duration_frames = h3_frames(input.duration_seconds as f64);
    let images = input
        .references
        .iter()
        .filter(|reference| reference.kind == ReferenceKind::Image)
        .collect::<Vec<_>>();
    let first_index = images
        .iter()
        .position(|reference| reference.role == Some(EdgeRole::FirstFrame));
    let last_index = images
        .iter()
        .position(|reference| reference.role == Some(EdgeRole::LastFrame));
    let first_frame = first_index
        .map(|index| files.image[index].clone())
        .unwrap_or_default();
    let last_frame = last_index
        .map(|index| files.image[index].clone())
        .unwrap_or_default();
    let replacements = BTreeMap::from([
        (
            "$TOO_PROMPT".to_string(),
            Value::String(input.prompt.clone()),
        ),
        ("$TOO_SEED".to_string(), Value::from(input.seed)),
        (
            "$TOO_DURATION_SECONDS".to_string(),
            Value::from(input.duration_seconds),
        ),
        (
            "$TOO_DURATION_FRAMES".to_string(),
            Value::from(duration_frames),
        ),
        ("$TOO_WIDTH".to_string(), Value::from(canvas.width)),
        ("$TOO_HEIGHT".to_string(), Value::from(canvas.height)),
        ("$TOO_FIRST_FRAME".to_string(), Value::String(first_frame)),
        ("$TOO_LAST_FRAME".to_string(), Value::String(last_frame)),
        (
            "$TOO_OUTPUT_PREFIX".to_string(),
            Value::String(output_prefix.to_string()),
        ),
    ]);
    let replaced = replace_markers(raw, &replacements);
    let found = collect_markers(raw, &replacements);
    let mut prompt = prompt_from_template(replaced)?;
    for marker in REQUIRED_MARKERS {
        if !found.contains(marker)
            && !(marker == "$TOO_DURATION_FRAMES" && found.contains("$TOO_DURATION_SECONDS"))
        {
            return Err(GenerationError::invalid(format!(
                "生成包工作流缺少必要绑定 {marker}"
            )));
        }
    }
    if input.resolution.is_some()
        && (!found.contains("$TOO_WIDTH") || !found.contains("$TOO_HEIGHT"))
    {
        return Err(GenerationError::invalid(
            "当前工作流缺少分辨率绑定，请更新生成包",
        ));
    }

    if input.variant == crate::logic::generation::project::H3Variant::Fl2va {
        let (generator_id, _) = unique_node(&prompt, "MiniMaxH3ImageToVideo")?;
        for (input_name, marker) in [
            ("first_frame", "$TOO_FIRST_FRAME"),
            ("last_frame", "$TOO_LAST_FRAME"),
        ] {
            let wanted = replacements
                .get(marker)
                .and_then(Value::as_str)
                .unwrap_or("");
            let loader = prompt.iter().find_map(|(id, node)| {
                (node.class_type == "LoadImage"
                    && node.inputs.get("image").and_then(Value::as_str) == Some(wanted))
                .then(|| id.clone())
            });
            if !wanted.is_empty() {
                if !found.contains(marker) || loader.is_none() {
                    return Err(GenerationError::invalid(format!(
                        "首尾帧工作流缺少 {marker} 图片加载节点"
                    )));
                }
                set_generator_input(
                    &mut prompt,
                    &generator_id,
                    input_name,
                    serde_json::json!([loader.unwrap(), 0]),
                );
            } else {
                remove_generator_input(&mut prompt, &generator_id, input_name);
                if let Some(loader) = loader {
                    prompt.remove(&loader);
                }
            }
        }
        return Ok(prompt);
    }

    let (generator_id, _) = unique_node(&prompt, "MiniMaxH3ReferenceToVideo")?;
    let adapt_video = raw.get("reference_video_adapter").and_then(Value::as_str)
        == Some("TooDesktopReferenceVideo");
    let mut next = NextNodeId::new(&prompt);
    for (index, file) in files.image.iter().enumerate() {
        let loader_id = next.allocate();
        prompt.insert(
            loader_id.clone(),
            ComfyPromptNode::new("LoadImage", serde_json::json!({ "image": file }))
                .with_title(format!("TooDesktop 参考图片 {}", index + 1)),
        );
        set_generator_input(
            &mut prompt,
            &generator_id,
            &format!("ref_images.ref_image_{index}"),
            serde_json::json!([loader_id, 0]),
        );
    }
    for (index, file) in files.video.iter().enumerate() {
        let loader_id = next.allocate();
        let components_id = next.allocate();
        let prepared_id = next.allocate();
        prompt.insert(
            loader_id.clone(),
            ComfyPromptNode::new("LoadVideo", serde_json::json!({ "file": file }))
                .with_title(format!("TooDesktop 参考视频 {}", index + 1)),
        );
        prompt.insert(
            components_id.clone(),
            ComfyPromptNode::new(
                "GetVideoComponents",
                serde_json::json!({ "video": [loader_id, 0] }),
            )
            .with_title(format!("TooDesktop 拆分参考视频 {}", index + 1)),
        );
        if adapt_video {
            prompt.insert(
                prepared_id.clone(),
                ComfyPromptNode::new(
                    "TooDesktopReferenceVideo",
                    serde_json::json!({
                        "images": [components_id, 0],
                        "audio": [components_id, 1],
                        "fps": [components_id, 2],
                        "max_frames": duration_frames,
                    }),
                )
                .with_title(format!("TooDesktop 适配参考视频 {}", index + 1)),
            );
        }
        let source = if adapt_video {
            prepared_id.clone()
        } else {
            components_id.clone()
        };
        set_generator_input(
            &mut prompt,
            &generator_id,
            &format!("ref_videos.ref_video_{index}"),
            serde_json::json!([source, 0]),
        );
        set_generator_input(
            &mut prompt,
            &generator_id,
            &format!("ref_video_audios.ref_video_audio_{index}"),
            serde_json::json!([source, 1]),
        );
    }
    for (index, file) in files.audio.iter().enumerate() {
        let loader_id = next.allocate();
        prompt.insert(
            loader_id.clone(),
            ComfyPromptNode::new("LoadAudio", serde_json::json!({ "audio": file }))
                .with_title(format!("TooDesktop 参考音频 {}", index + 1)),
        );
        set_generator_input(
            &mut prompt,
            &generator_id,
            &format!("ref_audios.ref_audio_{index}"),
            serde_json::json!([loader_id, 0]),
        );
    }
    Ok(prompt)
}

/// 递归替换精确匹配绑定占位符的字符串（`comfy-workflow.ts:67-75`）。
fn replace_markers(value: &Value, replacements: &BTreeMap<String, Value>) -> Value {
    match value {
        Value::String(text) => replacements
            .get(text)
            .cloned()
            .unwrap_or_else(|| value.clone()),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| replace_markers(item, replacements))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), replace_markers(item, replacements)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// 找出模板里出现过的绑定占位符（替换前收集，替换后同值无法区分）。
fn collect_markers(value: &Value, replacements: &BTreeMap<String, Value>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    fn visit(value: &Value, replacements: &BTreeMap<String, Value>, found: &mut BTreeSet<String>) {
        match value {
            Value::String(text) => {
                if replacements.contains_key(text) {
                    found.insert(text.clone());
                }
            }
            Value::Array(items) => {
                for item in items {
                    visit(item, replacements, found);
                }
            }
            Value::Object(map) => {
                for item in map.values() {
                    visit(item, replacements, found);
                }
            }
            _ => {}
        }
    }
    visit(value, replacements, &mut found);
    found
}

/// 解析工作流模板并校验节点结构（`promptFromTemplate`）。
fn prompt_from_template(value: Value) -> Result<ComfyPrompt, GenerationError> {
    let candidate = match value {
        Value::Object(map) => match map.get("prompt") {
            Some(Value::Object(prompt)) => Value::Object(prompt.clone()),
            _ => Value::Object(map),
        },
        _ => return Err(GenerationError::invalid("H3 工作流必须是 ComfyUI API JSON")),
    };
    let Value::Object(map) = candidate else {
        return Err(GenerationError::invalid("H3 工作流必须是 ComfyUI API JSON"));
    };
    let mut prompt = ComfyPrompt::new();
    for (id, node) in map {
        let Value::Object(node) = node else {
            return Err(GenerationError::invalid(format!("H3 工作流节点 {id} 无效")));
        };
        let Some(class_type) = node.get("class_type").and_then(Value::as_str) else {
            return Err(GenerationError::invalid(format!("H3 工作流节点 {id} 无效")));
        };
        let Some(inputs) = node.get("inputs").filter(|inputs| inputs.is_object()) else {
            return Err(GenerationError::invalid(format!("H3 工作流节点 {id} 无效")));
        };
        let meta = node.get("_meta").filter(|meta| meta.is_object()).cloned();
        prompt.insert(
            id,
            ComfyPromptNode {
                class_type: class_type.to_string(),
                inputs: inputs.clone(),
                meta,
            },
        );
    }
    Ok(prompt)
}

/// 唯一节点（`uniqueNode`）。
fn unique_node<'a>(
    prompt: &'a ComfyPrompt,
    class_type: &str,
) -> Result<(String, &'a ComfyPromptNode), GenerationError> {
    let matches = prompt
        .iter()
        .filter(|(_, node)| node.class_type == class_type)
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return Err(GenerationError::invalid(format!(
            "H3 工作流需要且只能包含一个 {class_type} 节点"
        )));
    }
    let (id, node) = matches[0];
    Ok((id.clone(), node))
}

fn set_generator_input(prompt: &mut ComfyPrompt, generator_id: &str, name: &str, value: Value) {
    if let Some(node) = prompt.get_mut(generator_id) {
        let object = node
            .inputs
            .as_object_mut()
            .expect("工作流节点 inputs 必须是对象");
        object.insert(name.to_string(), value);
    }
}

fn remove_generator_input(prompt: &mut ComfyPrompt, generator_id: &str, name: &str) {
    if let Some(node) = prompt.get_mut(generator_id) {
        if let Some(object) = node.inputs.as_object_mut() {
            object.remove(name);
        }
    }
}

/// 动态节点 id 分配（`nextNodeId`，从 9000 起找空闲）。
struct NextNodeId {
    next: u64,
    used: BTreeSet<String>,
}

impl NextNodeId {
    fn new(prompt: &ComfyPrompt) -> Self {
        Self {
            next: 9000,
            used: prompt.keys().cloned().collect(),
        }
    }

    fn allocate(&mut self) -> String {
        loop {
            let id = self.next.to_string();
            self.next += 1;
            if !self.used.contains(&id) {
                self.used.insert(id.clone());
                return id;
            }
        }
    }
}

/// 把素材清单拆成 ComfyUI 输入目录里的相对文件名（保持输入顺序）。
pub fn generation_files(input: &GenerationInput) -> GenerationFiles {
    let mut files = GenerationFiles::default();
    for reference in &input.references {
        let list = match reference.kind {
            ReferenceKind::Image => &mut files.image,
            ReferenceKind::Video => &mut files.video,
            ReferenceKind::Audio => &mut files.audio,
        };
        list.push(reference.path.display().to_string());
    }
    files
}

/// 解析可选的 `_meta.title`（测试/诊断用）。
pub fn node_title(node: &ComfyPromptNode) -> Option<&str> {
    node.meta
        .as_ref()
        .and_then(|meta| meta.get("title"))
        .and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::generation::backend::{GenerationInput, GenerationReference};
    use crate::logic::generation::project::H3Variant;
    use std::path::PathBuf;

    const REF2VA: &str = include_str!(
        "../../../../../resources/generation-packages/minimax-h3-native/workflows/ref2va.json"
    );
    const FL2VA: &str = include_str!(
        "../../../../../resources/generation-packages/minimax-h3-native/workflows/fl2va.json"
    );

    fn make_input(variant: H3Variant, references: Vec<GenerationReference>) -> GenerationInput {
        GenerationInput {
            project_id: "77777777-7777-4777-8777-777777777777".into(),
            node_id: "22222222-2222-4222-8222-222222222222".into(),
            prompt: "一只猫".into(),
            variant,
            duration_seconds: 6,
            aspect_ratio: AspectRatio::Ratio16x9,
            resolution: Some(Resolution::P768),
            seed: 42,
            references,
        }
    }

    fn reference(kind: ReferenceKind, name: &str, role: Option<EdgeRole>) -> GenerationReference {
        GenerationReference {
            kind,
            asset_id: "66666666-6666-4666-8666-666666666666".into(),
            role,
            path: PathBuf::from(name),
        }
    }

    fn template(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn frames_and_canvas_match_settings_ts() {
        assert_eq!(h3_frames(6.0), 158);
        assert_eq!(h3_frames(4.0), 107);
        assert!(h3_frames(0.0) >= 5);
        assert_eq!(
            h3_canvas_for_ratio(AspectRatio::Ratio16x9, Some(Resolution::P768)),
            CanvasSize {
                width: 1376,
                height: 768
            }
        );
        assert_eq!(
            h3_canvas_for_ratio(AspectRatio::Ratio9x16, Some(Resolution::P1024)),
            CanvasSize {
                width: 1024,
                height: 1824
            }
        );
        assert_eq!(
            h3_canvas_for_ratio(AspectRatio::Ratio21x9, Some(Resolution::P512)),
            CanvasSize {
                width: 1184,
                height: 512
            }
        );
        assert_eq!(
            h3_canvas_for_ratio(AspectRatio::Ratio16x9, None),
            CanvasSize {
                width: 1344,
                height: 768
            }
        );
    }

    #[test]
    fn compiles_bundled_ref2va_template() {
        let input = make_input(
            H3Variant::Ref2va,
            vec![
                reference(ReferenceKind::Image, "01-cat.png", None),
                reference(ReferenceKind::Video, "02-dog.mp4", None),
                reference(ReferenceKind::Audio, "03-voice.wav", None),
            ],
        );
        let files = GenerationFiles {
            image: vec!["too-desktop/job/01-cat.png".into()],
            video: vec!["too-desktop/job/02-dog.mp4".into()],
            audio: vec!["too-desktop/job/03-voice.wav".into()],
        };
        let raw = template(REF2VA);
        let base = raw["prompt"].as_object().unwrap().len();
        let prompt = compile_comfy_h3_workflow(&raw, &input, &files, "TooDesktop/job").unwrap();
        // 模板 + 图片装载 + 视频(装载/拆分/适配) + 音频装载。
        assert_eq!(prompt.len(), base + 1 + 3 + 1);
        let generator = prompt
            .values()
            .find(|node| node.class_type == "MiniMaxH3ReferenceToVideo")
            .unwrap();
        assert_eq!(generator.inputs["prompt"], "一只猫");
        assert_eq!(generator.inputs["length"], 158);
        assert_eq!(generator.inputs["width"], 1376);
        assert_eq!(generator.inputs["height"], 768);
        assert_eq!(generator.inputs["ref_images.ref_image_0"][1], 0);
        assert_eq!(generator.inputs["ref_videos.ref_video_0"][1], 0);
        assert_eq!(generator.inputs["ref_video_audios.ref_video_audio_0"][1], 1);
        assert_eq!(generator.inputs["ref_audios.ref_audio_0"][1], 0);
        let loader = prompt
            .values()
            .find(|node| node.class_type == "LoadImage")
            .unwrap();
        assert_eq!(loader.inputs["image"], "too-desktop/job/01-cat.png");
        assert_eq!(node_title(loader), Some("TooDesktop 参考图片 1"));
        let adapter = prompt
            .values()
            .find(|node| node.class_type == "TooDesktopReferenceVideo")
            .unwrap();
        assert_eq!(adapter.inputs["max_frames"], 158);
        let save = prompt
            .values()
            .find(|node| node.class_type == "SaveVideo")
            .unwrap();
        assert_eq!(save.inputs["filename_prefix"], "TooDesktop/job");
    }

    #[test]
    fn compiles_fl2va_with_first_and_last_frames() {
        let input = make_input(
            H3Variant::Fl2va,
            vec![
                reference(
                    ReferenceKind::Image,
                    "first.png",
                    Some(EdgeRole::FirstFrame),
                ),
                reference(ReferenceKind::Image, "last.png", Some(EdgeRole::LastFrame)),
            ],
        );
        let files = GenerationFiles {
            image: vec![
                "too-desktop/job/01-first.png".into(),
                "too-desktop/job/02-last.png".into(),
            ],
            ..Default::default()
        };
        let prompt =
            compile_comfy_h3_workflow(&template(FL2VA), &input, &files, "TooDesktop/job").unwrap();
        let generator = prompt
            .values()
            .find(|node| node.class_type == "MiniMaxH3ImageToVideo")
            .unwrap();
        assert_eq!(
            generator.inputs["first_frame"],
            serde_json::json!(["15", 0])
        );
        assert_eq!(generator.inputs["last_frame"], serde_json::json!(["16", 0]));
        assert_eq!(prompt["15"].inputs["image"], "too-desktop/job/01-first.png");
        assert_eq!(prompt["16"].inputs["image"], "too-desktop/job/02-last.png");
    }

    #[test]
    fn fl2va_removes_unbound_frame_loader() {
        let input = make_input(
            H3Variant::Fl2va,
            vec![reference(
                ReferenceKind::Image,
                "first.png",
                Some(EdgeRole::FirstFrame),
            )],
        );
        let files = GenerationFiles {
            image: vec!["too-desktop/job/01-first.png".into()],
            ..Default::default()
        };
        let prompt =
            compile_comfy_h3_workflow(&template(FL2VA), &input, &files, "TooDesktop/job").unwrap();
        let generator = prompt
            .values()
            .find(|node| node.class_type == "MiniMaxH3ImageToVideo")
            .unwrap();
        assert!(generator.inputs.get("last_frame").is_none());
        assert!(prompt.get("16").is_none());
        assert_eq!(prompt["15"].inputs["image"], "too-desktop/job/01-first.png");
    }

    #[test]
    fn rejects_missing_bindings_and_count_mismatch() {
        let input = make_input(H3Variant::Ref2va, Vec::new());
        let files = GenerationFiles::default();
        let mut raw = template(REF2VA);
        raw["prompt"]["6"]["inputs"]["noise_seed"] = serde_json::json!(1);
        let error = compile_comfy_h3_workflow(&raw, &input, &files, "out").unwrap_err();
        assert!(error.message.contains("$TOO_SEED"), "{}", error.message);

        let with_reference = make_input(
            H3Variant::Ref2va,
            vec![reference(ReferenceKind::Image, "cat.png", None)],
        );
        let error = compile_comfy_h3_workflow(&template(REF2VA), &with_reference, &files, "out")
            .unwrap_err();
        assert_eq!(
            error.message,
            "参考素材传入数量不一致，请重新提交并复制诊断信息"
        );

        let input = make_input(H3Variant::Ref2va, Vec::new());
        let mut raw = template(REF2VA);
        raw["prompt"]["5"]["inputs"]["width"] = serde_json::json!(768);
        raw["prompt"]["5"]["inputs"]["height"] = serde_json::json!(768);
        let error = compile_comfy_h3_workflow(&raw, &input, &files, "out").unwrap_err();
        assert!(error.message.contains("分辨率绑定"), "{}", error.message);
    }

    #[test]
    fn accepts_wrapped_prompt_and_requires_generator_classes() {
        let wrapped = serde_json::json!({
            "prompt": {
                "1": { "class_type": "MiniMaxH3ImageToVideo", "inputs": { "prompt": "$TOO_PROMPT" } },
                "2": { "class_type": "LoadImage", "inputs": { "image": "$TOO_FIRST_FRAME" } }
            }
        });
        let input = make_input(
            H3Variant::Fl2va,
            vec![reference(
                ReferenceKind::Image,
                "first.png",
                Some(EdgeRole::FirstFrame),
            )],
        );
        let files = GenerationFiles {
            image: vec!["first.png".into()],
            ..Default::default()
        };
        let error = compile_comfy_h3_workflow(&wrapped, &input, &files, "out").unwrap_err();
        assert!(error.message.contains("$TOO_SEED"), "{}", error.message);

        let wrong = serde_json::json!({
            "prompt": {
                "1": { "class_type": "SomeOther", "inputs": {
                    "prompt": "$TOO_PROMPT", "seed": "$TOO_SEED", "length": "$TOO_DURATION_FRAMES",
                    "width": "$TOO_WIDTH", "height": "$TOO_HEIGHT"
                }}
            }
        });
        let error = compile_comfy_h3_workflow(&wrong, &input, &files, "out").unwrap_err();
        assert!(
            error.message.contains("MiniMaxH3ImageToVideo"),
            "{}",
            error.message
        );

        let invalid = serde_json::json!({ "prompt": { "1": { "inputs": {} } } });
        let error = compile_comfy_h3_workflow(&invalid, &input, &files, "out").unwrap_err();
        assert!(error.message.contains("节点 1 无效"), "{}", error.message);

        assert!(compile_comfy_h3_workflow(&serde_json::json!(1), &input, &files, "out").is_err());
    }

    #[test]
    fn generation_files_keep_reference_order() {
        let input = make_input(
            H3Variant::Ref2va,
            vec![
                reference(ReferenceKind::Image, "a.png", None),
                reference(ReferenceKind::Video, "b.mp4", None),
                reference(ReferenceKind::Image, "c.png", None),
            ],
        );
        let files = generation_files(&input);
        assert_eq!(files.image, vec!["a.png", "c.png"]);
        assert_eq!(files.video, vec!["b.mp4"]);
        assert!(files.audio.is_empty());
    }
}
