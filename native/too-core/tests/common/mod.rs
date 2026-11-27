//! 测试公共设施：本地 HTTP 服务器（支持 Range/断点/中断）、归档生成器、CLI 运行器。
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::Value;

// ---------------------------------------------------------------- 归档生成

/// 计算 CRC32（IEEE）。
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn push_octal(out: &mut [u8], value: u64) {
    let width = out.len() - 1;
    let s = format!("{:0width$o}", value);
    let bytes = s.as_bytes();
    let start = width.saturating_sub(bytes.len());
    out[start..start + bytes.len()].copy_from_slice(bytes);
    out[width] = 0;
}

/// 生成一个 ustar 条目头（512 字节）。
pub fn tar_header(name: &str, size: u64, typeflag: u8, linkname: &str) -> Vec<u8> {
    let mut h = vec![0u8; 512];
    let name_bytes = name.as_bytes();
    h[..name_bytes.len()].copy_from_slice(name_bytes);
    push_octal(&mut h[100..108], 0o644);
    push_octal(&mut h[108..116], 0);
    push_octal(&mut h[116..124], 0);
    push_octal(&mut h[124..136], size);
    push_octal(&mut h[136..148], 0);
    for b in &mut h[148..156] {
        *b = b' ';
    }
    h[156] = typeflag;
    let link_bytes = linkname.as_bytes();
    h[157..157 + link_bytes.len()].copy_from_slice(link_bytes);
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    push_octal(&mut h[148..156], sum as u64);
    h[155] = 0;
    h[148..154].copy_from_slice(format!("{:06o}", sum).as_bytes());
    h[154] = 0;
    h[155] = b' ';
    h
}

/// 拼装一个 tar（未压缩）：`entries` 为 (名字, 内容, 类型)；目录/链接内容为空。
pub fn make_tar(entries: &[(&str, &[u8], u8)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data, typeflag) in entries {
        let link = if *typeflag == b'2' { "target.txt" } else { "" };
        out.extend_from_slice(&tar_header(name, data.len() as u64, *typeflag, link));
        out.extend_from_slice(data);
        let pad = (512 - data.len() % 512) % 512;
        out.extend(std::iter::repeat(0u8).take(pad));
    }
    out.extend(std::iter::repeat(0u8).take(1024));
    out
}

/// gzip 压缩。
pub fn gzip(data: &[u8]) -> Vec<u8> {
    use flate2::write::GzEncoder;
    use flate2::Compression;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

/// bzip2 压缩。
pub fn bzip2_compress(data: &[u8]) -> Vec<u8> {
    use bzip2::write::BzEncoder;
    let mut enc = BzEncoder::new(Vec::new(), bzip2::Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

/// 生成 tar.gz。
pub fn make_tar_gz(entries: &[(&str, &[u8], u8)]) -> Vec<u8> {
    gzip(&make_tar(entries))
}

/// 生成 tar.bz2。
pub fn make_tar_bz2(entries: &[(&str, &[u8], u8)]) -> Vec<u8> {
    bzip2_compress(&make_tar(entries))
}

/// 手工拼装 zip（stored，无压缩），名字可为任意字节串。
/// `symlink` 为 true 时按 Unix 符号链接写入外部属性。
pub fn make_zip_raw(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut offsets: Vec<u32> = Vec::new();
    for (name, data, symlink) in entries {
        offsets.push(out.len() as u32);
        let crc = crc32(data);
        let name_bytes = name.as_bytes();
        // 本地文件头
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        // 中央目录项
        let external = if *symlink {
            (0o120777u32) << 16
        } else {
            (0o100644u32) << 16
        };
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes()); // made by Unix
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&external.to_le_bytes());
        central.extend_from_slice(&offsets[offsets.len() - 1].to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    let cd_size = out.len() as u32 - cd_offset;
    let count = entries.len() as u16;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// 常规 zip（文件名正常）。
pub fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let raw: Vec<(&str, &[u8], bool)> = entries.iter().map(|(n, d)| (*n, *d, false)).collect();
    make_zip_raw(&raw)
}

// ---------------------------------------------------------------- HTTP 测试服务器

#[derive(Clone)]
pub enum Behavior {
    /// 正常，支持断点续传。
    Normal,
    /// 不支持断点：总是 200 全量。
    NoRange,
    /// 前 `first_n` 个连接只发送 `bytes` 字节后断开，之后正常。
    DropAfter { first_n: usize, bytes: usize },
    /// 发送头部和前 `after` 字节后挂起（模拟空闲超时场景）。
    Stall { after: usize },
    /// 前 `first_n` 个连接在响应前延迟 `delay_ms` 毫秒（模拟卡在等响应头）。
    StallHead { first_n: usize, delay_ms: u64 },
    /// 前 `first_n` 个连接发送 `bytes` 字节后暂停 `pause_ms`，再补发剩余（模拟旧连接晚到写入）。
    StallResume {
        first_n: usize,
        bytes: usize,
        pause_ms: u64,
    },
    /// 固定返回一个状态码。
    Status(u16),
}

pub struct TestServer {
    pub url: String,
    pub port: u16,
    pub requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl TestServer {
    pub fn start(data: Arc<Vec<u8>>, behavior: Behavior) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let conn_count = Arc::new(AtomicUsize::new(0));
        let (r, s, c) = (requests.clone(), stop.clone(), conn_count);
        let handle = thread::spawn(move || {
            listener.set_nonblocking(true).expect("set nonblocking");
            while !s.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let idx = c.fetch_add(1, Ordering::SeqCst);
                        let data = data.clone();
                        let behavior = behavior.clone();
                        let requests = r.clone();
                        thread::spawn(move || {
                            let _ = handle_conn(stream, &data, &behavior, idx, &requests);
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    // Windows 下非阻塞 accept 会因对端提前断开等返回瞬时错误；
                    // 必须跳过而不能退出循环，否则服务器被意外终止导致后续请求全拒。
                    Err(_) => {
                        thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        });
        TestServer {
            url: format!("http://127.0.0.1:{port}/file.bin"),
            port,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    pub fn request_lines(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_conn(
    mut stream: TcpStream,
    data: &[u8],
    behavior: &Behavior,
    idx: usize,
    requests: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut req = Vec::new();
    let mut buf = [0u8; 1024];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        req.extend_from_slice(&buf[..n]);
        if req.len() > 64 * 1024 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&req);
    let first = text.lines().next().unwrap_or("").to_string();
    let range = text
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
        .map(|l| l.to_string())
        .unwrap_or_default();
    requests.lock().unwrap().push(format!("{first} | {range}"));

    if let Behavior::StallHead { first_n, delay_ms } = *behavior {
        if idx < first_n {
            thread::sleep(Duration::from_millis(delay_ms));
        }
    }

    if let Behavior::Status(code) = *behavior {
        let head = format!("HTTP/1.1 {code} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        stream.write_all(head.as_bytes())?;
        return Ok(());
    }

    // 解析 Range: bytes=N-
    let mut offset: usize = 0;
    let mut ranged = false;
    for line in text.lines() {
        if line.to_ascii_lowercase().starts_with("range:") {
            let spec = line.split(':').nth(1).unwrap_or("").trim();
            if let Some(start) = spec.strip_prefix("bytes=") {
                let start = start.split('-').next().unwrap_or("0");
                offset = start.trim().parse().unwrap_or(0);
                ranged = true;
            }
        }
    }

    let drop_after = match *behavior {
        Behavior::DropAfter { first_n, bytes } if idx < first_n => Some(bytes),
        _ => None,
    };
    let stall_after = match *behavior {
        Behavior::Stall { after } => Some(after),
        _ => None,
    };
    let stall_resume = match *behavior {
        Behavior::StallResume {
            first_n,
            bytes,
            pause_ms,
        } if idx < first_n => Some((bytes, pause_ms)),
        _ => None,
    };
    let no_range = matches!(*behavior, Behavior::NoRange);
    if no_range {
        offset = 0;
        ranged = false;
    }
    let body = &data[offset.min(data.len())..];
    let status = if ranged && offset > 0 { 206 } else { 200 };
    let head = if status == 206 {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
            body.len(),
            offset,
            data.len() - 1,
            data.len()
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        )
    };
    stream.write_all(head.as_bytes())?;
    let body = if status == 206 { body } else { data };
    if let Some(n) = drop_after {
        stream.write_all(&body[..n.min(body.len())])?;
        stream.flush()?;
        // 半关闭（FIN）保证已发字节确定性送达；直接 drop 可能触发 RST 丢失尾部数据。
        let _ = stream.shutdown(std::net::Shutdown::Write);
        return Ok(());
    }
    if let Some(n) = stall_after {
        stream.write_all(&body[..n.min(body.len())])?;
        stream.flush()?;
        // 挂起住连接，模拟「空闲」卡死。
        thread::sleep(Duration::from_secs(30));
        return Ok(());
    }
    if let Some((n, pause_ms)) = stall_resume {
        stream.write_all(&body[..n.min(body.len())])?;
        stream.flush()?;
        thread::sleep(Duration::from_millis(pause_ms));
        // 晚到的尾部数据与真实内容不同：旧连接若违规写入会被立即发现。
        let tail = vec![b'~'; body.len().saturating_sub(n)];
        stream.write_all(&tail)?;
        stream.flush()?;
        return Ok(());
    }
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

// ---------------------------------------------------------------- 其他工具

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(data);
    let out = h.finalize();
    out.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn test_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

pub fn write_file(path: &Path, data: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, data).unwrap();
}

/// 运行 too-core 二进制，返回（退出码, 结果行, 进度行）。
pub fn run_cli(args: &[&str]) -> (i32, Value, Vec<Value>) {
    let output = Command::new(env!("CARGO_BIN_EXE_too-core"))
        .args(args)
        .output()
        .expect("run too-core");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut progress = Vec::new();
    let mut result = Value::Null;
    for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(line) {
            Ok(v) => {
                if v.get("progress").is_some() {
                    progress.push(v);
                } else {
                    result = v;
                }
            }
            Err(_) => {}
        }
    }
    (output.status.code().unwrap_or(-1), result, progress)
}

/// 唯一的测试临时目录（自动清理）。
///
/// 注意：测试进程的文件写入被限制在工作区内，因此临时目录建在 `target/test-tmp` 下。
pub struct TestDir(pub tempfile::TempDir);

impl TestDir {
    pub fn new() -> Self {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        std::fs::create_dir_all(&base).expect("创建测试临时目录");
        TestDir(
            tempfile::Builder::new()
                .tempdir_in(&base)
                .expect("测试临时目录"),
        )
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
}
