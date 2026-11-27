//! too-core：TooDesktop 底层核心库。
//!
//! 提供下载（断点续传 + 校验）、安全解压、模型导入、硬件检测、校验五个能力。
//! 二进制 `too-core`（见 `main.rs`）把结果以 NDJSON 输出。

pub mod cli;
pub mod download;
pub mod error;
pub mod extract;
pub mod fsutil;
pub mod hardware;
pub mod import;
pub mod output;
pub mod verify;
