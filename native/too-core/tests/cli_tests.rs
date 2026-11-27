//! CLI 契约测试：NDJSON 结果行、退出码、文案规范、子命令冒烟。

mod common;

use std::fs;

use common::{make_zip, run_cli, sha256_hex, test_bytes, TestDir};
use too_core::error::user_texts;

/// 文案规范：不得出现盘符、绝对路径、路径分隔、开发命令等。
fn assert_clean_text(text: &str, ctx: &str) {
    assert!(!text.contains('\\'), "{ctx} 不得含路径分隔符: {text}");
    assert!(!text.contains(':'), "{ctx} 不得含冒号: {text}");
    // 斜杠只允许作为「0.0 / 1.0」这类数字分隔（两侧有空格）。
    for (i, ch) in text.char_indices() {
        if ch == '/' {
            let before = text[..i].chars().next_back();
            let after = text[i + 1..].chars().next();
            assert_eq!(before, Some(' '), "{ctx} 不得含路径: {text}");
            assert_eq!(after, Some(' '), "{ctx} 不得含路径: {text}");
        }
    }
    assert!(
        !text.to_ascii_lowercase().contains(".cmd"),
        "{ctx} 不得含开发命令: {text}"
    );
    assert!(!text.contains('\u{0}'), "{ctx} 不得含空字符");
    for forbidden in ["scripts", "cargo ", "npm ", "node "] {
        assert!(
            !text
                .to_ascii_lowercase()
                .contains(&forbidden.to_ascii_lowercase()),
            "{ctx} 不得含开发痕迹 {forbidden}: {text}"
        );
    }
}

#[test]
fn all_user_texts_follow_the_wording_rules() {
    for text in user_texts() {
        assert_clean_text(&text, "用户文案");
        assert!(!text.trim().is_empty(), "文案不能为空");
    }
}

#[test]
fn verify_success_emits_ok_line() {
    let dir = TestDir::new();
    let file = dir.join("model.bin");
    let data = test_bytes(12_345);
    fs::write(&file, &data).unwrap();
    let sha = sha256_hex(&data);

    let (code, result, progress) = run_cli(&[
        "verify",
        "--file",
        file.to_str().unwrap(),
        "--bytes",
        "12345",
        "--sha256",
        &sha,
    ]);
    assert_eq!(code, 0);
    assert_eq!(result["ok"], true);
    assert_eq!(result["op"], "verify");
    assert_eq!(result["data"]["bytes"], 12345);
    assert!(progress.is_empty(), "verify 无进度事件");
}

#[test]
fn verify_mismatch_exits_one_with_clean_message() {
    let dir = TestDir::new();
    let file = dir.join("model.bin");
    fs::write(&file, b"abc").unwrap();

    let (code, result, _) = run_cli(&[
        "verify",
        "--file",
        file.to_str().unwrap(),
        "--bytes",
        "3",
        "--sha256",
        &"0".repeat(64),
    ]);
    assert_eq!(code, 1);
    assert_eq!(result["ok"], false);
    assert_eq!(result["op"], "verify");
    assert_eq!(result["error"]["code"], "checksum_mismatch");
    assert_eq!(result["error"]["message"], "文件校验不一致");
    assert_clean_text(result["error"]["message"].as_str().unwrap(), "错误文案");
}

#[test]
fn verify_size_mismatch_and_missing_file() {
    let dir = TestDir::new();
    let file = dir.join("model.bin");
    fs::write(&file, b"abcd").unwrap();
    let (code, result, _) = run_cli(&[
        "verify",
        "--file",
        file.to_str().unwrap(),
        "--bytes",
        "3",
        "--sha256",
        &"0".repeat(64),
    ]);
    assert_eq!(code, 1);
    assert_eq!(result["error"]["code"], "size_mismatch");
    assert_eq!(result["error"]["message"], "文件校验不一致");

    let (code, result, _) = run_cli(&[
        "verify",
        "--file",
        dir.join("nope.bin").to_str().unwrap(),
        "--bytes",
        "3",
        "--sha256",
        &"0".repeat(64),
    ]);
    assert_eq!(code, 1);
    assert_eq!(result["error"]["code"], "file_not_found");
    assert_eq!(result["error"]["message"], "找不到要处理的文件");
    assert_clean_text(result["error"]["message"].as_str().unwrap(), "错误文案");
}

#[test]
fn bad_arguments_exit_two() {
    let valid_sha = "a".repeat(64);
    let cases: Vec<Vec<&str>> = vec![
        vec![],
        vec!["verify"],
        vec!["verify", "--file", "x"],
        vec!["download", "--out", "x", "--bytes", "1", "--sha256", "zz"],
        vec![
            "download", "--out", "x", "--bytes", "1", "--sha256", &valid_sha,
        ],
        vec!["nonsense"],
        // 网络参数必须为正数。
        vec![
            "download",
            "--out",
            "x",
            "--bytes",
            "1",
            "--sha256",
            &valid_sha,
            "--url",
            "https://a.invalid/x",
            "--attempts",
            "0",
        ],
        vec![
            "download",
            "--out",
            "x",
            "--bytes",
            "1",
            "--sha256",
            &valid_sha,
            "--url",
            "https://a.invalid/x",
            "--timeout-secs",
            "0",
        ],
        vec![
            "download",
            "--out",
            "x",
            "--bytes",
            "1",
            "--sha256",
            &valid_sha,
            "--url",
            "https://a.invalid/x",
            "--idle-timeout-secs",
            "0",
        ],
        // 非法代理地址。
        vec![
            "download",
            "--out",
            "x",
            "--bytes",
            "1",
            "--sha256",
            &valid_sha,
            "--url",
            "https://a.invalid/x",
            "--proxy",
            ":::bad",
        ],
    ];
    for args in cases {
        let (code, result, _) = run_cli(&args);
        assert_eq!(code, 2, "参数错误应退出 2: {args:?}");
        assert_eq!(result["ok"], false);
        assert_eq!(result["error"]["code"], "bad_args");
        assert_eq!(result["error"]["message"], "参数不正确");
        assert_clean_text(result["error"]["message"].as_str().unwrap(), "错误文案");
    }
}

#[test]
fn extract_cli_smoke_and_ndjson_shape() {
    let dir = TestDir::new();
    let archive = dir.join("pack.zip");
    fs::write(
        &archive,
        make_zip(&[("a.txt", b"aaa"), ("sub/b.txt", b"bbb")]),
    )
    .unwrap();
    let into = dir.join("out");

    let (code, result, progress) = run_cli(&[
        "extract",
        "--archive",
        archive.to_str().unwrap(),
        "--into",
        into.to_str().unwrap(),
        "--temp",
        dir.join("tmp").to_str().unwrap(),
    ]);
    assert_eq!(code, 0);
    assert_eq!(result["ok"], true);
    assert_eq!(result["op"], "extract");
    assert_eq!(result["data"]["count"], 2);
    let files: Vec<String> = result["data"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(files, vec!["a.txt".to_string(), "sub/b.txt".to_string()]);
    assert_eq!(fs::read(into.join("sub/b.txt")).unwrap(), b"bbb");
    assert!(progress.iter().all(|p| p.get("progress").is_some()));
}

#[test]
fn extract_failure_exits_one() {
    let dir = TestDir::new();
    let archive = dir.join("pack.zip");
    fs::write(&archive, b"garbage").unwrap();
    let (code, result, _) = run_cli(&[
        "extract",
        "--archive",
        archive.to_str().unwrap(),
        "--into",
        dir.join("out").to_str().unwrap(),
        "--temp",
        dir.join("tmp").to_str().unwrap(),
    ]);
    assert_eq!(code, 1);
    assert_eq!(result["error"]["code"], "bad_archive");
    assert_clean_text(result["error"]["message"].as_str().unwrap(), "错误文案");
}

#[test]
fn import_cli_smoke() {
    let dir = TestDir::new();
    let model = dir.join("chat.gguf");
    fs::write(&model, b"data").unwrap();
    let models = dir.join("models");
    let (code, result, _) = run_cli(&[
        "import",
        "--file",
        model.to_str().unwrap(),
        "--models",
        models.to_str().unwrap(),
    ]);
    assert_eq!(code, 0);
    assert_eq!(result["ok"], true);
    assert_eq!(result["op"], "import");
    assert_eq!(result["data"]["imported"][0]["kind"], "llm");
    assert!(models.join("llm/selected.json").exists());
}

#[test]
fn download_rejects_insecure_urls() {
    let dir = TestDir::new();
    let out = dir.join("model.bin");
    let cases = [
        "http://example.invalid/f",            // 明文 http
        "https://user:pass@example.invalid/f", // 带凭据
        "ftp://example.invalid/f",             // 非 https
    ];
    for url in cases {
        let (code, result, _) = run_cli(&[
            "download",
            "--out",
            out.to_str().unwrap(),
            "--bytes",
            "1",
            "--sha256",
            &"0".repeat(64),
            "--url",
            url,
        ]);
        assert_eq!(code, 1, "{url} 应按业务失败处理");
        assert_eq!(result["error"]["code"], "insecure_url");
        assert_eq!(result["error"]["message"], "下载地址不安全");
        assert_clean_text(result["error"]["message"].as_str().unwrap(), "错误文案");
    }
}

#[test]
fn hardware_cli_smoke() {
    // 无 GPU 的环境（如 windows-latest）允许「没有检测到可用的显卡信息」，
    // 其余环境只做字段形状校验，不绑定具体显卡。
    let (code, result, _) = run_cli(&["hardware"]);
    if code == 1 {
        assert_eq!(result["error"]["code"], "hardware_failed");
        assert_clean_text(result["error"]["message"].as_str().unwrap(), "错误文案");
        return;
    }
    assert_eq!(code, 0, "result: {result}");
    assert_eq!(result["ok"], true);
    assert_eq!(result["op"], "hardware");
    let data = &result["data"];
    assert_eq!(data["source"], "dxgi");
    assert!(
        data["gpu"].as_str().map(|s| !s.is_empty()).unwrap_or(false),
        "gpu 应为非空字符串"
    );
    assert!(data["vramGb"].as_f64().is_some(), "vramGb 应为数字");
    assert!(data["vramGb"].as_f64().unwrap() >= 0.0);
    assert!(data["ramGb"].as_f64().is_some(), "ramGb 应为数字");
    assert!(data["ramGb"].as_f64().unwrap() > 0.0);
    assert!(data["dedicated"].as_bool().is_some(), "dedicated 应为布尔");
    assert!(data["llamaDevices"].is_array());
    let line = result.to_string();
    assert!(!line.to_ascii_lowercase().contains(".cmd"));
}

#[test]
fn output_is_ndjson_with_result_line_last() {
    let dir = TestDir::new();
    let file = dir.join("m.bin");
    fs::write(&file, b"x").unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_too-core"))
        .args([
            "verify",
            "--file",
            file.to_str().unwrap(),
            "--bytes",
            "1",
            "--sha256",
            &sha256_hex(b"x"),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "verify 只有一行结果: {stdout}");
    let parsed: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(parsed["ok"], true);
    assert!(output.stderr.as_slice().is_empty(), "stderr 应为空");
}
