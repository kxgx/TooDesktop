//! pxdiff：逐像素截图对比工具（独立 bin，纯 Rust）。
//!
//! ```text
//! pxdiff <a.png> <b.png> [--out diff.png] [--threshold N]
//! ```
//! 详见 `too_desktop_egui::pxdiff::USAGE`。退出码：0 一致 / 1 有差异 / 2 错误。

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{}", too_desktop_egui::pxdiff::USAGE);
        std::process::exit(0);
    }
    let code =
        too_desktop_egui::pxdiff::run_cli(&args, &mut std::io::stdout(), &mut std::io::stderr());
    std::process::exit(code);
}
