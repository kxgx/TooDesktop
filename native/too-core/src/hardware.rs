//! `hardware`：DXGI 显卡枚举与选择。
//!
//! 选择规则（修复「核显共享显存顶掉独显」）：
//! 1. 只按独立显存（DedicatedVideoMemory）排序取最大；
//! 2. 无独立显存的适配器（核显 / 虚拟）不参与主排序；
//! 3. 全部为核显时取共享显存最大者，结果中以 `dedicated:false` 标注。
//!
//! `--llama-server` 存在时附加 `llamaDevices`（解析 `--list-devices` 输出）供交叉参考，不改变选择。

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::error::*;

/// 一个显卡适配器（DXGI 描述的投影）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterInfo {
    pub name: String,
    pub dedicated: u64,
    pub shared: u64,
    pub software: bool,
}

/// 选择结果：适配器下标 + 是否独显。
pub fn choose_adapter(list: &[AdapterInfo]) -> Option<(usize, bool)> {
    // 1) 独立显存最大者（核显 / 虚拟不参与）
    let mut best: Option<(usize, u64)> = None;
    for (i, a) in list.iter().enumerate() {
        if a.software || a.dedicated == 0 {
            continue;
        }
        match best {
            Some((_, d)) if d >= a.dedicated => {}
            _ => best = Some((i, a.dedicated)),
        }
    }
    if let Some((i, _)) = best {
        return Some((i, true));
    }
    // 2) 全部为核显：取共享显存最大者（标注 dedicated:false）
    let mut best: Option<(usize, u64)> = None;
    for (i, a) in list.iter().enumerate() {
        if a.software {
            continue;
        }
        match best {
            Some((_, s)) if s >= a.shared => {}
            _ => best = Some((i, a.shared)),
        }
    }
    if let Some((i, _)) = best {
        return Some((i, false));
    }
    // 3) 兜底：只剩软件适配器时取第一个
    list.iter().position(|a| a.software).map(|i| (i, false))
}

/// 执行硬件检测，返回结果数据。
pub fn run(llama_server: Option<&str>) -> Result<Value, CoreError> {
    let adapters = dxgi_adapters().map_err(|_| CoreError::new(CODE_HARDWARE, MSG_HARDWARE))?;
    let (idx, dedicated) =
        choose_adapter(&adapters).ok_or(CoreError::new(CODE_HARDWARE, MSG_HARDWARE))?;
    let chosen = &adapters[idx];
    let vram = if dedicated {
        chosen.dedicated
    } else {
        chosen.shared
    };
    let ram = total_ram().unwrap_or(0);
    let llama_devices = match llama_server {
        Some(path) if !path.is_empty() => run_llama_list_devices(path),
        _ => Vec::new(),
    };
    Ok(json!({
        "gpu": chosen.name,
        "vramGb": round_gb(vram),
        "ramGb": round_gb(ram),
        "dedicated": dedicated,
        "source": "dxgi",
        "llamaDevices": llama_devices,
    }))
}

fn round_gb(bytes: u64) -> f64 {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    ((bytes as f64 / GIB) * 10.0).round() / 10.0
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// DXGI 枚举显卡。
fn dxgi_adapters() -> Result<Vec<AdapterInfo>, ()> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|_| ())?;
        let mut out = Vec::new();
        for i in 0u32.. {
            let adapter = match factory.EnumAdapters1(i) {
                Ok(a) => a,
                Err(_) => break,
            };
            let desc = match adapter.GetDesc1() {
                Ok(d) => d,
                Err(_) => continue,
            };
            out.push(AdapterInfo {
                name: wide_to_string(&desc.Description),
                dedicated: desc.DedicatedVideoMemory as u64,
                shared: desc.SharedSystemMemory as u64,
                software: desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0,
            });
        }
        Ok(out)
    }
}

/// 物理内存总量（字节）。
fn total_ram() -> Result<u64, ()> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut stat: MEMORYSTATUSEX = std::mem::zeroed();
        stat.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut stat).map_err(|_| ())?;
        Ok(stat.ullTotalPhys)
    }
}

/// 解析 `llama-server --list-devices` 的输出（标准输出 + 标准错误都看）。
///
/// 形如 `  cuda0: NVIDIA GeForce RTX 4070 Ti SUPER (16372 MiB)`。
pub fn parse_llama_devices(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(colon) = line.find(':') else {
            continue;
        };
        let prefix = line[..colon].trim();
        if prefix.is_empty()
            || !prefix
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            || !prefix
                .chars()
                .last()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
        {
            continue;
        }
        let rest = &line[colon + 1..];
        let Some(open) = rest.find('(') else { continue };
        let name = rest[..open].trim();
        let Some(close) = rest[open..].find(')') else {
            continue;
        };
        let tail = rest[open + 1..open + close].trim();
        let Some(num) = tail.strip_suffix("MiB") else {
            continue;
        };
        let Ok(mib) = num.trim().parse::<u64>() else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        out.push(json!({ "id": prefix, "name": name, "mib": mib }));
    }
    out
}

/// 运行 `llama-server --list-devices` 并解析（20 秒超时；失败返回空列表）。
fn run_llama_list_devices(path: &str) -> Vec<Value> {
    let mut child = match Command::new(path)
        .arg("--list-devices")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };

    let (tx_out, rx_out) = mpsc::channel::<Vec<u8>>();
    let mut stdout = child.stdout.take();
    let t_out = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut s) = stdout {
            let _ = s.read_to_end(&mut buf);
        }
        let _ = tx_out.send(buf);
    });
    let (tx_err, rx_err) = mpsc::channel::<Vec<u8>>();
    let mut stderr = child.stderr.take();
    let t_err = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut s) = stderr {
            let _ = s.read_to_end(&mut buf);
        }
        let _ = tx_err.send(buf);
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(_) => break,
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = t_out.join();
    let _ = t_err.join();
    let mut text = String::new();
    if let Ok(buf) = rx_out.try_recv() {
        text.push_str(&String::from_utf8_lossy(&buf));
    }
    if let Ok(buf) = rx_err.try_recv() {
        text.push('\n');
        text.push_str(&String::from_utf8_lossy(&buf));
    }
    parse_llama_devices(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(name: &str, dedicated: u64, shared: u64, software: bool) -> AdapterInfo {
        AdapterInfo {
            name: name.to_string(),
            dedicated,
            shared,
            software,
        }
    }

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn dedicated_gpu_beats_integrated_despite_shared_memory() {
        // 修复「核显共享显存顶掉独显」：核显共享显存再大，也不能顶掉独显。
        let list = vec![
            adapter("AMD Radeon 780M", 0, 32 * GIB, false),
            adapter(
                "NVIDIA GeForce RTX 4070 Ti SUPER",
                16 * GIB,
                32 * GIB,
                false,
            ),
        ];
        assert_eq!(choose_adapter(&list), Some((1, true)));
    }

    #[test]
    fn largest_dedicated_wins() {
        let list = vec![
            adapter("NVIDIA GeForce RTX 3060", 12 * GIB, 16 * GIB, false),
            adapter(
                "NVIDIA GeForce RTX 4070 Ti SUPER",
                16 * GIB,
                16 * GIB,
                false,
            ),
        ];
        assert_eq!(choose_adapter(&list), Some((1, true)));
    }

    #[test]
    fn integrated_only_falls_back_to_shared_and_is_marked() {
        let list = vec![
            adapter("Intel UHD Graphics", 0, 8 * GIB, false),
            adapter("AMD Radeon 780M", 0, 32 * GIB, false),
        ];
        assert_eq!(choose_adapter(&list), Some((1, false)));
    }

    #[test]
    fn software_adapters_are_ignored() {
        let list = vec![
            adapter("Microsoft Basic Render Driver", 0, 0, true),
            adapter(
                "NVIDIA GeForce RTX 4070 Ti SUPER",
                16 * GIB,
                32 * GIB,
                false,
            ),
        ];
        assert_eq!(choose_adapter(&list), Some((1, true)));
    }

    #[test]
    fn software_only_falls_back_to_first_software_adapter() {
        let list = vec![adapter("Microsoft Basic Render Driver", 0, 0, true)];
        assert_eq!(choose_adapter(&list), Some((0, false)));
    }

    #[test]
    fn empty_list_has_no_choice() {
        assert_eq!(choose_adapter(&[]), None);
    }

    #[test]
    fn parses_llama_list_devices_output() {
        let text = "ggml_cuda: found 1 devices\n  cuda0: NVIDIA GeForce RTX 4070 Ti SUPER (16372 MiB)\n  cuda1: Some Other GPU (8192 MiB)\n";
        let devices = parse_llama_devices(text);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0]["id"], "cuda0");
        assert_eq!(devices[0]["name"], "NVIDIA GeForce RTX 4070 Ti SUPER");
        assert_eq!(devices[0]["mib"], 16372);
        assert_eq!(devices[1]["mib"], 8192);
    }

    #[test]
    fn ignores_lines_that_are_not_devices() {
        let text = "Available devices:\n0: Broken Prefix (1 MiB)\nnote: something (5 MiB)\ncpu: CPU (0 MiB)\n";
        let devices = parse_llama_devices(text);
        // 只有符合「编号: 名称 (N MiB)」的行被解析；宽松地接受 cpu0 之类。
        for d in &devices {
            assert!(d["name"].as_str().unwrap().len() > 0);
        }
        assert!(devices.len() <= 1, "只应解析出设备行: {devices:?}");
    }

    #[test]
    fn round_gb_keeps_one_decimal() {
        assert_eq!(round_gb(16 * GIB), 16.0);
        assert!((round_gb(15518 * 1024 * 1024) - 15.2).abs() < 0.05);
    }
}
