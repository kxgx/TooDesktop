//! 安装器 / 卸载器命令行参数（纯函数，便于不启动 GUI 的单元测试）。
//!
//! 公开语法（安装器）:
//! ```text
//! TooDesktop-Setup-<ver>-x64.exe [--silent|/S] [--dir <path>|/D=<path>]
//!                                 [--no-desktop] [--no-start-menu] [--launch]
//!                                 [--setup-shot <png|dir> [-welcome|-path|-options|-progress|-done]]
//!                                 [--setup-shot-dir <path>]
//!                                 [--help] [--version]
//! ```
//!
//! `--setup-shot-dir` / `TOO_INSTALLER_DEMO_DIR` 只影响离屏截图/演示中的显示路径，
//! 不改变真实默认安装目录（`%LOCALAPPDATA%\Programs\TooDesktop`）。
//!
//! 卸载器:
//! ```text
//! too-desktop-uninstall.exe [--silent|/S] [--dir <path>] [--delete-data]
//!                           [--help] [--version]
//! ```
//!
//! `--cleanup` / `--parent` 是卸载器自删除用的内部入口（不写公开文档）。

use std::path::PathBuf;

/// `--setup-shot` 可渲染的页面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotPage {
    Welcome,
    Path,
    Options,
    Progress,
    Done,
}

impl ShotPage {
    pub const ALL: [ShotPage; 5] = [
        ShotPage::Welcome,
        ShotPage::Path,
        ShotPage::Options,
        ShotPage::Progress,
        ShotPage::Done,
    ];

    /// 截图文件后缀 / 页面标识（`setup-welcome.png` 等）。
    pub fn id(self) -> &'static str {
        match self {
            ShotPage::Welcome => "welcome",
            ShotPage::Path => "path",
            ShotPage::Options => "options",
            ShotPage::Progress => "progress",
            ShotPage::Done => "done",
        }
    }

    /// 页面中文名（截图报告/帮助）。
    pub fn label(self) -> &'static str {
        match self {
            ShotPage::Welcome => "欢迎",
            ShotPage::Path => "安装位置",
            ShotPage::Options => "安装选项",
            ShotPage::Progress => "进度",
            ShotPage::Done => "完成",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "welcome" | "1" => Some(ShotPage::Welcome),
            "path" | "location" | "2" => Some(ShotPage::Path),
            "options" | "3" => Some(ShotPage::Options),
            "progress" | "4" => Some(ShotPage::Progress),
            "done" | "finish" | "5" => Some(ShotPage::Done),
            _ => None,
        }
    }
}

/// `--setup-shot` 目标：文件或目录由调用方根据扩展名/是否存在判断。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupShot {
    pub out: PathBuf,
    /// `None` = 输出全部五页到目录。
    pub page: Option<ShotPage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallerArgs {
    pub silent: bool,
    pub dir: Option<PathBuf>,
    pub no_desktop: bool,
    pub no_start_menu: bool,
    pub launch: bool,
    pub setup_shot: Option<SetupShot>,
    /// 仅用于 `--setup-shot` 的显示路径（演示/截图）；真实安装默认目录不受影响。
    pub demo_dir: Option<PathBuf>,
    pub help: bool,
    pub version: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallerArgs {
    pub silent: bool,
    pub dir: Option<PathBuf>,
    pub delete_data: bool,
    /// 内部 cleanup 子进程：保留 data（与 `--delete-data` 互斥）。
    pub keep_data: bool,
    pub cleanup: bool,
    pub parent_pid: Option<u32>,
    pub help: bool,
    pub version: bool,
}

fn is_help(arg: &str) -> bool {
    matches!(arg, "--help" | "-h" | "/?" | "/help")
}

fn is_version(arg: &str) -> bool {
    matches!(arg, "--version" | "-V" | "/version")
}

fn is_silent(arg: &str) -> bool {
    arg.eq_ignore_ascii_case("--silent")
        || arg.eq_ignore_ascii_case("-s")
        || arg.eq_ignore_ascii_case("/s")
}

fn parse_pid(text: &str) -> Result<u32, String> {
    text.parse::<u32>()
        .map_err(|_| format!("--parent 需要进程号，收到 {text:?}"))
}

/// 大小写不敏感的 ASCII 前缀剥离（`/D=`），按字节边界安全。
fn strip_ascii_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// 解析安装器参数。未知参数报错（而不是静默忽略），避免拼写错误变成 GUI 安装。
pub fn parse_installer_args(args: &[String]) -> Result<InstallerArgs, String> {
    let mut out = InstallerArgs::default();
    if args.iter().any(|a| is_help(a)) {
        out.help = true;
        return Ok(out);
    }
    if args.iter().any(|a| is_version(a)) {
        out.version = true;
        return Ok(out);
    }

    let mut pending_page: Option<ShotPage> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if is_silent(arg) {
            out.silent = true;
        } else if arg == "--no-desktop" || arg == "/NODESKTOP" {
            out.no_desktop = true;
        } else if arg == "--no-start-menu" || arg == "/NOSTARTMENU" {
            out.no_start_menu = true;
        } else if arg == "--launch" || arg == "/LAUNCH" {
            out.launch = true;
        } else if let Some(value) = arg.strip_prefix("--dir=") {
            out.dir = Some(PathBuf::from(value));
        } else if arg.eq_ignore_ascii_case("/d") || arg == "--dir" {
            i += 1;
            let value = args
                .get(i)
                .ok_or_else(|| format!("{arg} 需要安装目录参数"))?;
            out.dir = Some(PathBuf::from(value));
        } else if let Some(value) = strip_ascii_prefix(arg, "/d=") {
            out.dir = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--setup-shot=") {
            out.setup_shot = Some(SetupShot {
                out: PathBuf::from(value),
                page: pending_page.take(),
            });
        } else if arg == "--setup-shot" {
            i += 1;
            let value = args
                .get(i)
                .ok_or_else(|| "--setup-shot 需要输出 PNG 或目录参数".to_string())?;
            out.setup_shot = Some(SetupShot {
                out: PathBuf::from(value),
                page: pending_page.take(),
            });
        } else if let Some(value) = arg.strip_prefix("--setup-shot-dir=") {
            set_demo_dir(&mut out, value)?;
        } else if arg == "--setup-shot-dir" {
            i += 1;
            let value = args
                .get(i)
                .ok_or_else(|| "--setup-shot-dir 需要演示目录参数".to_string())?;
            set_demo_dir(&mut out, value)?;
        } else if let Some(page) = arg.strip_prefix("--page=") {
            set_page(&mut out, &mut pending_page, page)?;
        } else if arg == "--page" {
            i += 1;
            let value = args.get(i).ok_or_else(|| "--page 需要页面名".to_string())?;
            set_page(&mut out, &mut pending_page, value)?;
        } else if let Some(page) = arg.strip_prefix('-') {
            // `-welcome` / `-path` / `-options` / `-progress` / `-done`
            if let Some(page) = ShotPage::parse(page) {
                set_page(&mut out, &mut pending_page, page.id())?;
            } else {
                return Err(format!("未知参数: {arg}"));
            }
        } else {
            return Err(format!("未知参数: {arg}"));
        }
        i += 1;
    }

    if out.silent && out.setup_shot.is_some() {
        return Err("--silent 与 --setup-shot 不能同时使用".to_string());
    }
    if out.demo_dir.is_some() && out.setup_shot.is_none() {
        return Err("--setup-shot-dir 只能与 --setup-shot 一起使用".to_string());
    }
    if pending_page.is_some() {
        return Err("页面参数必须与 --setup-shot <png|dir> 一起使用".to_string());
    }
    Ok(out)
}

fn set_demo_dir(args: &mut InstallerArgs, value: &str) -> Result<(), String> {
    let path = PathBuf::from(value);
    if path.as_os_str().is_empty() {
        return Err("--setup-shot-dir 不能为空".to_string());
    }
    args.demo_dir = Some(path);
    Ok(())
}

/// 页面参数可出现在 `--setup-shot` 之前或之后（两者顺序都支持）。
fn set_page(
    args: &mut InstallerArgs,
    pending: &mut Option<ShotPage>,
    page: &str,
) -> Result<(), String> {
    let page = ShotPage::parse(page)
        .ok_or_else(|| format!("未知页面 {page:?}（可用 welcome/path/options/progress/done）"))?;
    if let Some(shot) = args.setup_shot.as_mut() {
        shot.page = Some(page);
    } else {
        *pending = Some(page);
    }
    Ok(())
}

/// 解析卸载器参数。
pub fn parse_uninstaller_args(args: &[String]) -> Result<UninstallerArgs, String> {
    let mut out = UninstallerArgs::default();
    if args.iter().any(|a| is_help(a)) {
        out.help = true;
        return Ok(out);
    }
    if args.iter().any(|a| is_version(a)) {
        out.version = true;
        return Ok(out);
    }

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if is_silent(arg) {
            out.silent = true;
        } else if arg == "--delete-data" || arg == "/DELETEDATA" {
            out.delete_data = true;
        } else if arg == "--keep-data" || arg == "/KEEPDATA" {
            out.keep_data = true;
        } else if arg == "--cleanup" {
            out.cleanup = true;
        } else if let Some(value) = arg.strip_prefix("--dir=") {
            out.dir = Some(PathBuf::from(value));
        } else if arg == "--dir" || arg.eq_ignore_ascii_case("/d") {
            i += 1;
            let value = args
                .get(i)
                .ok_or_else(|| format!("{arg} 需要安装目录参数"))?;
            out.dir = Some(PathBuf::from(value));
        } else if let Some(value) = strip_ascii_prefix(arg, "/d=") {
            out.dir = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--parent=") {
            out.parent_pid = Some(parse_pid(value)?);
        } else if arg == "--parent" {
            i += 1;
            let value = args
                .get(i)
                .ok_or_else(|| "--parent 需要进程号".to_string())?;
            out.parent_pid = Some(parse_pid(value)?);
        } else {
            return Err(format!("未知参数: {arg}"));
        }
        i += 1;
    }

    if out.delete_data && out.keep_data {
        return Err("--delete-data 与 --keep-data 不能同时使用".to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_silent_long_and_slash_forms() {
        for form in [&["--silent"][..], &["/S"][..], &["/s"][..], &["-s"][..]] {
            let parsed = parse_installer_args(&args(form)).unwrap();
            assert!(parsed.silent, "{form:?}");
            assert!(!parsed.help);
        }
    }

    #[test]
    fn parses_dir_forms() {
        assert_eq!(
            parse_installer_args(&args(&["--silent", "--dir", r"D:\Apps\TooDesktop"]))
                .unwrap()
                .dir,
            Some(PathBuf::from(r"D:\Apps\TooDesktop"))
        );
        assert_eq!(
            parse_installer_args(&args(&["--silent", "--dir=D:\\Apps\\TooDesktop"]))
                .unwrap()
                .dir,
            Some(PathBuf::from(r"D:\Apps\TooDesktop"))
        );
        assert_eq!(
            parse_installer_args(&args(&["/S", "/D=C:\\Temp\\TooDesktop"]))
                .unwrap()
                .dir,
            Some(PathBuf::from(r"C:\Temp\TooDesktop"))
        );
        assert_eq!(
            parse_installer_args(&args(&["/S", "/d", "C:\\Temp\\TooDesktop"]))
                .unwrap()
                .dir,
            Some(PathBuf::from(r"C:\Temp\TooDesktop"))
        );
    }

    #[test]
    fn silent_defaults_do_not_launch_and_create_shortcuts() {
        let parsed = parse_installer_args(&args(&["--silent"])).unwrap();
        assert!(!parsed.launch);
        assert!(!parsed.no_desktop);
        assert!(!parsed.no_start_menu);
        let parsed = parse_installer_args(&args(&[
            "--silent",
            "--no-desktop",
            "--no-start-menu",
            "--launch",
        ]))
        .unwrap();
        assert!(parsed.no_desktop);
        assert!(parsed.no_start_menu);
        assert!(parsed.launch);
    }

    #[test]
    fn parses_setup_shot_page_flags_in_any_order() {
        let parsed = parse_installer_args(&args(&["-progress", "--setup-shot", "shots"])).unwrap();
        let shot = parsed.setup_shot.unwrap();
        assert_eq!(shot.out, PathBuf::from("shots"));
        assert_eq!(shot.page, Some(ShotPage::Progress));

        let parsed =
            parse_installer_args(&args(&["--setup-shot=out.png", "--page", "done"])).unwrap();
        assert_eq!(parsed.setup_shot.unwrap().page, Some(ShotPage::Done));

        let parsed = parse_installer_args(&args(&["--setup-shot", "dir", "-welcome"])).unwrap();
        assert_eq!(parsed.setup_shot.unwrap().page, Some(ShotPage::Welcome));
    }

    #[test]
    fn setup_shot_without_page_means_all_pages() {
        let parsed = parse_installer_args(&args(&["--setup-shot", "dir"])).unwrap();
        assert_eq!(parsed.setup_shot.unwrap().page, None);
    }

    #[test]
    fn setup_shot_demo_dir_is_demo_only() {
        let parsed = parse_installer_args(&args(&[
            "--setup-shot",
            "shots",
            "--setup-shot-dir",
            r"C:\Apps\TooDesktop",
        ]))
        .unwrap();
        assert_eq!(parsed.demo_dir, Some(PathBuf::from(r"C:\Apps\TooDesktop")));
        assert_eq!(parsed.dir, None, "演示目录不得影响真实安装目录");
        let parsed = parse_installer_args(&args(&[
            "--setup-shot=out.png",
            "--setup-shot-dir=D:\\Demo\\TooDesktop",
        ]))
        .unwrap();
        assert_eq!(parsed.demo_dir, Some(PathBuf::from(r"D:\Demo\TooDesktop")));
        assert!(
            parse_installer_args(&args(&["--setup-shot-dir", r"C:\Apps"]))
                .unwrap_err()
                .contains("--setup-shot")
        );
    }

    #[test]
    fn rejects_conflicts_and_unknowns() {
        assert!(parse_installer_args(&args(&["--silent", "--setup-shot", "x"])).is_err());
        assert!(parse_installer_args(&args(&["--page", "welcome"])).is_err());
        assert!(parse_installer_args(&args(&["--setup-shot", "dir", "-page", "nope"])).is_err());
        assert!(parse_installer_args(&args(&["--wat"])).is_err());
        assert!(parse_installer_args(&args(&["--dir"])).is_err());
    }

    #[test]
    fn help_and_version_are_recognized_before_other_validation() {
        assert!(
            parse_installer_args(&args(&["--help", "--wat"]))
                .unwrap()
                .help
        );
        assert!(parse_installer_args(&args(&["/?", "--wat"])).unwrap().help);
        assert!(parse_installer_args(&args(&["--version"])).unwrap().version);
        assert!(parse_uninstaller_args(&args(&["--help"])).unwrap().help);
    }

    #[test]
    fn uninstaller_args_parse_delete_data_and_cleanup() {
        let parsed = parse_uninstaller_args(&args(&[
            "/S",
            "--dir",
            r"C:\Temp\TooDesktop",
            "--delete-data",
        ]))
        .unwrap();
        assert!(parsed.silent);
        assert!(parsed.delete_data);
        assert_eq!(parsed.dir, Some(PathBuf::from(r"C:\Temp\TooDesktop")));

        let cleanup = parse_uninstaller_args(&args(&[
            "--cleanup",
            "--dir",
            r"C:\Temp\TooDesktop",
            "--parent",
            "4242",
            "--keep-data",
        ]))
        .unwrap();
        assert!(cleanup.cleanup);
        assert!(cleanup.keep_data);
        assert_eq!(cleanup.parent_pid, Some(4242));

        assert!(parse_uninstaller_args(&args(&["--keep-data", "--delete-data"])).is_err());
        assert!(parse_uninstaller_args(&args(&["--parent", "abc"])).is_err());
    }

    #[test]
    fn shot_page_ids_and_labels_are_stable() {
        for page in ShotPage::ALL {
            assert_eq!(ShotPage::parse(page.id()), Some(page));
            assert!(!page.label().is_empty());
        }
        assert_eq!(ShotPage::parse("finish"), Some(ShotPage::Done));
        assert_eq!(ShotPage::parse("nope"), None);
    }
}
