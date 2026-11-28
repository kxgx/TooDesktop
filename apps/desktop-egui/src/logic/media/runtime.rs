//! ffmpeg 运行时定位：环境变量 → 打包态 → `.runtime` → `PATH`。
//!
//! 定位只做文件系统检查，**不启动进程**，因此默认 `cargo test` 可以安全覆盖这段逻辑；
//! 真正跑 `ffmpeg -version` 的是 [`FfmpegTools::version`]，只在演示/诊断里调用。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{media_command, truncate_stderr, MediaError, MediaResult};

/// 运行时来源（用于状态栏/报告，便于区分用户覆盖、打包资源与 PATH）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfmpegSource {
    /// `TOO_FFMPEG_DIR` 环境变量。
    EnvDir,
    /// 打包/开发态 `resources/ffmpeg/`。
    Packaged,
    /// 便携/开发态 `.runtime/ffmpeg/`。
    RuntimeDir,
    /// 系统 `PATH`。
    Path,
}

impl FfmpegSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::EnvDir => "TOO_FFMPEG_DIR",
            Self::Packaged => "resources/ffmpeg",
            Self::RuntimeDir => ".runtime/ffmpeg",
            Self::Path => "PATH",
        }
    }
}

/// 定位到的 ffmpeg/ffprobe 一对路径。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfmpegTools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub source: FfmpegSource,
}

impl FfmpegTools {
    /// `ffmpeg -version` 的第一行（失败返回带 stderr 的错误）。会启动子进程。
    pub fn version(&self) -> MediaResult<String> {
        let output = media_command(&self.ffmpeg)
            .arg("-version")
            .output()
            .map_err(|source| MediaError::Spawn {
                program: self.ffmpeg.clone(),
                source,
            })?;
        if !output.status.success() {
            return Err(MediaError::Process {
                program: self.ffmpeg.display().to_string(),
                status: output.status.code(),
                stderr: truncate_stderr(&output.stderr),
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        stdout
            .lines()
            .next()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .ok_or_else(|| MediaError::Parse("ffmpeg -version 没有输出".into()))
    }

    /// 状态栏用：`ffmpeg 9.0-full_build-www.gyan.dev（TOO_FFMPEG_DIR）`。
    pub fn describe(&self) -> String {
        format!("{}（来源：{}）", self.ffmpeg.display(), self.source.label())
    }
}

/// 定位 ffmpeg/ffprobe；找不到时给出可操作的错误与搜索位置摘要。
pub fn locate_ffmpeg() -> MediaResult<FfmpegTools> {
    let candidates = candidate_dirs();
    find_tools(&candidates).ok_or_else(|| {
        let shown: Vec<String> = candidates
            .iter()
            .take(12)
            .map(|(source, dir)| format!("{}: {}", source.label(), dir.display()))
            .collect();
        let more = candidates.len().saturating_sub(shown.len());
        MediaError::NotConfigured(format!(
            "未找到 ffmpeg/ffprobe。请设置 TOO_FFMPEG_DIR=<目录>，或把 ffmpeg.exe/ffprobe.exe \
             放到 resources/ffmpeg/ 或 .runtime/ffmpeg/（也支持子目录 bin/）。已搜索：{}；PATH 条目 {} 个{}",
            shown.join("；"),
            candidates
                .iter()
                .filter(|(source, _)| *source == FfmpegSource::Path)
                .count(),
            if more > 0 {
                format!("；另有 {more} 个候选")
            } else {
                String::new()
            }
        ))
    })
}

/// 按顺序寻找第一组完整的工具。`pub(crate)` 便于单测构造临时目录。
pub(crate) fn find_tools(candidates: &[(FfmpegSource, PathBuf)]) -> Option<FfmpegTools> {
    for (source, dir) in candidates {
        if let Some((ffmpeg, ffprobe)) = tools_in_dir(dir) {
            return Some(FfmpegTools {
                ffmpeg,
                ffprobe,
                source: *source,
            });
        }
    }
    None
}

/// 在同一目录（或其 `bin/` 子目录）同时找到 ffmpeg 与 ffprobe 才返回。
pub(crate) fn tools_in_dir(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let roots = [dir.to_path_buf(), dir.join("bin")];
    for root in roots {
        let ffmpeg = find_executable(&root, "ffmpeg");
        let ffprobe = find_executable(&root, "ffprobe");
        if let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg, ffprobe) {
            return Some((ffmpeg, ffprobe));
        }
    }
    None
}

fn find_executable(dir: &Path, stem: &str) -> Option<PathBuf> {
    let mut names = Vec::with_capacity(2);
    #[cfg(windows)]
    names.push(format!("{stem}.exe"));
    names.push(stem.to_string());
    #[cfg(not(windows))]
    names.push(format!("{stem}.exe"));
    for name in names {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn candidate_dirs() -> Vec<(FfmpegSource, PathBuf)> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();

    // 1. 显式环境变量（目录或目录/bin 都可）。设成文件路径时取其父目录，便于手工调试。
    if let Some(env_dir) = env_dir("TOO_FFMPEG_DIR") {
        push_candidate(&mut candidates, &mut seen, FfmpegSource::EnvDir, env_dir);
    }

    // 2. 打包态 resources/ffmpeg（exe 同级、exe 上级、开发态仓库根）。
    if let Some(exe_dir) = current_exe_dir() {
        push_candidate(
            &mut candidates,
            &mut seen,
            FfmpegSource::Packaged,
            exe_dir.join("resources").join("ffmpeg"),
        );
        if let Some(parent) = exe_dir.parent() {
            push_candidate(
                &mut candidates,
                &mut seen,
                FfmpegSource::Packaged,
                parent.join("resources").join("ffmpeg"),
            );
        }
        push_candidate(
            &mut candidates,
            &mut seen,
            FfmpegSource::Packaged,
            exe_dir.join("ffmpeg"),
        );
    }
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    push_candidate(
        &mut candidates,
        &mut seen,
        FfmpegSource::Packaged,
        manifest_dir
            .join("..")
            .join("..")
            .join("resources")
            .join("ffmpeg"),
    );

    // 3. `.runtime/ffmpeg`：仓库根、当前目录、exe 目录祖先（最多 5 层）。
    push_candidate(
        &mut candidates,
        &mut seen,
        FfmpegSource::RuntimeDir,
        manifest_dir
            .join("..")
            .join("..")
            .join(".runtime")
            .join("ffmpeg"),
    );
    if let Ok(cwd) = std::env::current_dir() {
        push_candidate(
            &mut candidates,
            &mut seen,
            FfmpegSource::RuntimeDir,
            cwd.join(".runtime").join("ffmpeg"),
        );
    }
    if let Some(exe_dir) = current_exe_dir() {
        for ancestor in ancestors(&exe_dir, 5) {
            push_candidate(
                &mut candidates,
                &mut seen,
                FfmpegSource::RuntimeDir,
                ancestor.join(".runtime").join("ffmpeg"),
            );
        }
    }

    // 4. PATH。
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            push_candidate(&mut candidates, &mut seen, FfmpegSource::Path, dir);
        }
    }

    candidates
}

fn env_dir(name: &str) -> Option<PathBuf> {
    let value = std::env::var_os(name)?;
    if value.is_empty() {
        return None;
    }
    let path = PathBuf::from(value);
    if path.is_file() {
        path.parent().map(Path::to_path_buf)
    } else {
        Some(path)
    }
}

fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

fn ancestors(dir: &Path, levels: usize) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(levels);
    let mut current = Some(dir);
    for _ in 0..levels {
        let Some(path) = current else { break };
        out.push(path.to_path_buf());
        current = path.parent();
    }
    out
}

fn push_candidate(
    candidates: &mut Vec<(FfmpegSource, PathBuf)>,
    seen: &mut HashSet<String>,
    source: FfmpegSource,
    dir: PathBuf,
) {
    let key = path_key(&dir);
    if seen.insert(key) {
        candidates.push((source, dir));
    }
}

fn path_key(path: &Path) -> String {
    let normalized = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .replace('/', "\\");
    if cfg!(windows) {
        normalized.to_ascii_lowercase()
    } else {
        normalized
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(format!(
                "media-runtime-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, b"fake").unwrap();
    }

    fn exe_names(dir: &Path, stem: &str) -> PathBuf {
        if cfg!(windows) {
            dir.join(format!("{stem}.exe"))
        } else {
            dir.join(stem)
        }
    }

    fn install_pair(dir: &Path) {
        touch(&exe_names(dir, "ffmpeg"));
        touch(&exe_names(dir, "ffprobe"));
    }

    #[test]
    fn finds_tools_in_dir_and_bin_subdir() {
        let root = temp_dir("layout");
        let direct = root.join("direct");
        install_pair(&direct);
        let (ffmpeg, ffprobe) = tools_in_dir(&direct).expect("根目录应命中");
        assert_eq!(ffmpeg, exe_names(&direct, "ffmpeg"));
        assert_eq!(ffprobe, exe_names(&direct, "ffprobe"));

        let nested = root.join("nested");
        install_pair(&nested.join("bin"));
        let (ffmpeg, _) = tools_in_dir(&nested).expect("bin/ 应命中");
        assert_eq!(ffmpeg, exe_names(&nested.join("bin"), "ffmpeg"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn incomplete_pair_is_ignored() {
        let root = temp_dir("incomplete");
        touch(&exe_names(&root, "ffmpeg"));
        assert_eq!(tools_in_dir(&root), None, "只有 ffmpeg 不能当完整工具链");
        touch(&exe_names(&root, "ffprobe"));
        assert!(tools_in_dir(&root).is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn search_order_is_env_then_packaged_then_runtime_then_path() {
        let root = temp_dir("order");
        let env = root.join("env");
        let packaged = root.join("packaged");
        let runtime = root.join("runtime");
        install_pair(&env);
        install_pair(&packaged);
        install_pair(&runtime);
        let candidates = vec![
            (FfmpegSource::EnvDir, env.clone()),
            (FfmpegSource::Packaged, packaged.clone()),
            (FfmpegSource::RuntimeDir, runtime.clone()),
        ];
        let tools = find_tools(&candidates).expect("应命中环境目录");
        assert_eq!(tools.source, FfmpegSource::EnvDir);

        // 环境目录只有半套时继续向后找。
        std::fs::remove_file(exe_names(&env, "ffprobe")).unwrap();
        let tools = find_tools(&candidates).expect("应回退到打包资源");
        assert_eq!(tools.source, FfmpegSource::Packaged);
        assert!(tools.ffmpeg.starts_with(&packaged));

        // 打包目录也失效 → 落到 .runtime。
        std::fs::remove_file(exe_names(&packaged, "ffmpeg")).unwrap();
        let tools = find_tools(&candidates).expect("应回退到 .runtime");
        assert_eq!(tools.source, FfmpegSource::RuntimeDir);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn missing_everything_returns_none_without_spawning() {
        let root = temp_dir("missing");
        let candidates = vec![(FfmpegSource::Packaged, root.clone())];
        // 该测试只检查文件系统结果，不调用 locate_ffmpeg（PATH 上可能有真 ffmpeg）。
        assert_eq!(find_tools(&candidates), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ancestors_stop_at_drive_root() {
        let dir = Path::new("C:/a/b");
        let got = ancestors(dir, 5);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], PathBuf::from("C:/a/b"));
        assert_eq!(got[2], PathBuf::from("C:/"));
    }
}
