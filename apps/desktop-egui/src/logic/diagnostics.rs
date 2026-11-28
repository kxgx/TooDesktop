//! 结构化诊断日志（P7）：逐行 JSON、脱敏、2 MiB 轮转与诊断报告。
//!
//! 规范来源：`packages/core/diagnostics.ts`、`docs/diagnostics.md`。
//!
//! - **同一文件**：`<data>/logs/too-desktop.log`，一行一个 JSON 对象，
//!   键顺序与 TS 相同：`at` / `level` / `scope` / `message` / `details`。
//! - **轮转**：达到 2 MiB 时改名为 `too-desktop.previous.log`（只保留一代）。
//!   桌面宿主进程只追加不轮转（`docs/contracts/desktop-host-v1.md`）；Rust 侧有
//!   [`DiagnosticOptions::rotate`] 开关。
//! - **脱敏**（`diagnostics.ts:51-60`）：数据目录 → `%DATA%`、Lively 配置 → `%LIVELY_PROFILE%`、
//!   用户目录 → `%USERPROFILE%`、额外路径 → `%APP_PATH_n%`；`Bearer …`、`token`/`authorization`
//!   值、64 位十六进制串一律替换。不记录素材正文、对话正文与请求参数。
//! - **报告**：`diagnostic-latest.txt`（版本、环境、状态、最近日志、Lively/ComfyUI 日志尾部）。
//!
//! Rust 没有 Electron 的 `health`/`localAI`/`event` 快照字段，报告只写 P2/P3 已存在的状态；
//! 缺失字段在 `docs/p7-sidecar-api-report.md` 记录，不伪造。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::store::contracts::{ItemKind, Snapshot};

/// 单个日志文件轮转阈值（`diagnostics.ts:44`，2 MiB）。
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
/// 日志文件名。
pub const LOG_FILE: &str = "too-desktop.log";
/// 上一代日志文件名。
pub const PREVIOUS_LOG_FILE: &str = "too-desktop.previous.log";
/// 诊断报告文件名。
pub const REPORT_FILE: &str = "diagnostic-latest.txt";
/// 报告里读取日志的字符上限（`diagnostics.ts:104`）。
pub const REPORT_LOG_CHARS: usize = 64_000;
/// 外部日志（Lively/ComfyUI）尾部的字符上限（`diagnostics.ts:79,86`）。
pub const EXTERNAL_LOG_CHARS: usize = 32_000;

/// 诊断级别（`DiagnosticLevel`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticLevel {
    /// 常规信息。
    Info,
    /// 可恢复问题。
    Warn,
    /// 失败。
    Error,
}

impl DiagnosticLevel {
    /// JSON 字面量（= serde rename）。
    pub const fn as_str(self) -> &'static str {
        match self {
            DiagnosticLevel::Info => "info",
            DiagnosticLevel::Warn => "warn",
            DiagnosticLevel::Error => "error",
        }
    }
}

/// 构造选项（`DiagnosticLog` 的 `{ rotate?: boolean }`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticOptions {
    /// 构造时是否按大小轮转（桌面宿主为 `false`）。
    pub rotate: bool,
}

impl Default for DiagnosticOptions {
    fn default() -> Self {
        Self { rotate: true }
    }
}

/// 日志写盘用的错误对象（`errorValue` 的 name/message；Rust 无 stack）。
#[derive(Debug, Serialize)]
struct ErrorValue<'a> {
    name: &'a str,
    message: String,
}

/// 一行日志（字段顺序固定，与 TS `JSON.stringify` 一致）。
#[derive(Debug, Serialize)]
struct LogEntry {
    at: String,
    level: DiagnosticLevel,
    scope: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
}

/// 诊断日志（`DiagnosticLog`）。
pub struct DiagnosticLog {
    root: PathBuf,
    version: String,
    lively_profile: PathBuf,
    directory: PathBuf,
    log_path: PathBuf,
    report_path: PathBuf,
    /// （原文, 替换标签），按原文长度降序。
    replacements: Vec<(PathBuf, String)>,
    /// 多线程（侧车读线程 + 应用线程）写同一文件时按行串行。
    write_lock: Mutex<()>,
}

impl std::fmt::Debug for DiagnosticLog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DiagnosticLog")
            .field("directory", &self.directory)
            .field("version", &self.version)
            .finish()
    }
}

impl DiagnosticLog {
    /// 打开数据根下的诊断日志。
    ///
    /// **尽力而为**：目录创建/轮转失败不阻止应用启动（只会在写日志时再失败）；
    /// 与 TS 不同，这里不让诊断设施成为启动阻塞项。
    pub fn new(
        root: impl Into<PathBuf>,
        version: impl Into<String>,
        lively_profile: impl Into<PathBuf>,
        paths: Vec<PathBuf>,
        options: DiagnosticOptions,
    ) -> Self {
        let root = root.into();
        let lively_profile = lively_profile.into();
        let directory = root.join("logs");
        let log_path = directory.join(LOG_FILE);
        let report_path = directory.join(REPORT_FILE);
        let user_profile = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .filter(|path| !path.as_os_str().is_empty());
        let mut replacements = vec![
            (root.clone(), "%DATA%".to_string()),
            (lively_profile.clone(), "%LIVELY_PROFILE%".to_string()),
        ];
        if let Some(profile) = user_profile {
            replacements.push((profile, "%USERPROFILE%".to_string()));
        }
        for (index, path) in paths.into_iter().enumerate() {
            replacements.push((path, format!("%APP_PATH_{}%", index + 1)));
        }
        replacements.retain(|(value, _)| !value.as_os_str().is_empty());
        replacements
            .sort_by(|(left, _), (right, _)| right.as_os_str().len().cmp(&left.as_os_str().len()));
        let log = Self {
            root,
            version: version.into(),
            lively_profile,
            directory,
            log_path,
            report_path,
            replacements,
            write_lock: Mutex::new(()),
        };
        let _ = fs::create_dir_all(&log.directory);
        if options.rotate {
            log.rotate();
        }
        log
    }

    /// 日志目录（`<data>/logs`）。
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// 当前日志文件。
    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    /// 诊断报告文件。
    pub fn report_path(&self) -> &Path {
        &self.report_path
    }

    /// 数据根（报告/脱敏用）。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 轮转：达到 2 MiB 时把当前日志改名成 `too-desktop.previous.log`（只留一代）。
    ///
    /// 返回是否发生轮转。
    pub fn rotate(&self) -> bool {
        let Ok(metadata) = fs::metadata(&self.log_path) else {
            return false;
        };
        if metadata.len() < MAX_LOG_BYTES {
            return false;
        }
        let previous = self.directory.join(PREVIOUS_LOG_FILE);
        let Ok(_guard) = self.write_lock.lock() else {
            return false;
        };
        let _ = fs::remove_file(&previous);
        fs::rename(&self.log_path, &previous).is_ok()
    }

    /// 按 `diagnostics.ts:51-60` 脱敏。
    pub fn sanitize(&self, value: &str) -> String {
        let mut result = value.to_string();
        for (raw, label) in &self.replacements {
            let text = raw.to_string_lossy();
            let mut forms = vec![text.to_string()];
            if text.contains('\\') {
                forms.push(text.replace('\\', "/"));
            }
            for form in forms {
                let pattern = format!("(?i){}", regex::escape(&form));
                if let Ok(regex) = Regex::new(&pattern) {
                    result = regex.replace_all(&result, label.as_str()).into_owned();
                }
            }
        }
        static BEARER: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        static SECRET: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        static HEX64: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        let bearer = BEARER
            .get_or_init(|| Regex::new(r#"(?i)(Bearer\s+)[^\s"']+"#).expect("Bearer 脱敏正则"));
        let secret = SECRET.get_or_init(|| {
            Regex::new(
                r#"(?i)((?:"|')?(?:token|authorization)(?:"|')?\s*[:=]\s*(?:"|')?)[^\s,"'}]+"#,
            )
            .expect("token 脱敏正则")
        });
        let hex64 =
            HEX64.get_or_init(|| Regex::new(r"(?i)\b[a-f0-9]{64}\b").expect("64 位值脱敏正则"));
        result = bearer.replace_all(&result, "${1}[已脱敏]").into_owned();
        result = secret.replace_all(&result, "${1}[已脱敏]").into_owned();
        hex64.replace_all(&result, "[已脱敏的64位值]").into_owned()
    }

    /// 记录一行日志（`record`）。写入失败静默（TS 同样 `catch {}`）。
    ///
    /// 先脱敏各字段再 `JSON.stringify`：Windows 路径在 JSON 里会变成双反斜杠，
    /// 只在序列化后的整行上替换会漏掉路径（TS 同样漏），这里提前处理。
    pub fn record(
        &self,
        level: DiagnosticLevel,
        scope: &str,
        message: &str,
        details: Option<Value>,
    ) {
        let entry = LogEntry {
            at: format_iso8601(now_millis()),
            level,
            scope: self.sanitize(scope),
            message: self.sanitize(message),
            details: details.map(|value| self.sanitize_value(&value)),
        };
        let Ok(json) = serde_json::to_string(&entry) else {
            return;
        };
        // 再对整行跑一遍：兜住拼接后才出现的形式（与 TS 的「整行 sanitize」一致）。
        let line = self.sanitize(&json);
        let Ok(_guard) = self.write_lock.lock() else {
            return;
        };
        let _ = fs::create_dir_all(&self.directory);
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = file.write_all(line.as_bytes());
            let _ = file.write_all(b"\n");
        }
    }

    /// 递归脱敏 JSON 值里的字符串（details 可能嵌套错误对象/路径）。
    pub fn sanitize_value(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.sanitize(text)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| self.sanitize_value(item)).collect())
            }
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), self.sanitize_value(item)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// 记录一条失败（`exception`）：`details.error = {name, message}`。
    pub fn exception(
        &self,
        scope: &str,
        message: &str,
        error: &(dyn std::error::Error + 'static),
        details: Option<Value>,
    ) {
        let mut merged = match details {
            Some(Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        };
        merged.insert("error".to_string(), error_value(error));
        self.record(
            DiagnosticLevel::Error,
            scope,
            message,
            Some(Value::Object(merged)),
        );
    }

    /// 读取当前日志尾部（报告用）。
    fn log_tail(&self, limit: usize) -> String {
        let Ok(text) = fs::read_to_string(&self.log_path) else {
            return "当前没有应用日志。".to_string();
        };
        tail(&text, limit)
    }

    /// Lively 配置目录里最新的 `.txt` 日志尾部（`latestLivelyLog`）。
    fn latest_lively_log(&self) -> String {
        let directory = self.lively_profile.join("logs");
        let Ok(entries) = fs::read_dir(&directory) else {
            return "未找到 Lively 日志。".to_string();
        };
        let mut files = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
            })
            .filter_map(|path| {
                let modified = fs::metadata(&path).and_then(|meta| meta.modified()).ok()?;
                Some((modified, path))
            })
            .collect::<Vec<_>>();
        files.sort_by(|(left, _), (right, _)| right.cmp(left));
        let Some((_, path)) = files.into_iter().next() else {
            return "未找到 Lively 日志。".to_string();
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        match fs::read_to_string(&path) {
            Ok(text) => format!("文件：{name}\n{}", tail(&text, EXTERNAL_LOG_CHARS)),
            Err(error) => format!("读取 Lively 日志失败：{error}"),
        }
    }

    /// ComfyUI 日志尾部（`latestComfyLog`）。
    fn latest_comfy_log(&self) -> String {
        let path = self
            .root
            .join("generation")
            .join("logs")
            .join("comfyui.log");
        match fs::read_to_string(&path) {
            Ok(text) => tail(&text, EXTERNAL_LOG_CHARS),
            Err(_) => "未找到 ComfyUI 日志。".to_string(),
        }
    }

    /// 生成纯文本诊断报告（`createReport`），写入 `diagnostic-latest.txt` 并返回内容。
    pub fn create_report(
        &self,
        snapshot: &Snapshot,
        environment: Value,
    ) -> std::io::Result<String> {
        let profile = snapshot
            .desktop
            .active_mode
            .map(|mode| snapshot.desktop.profiles.get(mode));
        let settings = profile
            .map(|profile| &profile.settings)
            .unwrap_or(&snapshot.settings);
        let selected = settings.wallpaper_id.as_ref().and_then(|id| {
            snapshot
                .assets
                .iter()
                .find(|asset| asset.get("id").and_then(Value::as_str) == Some(id.as_str()))
        });
        let profiles = [
            ("wallpaper", &snapshot.desktop.profiles.wallpaper),
            ("tuling", &snapshot.desktop.profiles.tuling),
        ]
        .into_iter()
        .map(|(mode, profile)| {
            (
                mode.to_string(),
                serde_json::json!({
                    "autoPlay": profile.auto_play,
                    "playlists": profile.playlists.len(),
                    "items": profile.playlists.iter().map(|list| list.items.len()).sum::<usize>(),
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>();
        let current_kind = profile
            .and_then(|profile| profile.current.as_ref())
            .map(|item| match item.kind {
                ItemKind::Asset => "asset",
                ItemKind::Event => "event",
            });
        let state = serde_json::json!({
            "desktop": {
                "activeMode": snapshot.desktop.active_mode.map(|mode| mode.as_str()),
                "currentKind": current_kind,
                "profiles": profiles,
            },
            "wallpaper": {
                "selected": selected.is_some(),
                "kind": selected.and_then(|asset| asset.get("kind").and_then(Value::as_str)),
                "paused": settings.paused,
                "volume": settings.volume,
                "rotationCount": settings.rotation_ids.len(),
            },
            "library": {
                "assets": snapshot.assets.len(),
                "drafts": snapshot.drafts.len(),
                "published": snapshot.published.len(),
            },
        });
        let report = self.sanitize(
            &[
                "TooDesktop 诊断报告".to_string(),
                format!("生成时间：{}", format_iso8601(now_millis())),
                format!("应用版本：{}", self.version),
                String::new(),
                "【运行环境】".to_string(),
                serde_json::to_string_pretty(&environment).unwrap_or_default(),
                String::new(),
                "【当前状态】".to_string(),
                serde_json::to_string_pretty(&state).unwrap_or_default(),
                String::new(),
                "【TooDesktop 最近日志】".to_string(),
                self.log_tail(REPORT_LOG_CHARS),
                String::new(),
                "【Lively 最新日志】".to_string(),
                self.latest_lively_log(),
                String::new(),
                "【ComfyUI 最新日志】".to_string(),
                self.latest_comfy_log(),
            ]
            .join("\n"),
        );
        if let Some(parent) = self.report_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&self.report_path, &report)?;
        self.record(
            DiagnosticLevel::Info,
            "diagnostics",
            "诊断报告已生成",
            Some(serde_json::json!({
                "report": self.report_path.display().to_string(),
                "characters": report.chars().count(),
            })),
        );
        Ok(report)
    }
}

/// 诊断报告里的运行环境（TS 由主进程采集；Rust 只写能拿到的部分）。
pub fn collect_environment(root: &Path) -> Value {
    serde_json::json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "appVersion": env!("CARGO_PKG_VERSION"),
        "data": root.display().to_string(),
        "exe": std::env::current_exe().map(|path| path.display().to_string()).unwrap_or_default(),
    })
}

/// 错误值（`errorValue`）：`{name, message}`（Rust 无 `stack`）。
pub fn error_value(error: &(dyn std::error::Error + 'static)) -> Value {
    let name = std::any::type_name_of_val(error)
        .rsplit("::")
        .next()
        .unwrap_or("Error");
    serde_json::to_value(ErrorValue {
        name,
        message: error.to_string(),
    })
    .unwrap_or_else(|_| serde_json::json!({"name": "Error", "message": error.to_string()}))
}

/// `tail`：超过上限时加前缀只保留末尾（`diagnostics.ts:14-17`）。
pub fn tail(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    let skip = count - limit;
    let start = text
        .char_indices()
        .nth(skip)
        .map(|(index, _)| index)
        .unwrap_or(0);
    format!("[仅保留最后 {limit} 个字符]\n{}", &text[start..])
}

/// 当前 Unix 毫秒。
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// `Date#toISOString` 等价：`YYYY-MM-DDTHH:mm:ss.sssZ`。
pub fn format_iso8601(millis: i64) -> String {
    let seconds = millis.div_euclid(1000);
    let millis_part = millis.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3600;
    let minute = seconds_of_day % 3600 / 60;
    let second = seconds_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis_part:03}Z")
}

/// 1970-01-01 起的天数 → (年, 月, 日)；Howard Hinnant 的 civil_from_days。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = (if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    }) as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

// DESERIALIZE 为 derive 使用（serde 的 Deserialize 在此模块无其它用途时保留给报告/测试）。

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "p7-diagnostics-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn log_for(dir: &Path, rotate: bool) -> DiagnosticLog {
        DiagnosticLog::new(
            dir,
            "0.1.0-test",
            dir.join("lively-profile"),
            vec![dir.join("resources")],
            DiagnosticOptions { rotate },
        )
    }

    fn read_log(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn iso8601_matches_javascript_to_iso_string() {
        assert_eq!(format_iso8601(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_iso8601(1_700_000_000_123),
            "2023-11-14T22:13:20.123Z"
        );
        assert_eq!(
            format_iso8601(1_709_164_800_000),
            "2024-02-29T00:00:00.000Z"
        );
        assert_eq!(format_iso8601(-1), "1969-12-31T23:59:59.999Z");
    }

    #[test]
    fn records_ts_field_order_and_levels() {
        let dir = temp_dir("record");
        let log = log_for(&dir, true);
        log.record(
            DiagnosticLevel::Info,
            "application",
            "应用已打开",
            Some(serde_json::json!({"count": 1})),
        );
        log.record(DiagnosticLevel::Warn, "api", "拒绝请求", None);
        log.record(DiagnosticLevel::Error, "sidecar", "启动失败", None);
        let text = read_log(log.log_path());
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("{\"at\":\""));
        let first = &lines[0];
        let at = first.find("\"at\"").unwrap();
        let level = first.find("\"level\"").unwrap();
        let scope = first.find("\"scope\"").unwrap();
        let message = first.find("\"message\"").unwrap();
        let details = first.find("\"details\"").unwrap();
        assert!(at < level && level < scope && scope < message && message < details);
        assert!(lines[0].contains("\"level\":\"info\""));
        assert!(lines[1].contains("\"level\":\"warn\""));
        assert!(lines[2].contains("\"level\":\"error\""));
        assert!(!lines[1].contains("\"details\""));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn sanitizes_paths_tokens_and_64_hex_values() {
        let dir = temp_dir("sanitize");
        let log = log_for(&dir, true);
        let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let standalone = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
        let user = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users\\x".to_string());
        let message = format!(
            "打开 {} 失败；Authorization: Bearer {token}；{{\"token\":\"{token}\"}}；\
             token={token}；独立值 {standalone}；用户目录 {user}；资源 {}",
            dir.display(),
            dir.join("resources").display()
        );
        log.record(DiagnosticLevel::Info, "test", &message, None);
        log.record(
            DiagnosticLevel::Info,
            "test",
            &format!("带 Bearer {token} 的请求被拒绝"),
            None,
        );
        let text = read_log(log.log_path());
        assert!(text.contains("%DATA%"), "{text}");
        assert!(!text.contains(&dir.display().to_string()), "{text}");
        assert!(text.contains("%APP_PATH_1%"), "{text}");
        assert!(text.contains("%USERPROFILE%"), "{text}");
        assert!(!text.contains(token), "{text}");
        assert!(!text.contains(standalone), "{text}");
        // `authorization: Bearer` 也会被 token 值规则命中（与 TS 顺序一致，双重脱敏）。
        assert!(text.contains("Authorization: [已脱敏]"), "{text}");
        assert!(text.contains("Bearer [已脱敏] 的请求"), "{text}");
        assert!(text.contains("[已脱敏的64位值]"), "{text}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rotation_keeps_one_generation_at_two_megabytes() {
        let dir = temp_dir("rotate");
        let log = log_for(&dir, true);
        fs::create_dir_all(log.directory()).unwrap();
        let original = "直线\n".repeat((MAX_LOG_BYTES as usize / 3) + 10);
        assert!(original.len() as u64 > MAX_LOG_BYTES);
        fs::write(log.log_path(), &original).unwrap();
        assert!(log.rotate());
        let previous = log.directory().join(PREVIOUS_LOG_FILE);
        assert_eq!(read_log(&previous), original);
        assert!(!log.log_path().exists());
        log.record(DiagnosticLevel::Info, "test", "新的一代", None);
        assert!(read_log(log.log_path()).contains("新的一代"));
        // 未达到阈值不轮转。
        assert!(!log.rotate());
        assert!(previous.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rotate_false_appends_to_existing_large_log() {
        let dir = temp_dir("no-rotate");
        let log = log_for(&dir, false);
        fs::create_dir_all(log.directory()).unwrap();
        let original = "x".repeat(MAX_LOG_BYTES as usize + 1);
        fs::write(log.log_path(), original).unwrap();
        fs::create_dir_all(log.directory()).unwrap();
        log.record(DiagnosticLevel::Info, "test", "桌面宿主只追加", None);
        let text = read_log(log.log_path());
        assert!(text.ends_with("桌面宿主只追加\"}\n"));
        assert!(!log.directory().join(PREVIOUS_LOG_FILE).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn exception_includes_named_error_object() {
        let dir = temp_dir("exception");
        let log = log_for(&dir, true);
        let error = std::io::Error::new(std::io::ErrorKind::NotFound, "组件不存在");
        log.exception(
            "sidecar",
            "启动失败",
            &error,
            Some(serde_json::json!({"stage": "spawn"})),
        );
        let text = read_log(log.log_path());
        assert!(text.contains("\"stage\":\"spawn\""));
        assert!(text.contains("\"error\":{"));
        assert!(text.contains("\"name\":\"Error\""));
        assert!(text.contains("组件不存在"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn report_has_sections_and_sanitizes_paths() {
        let dir = temp_dir("report");
        let store = super::super::store::Store::open_with(
            &dir,
            super::super::store::StoreOptions::primary(),
        )
        .unwrap();
        let snapshot = store.snapshot().unwrap();
        let mut log = log_for(&dir, true);
        log.version = "9.9.9".to_string();
        log.record(
            DiagnosticLevel::Info,
            "application",
            "测试日志",
            Some(serde_json::json!({"path": dir.display().to_string()})),
        );
        let report = log
            .create_report(&snapshot, collect_environment(&dir))
            .unwrap();
        for section in [
            "TooDesktop 诊断报告",
            "【运行环境】",
            "【当前状态】",
            "【TooDesktop 最近日志】",
            "【Lively 最新日志】",
            "【ComfyUI 最新日志】",
            "应用版本：9.9.9",
        ] {
            assert!(report.contains(section), "缺少 {section}");
        }
        assert!(report.contains("未找到 Lively 日志。"));
        assert!(report.contains("未找到 ComfyUI 日志。"));
        assert!(!report.contains(&dir.display().to_string()));
        assert!(log.report_path().exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn tail_keeps_last_characters_with_prefix() {
        assert_eq!(tail("abcdef", 10), "abcdef");
        assert_eq!(tail("abcdef", 3), "[仅保留最后 3 个字符]\ndef");
        let unicode = tail("甲乙丙丁", 2);
        assert!(unicode.ends_with("丙丁"));
    }

    #[test]
    fn rotates_before_writing_when_constructed_with_rotate() {
        let dir = temp_dir("rotate-construct");
        let log = log_for(&dir, true);
        fs::create_dir_all(log.directory()).unwrap();
        fs::write(log.log_path(), "x".repeat(MAX_LOG_BYTES as usize)).unwrap();
        // 重新构造（rotate = true）会轮转。
        let again = log_for(&dir, true);
        assert!(again.directory().join(PREVIOUS_LOG_FILE).exists());
        assert!(!again.log_path().exists());
        let _ = fs::remove_dir_all(dir);
    }
}
