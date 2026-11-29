//! 安装路径规则：默认位置、结构校验、可写探测、卸载删除的安全边界。
//!
//! 设计约束（`docs/installer-design.md`）：
//! - 默认 `%LOCALAPPDATA%\Programs\TooDesktop`（每用户安装，不需要管理员权限）；
//! - 必须是绝对路径、非盘根、非系统关键目录、长度安全、可写；
//! - 卸载删除前必须确认目标「像 TooDesktop 安装目录」，避免注册表损坏时误删。

use std::path::{Component, Path, PathBuf};

/// Windows 路径长度上限（UTF-16 单元）。实际文件名层还要留出 `\data\...` 与
/// `.lnk` 后缀空间，因此安装目录取 200，而不是 MAX_PATH 的 260。
pub const MAX_INSTALL_PATH_UTF16: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct SystemDirs {
    pub windows: Option<PathBuf>,
    pub program_files: Option<PathBuf>,
    pub program_files_x86: Option<PathBuf>,
    pub program_data: Option<PathBuf>,
    pub user_profile: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub app_data: Option<PathBuf>,
    pub temp: Option<PathBuf>,
    pub system_drive: Option<PathBuf>,
}

impl SystemDirs {
    /// 从当前进程环境读取系统目录（不写注册表、不建目录）。
    pub fn from_env() -> Self {
        let env_path = |key: &str| {
            std::env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty())
        };
        Self {
            windows: env_path("WINDIR").or_else(|| env_path("SystemRoot")),
            program_files: env_path("ProgramFiles"),
            program_files_x86: env_path("ProgramFiles(x86)"),
            program_data: env_path("ProgramData"),
            user_profile: env_path("USERPROFILE"),
            local_app_data: env_path("LOCALAPPDATA"),
            app_data: env_path("APPDATA"),
            temp: env_path("TEMP").or_else(|| env_path("TMP")),
            system_drive: env_path("SystemDrive"),
        }
    }
}

/// 默认安装目录：`%LOCALAPPDATA%\Programs\TooDesktop`。
pub fn default_install_dir(dirs: &SystemDirs) -> PathBuf {
    if let Some(local) = &dirs.local_app_data {
        return local.join("Programs").join("TooDesktop");
    }
    if let Some(profile) = &dirs.user_profile {
        return profile.join("Programs").join("TooDesktop");
    }
    if let Some(temp) = &dirs.temp {
        return temp.join("TooDesktop");
    }
    PathBuf::from(r"C:\TooDesktop")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathProblem {
    Empty,
    NotAbsolute,
    ParentComponent,
    DriveRoot,
    SystemDir(String),
    TooLong(usize),
    Nul,
    ExistingFile,
    NotWritable(String),
    /// 卸载目标缺少 TooDesktop 安装标记（`TooDesktop.exe` / 卸载器 exe）。
    NotAnInstallDir,
}

impl PathProblem {
    pub fn message(&self) -> String {
        match self {
            PathProblem::Empty => "请输入安装目录".to_string(),
            PathProblem::NotAbsolute => r"必须使用绝对路径（例如 C:\Apps\TooDesktop）".to_string(),
            PathProblem::ParentComponent => "路径不能包含 ..".to_string(),
            PathProblem::DriveRoot => "不能安装到磁盘根目录".to_string(),
            PathProblem::SystemDir(name) => format!("不能安装到系统目录：{name}"),
            PathProblem::TooLong(len) => {
                format!("路径过长（{len} 个字符，最多 {MAX_INSTALL_PATH_UTF16}）")
            }
            PathProblem::Nul => "路径包含非法字符".to_string(),
            PathProblem::ExistingFile => "目标路径是文件，不是文件夹".to_string(),
            PathProblem::NotWritable(detail) => format!("目录不可写：{detail}"),
            PathProblem::NotAnInstallDir => {
                "目标目录不像 TooDesktop 安装目录，已拒绝删除".to_string()
            }
        }
    }
}

impl std::fmt::Display for PathProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for PathProblem {}

/// 结构校验（不触碰磁盘，可每帧调用）。可写性见 [`validate_for_install`]。
pub fn validate_install_path(path: &Path, dirs: &SystemDirs) -> Result<(), PathProblem> {
    let text = path.as_os_str().to_string_lossy();
    if text.trim().is_empty() {
        return Err(PathProblem::Empty);
    }
    if text.contains('\0') {
        return Err(PathProblem::Nul);
    }
    if !path.is_absolute() {
        return Err(PathProblem::NotAbsolute);
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(PathProblem::ParentComponent);
    }
    if !path.components().any(|c| matches!(c, Component::Normal(_))) {
        return Err(PathProblem::DriveRoot);
    }
    let len = path.as_os_str().to_string_lossy().encode_utf16().count();
    if len > MAX_INSTALL_PATH_UTF16 {
        return Err(PathProblem::TooLong(len));
    }

    let target = normalize(path);
    for (name, dir) in protected_dirs(dirs) {
        if let Some(dir) = dir {
            let protected = normalize(&dir);
            if protected.is_empty() {
                continue;
            }
            // Windows 目录整棵子树都禁止；其它系统根目录只禁止「正好等于」，
            // 子目录交给可写性探测（例如 Program Files 子目录通常不可写）。
            let forbidden = if name == "Windows" {
                target == protected || target.starts_with(&(protected.clone() + r"\"))
            } else {
                target == protected
            };
            if forbidden {
                return Err(PathProblem::SystemDir(name.to_string()));
            }
        }
    }
    Ok(())
}

/// 可写探测：找不到路径时以最近已存在祖先为根写一个临时文件。
pub fn probe_writable(path: &Path) -> Result<(), String> {
    if path.exists() && !path.is_dir() {
        return Err(format!("{} 已存在且不是文件夹", path.display()));
    }
    let existed = path.exists();
    let created = if existed {
        false
    } else {
        std::fs::create_dir_all(path)
            .map_err(|e| format!("创建目录 {} 失败: {e}", path.display()))?;
        true
    };
    let result = (|| {
        let probe = path.join(format!(
            ".too-desktop-write-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&probe, b"probe")
            .map_err(|e| format!("写入 {} 失败: {e}", path.display()))?;
        let _ = std::fs::remove_file(&probe);
        Ok(())
    })();
    if created && result.is_ok() {
        // 取消安装时不留下空目录（父目录可能由 create_dir_all 创建，尽力清理）。
        let _ = std::fs::remove_dir(path);
    }
    result
}

/// 结构校验 + 可写探测。`probe` 允许测试注入假实现（默认不写真实磁盘）。
pub fn validate_for_install(
    path: &Path,
    dirs: &SystemDirs,
    probe: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), PathProblem> {
    validate_install_path(path, dirs)?;
    if path.exists() && !path.is_dir() {
        return Err(PathProblem::ExistingFile);
    }
    probe(path).map_err(PathProblem::NotWritable)
}

/// 卸载目标的安全结构校验：不允许删除盘根/Windows 子树/系统根目录本身。
pub fn validate_uninstall_path(path: &Path, dirs: &SystemDirs) -> Result<(), PathProblem> {
    validate_install_path(path, dirs)
}

/// 删除前确认目标确实是 TooDesktop 安装目录。
pub fn looks_like_install_dir(path: &Path) -> bool {
    path.is_dir()
        && (path.join("TooDesktop.exe").is_file()
            || path.join("too-desktop-uninstall.exe").is_file())
}

/// 盘根/系统目录名称（用于错误提示与测试）。
pub fn protected_dirs(dirs: &SystemDirs) -> Vec<(&'static str, Option<PathBuf>)> {
    let users_root = dirs
        .user_profile
        .as_ref()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()));
    vec![
        ("Windows", dirs.windows.clone()),
        ("Program Files", dirs.program_files.clone()),
        ("Program Files (x86)", dirs.program_files_x86.clone()),
        ("ProgramData", dirs.program_data.clone()),
        ("用户目录", dirs.user_profile.clone()),
        ("Users", users_root),
        ("AppData", dirs.app_data.clone()),
        ("LocalAppData", dirs.local_app_data.clone()),
        ("临时目录", dirs.temp.clone()),
        ("系统盘根目录", dirs.system_drive.clone()),
    ]
}

/// 用于比较的规范化路径（Windows：小写、`/` 统一为 `\`、去掉尾部 `\`）。
pub fn normalize(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('/', r"\");
    while text.len() > 3 && text.ends_with(r"\") {
        text.pop();
    }
    text.to_ascii_lowercase()
}

/// 人类可读字节数（安装页空间提示）。
pub fn format_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * MIB;
    let bytes = bytes as f64;
    if bytes >= GIB {
        format!("{:.1} GB", bytes / GIB)
    } else if bytes >= MIB {
        format!("{:.0} MB", bytes / MIB)
    } else {
        format!("{:.0} KB", bytes / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> SystemDirs {
        SystemDirs {
            windows: Some(PathBuf::from(r"C:\Windows")),
            program_files: Some(PathBuf::from(r"C:\Program Files")),
            program_files_x86: Some(PathBuf::from(r"C:\Program Files (x86)")),
            program_data: Some(PathBuf::from(r"C:\ProgramData")),
            user_profile: Some(PathBuf::from(r"C:\Users\tester")),
            local_app_data: Some(PathBuf::from(r"C:\Users\tester\AppData\Local")),
            app_data: Some(PathBuf::from(r"C:\Users\tester\AppData\Roaming")),
            temp: Some(PathBuf::from(r"C:\Users\tester\AppData\Local\Temp")),
            system_drive: Some(PathBuf::from(r"C:\")),
        }
    }

    #[test]
    fn default_dir_is_local_appdata_programs() {
        assert_eq!(
            default_install_dir(&dirs()),
            PathBuf::from(r"C:\Users\tester\AppData\Local\Programs\TooDesktop")
        );
        let fallback = SystemDirs {
            local_app_data: None,
            ..dirs()
        };
        assert_eq!(
            default_install_dir(&fallback),
            PathBuf::from(r"C:\Users\tester\Programs\TooDesktop")
        );
    }

    #[test]
    fn accepts_normal_custom_locations() {
        for path in [
            r"C:\Users\tester\AppData\Local\Programs\TooDesktop",
            r"D:\Apps\TooDesktop",
            r"\\server\share\TooDesktop",
            r"C:\Users\tester\我的应用\TooDesktop",
            r"C:\Apps\Too Desktop",
        ] {
            assert!(
                validate_install_path(Path::new(path), &dirs()).is_ok(),
                "应接受 {path}"
            );
        }
    }

    #[test]
    fn rejects_relative_and_parent_and_roots() {
        assert_eq!(
            validate_install_path(Path::new("TooDesktop"), &dirs()),
            Err(PathProblem::NotAbsolute)
        );
        assert_eq!(
            validate_install_path(Path::new(r"C:\Apps\..\Windows\TooDesktop"), &dirs()),
            Err(PathProblem::ParentComponent)
        );
        assert_eq!(
            validate_install_path(Path::new(r"C:\"), &dirs()),
            Err(PathProblem::DriveRoot)
        );
        assert_eq!(
            validate_install_path(Path::new(""), &dirs()),
            Err(PathProblem::Empty)
        );
        assert_eq!(
            validate_install_path(Path::new("C:\\Apps\\TooDesktop\0bad"), &dirs()),
            Err(PathProblem::Nul)
        );
    }

    #[test]
    fn rejects_system_directories() {
        for path in [
            r"C:\Windows",
            r"C:\Windows\TooDesktop",
            r"C:\Windows\System32",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\Users\tester",
            r"C:\Users",
            r"C:\Users\tester\AppData\Local",
            r"C:\Users\tester\AppData\Local\Temp",
        ] {
            assert!(
                validate_install_path(Path::new(path), &dirs()).is_err(),
                "应拒绝 {path}"
            );
        }
        // Program Files 子目录允许结构校验通过（是否可写由探测决定）。
        assert!(validate_install_path(Path::new(r"C:\Program Files\TooDesktop"), &dirs()).is_ok());
    }

    #[test]
    fn rejects_overlong_paths() {
        let long = r"C:\".to_string() + &"a".repeat(MAX_INSTALL_PATH_UTF16);
        assert!(matches!(
            validate_install_path(Path::new(&long), &dirs()),
            Err(PathProblem::TooLong(_))
        ));
    }

    #[test]
    fn writable_probe_creates_and_cleans_probe_file() {
        let root = crate::test_support::temp_dir("path-probe");
        let target = root.join("nested/TooDesktop");
        probe_writable(&target).expect("测试目录应可写");
        assert!(!target.exists(), "探测后不应留下空安装目录");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn injected_probe_surfaces_not_writable() {
        let err = validate_for_install(Path::new(r"D:\Apps\TooDesktop"), &dirs(), &|_| {
            Err("拒绝访问".to_string())
        })
        .unwrap_err();
        assert_eq!(err, PathProblem::NotWritable("拒绝访问".to_string()));
        assert!(err.message().contains("不可写"));
    }

    #[test]
    fn uninstall_dir_marker_guard() {
        let root = crate::test_support::temp_dir("uninstall-guard");
        std::fs::create_dir_all(&root).unwrap();
        assert!(!looks_like_install_dir(&root));
        std::fs::write(root.join("TooDesktop.exe"), b"fake").unwrap();
        assert!(looks_like_install_dir(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn format_bytes_is_human_readable() {
        assert_eq!(format_bytes(1024 * 1024 * 3), "3 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0 GB");
    }
}
