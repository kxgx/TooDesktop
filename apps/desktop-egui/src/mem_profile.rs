//! 内存分层剖析的无侵入日志（`TOO_MEM_PROFILE=1` 时把工作集/私有字节打印到 stderr）。
//!
//! 正常启动不产生输出，也不改变任何渲染行为；用于复现
//! `docs/memory-profile-report.md` 的分层成本表。字体文件映射/缓存目录的开关见
//! `skia_painter::fonts`（`TOO_FONT_MMAP_DISABLE`、`TOO_FONT_CACHE_DIR`）。

use std::sync::OnceLock;

/// 剖析模式是否开启（环境变量存在即开启）。
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TOO_MEM_PROFILE").is_some())
}

/// 读取一个布尔环境开关（存在即开启）。
pub fn flag(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// 打印当前进程工作集/私有字节（MiB），并附上可读的阶段标签。
pub fn log(label: &str) {
    if !enabled() {
        return;
    }
    let ws = crate::skia_painter::gpu::process_memory_mib().0;
    let private = crate::skia_painter::gpu::process_private_mib();
    eprintln!("[mem] {label:<40} ws={ws:7.2} MiB  private={private:7.2} MiB");
}

/// 记录每帧调用次数，前 3 帧打印内存（用于对齐「首帧→空闲」）。
pub fn tick(label: &str) {
    if !enabled() {
        return;
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    let n = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 3 {
        log(&format!("{label} frame {n}"));
    }
}
