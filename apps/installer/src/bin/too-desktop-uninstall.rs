//! TooDesktop 卸载器入口。
//!
//! - GUI：小型确认页（`--silent` 不显示）；
//! - `--silent` / `/S`：删除快捷方式/注册表/文件，默认保留 data；
//! - `--cleanup`：内部自删除子进程（等待父进程退出后清理安装目录）。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use too_desktop_installer::args::{self, UninstallerArgs};
use too_desktop_installer::gui::{self, UninstallerStart};
use too_desktop_installer::paths;
use too_desktop_installer::uninstall::{self, UninstallConfig};

fn main() -> eframe::Result<()> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match args::parse_uninstaller_args(&raw) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("参数错误：{error}");
            std::process::exit(64);
        }
    };

    if parsed.help {
        println!("{}", help_text());
        return Ok(());
    }
    if parsed.version {
        println!(
            "TooDesktop 卸载程序 {}（{} / {}）",
            too_desktop_installer::VERSION,
            too_desktop_installer::UNINSTALLER_MARKER,
            too_desktop_installer::PAYLOAD_MARKER
        );
        return Ok(());
    }

    let install_dir = resolve_install_dir(&parsed);

    if parsed.cleanup {
        let Some(dir) = parsed.dir.clone().or(install_dir) else {
            std::process::exit(2);
        };
        match too_desktop_installer::win::run_cleanup(&dir, parsed.keep_data, parsed.parent_pid) {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                eprintln!("[uninstall] cleanup 失败：{error}");
                std::process::exit(1);
            }
        }
    }

    if parsed.silent {
        std::process::exit(silent_uninstall(&parsed, install_dir));
    }

    let Some(dir) = install_dir else {
        eprintln!("无法推断安装目录：请在安装目录内运行卸载器，或使用 --dir <path>");
        std::process::exit(4);
    };
    if let Err(problem) = paths::validate_uninstall_path(&dir, &paths::SystemDirs::from_env()) {
        eprintln!("卸载路径不可用：{problem}");
        std::process::exit(4);
    }
    let result = gui::run_uninstaller(UninstallerStart { install_dir: dir });
    if let Err(error) = &result {
        eprintln!("卸载器窗口错误：{error}");
    }
    result
}

fn resolve_install_dir(parsed: &UninstallerArgs) -> Option<PathBuf> {
    if let Some(dir) = &parsed.dir {
        return Some(dir.clone());
    }
    // 安装布局：卸载器与 TooDesktop.exe 同目录；在安装目录内双击即可推断。
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
}

fn silent_uninstall(parsed: &UninstallerArgs, install_dir: Option<PathBuf>) -> i32 {
    let Some(dir) = install_dir else {
        eprintln!("[uninstall] 无法推断安装目录，请使用 --dir <path>");
        return 4;
    };
    let config = UninstallConfig {
        install_dir: dir,
        delete_data: parsed.delete_data,
        silent: true,
    };
    eprintln!(
        "[uninstall] 静默卸载 {}（{}）",
        config.install_dir.display(),
        if config.delete_data {
            "同时删除 data"
        } else {
            "保留 data"
        }
    );
    let result = uninstall::uninstall_real(&config, &mut |status| {
        eprintln!("[uninstall] {status}");
    });
    match result {
        Ok(report) => {
            println!(
                "[uninstall] 卸载完成：删除 {} 个文件 / {} · 快捷方式 {} 个 · 注册表 {} · data {}",
                report.files_removed,
                paths::format_bytes(report.bytes_freed),
                report.shortcuts_removed,
                if report.registry_removed {
                    "已删除"
                } else {
                    "未删除"
                },
                if report.data_preserved {
                    "已保留"
                } else {
                    "已删除"
                }
            );
            for warning in &report.warnings {
                eprintln!("[uninstall] 告警：{warning}");
            }
            if report.needs_cleanup {
                match too_desktop_installer::win::spawn_self_cleanup(
                    &report.install_dir,
                    !report.data_preserved,
                ) {
                    Ok(temp) => eprintln!("[uninstall] 清理进程已启动：{}", temp.display()),
                    Err(error) => eprintln!("[uninstall] 清理进程启动失败：{error}"),
                }
            }
            0
        }
        Err(error) => {
            eprintln!("[uninstall] {error}");
            error.exit_code()
        }
    }
}

fn help_text() -> String {
    format!(
        "TooDesktop 卸载程序 {version}\n\
         \n\
         用法：too-desktop-uninstall.exe [选项]\n\
         \n\
         --silent, /S        静默卸载（默认保留 data）\n\
         --dir <path>        指定安装目录（默认取卸载器所在目录）\n\
         --delete-data       同时删除 <install>\\data 用户数据\n\
         --version           输出版本\n\
         --help              显示本帮助\n\
         \n\
         静默退出码：0 成功 · 3 正在运行 · 4 路径不可用 · 6 卸载失败\n\
         {marker}",
        version = too_desktop_installer::VERSION,
        marker = too_desktop_installer::UNINSTALLER_MARKER,
    )
}
