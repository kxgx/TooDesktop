//! 纯逻辑层：网络盘判定、启动参数拼装、Windows 命令行转义。
//!
//! 本模块不依赖任何 Win32 API，盘符探测通过闭包注入（生产环境传入
//! `GetDriveTypeW` 的封装，单元测试传入模拟值），便于完整测试。

/// `GetDriveTypeW` 的返回语义（数值与 Windows 头文件一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Unknown,
    NoRootDir,
    Removable,
    Fixed,
    Remote,
    Cdrom,
    Ramdisk,
}

impl DriveKind {
    /// 从 `GetDriveTypeW` 的原始返回值映射。
    pub fn from_win32(raw: u32) -> Self {
        match raw {
            1 => DriveKind::NoRootDir,
            2 => DriveKind::Removable,
            3 => DriveKind::Fixed,
            4 => DriveKind::Remote,
            5 => DriveKind::Cdrom,
            6 => DriveKind::Ramdisk,
            _ => DriveKind::Unknown,
        }
    }

    /// 是否为网络（远程）盘。
    pub fn is_remote(self) -> bool {
        matches!(self, DriveKind::Remote)
    }
}

/// 归一化 Windows 路径：
/// - `/` 统一为 `\`
/// - `\\?\UNC\server\share\...` 还原为 `\\server\share\...`
/// - `\\?\C:\...` 还原为 `C:\...`
pub fn normalize_path(raw: &str) -> String {
    let s = raw.replace('/', "\\");
    let lower: String = s.chars().take(8).collect::<String>().to_ascii_lowercase();
    if lower.starts_with("\\\\?\\unc\\") {
        return format!("\\\\{}", &s[8..]);
    }
    if lower.starts_with("\\\\?\\") {
        return s[4..].to_string();
    }
    s
}

/// 提取盘符根目录（`‹盘符›:\`）。UNC 与相对路径返回 `None`。
pub fn drive_root(path: &str) -> Option<String> {
    let b = path.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        let letter = (b[0] as char).to_ascii_uppercase();
        return Some(format!("{}:\\", letter));
    }
    None
}

/// 判定路径是否位于网络盘。
///
/// - UNC（`\\` 前缀）一律视为网络盘；
/// - 盘符路径把根目录交给 `probe` 判定（`DRIVE_REMOTE` 即网络盘）；
/// - 其余（相对路径等）视为本地。
pub fn is_network_path(raw: &str, probe: &dyn Fn(&str) -> DriveKind) -> bool {
    let norm = normalize_path(raw);
    if norm.starts_with("\\\\") {
        return true;
    }
    if let Some(root) = drive_root(&norm) {
        return probe(&root).is_remote();
    }
    false
}

/// 是否为 Chromium 的 `--no-sandbox` 开关（含单横线、大小写、`=` 取值形式）。
pub fn is_no_sandbox_switch(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    lower == "--no-sandbox"
        || lower == "-no-sandbox"
        || lower.starts_with("--no-sandbox=")
        || lower.starts_with("-no-sandbox=")
}

/// 拼装启动参数。
///
/// - 网络盘：过滤掉原始参数中可能重复的 `--no-sandbox` 开关，在最前面补一个
///   `--no-sandbox`，其余参数原样、按序透传；
/// - 本地盘：参数原样透传（不添加 `--no-sandbox`，保留沙箱安全性）。
pub fn build_args(raw: &[String], network: bool) -> Vec<String> {
    if !network {
        return raw.to_vec();
    }
    let mut out = Vec::with_capacity(raw.len() + 1);
    out.push("--no-sandbox".to_string());
    out.extend(raw.iter().filter(|a| !is_no_sandbox_switch(a)).cloned());
    out
}

/// 按 Windows（`CommandLineToArgvW` / MSVC CRT）规则转义单个参数。
///
/// 不含空白与引号的非空参数原样返回；否则加引号包裹，内部引号前的反斜杠
/// 加倍再补一个转义反斜杠，末尾反斜杠加倍以避免吞掉收尾引号。
pub fn quote_arg(arg: &str) -> String {
    let needs_quotes = arg.is_empty() || arg.contains([' ', '\t', '"']);
    if !needs_quotes {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                out.push(c);
                backslashes = 0;
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// 拼装传给 `CreateProcessW` 的完整命令行（可执行文件路径 + 参数表）。
pub fn build_command_line(program: &str, args: &[String]) -> String {
    let mut line = quote_arg(program);
    for arg in args {
        line.push(' ');
        line.push_str(&quote_arg(arg));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn drive(raw: u32) -> DriveKind {
        DriveKind::from_win32(raw)
    }

    // ---- 路径归一化 ----

    #[test]
    fn normalize_strips_extended_unc_prefix() {
        assert_eq!(
            normalize_path(r"\\?\UNC\server\share\TooDesktop-app.exe"),
            r"\\server\share\TooDesktop-app.exe"
        );
    }

    #[test]
    fn normalize_strips_extended_drive_prefix() {
        assert_eq!(
            normalize_path(r"\\?\C:\apps\TooDesktop-app.exe"),
            r"C:\apps\TooDesktop-app.exe"
        );
    }

    #[test]
    fn normalize_unifies_forward_slashes() {
        assert_eq!(
            normalize_path("C:/apps/TooDesktop.exe"),
            r"C:\apps\TooDesktop.exe"
        );
        assert_eq!(
            normalize_path("//server/share/x.exe"),
            r"\\server\share\x.exe"
        );
    }

    #[test]
    fn normalize_keeps_plain_path() {
        assert_eq!(
            normalize_path(r"C:\apps\TooDesktop.exe"),
            r"C:\apps\TooDesktop.exe"
        );
    }

    // ---- 盘符根提取 ----

    #[test]
    fn drive_root_extracts_letter_root() {
        assert_eq!(drive_root(r"C:\apps\x.exe").as_deref(), Some(r"C:\"));
        assert_eq!(drive_root("z:/apps/x.exe").as_deref(), Some(r"Z:\"));
        assert_eq!(drive_root("C:x.exe").as_deref(), Some(r"C:\"));
    }

    #[test]
    fn drive_root_rejects_unc_and_relative() {
        assert_eq!(drive_root(r"\\server\share\x.exe"), None);
        assert_eq!(drive_root(r"apps\x.exe"), None);
        assert_eq!(drive_root(""), None);
    }

    // ---- 网络盘判定（注入模拟探测器） ----

    /// 只允许探测 `C:\`、`Z:\`；其他根视为 Fixed 并记录调用。
    fn recorder_probe(calls: &RefCell<Vec<String>>) -> impl Fn(&str) -> DriveKind + '_ {
        move |root: &str| {
            calls.borrow_mut().push(root.to_string());
            match root {
                r"Z:\" => DriveKind::Remote,
                r"C:\" => DriveKind::Fixed,
                _ => DriveKind::Fixed,
            }
        }
    }

    #[test]
    fn unc_path_is_network_without_probe() {
        let calls = RefCell::new(Vec::new());
        let probe = recorder_probe(&calls);
        assert!(is_network_path(r"\\server\share\TooDesktop.exe", &probe));
        assert!(is_network_path(
            r"\\?\UNC\server\share\TooDesktop.exe",
            &probe
        ));
        assert!(is_network_path("//server/share/TooDesktop.exe", &probe));
        assert!(calls.borrow().is_empty(), "UNC 不应触发盘符探测");
    }

    #[test]
    fn mapped_remote_drive_is_network() {
        let calls = RefCell::new(Vec::new());
        let probe = recorder_probe(&calls);
        assert!(is_network_path(r"Z:\portable\TooDesktop.exe", &probe));
        assert_eq!(calls.borrow().as_slice(), [r"Z:\"]);
    }

    #[test]
    fn fixed_drive_is_not_network() {
        let calls = RefCell::new(Vec::new());
        let probe = recorder_probe(&calls);
        assert!(!is_network_path(r"C:\portable\TooDesktop.exe", &probe));
        assert_eq!(calls.borrow().as_slice(), [r"C:\"]);
    }

    #[test]
    fn extended_prefix_drive_still_probed() {
        let calls = RefCell::new(Vec::new());
        let probe = recorder_probe(&calls);
        assert!(is_network_path(r"\\?\Z:\portable\TooDesktop.exe", &probe));
        assert_eq!(calls.borrow().as_slice(), [r"Z:\"]);
    }

    #[test]
    fn relative_path_is_local_without_probe() {
        let calls = RefCell::new(Vec::new());
        let probe = recorder_probe(&calls);
        assert!(!is_network_path(r"portable\TooDesktop.exe", &probe));
        assert!(calls.borrow().is_empty(), "相对路径不应触发盘符探测");
    }

    #[test]
    fn drive_kind_mapping_matches_win32() {
        assert_eq!(drive(0), DriveKind::Unknown);
        assert_eq!(drive(1), DriveKind::NoRootDir);
        assert_eq!(drive(2), DriveKind::Removable);
        assert_eq!(drive(3), DriveKind::Fixed);
        assert_eq!(drive(4), DriveKind::Remote);
        assert_eq!(drive(5), DriveKind::Cdrom);
        assert_eq!(drive(6), DriveKind::Ramdisk);
        assert_eq!(drive(99), DriveKind::Unknown);
        assert!(drive(4).is_remote());
        assert!(!drive(3).is_remote());
        assert!(!drive(0).is_remote());
    }

    // ---- 开关识别 ----

    #[test]
    fn detects_no_sandbox_variants() {
        assert!(is_no_sandbox_switch("--no-sandbox"));
        assert!(is_no_sandbox_switch("--No-Sandbox"));
        assert!(is_no_sandbox_switch("-no-sandbox"));
        assert!(is_no_sandbox_switch("--no-sandbox=true"));
        assert!(is_no_sandbox_switch("--no-sandbox=1"));
        assert!(is_no_sandbox_switch("-No-Sandbox=false"));
    }

    #[test]
    fn rejects_other_args() {
        assert!(!is_no_sandbox_switch("no-sandbox"));
        assert!(!is_no_sandbox_switch("--no-sandbox-x"));
        assert!(!is_no_sandbox_switch("--enable-features=x"));
        assert!(!is_no_sandbox_switch("C:\\some file.txt"));
        assert!(!is_no_sandbox_switch(""));
    }

    // ---- 参数拼装 ----

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn network_prepends_no_sandbox_and_dedups() {
        let raw = s(&[
            "--enable-features=a",
            "--no-sandbox",
            "-No-Sandbox=1",
            "file.txt",
        ]);
        let out = build_args(&raw, true);
        assert_eq!(out, s(&["--no-sandbox", "--enable-features=a", "file.txt"]));
    }

    #[test]
    fn network_with_no_raw_args() {
        assert_eq!(build_args(&[], true), s(&["--no-sandbox"]));
    }

    #[test]
    fn network_keeps_order_and_values() {
        let raw = s(&["--proxy-server=http://x:8080", "--", "C:\\a b\\c.txt"]);
        let out = build_args(&raw, true);
        assert_eq!(
            out,
            s(&[
                "--no-sandbox",
                "--proxy-server=http://x:8080",
                "--",
                "C:\\a b\\c.txt"
            ])
        );
    }

    #[test]
    fn local_passes_args_verbatim() {
        let raw = s(&["--no-sandbox", "--enable-features=a", "x.txt"]);
        assert_eq!(build_args(&raw, false), raw);
    }

    #[test]
    fn local_with_no_args_stays_empty() {
        assert_eq!(build_args(&[], false), Vec::<String>::new());
    }

    // ---- 命令行转义 ----

    #[test]
    fn quote_plain_arg_unchanged() {
        assert_eq!(quote_arg("--no-sandbox"), "--no-sandbox");
        assert_eq!(quote_arg(r"C:\apps\x.exe"), r"C:\apps\x.exe");
        assert_eq!(quote_arg(r"trailing\"), r"trailing\");
    }

    #[test]
    fn quote_empty_arg() {
        assert_eq!(quote_arg(""), "\"\"");
    }

    #[test]
    fn quote_spaces_and_tabs() {
        assert_eq!(quote_arg("a b"), "\"a b\"");
        assert_eq!(quote_arg("a\tb"), "\"a\tb\"");
    }

    #[test]
    fn quote_embedded_quote_escaped() {
        assert_eq!(quote_arg("he said \"hi\""), "\"he said \\\"hi\\\"\"");
    }

    #[test]
    fn quote_trailing_backslash_doubled_when_quoted() {
        assert_eq!(
            quote_arg(r"C:\dir with space\"),
            "\"C:\\dir with space\\\\\""
        );
    }

    #[test]
    fn quote_backslashes_before_quote_escaped() {
        // 字符：a \ " b → a 后一个反斜杠遇引号 → 3 个反斜杠 + 引号
        assert_eq!(quote_arg("a\\\"b"), "\"a\\\\\\\"b\"");
    }

    #[test]
    fn quote_backslashes_untouched_away_from_quotes() {
        assert_eq!(quote_arg(r"a\\b c"), "\"a\\\\b c\"");
    }

    #[test]
    fn command_line_quotes_program_and_args() {
        let line = build_command_line(
            r"C:\Apps\Too Desktop\TooDesktop-app.exe",
            &s(&["--no-sandbox", "a b"]),
        );
        assert_eq!(
            line,
            "\"C:\\Apps\\Too Desktop\\TooDesktop-app.exe\" --no-sandbox \"a b\""
        );
    }

    #[test]
    fn command_line_without_args() {
        assert_eq!(
            build_command_line(r"C:\TooDesktop-app.exe", &[]),
            r"C:\TooDesktop-app.exe"
        );
    }
}

