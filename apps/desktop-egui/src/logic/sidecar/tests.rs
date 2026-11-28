//! `logic::sidecar` 单测：协议/帧/超时/错误映射/关停。
//!
//! **默认不 spawn**：用假传输（mpsc 行流）驱动真实的请求/事件/超时逻辑；
//! 真实 Pi 宿主是 `tests/p7_sidecar_api.rs` 的 `#[ignore]` 用例。

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p7-sidecar-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const SESSION: &str = "11111111-1111-4111-8111-111111111111";
const TASK: &str = "22222222-2222-4222-8222-222222222222";

#[derive(Debug, Clone)]
struct Record {
    level: DiagnosticLevel,
    message: String,
    details: Value,
}

#[derive(Default)]
struct RecordingObserver {
    records: Mutex<Vec<Record>>,
}

impl SidecarObserver for RecordingObserver {
    fn record(&self, level: DiagnosticLevel, _scope: &str, message: &str, details: Value) {
        self.records.lock().unwrap().push(Record {
            level,
            message: message.to_string(),
            details,
        });
    }
}

impl RecordingObserver {
    fn has(&self, needle: &str) -> bool {
        self.records
            .lock()
            .unwrap()
            .iter()
            .any(|record| record.message.contains(needle))
    }

    fn last_error(&self) -> Option<Record> {
        self.records
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|record| record.level == DiagnosticLevel::Error)
            .cloned()
    }

    fn find(&self, needle: &str) -> Option<Record> {
        self.records
            .lock()
            .unwrap()
            .iter()
            .find(|record| record.message.contains(needle))
            .cloned()
    }
}

struct FakeControl {
    sender: Arc<Mutex<Option<mpsc::Sender<Option<String>>>>>,
}

impl ChannelControl for FakeControl {
    fn disconnect(&self) {
        self.sender.lock().unwrap().take();
    }
}

struct FakeReader {
    receiver: mpsc::Receiver<Option<String>>,
}

impl LineReader for FakeReader {
    fn read_line(&mut self) -> io::Result<Option<String>> {
        Ok(self.receiver.recv().ok().flatten())
    }
}

struct FakeWriter {
    lines: Arc<Mutex<Vec<String>>>,
}

impl LineWriter for FakeWriter {
    fn write_line(&self, line: &str) -> io::Result<()> {
        self.lines.lock().unwrap().push(line.to_string());
        Ok(())
    }
}

/// 假宿主：持有客户端、入站/出站行与观察者。
struct FakeHost {
    dir: PathBuf,
    client: Arc<SidecarClient>,
    to_client: Arc<Mutex<Option<mpsc::Sender<Option<String>>>>>,
    lines: Arc<Mutex<Vec<String>>>,
    observer: Arc<RecordingObserver>,
}

impl FakeHost {
    fn new(ready: Option<(&str, &str)>, options: SidecarOptions) -> Self {
        let dir = temp_dir("fake");
        let node = dir.join("node.exe");
        let host = dir.join("agent-host.js");
        std::fs::write(&node, b"fake node").unwrap();
        std::fs::write(&host, b"// fake host").unwrap();
        let (sender, receiver) = mpsc::channel();
        let (node_version, pi_version) = ready.unwrap_or(("24.19.0", "0.85.1"));
        if ready.is_some() {
            sender
                .send(Some(
                    json!({
                        "v": 1,
                        "id": Uuid::new_v4().to_string(),
                        "type": "ready",
                        "data": { "node": node_version, "pi": pi_version },
                    })
                    .to_string(),
                ))
                .unwrap();
        }
        let to_client = Arc::new(Mutex::new(Some(sender)));
        let lines = Arc::new(Mutex::new(Vec::new()));
        let observer = Arc::new(RecordingObserver::default());
        let control = Arc::new(FakeControl {
            sender: to_client.clone(),
        });
        let kill: Arc<dyn Fn() + Send + Sync> = {
            let control = control.clone();
            Arc::new(move || control.disconnect())
        };
        let client = SidecarClient::new(
            SidecarPaths::new(&node, &host),
            dir.join("assistant"),
            options,
            observer.clone(),
        );
        client.use_test_transport(TestTransport {
            reader: Box::new(FakeReader { receiver }),
            writer: Arc::new(FakeWriter {
                lines: lines.clone(),
            }),
            control,
            kill,
        });
        Self {
            dir,
            client: Arc::new(client),
            to_client,
            lines,
            observer,
        }
    }

    fn start(&self) -> Result<ReadyInfo, SidecarError> {
        self.client.start()
    }

    fn push(&self, line: &str) {
        let guard = self.to_client.lock().unwrap();
        guard
            .as_ref()
            .expect("fake host 已断开")
            .send(Some(line.to_string()))
            .unwrap();
    }

    fn eof(&self) {
        self.to_client.lock().unwrap().take();
    }

    fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    fn wait_line(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let lines = self.lines();
            if lines.len() >= count {
                return lines;
            }
            if Instant::now() > deadline {
                panic!("等待侧车写入超时，现有 {lines:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for FakeHost {
    fn drop(&mut self) {
        self.client.close();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn options() -> SidecarOptions {
    SidecarOptions {
        startup_timeout: Duration::from_secs(2),
        request_timeout: Duration::from_secs(2),
        close_grace: Duration::from_millis(200),
    }
}

#[test]
fn path_candidates_prefer_packaged_and_dev_layouts() {
    let exe = Path::new("C:\\install\\TooDesktop.exe");
    let repo = Path::new("C:\\repo");
    let (nodes, hosts) = candidate_paths(exe, Some(repo));
    assert_eq!(
        nodes[0],
        Path::new("C:\\install\\resources\\node\\node.exe")
    );
    assert_eq!(
        hosts[0],
        Path::new("C:\\install\\resources\\agent\\agent-host.js")
    );
    assert!(nodes.contains(&repo.join(".runtime/node/node.exe")));
    assert!(hosts.contains(&repo.join("out/main/agent-host.js")));
    if cfg!(target_arch = "x86_64") {
        assert!(!nodes.contains(&repo.join(".runtime/node-arm64/node.exe")));
    }
}

#[test]
fn ready_handshake_returns_versions_and_status() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    let ready = host.start().unwrap();
    assert_eq!(ready.node, "24.19.0");
    assert_eq!(ready.pi, "0.85.1");
    let status = host.client.status();
    assert!(status.available);
    assert!(status.running);
    assert_eq!(status.pid, Some(4242));
    assert_eq!(status.node.as_deref(), Some("24.19.0"));
    let ready_record = host.observer.find("助手宿主已就绪").unwrap();
    assert_eq!(ready_record.details["node"], "24.19.0");
    assert_eq!(ready_record.details["pi"], "0.85.1");
}

#[test]
fn version_mismatch_uses_ts_error_and_stops() {
    let host = FakeHost::new(Some(("1.2.3", "0.85.1")), options());
    let error = host.start().unwrap_err();
    assert_eq!(error.kind, SidecarErrorKind::VersionMismatch);
    assert_eq!(error.message, "助手运行组件版本不匹配，请使用完整版本");
    assert!(!host.client.status().running);
    let record = host.observer.last_error().unwrap();
    assert!(record.message.contains("版本不匹配"));
    assert_eq!(record.details["expectedNode"], "24.19.0");
}

#[test]
fn missing_component_uses_ts_error() {
    let dir = temp_dir("missing");
    let observer = Arc::new(RecordingObserver::default());
    let client = SidecarClient::new(
        SidecarPaths::new(dir.join("absent-node.exe"), dir.join("absent-host.js")),
        dir.join("assistant"),
        options(),
        observer.clone(),
    );
    let error = client.start().unwrap_err();
    assert_eq!(error.kind, SidecarErrorKind::MissingComponent);
    assert_eq!(
        error.message,
        "助手运行组件缺失，请使用完整版本或运行 agent:prepare"
    );
    assert!(!client.status().available);
    assert!(observer.has("助手运行组件缺失"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn request_encodes_ts_fields_and_resolves_reply() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    host.start().unwrap();
    let client = host.client.clone();
    let request = std::thread::spawn(move || {
        client.request(
            RequestType::Control,
            SESSION,
            None,
            Some(json!({"action": "info"})),
            Some(Duration::from_secs(2)),
        )
    });
    let line = host.wait_line(1).remove(0);
    let value: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(value["v"], 1);
    assert_eq!(value["type"], "control");
    assert_eq!(value["sessionId"], SESSION);
    assert_eq!(value["data"]["action"], "info");
    assert!(value.get("taskId").is_none());
    let id = value["id"].as_str().unwrap().to_string();
    assert!(Uuid::parse_str(&id).is_ok());
    host.push(
        &json!({ "v": 1, "id": id, "type": "reply", "data": [{ "role": "user" }] }).to_string(),
    );
    let result = request.join().unwrap().unwrap();
    assert_eq!(result[0]["role"], "user");
}

#[test]
fn host_error_reply_maps_to_host_error() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    host.start().unwrap();
    let client = host.client.clone();
    let request = std::thread::spawn(move || {
        client.request(
            RequestType::History,
            SESSION,
            None,
            None,
            Some(Duration::from_secs(2)),
        )
    });
    let line = host.wait_line(1).remove(0);
    let id = serde_json::from_str::<Value>(&line).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    host.push(&json!({ "v": 1, "id": id, "type": "reply", "error": "会话损坏" }).to_string());
    let error = request.join().unwrap().unwrap_err();
    assert_eq!(error.kind, SidecarErrorKind::Host);
    assert_eq!(error.message, "会话损坏");
    assert_eq!(error.code(), "host_error");
}

#[test]
fn request_timeout_cleans_pending_and_maps_code() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    host.start().unwrap();
    let error = host
        .client
        .request(
            RequestType::Control,
            SESSION,
            None,
            Some(json!({"action": "resources"})),
            Some(Duration::from_millis(80)),
        )
        .unwrap_err();
    assert_eq!(error.kind, SidecarErrorKind::Timeout);
    assert_eq!(error.code(), "timeout");
    assert!(error.message.contains("control"));
    assert_eq!(host.client.status().pending, 0);
    host.wait_line(1);
}

#[test]
fn events_are_forwarded_but_ready_and_reply_are_not() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    host.start().unwrap();
    host.push(
        &json!({
            "v": 1,
            "id": Uuid::new_v4().to_string(),
            "taskId": TASK,
            "sessionId": SESSION,
            "type": "text",
            "data": "你好",
        })
        .to_string(),
    );
    host.push(
        &json!({
            "v": 1,
            "id": Uuid::new_v4().to_string(),
            "taskId": TASK,
            "sessionId": SESSION,
            "type": "tool",
            "data": { "name": "read" },
        })
        .to_string(),
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while host.client.status().events < 2 {
        assert!(Instant::now() < deadline, "事件没有进入队列");
        std::thread::sleep(Duration::from_millis(5));
    }
    let events = host.client.take_events(10);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, "text");
    assert_eq!(
        events[0].data.as_ref().and_then(Value::as_str),
        Some("你好")
    );
    assert_eq!(events[1].kind, "tool");
    assert_eq!(events[1].task_id.as_deref(), Some(TASK));
    // reply 不进入事件队列。
    assert!(host.client.take_events(10).is_empty());
}

#[test]
fn unexpected_eof_rejects_pending_with_interrupted_message() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    host.start().unwrap();
    let client = host.client.clone();
    let request = std::thread::spawn(move || {
        client.request(
            RequestType::Control,
            SESSION,
            None,
            Some(json!({"action": "info"})),
            Some(Duration::from_secs(2)),
        )
    });
    host.wait_line(1);
    host.eof();
    let error = request.join().unwrap().unwrap_err();
    assert_eq!(error.kind, SidecarErrorKind::Exited);
    assert_eq!(error.message, "助手进程中断，请核对已执行操作后继续");
    assert!(!host.client.status().running);
}

#[test]
fn cancel_is_fire_and_forget_and_unknown_cancel_is_false() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    host.start().unwrap();
    assert!(host.client.cancel(SESSION, TASK).unwrap());
    let line = host.wait_line(1).remove(0);
    let value: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(value["type"], "cancel");
    assert_eq!(value["taskId"], TASK);
    assert_eq!(value["sessionId"], SESSION);
    host.client.close();
    assert!(!host.client.cancel(SESSION, TASK).unwrap());
}

#[test]
fn protocol_error_kills_host_and_surfaces_parse_failure() {
    let host = FakeHost::new(None, options());
    let client = host.client.clone();
    let start = std::thread::spawn(move || client.start());
    // 非 JSON → 与 zod 一样视为无效消息并终止。
    host.push("not-json");
    let error = start.join().unwrap().unwrap_err();
    assert_eq!(error.kind, SidecarErrorKind::Protocol);
    assert!(error.message.contains("无效消息"));
    assert!(host.observer.has("协议失败"));
}

#[test]
fn startup_timeout_maps_to_ts_message() {
    let mut opts = options();
    opts.startup_timeout = Duration::from_millis(80);
    let host = FakeHost::new(None, opts);
    let error = host.start().unwrap_err();
    assert_eq!(error.kind, SidecarErrorKind::StartupTimeout);
    assert_eq!(error.message, "助手进程未就绪，请复制诊断");
    assert!(host.observer.has("未就绪"));
}

#[test]
fn host_message_strict_validation_matches_zod() {
    let valid = json!({
        "v": 1,
        "id": SESSION,
        "taskId": TASK,
        "sessionId": SESSION,
        "type": "text",
        "data": "x",
    })
    .to_string();
    let message = HostMessage::from_line(&valid).unwrap();
    assert_eq!(message.kind, "text");
    // 未知字段。
    let extra = json!({ "v": 1, "id": SESSION, "type": "text", "nope": 1 }).to_string();
    assert!(HostMessage::from_line(&extra).is_err());
    // 版本。
    let version = json!({ "v": 2, "id": SESSION, "type": "text" }).to_string();
    assert!(HostMessage::from_line(&version).is_err());
    // 类型白名单。
    let kind = json!({ "v": 1, "id": SESSION, "type": "bogus" }).to_string();
    assert!(HostMessage::from_line(&kind).is_err());
    // error ≤ 2000。
    let long =
        json!({ "v": 1, "id": SESSION, "type": "reply", "error": "x".repeat(2001) }).to_string();
    assert!(HostMessage::from_line(&long).is_err());
}

#[test]
fn frame_codec_matches_libuv_and_handles_split_reads() {
    let frame = encode_frame(b"{\"ok\":1}\n");
    assert_eq!(&frame[0..4], &1u32.to_ne_bytes());
    assert_eq!(&frame[4..8], &0u32.to_ne_bytes());
    assert_eq!(&frame[8..12], &9u32.to_ne_bytes());
    assert_eq!(&frame[12..16], &0u32.to_ne_bytes());
    assert_eq!(&frame[16..], b"{\"ok\":1}\n");

    let second = encode_frame(b"line2\n");
    let mut all = frame.clone();
    all.extend_from_slice(&second);
    let mut decoder = FrameDecoder::new();
    let mut payloads = Vec::new();
    for byte in &all {
        payloads.extend(decoder.feed(&[*byte]).unwrap());
    }
    assert_eq!(
        payloads,
        vec![b"{\"ok\":1}\n".to_vec(), b"line2\n".to_vec()]
    );
}

#[test]
fn frame_codec_rejects_socket_transfer_and_bad_header() {
    let mut socket = encode_frame(b"x").to_vec();
    socket[0] = 0x03; // HAS_DATA | HAS_SOCKET_XFER
    assert!(FrameDecoder::new().feed(&socket).is_err());

    let mut reserved = encode_frame(b"x").to_vec();
    reserved[12] = 1;
    assert!(FrameDecoder::new().feed(&reserved).is_err());

    let mut huge = encode_frame(b"x").to_vec();
    huge[8..12].copy_from_slice(&(MAX_FRAME_BYTES as u32 + 1).to_ne_bytes());
    assert!(FrameDecoder::new().feed(&huge).is_err());

    // 空帧（无数据）合法，直接跳过。
    let mut empty = encode_frame(b"").to_vec();
    empty[0] = 0;
    empty[8..12].copy_from_slice(&0u32.to_ne_bytes());
    assert!(FrameDecoder::new().feed(&empty).unwrap().is_empty());
}

#[test]
fn request_line_omits_absent_fields() {
    let line = request_line(
        SESSION,
        RequestType::NativeTool,
        SESSION,
        Some(TASK),
        Some(&json!({"name": "read", "args": {"path": "a"}})),
    );
    let value: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(value["type"], "native-tool");
    assert_eq!(value["taskId"], TASK);
    let without = request_line(SESSION, RequestType::Steer, SESSION, None, None);
    let value: Value = serde_json::from_str(&without).unwrap();
    assert!(value.get("taskId").is_none());
    assert!(value.get("data").is_none());
}

#[test]
fn runtime_versions_match_embedded_config() {
    let (node, pi) = runtime_versions().expect("config/agent-runtime.json 应能解析");
    assert_eq!(node, "24.19.0");
    assert_eq!(pi, "0.85.1");
}

#[test]
fn bounded_event_queue_drops_oldest() {
    let host = FakeHost::new(Some(("24.19.0", "0.85.1")), options());
    host.start().unwrap();
    for index in 0..(MAX_EVENT_QUEUE + 5) {
        host.push(
            &json!({
                "v": 1,
                "id": Uuid::new_v4().to_string(),
                "type": "text",
                "data": index,
            })
            .to_string(),
        );
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while host.client.status().events < MAX_EVENT_QUEUE {
        assert!(Instant::now() < deadline, "事件队列没有达到上限");
        std::thread::sleep(Duration::from_millis(5));
    }
    // 再等一小会儿让最后几条进入。
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(host.client.status().events, MAX_EVENT_QUEUE);
    let events = host.client.take_events(MAX_EVENT_QUEUE);
    let first = events[0].data.as_ref().and_then(Value::as_u64).unwrap();
    assert!(first > 0, "应丢弃最旧事件");
}
