//! 助手执行服务（P8）：把「聊天屏 → Pi 侧车 → 工具调用 → 桌面运行器」串起来。
//!
//! P7 的 [`super::sidecar`] 只提供传输层（命名管道/libuv 帧/ready 握手/请求/事件）。
//! 本模块补上**任务编排层**，对应上游 `packages/agent/service.ts` 里与聊天页相关的那部分：
//!
//! - **一轮对话**：`run` 请求（`assistant.submit` 等价物）在后台线程发出（`host.start` +
//!   `host.request('run')`），UI 每帧 [`AgentService::pump`] 取宿主事件与最终回复；
//! - **流式回复**：宿主的 `text` 事件累积到 [`AgentState::partial`]，`run` 回复里的 history
//!   在结束时替换为正式消息；
//! - **模型 RPC**：宿主发来 `model` 请求时由 [`ModelBridge`] 处理。生产实现
//!   [`crate::logic::model_bridge::ConfiguredModel`] 使用从原版导入（Store 中 DPAPI
//!   密文）的 profile/key 发 HTTPS 请求，并用 `delta` 边收边回传；没有配置时
//!   [`UnconfiguredModel`] 保持上游「还没有放好对话模型…」降级文案。`run` 请求会带上
//!   上游 `ModelChoice`（`run.model`），密钥不离开 Rust 进程。**请求在后台单 worker
//!   串行执行**（[`crate::model_worker`]）：UI 线程只投递并每帧 `pump` 收取增量/完成/
//!   取消，流式期间界面照常重绘，取消在 250 ms 读轮询内生效（见 [`AgentService::pump`]）；
//! - **工具分发**：`tool` 请求按 `tools()` 白名单 + 「TA 能做多少事」闸门
//!   （[`CharacterPermission`]）决策；`desktop_status` / `assets_search` /
//!   `wallpaper_apply` / `generation_status` 走 [`DesktopPort`]（生产实现
//!   [`StoreDesktop`]），Pi 自带工具（read/write/edit/grep/find/ls/powershell/bash）
//!   经 `native-tool` RPC 回到宿主自己的原生实现，其余工具按上游缺失端口的中文文案拒绝；
//! - **确认门**（`每次先问我`）：会改动电脑的工具（[`ACTING_TOOLS`]）先挂起，UI 显示
//!   `可以让我{label}吗？` 卡片（好的/不要），用户回答后才执行并回传结果；拒绝是正常
//!   工具结果（上游 `service.ts:400-405`），不重试；
//! - **超时/取消/崩溃重启**：取消只发 `cancel` 并停止等待；宿主意外退出时本次任务按
//!   「中断」失败，下一次发送自动重启宿主，最多 [`MAX_RESTARTS`] 次（**不重放**已发出的
//!   工具操作，避免重复副作用）。
//!
//! 降级（要求不阻塞主界面、不 spawn 时零副作用）：
//! - 组件缺失（`.runtime/node` 或 `out/main/agent-host.js`）：状态 `助手组件未就绪`；
//! - 没有在线模型桥：发送时**不 spawn**，直接把用户消息与上游「还不能聊天」文案放进聊天；
//! - 构造 [`AgentService`] 不创建目录、不启动进程；只有真正发送且模型可用时才启动侧车。
//!
//! 工具清单/文案依据（只读上游 TS，未改一行）：
//! - `packages/core/tuling-chat.ts:43-44,157-183`：`actingTools`、`tools()`、`confirmTool`；
//! - `packages/agent/tools.ts`：工具 label/description；
//! - `packages/agent/service.ts:387-427`：工具白名单、确认卡片、工具结果形状；
//! - `packages/contracts/tuling.ts:74-79`：三档权限的中文名称与提示。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::characters::{CharacterLibrary, CharacterPrefs};
use super::diagnostics::DiagnosticLevel;
use super::sidecar::{
    HostMessage, ReadyInfo, RequestType, SidecarClient, SidecarError, SidecarErrorKind,
    SidecarObserver, SidecarOptions, SidecarStatus,
};
use super::store::StoreError;
use crate::model_worker::{ModelEvent, ModelWorker, MODEL_WORKER_SHUTDOWN};

/// 三档权限类型（定义在 `logic::characters`，此处重导出给聊天屏/主窗口）。
pub use super::characters::CharacterPermission;

pub mod desktop;

pub use desktop::StoreDesktop;

// ---------------------------------------------------------------------------
// 常量与上游文案
// ---------------------------------------------------------------------------

/// 降级状态（组件缺失时聊天屏顶部/错误行使用；不是上游原文，上游是
/// `助手运行组件缺失，请使用完整版本或运行 agent:prepare` 的长句，屏上放短状态）。
pub const MSG_NOT_READY: &str = "助手组件未就绪";
/// 组件可用时的状态（`service.ts:56` 逐字：`本地助手组件已就绪`）。
pub const MSG_READY: &str = "本地助手组件已就绪";
/// 没有可用模型时的聊天文案。
///
/// 上游本地模式缺模型时是 `还没有放好对话模型：点“下载模型”，一键下载装好就能聊天；
/// 也可以改用自定义在线。`（`tuling-chat.ts:970`）；截图基线里的配置横条是
/// `尚未配置对话模型。`（`chat.rs::T_SETUP`）。这里取前者作为发送失败的正文，屏上错误行
/// 同时保留后者（见 `chat_live`）。
pub const MSG_NO_MODEL: &str =
    "还没有放好对话模型：点“下载模型”，一键下载装好就能聊天；也可以改用自定义在线。";
/// 只聊天模式下收到工具调用（`service.ts:390` 逐字）。
pub const MSG_TOOL_DISABLED: &str = "本次会话未启用此工具";
/// 用户拒绝确认时的工具结果（`service.ts:402` 逐字）。
pub const MSG_DENIED: &str = "用户没有同意这个操作，已经取消。不要再试，直接告诉用户你没有做。";
/// 没有桌面端口时的工具失败文案。
pub const MSG_NO_DESKTOP: &str = "桌面组件不可用，请使用完整版本";
/// 宿主并发任务时的拒绝文案（`host.ts:151` 逐字）。
pub const MSG_BUSY: &str = "助手正在处理另一个任务";
/// 用户取消后的阶段文案（`service.ts:498` 的 stage 文案）。
pub const MSG_CANCELLING: &str = "正在停止，等待当前操作清理";
/// 取消完成。
pub const MSG_CANCELLED: &str = "已取消本次回答";
/// 模型请求被取消（`model-router.ts:96` 逐字：`模型请求已取消`）。
pub const MSG_MODEL_CANCELLED: &str = "模型请求已取消";
/// 宿主崩溃/中断（`sidecar.rs::SidecarError::interrupted` 逐字）。
pub const MSG_INTERRUPTED: &str = "助手进程中断，请核对已执行操作后继续";
/// 多次崩溃后的兜底。
pub const MSG_RESTART_EXHAUSTED: &str = "助手进程多次意外退出，请复制诊断";
/// 进程意外退出（`sidecar.rs::SidecarError::exited` 逐字）。
pub const MSG_EXITED: &str = "助手进程意外退出，请复制诊断";
/// 单轮事件批量上限（一次 pump 最多处理多少条宿主事件）。
pub const MAX_EVENT_BATCH: usize = 64;
/// 单帧模型 worker 事件上限（delta/完成/取消；流式高峰时封顶，避免饿死绘制）。
pub const MAX_MODEL_EVENT_BATCH: usize = 512;
/// 崩溃自动重启上限（有限次；第 4 次失败后不再自动重启）。
pub const MAX_RESTARTS: u32 = 3;
/// 聊天页单条消息上限（`tulingCommand.send` 的 2000 字）。
pub const MAX_CHAT_CHARS: usize = 2_000;
/// 宿主 `run.text` 上限（`host.ts:48` 的 12000）。
pub const MAX_RUN_CHARS: usize = 12_000;
/// Pi 原生工具请求超时（与 sidecar 默认单请求超时一致）。
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(600);
/// 助手数据目录名（`apps/desktop/main/index.ts:506`：`join(dataDir,'tuling','agent')`）。
pub const AGENT_DIR: &str = "agent";
/// 会话工作目录名（`service.ts:428`：`join(root,'workspaces',id)`）。
pub const WORKSPACES_DIR: &str = "workspaces";
/// 会话成果文件目录名（`files.ts` 的 `<agent>/files/<sessionId>`）。
pub const FILES_DIR: &str = "files";

// ---------------------------------------------------------------------------
// 「TA 能做多少事」：三档权限（`tulingPermissions`，`contracts/tuling.ts:74-79`）
// ---------------------------------------------------------------------------

/// 三档权限的中文名称/提示（逐字来自 `contracts/tuling.ts:75-79`）。
pub const PERMISSION_TEXT: [(CharacterPermission, &str, &str); 3] = [
    (CharacterPermission::Chat, "只聊天", "只陪你聊天，不碰电脑"),
    (
        CharacterPermission::Confirm,
        "每次先问我",
        "换壁纸、开游戏、整理文件前先问你",
    ),
    (
        CharacterPermission::Full,
        "放手做",
        "按你的话直接去做，不再询问",
    ),
];

/// 权限中文名。
pub fn permission_name(permission: CharacterPermission) -> &'static str {
    PERMISSION_TEXT
        .iter()
        .find(|(id, _, _)| *id == permission)
        .map(|(_, name, _)| *name)
        .unwrap_or("只聊天")
}

/// 权限提示。
pub fn permission_hint(permission: CharacterPermission) -> &'static str {
    PERMISSION_TEXT
        .iter()
        .find(|(id, _, _)| *id == permission)
        .map(|(_, _, hint)| *hint)
        .unwrap_or("只陪你聊天，不碰电脑")
}

/// 会改动电脑、`每次先问我` 需要确认的工具（`tuling-chat.ts:44` 逐字）。
pub const ACTING_TOOLS: [&str; 6] = [
    "game_launch",
    "wallpaper_apply",
    "write",
    "edit",
    "powershell",
    "bash",
];

/// 只聊天时允许的工具（只有肢体动作；`tuling-chat.ts:160`）。
pub const CHAT_TOOLS: [&str; 1] = ["play_action"];

/// 有电脑权限时允许的工具（`tuling-chat.ts:163` 逐字顺序；`play_action` 单独按动作列表添加）。
pub const DESKTOP_TOOLS: [&str; 14] = [
    "games_list",
    "game_launch",
    "desktop_status",
    "assets_search",
    "wallpaper_apply",
    "generation_status",
    "read",
    "grep",
    "find",
    "ls",
    "write",
    "edit",
    "powershell",
    "bash",
];

/// 本轮发给宿主的工具清单（与 `tuling-chat.ts:157-164` 同规则）。
///
/// `has_actions = false` 时没有可播放的动作 → 只聊天模式工具清单为空；
/// 本地模型模式在本工程里等同于「没有在线模型」，由调用方选择只聊天。
pub fn tools_for(permission: CharacterPermission, has_actions: bool) -> Vec<&'static str> {
    let actions: Vec<&'static str> = if has_actions {
        vec!["play_action"]
    } else {
        Vec::new()
    };
    match permission {
        CharacterPermission::Chat => actions,
        CharacterPermission::Confirm | CharacterPermission::Full => {
            let mut out = actions;
            out.extend(DESKTOP_TOOLS);
            out
        }
    }
}

/// 工具是否属于「会改动电脑」。
pub fn is_acting_tool(tool: &str) -> bool {
    ACTING_TOOLS.contains(&tool)
}

/// 权限决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecision {
    /// 直接执行。
    Allowed,
    /// 先问用户（`每次先问我` + 会改动电脑的工具）。
    Ask,
    /// 本档权限不启用该工具。
    Disabled,
}

/// 按三档权限决策一个工具调用（`tuling-chat.ts:159-170` 的规则）。
///
/// 注意：本函数只看权限档位；工具是否在本轮 `tools` 白名单里由调用方另判
/// （宿主 `run.tools` 是更前置的门）。
pub fn decide_permission(permission: CharacterPermission, tool: &str) -> PermissionDecision {
    match permission {
        CharacterPermission::Chat => {
            if CHAT_TOOLS.contains(&tool) {
                PermissionDecision::Allowed
            } else {
                PermissionDecision::Disabled
            }
        }
        CharacterPermission::Confirm => {
            if is_acting_tool(tool) {
                PermissionDecision::Ask
            } else {
                PermissionDecision::Allowed
            }
        }
        CharacterPermission::Full => PermissionDecision::Allowed,
    }
}

// ---------------------------------------------------------------------------
// 工具清单：label / 输入摘要 / 进度文案（`packages/agent/tools.ts`）
// ---------------------------------------------------------------------------

/// 工具 label（`toolDefinitions[*].label`；未列出返回工具名）。
pub fn tool_label(tool: &str) -> &'static str {
    match tool {
        "games_list" => "查看游戏名单",
        "play_action" => "做动作",
        "game_launch" => "启动游戏",
        "browser_open" => "打开网页",
        "browser_read" => "查看网页",
        "browser_action" => "操作网页",
        "read" => "读取文件",
        "write" => "写入文件",
        "edit" => "编辑文件",
        "bash" => "运行 Bash",
        "powershell" => "运行 PowerShell",
        "grep" => "搜索文件内容",
        "find" => "查找文件",
        "ls" => "列出目录",
        "extension" => "扩展工具",
        "workspace_list" => "浏览工作区",
        "workspace_search" => "搜索工作区",
        "workspace_read" => "读取工作区文件",
        "workspace_write" => "新建工作区文件",
        "workspace_edit" => "编辑工作区文件",
        "desktop_status" => "查看桌面状态",
        "assets_search" => "查找本地素材",
        "wallpaper_apply" => "更换桌面壁纸",
        "generation_status" => "查看生成任务",
        "files_list" => "工作文件",
        "file_read" => "读取资料",
        "file_write" => "保存成果",
        "ask_user" => "需要你的回答",
        "task_plan" => "任务步骤",
        _ => "操作电脑",
    }
}

/// 工具输入摘要（`service.ts:416-427` 的聊天页子集；用于确认卡片第二行）。
pub fn tool_summary(tool: &str, args: &Value) -> String {
    let field = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    };
    match tool {
        "wallpaper_apply" => {
            let scope = field("scope").unwrap_or_else(|| "display".into());
            let fit = field("fit").unwrap_or_else(|| "cover".into());
            let target = match scope.as_str() {
                "span" => "跨屏延展".to_string(),
                "duplicate" => "全部屏幕".to_string(),
                _ => field("displayId").unwrap_or_else(|| "当前屏幕".into()),
            };
            format!("{target} · {fit}")
        }
        "game_launch" => field("id").unwrap_or_else(|| tool_label(tool).into()),
        "powershell" | "bash" => field("command").unwrap_or_else(|| tool_label(tool).into()),
        "read" | "write" | "edit" => field("path").unwrap_or_else(|| tool_label(tool).into()),
        "file_write" | "file_read" => field("name")
            .or_else(|| field("fileId"))
            .unwrap_or_else(|| tool_label(tool).into()),
        "assets_search" => {
            let query = field("query").unwrap_or_default();
            if query.is_empty() {
                "最近的图片与视频".to_string()
            } else {
                query
            }
        }
        "desktop_status" | "generation_status" => "显示器与壁纸设置".to_string(),
        "play_action" => field("action").unwrap_or_else(|| tool_label(tool).into()),
        _ => field("query")
            .or_else(|| field("path"))
            .or_else(|| field("command"))
            .unwrap_or_else(|| tool_label(tool).to_string()),
    }
}

/// 工具开始执行时聊天屏显示的进度（「正在打开…」一类）。
pub fn tool_pending_text(tool: &str, args: &Value) -> String {
    let summary = tool_summary(tool, args);
    match tool {
        "game_launch" => "正在打开游戏…".to_string(),
        "wallpaper_apply" => "正在更换桌面壁纸…".to_string(),
        "file_write" => format!("正在保存{summary}…"),
        "read" => format!("正在读取{summary}…"),
        "write" => format!("正在写入{summary}…"),
        "edit" => format!("正在修改{summary}…"),
        "powershell" => "正在运行 PowerShell 命令…".to_string(),
        "bash" => "正在运行 Bash 命令…".to_string(),
        "desktop_status" => "正在查看桌面…".to_string(),
        "assets_search" => "正在查找本地素材…".to_string(),
        "generation_status" => "正在查看生成任务…".to_string(),
        "play_action" => "正在做一个动作…".to_string(),
        _ => format!("正在{}…", tool_label(tool)),
    }
}

/// 工具完成后聊天屏显示的结果（「已放到桌面」一类）。
pub fn tool_done_text(tool: &str) -> &'static str {
    match tool {
        "wallpaper_apply" => "已放到桌面",
        "game_launch" => "已打开游戏",
        "file_write" => "已保存文件",
        "read" => "已读取文件",
        "write" => "已写入文件",
        "edit" => "已修改文件",
        "powershell" | "bash" => "命令已结束",
        "desktop_status" => "已查看桌面",
        "assets_search" => "已找到素材",
        "generation_status" => "已查看生成任务",
        "play_action" => "动作已完成",
        _ => "已完成",
    }
}

/// 确认卡片标题（`tuling-permission.tsx:65` 逐字：`可以让我{confirm.label}吗？`）。
pub fn confirm_question(label: &str) -> String {
    format!("可以让我{label}吗？")
}

// ---------------------------------------------------------------------------
// 模型桥
// ---------------------------------------------------------------------------

/// 模型桥：把宿主的 `model` RPC 变成一次模型调用，用 `delta` 回调流式增量。
///
/// 返回的 JSON 必须符合 `contracts/assistant.ts:78` 的 `AIChatResult`
/// （`{text,calls,inputTokens,outputTokens,stopReason?}`），由宿主再 zod 校验一次。
///
/// 生产路径在后台 worker 线程调用 [`Self::chat_abortable`]；`chat` 保留给同步
/// 测试/降级实现。默认 `chat_abortable` 忽略取消、直接调 `chat`。
pub trait ModelBridge: Send + Sync {
    /// 当前是否配置了可用模型。`false` 时聊天发送直接降级，不 spawn 侧车。
    fn available(&self) -> bool;

    /// 执行一次模型请求。`delta` 可多次调用（宿主逐段显示）。
    fn chat(&self, request: &Value, delta: &mut dyn FnMut(&str)) -> Result<Value, String>;

    /// 可中断版本：`abort` 返回 `true` 时应尽快停止当前请求（后台 worker 用）。
    ///
    /// 默认实现忽略 `abort` 并调用 [`Self::chat`]，现有假桥/无网络实现无需改动。
    fn chat_abortable(
        &self,
        request: &Value,
        abort: &dyn Fn() -> bool,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Value, String> {
        let _ = abort;
        self.chat(request, delta)
    }

    /// 宿主 `run` 请求里的 `model` 字段（上游 `modelChoiceSchema` 精确形状）。
    ///
    /// 有真实在线配置时由模型桥返回；默认 `None` 保持上游 `managedModel` 语义。
    fn model_choice(&self) -> Option<Value> {
        None
    }

    /// 用户文案（没有配置模型时显示）。
    fn unavailable_message(&self) -> &'static str {
        MSG_NO_MODEL
    }
}

/// 默认模型桥：没有在线模型/ApiKey（未导入时聊天降级；生产装配见
/// [`crate::logic::model_bridge::ConfiguredModel`]）。
#[derive(Debug, Default, Clone, Copy)]
pub struct UnconfiguredModel;

impl ModelBridge for UnconfiguredModel {
    fn available(&self) -> bool {
        false
    }

    fn chat(&self, _request: &Value, _delta: &mut dyn FnMut(&str)) -> Result<Value, String> {
        Err(MSG_NO_MODEL.to_string())
    }
}

// ---------------------------------------------------------------------------
// 桌面端口
// ---------------------------------------------------------------------------

/// 工具执行结果（回传宿主的 `details` 与聊天屏文案）。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutcome {
    /// 工具结果正文（Pi 的 text content）。
    pub text: String,
    /// 结构化结果（`details.payload`）。
    pub details: Value,
}

impl ToolOutcome {
    /// 构造。
    pub fn new(text: impl Into<String>, details: Value) -> Self {
        Self {
            text: text.into(),
            details,
        }
    }
}

/// 桌面能力端口：真实实现见 [`StoreDesktop`]（Store + `logic::playback`）。
///
/// 单独抽出来是为了默认单测不打开数据库、不 spawn 原生运行器；测试用假端口。
pub trait DesktopPort: Send {
    /// `desktop_status`：显示器与壁纸设置（`service.ts:465`）。
    fn status(&mut self) -> Result<ToolOutcome, String>;
    /// `assets_search`：按名称查本地图片/视频。
    fn assets_search(&mut self, query: &str) -> Result<ToolOutcome, String>;
    /// `wallpaper_apply`：应用素材到屏幕（`service.ts:475-485`）。
    fn wallpaper_apply(
        &mut self,
        asset_id: &str,
        display_id: &str,
        scope: &str,
        fit: &str,
    ) -> Result<ToolOutcome, String>;
    /// `generation_status`：最近的视频生成任务。
    fn generation_status(&mut self) -> Result<ToolOutcome, String>;
}

/// 无桌面端口（默认测试/降级）：所有桌面工具按上游「组件不可用」失败。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoDesktop;

impl DesktopPort for NoDesktop {
    fn status(&mut self) -> Result<ToolOutcome, String> {
        Err(MSG_NO_DESKTOP.to_string())
    }

    fn assets_search(&mut self, _query: &str) -> Result<ToolOutcome, String> {
        Err(MSG_NO_DESKTOP.to_string())
    }

    fn wallpaper_apply(
        &mut self,
        _asset_id: &str,
        _display_id: &str,
        _scope: &str,
        _fit: &str,
    ) -> Result<ToolOutcome, String> {
        Err(MSG_NO_DESKTOP.to_string())
    }

    fn generation_status(&mut self) -> Result<ToolOutcome, String> {
        Err(MSG_NO_DESKTOP.to_string())
    }
}

// ---------------------------------------------------------------------------
// 宿主端口（生产实现 = SidecarClient）
// ---------------------------------------------------------------------------

/// 侧车宿主端口。抽出来让默认单测用脚本化假宿主，不 spawn Node。
pub trait AgentHost: Send + Sync {
    /// 不启动进程的状态。
    fn status(&self) -> SidecarStatus;
    /// 启动并等待 ready（幂等）。
    fn start(&self) -> Result<ReadyInfo, SidecarError>;
    /// 发起一次宿主请求。
    fn request(
        &self,
        request_type: RequestType,
        session_id: &str,
        task_id: Option<&str>,
        data: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<Value, SidecarError>;
    /// 取消任务（只发不等回复）。
    fn cancel(&self, session_id: &str, task_id: &str) -> Result<bool, SidecarError>;
    /// 应答宿主 RPC。
    fn reply(&self, id: &str, data: Option<Value>, error: Option<&str>)
        -> Result<(), SidecarError>;
    /// 模型增量。
    fn send_delta(&self, id: &str, text: &str) -> Result<(), SidecarError>;
    /// 取走宿主事件。
    fn take_events(&self, limit: usize) -> Vec<HostMessage>;
    /// 关闭宿主。
    fn close(&self);
}

impl AgentHost for SidecarClient {
    fn status(&self) -> SidecarStatus {
        SidecarClient::status(self)
    }

    fn start(&self) -> Result<ReadyInfo, SidecarError> {
        SidecarClient::start(self)
    }

    fn request(
        &self,
        request_type: RequestType,
        session_id: &str,
        task_id: Option<&str>,
        data: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<Value, SidecarError> {
        SidecarClient::request(self, request_type, session_id, task_id, data, timeout)
    }

    fn cancel(&self, session_id: &str, task_id: &str) -> Result<bool, SidecarError> {
        SidecarClient::cancel(self, session_id, task_id)
    }

    fn reply(
        &self,
        id: &str,
        data: Option<Value>,
        error: Option<&str>,
    ) -> Result<(), SidecarError> {
        SidecarClient::reply(self, id, data, error)
    }

    fn send_delta(&self, id: &str, text: &str) -> Result<(), SidecarError> {
        SidecarClient::send_delta(self, id, text)
    }

    fn take_events(&self, limit: usize) -> Vec<HostMessage> {
        SidecarClient::take_events(self, limit)
    }

    fn close(&self) {
        SidecarClient::close(self)
    }
}

// ---------------------------------------------------------------------------
// 聊天状态（聊天屏读取）
// ---------------------------------------------------------------------------

/// 一条聊天消息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMessage {
    /// 消息 id（宿主 history 的 id 或本地 v4 UUID）。
    pub id: String,
    /// 说话的人。
    pub role: AgentRole,
    /// 内容。
    pub text: String,
}

/// 消息角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRole {
    /// 用户。
    User,
    /// 助手。
    Assistant,
}

/// 助手阶段（聊天屏状态点/占位使用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentPhase {
    /// 空闲。
    Idle,
    /// 正在启动侧车。
    Starting,
    /// 等待模型。
    Thinking,
    /// 正在流式回复。
    Streaming,
    /// 工具执行中。
    Tool,
    /// 等待用户确认。
    Confirming,
    /// 正在取消。
    Cancelling,
    /// 失败。
    Failed,
}

/// 等待用户回答的工具确认（`TulingState.confirm`，`contracts/tuling.ts:125-126`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingConfirm {
    /// 工具名。
    pub tool: String,
    /// 工具显示名（确认卡片：`可以让我{label}吗？`）。
    pub label: String,
    /// 输入摘要。
    pub summary: String,
}

/// 聊天屏需要的最小状态（不含输入框文字，输入态在 `chat_live`）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentState {
    /// 正式消息（最近 80 条）。
    pub messages: Vec<AgentMessage>,
    /// 正在流式到达的回复。
    pub partial: String,
    /// 阶段。
    pub phase: AgentPhase,
    /// 本轮是否在处理中。
    pub busy: bool,
    /// 失败文案。
    pub error: Option<String>,
    /// 平静提示（整理上下文/继续生成/已取消等）。
    pub notice: Option<String>,
    /// 工具进度文案（「正在打开…」/「已放到桌面」）。
    pub tool_status: Option<String>,
    /// 等待确认的工具。
    pub confirm: Option<PendingConfirm>,
    /// 当前权限档。
    pub permission: CharacterPermission,
    /// 是否有可用模型。
    pub model_available: bool,
}

impl AgentState {
    /// 新建空状态（聊天屏测试/主窗口初始化用）。
    pub fn new(permission: CharacterPermission, model_available: bool) -> Self {
        Self {
            messages: Vec::new(),
            partial: String::new(),
            phase: AgentPhase::Idle,
            busy: false,
            error: None,
            notice: None,
            tool_status: None,
            confirm: None,
            permission,
            model_available,
        }
    }

    /// 追加一条消息（同 id 去重；最多保留 80 条，与 `tuling-chat.ts` 一致）。
    pub fn push_message(&mut self, message: AgentMessage) {
        if message.text.trim().is_empty() {
            return;
        }
        if self.messages.iter().any(|item| item.id == message.id) {
            return;
        }
        self.messages.push(message);
        let overflow = self.messages.len().saturating_sub(80);
        if overflow > 0 {
            self.messages.drain(..overflow);
        }
    }
}

/// 服务状态（`assistant.status` 的聊天页视图）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatus {
    /// node + 宿主 JS 都在。
    pub available: bool,
    /// 宿主进程在运行。
    pub running: bool,
    /// 状态短句：`助手组件未就绪` / `本地助手组件已就绪`。
    pub detail: String,
    /// 是否有可用模型。
    pub model_available: bool,
    /// 当前权限档。
    pub permission: CharacterPermission,
    /// node 路径。
    pub node_path: String,
    /// 宿主 JS 路径。
    pub host_path: String,
    /// 助手数据根。
    pub root: String,
    /// 进程 id。
    pub pid: Option<u32>,
    /// ready 的 Node 版本。
    pub node: Option<String>,
    /// ready 的 Pi 版本。
    pub pi: Option<String>,
    /// 等回复的请求数。
    pub pending: usize,
    /// 事件队列长度。
    pub events: usize,
    /// 最近失败。
    pub last_error: Option<String>,
    /// 会话 id。
    pub session_id: Option<String>,
}

// ---------------------------------------------------------------------------
// 会话成果文件（`files.ts` 的聊天页子集）
// ---------------------------------------------------------------------------

/// 会话成果文件（`AssistantFile` 的聊天页子集）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFile {
    /// 文件 id（uuid）。
    pub id: String,
    /// 显示名。
    pub name: String,
    /// 种类（聊天页只有成果）。
    pub kind: String,
    /// 字节数。
    pub bytes: u64,
    /// 创建时间（毫秒）。
    pub created_at: i64,
    /// 版本号（同名成果从 1 开始）。
    pub revision: u32,
    /// 上一版 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_id: Option<String>,
}

/// 会话成果文件仓库：`<agent_root>/files/<sessionId>/`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFiles {
    root: PathBuf,
}

impl AgentFiles {
    /// 打开/创建根（真正建目录发生在第一次写文件）。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn session_dir(&self, session_id: &str) -> PathBuf {
        let safe = session_id
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
            .collect::<String>();
        self.root.join(safe)
    }

    fn index_path(&self, session_id: &str) -> PathBuf {
        self.session_dir(session_id).join("index.json")
    }

    /// 读索引（缺/坏 = 空）。
    pub fn list(&self, session_id: &str) -> Result<Vec<AgentFile>, String> {
        let raw = match fs::read_to_string(self.index_path(session_id)) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("读取成果目录失败：{error}")),
        };
        let parsed: Vec<AgentFile> =
            serde_json::from_str(&raw).map_err(|error| format!("成果索引损坏：{error}"))?;
        // 最新的在前：创建时间倒序 → 版本号倒序（同名成果的 revision 单调递增）
        // → 索引顺序正序（`write` 把新文件插在索引最前，故同毫秒时索引越小越新）。
        // 注意 UUID id 没有时间语义，不能用来决次序。
        let mut indexed: Vec<(usize, AgentFile)> = parsed.into_iter().enumerate().collect();
        indexed.sort_by(|(left_index, left), (right_index, right)| {
            right
                .created_at
                .cmp(&left.created_at)
                .then(right.revision.cmp(&left.revision))
                .then(left_index.cmp(right_index))
        });
        Ok(indexed.into_iter().map(|(_, file)| file).collect())
    }

    fn save_index(&self, session_id: &str, files: &[AgentFile]) -> Result<(), String> {
        let dir = self.session_dir(session_id);
        fs::create_dir_all(&dir).map_err(|error| format!("创建成果目录失败：{error}"))?;
        let text = serde_json::to_string_pretty(files)
            .map_err(|error| format!("序列化成果失败：{error}"))?;
        fs::write(dir.join("index.json"), text).map_err(|error| format!("写成果索引失败：{error}"))
    }

    /// 保存一份成果（`file_write`）。`previous_id` 必须是同名成果。
    pub fn write(
        &self,
        session_id: &str,
        name: &str,
        text: &str,
        previous_id: Option<&str>,
    ) -> Result<AgentFile, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 180 {
            return Err("文件名需为 1–180 个字符".to_string());
        }
        if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
            return Err("文件名不能包含路径分隔符或 Windows 保留字符".to_string());
        }
        if text.is_empty() || text.chars().count() > 100_000 {
            return Err("文件内容需为 1–100000 个字符".to_string());
        }
        let mut files = self.list(session_id)?;
        let previous = match previous_id {
            Some(id) => {
                let found = files
                    .iter()
                    .find(|file| file.id == id)
                    .cloned()
                    .ok_or_else(|| "上一版成果不存在".to_string())?;
                if found.name != name {
                    return Err("只能为同名成果创建新版本，不能改写输入资料".to_string());
                }
                Some(found)
            }
            None => None,
        };
        let id = Uuid::new_v4().to_string();
        let dir = self.session_dir(session_id);
        fs::create_dir_all(&dir).map_err(|error| format!("创建成果目录失败：{error}"))?;
        fs::write(dir.join(&id), text).map_err(|error| format!("写成果文件失败：{error}"))?;
        let revision = previous.as_ref().map(|file| file.revision + 1).unwrap_or(1);
        let file = AgentFile {
            id: id.clone(),
            name: name.to_string(),
            kind: "output".to_string(),
            bytes: text.len() as u64,
            created_at: super::memory::now_ms(),
            revision,
            previous_id: previous.as_ref().map(|file| file.id.clone()),
        };
        files.insert(0, file.clone());
        self.save_index(session_id, &files)?;
        Ok(file)
    }

    /// 读取一份成果（`file_read`）。
    pub fn read(&self, session_id: &str, file_id: &str) -> Result<(AgentFile, String), String> {
        let file = self
            .list(session_id)?
            .into_iter()
            .find(|file| file.id == file_id)
            .ok_or_else(|| "成果文件不存在".to_string())?;
        let path = self.session_dir(session_id).join(file_id);
        let text = fs::read_to_string(&path).map_err(|error| format!("读取成果失败：{error}"))?;
        Ok((file, text))
    }
}

// ---------------------------------------------------------------------------
// AgentService
// ---------------------------------------------------------------------------

/// 等待确认的工具调用（收到宿主 `tool` 请求后挂起）。
struct PendingTool {
    request_id: String,
    tool: String,
    args: Value,
}

/// 聊天页 ↔ Pi 侧车的执行服务。
///
/// 默认构造 **不启动** 任何进程；`send` 在模型可用时才在后台线程启动侧车并发 `run`。
pub struct AgentService {
    host: Arc<dyn AgentHost>,
    chat_root: PathBuf,
    files: AgentFiles,
    model: Arc<dyn ModelBridge>,
    /// 模型请求后台 worker（单线程串行；构造不 spawn，首个 `model` RPC 才启动）。
    model_worker: ModelWorker,
    /// 已投递给 worker、尚未回复宿主的模型请求 id（去重/取消/退出用）。
    model_calls: HashSet<String>,
    observer: Arc<dyn SidecarObserver>,
    state: AgentState,
    session_id: Option<String>,
    task_id: Option<String>,
    run_tools: Vec<String>,
    pending_tool: Option<PendingTool>,
    done: Option<mpsc::Receiver<Result<Value, SidecarError>>>,
    restarts: u32,
}

impl AgentService {
    /// 用显式宿主端口构造（测试/嵌入用；不启动进程）。
    pub fn with_host(
        host: Arc<dyn AgentHost>,
        chat_root: impl Into<PathBuf>,
        model: Arc<dyn ModelBridge>,
        observer: Arc<dyn SidecarObserver>,
        permission: CharacterPermission,
    ) -> Self {
        let chat_root = chat_root.into();
        let model_available = model.available();
        Self {
            host,
            files: AgentFiles::new(chat_root.join(AGENT_DIR).join(FILES_DIR)),
            chat_root,
            model: model.clone(),
            model_worker: ModelWorker::new(model),
            model_calls: HashSet::new(),
            observer,
            state: AgentState::new(permission, model_available),
            session_id: None,
            task_id: None,
            run_tools: Vec::new(),
            pending_tool: None,
            done: None,
            restarts: 0,
        }
    }

    /// 按当前构建定位侧车并构造（`TOO_AGENT_NODE`/`TOO_AGENT_HOST` → 打包 → 开发）。
    ///
    /// `chat_root` = `<data>/tuling`（Pi 数据在 `<chat_root>/agent`，与 Electron 一致）。
    pub fn discover(
        chat_root: impl Into<PathBuf>,
        options: SidecarOptions,
        model: Arc<dyn ModelBridge>,
        observer: Arc<dyn SidecarObserver>,
        permission: CharacterPermission,
    ) -> Self {
        let chat_root = chat_root.into();
        let host: Arc<dyn AgentHost> = Arc::new(SidecarClient::discover(
            chat_root.join(AGENT_DIR),
            options,
            observer.clone(),
        ));
        Self::with_host(host, chat_root, model, observer, permission)
    }

    /// 当前状态（不启动进程）。
    pub fn status(&self) -> AgentStatus {
        let sidecar = self.host.status();
        let model_available = self.model.available();
        let detail = if !sidecar.available {
            MSG_NOT_READY
        } else {
            MSG_READY
        };
        AgentStatus {
            available: sidecar.available,
            running: sidecar.running,
            detail: detail.to_string(),
            model_available,
            permission: self.state.permission,
            node_path: sidecar.node_path,
            host_path: sidecar.host_path,
            root: sidecar.root,
            pid: sidecar.pid,
            node: sidecar.node,
            pi: sidecar.pi,
            pending: sidecar.pending,
            events: sidecar.events,
            last_error: sidecar.last_error,
            session_id: self.session_id.clone(),
        }
    }

    /// 聊天状态。
    pub fn state(&self) -> &AgentState {
        &self.state
    }

    /// 当前权限档。
    pub fn permission(&self) -> CharacterPermission {
        self.state.permission
    }

    /// 切换权限档（下一次发送生效；不重启宿主）。
    pub fn set_permission(&mut self, permission: CharacterPermission) {
        self.state.permission = permission;
        // 降档到「只聊天」时，丢弃仍挂起的确认请求（否则用户随后点「好的」仍会执行）。
        if permission == CharacterPermission::Chat {
            self.deny_pending(MSG_DENIED);
        }
    }

    /// 会话 id（首次发送时才创建并落盘）。
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// 崩溃自动重启次数（诊断用）。
    pub fn restart_count(&self) -> u32 {
        self.restarts
    }

    /// 会话工作目录（宿主 `run.cwd`；`service.ts:428`）。
    pub fn workspace_dir(&self, session_id: &str) -> PathBuf {
        self.chat_root
            .join(AGENT_DIR)
            .join(WORKSPACES_DIR)
            .join(session_id)
    }

    /// 懒创建并持久化会话 id（`tuling-chat.ts:645-651` 的 `session()` 等价物）。
    fn ensure_session(&mut self) -> Result<String, String> {
        if let Some(id) = &self.session_id {
            return Ok(id.clone());
        }
        let existing = super::chat::read_session_id(&self.chat_root, None)
            .map_err(|error| format!("读取聊天会话失败：{}", error.message))?;
        let id = match existing {
            Some(id) => id,
            None => {
                let id = Uuid::new_v4().to_string();
                super::chat::write_session_id(&self.chat_root, None, &id)
                    .map_err(|error| format!("保存聊天会话失败：{}", error.message))?;
                id
            }
        };
        self.session_id = Some(id.clone());
        Ok(id)
    }

    /// 发送一条用户消息。
    ///
    /// - 组件缺失 → `Err(助手组件未就绪)`，状态也记一条；
    /// - 没有模型桥 → 不 spawn，用户消息进列表并显示 `MSG_NO_MODEL`；
    /// - 正在执行 → `Err(助手正在处理另一个任务)`。
    pub fn send(&mut self, text: &str) -> Result<(), String> {
        if self.state.busy {
            return Err(MSG_BUSY.to_string());
        }
        if self.state.confirm.is_some() {
            return Err("先回答 TA 的确认请求".to_string());
        }
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_CHAT_CHARS {
            return Err(format!("消息需为 1–{MAX_CHAT_CHARS} 个字符"));
        }
        let text: String = text.chars().take(MAX_RUN_CHARS).collect();
        let user = AgentMessage {
            id: Uuid::new_v4().to_string(),
            role: AgentRole::User,
            text: text.clone(),
        };
        self.state.push_message(user);
        self.state.error = None;
        self.state.notice = None;
        self.state.tool_status = None;
        self.state.partial.clear();

        if !self.model.available() {
            self.state.error = Some(self.model.unavailable_message().to_string());
            self.state.phase = AgentPhase::Failed;
            return Ok(());
        }
        let sidecar = self.host.status();
        if !sidecar.available {
            self.state.error = Some(MSG_NOT_READY.to_string());
            self.state.phase = AgentPhase::Failed;
            return Err(MSG_NOT_READY.to_string());
        }
        let session_id = self.ensure_session()?;
        let task_id = Uuid::new_v4().to_string();
        let cwd = self.workspace_dir(&session_id);
        fs::create_dir_all(&cwd).map_err(|error| format!("创建会话目录失败：{error}"))?;
        let tools = tools_for(self.state.permission, false);
        self.run_tools = tools.iter().map(|name| (*name).to_string()).collect();
        self.session_id = Some(session_id.clone());
        self.task_id = Some(task_id.clone());
        self.state.busy = true;
        self.state.phase = AgentPhase::Starting;

        let data = json!({
            "text": text,
            "cwd": cwd.display().to_string(),
            "tools": tools,
            "receipts": [],
        });
        // 有在线配置时把上游 `ModelChoice` 交给宿主：Pi 用它的 contextWindow/maxTokens
        // 做预算，用 vision/tools 做能力门；密钥仍只在 Rust（`model` RPC 在本地发出）。
        let mut data = data;
        if let Some(choice) = self.model.model_choice() {
            data["model"] = choice;
        }
        let host = self.host.clone();
        let (sender, receiver) = mpsc::channel();
        let run_session = session_id.clone();
        let run_task = task_id.clone();
        let spawned = thread::Builder::new()
            .name("agent-run".to_string())
            .spawn(move || {
                let result = host.start().and_then(|_| {
                    host.request(
                        RequestType::Run,
                        &run_session,
                        Some(&run_task),
                        Some(data),
                        None,
                    )
                });
                let _ = sender.send(result);
            });
        if let Err(error) = spawned {
            self.state.busy = false;
            self.state.phase = AgentPhase::Failed;
            self.state.error = Some(format!("助手线程启动失败：{error}"));
            return Err(format!("助手线程启动失败：{error}"));
        }
        self.done = Some(receiver);
        self.observer.record(
            DiagnosticLevel::Info,
            "agent",
            "开始助手对话",
            json!({
                "taskId": task_id,
                "sessionId": session_id,
                "permission": self.state.permission,
                "tools": self.run_tools,
            }),
        );
        Ok(())
    }

    /// 取消当前任务：**先停 run，再向模型 worker 投递取消**；不阻塞 UI。
    ///
    /// 正在执行的模型请求由 worker 的 `abort` 回调在一次读轮询内中止 HTTP 流，
    /// 随后 worker 回 `Cancelled`，UI 再以 `模型请求已取消` 回复宿主（只回一次）。
    pub fn cancel(&mut self) {
        let mut requested = false;
        if let (Some(session), Some(task)) = (&self.session_id, &self.task_id) {
            if self.state.busy {
                if let Err(error) = self.host.cancel(session, task) {
                    self.state.error = Some(error.message);
                }
                self.state.phase = AgentPhase::Cancelling;
                self.state.notice = Some(MSG_CANCELLING.to_string());
                requested = true;
            }
        }
        if requested {
            for call_id in self.model_calls.iter().cloned().collect::<Vec<_>>() {
                self.cancel_model_call(&call_id);
            }
        }
        self.deny_pending(MSG_DENIED);
    }

    /// 关闭侧车（退出/切屏时调用）：先有界停止模型 worker（2 s），再关宿主。
    pub fn close(&mut self) {
        self.shutdown_model_worker();
        // 宿主即将关闭：未完成的模型请求直接按取消语义释放（避免宿主一直等）。
        for call_id in std::mem::take(&mut self.model_calls) {
            let _ = self.host.reply(&call_id, None, Some(MSG_MODEL_CANCELLED));
        }
        self.done = None;
        self.host.close();
    }

    /// 有界停止模型 worker；返回是否在 [`MODEL_WORKER_SHUTDOWN`] 内退出。
    ///
    /// 单独暴露给 `on_exit`：先停 worker（2 s），再走窗口保存/下载 shutdown/托盘/pid
    /// 的既有退出顺序。`close()` 也会调用（幂等）。
    pub fn shutdown_model_worker(&mut self) -> bool {
        self.model_worker.shutdown_bounded(MODEL_WORKER_SHUTDOWN)
    }

    /// 事件泵：先收模型 worker 的 delta/完成/取消并回复宿主，再处理宿主事件与 run 回复。
    ///
    /// 顺序说明：
    /// 1. 模型 worker 事件（非阻塞）——delta 立即 `host.send_delta`，完成/取消只回一次；
    /// 2. 宿主事件（`text`/`tool`/`model`/`model-cancel`…）——新 `model` RPC 只入队；
    /// 3. run 完成。宿主的 `text`/`tool` 事件总在最终 `reply` 之前排队（同一 reader
    ///    线程按序分发），先处理事件再收回复，避免流式半截文字残留。
    pub fn pump(&mut self, desktop: &mut dyn DesktopPort) -> bool {
        let mut changed = self.drain_model_events();
        let events = self.host.take_events(MAX_EVENT_BATCH);
        if !events.is_empty() {
            changed = true;
            for message in events {
                self.handle_event(message, desktop);
            }
        }
        if self.done.is_some() {
            let result = match self.done.as_ref().map(|receiver| receiver.try_recv()) {
                Some(Ok(result)) => Some(result),
                Some(Err(TryRecvError::Disconnected)) => Some(Err(SidecarError::interrupted())),
                Some(Err(TryRecvError::Empty)) | None => None,
            };
            if let Some(result) = result {
                self.done = None;
                changed |= self.finish_run(result);
            }
        }
        changed
    }

    /// 收取模型 worker 事件并回复宿主；返回本帧是否有变化。
    fn drain_model_events(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..MAX_MODEL_EVENT_BATCH {
            let Some(event) = self.model_worker.try_recv() else {
                break;
            };
            changed = true;
            match event {
                ModelEvent::Delta { call_id, text } => {
                    // 取消/完成后 host 已不再等待；迟到的 delta 直接丢弃。
                    if self.model_calls.contains(&call_id) {
                        let _ = self.host.send_delta(&call_id, &text);
                    }
                }
                ModelEvent::Done { call_id, result } => {
                    if self.model_calls.remove(&call_id) {
                        self.reply_model_done(&call_id, result);
                    }
                }
                ModelEvent::Cancelled { call_id } => {
                    if self.model_calls.remove(&call_id) {
                        let _ = self.host.reply(&call_id, None, Some(MSG_MODEL_CANCELLED));
                    }
                }
                ModelEvent::Shutdown => {}
            }
        }
        changed
    }

    /// 把模型桥结果回复宿主（`AIChatResult`；错误只回固定文案）。
    fn reply_model_done(&mut self, request_id: &str, result: Result<Value, String>) {
        match result {
            Ok(value) if value.get("text").is_some() => {
                let _ = self.host.reply(request_id, Some(value), None);
            }
            Ok(_) => {
                let _ = self
                    .host
                    .reply(request_id, None, Some("模型返回了无效结果"));
            }
            Err(error) => {
                let message: String = error.chars().take(1500).collect();
                self.state.error = Some(message.clone());
                let _ = self.host.reply(request_id, None, Some(&message));
            }
        }
    }

    /// 取消一个尚未回复宿主的模型请求；worker 会异步回 `Cancelled` 后再回复。
    fn cancel_model_call(&mut self, call_id: &str) {
        if !self.model_calls.contains(call_id) {
            return;
        }
        if !self.model_worker.cancel(call_id) {
            // worker 未启动/已退出：命令送不到，直接按取消语义释放宿主等待。
            self.model_calls.remove(call_id);
            let _ = self.host.reply(call_id, None, Some(MSG_MODEL_CANCELLED));
        }
    }

    /// 回答确认卡片（好的/不要）。拒绝是正常工具结果，不执行任何操作。
    pub fn answer_confirm(&mut self, allow: bool, desktop: &mut dyn DesktopPort) -> bool {
        let Some(pending) = self.pending_tool.take() else {
            self.state.confirm = None;
            return false;
        };
        self.state.confirm = None;
        let tool = pending.tool.clone();
        let args = pending.args.clone();
        // 权限在等待确认期间可能被降档（例如切到「只聊天」）：此时不再执行，
        // 按拒绝回给宿主，避免「挂了确认还能执行」的越权。
        let allowed_now = matches!(
            decide_permission(self.state.permission, &tool),
            PermissionDecision::Allowed | PermissionDecision::Ask
        );
        if !allow || !allowed_now {
            let data = tool_reply_data(&MSG_DENIED, &json!({ "text": MSG_DENIED }));
            let _ = self.host.reply(&pending.request_id, Some(data), None);
            self.state.tool_status = Some(format!("已取消{}", tool_label(&tool)));
            self.state.notice = Some("你拒绝了这次操作".to_string());
            return true;
        }
        let request_id = pending.request_id;
        let outcome = self.execute_tool(&tool, &args, desktop);
        self.reply_tool(&request_id, &tool, outcome);
        true
    }

    /// 拒绝当前挂起的确认（取消/新消息时）。
    fn deny_pending(&mut self, message: &str) {
        if let Some(pending) = self.pending_tool.take() {
            let data = tool_reply_data(message, &json!({ "text": message }));
            let _ = self.host.reply(&pending.request_id, Some(data), None);
            self.state.confirm = None;
        }
    }

    /// 处理一条宿主事件。
    fn handle_event(&mut self, message: HostMessage, desktop: &mut dyn DesktopPort) {
        match message.kind.as_str() {
            "model" => self.handle_model(message),
            "model-cancel" => {
                // 宿主侧 run 被取消：把取消投递给后台 worker；由 worker 回 Cancelled
                // 后再释放宿主等待（不在这里直接 reply，避免与完成竞态重复回复）。
                self.cancel_model_call(&message.id);
            }
            "tool" => self.handle_tool(message, desktop),
            "text" => {
                if let Some(delta) = message.data.as_ref().and_then(Value::as_str) {
                    if self.state.partial.chars().count() < 200_000 {
                        self.state.partial.push_str(delta);
                    }
                    self.state.phase = AgentPhase::Streaming;
                }
            }
            "user" => {
                if let Some(text) = message.data.as_ref().and_then(Value::as_str) {
                    self.state.push_message(AgentMessage {
                        id: message.id,
                        role: AgentRole::User,
                        text: text.to_string(),
                    });
                }
            }
            "phase" => {
                let notice = match message.data.as_ref().and_then(Value::as_str) {
                    Some("continuing") => "回复较长，正在继续生成",
                    Some("compacting") => "正在整理会话上下文",
                    _ => "正在准备",
                };
                self.state.notice = Some(notice.to_string());
            }
            "tool-error" => {
                self.state.tool_status = Some("工具参数未通过校验，尚未执行".to_string());
                self.state.phase = AgentPhase::Tool;
            }
            "extension-ui" => {
                let _ = self.host.reply(&message.id, None, Some("扩展输入已取消"));
            }
            _ => {}
        }
    }

    /// 宿主 `model` 请求：只把请求投递到后台 worker（非阻塞），立即返回。
    ///
    /// 增量/完成/取消由 [`AgentService::pump`] 从 worker 事件里收取后回复宿主；
    /// 同一请求 id 只登记一次，防止重复回复。
    fn handle_model(&mut self, message: HostMessage) {
        if self.model_calls.contains(&message.id) {
            return;
        }
        let request = message.data.clone().unwrap_or(Value::Null);
        self.model_calls.insert(message.id.clone());
        if let Err(error) = self.model_worker.enqueue(message.id.clone(), request) {
            self.model_calls.remove(&message.id);
            self.state.error = Some(error.clone());
            let _ = self.host.reply(&message.id, None, Some(&error));
        }
    }

    /// 宿主 `tool` 请求：白名单 → 权限 → 确认/执行 → 回传结果。
    fn handle_tool(&mut self, message: HostMessage, desktop: &mut dyn DesktopPort) {
        let data = message.data.clone().unwrap_or(Value::Null);
        let Some(tool) = data.get("name").and_then(Value::as_str) else {
            let _ = self.host.reply(&message.id, None, Some("工具请求缺少名称"));
            return;
        };
        let args = data.get("args").cloned().unwrap_or_else(|| json!({}));
        if !self.run_tools.iter().any(|name| name == tool) {
            let _ = self.host.reply(&message.id, None, Some(MSG_TOOL_DISABLED));
            return;
        }
        let label = tool_label(tool);
        match decide_permission(self.state.permission, tool) {
            PermissionDecision::Disabled => {
                let _ = self.host.reply(&message.id, None, Some(MSG_TOOL_DISABLED));
            }
            PermissionDecision::Ask => {
                self.deny_pending("用户已开始新的操作，旧确认作废");
                self.state.confirm = Some(PendingConfirm {
                    tool: tool.to_string(),
                    label: label.to_string(),
                    summary: tool_summary(tool, &args),
                });
                self.state.phase = AgentPhase::Confirming;
                self.state.tool_status = Some(format!("等待你确认：{label}"));
                self.pending_tool = Some(PendingTool {
                    request_id: message.id,
                    tool: tool.to_string(),
                    args,
                });
            }
            PermissionDecision::Allowed => {
                self.state.phase = AgentPhase::Tool;
                self.state.tool_status = Some(tool_pending_text(tool, &args));
                let outcome = self.execute_tool(tool, &args, desktop);
                self.reply_tool(&message.id, tool, outcome);
            }
        }
    }

    /// 回传工具结果（`service.ts:408`：`{content,details}`）。
    fn reply_tool(&mut self, request_id: &str, tool: &str, outcome: Result<ToolOutcome, String>) {
        match outcome {
            Ok(outcome) => {
                let data = tool_reply_data(&outcome.text, &outcome.details);
                if let Err(error) = self.host.reply(request_id, Some(data), None) {
                    self.state.error = Some(error.message);
                }
                self.state.tool_status = Some(tool_done_text(tool).to_string());
            }
            Err(error) => {
                self.state.tool_status = Some(format!("{}失败：{}", tool_label(tool), error));
                self.state.error = Some(error.clone());
                let _ = self.host.reply(request_id, None, Some(&error));
            }
        }
    }

    /// 执行一个工具（白名单已通过）。Pi 原生工具经 `native-tool` 请求交回宿主执行。
    fn execute_tool(
        &mut self,
        tool: &str,
        args: &Value,
        desktop: &mut dyn DesktopPort,
    ) -> Result<ToolOutcome, String> {
        match tool {
            "desktop_status" => desktop.status(),
            "assets_search" => {
                let query = args.get("query").and_then(Value::as_str).unwrap_or("");
                if query.chars().count() > 200 {
                    return Err("搜索词最多 200 个字符".to_string());
                }
                desktop.assets_search(query)
            }
            "generation_status" => desktop.generation_status(),
            "wallpaper_apply" => {
                let asset_id = require_uuid_arg(args, "assetId")?;
                let display_id = require_str_arg(args, "displayId", 100)?;
                let scope = require_str_arg(args, "scope", 20)?;
                let fit = require_str_arg(args, "fit", 20)?;
                if !["display", "duplicate", "span"].contains(&scope.as_str()) {
                    return Err("壁纸作用范围无效".to_string());
                }
                if !["cover", "contain", "stretch", "center"].contains(&fit.as_str()) {
                    return Err("壁纸适配方式无效".to_string());
                }
                desktop.wallpaper_apply(&asset_id, &display_id, &scope, &fit)
            }
            "games_list" | "game_launch" => Err("当前会话未配置游戏启动".to_string()),
            "play_action" => Err("没有这个动作".to_string()),
            "browser_open" | "browser_read" | "browser_action" => {
                Err("网页组件不可用，请使用桌面应用".to_string())
            }
            name if name.starts_with("workspace_") => Err("请先选择一个工作区".to_string()),
            "ask_user" => Err("提问必须通过任务状态管理".to_string()),
            "task_plan" => {
                let steps = args
                    .get("steps")
                    .cloned()
                    .ok_or_else(|| "任务步骤缺少 steps".to_string())?;
                Ok(ToolOutcome::new(
                    steps.to_string(),
                    json!({ "kind": "plan", "steps": steps }),
                ))
            }
            "files_list" => {
                let session = self.current_session()?;
                let files = self.files.list(&session)?;
                Ok(ToolOutcome::new(
                    serde_json::to_string(&files).unwrap_or_else(|_| "[]".to_string()),
                    json!({ "kind": "files", "files": files }),
                ))
            }
            "file_read" => {
                let session = self.current_session()?;
                let file_id = require_uuid_arg(args, "fileId")?;
                let (file, text) = self.files.read(&session, &file_id)?;
                Ok(ToolOutcome::new(
                    serde_json::to_string(&json!({ "file": file, "text": text }))
                        .unwrap_or_default(),
                    json!({ "kind": "files", "files": [file], "excerpt": text }),
                ))
            }
            "file_write" => {
                let session = self.current_session()?;
                let name = require_str_arg(args, "name", 180)?;
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "缺少文本内容".to_string())?;
                let previous = args.get("previousId").and_then(Value::as_str);
                let file = self.files.write(&session, &name, text, previous)?;
                Ok(ToolOutcome::new(
                    format!(
                        "已保存真实文件 {}",
                        serde_json::to_string(&file).unwrap_or_default()
                    ),
                    json!({ "kind": "files", "files": [file] }),
                ))
            }
            name if PI_TOOLS.contains(&name) => self.run_native_tool(name, args),
            _ => Err(MSG_TOOL_DISABLED.to_string()),
        }
    }

    /// Pi 原生工具：把调用交回宿主自己的 `read/write/edit/...` 实现（`host.ts:121-132`）。
    fn run_native_tool(&mut self, name: &str, args: &Value) -> Result<ToolOutcome, String> {
        let session = self.current_session()?;
        let task = self
            .task_id
            .clone()
            .ok_or_else(|| "当前没有进行中的任务".to_string())?;
        let value = self
            .host
            .request(
                RequestType::NativeTool,
                &session,
                Some(&task),
                Some(json!({ "name": name, "args": args })),
                Some(TOOL_TIMEOUT),
            )
            .map_err(|error| error.message)?;
        let text = value
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if value
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(if text.is_empty() {
                "工具执行失败".to_string()
            } else {
                text
            });
        }
        Ok(ToolOutcome::new(
            if text.is_empty() {
                "工具已完成".to_string()
            } else {
                text
            },
            value,
        ))
    }

    fn current_session(&self) -> Result<String, String> {
        self.session_id
            .clone()
            .ok_or_else(|| "还没有聊天会话".to_string())
    }

    /// 一轮结束：合并 history / 记录失败 / 处理取消与崩溃。
    fn finish_run(&mut self, result: Result<Value, SidecarError>) -> bool {
        self.state.busy = false;
        self.pending_tool = None;
        self.state.confirm = None;
        match result {
            Ok(history) => {
                // 连续崩溃计数按「本轮成功」清零；上限是连续次数，不是终身次数。
                self.restarts = 0;
                self.state.partial.clear();
                self.state.error = None;
                self.state.tool_status = None;
                self.state.notice = None;
                self.state.phase = AgentPhase::Idle;
                self.merge_history(&history);
                true
            }
            Err(error) => {
                self.state.partial.clear();
                let cancelling = self.state.phase == AgentPhase::Cancelling;
                let interrupted = matches!(
                    error.kind,
                    SidecarErrorKind::Exited | SidecarErrorKind::Write
                );
                self.state.phase = if interrupted {
                    AgentPhase::Failed
                } else {
                    AgentPhase::Idle
                };
                self.state.error = Some(error.message.clone());
                if cancelling {
                    self.state.notice = Some(MSG_CANCELLED.to_string());
                    self.state.error = None;
                    self.state.phase = AgentPhase::Idle;
                }
                self.note_failure(error.kind, &error.message);
                true
            }
        }
    }

    /// 宿主意外退出：有限次自动重启（下一次发送时 `start()` 会重新 spawn；不重放本轮）。
    fn note_failure(&mut self, kind: SidecarErrorKind, message: &str) {
        if kind != SidecarErrorKind::Exited {
            return;
        }
        self.restarts = self.restarts.saturating_add(1);
        if self.restarts > MAX_RESTARTS {
            self.state.error = Some(MSG_RESTART_EXHAUSTED.to_string());
            self.state.notice = None;
        } else {
            self.state.error = Some(message.to_string());
            self.state.notice = Some(format!(
                "助手进程意外退出，本次回答已中断；再次发送会自动重启（{}/{MAX_RESTARTS}）",
                self.restarts
            ));
        }
    }

    /// 把宿主 `run` 回复的 history 合并成聊天消息（只追加未出现过的 id）。
    fn merge_history(&mut self, history: &Value) {
        let Some(list) = history.as_array() else {
            return;
        };
        for item in list {
            let Some(role) = item.get("role").and_then(Value::as_str) else {
                continue;
            };
            let Some(text) = item.get("text").and_then(Value::as_str) else {
                continue;
            };
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let role = match role {
                "user" => AgentRole::User,
                "assistant" => AgentRole::Assistant,
                _ => continue,
            };
            // 与上游 `tuling-chat.ts:654` 一致：用户正文去掉时间戳/上下文隐藏标记，
            // 助手正文去掉表情标记。
            let text = match role {
                AgentRole::User => super::chat::without_time_stamp(text),
                AgentRole::Assistant => super::chat::without_expression_tags(text),
            };
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            self.state.push_message(AgentMessage {
                id,
                role,
                text: text.to_string(),
            });
        }
        // 宿主 history 是唯一正文：用 history 的最新 80 条替换本地副本里同 id 之前的部分。
        if let Some(list) = history.as_array() {
            let ids: Vec<&str> = list
                .iter()
                .filter_map(|item| item.get("id").and_then(Value::as_str))
                .collect();
            if !ids.is_empty() {
                self.state
                    .messages
                    .retain(|message| ids.contains(&message.id.as_str()));
            }
        }
    }
}

impl Drop for AgentService {
    fn drop(&mut self) {
        self.close();
    }
}

/// Pi 自带工具（`contracts/pi.ts` 的 `piTools`）。
pub const PI_TOOLS: [&str; 8] = [
    "read",
    "write",
    "edit",
    "bash",
    "powershell",
    "grep",
    "find",
    "ls",
];

/// 工具结果 → 宿主 reply 的 data（`service.ts:408` 的形状）。
fn tool_reply_data(text: &str, details: &Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "details": details,
    })
}

fn require_str_arg(args: &Value, key: &str, max: usize) -> Result<String, String> {
    let value = args
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("缺少参数 {key}"))?;
    if value.trim().is_empty() || value.chars().count() > max {
        return Err(format!("参数 {key} 需为 1–{max} 个字符"));
    }
    Ok(value.to_string())
}

fn require_uuid_arg(args: &Value, key: &str) -> Result<String, String> {
    let value = require_str_arg(args, key, 100)?;
    if Uuid::parse_str(&value).is_err() {
        return Err(format!("参数 {key} 不是 UUID"));
    }
    Ok(value)
}

// ---------------------------------------------------------------------------
// AgentRuntime：把服务、桌面端口、角色权限接到一起（主窗口用）
// ---------------------------------------------------------------------------

/// 主窗口的助手运行时：`AgentService` + [`StoreDesktop`] + 角色权限持久化。
///
/// 构造时只读角色设置（不 spawn、不写聊天数据）。
pub struct AgentRuntime {
    service: AgentService,
    desktop: StoreDesktop,
    library: CharacterLibrary,
    character: String,
}

impl AgentRuntime {
    /// 打开数据根（`<data>`；聊天数据在 `<data>/tuling`）。
    pub fn open(
        data_root: impl AsRef<Path>,
        model: Arc<dyn ModelBridge>,
        observer: Arc<dyn SidecarObserver>,
    ) -> Result<Self, StoreError> {
        let data_root = data_root.as_ref().to_path_buf();
        let library = CharacterLibrary::new(data_root.join("characters"));
        let character = library
            .active()?
            .map(|character| character.id)
            .unwrap_or_else(|| super::chat::BUILTIN_CHARACTER.to_string());
        let stored = library
            .prefs(&character)?
            .and_then(|prefs| prefs.permission);
        let permission = stored.unwrap_or(CharacterPermission::Chat);
        let chat_root = data_root.join("tuling");
        let service = AgentService::discover(
            &chat_root,
            SidecarOptions::default(),
            model,
            observer,
            permission,
        );
        let desktop = StoreDesktop::open(&data_root)?;
        Ok(Self {
            service,
            desktop,
            library,
            character,
        })
    }

    /// 服务（状态/会话）。
    pub fn service(&self) -> &AgentService {
        &self.service
    }

    /// 服务（可变；发送/确认）。
    pub fn service_mut(&mut self) -> &mut AgentService {
        &mut self.service
    }

    /// 聊天状态。
    pub fn state(&self) -> &AgentState {
        self.service.state()
    }

    /// 状态。
    pub fn status(&self) -> AgentStatus {
        self.service.status()
    }

    /// 事件泵（每帧调用）。
    pub fn pump(&mut self) -> bool {
        // 拆字段借用：service 与 desktop 互不相同。
        let AgentRuntime {
            service, desktop, ..
        } = self;
        service.pump(desktop)
    }

    /// 发送。
    pub fn send(&mut self, text: &str) -> Result<(), String> {
        self.service.send(text)
    }

    /// 取消。
    pub fn cancel(&mut self) {
        self.service.cancel();
    }

    /// 有界停止模型 worker（`on_exit` 先用，再走既有退出顺序）；返回是否已退出。
    pub fn shutdown_model_worker(&mut self) -> bool {
        self.service.shutdown_model_worker()
    }

    /// 回答确认卡片。
    pub fn answer_confirm(&mut self, allow: bool) -> bool {
        let AgentRuntime {
            service, desktop, ..
        } = self;
        service.answer_confirm(allow, desktop)
    }

    /// 切换权限并持久化到角色设置（`character.prefs.permission`）。
    pub fn set_permission(&mut self, permission: CharacterPermission) -> Result<(), String> {
        self.service.set_permission(permission);
        let mut prefs = self
            .library
            .prefs(&self.character)
            .map_err(|error| error.message)?
            .unwrap_or_default();
        prefs.permission = Some(permission);
        self.library
            .set_prefs(&self.character, &prefs)
            .map_err(|error| error.message)?;
        Ok(())
    }

    /// 关闭。
    pub fn close(&mut self) {
        self.service.close();
    }
}

impl Drop for AgentRuntime {
    fn drop(&mut self) {
        self.service.close();
    }
}

/// 把角色设置里的权限读出来（测试/诊断用；缺省 `只聊天`，本地模式）。
pub fn permission_from_prefs(prefs: Option<&CharacterPrefs>) -> CharacterPermission {
    prefs
        .and_then(|prefs| prefs.permission)
        .unwrap_or(CharacterPermission::Chat)
}

#[cfg(test)]
mod tests;
