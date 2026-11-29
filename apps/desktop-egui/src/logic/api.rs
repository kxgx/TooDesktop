//! 本机 HTTP API（P7）：`packages/core/api.ts` + `docs/local-api.md` 的 Rust 版。
//!
//! - 仅监听 `127.0.0.1` 的随机端口（`TcpListener::bind("127.0.0.1:0")`）。
//! - 连接配置 `数据目录/local-api.json`：`{endpoint, token, protocol:1}`，
//!   2 空格缩进、无结尾换行（与 `JSON.stringify(...,null,2)` 相同）；Windows 上把
//!   DACL 收窄为「仅当前用户 + 受保护（不继承）」，失败时在状态里报告而不阻止启动
//!   （TS 写普通文件；收窄是 Rust 侧增强）。
//! - `POST /v1/commands`，`Authorization: Bearer <64 hex>`；**任何**带 `Origin` 的请求
//!   返回 401（`api.ts:14`），token 用等长常量时间比较。
//! - 正文 ≤ 64 KiB（含则继续、超出 400 `invalid_request`）；请求头/正文读取 10 s 超时，
//!   超时返回 408 JSON 错误体。
//! - 状态码：401 `unauthorized`、404 `not_found`、403 `gui_only`、409 `duplicate_request`、
//!   429 `rate_limited`、400 `invalid_request`、200（命令成功/业务失败都 200，带 `ok`）。
//! - requestId 保存 5 分钟；最多 10000 条，超出后 429（与 `api.ts:21-24` 顺序一致）。
//! - GUI-only 名单：`assistant.*`、`event.package.*`、`character.*`，
//!   以及 `assets.import`、`app.open-data`、`app.copy-diagnostics`、`app.open-logs`；
//!   Rust 侧扩展的 `api.*`/`diagnostics.*` 也只允许 GUI 调用。
//! - 命令执行：`Application` 在 UI 节拍里调用 [`LocalApi::next_command`]，用
//!   [`PendingCommand::reply`] 回写。这样保持「单写者」：HTTP 线程从不直接碰 `Store`。
//!   等待上限 [`ApiOptions::command_timeout`]（TS 无此护栏），超时 503 `busy`。

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::desktop::{Command, Reply};

/// 连接配置文件名（`api.ts:31`）。
pub const API_FILE: &str = "local-api.json";
/// 命令路径。
pub const API_PATH: &str = "/v1/commands";
/// 协议版本。
pub const PROTOCOL: u8 = 1;
/// 正文上限（`api.ts:18`：65536 字符）。
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// 请求头/正文读取超时（`api.ts:28`：10000 ms）。
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// requestId 去重窗口（`api.ts:21`：300000 ms）。
pub const DEDUPE_WINDOW: Duration = Duration::from_secs(300);
/// requestId 表上限（`api.ts:23`：10000）。
pub const MAX_SEEN_REQUESTS: usize = 10_000;
/// 单条命令等待上限（Rust 侧护栏；避免 UI 停泵时线程永久挂起）。
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(600);
/// 请求头上限（Node 默认 16 KiB；超出直接 400）。
pub const MAX_HEADER_BYTES: usize = 16 * 1024;

/// API 选项（生产默认值 = TS；测试可缩小窗口/上限/超时）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiOptions {
    /// 请求头/正文读取超时。
    pub read_timeout: Duration,
    /// requestId 去重窗口。
    pub dedupe_window: Duration,
    /// requestId 表上限。
    pub max_seen: usize,
    /// 命令等待上限。
    pub command_timeout: Duration,
    /// 正文上限。
    pub max_body: usize,
}

impl Default for ApiOptions {
    fn default() -> Self {
        Self {
            read_timeout: READ_TIMEOUT,
            dedupe_window: DEDUPE_WINDOW,
            max_seen: MAX_SEEN_REQUESTS,
            command_timeout: COMMAND_TIMEOUT,
            max_body: MAX_BODY_BYTES,
        }
    }
}

/// `local-api.json` 的内容（字段顺序同 TS）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiTokenFile {
    /// `http://127.0.0.1:<port>/v1/commands`。
    pub endpoint: String,
    /// 64 位小写十六进制。
    pub token: String,
    /// 协议版本（1）。
    pub protocol: u8,
}

impl ApiTokenFile {
    /// 读连接配置（客户端/测试用）。
    pub fn read(path: &Path) -> io::Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        serde_json::from_str(&raw)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
    }
}

/// 等待 Application 执行的命令。
pub struct PendingCommand {
    /// 已严格解析的命令。
    pub command: Command,
    /// 请求 id（原样回写）。
    pub request_id: String,
    reply: SyncSender<Reply>,
}

impl PendingCommand {
    /// 回写执行结果（消费；失败不影响 HTTP 线程）。
    pub fn reply(self, reply: Reply) {
        let _ = self.reply.send(reply);
    }
}

/// 运行状态（`api.status`）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiStatus {
    /// 监听中。
    pub running: bool,
    /// 连接地址。
    pub endpoint: String,
    /// 端口。
    pub port: u16,
    /// 协议版本。
    pub protocol: u8,
    /// 连接配置文件。
    pub token_file: String,
    /// 配置文件 DACL 已收窄（仅 Windows 有意义）。
    pub token_file_secured: bool,
    /// 收到的 HTTP 请求数。
    pub requests: u64,
    /// 被拒绝的请求数（401/403/404/409/429/400）。
    pub rejected: u64,
    /// 服务端错误数（400 之外的解析/命令超时）。
    pub errors: u64,
    /// 等待 UI 执行的命令数。
    pub queue: usize,
    /// 去重表大小。
    pub seen: usize,
    /// 最近一条错误。
    pub last_error: Option<String>,
}

struct ApiState {
    token: String,
    options: ApiOptions,
    seen: Mutex<HashMap<String, Instant>>,
    queue: Mutex<VecDeque<PendingCommand>>,
    shutdown: AtomicBool,
    requests: AtomicU64,
    rejected: AtomicU64,
    errors: AtomicU64,
    last_error: Mutex<Option<String>>,
    token_file_secured: AtomicBool,
}

impl ApiState {
    fn record_error(&self, message: impl Into<String>) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut slot) = self.last_error.lock() {
            *slot = Some(message.into());
        }
    }
}

/// 本机 HTTP API 实例。
pub struct LocalApi {
    state: Arc<ApiState>,
    listener_thread: Option<JoinHandle<()>>,
    endpoint: String,
    port: u16,
    token_file: PathBuf,
}

impl LocalApi {
    /// 启动：绑定随机端口、生成 token、写连接配置、起监听线程。
    pub fn start(root: &Path, options: ApiOptions) -> io::Result<Self> {
        std::fs::create_dir_all(root)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let endpoint = format!("http://127.0.0.1:{port}{API_PATH}");
        let token = random_token();
        let token_file = root.join(API_FILE);
        let secured = write_token_file(&token_file, &endpoint, &token)?;
        let state = Arc::new(ApiState {
            token,
            options,
            seen: Mutex::new(HashMap::new()),
            queue: Mutex::new(VecDeque::new()),
            shutdown: AtomicBool::new(false),
            requests: AtomicU64::new(0),
            rejected: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            last_error: Mutex::new(None),
            token_file_secured: AtomicBool::new(secured),
        });
        let accept_state = state.clone();
        let listener_thread = thread::Builder::new()
            .name("local-api".to_string())
            .spawn(move || serve(listener, accept_state))
            .map_err(|error| io::Error::new(io::ErrorKind::Other, error.to_string()))?;
        Ok(Self {
            state,
            listener_thread: Some(listener_thread),
            endpoint,
            port,
            token_file,
        })
    }

    /// 连接地址。
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// 端口。
    pub fn port(&self) -> u16 {
        self.port
    }

    /// 连接配置文件。
    pub fn token_file(&self) -> &Path {
        &self.token_file
    }

    /// token（测试；不要写日志）。
    #[cfg(test)]
    pub(crate) fn token(&self) -> &str {
        &self.state.token
    }

    /// 取走一条等待执行的命令（UI 节拍调用）。
    pub fn next_command(&self) -> Option<PendingCommand> {
        self.state
            .queue
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_front())
    }

    /// 待执行命令数。
    pub fn queued(&self) -> usize {
        self.state
            .queue
            .lock()
            .map(|queue| queue.len())
            .unwrap_or(0)
    }

    /// 状态。
    pub fn status(&self) -> ApiStatus {
        ApiStatus {
            running: !self.state.shutdown.load(Ordering::SeqCst),
            endpoint: self.endpoint.clone(),
            port: self.port,
            protocol: PROTOCOL,
            token_file: self.token_file.display().to_string(),
            token_file_secured: self.state.token_file_secured.load(Ordering::SeqCst),
            requests: self.state.requests.load(Ordering::Relaxed),
            rejected: self.state.rejected.load(Ordering::Relaxed),
            errors: self.state.errors.load(Ordering::Relaxed),
            queue: self.queued(),
            seen: self.state.seen.lock().map(|seen| seen.len()).unwrap_or(0),
            last_error: self
                .state
                .last_error
                .lock()
                .ok()
                .and_then(|error| error.clone()),
        }
    }

    /// 停止监听（幂等；Drop 也会调用）。
    pub fn shutdown(&mut self) {
        self.state.shutdown.store(true, Ordering::SeqCst);
        if let Some(thread) = self.listener_thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for LocalApi {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 生成 64 位小写十六进制 token（等价 `randomBytes(32).toString('hex')`）。
pub fn random_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// 写连接配置（2 空格缩进、无结尾换行）+ 收窄权限。返回 DACL 是否收窄成功。
pub fn write_token_file(path: &Path, endpoint: &str, token: &str) -> io::Result<bool> {
    let content = serde_json::to_string_pretty(&ApiTokenFile {
        endpoint: endpoint.to_string(),
        token: token.to_string(),
        protocol: PROTOCOL,
    })
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    drop(file);
    Ok(restrict_token_file(path).is_ok())
}

/// 连接配置的 DACL 是否已收窄为「仅当前用户 + 受保护」（Windows）。
#[cfg(windows)]
pub fn token_file_secured(path: &Path) -> bool {
    windows_acl::is_owner_only(path)
}

/// 非 Windows：没有 ACL 语义。
#[cfg(not(windows))]
pub fn token_file_secured(_path: &Path) -> bool {
    false
}

#[cfg(windows)]
fn restrict_token_file(path: &Path) -> io::Result<()> {
    windows_acl::restrict_to_current_user(path)
}

#[cfg(not(windows))]
fn restrict_token_file(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Windows ACL：把文件 DACL 收窄为当前用户的单个 ACE 并禁止继承。
#[cfg(windows)]
mod windows_acl {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
    use windows_sys::Win32::Security::Authorization::{
        GetNamedSecurityInfoW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        AclSizeInformation, AddAccessAllowedAce, EqualSid, GetAce, GetAclInformation, GetLengthSid,
        GetSecurityDescriptorControl, GetSecurityDescriptorDacl, GetTokenInformation,
        InitializeAcl, InitializeSecurityDescriptor, SetSecurityDescriptorDacl, ACCESS_ALLOWED_ACE,
        ACL, ACL_REVISION, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_DESCRIPTOR,
        SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// 当前进程用户的 SID（缓冲 + 指针，Drop 前一直有效）。
    struct UserSid {
        _buffer: Vec<u64>,
        sid: PSID,
    }

    impl UserSid {
        fn load() -> io::Result<Self> {
            let mut token = std::ptr::null_mut();
            let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut needed = 0u32;
            unsafe {
                GetTokenInformation(
                    token,
                    windows_sys::Win32::Security::TokenUser,
                    std::ptr::null_mut(),
                    0,
                    &mut needed,
                );
            }
            if needed == 0 {
                let error = io::Error::last_os_error();
                unsafe { windows_sys::Win32::Foundation::CloseHandle(token) };
                return Err(error);
            }
            let words = (needed as usize + 7) / 8;
            let mut buffer = vec![0u64; words];
            let ok = unsafe {
                GetTokenInformation(
                    token,
                    windows_sys::Win32::Security::TokenUser,
                    buffer.as_mut_ptr() as *mut std::ffi::c_void,
                    needed,
                    &mut needed,
                )
            };
            unsafe { windows_sys::Win32::Foundation::CloseHandle(token) };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let token_user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
            Ok(Self {
                _buffer: buffer,
                sid: token_user.User.Sid,
            })
        }

        fn as_ptr(&self) -> PSID {
            self.sid
        }

        fn len(&self) -> u32 {
            unsafe { GetLengthSid(self.sid) }
        }
    }

    fn build_acl(sid: &UserSid) -> io::Result<(Vec<u32>, *mut ACL)> {
        let sid_len = sid.len() as usize;
        let bytes =
            std::mem::size_of::<ACL>() + std::mem::size_of::<ACCESS_ALLOWED_ACE>() + sid_len + 16;
        let mut storage = vec![0u32; (bytes + 3) / 4];
        let acl = storage.as_mut_ptr() as *mut ACL;
        let length = (storage.len() * 4) as u32;
        if unsafe { InitializeAcl(acl, length, ACL_REVISION) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, sid.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((storage, acl))
    }

    /// 收紧为「当前用户：完全控制」，并设置 `PROTECTED_DACL`（不继承）。
    pub fn restrict_to_current_user(path: &Path) -> io::Result<()> {
        let sid = UserSid::load()?;
        let (_storage, acl) = build_acl(&sid)?;
        let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
        let descriptor_ptr = &mut descriptor as *mut _ as PSECURITY_DESCRIPTOR;
        if unsafe { InitializeSecurityDescriptor(descriptor_ptr, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { SetSecurityDescriptorDacl(descriptor_ptr, 1, acl, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let name = wide(path);
        let status = unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                acl,
                std::ptr::null(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }

    /// 读取 DACL 校验：受保护、恰好 1 个允许 ACE、SID = 当前用户。
    pub fn is_owner_only(path: &Path) -> bool {
        let Ok(sid) = UserSid::load() else {
            return false;
        };
        let name = wide(path);
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let status = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        if status != ERROR_SUCCESS || descriptor.is_null() {
            return false;
        }
        let mut control = 0u16;
        let mut revision = 0u32;
        let protected = unsafe {
            GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) != 0
                && control & SE_DACL_PROTECTED != 0
        };
        let mut present = 0i32;
        let mut defaulted = 0i32;
        let mut acl: *mut ACL = std::ptr::null_mut();
        let dacl_ok = unsafe {
            GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted) != 0
                && present != 0
                && !acl.is_null()
        };
        let mut owner_only = false;
        if protected && dacl_ok {
            let mut info: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
            let ok = unsafe {
                GetAclInformation(
                    acl,
                    &mut info as *mut _ as *mut std::ffi::c_void,
                    std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                    AclSizeInformation,
                )
            };
            if ok != 0 && info.AceCount == 1 {
                let mut ace: *mut std::ffi::c_void = std::ptr::null_mut();
                if unsafe { GetAce(acl, 0, &mut ace) } != 0 && !ace.is_null() {
                    let allowed = unsafe { &*(ace as *const ACCESS_ALLOWED_ACE) };
                    // ACCESS_ALLOWED_ACE_TYPE = 0。
                    if allowed.Header.AceType == 0 {
                        let ace_sid = &allowed.SidStart as *const u32 as PSID;
                        owner_only = unsafe { EqualSid(ace_sid, sid.as_ptr()) } != 0;
                    }
                }
            }
        }
        unsafe { LocalFree(descriptor) };
        owner_only
    }
}

fn serve(listener: TcpListener, state: Arc<ApiState>) {
    while !state.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                // Windows 上 `accept` 返回的 socket 会继承 listener 的非阻塞属性。
                // 必须显式恢复阻塞，否则 `handle_connection` 里设置的读超时不会生效，
                // 分段到达的正文会在 `read_body` 中立刻读到 WouldBlock 并被误判成
                // ReadTimeout（408）；并发/负载高时表现为大正文请求偶发失败。
                let _ = stream.set_nonblocking(false);
                let state = state.clone();
                let _ = thread::Builder::new()
                    .name("local-api-conn".to_string())
                    .spawn(move || handle_connection(stream, state));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                if state.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

struct RequestHead {
    method: String,
    target: String,
    headers: HashMap<String, String>,
}

enum RequestError {
    Unauthorized,
    NotFound,
    GuiOnly,
    Duplicate,
    RateLimited,
    Invalid(String),
    ReadTimeout,
}

impl RequestError {
    fn status(&self) -> u16 {
        match self {
            RequestError::Unauthorized => 401,
            RequestError::NotFound => 404,
            RequestError::GuiOnly => 403,
            RequestError::Duplicate => 409,
            RequestError::RateLimited => 429,
            RequestError::Invalid(_) => 400,
            RequestError::ReadTimeout => 408,
        }
    }

    fn body(&self) -> Value {
        match self {
            RequestError::Unauthorized => json!({"ok": false, "code": "unauthorized"}),
            RequestError::NotFound => json!({"ok": false, "code": "not_found"}),
            RequestError::GuiOnly => json!({"ok": false, "code": "gui_only"}),
            RequestError::Duplicate => json!({"ok": false, "code": "duplicate_request"}),
            RequestError::RateLimited => json!({"ok": false, "code": "rate_limited"}),
            RequestError::Invalid(message) => {
                json!({"ok": false, "code": "invalid_request", "error": message})
            }
            RequestError::ReadTimeout => json!({
                "ok": false,
                "code": "timeout",
                "error": "读取请求超时",
            }),
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: Arc<ApiState>) {
    let _ = stream.set_read_timeout(Some(state.options.read_timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let (head, leftover) = match read_head(&mut stream, state.options.read_timeout) {
        Ok(head) => head,
        Err(RequestError::ReadTimeout) => {
            state.rejected.fetch_add(1, Ordering::Relaxed);
            send_json(&mut stream, 408, &RequestError::ReadTimeout.body());
            return;
        }
        Err(error) => {
            state.rejected.fetch_add(1, Ordering::Relaxed);
            send_json(&mut stream, error.status(), &error.body());
            return;
        }
    };
    state.requests.fetch_add(1, Ordering::Relaxed);
    // 授权先于路由（`api.ts:14`）：有 Origin 一律 401。
    if head.headers.contains_key("origin") || !authorized(&head.headers, &state.token) {
        state.rejected.fetch_add(1, Ordering::Relaxed);
        send_json(&mut stream, 401, &RequestError::Unauthorized.body());
        return;
    }
    if head.method != "POST" || head.target != API_PATH {
        state.rejected.fetch_add(1, Ordering::Relaxed);
        send_json(&mut stream, 404, &RequestError::NotFound.body());
        return;
    }
    let body = match read_body(&mut stream, &head.headers, &leftover, &state.options) {
        Ok(body) => body,
        Err(error) => {
            state.rejected.fetch_add(1, Ordering::Relaxed);
            let status = error.status();
            send_json(&mut stream, status, &error.body());
            return;
        }
    };
    let (request_id, command_value) = match parse_envelope(&body) {
        Ok(parsed) => parsed,
        Err((status, message)) => {
            state.rejected.fetch_add(1, Ordering::Relaxed);
            let error = RequestError::Invalid(message);
            send_json(&mut stream, status, &error.body());
            return;
        }
    };
    // GUI-only 名单按原始 type 判定（先于去重；TS 先过 zod commandSchema，
    // 这里对 `app.*` 等 Rust 未实现的 GUI 命令也保持 403）。
    let kind = command_value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if is_gui_only(kind) {
        state.rejected.fetch_add(1, Ordering::Relaxed);
        send_json(&mut stream, 403, &RequestError::GuiOnly.body());
        return;
    }
    let command = match Command::from_json(&command_value) {
        Ok(command) => command,
        Err(error) => {
            state.rejected.fetch_add(1, Ordering::Relaxed);
            let body = RequestError::Invalid(error.message.clone()).body();
            send_json(&mut stream, 400, &body);
            return;
        }
    };
    if let Err(error) = reserve_request_id(&state, &request_id) {
        state.rejected.fetch_add(1, Ordering::Relaxed);
        send_json(&mut stream, error.status(), &error.body());
        return;
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    let pending = PendingCommand {
        command,
        request_id: request_id.clone(),
        reply: sender,
    };
    if let Ok(mut queue) = state.queue.lock() {
        queue.push_back(pending);
    } else {
        state.record_error("命令队列不可用");
        send_json(&mut stream, 503, &json!({"ok": false, "code": "busy"}));
        return;
    }
    match receiver.recv_timeout(state.options.command_timeout) {
        Ok(reply) => {
            if !reply.ok {
                state.record_error(
                    reply
                        .error
                        .clone()
                        .unwrap_or_else(|| "命令执行失败".to_string()),
                );
            }
            let payload = response_payload(&request_id, &reply);
            send_json(&mut stream, 200, &payload);
        }
        Err(RecvTimeoutError::Timeout) => {
            state.record_error("本机接口等待命令执行超时");
            send_json(
                &mut stream,
                503,
                &json!({
                    "ok": false,
                    "code": "busy",
                    "error": "本机接口等待命令执行超时",
                }),
            );
        }
        Err(RecvTimeoutError::Disconnected) => {
            state.record_error("应用正在退出");
            send_json(
                &mut stream,
                503,
                &json!({"ok": false, "code": "closing", "error": "应用正在退出"}),
            );
        }
    }
}

fn response_payload(request_id: &str, reply: &Reply) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("v".to_string(), Value::from(PROTOCOL));
    map.insert("requestId".to_string(), Value::from(request_id));
    map.insert("ok".to_string(), Value::from(reply.ok));
    if let Some(data) = &reply.data {
        map.insert("data".to_string(), data.clone());
    }
    if let Some(error) = &reply.error {
        map.insert("error".to_string(), Value::from(error.clone()));
    }
    if let Some(code) = &reply.code {
        map.insert("code".to_string(), Value::from(code.clone()));
    }
    Value::Object(map)
}

fn authorized(headers: &HashMap<String, String>, token: &str) -> bool {
    let Some(value) = headers.get("authorization") else {
        return false;
    };
    let supplied = value.strip_prefix("Bearer ").unwrap_or(value);
    timing_safe_eq(supplied.as_bytes(), token.as_bytes())
}

/// 等长常量时间比较（TS `timingSafeEqual` + 长度检查）。
pub fn timing_safe_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

fn read_head(
    stream: &mut TcpStream,
    timeout: Duration,
) -> Result<(RequestHead, Vec<u8>), RequestError> {
    let deadline = Instant::now() + timeout;
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(end) = find_header_end(&buffer) {
            let head_text = String::from_utf8_lossy(&buffer[..end]).into_owned();
            let head = parse_head(&head_text)?;
            // 头部之后读到的字节可能已经是正文的一部分，必须交给 read_body。
            let leftover = buffer[end + 4..].to_vec();
            return Ok((head, leftover));
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Err(RequestError::Invalid("请求头超过大小限制".to_string()));
        }
        if Instant::now() > deadline {
            return Err(RequestError::ReadTimeout);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(RequestError::Invalid("请求不完整".to_string())),
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.kind() == io::ErrorKind::TimedOut =>
            {
                return Err(RequestError::ReadTimeout)
            }
            Err(error) => return Err(RequestError::Invalid(format!("读取请求失败：{error}"))),
        }
    }
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn parse_head(text: &str) -> Result<RequestHead, RequestError> {
    let mut lines = text.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Err(RequestError::Invalid("请求行缺失".to_string()));
    };
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(_version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(RequestError::Invalid("请求行格式不正确".to_string()));
    };
    let mut headers = HashMap::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
    }
    Ok(RequestHead {
        method: method.to_string(),
        target: target.to_string(),
        headers,
    })
}

fn read_body(
    stream: &mut TcpStream,
    headers: &HashMap<String, String>,
    leftover: &[u8],
    options: &ApiOptions,
) -> Result<Vec<u8>, RequestError> {
    if headers.contains_key("transfer-encoding") {
        return Err(RequestError::Invalid(
            "本机接口暂不支持分块请求体".to_string(),
        ));
    }
    let length = match headers.get("content-length") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| RequestError::Invalid("Content-Length 不正确".to_string()))?,
        None => 0,
    };
    if length > options.max_body {
        return Err(RequestError::Invalid("请求超过大小限制".to_string()));
    }
    let mut body = Vec::with_capacity(length);
    body.extend_from_slice(&leftover[..leftover.len().min(length)]);
    let deadline = Instant::now() + options.read_timeout;
    while body.len() < length {
        if Instant::now() > deadline {
            return Err(RequestError::ReadTimeout);
        }
        let mut chunk = vec![0u8; (length - body.len()).min(8192)];
        match stream.read(&mut chunk) {
            Ok(0) => return Err(RequestError::Invalid("请求正文不完整".to_string())),
            Ok(count) => body.extend_from_slice(&chunk[..count]),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.kind() == io::ErrorKind::TimedOut =>
            {
                return Err(RequestError::ReadTimeout)
            }
            Err(error) => return Err(RequestError::Invalid(format!("读取请求失败：{error}"))),
        }
    }
    Ok(body)
}

/// 严格信封解析（`api.ts:10`：`{v:1, requestId: uuid, command}`，未知字段拒绝）。
/// 只做信封结构校验，命令本身由 `Command::from_json` 在 GUI-only 判定之后解析。
fn parse_envelope(body: &[u8]) -> Result<(String, Value), (u16, String)> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|error| (400, format!("请求 JSON 格式不正确：{error}")))?;
    let Value::Object(mut map) = value else {
        return Err((400, "请求必须是 JSON 对象".to_string()));
    };
    if map.len() != 3 {
        return Err((400, "请求字段必须是 v、requestId、command".to_string()));
    }
    let version = map
        .remove("v")
        .ok_or_else(|| (400, "请求缺少 v".to_string()))?;
    if version.as_u64() != Some(PROTOCOL as u64) {
        return Err((400, "请求协议版本必须是 1".to_string()));
    }
    let request_id = map
        .remove("requestId")
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or_else(|| (400, "requestId 必须是字符串".to_string()))?;
    if Uuid::parse_str(&request_id).is_err() {
        return Err((400, "requestId 必须是 UUID".to_string()));
    }
    let command = map
        .remove("command")
        .ok_or_else(|| (400, "请求缺少 command".to_string()))?;
    if !command.is_object() {
        return Err((400, "command 必须是对象".to_string()));
    }
    if command.get("type").and_then(Value::as_str).is_none() {
        return Err((400, "command 缺少 type".to_string()));
    }
    Ok((request_id, command))
}

/// GUI-only 判定（`api.ts:20`）。
pub fn is_gui_only(kind: &str) -> bool {
    kind.starts_with("assistant.")
        || kind.starts_with("event.package.")
        || kind.starts_with("character.")
        || kind.starts_with("api.")
        || kind.starts_with("diagnostics.")
        || matches!(
            kind,
            "assets.import" | "app.open-data" | "app.copy-diagnostics" | "app.open-logs"
        )
}

fn reserve_request_id(state: &ApiState, request_id: &str) -> Result<(), RequestError> {
    let mut seen = state
        .seen
        .lock()
        .map_err(|_| RequestError::Invalid("去重表不可用".to_string()))?;
    let now = Instant::now();
    seen.retain(|_, recorded| now.duration_since(*recorded) <= state.options.dedupe_window);
    if seen.contains_key(request_id) {
        return Err(RequestError::Duplicate);
    }
    if seen.len() > state.options.max_seen {
        return Err(RequestError::RateLimited);
    }
    seen.insert(request_id.to_string(), now);
    Ok(())
}

fn send_json(stream: &mut TcpStream, status: u16, payload: &Value) {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        409 => "Conflict",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Cache-Control: no-store\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests;
