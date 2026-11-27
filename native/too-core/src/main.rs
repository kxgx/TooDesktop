//! too-core 命令行入口。
//!
//! 输出契约：一行一条 NDJSON；最后一条为结果行。
//! 退出码：0 成功；1 业务失败；2 参数错误。

use clap::Parser;

use too_core::cli;
use too_core::error::{CoreError, CODE_BAD_ARGS, MSG_BAD_ARGS};
use too_core::output;

fn main() {
    output::init_console();
    let code = run();
    std::process::exit(code);
}

fn run() -> i32 {
    let cli = match cli::Cli::try_parse() {
        Ok(cli) => cli,
        Err(_) => {
            // 参数错误：不输出解析器的英文提示，统一给出通用文案。
            output::err_line(cli::guess_op(), CODE_BAD_ARGS, MSG_BAD_ARGS);
            return 2;
        }
    };
    let op = cli.op_name();
    let sink = |value: &serde_json::Value| output::progress_line(value);
    match cli.run(&sink) {
        Ok(data) => {
            output::ok_line(op, data);
            0
        }
        Err(e) => {
            output::err_line(op, e.code, e.message);
            // 参数错误退出 2，业务失败退出 1。
            if e == CoreError::bad_args() {
                2
            } else {
                1
            }
        }
    }
}
