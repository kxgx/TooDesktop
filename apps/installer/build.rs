//! 构建脚本：
//!
//! 1. 复用现有 `apps/desktop-egui/icon.rc`（同一个 `resources/branding/TooDesktop.ico`）
//!    把品牌图标嵌入安装器与卸载器；
//! 2. 生成 VERSIONINFO（workflow 用 `VersionInfo.ProductVersion` 校验版本）；
//! 3. 把 `TOO_INSTALLER_PAYLOAD` 指向的 payload zip 复制到 OUT_DIR，供 `include_bytes!`；
//! 4. 把 `TOO_INSTALLER_UNINSTALLER_EXE` 指向的卸载器 exe 复制到 OUT_DIR，供嵌入安装目录。
//!
//! 两个环境变量未设置时嵌入空占位（0 字节），运行期会提示「安装包不完整」而不是 panic。
//! 打包脚本 `scripts/package-egui.mjs` 会先构建卸载器、生成 payload zip，再带环境变量构建安装器。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const INSTALLER_BIN: &str = "too-desktop-installer";
const UNINSTALLER_BIN: &str = "too-desktop-uninstall";

fn main() {
    println!("cargo:rerun-if-changed=../desktop-egui/icon.rc");
    println!("cargo:rerun-if-changed=../../resources/branding/TooDesktop.ico");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    embed_windows_resources(&out_dir);
    embed_payload(&out_dir);
    embed_uninstaller(&out_dir);
}

fn embed_windows_resources(out_dir: &Path) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // 现有 icon.rc 的一行 `1 ICON "../../resources/branding/TooDesktop.ico"` 是相对
    // crate 根解析的；apps/desktop-egui 与 apps/installer 层级相同，因此可直接复用。
    match embed_resource::compile_for(
        "../desktop-egui/icon.rc",
        [INSTALLER_BIN, UNINSTALLER_BIN],
        embed_resource::NONE,
    ) {
        embed_resource::CompilationResult::Ok => {}
        embed_resource::CompilationResult::NotWindows => {}
        other => panic!("嵌入 TooDesktop.ico 失败: {other}"),
    }

    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let (major, minor, patch) = parse_version(&version);
    let installer_rc = out_dir.join("installer-version.rc");
    fs::write(
        &installer_rc,
        version_rc(
            "TooDesktop Setup",
            "TooDesktop-Setup.exe",
            major,
            minor,
            patch,
        ),
    )
    .expect("写 installer-version.rc");
    let uninstaller_rc = out_dir.join("uninstaller-version.rc");
    fs::write(
        &uninstaller_rc,
        version_rc(
            "TooDesktop Uninstaller",
            "too-desktop-uninstall.exe",
            major,
            minor,
            patch,
        ),
    )
    .expect("写 uninstaller-version.rc");

    for (rc, bin) in [
        (installer_rc, INSTALLER_BIN),
        (uninstaller_rc, UNINSTALLER_BIN),
    ] {
        match embed_resource::compile_for(&rc, [bin], embed_resource::NONE) {
            embed_resource::CompilationResult::Ok => {}
            embed_resource::CompilationResult::NotWindows => {}
            other => panic!("嵌入版本信息失败 {}: {other}", rc.display()),
        }
    }
}

fn parse_version(version: &str) -> (u16, u16, u16) {
    let mut parts = version.split('.');
    let mut next = || {
        parts
            .next()
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(0)
    };
    (next(), next(), next())
}

fn version_rc(description: &str, original: &str, major: u16, minor: u16, patch: u16) -> String {
    // 字符串用 ASCII + 英文描述，避免 rc.exe 的代码页差异；中文只出现在 UI 运行时。
    format!(
        "1 VERSIONINFO\n\
         FILEVERSION {major},{minor},{patch},0\n\
         PRODUCTVERSION {major},{minor},{patch},0\n\
         FILEOS 0x40004\n\
         FILETYPE 0x1\n\
         {{\n\
         BLOCK \"StringFileInfo\"\n\
         {{\n\
         BLOCK \"040904B0\"\n\
         {{\n\
         VALUE \"CompanyName\", \"TooDesktop\"\n\
         VALUE \"FileDescription\", \"{description_ascii}\"\n\
         VALUE \"FileVersion\", \"{major}.{minor}.{patch}\"\n\
         VALUE \"InternalName\", \"{original}\"\n\
         VALUE \"OriginalFilename\", \"{original}\"\n\
         VALUE \"ProductName\", \"TooDesktop\"\n\
         VALUE \"ProductVersion\", \"{major}.{minor}.{patch}\"\n\
         VALUE \"LegalCopyright\", \"MIT License\"\n\
         }}\n\
         }}\n\
         BLOCK \"VarFileInfo\"\n\
         {{\n\
         VALUE \"Translation\", 0x409, 1200\n\
         }}\n\
         }}\n",
        description_ascii = description
            .chars()
            .map(|c| if c.is_ascii() { c } else { ' ' })
            .collect::<String>(),
    )
}

fn embed_payload(out_dir: &Path) {
    embed_file(
        "TOO_INSTALLER_PAYLOAD",
        &out_dir.join("payload.zip"),
        "TOO_INSTALLER_PAYLOAD_PRESENT",
        "payload zip",
    );
}

fn embed_uninstaller(out_dir: &Path) {
    embed_file(
        "TOO_INSTALLER_UNINSTALLER_EXE",
        &out_dir.join("uninstaller.exe"),
        "TOO_INSTALLER_UNINSTALLER_PRESENT",
        "卸载器 exe",
    );
}

fn embed_file(env_key: &str, dest: &Path, present_key: &str, what: &str) {
    println!("cargo:rerun-if-env-changed={env_key}");
    match env::var_os(env_key).filter(|p| !p.is_empty()) {
        Some(path) => {
            let path = PathBuf::from(path);
            if !path.is_file() {
                panic!("{env_key} 指向的{what}不存在: {}", path.display());
            }
            fs::copy(&path, dest).unwrap_or_else(|e| {
                panic!(
                    "复制{what} {} → {} 失败: {e}",
                    path.display(),
                    dest.display()
                )
            });
            println!("cargo:rerun-if-changed={}", path.display());
            println!("cargo:rustc-env={present_key}=1");
            let bytes = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
            println!(
                "cargo:warning=嵌入{what}: {} ({bytes} bytes)",
                path.display()
            );
        }
        None => {
            fs::write(dest, b"").expect("写占位文件");
            println!("cargo:rustc-env={present_key}=0");
            println!(
                "cargo:warning=未设置 {env_key}：安装器将嵌入空占位，运行时会提示「安装包不完整」"
            );
        }
    }
}
