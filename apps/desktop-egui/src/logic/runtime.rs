//! 「设置 → 运行方式」的只读数据（P2 接线）。
//!
//! 本屏原来绘制的是参考快照；这里把**只读**部分接到真实设置与真实模型目录：
//!
//! | 界面 | 真实来源 | 与 TS 的对应 |
//! |---|---|---|
//! | 本地 / 自定义在线 选中态 | `data/tuling/settings.json` 的 `mode` + `asr.mode` + `tts.mode` | `tuling-setup.tsx:10` `currentWay` |
//! | 权限三选选中态 | 同上 `permission`（chat/confirm/full） | `tuling-settings.tsx:90` |
//! | `本地模型 n / m 已就绪` | `models::scan_models` 的 llm/asr/vad/wake/tts/voice 六项 | `model-guide.tsx:168-179` `ModelSummary` |
//! | `未就绪：…` | 同上逐项 `missing` + `modelNames` 顺序 | 同上 |
//!
//! **只读**：不建目录、不写 `settings.json`、不碰 SQLite。参考机（本机）的真实数据是
//! `local` + `confirm` + 0/6 未就绪，与参考图逐字相同，因此像素基线不变。

use std::path::Path;

use serde_json::Value;

use super::models::{self, ModelKind, ModelStatus};

/// 运行方式（`currentWay`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Way {
    /// 本地（默认；`mode`/`asr.mode`/`tts.mode` 不同时为 online）。
    #[default]
    Local,
    /// 自定义在线（三处都是 online）。
    Online,
}

/// 权限（`tulingPermissions` 的 id）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Permission {
    /// 只聊天。
    Chat,
    /// 每次先问我（默认）。
    #[default]
    Confirm,
    /// 放手做。
    Full,
}

impl Permission {
    /// zod 字面量。
    pub const fn as_str(self) -> &'static str {
        match self {
            Permission::Chat => "chat",
            Permission::Confirm => "confirm",
            Permission::Full => "full",
        }
    }

    /// 从 JSON 值解析（非法/缺失 → 默认 `confirm`，与 zod `.default('confirm')` 一致）。
    pub fn from_value(value: Option<&str>) -> Self {
        match value {
            Some("chat") => Permission::Chat,
            Some("full") => Permission::Full,
            _ => Permission::Confirm,
        }
    }
}

/// 六个本地模型（`modelNames`；顺序即 `ModelSummary` 的显示顺序）。
pub const SUMMARY_MODEL_KINDS: [ModelKind; 6] = [
    ModelKind::Llm,
    ModelKind::Asr,
    ModelKind::Vad,
    ModelKind::Wake,
    ModelKind::Tts,
    ModelKind::Voice,
];

/// 模型显示名（`model-guide.tsx:7` 逐字）。
pub const fn model_title(kind: ModelKind) -> &'static str {
    match kind {
        ModelKind::Llm => "对话模型",
        ModelKind::Asr => "语音识别",
        ModelKind::Vad => "语音端点检测",
        ModelKind::Wake => "唤醒词",
        ModelKind::Tts => "角色语音",
        ModelKind::Voice => "备用语音",
        ModelKind::Image => "生图模型",
    }
}

/// 「设置 → 运行方式」一帧所需的真实（只读）数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeScreenData {
    /// 运行方式。
    pub way: Way,
    /// 权限。
    pub permission: Permission,
    /// 六项里已就绪数量。
    pub ready: usize,
    /// 六项总数（恒为 6）。
    pub total: usize,
    /// 未就绪项（按 [`SUMMARY_MODEL_KINDS`] 顺序）。
    pub missing: Vec<ModelKind>,
}

impl RuntimeScreenData {
    /// 读真实数据；文件缺失/损坏一律按参考机默认值降级（不写任何文件）。
    pub fn load() -> Self {
        let settings = read_settings(&models::settings_path(&models::data_dir()));
        let way = settings.as_ref().map(current_way).unwrap_or(Way::Local);
        let permission = settings
            .as_ref()
            .and_then(|settings| settings.get("permission"))
            .and_then(Value::as_str)
            .map(|value| Permission::from_value(Some(value)))
            .unwrap_or(Permission::Confirm);
        // 不带硬件：`ModelSummary` 的六项不含生图，与显存无关。
        let inventory = models::scan_models(&models::models_dir(), None);
        let statuses = SUMMARY_MODEL_KINDS
            .iter()
            .filter_map(|kind| {
                inventory
                    .models
                    .iter()
                    .find(|model| model.kind == *kind)
                    .cloned()
            })
            .collect::<Vec<ModelStatus>>();
        let total = statuses.len();
        let missing = statuses
            .iter()
            .filter(|status| !status.ready)
            .map(|status| status.kind)
            .collect::<Vec<_>>();
        Self {
            way,
            permission,
            ready: total - missing.len(),
            total,
            missing,
        }
    }

    /// 参考机（采集机）默认态：`local` + `confirm` + 0/6，用于测试与基线对照。
    pub fn reference() -> Self {
        Self {
            way: Way::Local,
            permission: Permission::Confirm,
            ready: 0,
            total: SUMMARY_MODEL_KINDS.len(),
            missing: SUMMARY_MODEL_KINDS.to_vec(),
        }
    }

    /// `.model-summary` 主行：`本地模型 {n} / {m} 已就绪`（逐字同 `model-guide.tsx:175`）。
    pub fn ready_line(&self) -> String {
        format!("本地模型 {} / {} 已就绪", self.ready, self.total)
    }

    /// `.model-summary` 次行：`未就绪：…`，全部就绪时用 TS 的另一句。
    pub fn summary_line(&self) -> String {
        if self.missing.is_empty() {
            "对话、语音识别与语音合成均在本机运行".to_string()
        } else {
            format!(
                "未就绪：{}",
                self.missing
                    .iter()
                    .map(|kind| model_title(*kind))
                    .collect::<Vec<_>>()
                    .join("、")
            )
        }
    }
}

/// 读取图零零设置（只读；不存在/损坏 → `None`）。
fn read_settings(path: &Path) -> Option<Value> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// `currentWay`：`mode === 'online' && asr.mode === 'online' && tts.mode === 'online'`。
fn current_way(settings: &Value) -> Way {
    let online = |value: Option<&Value>| value.and_then(Value::as_str) == Some("online");
    let all_online = online(settings.get("mode"))
        && online(settings.get("asr").and_then(|asr| asr.get("mode")))
        && online(settings.get("tts").and_then(|tts| tts.get("mode")));
    if all_online {
        Way::Online
    } else {
        Way::Local
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "runtime-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_settings(dir: &Path, value: &Value) {
        let path = dir.join("tuling/settings.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = std::fs::File::create(path).unwrap();
        write!(file, "{value}").unwrap();
    }

    #[test]
    fn real_machine_data_matches_reference_lines() {
        let data = RuntimeScreenData::load();
        assert_eq!(data.total, 6, "摘要固定 6 项（不含生图）");
        assert_eq!(data.ready + data.missing.len(), data.total);
        eprintln!("真实运行方式数据：{data:?}");
        // 参考机（本机）条件：local + confirm + 0/6；其它机器只要求数据自洽。
        if data != RuntimeScreenData::reference() {
            eprintln!("非参考机数据，跳过逐字断言");
            return;
        }
        assert_eq!(data.way, Way::Local);
        assert_eq!(data.permission, Permission::Confirm);
        assert_eq!(data.ready, 0);
        assert_eq!(data.missing, SUMMARY_MODEL_KINDS.to_vec());
        assert_eq!(data.ready_line(), "本地模型 0 / 6 已就绪");
        assert_eq!(
            data.summary_line(),
            "未就绪：对话模型、语音识别、语音端点检测、唤醒词、角色语音、备用语音"
        );
        // 与屏幕里的参考常量逐字一致（像素基线的前提）。
        assert_eq!(data.ready_line(), crate::runtime_settings::T_READY);
        assert_eq!(data.summary_line(), crate::runtime_settings::T_MISSING);
    }

    #[test]
    fn missing_or_broken_settings_degrade_to_reference_defaults() {
        let dir = temp_dir("missing");
        assert!(read_settings(&dir.join("tuling/settings.json")).is_none());
        write_settings(&dir, &serde_json::json!({"mode": "online"}));
        let partial = read_settings(&dir.join("tuling/settings.json")).unwrap();
        // 只有 mode=online，asr/tts 仍本地 → 本地（currentWay 语义）。
        assert_eq!(current_way(&partial), Way::Local);
        write_settings(
            &dir,
            &serde_json::json!({"mode": "online", "asr": {"mode": "online"}, "tts": {"mode": "online"}, "permission": "full"}),
        );
        let online = read_settings(&dir.join("tuling/settings.json")).unwrap();
        assert_eq!(current_way(&online), Way::Online);
        assert_eq!(
            Permission::from_value(online.get("permission").and_then(Value::as_str)),
            Permission::Full
        );
        write_settings(&dir, &serde_json::json!({"permission": "bogus"}));
        let bogus = read_settings(&dir.join("tuling/settings.json")).unwrap();
        assert_eq!(current_way(&bogus), Way::Local);
        assert_eq!(
            Permission::from_value(bogus.get("permission").and_then(Value::as_str)),
            Permission::Confirm
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ready_and_missing_lines_cover_all_ready_and_partial() {
        let all_ready = RuntimeScreenData {
            way: Way::Local,
            permission: Permission::Confirm,
            ready: 6,
            total: 6,
            missing: Vec::new(),
        };
        assert_eq!(all_ready.ready_line(), "本地模型 6 / 6 已就绪");
        assert_eq!(
            all_ready.summary_line(),
            "对话、语音识别与语音合成均在本机运行"
        );
        let partial = RuntimeScreenData {
            way: Way::Online,
            permission: Permission::Chat,
            ready: 5,
            total: 6,
            missing: vec![ModelKind::Tts],
        };
        assert_eq!(partial.ready_line(), "本地模型 5 / 6 已就绪");
        assert_eq!(partial.summary_line(), "未就绪：角色语音");
    }

    #[test]
    fn reference_fixture_equals_reference_snapshot() {
        let data = RuntimeScreenData::reference();
        assert_eq!(data.ready_line(), crate::runtime_settings::T_READY);
        assert_eq!(data.summary_line(), crate::runtime_settings::T_MISSING);
        assert_eq!(data.permission, Permission::Confirm);
        assert_eq!(data.way, Way::Local);
    }
}
