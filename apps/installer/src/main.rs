//! TooDesktop Windows 安装器入口。
//!
//! 发布构建为 GUI 子系统（无控制台）；debug 构建保留控制台便于诊断。
//! `--silent` / `/S` 静默安装；`--setup-shot` 离屏渲染五页 PNG。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use too_desktop_installer::args::{self, SetupShot};
use too_desktop_installer::gui::{self, InstallerStart};
use too_desktop_installer::install::{self, InstallConfig};
use too_desktop_installer::paths::{self, SystemDirs};
use too_desktop_installer::payload;
use too_desktop_installer::ui::UiOptions;

fn main() -> eframe::Result<()> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match args::parse_installer_args(&raw) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("参数错误：{error}");
            eprintln!("使用 --help 查看用法");
            std::process::exit(64);
        }
    };

    if parsed.help {
        println!("{}", help_text());
        return Ok(());
    }
    if parsed.version {
        print_version();
        return Ok(());
    }
    if let Some(shot) = parsed.setup_shot.as_ref() {
        let demo_dir = setup_demo_dir(&parsed);
        match render_shots(shot, demo_dir.as_deref()) {
            Ok(outputs) => {
                for output in outputs {
                    println!(
                        "{} {} {}x{} bg={:02x}{:02x}{:02x} card={:02x}{:02x}{:02x} accent={:02x}{:02x}{:02x}",
                        output.page.id(),
                        output.path.display(),
                        output.width,
                        output.height,
                        output.background_rgb[0],
                        output.background_rgb[1],
                        output.background_rgb[2],
                        output.card_rgb[0],
                        output.card_rgb[1],
                        output.card_rgb[2],
                        output.accent_rgb[0],
                        output.accent_rgb[1],
                        output.accent_rgb[2],
                    );
                }
                return Ok(());
            }
            Err(error) => {
                eprintln!("--setup-shot 失败：{error}");
                std::process::exit(3);
            }
        }
    }

    let dirs = SystemDirs::from_env();
    let install_dir = parsed
        .dir
        .clone()
        .unwrap_or_else(|| paths::default_install_dir(&dirs));

    if parsed.silent {
        std::process::exit(silent_install(&parsed, install_dir));
    }

    let start = InstallerStart {
        initial_dir: install_dir,
        initial_options: UiOptions {
            desktop_shortcut: !parsed.no_desktop,
            start_menu_shortcut: !parsed.no_start_menu,
            launch_on_finish: parsed.launch,
        },
    };
    let result = gui::run_installer(start);
    if let Err(error) = &result {
        eprintln!("安装器窗口错误：{error}");
    }
    result
}

fn render_shots(
    shot: &SetupShot,
    demo_dir: Option<&Path>,
) -> Result<Vec<too_desktop_installer::ui::ShotOutput>, String> {
    too_desktop_installer::ui::render_setup_shots(shot, demo_dir)
}

/// 演示安装路径：`--setup-shot-dir` 优先，其次环境变量；仅用于离屏截图/演示。
fn setup_demo_dir(parsed: &args::InstallerArgs) -> Option<PathBuf> {
    parsed.demo_dir.clone().or_else(|| {
        std::env::var_os("TOO_INSTALLER_DEMO_DIR")
            .map(PathBuf::from)
            .filter(|path| !path.as_os_str().is_empty())
    })
}

fn silent_install(parsed: &args::InstallerArgs, install_dir: PathBuf) -> i32 {
    let config = InstallConfig::from_silent(install_dir, parsed);
    eprintln!(
        "[installer] 静默安装 → {}（版本 {}，payload {}）",
        config.install_dir.display(),
        too_desktop_installer::VERSION,
        if payload::payload_embedded() {
            "已内嵌"
        } else {
            "占位（安装包不完整）"
        }
    );
    let mut last_stage = None;
    let mut last_percent = -1i32;
    let result = install::install_real(&config, &mut |progress| {
        let percent = progress.percent() as i32;
        if last_stage != Some(progress.stage) || percent != last_percent {
            last_stage = Some(progress.stage);
            last_percent = percent;
            eprintln!(
                "[installer] {:>3}%  {}  {}",
                percent,
                progress.stage.label(),
                progress.current
            );
        }
    });
    match result {
        Ok(report) => {
            println!(
                "[installer] 安装完成：{} 个文件 / {} · 快捷方式 {} 个 · {}",
                report.files_written,
                paths::format_bytes(report.bytes_written),
                report.shortcuts.len(),
                if report.data_preserved {
                    "保留 data"
                } else {
                    "无旧 data"
                }
            );
            for warning in &report.warnings {
                eprintln!("[installer] 告警：{warning}");
            }
            if let Some(partial) = &report.partial_state {
                eprintln!("[installer] 部分完成：{partial}");
            }
            if config.launch_on_finish {
                match std::process::Command::new(
                    report
                        .install_dir
                        .join(too_desktop_installer::APP_FILE_NAME),
                )
                .current_dir(&report.install_dir)
                .spawn()
                {
                    Ok(_) => eprintln!("[installer] 已启动 TooDesktop"),
                    Err(error) => eprintln!("[installer] 启动 TooDesktop 失败：{error}"),
                }
            }
            0
        }
        Err(error) => {
            eprintln!("[installer] {error}");
            error.exit_code()
        }
    }
}

fn print_version() {
    println!(
        "TooDesktop 安装程序 {}（{}）",
        too_desktop_installer::VERSION,
        too_desktop_installer::INSTALLER_MARKER
    );
    println!("{}", too_desktop_installer::PAYLOAD_MARKER);
    println!(
        "payload: {} · 卸载器: {}",
        if payload::payload_embedded() {
            format!("已内嵌 {} 字节", payload::PAYLOAD_ZIP.len())
        } else {
            "占位（安装包不完整）".to_string()
        },
        if payload::uninstaller_embedded() {
            format!("已内嵌 {} 字节", payload::UNINSTALLER_EXE.len())
        } else {
            "占位（安装包不完整）".to_string()
        }
    );
}

fn help_text() -> String {
    format!(
        "TooDesktop 安装程序 {version}\n\
         \n\
         用法：TooDesktop-Setup-{version}-x64.exe [选项]\n\
         \n\
         界面安装（默认）：\n\
           双击运行，按页面选择安装位置与快捷方式。\n\
         \n\
         静默安装：\n\
           --silent, /S              不显示界面\n\
           --dir <path>, /D=<path>   指定安装目录（默认 %LOCALAPPDATA%\\Programs\\TooDesktop）\n\
           --no-desktop              不创建桌面快捷方式（静默模式）\n\
           --no-start-menu           不创建开始菜单快捷方式（静默模式）\n\
           --launch                  安装完成后启动 TooDesktop\n\
         \n\
         风格截图（离屏，不安装）：\n\
           --setup-shot <png|目录> [-welcome|-path|-options|-progress|-done]\n\
           目录模式输出 setup-welcome.png … setup-done.png 五页。\n\
            --setup-shot-dir <path>   截图/演示用安装路径（默认 C:\\Apps\\TooDesktop，\n\
                                      也可用 TOO_INSTALLER_DEMO_DIR；不影响真实安装）\n\
         \n\
         其它：\n\
           --version                 输出版本/嵌入标记\n\
           --help                    显示本帮助\n\
         \n\
         静默退出码：0 成功 · 2 安装包不完整 · 3 正在运行 · 4 路径不可用 · 5 安装失败\n\
         {installer_marker} · {payload_marker}",
        version = too_desktop_installer::VERSION,
        installer_marker = too_desktop_installer::INSTALLER_MARKER,
        payload_marker = too_desktop_installer::PAYLOAD_MARKER,
    )
}
