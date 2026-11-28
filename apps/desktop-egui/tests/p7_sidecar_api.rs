//! P7 集成：`Application` 命令接线（api.start/status、assistant.status、diagnostics.*）
//! + 真实本机 HTTP API 客户端（同进程 listener，不 spawn 外部进程）。
//!
//! 真实 Pi 宿主链路是 `#[ignore]`（需要 `.runtime/node` 与 `out/main/agent-host.js`）。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use too_desktop_egui::logic::api::{ApiOptions, ApiTokenFile, LocalApi};
use too_desktop_egui::logic::desktop::Application;
use too_desktop_egui::logic::diagnostics::DiagnosticLevel;
use too_desktop_egui::logic::sidecar::{
    RequestType, SidecarClient, SidecarObserver, SidecarOptions, SidecarPaths,
};
use too_desktop_egui::logic::store::StoreOptions;
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p7-it-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open_app(dir: &Path) -> Application {
    Application::open_with(dir, StoreOptions::primary())
        .unwrap()
        .with_api_options(ApiOptions {
            read_timeout: Duration::from_secs(2),
            dedupe_window: Duration::from_secs(60),
            max_seen: 10_000,
            command_timeout: Duration::from_secs(5),
            ..ApiOptions::default()
        })
}

fn ok(reply: too_desktop_egui::logic::desktop::Reply) -> Value {
    assert!(reply.ok, "命令失败：{reply:?}");
    reply.data.unwrap_or(Value::Null)
}

fn http_raw(port: u16, raw: Vec<u8>) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let _ = stream.write_all(&raw);
    let _ = stream.flush();
    let mut response = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => response.extend_from_slice(&chunk[..read]),
            Err(error)
                if error.kind() == std::io::ErrorKind::ConnectionReset
                    || error.kind() == std::io::ErrorKind::ConnectionAborted =>
            {
                break
            }
            Err(error) => panic!("读取 HTTP 响应失败：{error}"),
        }
    }
    let text = String::from_utf8_lossy(&response);
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP 响应不完整");
    let status = head
        .lines()
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    (
        status,
        serde_json::from_str(body).unwrap_or_else(|_| panic!("响应不是 JSON：{body}")),
    )
}

/// 真实 listener + `Application::api_pump` 驱动。
fn http(app: &mut Application, token: &str, body: &str) -> (u16, Value) {
    http_with(app, token, body, None)
}

fn http_with(
    app: &mut Application,
    token: &str,
    body: &str,
    extra_head: Option<&str>,
) -> (u16, Value) {
    let port = app.api().expect("API 未启动").port();
    let raw = format!(
        "POST /v1/commands HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n{}\
         Content-Length: {}\r\n\r\n{body}",
        extra_head.unwrap_or(""),
        body.len()
    )
    .into_bytes();
    let client = thread::spawn(move || http_raw(port, raw));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.api_pump();
        if client.is_finished() {
            break;
        }
        assert!(Instant::now() < deadline, "等待 HTTP 响应超时");
        thread::sleep(Duration::from_millis(2));
    }
    client.join().unwrap()
}

fn envelope(kind: &str, args: Value) -> String {
    let mut command = args;
    command["type"] = Value::from(kind);
    json!({
        "v": 1,
        "requestId": Uuid::new_v4().to_string(),
        "command": command,
    })
    .to_string()
}

#[test]
fn api_start_serves_real_snapshot_and_wiring_records_diagnostics() {
    let dir = temp_dir("api");
    let mut app = open_app(&dir);
    let started = ok(app.handle_json(&json!({"type": "api.start"})));
    assert_eq!(started["running"], true);
    assert_eq!(started["protocol"], 1);
    let port = started["port"].as_u64().unwrap() as u16;
    assert_eq!(app.api().unwrap().port(), port);
    let token_file = app.api().unwrap().token_file().to_path_buf();
    let file = ApiTokenFile::read(&token_file).unwrap();
    assert_eq!(file.protocol, 1);
    assert_eq!(file.token.len(), 64);
    let token = file.token.clone();

    // 幂等：再次 api.start 返回同一端口。
    let again = ok(app.handle_json(&json!({"type": "api.start"})));
    assert_eq!(again["port"], started["port"]);

    // 真实命令：snapshot（经 Application 分派）。
    let (status, body) = http(&mut app, &token, &envelope("snapshot", json!({})));
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert!(body["data"]["desktop"].is_object());
    assert!(body["data"]["assets"].is_array());
    let request_id = body["requestId"].as_str().unwrap().to_string();

    // 重复 requestId → 409。
    let duplicate = json!({
        "v": 1,
        "requestId": request_id,
        "command": {"type": "snapshot"},
    })
    .to_string();
    let (status, body) = http(&mut app, &token, &duplicate);
    assert_eq!(status, 409);
    assert_eq!(body["code"], "duplicate_request");

    // 业务失败仍然 HTTP 200（与 TS `send(200, ...await app.request())` 一致）。
    let (status, body) = http(
        &mut app,
        &token,
        &envelope("assets.delete", json!({"id": Uuid::new_v4().to_string()})),
    );
    assert_eq!(status, 200);
    assert_eq!(body["ok"], false);
    assert_eq!(body["code"], "asset_missing");

    // GUI-only / Origin。
    let (status, body) = http(&mut app, &token, &envelope("assistant.status", json!({})));
    assert_eq!(status, 403);
    assert_eq!(body["code"], "gui_only");
    let (status, _) = http_with(
        &mut app,
        &token,
        &envelope("snapshot", json!({})),
        Some("Origin: http://evil.example\r\n"),
    );
    assert_eq!(status, 401);

    // api.status / assistant.status 是 GUI 命令。
    let api_status = ok(app.handle_json(&json!({"type": "api.status"})));
    assert_eq!(api_status["running"], true);
    assert_eq!(api_status["port"], started["port"]);
    let assistant = ok(app.handle_json(&json!({"type": "assistant.status"})));
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expected_available = repo.join(".runtime/node/node.exe").is_file()
        && repo.join("out/main/agent-host.js").is_file();
    assert_eq!(assistant["available"], expected_available);
    assert_eq!(assistant["running"], false);
    assert!(assistant["nodePath"]
        .as_str()
        .unwrap()
        .ends_with("node.exe"));

    // 诊断写入点 + 报告。
    assert!(
        app.handle_json(&json!({
            "type": "diagnostics.log",
            "level": "warn",
            "scope": "integration",
            "message": "集成测试写一条",
            "details": {"step": 1},
        }))
        .ok
    );
    let report = ok(app.handle_json(&json!({"type": "diagnostics.report"})));
    let characters = report["characters"].as_u64().unwrap();
    assert!(characters > 0);
    let report_path = PathBuf::from(report["report"].as_str().unwrap());
    assert!(report_path.is_file());
    let report_text = std::fs::read_to_string(&report_path).unwrap();
    assert!(report_text.contains("TooDesktop 诊断报告"));
    assert!(report_text.contains("【当前状态】"));
    assert!(report_text.contains("集成测试写一条"));
    let log = std::fs::read_to_string(app.diagnostics().log_path()).unwrap();
    assert!(log.contains("\"scope\":\"integration\""));
    assert!(log.contains("\"level\":\"warn\""));

    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn local_api_start_status_and_shutdown() {
    let dir = temp_dir("api-direct");
    let mut api = LocalApi::start(&dir, ApiOptions::default()).unwrap();
    let status = api.status();
    assert!(status.running);
    assert_eq!(status.requests, 0);
    assert_eq!(status.rejected, 0);
    assert!(status.token_file_secured);
    api.shutdown();
    assert!(!api.status().running);
    let _ = std::fs::remove_dir_all(dir);
}

#[derive(Default)]
struct RecordingObserver {
    records: Mutex<Vec<String>>,
}

impl SidecarObserver for RecordingObserver {
    fn record(&self, level: DiagnosticLevel, _scope: &str, message: &str, details: Value) {
        self.records
            .lock()
            .unwrap()
            .push(format!("[{:?}] {message} {details}", level));
    }
}

/// 真实 Pi 宿主：需要 `.runtime/node/node.exe` + `out/main/agent-host.js`，
/// 且 `@earendil-works/pi-coding-agent` 依赖树可导入（缺失跳过）。
#[test]
#[ignore = "真实 Pi 宿主链路；需要 .runtime/node、宿主 JS 与 Pi 依赖树（缺失自动跳过）"]
fn real_pi_host_handshake_control_and_close() {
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
    let data = temp_dir("real-sidecar");
    let observer = Arc::new(RecordingObserver::default());
    let client = SidecarClient::new(
        SidecarPaths::new(&node, &host),
        data.join("assistant"),
        SidecarOptions {
            startup_timeout: Duration::from_secs(60),
            request_timeout: Duration::from_secs(60),
            close_grace: Duration::from_secs(5),
        },
        observer.clone(),
    );
    let ready = match client.start() {
        Ok(ready) => ready,
        Err(error) => {
            panic!(
                "真实宿主启动失败：{error}；诊断：{:?}",
                observer.records.lock().unwrap()
            );
        }
    };
    eprintln!("真实 Pi 宿主 ready：{ready:?}");
    assert_eq!(ready.node, "24.19.0");
    assert_eq!(ready.pi, "0.85.1");
    let session_id = Uuid::new_v4().to_string();
    let resources = client.request(
        RequestType::Control,
        &session_id,
        None,
        Some(json!({"action": "resources"})),
        Some(Duration::from_secs(60)),
    );
    eprintln!("resources 回复：{resources:?}");
    assert!(
        resources.is_ok(),
        "resources 请求失败：{resources:?}；诊断：{:?}",
        observer.records.lock().unwrap()
    );
    let started = Instant::now();
    client.close();
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "关闭耗时过长：{:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(data);
}

/// Pi 依赖树导入预检（跳过条件；仅 `#[ignore]` 用例调用）。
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

/// 真实 Windows 命名管道 + libuv IPC 帧 + Job Object + 优雅关闭（不依赖 Pi 依赖树）。
#[test]
#[ignore = "真实 Windows IPC 传输；需要 .runtime/node/node.exe（缺失自动跳过）"]
fn real_ipc_transport_with_minimal_host() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let node = repo.join(".runtime/node/node.exe");
    if !node.is_file() {
        eprintln!("跳过：缺少 {}", node.display());
        return;
    }
    let dir = temp_dir("ipc");
    let host = dir.join("minimal-host.cjs");
    std::fs::write(
        &host,
        r#"
const { randomUUID } = require('node:crypto')
process.send({ v: 1, id: randomUUID(), type: 'ready', data: { node: process.versions.node, pi: '0.85.1' } })
process.on('message', message => {
  if (message.type === 'cancel') {
    process.send({ v: 1, id: message.id, type: 'reply' })
    return
  }
  process.send({ v: 1, id: message.id, type: 'reply', data: { echo: message.data, type: message.type, pid: process.pid } })
})
process.on('disconnect', () => process.exit(0))
"#,
    )
    .unwrap();
    let observer = Arc::new(RecordingObserver::default());
    let client = SidecarClient::new(
        SidecarPaths::new(&node, &host),
        dir.join("assistant"),
        SidecarOptions {
            startup_timeout: Duration::from_secs(30),
            request_timeout: Duration::from_secs(10),
            close_grace: Duration::from_secs(5),
        },
        observer.clone(),
    );
    let ready = client.start().unwrap_or_else(|error| {
        panic!(
            "真实 IPC 启动失败：{error}；诊断：{:?}",
            observer.records.lock().unwrap()
        )
    });
    assert_eq!(ready.node, "24.19.0");
    assert_eq!(ready.pi, "0.85.1");
    let session = Uuid::new_v4().to_string();
    let value = client
        .request(
            RequestType::Control,
            &session,
            None,
            Some(json!({"action": "resources"})),
            None,
        )
        .unwrap_or_else(|error| {
            panic!(
                "真实 IPC 请求失败：{error}；诊断：{:?}",
                observer.records.lock().unwrap()
            )
        });
    eprintln!("IPC reply: {value}");
    assert_eq!(value["type"], "control");
    assert_eq!(value["echo"]["action"], "resources");
    assert!(value["pid"].as_u64().unwrap() > 0);
    assert!(client
        .cancel(&session, &Uuid::new_v4().to_string())
        .unwrap());
    eprintln!("IPC cancel sent; closing");
    let started = Instant::now();
    client.close();
    eprintln!("IPC closed in {:?}", started.elapsed());
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "真实 IPC 关闭耗时过长：{:?}",
        started.elapsed()
    );
    assert!(!client.status().running);
    let _ = std::fs::remove_dir_all(dir);
}
