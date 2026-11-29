//! `logic::agent_service` 单测：协议/事件解析、工具白名单与权限决策、确认门、
//! 路径定位、会话文件与降级。**默认不 spawn**（假宿主/假桌面端口）。
//!
//! 真实 Node 宿主链路是 `tests/p8_agent_service.rs` 的 `#[ignore]` 用例。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;
use crate::logic::sidecar::{delta_line, reply_line, SidecarPaths};
use crate::logic::store::contracts::{Settings, WallpaperLayout};

// ---------------------------------------------------------------------------
// 假宿主 / 假桌面端口
// ---------------------------------------------------------------------------

struct FakeInner {
    available: bool,
    running: bool,
    events: VecDeque<HostMessage>,
    replies: Vec<(String, Option<Value>, Option<String>)>,
    requests: Vec<(RequestType, Option<Value>)>,
    starts: u32,
    start_error: Option<SidecarError>,
    run_error: Option<SidecarError>,
    run_reply: Value,
    cancelled: Vec<(String, String)>,
    deltas: Vec<(String, String)>,
}

struct FakeHost {
    inner: Mutex<FakeInner>,
    /// 非空时 `run` 请求阻塞到 `Release` 置位（测试流式过程）。
    gate: Option<Arc<(Mutex<bool>, Condvar)>>,
}

impl FakeInner {
    fn blank(available: bool) -> Self {
        Self {
            available,
            running: false,
            events: VecDeque::new(),
            replies: Vec::new(),
            requests: Vec::new(),
            starts: 0,
            start_error: None,
            run_error: None,
            run_reply: json!([]),
            cancelled: Vec::new(),
            deltas: Vec::new(),
        }
    }
}

impl FakeHost {
    fn new(available: bool) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(FakeInner::blank(available)),
            gate: None,
        })
    }

    fn gated(available: bool) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(FakeInner::blank(available)),
            gate: Some(Arc::new((Mutex::new(false), Condvar::new()))),
        })
    }

    fn push_event(&self, kind: &str, data: Value) {
        self.inner.lock().unwrap().events.push_back(HostMessage {
            v: 1,
            id: Uuid::new_v4().to_string(),
            task_id: Some(Uuid::new_v4().to_string()),
            session_id: Some(Uuid::new_v4().to_string()),
            kind: kind.to_string(),
            data: Some(data),
            error: None,
        });
    }

    fn push_message(&self, message: HostMessage) {
        self.inner.lock().unwrap().events.push_back(message);
    }

    fn set_run_reply(&self, value: Value) {
        self.inner.lock().unwrap().run_reply = value;
    }

    fn set_run_error(&self, error: SidecarError) {
        self.inner.lock().unwrap().run_error = Some(error);
    }

    fn set_start_error(&self, error: SidecarError) {
        self.inner.lock().unwrap().start_error = Some(error);
    }

    fn starts(&self) -> u32 {
        self.inner.lock().unwrap().starts
    }

    fn replies(&self) -> Vec<(String, Option<Value>, Option<String>)> {
        self.inner.lock().unwrap().replies.clone()
    }

    fn requests(&self) -> Vec<(RequestType, Option<Value>)> {
        self.inner.lock().unwrap().requests.clone()
    }

    fn cancelled(&self) -> Vec<(String, String)> {
        self.inner.lock().unwrap().cancelled.clone()
    }

    fn deltas(&self) -> Vec<(String, String)> {
        self.inner.lock().unwrap().deltas.clone()
    }

    fn release(&self) {
        if let Some(gate) = &self.gate {
            let (lock, condvar) = &**gate;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
        }
    }

    fn status_for(available: bool, running: bool) -> SidecarStatus {
        SidecarStatus {
            available,
            running,
            pid: running.then_some(4242),
            node: running.then(|| "24.19.0".to_string()),
            pi: running.then(|| "0.85.1".to_string()),
            pending: 0,
            events: 0,
            last_error: None,
            last_code: None,
            node_path: r"<repo>\.runtime\node\node.exe".to_string(),
            host_path: r"<repo>\out\main\agent-host.js".to_string(),
            root: "<tmp>".to_string(),
        }
    }
}

impl AgentHost for FakeHost {
    fn status(&self) -> SidecarStatus {
        let inner = self.inner.lock().unwrap();
        Self::status_for(inner.available, inner.running)
    }

    fn start(&self) -> Result<ReadyInfo, SidecarError> {
        let mut inner = self.inner.lock().unwrap();
        inner.starts += 1;
        if let Some(error) = &inner.start_error {
            return Err(error.clone());
        }
        inner.running = true;
        Ok(ReadyInfo {
            node: "24.19.0".to_string(),
            pi: "0.85.1".to_string(),
        })
    }

    fn request(
        &self,
        request_type: RequestType,
        _session_id: &str,
        _task_id: Option<&str>,
        data: Option<Value>,
        _timeout: Option<Duration>,
    ) -> Result<Value, SidecarError> {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.requests.push((request_type, data));
        }
        if request_type == RequestType::Run {
            if let Some(gate) = &self.gate {
                let (lock, condvar) = &**gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    let (next, timeout) =
                        condvar.wait_timeout(open, Duration::from_secs(5)).unwrap();
                    open = next;
                    if timeout.timed_out() {
                        break;
                    }
                }
            }
        }
        let inner = self.inner.lock().unwrap();
        match &inner.run_error {
            Some(error) if request_type == RequestType::Run => Err(error.clone()),
            _ => Ok(inner.run_reply.clone()),
        }
    }

    fn cancel(&self, session_id: &str, task_id: &str) -> Result<bool, SidecarError> {
        self.inner
            .lock()
            .unwrap()
            .cancelled
            .push((session_id.to_string(), task_id.to_string()));
        Ok(true)
    }

    fn reply(
        &self,
        id: &str,
        data: Option<Value>,
        error: Option<&str>,
    ) -> Result<(), SidecarError> {
        self.inner
            .lock()
            .unwrap()
            .replies
            .push((id.to_string(), data, error.map(str::to_string)));
        Ok(())
    }

    fn send_delta(&self, id: &str, text: &str) -> Result<(), SidecarError> {
        self.inner
            .lock()
            .unwrap()
            .deltas
            .push((id.to_string(), text.to_string()));
        Ok(())
    }

    fn take_events(&self, limit: usize) -> Vec<HostMessage> {
        let mut inner = self.inner.lock().unwrap();
        let count = limit.min(inner.events.len());
        inner.events.drain(..count).collect()
    }

    fn close(&self) {
        self.inner.lock().unwrap().running = false;
    }
}

#[derive(Default)]
struct FakeDesktop {
    calls: Vec<&'static str>,
    fail: bool,
}

impl FakeDesktop {
    fn called(&self, name: &'static str) -> bool {
        self.calls.contains(&name)
    }
}

impl DesktopPort for FakeDesktop {
    fn status(&mut self) -> Result<ToolOutcome, String> {
        self.calls.push("status");
        if self.fail {
            return Err("桌面组件不可用，请使用完整版本".to_string());
        }
        Ok(ToolOutcome::new(
            "{\"displays\":[]}",
            json!({ "kind": "desktop", "displays": [], "status": "测试桌面" }),
        ))
    }

    fn assets_search(&mut self, query: &str) -> Result<ToolOutcome, String> {
        self.calls.push("assets");
        if self.fail {
            return Err("桌面组件不可用，请使用完整版本".to_string());
        }
        Ok(ToolOutcome::new(
            "[]",
            json!({ "kind": "assets", "query": query, "total": 0, "assets": [] }),
        ))
    }

    fn wallpaper_apply(
        &mut self,
        asset_id: &str,
        display_id: &str,
        scope: &str,
        fit: &str,
    ) -> Result<ToolOutcome, String> {
        self.calls.push("wallpaper");
        if self.fail {
            return Err("壁纸设置未取得预期回读，请核对桌面".to_string());
        }
        Ok(ToolOutcome::new(
            "已应用“测试素材”到主屏，适配方式 cover。桌面壁纸已更新",
            json!({
                "kind": "wallpaper",
                "asset": { "id": asset_id, "name": "测试素材", "kind": "image" },
                "displays": [{ "id": display_id, "name": "主屏" }],
                "scope": scope,
                "fit": fit,
                "status": "桌面壁纸已更新",
            }),
        ))
    }

    fn generation_status(&mut self) -> Result<ToolOutcome, String> {
        self.calls.push("generation");
        Ok(ToolOutcome::new(
            "最近的视频任务：没有正在进行的任务。",
            json!({ "kind": "generation", "jobs": [] }),
        ))
    }
}

/// 可从零配置的假模型桥（有模型时 `available = true`）。
struct FakeModel {
    available: bool,
    deltas: Vec<String>,
    reply: Value,
    error: Option<String>,
}

impl FakeModel {
    fn ready() -> Arc<Self> {
        Arc::new(Self {
            available: true,
            deltas: Vec::new(),
            reply: json!({
                "text": "测试回复",
                "calls": [],
                "inputTokens": 1,
                "outputTokens": 1,
            }),
            error: None,
        })
    }
}

impl ModelBridge for FakeModel {
    fn available(&self) -> bool {
        self.available
    }

    fn chat(&self, _request: &Value, delta: &mut dyn FnMut(&str)) -> Result<Value, String> {
        for text in &self.deltas {
            delta(text);
        }
        match &self.error {
            Some(error) => Err(error.clone()),
            None => Ok(self.reply.clone()),
        }
    }
}

/// 慢模型：按 `delay` 逐段产出 delta；`abortable` 时每 5 ms 检查一次取消。
///
/// 用来测「旧同步路径阻塞 UI」与「新 worker 路径首帧不阻塞」的 A/B，以及取消。
struct SlowModel {
    chunks: Vec<String>,
    delay: Duration,
    abortable: bool,
    reply: Value,
    started: Arc<Mutex<bool>>,
}

impl SlowModel {
    fn new(chunks: &[&str], delay: Duration, abortable: bool) -> Arc<Self> {
        Arc::new(Self {
            chunks: chunks.iter().map(|text| (*text).to_string()).collect(),
            delay,
            abortable,
            reply: json!({
                "text": chunks.join(""),
                "calls": [],
                "inputTokens": 1,
                "outputTokens": chunks.len(),
            }),
            started: Arc::new(Mutex::new(false)),
        })
    }

    fn started(&self) -> bool {
        *self.started.lock().unwrap()
    }

    fn chat_inner(
        &self,
        abort: &dyn Fn() -> bool,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Value, String> {
        *self.started.lock().unwrap() = true;
        for text in &self.chunks {
            let step = Duration::from_millis(5);
            let mut slept = Duration::ZERO;
            while slept < self.delay {
                if self.abortable && abort() {
                    return Err(MSG_MODEL_CANCELLED.to_string());
                }
                thread::sleep(step.min(self.delay - slept));
                slept += step;
            }
            if self.abortable && abort() {
                return Err(MSG_MODEL_CANCELLED.to_string());
            }
            delta(text);
        }
        if self.abortable && abort() {
            return Err(MSG_MODEL_CANCELLED.to_string());
        }
        Ok(self.reply.clone())
    }
}

impl ModelBridge for SlowModel {
    fn available(&self) -> bool {
        true
    }

    fn chat(&self, _request: &Value, delta: &mut dyn FnMut(&str)) -> Result<Value, String> {
        self.chat_inner(&|| false, delta)
    }

    fn chat_abortable(
        &self,
        _request: &Value,
        abort: &dyn Fn() -> bool,
        delta: &mut dyn FnMut(&str),
    ) -> Result<Value, String> {
        self.chat_inner(abort, delta)
    }
}

// ---------------------------------------------------------------------------
// 工具/权限/文案
// ---------------------------------------------------------------------------

#[test]
fn permission_matrix_matches_upstream_chat_page() {
    assert_eq!(permission_name(CharacterPermission::Chat), "只聊天");
    assert_eq!(permission_name(CharacterPermission::Confirm), "每次先问我");
    assert_eq!(permission_name(CharacterPermission::Full), "放手做");
    assert_eq!(
        permission_hint(CharacterPermission::Chat),
        "只陪你聊天，不碰电脑"
    );
    assert_eq!(
        permission_hint(CharacterPermission::Confirm),
        "换壁纸、开游戏、整理文件前先问你"
    );
    assert_eq!(
        permission_hint(CharacterPermission::Full),
        "按你的话直接去做，不再询问"
    );

    assert!(tools_for(CharacterPermission::Chat, false).is_empty());
    assert_eq!(
        tools_for(CharacterPermission::Chat, true),
        vec!["play_action"]
    );
    let desktop = tools_for(CharacterPermission::Confirm, false);
    for tool in DESKTOP_TOOLS {
        assert!(desktop.contains(&tool), "确认档缺少工具 {tool}");
    }
    assert!(
        !desktop.contains(&"play_action"),
        "没有动作时不应提供 play_action"
    );

    for tool in ACTING_TOOLS {
        assert!(is_acting_tool(tool), "{tool} 应当需要确认");
        assert_eq!(
            decide_permission(CharacterPermission::Chat, tool),
            PermissionDecision::Disabled
        );
        assert_eq!(
            decide_permission(CharacterPermission::Confirm, tool),
            PermissionDecision::Ask
        );
        assert_eq!(
            decide_permission(CharacterPermission::Full, tool),
            PermissionDecision::Allowed
        );
    }
    assert_eq!(
        decide_permission(CharacterPermission::Confirm, "desktop_status"),
        PermissionDecision::Allowed
    );
    assert_eq!(
        decide_permission(CharacterPermission::Chat, "play_action"),
        PermissionDecision::Allowed
    );
    assert_eq!(
        decide_permission(CharacterPermission::Chat, "wallpaper_apply"),
        PermissionDecision::Disabled
    );
}

#[test]
fn chinese_tool_texts_match_upstream_agent() {
    assert_eq!(tool_label("wallpaper_apply"), "更换桌面壁纸");
    assert_eq!(tool_label("game_launch"), "启动游戏");
    assert_eq!(tool_label("powershell"), "运行 PowerShell");
    assert_eq!(
        tool_pending_text("game_launch", &json!({"id": "x"})),
        "正在打开游戏…"
    );
    assert_eq!(
        tool_pending_text("wallpaper_apply", &json!({"scope": "display"})),
        "正在更换桌面壁纸…"
    );
    assert_eq!(
        tool_pending_text("desktop_status", &json!({})),
        "正在查看桌面…"
    );
    assert_eq!(tool_done_text("wallpaper_apply"), "已放到桌面");
    assert_eq!(tool_done_text("file_write"), "已保存文件");
    assert_eq!(confirm_question("更换桌面壁纸"), "可以让我更换桌面壁纸吗？");
    assert!(MSG_NO_MODEL.contains("还没有放好对话模型"));
    assert_eq!(
        MSG_DENIED,
        "用户没有同意这个操作，已经取消。不要再试，直接告诉用户你没有做。"
    );
    assert_eq!(MSG_READY, "本地助手组件已就绪");
    assert_eq!(MSG_NOT_READY, "助手组件未就绪");
    assert_eq!(MSG_TOOL_DISABLED, "本次会话未启用此工具");
    let summary = tool_summary(
        "wallpaper_apply",
        &json!({"scope": "span", "fit": "contain", "displayId": "primary"}),
    );
    assert_eq!(summary, "跨屏延展 · contain");
}

// ---------------------------------------------------------------------------
// 协议/事件解析
// ---------------------------------------------------------------------------

fn service_with(
    host: Arc<FakeHost>,
    model: Arc<dyn ModelBridge>,
    permission: CharacterPermission,
) -> (tempfile::TempDir, AgentService) {
    let dir = tempfile::tempdir().expect("临时目录");
    let service = AgentService::with_host(
        host,
        dir.path().join("tuling"),
        model,
        Arc::new(crate::logic::sidecar::NoopSidecarObserver),
        permission,
    );
    (dir, service)
}

/// 反复 pump 直到条件成立/超时；异步模型 worker 的测试都用它等待终态。
fn pump_until(
    service: &mut AgentService,
    desktop: &mut FakeDesktop,
    host: &FakeHost,
    timeout: Duration,
    mut done: impl FnMut(&FakeHost) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        service.pump(desktop);
        if done(host) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn host_message_parsing_accepts_known_and_rejects_bad_frames() {
    let good = json!({
        "v": 1,
        "id": Uuid::new_v4().to_string(),
        "taskId": Uuid::new_v4().to_string(),
        "sessionId": Uuid::new_v4().to_string(),
        "type": "text",
        "data": "你好",
    })
    .to_string();
    let message = HostMessage::from_line(&good).expect("合法消息");
    assert_eq!(message.kind, "text");
    assert_eq!(message.data, Some(Value::from("你好")));

    for kind in ["tool", "model", "model-cancel", "phase", "tool-error"] {
        let line = json!({
            "v": 1,
            "id": Uuid::new_v4().to_string(),
            "type": kind,
            "data": {},
        })
        .to_string();
        assert_eq!(HostMessage::from_line(&line).unwrap().kind, kind);
    }

    let bad_type = json!({"v": 1, "id": Uuid::new_v4().to_string(), "type": "wat"}).to_string();
    assert!(HostMessage::from_line(&bad_type).is_err());
    let bad_id = json!({"v": 1, "id": "nope", "type": "text"}).to_string();
    assert!(HostMessage::from_line(&bad_id).is_err());
    let bad_version = json!({"v": 2, "id": Uuid::new_v4().to_string(), "type": "text"}).to_string();
    assert!(HostMessage::from_line(&bad_version).is_err());
    let unknown_field = json!({
        "v": 1,
        "id": Uuid::new_v4().to_string(),
        "type": "text",
        "extra": true,
    })
    .to_string();
    assert!(HostMessage::from_line(&unknown_field).is_err());
}

#[test]
fn reply_and_delta_lines_match_host_envelope() {
    let id = Uuid::new_v4().to_string();
    let reply: Value = serde_json::from_str(&reply_line(&id, None, Some("失败"))).unwrap();
    assert_eq!(reply["v"], 1);
    assert_eq!(reply["id"], id);
    assert_eq!(reply["type"], "reply");
    assert_eq!(reply["error"], "失败");
    assert!(reply.get("data").is_none());

    let data = json!({"content": [{"type": "text", "text": "好"}]});
    let reply: Value = serde_json::from_str(&reply_line(&id, Some(&data), None)).unwrap();
    assert_eq!(reply["data"], data);
    assert!(reply.get("error").is_none());

    let delta: Value = serde_json::from_str(&delta_line(&id, "你")).unwrap();
    assert_eq!(delta["type"], "delta");
    assert_eq!(delta["data"], "你");
    assert!(delta.get("sessionId").is_none());
}

// ---------------------------------------------------------------------------
// 路径定位
// ---------------------------------------------------------------------------

#[test]
fn packaged_layout_prefers_resources_agent_and_node() {
    let exe = Path::new(r"C:\Program Files\TooDesktop\TooDesktop.exe");
    let paths = SidecarPaths::for_build(exe, None);
    assert_eq!(
        paths.node,
        PathBuf::from(r"C:\Program Files\TooDesktop\resources\node\node.exe")
    );
    assert_eq!(
        paths.host,
        PathBuf::from(r"C:\Program Files\TooDesktop\resources\agent\agent-host.js")
    );
    // 扁平发行布局是第二候选。
    let flat = SidecarPaths::for_build(Path::new(r"D:\TooDesktop\TooDesktop.exe"), None);
    assert_eq!(
        flat.node,
        PathBuf::from(r"D:\TooDesktop\resources\node\node.exe")
    );
    assert_eq!(
        flat.host,
        PathBuf::from(r"D:\TooDesktop\resources\agent\agent-host.js")
    );
}

#[test]
fn dev_layout_points_at_repo_node_and_host() {
    // 假仓库：开发布局的两个文件真实存在时才胜出（`for_build` 优先选存在的候选）。
    let repo = tempfile::tempdir().unwrap();
    let repo_path = repo.path();
    std::fs::create_dir_all(repo_path.join(".runtime/node")).unwrap();
    std::fs::write(repo_path.join(".runtime/node/node.exe"), b"fake").unwrap();
    std::fs::create_dir_all(repo_path.join("out/main")).unwrap();
    std::fs::write(repo_path.join("out/main/agent-host.js"), b"// fake").unwrap();
    let exe = repo_path.join("apps/desktop-egui/target/debug/app.exe");
    let paths = SidecarPaths::for_build(&exe, Some(repo_path));
    assert_eq!(paths.node, repo_path.join(".runtime/node/node.exe"));
    assert_eq!(paths.host, repo_path.join("out/main/agent-host.js"));
    assert!(paths.available());
}

#[test]
fn agent_data_root_is_chat_root_agent() {
    let (dir, service) = service_with(
        FakeHost::new(true),
        Arc::new(UnconfiguredModel),
        CharacterPermission::Chat,
    );
    let workspace = service.workspace_dir("01234567-89ab-cdef-0123-456789abcdef");
    let expected = dir
        .path()
        .join("tuling")
        .join(AGENT_DIR)
        .join(WORKSPACES_DIR)
        .join("01234567-89ab-cdef-0123-456789abcdef");
    assert_eq!(workspace, expected);
    assert!(!service.status().running);
    assert_eq!(service.restart_count(), 0);
    drop(dir);
}

// ---------------------------------------------------------------------------
// 降级/零副作用
// ---------------------------------------------------------------------------

#[test]
fn missing_components_status_is_not_ready_without_spawn() {
    let host = FakeHost::new(false);
    let (dir, mut service) = service_with(
        host.clone(),
        Arc::new(UnconfiguredModel),
        CharacterPermission::Chat,
    );
    let status = service.status();
    assert!(!status.available);
    assert_eq!(status.detail, MSG_NOT_READY);
    assert!(!status.model_available);
    assert_eq!(host.starts(), 0, "status 不得 spawn");

    // 没有模型：发送不 spawn，显示上游「还不能聊天」文案。
    service.send("你好").unwrap();
    assert_eq!(host.starts(), 0);
    assert!(host.requests().is_empty());
    assert_eq!(service.state().error.as_deref(), Some(MSG_NO_MODEL));
    assert_eq!(service.state().phase, AgentPhase::Failed);
    assert_eq!(service.state().messages.len(), 1);
    assert_eq!(service.state().messages[0].text, "你好");
    drop(dir);
}

#[test]
fn no_model_short_circuits_even_when_sidecar_is_available() {
    let host = FakeHost::new(true);
    let (dir, mut service) = service_with(
        host.clone(),
        Arc::new(UnconfiguredModel),
        CharacterPermission::Full,
    );
    service.send("在吗").unwrap();
    assert_eq!(host.starts(), 0);
    assert_eq!(service.state().error.as_deref(), Some(MSG_NO_MODEL));
    drop(dir);
}

#[test]
fn missing_component_send_fails_with_status_text() {
    let host = FakeHost::new(false);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    let error = service.send("你好").unwrap_err();
    assert_eq!(error, MSG_NOT_READY);
    assert_eq!(host.starts(), 0);
    assert_eq!(service.state().error.as_deref(), Some(MSG_NOT_READY));
    drop(dir);
}

#[test]
fn send_rejects_empty_long_and_busy_messages() {
    let host = FakeHost::gated(true);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    assert!(service.send("  ").is_err());
    let long = "字".repeat(MAX_CHAT_CHARS + 1);
    assert!(service.send(&long).is_err());

    service.send("第一条").unwrap();
    assert_eq!(service.send("第二条").unwrap_err(), MSG_BUSY);
    host.release();
    let deadline = Instant::now() + Duration::from_secs(2);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut FakeDesktop::default());
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!service.state().busy);
    drop(dir);
}

// ---------------------------------------------------------------------------
// 流式回复 + history
// ---------------------------------------------------------------------------

#[test]
fn run_streams_text_and_merges_history() {
    let host = FakeHost::gated(true);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    service.send("你好").unwrap();
    assert!(service.state().busy);
    assert_eq!(service.state().phase, AgentPhase::Starting);
    // 后台线程异步 start/request：等 run 请求登记（不是断言线程时序）。
    let deadline = Instant::now() + Duration::from_secs(2);
    while host.requests().is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.starts(), 1);
    assert_eq!(host.requests()[0].0, RequestType::Run);

    host.push_event("text", json!("你"));
    host.push_event("text", json!("好"));
    service.pump(&mut FakeDesktop::default());
    assert_eq!(service.state().partial, "你好");
    assert_eq!(service.state().phase, AgentPhase::Streaming);

    host.set_run_reply(json!([
        {"id": "m1", "role": "user", "text": "你好", "timestamp": 1},
        {"id": "m2", "role": "assistant", "text": "你好呀！", "timestamp": 2},
    ]));
    host.release();
    let deadline = Instant::now() + Duration::from_secs(2);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut FakeDesktop::default());
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!service.state().busy);
    assert_eq!(service.state().phase, AgentPhase::Idle);
    assert!(service.state().partial.is_empty());
    assert_eq!(service.state().messages.len(), 2);
    assert_eq!(service.state().messages[1].text, "你好呀！");
    drop(dir);
}

#[test]
fn host_error_finishes_run_with_upstream_text() {
    let host = FakeHost::gated(true);
    host.set_run_error(SidecarError::new(SidecarErrorKind::Host, "模型不可用"));
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    service.send("你好").unwrap();
    host.release();
    let deadline = Instant::now() + Duration::from_secs(2);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut FakeDesktop::default());
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(service.state().phase, AgentPhase::Idle);
    assert_eq!(service.state().error.as_deref(), Some("模型不可用"));
    assert_eq!(service.restart_count(), 0);
    drop(dir);
}

// ---------------------------------------------------------------------------
// 工具分发 / 确认门
// ---------------------------------------------------------------------------

fn run_ready(host: &Arc<FakeHost>, service: &mut AgentService, desktop: &mut FakeDesktop) {
    service.send("帮我换个壁纸").unwrap();
    // 等 run 请求登记（后台线程 start/request）。
    let deadline = Instant::now() + Duration::from_secs(2);
    while host.requests().is_empty() && Instant::now() < deadline {
        service.pump(desktop);
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!host.requests().is_empty(), "run 请求没有登记");
}

#[test]
fn full_permission_dispatches_tools_and_replies() {
    let host = FakeHost::gated(true);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    run_ready(&host, &mut service, &mut desktop);

    let tool_id = Uuid::new_v4().to_string();
    host.push_message(HostMessage {
        v: 1,
        id: tool_id.clone(),
        task_id: Some(Uuid::new_v4().to_string()),
        session_id: Some(Uuid::new_v4().to_string()),
        kind: "tool".to_string(),
        data: Some(json!({
            "toolCallId": "call-1",
            "name": "wallpaper_apply",
            "args": {
                "assetId": Uuid::new_v4().to_string(),
                "displayId": "primary",
                "scope": "display",
                "fit": "cover"
            }
        })),
        error: None,
    });
    service.pump(&mut desktop);
    assert!(desktop.called("wallpaper"));
    assert_eq!(service.state().tool_status.as_deref(), Some("已放到桌面"));
    let replies = host.replies();
    let (id, data, error) = replies.last().expect("工具必须有回复");
    assert_eq!(id, &tool_id);
    assert!(error.is_none());
    let data = data.as_ref().unwrap();
    assert_eq!(data["content"][0]["type"], "text");
    assert!(data["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("桌面壁纸已更新"));
    assert_eq!(data["details"]["kind"], "wallpaper");

    // 桌面状态工具。
    host.push_event(
        "tool",
        json!({"toolCallId": "call-2", "name": "desktop_status", "args": {}}),
    );
    service.pump(&mut desktop);
    assert!(desktop.called("status"));

    // 参数非法 → 回错误，不执行。
    host.push_event("tool", json!({
        "toolCallId": "call-3", "name": "wallpaper_apply",
        "args": {"assetId": "not-a-uuid", "displayId": "primary", "scope": "display", "fit": "cover"}
    }));
    service.pump(&mut desktop);
    let (_, _, error) = host.replies().last().unwrap().clone();
    assert!(error.unwrap().contains("UUID"));

    host.release();
    drop(dir);
}

#[test]
fn tool_not_in_run_tools_is_rejected() {
    let host = FakeHost::gated(true);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Chat);
    let mut desktop = FakeDesktop::default();
    run_ready(&host, &mut service, &mut desktop);
    host.push_event(
        "tool",
        json!({"toolCallId": "c", "name": "powershell", "args": {"command": "dir"}}),
    );
    service.pump(&mut desktop);
    let (_, _, error) = host.replies().last().unwrap().clone();
    assert_eq!(error.as_deref(), Some(MSG_TOOL_DISABLED));
    assert!(!desktop.called("status"));
    host.release();
    drop(dir);
}

#[test]
fn confirm_mode_asks_then_denial_is_a_normal_result() {
    let host = FakeHost::gated(true);
    let (dir, mut service) = service_with(
        host.clone(),
        FakeModel::ready(),
        CharacterPermission::Confirm,
    );
    let mut desktop = FakeDesktop::default();
    run_ready(&host, &mut service, &mut desktop);

    let tool_id = Uuid::new_v4().to_string();
    host.push_message(HostMessage {
        v: 1,
        id: tool_id.clone(),
        task_id: None,
        session_id: None,
        kind: "tool".to_string(),
        data: Some(json!({
            "toolCallId": "c1",
            "name": "wallpaper_apply",
            "args": {
                "assetId": Uuid::new_v4().to_string(),
                "displayId": "primary",
                "scope": "display",
                "fit": "cover"
            }
        })),
        error: None,
    });
    service.pump(&mut desktop);
    let confirm = service.state().confirm.clone().expect("应等待确认");
    assert_eq!(confirm.label, "更换桌面壁纸");
    assert_eq!(service.state().phase, AgentPhase::Confirming);
    assert!(host.replies().is_empty(), "确认前不能回工具结果");
    assert!(!desktop.called("wallpaper"));

    assert!(service.answer_confirm(false, &mut desktop));
    assert!(service.state().confirm.is_none());
    assert!(!desktop.called("wallpaper"), "拒绝后不得执行");
    let (id, data, error) = host.replies().pop().expect("拒绝也要回结果");
    assert_eq!(id, tool_id);
    assert!(error.is_none());
    assert_eq!(data.unwrap()["content"][0]["text"], MSG_DENIED);

    host.release();
    drop(dir);
}

#[test]
fn confirm_mode_allow_executes_and_replies() {
    let host = FakeHost::gated(true);
    let (dir, mut service) = service_with(
        host.clone(),
        FakeModel::ready(),
        CharacterPermission::Confirm,
    );
    let mut desktop = FakeDesktop::default();
    run_ready(&host, &mut service, &mut desktop);

    host.push_event(
        "tool",
        json!({
            "toolCallId": "c1",
            "name": "wallpaper_apply",
            "args": {
                "assetId": Uuid::new_v4().to_string(),
                "displayId": "primary",
                "scope": "duplicate",
                "fit": "contain"
            }
        }),
    );
    service.pump(&mut desktop);
    assert!(service.state().confirm.is_some());
    assert!(service.answer_confirm(true, &mut desktop));
    assert!(desktop.called("wallpaper"));
    let data = host.replies().pop().unwrap().1.unwrap();
    assert_eq!(data["details"]["scope"], "duplicate");
    host.release();
    drop(dir);
}

#[test]
fn non_acting_tools_skip_confirmation() {
    let host = FakeHost::gated(true);
    let (dir, mut service) = service_with(
        host.clone(),
        FakeModel::ready(),
        CharacterPermission::Confirm,
    );
    let mut desktop = FakeDesktop::default();
    run_ready(&host, &mut service, &mut desktop);
    host.push_event(
        "tool",
        json!({"toolCallId": "c", "name": "desktop_status", "args": {}}),
    );
    service.pump(&mut desktop);
    assert!(service.state().confirm.is_none());
    assert!(desktop.called("status"));
    host.release();
    drop(dir);
}

#[test]
fn tool_failure_is_reported_back_to_host() {
    let host = FakeHost::gated(true);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    let mut desktop = FakeDesktop {
        fail: true,
        ..FakeDesktop::default()
    };
    run_ready(&host, &mut service, &mut desktop);
    host.push_event(
        "tool",
        json!({"toolCallId": "c", "name": "desktop_status", "args": {}}),
    );
    service.pump(&mut desktop);
    let (_, _, error) = host.replies().last().unwrap().clone();
    assert_eq!(error.as_deref(), Some(MSG_NO_DESKTOP));
    assert!(service.state().error.as_deref().unwrap().contains("不可用"));
    host.release();
    drop(dir);
}

// ---------------------------------------------------------------------------
// 模型 RPC（后台 worker：非阻塞 / 增量逐帧 / 取消 / 退出）
// ---------------------------------------------------------------------------

fn model_message(id: &str) -> HostMessage {
    HostMessage {
        v: 1,
        id: id.to_string(),
        task_id: None,
        session_id: None,
        kind: "model".to_string(),
        data: Some(json!({"messages": [], "tools": [], "maxTokens": 16})),
        error: None,
    }
}

fn model_cancel_message(id: &str) -> HostMessage {
    HostMessage {
        v: 1,
        id: id.to_string(),
        task_id: None,
        session_id: None,
        kind: "model-cancel".to_string(),
        data: None,
        error: None,
    }
}

#[test]
fn model_rpc_streams_deltas_and_replies() {
    let host = FakeHost::gated(true);
    let model = Arc::new(FakeModel {
        available: true,
        deltas: vec!["你".into(), "好".into()],
        reply: json!({"text": "你好", "calls": [], "inputTokens": 2, "outputTokens": 2}),
        error: None,
    });
    let (dir, mut service) = service_with(host.clone(), model, CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    service.send("你好").unwrap();
    let model_id = Uuid::new_v4().to_string();
    host.push_message(model_message(&model_id));
    // 后台 worker：泵到回复出现为止（每帧只收已到达的增量）。
    assert!(
        pump_until(
            &mut service,
            &mut desktop,
            &host,
            Duration::from_secs(2),
            |host| { !host.replies().is_empty() }
        ),
        "模型回复必须通过 pump 返回"
    );
    assert_eq!(
        host.deltas(),
        vec![
            (model_id.clone(), "你".to_string()),
            (model_id.clone(), "好".to_string())
        ]
    );
    let replies = host.replies();
    assert_eq!(replies.len(), 1, "只回复一次");
    let (id, data, error) = replies[0].clone();
    assert_eq!(id, model_id);
    assert!(error.is_none());
    assert_eq!(data.unwrap()["text"], "你好");
    host.release();
    drop(dir);
}

#[test]
fn model_bridge_failure_releases_host_wait() {
    let host = FakeHost::gated(true);
    let model = Arc::new(FakeModel {
        available: true,
        deltas: Vec::new(),
        reply: Value::Null,
        error: Some("在线模型的 Key 不对或已失效，请在“设置 → 运行方式”里重新填写。".into()),
    });
    let (dir, mut service) = service_with(host.clone(), model, CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    service.send("你好").unwrap();
    host.push_event(
        "model",
        json!({"messages": [], "tools": [], "maxTokens": 16}),
    );
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(2),
        |host| !host.replies().is_empty()
    ));
    let replies = host.replies();
    assert_eq!(replies.len(), 1);
    let (_, _, error) = replies[0].clone();
    assert!(error.unwrap().contains("Key 不对"));
    assert!(service
        .state()
        .error
        .as_deref()
        .unwrap()
        .contains("Key 不对"));
    host.release();
    drop(dir);
}

#[test]
fn model_rpc_pump_is_non_blocking_and_streams_per_frame() {
    let host = FakeHost::gated(true);
    let model = SlowModel::new(&["甲", "乙", "丙"], Duration::from_millis(60), true);
    let (dir, mut service) = service_with(host.clone(), model.clone(), CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();

    // A：旧同步路径——`handle_model` 在 UI 线程直接调 `chat`，时长 = 整段生成。
    let a_started = Instant::now();
    let mut direct = Vec::new();
    model
        .chat(
            &json!({"messages": [], "tools": [], "maxTokens": 16}),
            &mut |text| direct.push(text.to_string()),
        )
        .unwrap();
    let a = a_started.elapsed();
    assert_eq!(direct, vec!["甲", "乙", "丙"]);

    // B：新异步路径——`pump` 只入队/收事件，首帧不等待生成。
    service.send("你好").unwrap();
    let model_id = Uuid::new_v4().to_string();
    host.push_message(model_message(&model_id));
    let b_started = Instant::now();
    service.pump(&mut desktop);
    let b = b_started.elapsed();
    assert!(host.replies().is_empty(), "首帧不应已有模型回复");

    // 增量逐帧到达：泵到最终回复出现。
    let mut frames = 0;
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(3),
        |host| {
            frames += 1;
            !host.replies().is_empty()
        }
    ));
    let deltas: Vec<String> = host.deltas().into_iter().map(|(_, text)| text).collect();
    assert_eq!(deltas, vec!["甲", "乙", "丙"]);
    assert_eq!(host.replies().len(), 1);
    eprintln!("[A/B] A(旧同步 chat)={a:?}; B(新 pump 首帧)={b:?}; pump 帧数={frames}");
    assert!(
        a >= Duration::from_millis(120),
        "A（旧同步路径）应阻塞整段生成：{a:?}"
    );
    assert!(b * 2 < a, "B（新 pump 首帧）应远小于 A：B={b:?} A={a:?}");
    host.release();
    drop(dir);
}

#[test]
fn user_cancel_stops_model_worker_and_replies_cancel_once() {
    let host = FakeHost::gated(true);
    let model = SlowModel::new(&["慢", "更慢", "结束"], Duration::from_millis(80), true);
    let (dir, mut service) = service_with(host.clone(), model.clone(), CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    service.send("你好").unwrap();
    let model_id = Uuid::new_v4().to_string();
    host.push_message(model_message(&model_id));
    // 等第一段 delta：确认 worker 真的在执行（而不是还在排队）。
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(2),
        |host| !host.deltas().is_empty()
    ));

    service.cancel();
    assert_eq!(host.cancelled().len(), 1, "先停 run");
    let cancel_started = Instant::now();
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(2),
        |host| !host.replies().is_empty()
    ));
    assert!(
        cancel_started.elapsed() < Duration::from_secs(1),
        "取消不得等整段生成：{:?}",
        cancel_started.elapsed()
    );
    let replies = host.replies();
    assert_eq!(replies.len(), 1, "取消只回复一次");
    assert_eq!(replies[0].2.as_deref(), Some(MSG_MODEL_CANCELLED));
    assert!(replies[0].1.is_none());

    // 完成/取消竞态：后续 worker 事件不得再回复。
    for _ in 0..40 {
        service.pump(&mut desktop);
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.replies().len(), 1, "不得重复回复");
    host.release();
    drop(dir);
}

#[test]
fn host_model_cancel_is_forwarded_and_replies_once() {
    let host = FakeHost::gated(true);
    let model = SlowModel::new(&["一", "二", "三"], Duration::from_millis(80), true);
    let (dir, mut service) = service_with(host.clone(), model, CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    service.send("你好").unwrap();
    let model_id = Uuid::new_v4().to_string();
    host.push_message(model_message(&model_id));
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(2),
        |host| !host.deltas().is_empty()
    ));

    host.push_message(model_cancel_message(&model_id));
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(2),
        |host| !host.replies().is_empty()
    ));
    let replies = host.replies();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].2.as_deref(), Some(MSG_MODEL_CANCELLED));

    // 宿主重复发 model-cancel：已完成/已取消的请求不再回复。
    host.push_message(model_cancel_message(&model_id));
    for _ in 0..40 {
        service.pump(&mut desktop);
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.replies().len(), 1, "取消不得重复回复");
    host.release();
    drop(dir);
}

#[test]
fn late_model_cancel_after_completion_does_not_reply_twice() {
    let host = FakeHost::gated(true);
    let model = FakeModel::ready();
    let (dir, mut service) = service_with(host.clone(), model, CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    service.send("你好").unwrap();
    let model_id = Uuid::new_v4().to_string();
    host.push_message(model_message(&model_id));
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(2),
        |host| !host.replies().is_empty()
    ));
    assert!(host.replies()[0].2.is_none(), "先完成：回复成功结果");

    // 完成之后才到的 model-cancel：按完成收敛，不再回第二条。
    host.push_message(model_cancel_message(&model_id));
    for _ in 0..40 {
        service.pump(&mut desktop);
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.replies().len(), 1, "完成后的取消不得重复回复");
    host.release();
    drop(dir);
}

#[test]
fn close_stops_model_worker_within_two_seconds() {
    let host = FakeHost::gated(true);
    // 2.6 s 且不检查 abort：第一次有界等待（2 s）应超时返回，不能等整段生成。
    let model = SlowModel::new(&["卡"], Duration::from_millis(2_600), false);
    let (dir, mut service) = service_with(host.clone(), model.clone(), CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    service.send("你好").unwrap();
    let model_id = Uuid::new_v4().to_string();
    host.push_message(model_message(&model_id));
    assert!(pump_until(
        &mut service,
        &mut desktop,
        &host,
        Duration::from_secs(2),
        |_| model.started()
    ));

    let started = Instant::now();
    service.close();
    let elapsed = started.elapsed();
    eprintln!("[worker-exit] close elapsed={elapsed:?}");
    assert!(
        elapsed >= Duration::from_millis(1_500) && elapsed < Duration::from_secs(3),
        "模型 worker 退出应有界（2 s）：{elapsed:?}"
    );
    host.release();
    drop(dir);
}

// ---------------------------------------------------------------------------
// 取消 / 崩溃重启
// ---------------------------------------------------------------------------

#[test]
fn request_timeout_is_surfaced_without_restart() {
    let host = FakeHost::gated(true);
    host.set_run_error(SidecarError::new(
        SidecarErrorKind::Timeout,
        "助手请求超时（run）",
    ));
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    service.send("你好").unwrap();
    host.release();
    let deadline = Instant::now() + Duration::from_secs(2);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut FakeDesktop::default());
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(service.state().phase, AgentPhase::Idle);
    assert_eq!(
        service.state().error.as_deref(),
        Some("助手请求超时（run）")
    );
    assert_eq!(service.restart_count(), 0, "超时不是崩溃，不重启");
    drop(dir);
}

#[test]
fn cancel_sends_cancel_and_ends_run() {
    let host = FakeHost::gated(true);
    host.set_run_error(SidecarError::new(SidecarErrorKind::Host, "助手任务已取消"));
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    run_ready(&host, &mut service, &mut desktop);
    service.cancel();
    assert_eq!(service.state().phase, AgentPhase::Cancelling);
    assert_eq!(service.state().notice.as_deref(), Some(MSG_CANCELLING));
    let cancelled = host.cancelled();
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0].0, service.session_id().unwrap());

    host.release();
    let deadline = Instant::now() + Duration::from_secs(2);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut desktop);
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(service.state().phase, AgentPhase::Idle);
    assert_eq!(service.state().notice.as_deref(), Some(MSG_CANCELLED));
    drop(dir);
}

#[test]
fn crash_restart_is_limited_and_does_not_replay() {
    let host = FakeHost::new(true);
    host.set_start_error(SidecarError::new(
        SidecarErrorKind::Exited,
        "助手进程意外退出，请复制诊断",
    ));
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    for expected in 1..=MAX_RESTARTS {
        service.send("再来一次").unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while service.state().busy && Instant::now() < deadline {
            service.pump(&mut desktop);
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(service.restart_count(), expected);
        let notice = service.state().notice.as_deref().unwrap_or("");
        assert!(
            notice.contains(&format!("{expected}/{MAX_RESTARTS}")),
            "notice={notice}"
        );
        assert_eq!(host.starts(), expected, "每次发送只重启一次");
        assert!(host.requests().is_empty(), "start 失败时不得重放 run");
    }
    service.send("第四次").unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut desktop);
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(service.restart_count(), MAX_RESTARTS + 1);
    assert_eq!(
        service.state().error.as_deref(),
        Some(MSG_RESTART_EXHAUSTED)
    );
    drop(dir);
}

// ---------------------------------------------------------------------------
// 会话成果文件
// ---------------------------------------------------------------------------

#[test]
fn files_vault_round_trip_and_versions() {
    let dir = tempfile::tempdir().unwrap();
    let files = AgentFiles::new(dir.path().join("files"));
    let session = Uuid::new_v4().to_string();
    assert!(files.list(&session).unwrap().is_empty());

    let first = files
        .write(&session, "项目总结.md", "# 第一版", None)
        .unwrap();
    assert_eq!(first.revision, 1);
    let second = files
        .write(&session, "项目总结.md", "# 第二版", Some(&first.id))
        .unwrap();
    assert_eq!(second.revision, 2);
    assert_eq!(second.previous_id.as_deref(), Some(first.id.as_str()));
    let list = files.list(&session).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id, second.id, "最新的在前");

    let (file, text) = files.read(&session, &second.id).unwrap();
    assert_eq!(file.name, "项目总结.md");
    assert_eq!(text, "# 第二版");

    // 同一毫秒内的连续写入也必须「最新的在前」（CI 快速机器上的回归）。
    let mut latest = second.id.clone();
    for index in 3..=6 {
        let next = files
            .write(
                &session,
                "项目总结.md",
                &format!("# 第 {index} 版"),
                Some(&latest),
            )
            .unwrap();
        assert_eq!(next.revision, index as u32);
        latest = next.id.clone();
        let listed = files.list(&session).unwrap();
        assert_eq!(listed[0].id, latest, "最新的在前（第 {index} 版）");
    }

    // 版本只能改同名成果。
    assert!(files
        .write(&session, "别的.md", "x", Some(&first.id))
        .is_err());
    // 路径分隔符拒绝。
    assert!(files.write(&session, "../逃逸.md", "x", None).is_err());
    assert!(files.write(&session, "空.md", "", None).is_err());
}

#[test]
fn file_tool_dispatches_when_enabled_in_run_tools() {
    let host = FakeHost::gated(true);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    // 聊天页工具清单不含 file_write（上游 tuling tools()），但执行层支持：
    // 直接注入 run_tools 以验证会话成果工具的真实读写。
    service.run_tools = vec![
        "file_write".to_string(),
        "file_read".to_string(),
        "files_list".to_string(),
    ];
    service.session_id = Some(Uuid::new_v4().to_string());
    let mut desktop = FakeDesktop::default();
    host.push_event(
        "tool",
        json!({"toolCallId": "c", "name": "file_write", "args": {"name": "你好.txt", "text": "正文"}}),
    );
    service.pump(&mut desktop);
    let data = host.replies().pop().unwrap().1.unwrap();
    let id = data["details"]["files"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(data["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("已保存真实文件"));

    host.push_event(
        "tool",
        json!({"toolCallId": "c2", "name": "file_read", "args": {"fileId": id}}),
    );
    service.pump(&mut desktop);
    let data = host.replies().pop().unwrap().1.unwrap();
    assert_eq!(data["details"]["excerpt"], "正文");

    host.push_event(
        "tool",
        json!({"toolCallId": "c3", "name": "files_list", "args": {}}),
    );
    service.pump(&mut desktop);
    let data = host.replies().pop().unwrap().1.unwrap();
    assert_eq!(data["details"]["files"].as_array().unwrap().len(), 1);
    drop(dir);
}

#[test]
fn native_tool_requests_are_forwarded_to_host() {
    let host = FakeHost::gated(true);
    let (dir, mut service) =
        service_with(host.clone(), FakeModel::ready(), CharacterPermission::Full);
    let mut desktop = FakeDesktop::default();
    run_ready(&host, &mut service, &mut desktop);
    host.push_event(
        "tool",
        json!({"toolCallId": "c", "name": "powershell", "args": {"command": "Get-Date"}}),
    );
    service.pump(&mut desktop);
    let requests = host.requests();
    assert_eq!(requests.len(), 2, "run + native-tool");
    assert_eq!(requests[1].0, RequestType::NativeTool);
    assert_eq!(requests[1].1.as_ref().unwrap()["name"], "powershell");
    let data = host.replies().pop().unwrap().1.unwrap();
    assert_eq!(data["content"][0]["text"], "工具已完成");
    host.release();
    drop(dir);
}

// ---------------------------------------------------------------------------
// 路径/状态辅助
// ---------------------------------------------------------------------------

#[test]
fn permission_from_prefs_defaults_to_chat() {
    assert_eq!(
        permission_from_prefs(None),
        CharacterPermission::Chat,
        "本地模式/没有设置时是只聊天"
    );
    let mut prefs = CharacterPrefs::default();
    prefs.permission = Some(CharacterPermission::Confirm);
    assert_eq!(
        permission_from_prefs(Some(&prefs)),
        CharacterPermission::Confirm
    );
}

#[test]
fn status_reports_paths_and_model_availability() {
    let host = FakeHost::new(true);
    let (dir, service) = service_with(host, FakeModel::ready(), CharacterPermission::Full);
    let status = service.status();
    assert!(status.available);
    assert_eq!(status.detail, MSG_READY);
    assert!(status.model_available);
    assert!(status.node_path.ends_with("node.exe"));
    assert!(status.host_path.ends_with("agent-host.js"));
    assert_eq!(status.permission, CharacterPermission::Full);
    drop(dir);
}

#[test]
fn summary_and_labels_cover_desktop_tools() {
    let cases: HashMap<&str, &str> = [
        ("game_launch", "启动游戏"),
        ("play_action", "做动作"),
        ("desktop_status", "查看桌面状态"),
        ("assets_search", "查找本地素材"),
        ("generation_status", "查看生成任务"),
        ("read", "读取文件"),
        ("write", "写入文件"),
        ("edit", "编辑文件"),
        ("powershell", "运行 PowerShell"),
    ]
    .into_iter()
    .collect();
    for (tool, label) in cases {
        assert_eq!(tool_label(tool), label, "{tool} 的 label");
        assert!(!tool_done_text(tool).is_empty());
    }
    assert_eq!(
        tool_summary("powershell", &json!({"command": "Get-Date"})),
        "Get-Date"
    );
    assert_eq!(
        tool_summary("assets_search", &json!({"query": ""})),
        "最近的图片与视频"
    );
    assert_eq!(
        assignments_sample(),
        WallpaperLayout::PerDisplay,
        "壁纸 scope 复用的是真实契约枚举"
    );
}

fn assignments_sample() -> WallpaperLayout {
    desktop::scope_layout("display").unwrap()
}

/// `Settings` 参与构造以确认桌面模块与 Store 契约同源（编译期守卫）。
#[allow(dead_code)]
fn settings_contract_guard(settings: &Settings) -> WallpaperLayout {
    settings.wallpaper_layout
}

// ---------------------------------------------------------------------------
// 临时目录（不引入外部依赖）
// ---------------------------------------------------------------------------

mod tempfile {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn tempdir() -> std::io::Result<TempDir> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "p8-agent-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(TempDir(dir))
    }
}
