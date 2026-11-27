//! NDJSON 输出与进度节流。
//!
//! 每行一条 JSON：
//! - 进度：`{"progress":{...}}`
//! - 成功：`{"ok":true,"op":"<子命令>","data":{...}}`
//! - 失败：`{"ok":false,"op":"<子命令>","error":{"code":"<机器码>","message":"<用户文案>"}}`

use std::io::Write;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// 进度回调（各子命令共用）。
pub type Sink = dyn Fn(&Value);

/// 初始化控制台编码（仅影响控制台显示，不影响管道输出的 UTF-8 字节）。
pub fn init_console() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Console::SetConsoleOutputCP;
        let _ = SetConsoleOutputCP(65001);
    }
}

fn emit(line: &Value) {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = writeln!(lock, "{line}");
    let _ = lock.flush();
}

/// 输出一行进度事件。
pub fn progress_line(value: &Value) {
    emit(&json!({ "progress": value }));
}

/// 输出结果行（成功）。
pub fn ok_line(op: &str, data: Value) {
    emit(&json!({ "ok": true, "op": op, "data": data }));
}

/// 输出结果行（失败）。
pub fn err_line(op: &str, code: &str, message: &str) {
    emit(&json!({ "ok": false, "op": op, "error": { "code": code, "message": message } }));
}

/// 下载/移动等阶段的进度节流器：约 300ms 一条，并平滑估算速度。
pub struct Meter<'a> {
    sink: &'a Sink,
    last_emit: Instant,
    last_done: u64,
    speed: f64,
}

impl<'a> Meter<'a> {
    pub fn new(sink: &'a Sink) -> Self {
        Meter {
            sink,
            last_emit: Instant::now()
                .checked_sub(Duration::from_secs(10))
                .unwrap_or_else(Instant::now),
            last_done: 0,
            speed: 0.0,
        }
    }

    pub fn report(&mut self, phase: &str, done: u64, total: u64, force: bool) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_emit).as_secs_f64();
        if !force && dt < 0.3 {
            return;
        }
        if dt > 0.0 {
            let instant = (done.saturating_sub(self.last_done) as f64) / dt;
            if self.speed <= 0.0 {
                self.speed = instant;
            } else {
                self.speed = self.speed * 0.7 + instant * 0.3;
            }
        }
        self.last_emit = now;
        self.last_done = done;
        (self.sink)(&json!({
            "phase": phase,
            "completedBytes": done,
            "totalBytes": total,
            "bytesPerSecond": self.speed.round().max(0.0) as u64,
        }));
    }
}
