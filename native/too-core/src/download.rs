//! `download`：断点续传 + SHA-256 校验 + 多镜像 + 流式落盘。
//!
//! 契约要点：
//! - 下载地址必须是**无凭据的 https**，重定向只允许 https→https，否则报「下载地址不安全」；
//! - 已下载部分固定保留在 `<目标>.partial`（与目标同目录，顺序大块写入）；
//! - 完成后校验大小与 SHA-256，失败删除 `.partial`，通过后**原子改名**为 `<目标>`；
//! - `--proxy` 缺省读 HTTPS_PROXY/HTTP_PROXY；连接超时、空闲超时、每源重试次数可配。

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_RANGE, CONTENT_TYPE, RANGE};
use reqwest::{StatusCode, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::*;
use crate::output::{Meter, Sink};
use crate::verify;

/// 网络参数（缺省值见契约：连接 30s、空闲 60s、每源 3 次）。
#[derive(Debug, Clone)]
pub struct NetOptions {
    pub proxy: Option<String>,
    pub connect_timeout_secs: u64,
    pub idle_timeout_secs: u64,
    pub attempts_per_source: u32,
}

impl Default for NetOptions {
    fn default() -> Self {
        NetOptions {
            proxy: None,
            connect_timeout_secs: 30,
            idle_timeout_secs: 60,
            attempts_per_source: 3,
        }
    }
}

pub struct DownloadArgs<'a> {
    pub out: &'a str,
    pub bytes: u64,
    pub sha256: &'a str,
    pub urls: &'a [String],
    pub net: NetOptions,
}

/// 断点文件：固定为 `<目标>.partial`（与目标同目录）。
pub fn partial_path(out: &str) -> PathBuf {
    let mut s = Path::new(out).as_os_str().to_os_string();
    s.push(".partial");
    PathBuf::from(s)
}

/// 校验下载地址：必须是无凭据的 https。
pub fn validate_urls(urls: &[String]) -> Result<(), CoreError> {
    let insecure = CoreError::new(CODE_INSECURE_URL, MSG_INSECURE_URL);
    if urls.is_empty() {
        return Err(CoreError::bad_args());
    }
    for raw in urls {
        let url = Url::parse(raw).map_err(|_| insecure)?;
        if url.scheme() != "https" || has_credentials(&url) {
            return Err(insecure);
        }
    }
    Ok(())
}

fn has_credentials(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

/// 重定向只允许 https→https（且目标不得带凭据）。
pub fn redirect_allowed(next: &Url) -> bool {
    next.scheme() == "https" && !has_credentials(next)
}

/// 代理选取：`--proxy` 优先，其次 HTTPS_PROXY / HTTP_PROXY 环境变量。
pub fn pick_proxy(cli: Option<&str>, get_env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(p) = cli.map(str::trim).filter(|p| !p.is_empty()) {
        return Some(p.to_string());
    }
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Some(v) = get_env(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            return Some(v);
        }
    }
    None
}

/// 构建下载客户端：重定向防降级、连接超时、代理。
pub fn build_client(net: &NetOptions) -> Result<Client, CoreError> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(
            net.connect_timeout_secs.clamp(1, 86_400),
        ))
        .user_agent("too-core")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 10 {
                return attempt.error("too many redirects");
            }
            if redirect_allowed(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("insecure redirect")
            }
        }));
    match net
        .proxy
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(p) => {
            let proxy = reqwest::Proxy::all(p).map_err(|_| CoreError::bad_args())?;
            builder = builder.proxy(proxy);
        }
        // 没有代理时不读取系统代理设置，行为确定。
        None => builder = builder.no_proxy(),
    }
    builder
        .build()
        .map_err(|_| CoreError::new(CODE_DOWNLOAD_FAILED, MSG_DOWNLOAD_FAILED))
}

/// 执行下载（契约入口）：校验地址 → 构建客户端 → 下载。
pub fn run(a: &DownloadArgs, sink: &Sink) -> Result<Value, CoreError> {
    validate_urls(a.urls)?;
    let net = NetOptions {
        proxy: pick_proxy(a.net.proxy.as_deref(), &|k| std::env::var(k).ok()),
        ..a.net.clone()
    };
    let client = build_client(&net)?;
    download_with(&client, a, sink)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptError {
    /// 重定向降级 / 目标不安全。
    Insecure,
    /// 磁盘满。
    DiskFull,
    /// 其它失败（网络、状态码、截断等）。
    Other,
}

fn map_io(e: &std::io::Error) -> AttemptError {
    if crate::error::is_disk_full(e) {
        AttemptError::DiskFull
    } else {
        AttemptError::Other
    }
}

fn outcome_error(kind: AttemptError) -> CoreError {
    match kind {
        AttemptError::Insecure => CoreError::new(CODE_INSECURE_URL, MSG_INSECURE_URL),
        AttemptError::DiskFull => CoreError::new(CODE_DISK_FULL, MSG_DISK_FULL),
        AttemptError::Other => CoreError::new(CODE_DOWNLOAD_FAILED, MSG_DOWNLOAD_FAILED),
    }
}

enum WorkerMsg {
    Progress(u64),
    Done(Result<(), AttemptError>),
}

/// `<目标>.partial` 的文件访问保护：
/// - `lock` 在**同一次下载的所有尝试间共享**，串行化全部文件操作（截断/重建/写入）；
/// - `abandoned` 只对本次尝试有效：被放弃的尝试醒来后不再触碰文件。
struct AttemptGuard {
    lock: Arc<Mutex<()>>,
    abandoned: AtomicBool,
}

impl AttemptGuard {
    fn new(lock: Arc<Mutex<()>>) -> Self {
        AttemptGuard {
            lock,
            abandoned: AtomicBool::new(false),
        }
    }

    /// 在写保护下执行一次文件操作；已放弃的尝试直接拒绝（绝不碰文件）。
    fn access<T>(&self, f: impl FnOnce() -> std::io::Result<T>) -> Result<T, AttemptError> {
        let _guard = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        if self.abandoned.load(Ordering::SeqCst) {
            return Err(AttemptError::Other);
        }
        f().map_err(|e| map_io(&e))
    }

    fn abandon(&self) {
        let _guard = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        self.abandoned.store(true, Ordering::SeqCst);
    }
}

/// 下载核心（不含地址校验与客户端构建；测试可注入客户端）。
pub fn download_with(client: &Client, a: &DownloadArgs, sink: &Sink) -> Result<Value, CoreError> {
    if !verify::is_valid_sha256_hex(a.sha256) {
        return Err(CoreError::bad_args());
    }
    let sha = a.sha256.to_ascii_lowercase();
    let out_path = Path::new(a.out);
    let out_dir = out_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(out_dir).map_err(|e| CoreError::from_io(&e))?;
    let mut meter = Meter::new(sink);

    // 目标文件已存在且完好：直接成功（幂等）。
    if let Ok(meta) = fs::metadata(out_path) {
        if meta.is_file() && meta.len() == a.bytes {
            meter.report("verifying", 0, a.bytes, true);
            let good = verify::hash_file(out_path)
                .map(|h| h.eq_ignore_ascii_case(&sha))
                .unwrap_or(false);
            if good {
                meter.report("verifying", a.bytes, a.bytes, true);
                return Ok(json!({ "path": a.out, "bytes": a.bytes }));
            }
        }
    }

    let partial = partial_path(a.out);
    if file_len(&partial) > a.bytes {
        let _ = fs::remove_file(&partial);
    }
    if a.bytes == 0 && !partial.exists() {
        File::create(&partial).map_err(|e| CoreError::from_io(&e))?;
    }

    // 每个源按 `attempts_per_source` 重试；失败保留断点，下一个源从断点继续。
    let per_source = a.net.attempts_per_source.clamp(1, 100) as usize;
    let total = a.urls.len().saturating_mul(per_source).max(1);
    let mut done = file_len(&partial) >= a.bytes;
    let mut last_error = AttemptError::Other;
    // 同一次下载的全部尝试共享一把文件锁：杜绝并发写者。
    let file_lock: Arc<Mutex<()>> = Arc::new(Mutex::new(()));
    for attempt in 0..total {
        if done {
            break;
        }
        let url = &a.urls[attempt % a.urls.len()];
        meter.report("downloading", file_len(&partial), a.bytes, true);
        let result = fetch_attempt(
            client,
            url,
            &partial,
            a.bytes,
            &mut meter,
            a.net.idle_timeout_secs,
            &file_lock,
        );
        match result {
            Ok(()) => {
                done = true;
                break;
            }
            Err(e) => {
                last_error = e;
                // 磁盘满重试无益，直接收尾。
                if e == AttemptError::DiskFull {
                    break;
                }
            }
        }
        if attempt + 1 < total {
            thread::sleep(Duration::from_millis(500 * (attempt as u64 + 1).min(6)));
        }
    }
    if !done {
        return Err(outcome_error(last_error));
    }

    // 校验：先大小后哈希，失败删除 .partial。
    meter.report("verifying", 0, a.bytes, true);
    let digest = hash_with_progress(&partial, a.bytes, &mut meter)?;
    if file_len(&partial) != a.bytes || !digest.eq_ignore_ascii_case(&sha) {
        let _ = fs::remove_file(&partial);
        return Err(CoreError::new(CODE_CHECKSUM_MISMATCH, MSG_CHECKSUM));
    }

    // 原子改名为目标文件（同目录）。
    meter.report("moving", 0, a.bytes, true);
    crate::fsutil::atomic_replace(&partial, out_path).map_err(|e| CoreError::from_io(&e))?;
    meter.report("moving", a.bytes, a.bytes, true);
    Ok(json!({ "path": a.out, "bytes": a.bytes }))
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn parse_content_range(value: Option<&str>) -> Option<(u64, u64, u64)> {
    let text = value?;
    let rest = text.trim().strip_prefix("bytes")?.trim();
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.trim().split_once('-')?;
    Some((
        start.trim().parse().ok()?,
        end.trim().parse().ok()?,
        total.trim().parse().ok()?,
    ))
}

/// 一次请求：整个请求在工作线程执行，主线程按空闲超时看护；失败时断点文件保留。
///
/// 被空闲超时放弃时：先在写保护下标记放弃（旧线程此后不再触碰文件），
/// 再尽力汇合工作线程（超时兜底），然后才允许下一个尝试重启文件。
fn fetch_attempt(
    client: &Client,
    url: &str,
    partial: &Path,
    expected: u64,
    meter: &mut Meter,
    idle_timeout_secs: u64,
    file_lock: &Arc<Mutex<()>>,
) -> Result<(), AttemptError> {
    let guard = Arc::new(AttemptGuard::new(Arc::clone(file_lock)));
    let (tx, rx): (Sender<WorkerMsg>, Receiver<WorkerMsg>) = mpsc::channel();
    let worker_client = client.clone();
    let worker_url = url.to_string();
    let worker_partial = partial.to_path_buf();
    let worker_guard = Arc::clone(&guard);
    let handle = thread::spawn(move || {
        let result = fetch_one(
            &worker_client,
            &worker_url,
            &worker_partial,
            expected,
            &worker_guard,
            &tx,
        );
        let _ = tx.send(WorkerMsg::Done(result));
    });

    let idle = Duration::from_secs(idle_timeout_secs.clamp(1, 86_400));
    let mut outcome: Option<Result<(), AttemptError>> = None;
    loop {
        match rx.recv_timeout(idle) {
            Ok(WorkerMsg::Progress(done)) => meter.report("downloading", done, expected, false),
            Ok(WorkerMsg::Done(result)) => {
                outcome = Some(result);
                break;
            }
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    match outcome {
        Some(result) => result,
        // 空闲超时或工作线程失联：放弃本次尝试。
        None => {
            guard.abandon();
            // 尽力汇合工作线程；超时兜底（写保护保证它醒来后也不会碰文件）。
            let deadline = Instant::now() + Duration::from_millis(800);
            while !handle.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
            Err(AttemptError::Other)
        }
    }
}

/// 单次请求的下载过程（在工作线程执行）。
///
/// 所有对 `<目标>.partial` 的访问（截断 / 重建 / 追加 / 写入）都在写保护下进行：
/// 被放弃的尝试即使醒来，也无法再触碰文件。
fn fetch_one(
    client: &Client,
    url: &str,
    partial: &Path,
    expected: u64,
    guard: &AttemptGuard,
    tx: &Sender<WorkerMsg>,
) -> Result<(), AttemptError> {
    let offset = file_len(partial);
    if offset == expected {
        return Ok(());
    }
    let mut req = client.get(url);
    if offset > 0 {
        req = req.header(RANGE, format!("bytes={offset}-"));
    }
    let classify = |e: &reqwest::Error| {
        if e.is_redirect() {
            AttemptError::Insecure
        } else {
            AttemptError::Other
        }
    };
    let mut resp: Response = req.send().map_err(|e| classify(&e))?;
    let status = resp.status();

    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        if offset >= expected {
            return Ok(());
        }
        // 断点与服务器不一致：丢弃后重来。
        let _ = guard.access(|| fs::remove_file(partial));
        return Err(AttemptError::Other);
    }
    if status != StatusCode::OK && status != StatusCode::PARTIAL_CONTENT {
        return Err(AttemptError::Other);
    }
    if let Some(ct) = resp.headers().get(CONTENT_TYPE) {
        let ct = ct.to_str().unwrap_or("");
        if ct.contains("text/html") || ct.contains("application/json") {
            return Err(AttemptError::Other);
        }
    }

    let mut start = 0u64;
    if status == StatusCode::PARTIAL_CONTENT {
        let range = parse_content_range(
            resp.headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
        );
        match range {
            Some((s, _e, total)) if s == offset && total == expected => start = s,
            _ => return Err(AttemptError::Other),
        }
    } else if let Some(len) = resp.content_length() {
        // 服务器不支持断点：从头开始。
        if len != expected {
            return Err(AttemptError::Other);
        }
    }

    let mut file: File = guard.access(|| {
        if start == 0 {
            // 从头开始：在写保护下截断重建。
            let _ = fs::remove_file(partial);
            File::create(partial)
        } else {
            // 断点续传：顺序大块追加。
            OpenOptions::new().create(true).append(true).open(partial)
        }
    })?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut written = start;
    loop {
        let n = resp.read(&mut buf).map_err(|_| AttemptError::Other)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > expected {
            let _ = guard.access(|| fs::remove_file(partial));
            return Err(AttemptError::Other);
        }
        guard.access(|| file.write_all(&buf[..n]))?;
        let _ = tx.send(WorkerMsg::Progress(written));
    }
    guard.access(|| file.flush())?;
    if written != expected {
        return Err(AttemptError::Other);
    }
    Ok(())
}

fn hash_with_progress(path: &Path, total: u64, meter: &mut Meter) -> Result<String, CoreError> {
    let mut file = File::open(path).map_err(|e| CoreError::from_io(&e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; crate::fsutil::COPY_BUF];
    let mut done: u64 = 0;
    loop {
        let n = file.read(&mut buf).map_err(|e| CoreError::from_io(&e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        meter.report("verifying", done, total, false);
    }
    Ok(verify::hex_lower(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn partial_is_next_to_target() {
        assert_eq!(
            partial_path("C:\\models\\big.gguf"),
            PathBuf::from("C:\\models\\big.gguf.partial")
        );
        assert_eq!(partial_path("/x/y.bin"), PathBuf::from("/x/y.bin.partial"));
    }

    #[test]
    fn rejects_insecure_urls() {
        let insecure = Err(CoreError::new(CODE_INSECURE_URL, MSG_INSECURE_URL));
        assert_eq!(validate_urls(&urls(&["http://a/x"])), insecure);
        assert_eq!(validate_urls(&urls(&["HTTP://a/x"])), insecure);
        assert_eq!(validate_urls(&urls(&["https://user:pass@a/x"])), insecure);
        assert_eq!(validate_urls(&urls(&["https://user@a/x"])), insecure);
        assert_eq!(validate_urls(&urls(&["ftp://a/x"])), insecure);
        assert_eq!(validate_urls(&urls(&["not a url"])), insecure);
        assert_eq!(validate_urls(&[]), Err(CoreError::bad_args()));
        assert!(validate_urls(&urls(&["https://a/x", "https://b/y"])).is_ok());
    }

    #[test]
    fn redirect_only_allows_https() {
        assert!(redirect_allowed(&Url::parse("https://a/x").unwrap()));
        assert!(!redirect_allowed(&Url::parse("http://a/x").unwrap()));
        assert!(!redirect_allowed(&Url::parse("https://u:p@a/x").unwrap()));
    }

    #[test]
    fn proxy_precedence() {
        let env = |map: std::collections::HashMap<&'static str, &'static str>| {
            move |k: &str| map.get(k).map(|v| v.to_string())
        };
        let empty = env(std::collections::HashMap::new());
        assert_eq!(pick_proxy(None, &empty), None);
        assert_eq!(pick_proxy(Some("  "), &empty), None);

        let mut map = std::collections::HashMap::new();
        map.insert("HTTPS_PROXY", "https://env-https");
        map.insert("HTTP_PROXY", "http://env-http");
        let get = env(map);
        assert_eq!(
            pick_proxy(None, &get).as_deref(),
            Some("https://env-https"),
            "HTTPS_PROXY 优先"
        );
        assert_eq!(
            pick_proxy(Some("http://cli"), &get).as_deref(),
            Some("http://cli"),
            "--proxy 优先于环境变量"
        );

        let mut map = std::collections::HashMap::new();
        map.insert("http_proxy", "http://env-lower");
        let get = env(map);
        assert_eq!(pick_proxy(None, &get).as_deref(), Some("http://env-lower"));
    }

    #[test]
    fn default_net_options_match_contract() {
        let net = NetOptions::default();
        assert_eq!(net.connect_timeout_secs, 30);
        assert_eq!(net.idle_timeout_secs, 60);
        assert_eq!(net.attempts_per_source, 3);
        assert!(net.proxy.is_none());
    }

    #[test]
    fn build_client_rejects_bad_proxy() {
        let net = NetOptions {
            proxy: Some(":::not a proxy".to_string()),
            ..NetOptions::default()
        };
        let err = build_client(&net).err().expect("非法代理应报错");
        assert_eq!(err, CoreError::bad_args());
    }

    #[test]
    fn disk_full_io_errors_are_detected() {
        // Windows ERROR_DISK_FULL(112) / ERROR_HANDLE_DISK_FULL(39)；类 Unix ENOSPC(28)。
        for code in [28i32, 39, 112] {
            let e = std::io::Error::from_raw_os_error(code);
            assert_eq!(
                map_io(&e),
                AttemptError::DiskFull,
                "OS 错误码 {code} 应视为磁盘满"
            );
        }
        let kind_full = std::io::Error::new(std::io::ErrorKind::StorageFull, "x");
        assert_eq!(map_io(&kind_full), AttemptError::DiskFull);
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "x");
        assert_eq!(map_io(&denied), AttemptError::Other);
    }

    #[test]
    fn disk_full_maps_to_disk_full_message() {
        assert_eq!(
            outcome_error(AttemptError::DiskFull),
            CoreError::new(CODE_DISK_FULL, MSG_DISK_FULL)
        );
        assert_eq!(
            outcome_error(AttemptError::Other),
            CoreError::new(CODE_DOWNLOAD_FAILED, MSG_DOWNLOAD_FAILED)
        );
        assert_eq!(
            outcome_error(AttemptError::Insecure),
            CoreError::new(CODE_INSECURE_URL, MSG_INSECURE_URL)
        );
    }

    #[test]
    fn abandoned_attempt_cannot_touch_the_file() {
        // 写保护时序：放弃后，即使工作线程醒来，任何文件操作都被拒绝。
        let guard = AttemptGuard::new(Arc::new(Mutex::new(())));
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        fs::create_dir_all(&base).unwrap();
        let dir = base.join("guard-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.partial");
        assert!(guard.access(|| File::create(&path)).is_ok());
        guard.abandon();
        assert!(
            guard.access(|| File::create(&path)).is_err(),
            "放弃后不得再创建/截断"
        );
        assert!(
            guard.access(|| fs::remove_file(&path)).is_err(),
            "放弃后不得再删除"
        );
        let mut f = File::create(&path).unwrap();
        assert!(
            guard.access(|| f.write_all(b"x")).is_err(),
            "放弃后不得再写入"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
