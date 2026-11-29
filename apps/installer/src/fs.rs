//! 最小可注入文件操作层：payload 解压、安装事务与卸载树删除共用。
//!
//! 生产实现 [`RealFileOps`] 直接调用 `std::fs`；测试可用
//! `test_support::FakeFs` 在指定路径注入失败，覆盖「解压失败 / 写卸载器失败 /
//! 提交重命名失败 / 删除失败」等回滚分支（不 spawn 进程、不写真实 HKCU）。
//!
//! 删除目录一律使用 [`remove_tree`]：
//! - 根目录是链接/重解析点时拒绝删除；
//! - 遍历时遇到 junction / 符号链接 / 其它 reparse point 只删除链接本身，
//!   绝不递归进入链接目标（防止把安装目录之外的用户文件删掉）；
//! - 目录项排序后处理，保证重复运行/测试确定性。

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::paths;

/// 一次目录枚举/元数据读取的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsEntry {
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_file: bool,
    /// 符号链接、junction 或其它重解析点：删除时只删链接本身，不递归。
    pub is_reparse: bool,
    pub size: u64,
}

/// 安装/卸载使用的最小文件系统接口（测试注入假实现）。
pub trait FileOps {
    /// 创建单层目录；已存在应返回错误（用于唯一暂存目录）。
    fn create_dir(&self, path: &Path) -> Result<(), String>;
    fn create_dir_all(&self, path: &Path) -> Result<(), String>;
    /// 创建/截断文件并返回写入器。
    fn create_file(&self, path: &Path) -> Result<Box<dyn Write>, String>;
    /// 同一卷内原子重命名；目标必须不存在（Windows 语义）。
    fn rename(&self, from: &Path, to: &Path) -> Result<(), String>;
    fn remove_file(&self, path: &Path) -> Result<(), String>;
    fn remove_dir(&self, path: &Path) -> Result<(), String>;
    /// 枚举目录项（按路径排序，测试确定性）。
    fn read_dir(&self, path: &Path) -> Result<Vec<FsEntry>, String>;
    /// 不跟随链接的元数据；不存在返回 `Ok(None)`，其它错误如实返回。
    fn try_symlink_metadata(&self, path: &Path) -> Result<Option<FsEntry>, String>;
}

/// 生产实现：直接调用 `std::fs`。
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFileOps;

impl FileOps for RealFileOps {
    fn create_dir(&self, path: &Path) -> Result<(), String> {
        std::fs::create_dir(path)
            .map_err(|error| format!("创建目录 {} 失败：{error}", path.display()))
    }

    fn create_dir_all(&self, path: &Path) -> Result<(), String> {
        std::fs::create_dir_all(path)
            .map_err(|error| format!("创建目录 {} 失败：{error}", path.display()))
    }

    fn create_file(&self, path: &Path) -> Result<Box<dyn Write>, String> {
        let file = std::fs::File::create(path)
            .map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
        Ok(Box::new(file))
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), String> {
        std::fs::rename(from, to)
            .map_err(|error| format!("重命名 {} → {} 失败：{error}", from.display(), to.display()))
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        std::fs::remove_file(path)
            .map_err(|error| format!("删除文件 {} 失败：{error}", path.display()))
    }

    fn remove_dir(&self, path: &Path) -> Result<(), String> {
        std::fs::remove_dir(path)
            .map_err(|error| format!("删除目录 {} 失败：{error}", path.display()))
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<FsEntry>, String> {
        let entries = std::fs::read_dir(path)
            .map_err(|error| format!("读取目录 {} 失败：{error}", path.display()))?;
        let mut out = Vec::new();
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("读取目录 {} 失败：{error}", path.display()))?;
            let entry_path = entry.path();
            let meta = std::fs::symlink_metadata(&entry_path)
                .map_err(|error| format!("读取 {} 元数据失败：{error}", entry_path.display()))?;
            out.push(entry_from_metadata(entry_path, &meta));
        }
        out.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(out)
    }

    fn try_symlink_metadata(&self, path: &Path) -> Result<Option<FsEntry>, String> {
        match std::fs::symlink_metadata(path) {
            Ok(meta) => Ok(Some(entry_from_metadata(path.to_path_buf(), &meta))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("读取 {} 元数据失败：{error}", path.display())),
        }
    }
}

fn entry_from_metadata(path: PathBuf, meta: &std::fs::Metadata) -> FsEntry {
    FsEntry {
        path,
        is_dir: meta.is_dir(),
        is_file: meta.is_file(),
        is_reparse: is_reparse_point(meta),
        size: if meta.is_file() { meta.len() } else { 0 },
    }
}

fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT
        meta.file_attributes() & 0x400 != 0 || meta.file_type().is_symlink()
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// 写入一个完整文件（不进入 [`FileOps`] 的调用方可用）。
pub fn write_file(fs: &dyn FileOps, path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs.create_file(path)?;
    file.write_all(bytes)
        .map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    file.flush()
        .map_err(|error| format!("刷新 {} 失败：{error}", path.display()))
}

/// 删除统计。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeRemoval {
    pub files_removed: u64,
    pub bytes_freed: u64,
    pub dir_removed: bool,
    /// 顶层 `data/` 是否存在并被保留（`delete_top_data=false`）。
    pub top_data_preserved: bool,
}

/// 删除失败时的错误：保留已完成的统计，便于调用方如实记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRemovalError {
    pub message: String,
    pub removal: TreeRemoval,
}

impl std::fmt::Display for TreeRemovalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TreeRemovalError {}

#[derive(Debug, Clone, Copy)]
pub struct RemoveTreeOptions<'a> {
    /// `true` 时连同顶层 `data/` 一起删除；`false` 时完整保留顶层 `data/`。
    pub delete_top_data: bool,
    /// 跳过这些路径（卸载器自身 exe）。
    pub skip: &'a [PathBuf],
}

/// 安全递归删除：跳过 junction / reparse point，保留（可选）顶层 `data/`。
pub fn remove_tree(
    fs: &dyn FileOps,
    root: &Path,
    options: RemoveTreeOptions<'_>,
) -> Result<TreeRemoval, TreeRemovalError> {
    let mut removal = TreeRemoval::default();
    let root_meta = match fs.try_symlink_metadata(root) {
        Ok(Some(meta)) => meta,
        Ok(None) => {
            removal.dir_removed = true;
            return Ok(removal);
        }
        Err(error) => {
            return Err(TreeRemovalError {
                message: error,
                removal,
            });
        }
    };
    if root_meta.is_reparse {
        return Err(TreeRemovalError {
            message: format!(
                "{} 是链接/重解析点，拒绝递归删除（防止删除安装目录之外的内容）",
                root.display()
            ),
            removal,
        });
    }
    if !root_meta.is_dir {
        return Err(TreeRemovalError {
            message: format!("{} 不是目录", root.display()),
            removal,
        });
    }

    let skip_norm: Vec<String> = options
        .skip
        .iter()
        .map(|path| paths::normalize(path))
        .collect();
    let mut first_error: Option<String> = None;
    walk(
        fs,
        root,
        true,
        options.delete_top_data,
        &skip_norm,
        &mut removal,
        &mut first_error,
    );
    // data 被保留或仍有被跳过的文件（卸载器自身 exe）时，目录本来就该继续存在；
    // 否则尝试删除空目录，失败必须记录（不能悄悄留下目录）。
    let mut skip_still_present = false;
    for path in options.skip {
        match fs.try_symlink_metadata(path) {
            Ok(Some(_)) => {
                skip_still_present = true;
                break;
            }
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert_with(|| {
                    format!("读取跳过项 {} 元数据失败：{error}", path.display())
                });
                skip_still_present = true;
                break;
            }
        }
    }
    if !removal.top_data_preserved && !skip_still_present {
        match fs.try_symlink_metadata(root) {
            Ok(Some(_)) => {
                if let Err(error) = fs.remove_dir(root) {
                    first_error.get_or_insert_with(|| {
                        format!("删除目录 {} 失败：{error}", root.display())
                    });
                }
            }
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert_with(|| {
                    format!("读取目录 {} 元数据失败：{error}", root.display())
                });
            }
        }
    }
    removal.dir_removed = matches!(fs.try_symlink_metadata(root), Ok(None));
    if let Some(error) = first_error {
        return Err(TreeRemovalError {
            message: format!(
                "{error}（已删除 {} 个文件 / {}）",
                removal.files_removed,
                paths::format_bytes(removal.bytes_freed)
            ),
            removal,
        });
    }
    Ok(removal)
}

fn walk(
    fs: &dyn FileOps,
    dir: &Path,
    is_root: bool,
    delete_top_data: bool,
    skip_norm: &[String],
    removal: &mut TreeRemoval,
    first_error: &mut Option<String>,
) {
    let entries = match fs.read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            first_error.get_or_insert(error);
            return;
        }
    };
    for entry in entries {
        // 只保留安装根目录下的 `data/`；依赖包内部的 `.../data/` 必须照常删除。
        if !delete_top_data && is_root && entry.path.file_name().is_some_and(|name| name == "data")
        {
            removal.top_data_preserved = true;
            continue;
        }
        if skip_norm
            .iter()
            .any(|skip| *skip == paths::normalize(&entry.path))
        {
            continue;
        }
        if entry.is_reparse {
            // 不递归到链接目标；先按文件删（符号链接），失败再按目录删（junction）。
            if let Err(error) = fs
                .remove_file(&entry.path)
                .or_else(|_| fs.remove_dir(&entry.path))
            {
                first_error.get_or_insert_with(|| {
                    format!("删除链接/重解析点 {} 失败：{error}", entry.path.display())
                });
            }
            continue;
        }
        if entry.is_dir {
            walk(
                fs,
                &entry.path,
                false,
                delete_top_data,
                skip_norm,
                removal,
                first_error,
            );
            match fs.try_symlink_metadata(&entry.path) {
                Ok(Some(_)) => {
                    // 目录可能还有被跳过/保留的内容；只删空目录。
                    let _ = fs.remove_dir(&entry.path);
                }
                Ok(None) => {}
                Err(error) => {
                    first_error.get_or_insert_with(|| {
                        format!("读取目录 {} 元数据失败：{error}", entry.path.display())
                    });
                }
            }
            continue;
        }
        match fs.remove_file(&entry.path) {
            Ok(()) => {
                removal.files_removed += 1;
                removal.bytes_freed += entry.size;
            }
            Err(error) => {
                first_error
                    .get_or_insert_with(|| format!("删除 {} 失败：{error}", entry.path.display()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    fn file_entry(path: &Path) -> FsEntry {
        RealFileOps
            .try_symlink_metadata(path)
            .unwrap()
            .expect("元数据应存在")
    }

    #[test]
    fn remove_tree_is_deterministic_and_removes_empty_root() {
        let root = temp_dir("fs-remove");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/c.txt"), b"c").unwrap();
        std::fs::write(root.join("z.txt"), b"z").unwrap();
        let report = remove_tree(
            &RealFileOps,
            &root,
            RemoveTreeOptions {
                delete_top_data: false,
                skip: &[],
            },
        )
        .unwrap();
        assert!(report.dir_removed);
        assert_eq!(report.files_removed, 2);
        assert!(!root.exists());
    }

    #[test]
    fn remove_tree_keeps_top_level_data_only() {
        let root = temp_dir("fs-data");
        std::fs::create_dir_all(root.join("data/models")).unwrap();
        std::fs::create_dir_all(root.join("pkg/data")).unwrap();
        std::fs::write(root.join("data/models/x.bin"), b"user").unwrap();
        std::fs::write(root.join("pkg/data/y.bin"), b"dep").unwrap();
        let report = remove_tree(
            &RealFileOps,
            &root,
            RemoveTreeOptions {
                delete_top_data: false,
                skip: &[],
            },
        )
        .unwrap();
        assert!(report.top_data_preserved);
        assert_eq!(report.files_removed, 1);
        assert!(root.join("data/models/x.bin").is_file());
        assert!(!root.join("pkg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_tree_rejects_reparse_root_and_does_not_touch_target() {
        let root = temp_dir("fs-reparse-root");
        let outside = root.join("outside");
        let link = root.join("install");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        if !make_junction(&link, &outside) {
            eprintln!("跳过：当前环境无法创建 junction");
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let error = remove_tree(
            &RealFileOps,
            &link,
            RemoveTreeOptions {
                delete_top_data: true,
                skip: &[],
            },
        )
        .unwrap_err();
        assert!(error.message.contains("链接/重解析点"), "{error}");
        assert!(outside.join("secret.txt").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_tree_skips_nested_junction_without_deleting_outside() {
        let root = temp_dir("fs-junction");
        let install = root.join("install");
        let outside = root.join("outside");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
        if !make_junction(&install.join("linked"), &outside) {
            eprintln!("跳过：当前环境无法创建 junction");
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let report = remove_tree(
            &RealFileOps,
            &install,
            RemoveTreeOptions {
                delete_top_data: true,
                skip: &[],
            },
        )
        .unwrap();
        assert!(report.dir_removed);
        assert!(outside.join("secret.txt").is_file(), "不得删除链接目标");
        assert!(!install.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reparse_metadata_is_detected_for_junction() {
        let root = temp_dir("fs-reparse-meta");
        let target = root.join("target");
        let link = root.join("link");
        std::fs::create_dir_all(&target).unwrap();
        if !make_junction(&link, &target) {
            eprintln!("跳过：当前环境无法创建 junction");
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let entry = file_entry(&link);
        assert!(entry.is_reparse, "junction 必须识别为重解析点");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    fn make_junction(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[cfg(not(windows))]
    fn make_junction(_link: &Path, _target: &Path) -> bool {
        false
    }
}
