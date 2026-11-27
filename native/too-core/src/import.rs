//! `import`：按分类规则导入模型。
//!
//! 分类规则与 `packages/ai/model-import.ts` 的 `classifyModel` 语义一致；
//! 归档 / 目录走「本地 staging 完整解压后整目录替换」，单文件走「临时文件 + 改名」；
//! 对话模型额外写 `models/llm/selected.json`。

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use serde_json::{json, Value};

use crate::error::*;
use crate::extract::{self, ExtractLimits};
use crate::fsutil::{self, StagingGuard};
use crate::output::Sink;

// ---- 导入跳过提示（与现有 TS 文案一致）----
pub const REASON_NOT_FOUND: &str = "文件不存在或打不开";
pub const REASON_MM_PROJ: &str = "这是图片理解用的附加文件，聊天不需要";
pub const REASON_INT8: &str = "这是 int8 版本，很多电脑上识别不出文字，请下载不带 int8 的版本";
pub const REASON_UNKNOWN_FILE: &str = "认不出这个文件。请放“设置 → 模型”里列出的文件";
pub const REASON_UNKNOWN_ARCHIVE: &str = "认不出这个压缩包。请放“设置 → 模型”里列出的文件";
pub const REASON_PUT_FAILED: &str = "没能放进去：文件可能不完整，或正被其他程序占用";
pub const REASON_DISK_FULL: &str = "磁盘空间不够，清出空间后再试";

pub const REASON_ALL: &[&str] = &[
    REASON_NOT_FOUND,
    REASON_MM_PROJ,
    REASON_INT8,
    REASON_UNKNOWN_FILE,
    REASON_UNKNOWN_ARCHIVE,
    REASON_PUT_FAILED,
    REASON_DISK_FULL,
];

/// 进度阶段文案的固定前缀（其余为模型分类名称与数字）。
pub const STAGE_LABEL_PREFIX: &str = "正在解压：";
pub const STAGE_PUT_PREFIX: &str = "正在放入：";

/// 模型分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    Llm,
    Tts,
    Asr,
    Vad,
    Wake,
    Voice,
    Image,
}

impl ModelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelKind::Llm => "llm",
            ModelKind::Tts => "tts",
            ModelKind::Asr => "asr",
            ModelKind::Vad => "vad",
            ModelKind::Wake => "wake",
            ModelKind::Voice => "voice",
            ModelKind::Image => "image",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ModelKind::Llm => "对话模型",
            ModelKind::Tts => "图零零的声音",
            ModelKind::Asr => "听懂你说话",
            ModelKind::Vad => "判断说完",
            ModelKind::Wake => "唤醒词",
            ModelKind::Voice => "备用声音",
            ModelKind::Image => "生图模型",
        }
    }
}

/// 分类结果：导入（含是否需要解压）或跳过（含原因）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Classification {
    Import { kind: ModelKind, extract: bool },
    Skip { reason: &'static str },
}

/// 取路径的最后一段（同时兼容 `/` 与 `\` 分隔）。
pub fn base_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

fn is_archive_name(name: &str) -> bool {
    name.ends_with(".tar.bz2")
        || name.ends_with(".tar.gz")
        || name.ends_with(".tgz")
        || name.ends_with(".zip")
}

fn has_qwen_image_or_vl(name: &str) -> bool {
    name.contains("qwenimage")
        || name.contains("qwen-image")
        || name.contains("qwen_image")
        || name.contains("qwen3vl")
        || name.contains("qwen3-vl")
        || name.contains("qwen3_vl")
}

fn is_fun_asr(name: &str) -> bool {
    name.contains("funasr") || name.contains("fun-asr")
}

fn is_melo_or_vits(name: &str) -> bool {
    name.contains("melo") || name.contains("vits")
}

/// 模型分类（语义与 `packages/ai/model-import.ts` 的 `classifyModel` 一致）。
pub fn classify_model(path: &str, is_directory: bool) -> Classification {
    use Classification::*;
    use ModelKind::*;
    let name = base_name(path).to_ascii_lowercase();
    let archive = is_archive_name(&name);
    // 生图：Qwen-Image / Qwen3-VL 及其附加件都进 image。
    if (name.ends_with(".gguf") || name.ends_with(".safetensors"))
        && (has_qwen_image_or_vl(&name) || (name.contains("mmproj") && !name.contains("tts")))
    {
        return Import {
            kind: Image,
            extract: false,
        };
    }
    if name.ends_with(".gguf") {
        if name.contains("qwen3-tts") {
            return Import {
                kind: Tts,
                extract: false,
            };
        }
        if name.contains("mmproj") {
            return Skip {
                reason: REASON_MM_PROJ,
            };
        }
        return Import {
            kind: Llm,
            extract: false,
        };
    }
    if name == "silero_vad.onnx" {
        return Import {
            kind: Vad,
            extract: false,
        };
    }
    if !archive && !is_directory {
        return Skip {
            reason: REASON_UNKNOWN_FILE,
        };
    }
    if is_fun_asr(&name) {
        return if name.contains("int8") {
            Skip {
                reason: REASON_INT8,
            }
        } else {
            Import {
                kind: Asr,
                extract: archive,
            }
        };
    }
    if name.contains("kws") {
        return Import {
            kind: Wake,
            extract: archive,
        };
    }
    if is_melo_or_vits(&name) {
        return Import {
            kind: Voice,
            extract: archive,
        };
    }
    if name.contains("silero") {
        return Import {
            kind: Vad,
            extract: archive,
        };
    }
    Skip {
        reason: REASON_UNKNOWN_ARCHIVE,
    }
}

pub struct ImportArgs<'a> {
    pub files: &'a [String],
    pub models: &'a str,
    pub temp: Option<&'a str>,
}

/// 执行导入。
pub fn run(a: &ImportArgs, sink: &Sink) -> Result<Value, CoreError> {
    if a.files.is_empty() || a.models.is_empty() {
        return Err(CoreError::bad_args());
    }
    let limits = ExtractLimits::default();
    let root = fsutil::temp_root(a.temp);
    let mut imported: Vec<Value> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();

    for path in a.files {
        let name = base_name(path).to_string();
        let meta = match fs::metadata(path) {
            Ok(m) => m,
            Err(_) => {
                skipped.push(json!({ "name": name, "reason": REASON_NOT_FOUND }));
                continue;
            }
        };
        let is_dir = meta.is_dir();
        let classified = classify_model(path, is_dir);
        let (kind, extract) = match classified {
            Classification::Skip { reason } => {
                skipped.push(json!({ "name": name, "reason": reason }));
                continue;
            }
            Classification::Import { kind, extract } => (kind, extract || is_dir),
        };
        let dir = Path::new(a.models).join(kind.as_str());
        match import_one(
            path, &name, kind, extract, is_dir, &dir, &root, &limits, sink,
        ) {
            Ok(()) => imported.push(json!({ "name": name, "kind": kind.as_str() })),
            Err(e) => skipped.push(json!({ "name": name, "reason": skip_reason(&e) })),
        }
    }
    Ok(json!({ "imported": imported, "skipped": skipped }))
}

fn skip_reason(e: &CoreError) -> &'static str {
    match e.code {
        CODE_DISK_FULL => REASON_DISK_FULL,
        CODE_BAD_ARCHIVE | CODE_UNSAFE_PATH | CODE_UNSAFE_LINK | CODE_TOO_LARGE
        | CODE_TOO_MANY_FILES => e.message,
        _ => REASON_PUT_FAILED,
    }
}

fn stage_extract(kind: ModelKind) -> String {
    format!("{STAGE_LABEL_PREFIX}{}", kind.label())
}

fn stage_put(kind: ModelKind, done: u64, total: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    format!(
        "{STAGE_PUT_PREFIX}{}（{:.1} / {:.1} GB）",
        kind.label(),
        done as f64 / GIB,
        total as f64 / GIB
    )
}

#[allow(clippy::too_many_arguments)]
fn import_one(
    src: &str,
    name: &str,
    kind: ModelKind,
    extract: bool,
    is_dir: bool,
    dir: &Path,
    root: &Path,
    limits: &ExtractLimits,
    sink: &Sink,
) -> Result<(), CoreError> {
    fs::create_dir_all(dir).map_err(|e| CoreError::from_io(&e))?;
    if extract {
        // 归档 / 目录：本地 staging 完整就绪后，整目录替换。
        let guard = StagingGuard::new(root, "too-import").map_err(|e| CoreError::from_io(&e))?;
        let staging = guard.0.clone();
        sink(&json!({ "name": name, "stage": stage_extract(kind), "progress": 0.0 }));
        if is_dir {
            let dst = staging.join(name);
            fsutil::copy_tree(Path::new(src), &dst).map_err(|e| CoreError::from_io(&e))?;
        } else {
            let mut last_emit = Instant::now();
            let mut cb = |done: u64, total: u64| {
                if last_emit.elapsed().as_millis() >= 300 {
                    last_emit = Instant::now();
                    let frac = if total > 0 {
                        done as f64 / total as f64
                    } else {
                        0.0
                    };
                    sink(&json!({ "name": name, "stage": stage_extract(kind), "progress": frac }));
                }
            };
            extract::extract_archive_into(Path::new(src), &staging, limits, &mut cb)?;
        }
        // 整目录替换（崩溃安全）：旧目录先改名备份，成功后删备份，失败回滚。
        replace_dir_contents(dir, &staging, &mut |from: &Path, to: &Path| {
            if from.is_dir() {
                fsutil::move_tree(from, to)
            } else {
                fsutil::stream_move(from, to, &mut |_| {})
            }
        })
        .map_err(|e| CoreError::from_io(&e))?;
        guard.finish();
    } else {
        // 单文件：临时文件 + 改名，绝不出现半份文件。
        let dst = dir.join(name);
        let tmp = partial_of(&dst);
        let total = fs::metadata(src).map(|m| m.len()).unwrap_or(0);
        let mut last_emit = Instant::now();
        let mut cb = |done: u64| {
            if last_emit.elapsed().as_millis() >= 300 || done >= total {
                last_emit = Instant::now();
                let frac = if total > 0 {
                    done as f64 / total as f64
                } else {
                    1.0
                };
                sink(
                    &json!({ "name": name, "stage": stage_put(kind, done, total), "progress": frac }),
                );
            }
        };
        fsutil::stream_copy(Path::new(src), &tmp, &mut cb).map_err(|e| CoreError::from_io(&e))?;
        fsutil::atomic_replace(&tmp, &dst).map_err(|e| CoreError::from_io(&e))?;
        if kind == ModelKind::Llm {
            write_selected(dir, name)?;
        }
    }
    Ok(())
}

fn partial_of(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".partial");
    PathBuf::from(s)
}

static REPLACE_STAMP: AtomicU64 = AtomicU64::new(0);

/// 整目录替换（崩溃安全）：
/// 1. 旧目录先改名为同目录备份（同卷原子改名）；
/// 2. staging 的内容全部移入新目录后，删除备份；
/// 3. 中途失败则回滚：清掉半份新内容，把备份改名回来，旧数据完整保留。
pub fn replace_dir_contents(
    dir: &Path,
    staging: &Path,
    move_entry: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let had_old = dir.exists();
    let name = dir
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "dir".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = REPLACE_STAMP.fetch_add(1, Ordering::Relaxed);
    let backup = dir.with_file_name(format!(
        ".too-backup-{name}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    if had_old {
        fs::rename(dir, &backup)?;
    }
    let result = (|| -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        for entry in fs::read_dir(staging)? {
            let entry = entry?;
            move_entry(&entry.path(), &dir.join(entry.file_name()))?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            if had_old {
                let _ = fs::remove_dir_all(&backup);
            }
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_dir_all(dir);
            if had_old {
                let _ = fs::rename(&backup, dir);
            }
            Err(e)
        }
    }
}

/// 写 `models/llm/selected.json`（对话模型导入后即为当前选中）。
fn write_selected(dir: &Path, name: &str) -> Result<(), CoreError> {
    let dst = dir.join("selected.json");
    let tmp = partial_of(&dst);
    let body = json!({ "file": name }).to_string();
    {
        let mut f = File::create(&tmp).map_err(|e| CoreError::from_io(&e))?;
        f.write_all(body.as_bytes())
            .map_err(|e| CoreError::from_io(&e))?;
        f.flush().map_err(|e| CoreError::from_io(&e))?;
    }
    fsutil::atomic_replace(&tmp, &dst).map_err(|e| CoreError::from_io(&e))
}

/// 进度阶段样例（供文案规范自查）。
pub fn stage_samples() -> Vec<String> {
    vec![
        stage_extract(ModelKind::Llm),
        stage_put(ModelKind::Llm, 0, 1024 * 1024 * 1024),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_matches_ts_rules() {
        assert_eq!(
            classify_model("a.gguf", false),
            Classification::Import {
                kind: ModelKind::Llm,
                extract: false
            }
        );
        assert_eq!(
            classify_model("qwen3-tts.gguf", false),
            Classification::Import {
                kind: ModelKind::Tts,
                extract: false
            }
        );
        assert_eq!(
            classify_model("qwen-image-vae.safetensors", false),
            Classification::Import {
                kind: ModelKind::Image,
                extract: false
            }
        );
        assert_eq!(
            classify_model("silero_vad.onnx", false),
            Classification::Import {
                kind: ModelKind::Vad,
                extract: false
            }
        );
        assert_eq!(
            classify_model("fun-asr-en.tar.bz2", false),
            Classification::Import {
                kind: ModelKind::Asr,
                extract: true
            }
        );
        assert_eq!(
            classify_model("kws.zip", false),
            Classification::Import {
                kind: ModelKind::Wake,
                extract: true
            }
        );
        assert_eq!(
            classify_model("vits-pack", true),
            Classification::Import {
                kind: ModelKind::Voice,
                extract: false
            }
        );
        assert_eq!(
            classify_model("fun-asr-int8.tgz", false),
            Classification::Skip {
                reason: REASON_INT8
            }
        );
        assert_eq!(
            classify_model("x.bin", false),
            Classification::Skip {
                reason: REASON_UNKNOWN_FILE
            }
        );
        assert_eq!(
            classify_model("mystery.zip", false),
            Classification::Skip {
                reason: REASON_UNKNOWN_ARCHIVE
            }
        );
    }

    #[test]
    fn base_name_splits_on_both_separators() {
        assert_eq!(base_name("C:\\models\\a.gguf"), "a.gguf");
        assert_eq!(base_name("/x/y/z.bin"), "z.bin");
    }

    #[test]
    fn stage_texts_are_simple_chinese() {
        for s in stage_samples() {
            assert!(s.starts_with(STAGE_LABEL_PREFIX) || s.starts_with(STAGE_PUT_PREFIX));
            assert!(!s.contains('\\') && !s.contains(':'));
        }
    }
}
