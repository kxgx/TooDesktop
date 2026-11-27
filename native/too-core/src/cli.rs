//! CLI 定义与命令分发（clap 解析；参数错误统一报「参数不正确」，退出码 2）。

use clap::{Args, Parser, Subcommand};
use serde_json::Value;

use crate::error::*;
use crate::output::Sink;
use crate::{download, extract, hardware, import, verify};

#[derive(Parser)]
#[command(
    name = "too-core",
    disable_help_flag = true,
    disable_version_flag = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// 下载（断点续传 + 校验 + 多镜像）
    Download(DownloadCmd),
    /// 解压（tar.bz2 / tar.gz / tgz / zip）
    Extract(ExtractCmd),
    /// 导入模型
    Import(ImportCmd),
    /// 硬件检测
    Hardware(HardwareCmd),
    /// 校验文件
    Verify(VerifyCmd),
}

#[derive(Args)]
pub struct DownloadCmd {
    /// 目标文件
    #[arg(long = "out")]
    pub out: String,
    /// 期望字节数
    #[arg(long = "bytes")]
    pub bytes: u64,
    /// 期望 SHA-256（十六进制）
    #[arg(long = "sha256")]
    pub sha256: String,
    /// 下载地址（可重复，多个镜像依次尝试；必须是无凭据的 https）
    #[arg(long = "url", required = true)]
    pub urls: Vec<String>,
    /// 本地临时目录（download 不使用，仅为兼容保留）
    #[arg(long = "temp")]
    pub temp: Option<String>,
    /// 代理地址（缺省读 HTTPS_PROXY/HTTP_PROXY 环境变量）
    #[arg(long = "proxy")]
    pub proxy: Option<String>,
    /// 连接超时（秒，默认 30）
    #[arg(long = "timeout-secs", default_value_t = 30)]
    pub timeout_secs: u64,
    /// 空闲超时（秒，默认 60）
    #[arg(long = "idle-timeout-secs", default_value_t = 60)]
    pub idle_timeout_secs: u64,
    /// 每个下载源的尝试次数（默认 3）
    #[arg(long = "attempts", default_value_t = 3)]
    pub attempts: u32,
}

#[derive(Args)]
pub struct ExtractCmd {
    /// 压缩包
    #[arg(long = "archive")]
    pub archive: String,
    /// 解压到
    #[arg(long = "into")]
    pub into: String,
    /// 本地临时目录
    #[arg(long = "temp")]
    pub temp: Option<String>,
}

#[derive(Args)]
pub struct ImportCmd {
    /// 文件或目录（可重复）
    #[arg(long = "file", required = true)]
    pub files: Vec<String>,
    /// 模型根目录
    #[arg(long = "models")]
    pub models: String,
    /// 本地临时目录
    #[arg(long = "temp")]
    pub temp: Option<String>,
}

#[derive(Args)]
pub struct HardwareCmd {
    /// llama-server 路径（可选，用于交叉参考）
    #[arg(long = "llama-server")]
    pub llama_server: Option<String>,
}

#[derive(Args)]
pub struct VerifyCmd {
    /// 文件
    #[arg(long = "file")]
    pub file: String,
    /// 期望字节数
    #[arg(long = "bytes")]
    pub bytes: u64,
    /// 期望 SHA-256（十六进制）
    #[arg(long = "sha256")]
    pub sha256: String,
}

impl Cli {
    /// 子命令名（结果行里的 `op`）。
    pub fn op_name(&self) -> &'static str {
        match self.command {
            Command::Download(_) => "download",
            Command::Extract(_) => "extract",
            Command::Import(_) => "import",
            Command::Hardware(_) => "hardware",
            Command::Verify(_) => "verify",
        }
    }

    /// 执行命令，返回结果数据。
    pub fn run(&self, sink: &Sink) -> Result<Value, CoreError> {
        match &self.command {
            Command::Download(a) => {
                if !verify::is_valid_sha256_hex(&a.sha256) || a.urls.is_empty() {
                    return Err(CoreError::bad_args());
                }
                // 超时与重试次数必须为正数。
                if a.timeout_secs == 0 || a.idle_timeout_secs == 0 || a.attempts == 0 {
                    return Err(CoreError::bad_args());
                }
                download::run(
                    &download::DownloadArgs {
                        out: &a.out,
                        bytes: a.bytes,
                        sha256: &a.sha256,
                        urls: &a.urls,
                        net: download::NetOptions {
                            proxy: a.proxy.clone(),
                            connect_timeout_secs: a.timeout_secs,
                            idle_timeout_secs: a.idle_timeout_secs,
                            attempts_per_source: a.attempts,
                        },
                    },
                    sink,
                )
            }
            Command::Extract(a) => {
                if a.archive.is_empty() || a.into.is_empty() {
                    return Err(CoreError::bad_args());
                }
                extract::run(
                    &extract::ExtractArgs {
                        archive: &a.archive,
                        into: &a.into,
                        temp: a.temp.as_deref(),
                    },
                    sink,
                )
            }
            Command::Import(a) => {
                if a.files.is_empty() || a.models.is_empty() {
                    return Err(CoreError::bad_args());
                }
                import::run(
                    &import::ImportArgs {
                        files: &a.files,
                        models: &a.models,
                        temp: a.temp.as_deref(),
                    },
                    sink,
                )
            }
            Command::Hardware(a) => hardware::run(a.llama_server.as_deref()),
            Command::Verify(a) => {
                if !verify::is_valid_sha256_hex(&a.sha256) {
                    return Err(CoreError::bad_args());
                }
                verify::run(&verify::VerifyArgs {
                    file: &a.file,
                    bytes: a.bytes,
                    sha256: &a.sha256,
                })
            }
        }
    }
}

/// 参数解析失败时，尽力推断子命令名（用于结果行的 `op`）。
pub fn guess_op() -> &'static str {
    for arg in std::env::args().skip(1) {
        return match arg.as_str() {
            "download" => "download",
            "extract" => "extract",
            "import" => "import",
            "hardware" => "hardware",
            "verify" => "verify",
            _ => "unknown",
        };
    }
    "unknown"
}
