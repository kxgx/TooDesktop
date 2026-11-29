//! `logic::api` 单测：真实 listener + 同进程 fake 客户端（不 spawn 外部进程）。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use uuid::Uuid;

use super::*;
use crate::logic::store::StoreError;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p7-api-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn options() -> ApiOptions {
    ApiOptions {
        read_timeout: Duration::from_secs(2),
        dedupe_window: Duration::from_secs(60),
        max_seen: MAX_SEEN_REQUESTS,
        command_timeout: Duration::from_secs(2),
        max_body: MAX_BODY_BYTES,
    }
}

struct Harness {
    api: LocalApi,
    token: String,
    dir: PathBuf,
}

impl Harness {
    fn new(options: ApiOptions) -> Self {
        let dir = temp_dir("harness");
        let api = LocalApi::start(&dir, options).unwrap();
        let token = ApiTokenFile::read(api.token_file()).unwrap().token;
        Self { api, token, dir }
    }

    fn round_trip(&self, raw: Vec<u8>) -> (u16, Value) {
        self.round_trip_with(raw, true, false)
    }

    /// `auto_reply`：真回 `Reply::ok`；`hold`：只取出不回复（命令超时用例）。
    fn round_trip_with(&self, raw: Vec<u8>, auto_reply: bool, hold: bool) -> (u16, Value) {
        let port = self.api.port();
        let client = thread::spawn(move || send_raw(port, raw));
        self.pump_client(client, auto_reply, hold)
    }

    /// 分两次写入同一条请求（中间固定短暂停顿），覆盖正文分段到达的读取路径。
    fn round_trip_split(&self, raw: Vec<u8>, split_at: usize) -> (u16, Value) {
        let port = self.api.port();
        let client = thread::spawn(move || send_raw_split(port, raw, split_at));
        self.pump_client(client, true, false)
    }

    fn pump_client(
        &self,
        client: thread::JoinHandle<(u16, Value)>,
        auto_reply: bool,
        hold: bool,
    ) -> (u16, Value) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut held = Vec::new();
        loop {
            while let Some(pending) = self.api.next_command() {
                if auto_reply {
                    pending.reply(Reply::ok(json!({"echo": 1})));
                } else if hold {
                    held.push(pending);
                } else {
                    pending.reply(Reply::ok(json!({"echo": 1})));
                }
            }
            if client.is_finished() {
                break;
            }
            if Instant::now() > deadline {
                panic!("HTTP 客户端等待超时");
            }
            thread::sleep(Duration::from_millis(2));
        }
        drop(held);
        client.join().unwrap()
    }

    fn request(&self, method: &str, path: &str, head_extra: &str, body: &str) -> Vec<u8> {
        let mut raw = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
        raw.push_str(head_extra);
        if !head_extra.to_ascii_lowercase().contains("content-length:") {
            raw.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        raw.push_str("\r\n");
        raw.push_str(body);
        raw.into_bytes()
    }

    fn authed(&self, body: &str) -> Vec<u8> {
        self.request(
            "POST",
            API_PATH,
            &format!("Authorization: Bearer {}\r\n", self.token),
            body,
        )
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn envelope(kind: &str) -> String {
    envelope_with_id(&Uuid::new_v4().to_string(), kind)
}

fn envelope_with_id(id: &str, kind: &str) -> String {
    json!({
        "v": 1,
        "requestId": id,
        "command": { "type": kind },
    })
    .to_string()
}

fn send_raw(port: u16, raw: Vec<u8>) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    // 服务端对 64 KiB 超限会在读完正文前直接 400 并关闭，写失败是允许的。
    let _ = stream.write_all(&raw);
    let _ = stream.flush();
    read_response(&mut stream)
}

/// 分成两次写同一条请求，中间留一个固定的小停顿，让正文确定性地跨多次 `read` 到达。
/// 只用于验证服务端按「阻塞 + 读超时」读取，不依赖任何墙钟阈值断言。
fn send_raw_split(port: u16, raw: Vec<u8>, split_at: usize) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let split_at = split_at.min(raw.len());
    let (first, rest) = raw.split_at(split_at);
    stream.write_all(first).unwrap();
    stream.flush().unwrap();
    thread::sleep(Duration::from_millis(25));
    let _ = stream.write_all(rest);
    let _ = stream.flush();
    read_response(&mut stream)
}

fn read_response(stream: &mut TcpStream) -> (u16, Value) {
    let mut response = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => response.extend_from_slice(&chunk[..read]),
            // 服务端在正文未读完时提前关闭，Windows 可能报 RST；已收到的响应仍然有效。
            Err(error)
                if error.kind() == std::io::ErrorKind::ConnectionReset
                    || error.kind() == std::io::ErrorKind::ConnectionAborted =>
            {
                break;
            }
            Err(error) => panic!("读取 HTTP 响应失败：{error}"),
        }
    }
    let text = String::from_utf8_lossy(&response);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("HTTP 响应不完整：{text}"));
    let status = head
        .lines()
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let body: Value =
        serde_json::from_str(body).unwrap_or_else(|_| panic!("响应体不是 JSON：{body}"));
    (status, body)
}

#[test]
fn token_file_matches_ts_shape_and_owner_only_acl() {
    let harness = Harness::new(options());
    let path = harness.api.token_file().to_path_buf();
    let file = ApiTokenFile::read(&path).unwrap();
    assert_eq!(file.protocol, PROTOCOL);
    assert_eq!(file.token, harness.api.token());
    assert_eq!(
        file.endpoint,
        format!("http://127.0.0.1:{}/v1/commands", harness.api.port())
    );
    assert_eq!(file.token.len(), 64);
    assert!(file
        .token
        .chars()
        .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()));
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.starts_with("{\n  \"endpoint\": "));
    assert!(raw.contains("\n  \"token\": "));
    assert!(raw.ends_with("\n  \"protocol\": 1\n}"));
    assert!(
        token_file_secured(&path),
        "token 文件 DACL 应收窄为仅当前用户"
    );
    let status = harness.api.status();
    assert!(status.running);
    assert!(status.token_file_secured, "{status:?}");
    assert_eq!(status.protocol, 1);
}

#[test]
fn unauthorized_origin_and_routing_status_codes() {
    let harness = Harness::new(options());
    // 无 token。
    let raw = harness.request("POST", API_PATH, "", &envelope("snapshot"));
    assert_eq!(harness.round_trip(raw).0, 401);
    // 错 token。
    let raw = harness.request(
        "POST",
        API_PATH,
        "Authorization: Bearer deadbeef\r\n",
        &envelope("snapshot"),
    );
    let (status, body) = harness.round_trip(raw);
    assert_eq!(status, 401);
    assert_eq!(body["code"], "unauthorized");
    // 带 Origin（即使 token 正确）。
    let raw = harness.request(
        "POST",
        API_PATH,
        &format!(
            "Authorization: Bearer {}\r\nOrigin: http://evil.example\r\n",
            harness.token
        ),
        &envelope("snapshot"),
    );
    assert_eq!(harness.round_trip(raw).0, 401);
    // 方法/路径。
    let raw = harness.request(
        "GET",
        API_PATH,
        &format!("Authorization: Bearer {}\r\n", harness.token),
        "",
    );
    let (status, body) = harness.round_trip(raw);
    assert_eq!(status, 404);
    assert_eq!(body["code"], "not_found");
    let raw = harness.request(
        "POST",
        "/v1/other",
        &format!("Authorization: Bearer {}\r\n", harness.token),
        &envelope("snapshot"),
    );
    assert_eq!(harness.round_trip(raw).0, 404);
}

#[test]
fn success_reply_duplicate_and_dedupe_window() {
    let harness = Harness::new(options());
    let id = Uuid::new_v4().to_string();
    let (status, body) = harness.round_trip(harness.authed(&envelope_with_id(&id, "snapshot")));
    assert_eq!(status, 200);
    assert_eq!(body["v"], 1);
    assert_eq!(body["requestId"], id);
    assert_eq!(body["ok"], true);
    assert_eq!(body["data"]["echo"], 1);
    // 同 id → 409。
    let (status, body) = harness.round_trip(harness.authed(&envelope_with_id(&id, "snapshot")));
    assert_eq!(status, 409);
    assert_eq!(body["code"], "duplicate_request");
    // 新 id 正常。
    assert_eq!(
        harness.round_trip(harness.authed(&envelope("snapshot"))).0,
        200
    );
}

#[test]
fn gui_only_list_and_unknown_commands() {
    let harness = Harness::new(options());
    for kind in [
        "character.save",
        "assistant.status",
        "event.package.import",
        "assets.import",
        "app.open-data",
        "app.copy-diagnostics",
        "app.open-logs",
        "api.start",
        "diagnostics.report",
    ] {
        let (status, body) = harness.round_trip(harness.authed(&envelope(kind)));
        assert_eq!(status, 403, "{kind}");
        assert_eq!(body["code"], "gui_only", "{kind}");
    }
    let (status, body) = harness.round_trip(harness.authed(&envelope("bogus.command")));
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_request");
}

#[test]
fn invalid_envelopes_are_400() {
    let harness = Harness::new(options());
    for body in [
        "not-json".to_string(),
        json!({"v": 1, "requestId": Uuid::new_v4().to_string()}).to_string(),
        json!({"v": 2, "requestId": Uuid::new_v4().to_string(), "command": {"type": "snapshot"}})
            .to_string(),
        json!({"v": 1, "requestId": "nope", "command": {"type": "snapshot"}}).to_string(),
        json!({"v": 1, "requestId": Uuid::new_v4().to_string(), "command": {"type": "snapshot"}, "x": 1})
            .to_string(),
        json!({"v": 1, "requestId": Uuid::new_v4().to_string(), "command": {"type": "snapshot", "x": 1}})
            .to_string(),
    ] {
        let (status, value) = harness.round_trip(harness.authed(&body));
        assert_eq!(status, 400, "{body}");
        assert_eq!(value["code"], "invalid_request", "{body}");
    }
}

#[test]
fn body_limit_is_exactly_64_kibibytes() {
    let harness = Harness::new(options());
    let compact = envelope("snapshot");
    let padding = MAX_BODY_BYTES - compact.len();
    let exact = format!("{compact}{}", " ".repeat(padding));
    assert_eq!(exact.len(), MAX_BODY_BYTES);
    let (status, _) = harness.round_trip(harness.authed(&exact));
    assert_eq!(status, 200);
    let over = format!("{compact}{}", " ".repeat(padding + 1));
    let (status, body) = harness.round_trip(harness.authed(&over));
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_request");
    assert!(
        body["error"].as_str().unwrap().contains("请求超过大小限制"),
        "{body}"
    );
}

/// 回归守护：Windows 上 `accept()` 返回的 socket 会继承 listener 的非阻塞属性。
/// 若 `serve()` 没把它恢复成阻塞，正文在两次到达之间就会读到 WouldBlock，被误判为
/// 读超时并返回 408。固定 25 ms 的发送间隔只用于让正文确定性地分段，不做时序断言。
#[test]
fn body_limit_accepts_body_arriving_in_two_parts() {
    let harness = Harness::new(options());
    let compact = envelope("snapshot");
    let exact = format!("{compact}{}", " ".repeat(MAX_BODY_BYTES - compact.len()));
    let raw = harness.authed(&exact);
    let split = raw.len() / 2;
    assert!(split > 256, "切分点应落在正文中段（split={split}）");
    let (status, _) = harness.round_trip_split(raw, split);
    assert_eq!(status, 200);
}

#[test]
fn rate_limit_after_seen_limit() {
    let mut opts = options();
    opts.max_seen = 2;
    let harness = Harness::new(opts);
    // 前 3 条写入去重表（TS 语义：size > 10000 才拒；这里 max_seen=2，第 4 条拒）。
    for _ in 0..3 {
        assert_eq!(
            harness.round_trip(harness.authed(&envelope("snapshot"))).0,
            200
        );
    }
    let (status, body) = harness.round_trip(harness.authed(&envelope("snapshot")));
    assert_eq!(status, 429);
    assert_eq!(body["code"], "rate_limited");
}

#[test]
fn read_timeout_returns_408_json() {
    let mut opts = options();
    opts.read_timeout = Duration::from_millis(150);
    let harness = Harness::new(opts);
    let port = harness.api.port();
    let client = thread::spawn(move || {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        // 不发送任何请求头，等待服务端读取超时。
        read_response(&mut stream)
    });
    let (status, body) = client.join().unwrap();
    assert_eq!(status, 408);
    assert_eq!(body["code"], "timeout");
}

#[test]
fn command_timeout_returns_busy() {
    let mut opts = options();
    opts.command_timeout = Duration::from_millis(150);
    let harness = Harness::new(opts);
    let (status, body) =
        harness.round_trip_with(harness.authed(&envelope("snapshot")), false, true);
    assert_eq!(status, 503);
    assert_eq!(body["code"], "busy");
}

#[test]
fn business_error_reply_is_http_200() {
    let harness = Harness::new(options());
    let raw = harness.authed(&envelope("snapshot"));
    let port = harness.api.port();
    let sender = thread::spawn(move || send_raw(port, raw));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        while let Some(pending) = harness.api.next_command() {
            pending.reply(Reply::error(&StoreError::new(
                "asset_missing",
                "素材文件不存在",
            )));
        }
        if sender.is_finished() {
            break;
        }
        assert!(Instant::now() < deadline, "等待 HTTP 响应超时");
        thread::sleep(Duration::from_millis(2));
    }
    let (status, body) = sender.join().unwrap();
    assert_eq!(status, 200);
    assert_eq!(body["ok"], false);
    assert_eq!(body["code"], "asset_missing");
    assert_eq!(body["error"], "素材文件不存在");
}

#[test]
fn shutdown_stops_listener() {
    let mut harness = Harness::new(options());
    let port = harness.api.port();
    harness.api.shutdown();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Err(_) => break,
            Ok(_) => {
                assert!(Instant::now() < deadline, "监听端口没有关闭");
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    assert!(!harness.api.status().running);
}
