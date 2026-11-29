//! P8 集成：助手执行服务的**真实 Node 链路**。
//!
//! 默认 `cargo test` 只跑不 spawn 的用例（`discover_status_never_spawns`）。
//! 真实链路是 `#[ignore]`：
//! - `real_node_host_streams_text_and_tool_round_trip`：用 `.runtime/node/node.exe` 起一个
//!   最小 libuv IPC 宿主，完成 ready 握手 → `run` → `text` 流式事件 → `tool` RPC →
//!   工具结果回传 → history 回复。**不需要模型/Pi 依赖树**；
//! - `real_pi_host_reports_no_model`：真实 `out/main/agent-host.js`；缺 Pi 依赖时打印跳过。
//!
//! 本机曾出现本机安全软件拦截测试二进制：本文件不新增外部进程 hook，真实用例可单独重跑。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use too_desktop_egui::logic::agent_service::{
    AgentService, DesktopPort, ModelBridge, ToolOutcome, UnconfiguredModel, MSG_NO_MODEL,
};
use too_desktop_egui::logic::characters::CharacterPermission;
use too_desktop_egui::logic::sidecar::{
    NoopSidecarObserver, SidecarClient, SidecarOptions, SidecarPaths,
};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p8-it-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Default)]
struct RecordingDesktop {
    calls: Vec<&'static str>,
}

impl DesktopPort for RecordingDesktop {
    fn status(&mut self) -> Result<ToolOutcome, String> {
        self.calls.push("status");
        Ok(ToolOutcome::new(
            "{\"displays\":[{\"id\":\"primary\",\"name\":\"主屏\"}]}",
            json!({
                "kind": "desktop",
                "displays": [{ "id": "primary", "name": "主屏", "primary": true }],
                "status": "真实链路测试桌面"
            }),
        ))
    }

    fn assets_search(&mut self, query: &str) -> Result<ToolOutcome, String> {
        self.calls.push("assets");
        Ok(ToolOutcome::new(
            "[]",
            json!({ "kind": "assets", "query": query, "total": 0, "assets": [] }),
        ))
    }

    fn wallpaper_apply(
        &mut self,
        _asset_id: &str,
        _display_id: &str,
        _scope: &str,
        _fit: &str,
    ) -> Result<ToolOutcome, String> {
        self.calls.push("wallpaper");
        Err("真实链路不执行壁纸".to_string())
    }

    fn generation_status(&mut self) -> Result<ToolOutcome, String> {
        self.calls.push("generation");
        Ok(ToolOutcome::new(
            "最近的视频任务：没有正在进行的任务。",
            json!({ "kind": "generation", "jobs": [] }),
        ))
    }
}

/// 允许启动（`available = true`）但模型不可用的桥：用于真实 Pi 宿主的「无模型」降级验证。
struct NoModelBridge;

impl ModelBridge for NoModelBridge {
    fn available(&self) -> bool {
        true
    }

    fn chat(&self, _request: &Value, _delta: &mut dyn FnMut(&str)) -> Result<Value, String> {
        Err(MSG_NO_MODEL.to_string())
    }
}

/// 最小 Node IPC 宿主（与 `host.ts` 的消息形状一致）：ready → text 流 → tool RPC → history。
const MINIMAL_HOST: &str = r#"
const { randomUUID } = require('node:crypto')
const send = message => { if (process.connected) process.send(message) }
send({ v: 1, id: randomUUID(), type: 'ready', data: { node: process.versions.node, pi: '0.85.1' } })
let pending
process.on('message', message => {
  if (!message || typeof message !== 'object') return
  if (message.type === 'cancel') { send({ v: 1, id: message.id, type: 'reply' }); return }
  if (message.type === 'run' && !pending) {
    pending = { request: message, toolId: randomUUID() }
    for (const delta of ['你', '好']) send({ v: 1, id: randomUUID(), taskId: message.taskId, sessionId: message.sessionId, type: 'text', data: delta })
    send({ v: 1, id: pending.toolId, taskId: message.taskId, sessionId: message.sessionId, type: 'tool', data: { toolCallId: 'call-1', name: 'desktop_status', args: {} } })
    return
  }
  if (pending && message.type === 'reply' && message.id === pending.toolId) {
    const text = message.data && Array.isArray(message.data.content) ? message.data.content.filter(block => block.type === 'text').map(block => block.text).join('\n') : ''
    const history = [
      { id: 'u1', role: 'user', text: '你好', timestamp: Date.now() },
      { id: 'a1', role: 'assistant', text: '你好呀！工具回执：' + text, timestamp: Date.now() }
    ]
    if (message.error) send({ v: 1, id: pending.request.id, type: 'reply', error: message.error, data: history })
    else send({ v: 1, id: pending.request.id, type: 'reply', data: history })
    pending = null
  }
})
process.on('disconnect', () => process.exit(0))
"#;

#[test]
fn discover_status_never_spawns() {
    let dir = temp_dir("discover");
    let chat_root = dir.join("tuling");
    let service = AgentService::discover(
        &chat_root,
        SidecarOptions::default(),
        Arc::new(UnconfiguredModel),
        Arc::new(NoopSidecarObserver),
        CharacterPermission::Chat,
    );
    let status = service.status();
    // 只读路径解析：不运行进程、不创建聊天目录。
    assert!(!status.running);
    assert!(status.pid.is_none());
    assert_eq!(status.node_path.ends_with("node.exe"), true);
    assert!(!chat_root.exists(), "status/discover 不得创建聊天目录");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "真实 Node IPC 宿主；需要 .runtime/node/node.exe（缺失自动跳过）"]
fn real_node_host_streams_text_and_tool_round_trip() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let node = repo.join(".runtime/node/node.exe");
    if !node.is_file() {
        eprintln!("跳过：缺少 {}", node.display());
        return;
    }
    let dir = temp_dir("node-run");
    let host = dir.join("minimal-agent-host.cjs");
    std::fs::write(&host, MINIMAL_HOST).unwrap();
    let chat_root = dir.join("tuling");
    let sidecar_root = chat_root.join("agent");
    let paths = SidecarPaths::new(&node, &host);
    let observer = Arc::new(NoopSidecarObserver);
    let client = Arc::new(SidecarClient::new(
        paths,
        &sidecar_root,
        SidecarOptions {
            startup_timeout: Duration::from_secs(30),
            request_timeout: Duration::from_secs(30),
            close_grace: Duration::from_secs(5),
        },
        observer.clone(),
    ));
    struct SpawnModel;
    impl ModelBridge for SpawnModel {
        fn available(&self) -> bool {
            true
        }
        fn chat(&self, _request: &Value, _delta: &mut dyn FnMut(&str)) -> Result<Value, String> {
            Ok(
                json!({"text": "（最小宿主不走模型）", "calls": [], "inputTokens": 1, "outputTokens": 1}),
            )
        }
    }
    let mut service = AgentService::with_host(
        client.clone(),
        &chat_root,
        Arc::new(SpawnModel),
        observer,
        CharacterPermission::Full,
    );
    let mut desktop = RecordingDesktop::default();
    service.send("你好").expect("发送");
    let deadline = Instant::now() + Duration::from_secs(30);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut desktop);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!service.state().busy, "真实链路 30 s 未完成");
    let status = service.status();
    assert!(status.available);
    assert!(status.running);
    assert!(status.pid.unwrap_or(0) > 0);
    assert!(desktop.calls.contains(&"status"), "工具没有分发到桌面端口");
    let messages = &service.state().messages;
    assert!(
        messages
            .iter()
            .any(|message| message.text.contains("工具回执")),
        "没有收到最终 history：{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.text.contains("工具回执") && message.text.contains("primary")),
        "工具结果没有回传宿主：{messages:?}"
    );
    assert!(service.state().partial.is_empty());
    service.close();
    let deadline = Instant::now() + Duration::from_secs(10);
    while service.status().running && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!service.status().running, "宿主没有关闭");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "真实 Pi 宿主；需要 .runtime/node、out/main/agent-host.js 与 Pi 依赖树（缺失自动跳过）"]
fn real_pi_host_reports_no_model() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let node = repo.join(".runtime/node/node.exe");
    let host = repo.join("out/main/agent-host.js");
    if !node.is_file() || !host.is_file() {
        eprintln!("跳过：缺少 {} 或 {}", node.display(), host.display());
        return;
    }
    if let Err(error) = pi_dependencies_ready(&node, &repo) {
        eprintln!("跳过：Pi 依赖树不可导入（{error}），先运行 pnpm install / agent:prepare");
        return;
    }
    let dir = temp_dir("pi");
    let chat_root = dir.join("tuling");
    let observer = Arc::new(NoopSidecarObserver);
    let client = Arc::new(SidecarClient::new(
        SidecarPaths::new(&node, &host),
        chat_root.join("agent"),
        SidecarOptions {
            startup_timeout: Duration::from_secs(60),
            request_timeout: Duration::from_secs(120),
            close_grace: Duration::from_secs(5),
        },
        observer.clone(),
    ));
    let mut service = AgentService::with_host(
        client,
        &chat_root,
        Arc::new(NoModelBridge),
        observer,
        CharacterPermission::Full,
    );
    let mut desktop = RecordingDesktop::default();
    service.send("你好").expect("发送");
    let deadline = Instant::now() + Duration::from_secs(180);
    while service.state().busy && Instant::now() < deadline {
        service.pump(&mut desktop);
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!service.state().busy, "真实 Pi 宿主 180 s 未完成");
    let error = service.state().error.clone().unwrap_or_default();
    assert!(
        error.contains("还没有放好对话模型"),
        "无模型时应显示上游文案，实际：{error:?}"
    );
    service.close();
    let _ = std::fs::remove_dir_all(dir);
}

fn pi_dependencies_ready(node: &Path, repo: &Path) -> Result<(), String> {
    let output = std::process::Command::new(node)
        .current_dir(repo)
        .arg("--input-type=module")
        .arg("--eval")
        .arg("import('@earendil-works/pi-coding-agent').then(()=>process.exit(0),e=>{console.error(e&&(e.code||e.message));process.exit(3)})")
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(stderr
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("依赖导入失败")
        .to_string())
}
