//! 下载测试：断点续传（`<目标>.partial`）、多镜像、校验失败清理、HTTPS 拒绝、代理、超时/重试参数。

mod common;

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{sha256_hex, test_bytes, Behavior, TestDir, TestServer};
use too_core::download::{
    build_client, download_with, partial_path, run, DownloadArgs, NetOptions,
};
use too_core::error::*;
use too_core::output::Sink;

#[derive(Clone)]
struct Recorder {
    events: Arc<Mutex<Vec<serde_json::Value>>>,
}

impl Recorder {
    fn new() -> Self {
        Recorder {
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn sink(&self) -> Box<Sink> {
        let events = Arc::clone(&self.events);
        Box::new(move |v: &serde_json::Value| {
            events.lock().unwrap().push(v.clone());
        })
    }

    fn phases(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|v| v.get("phase")?.as_str().map(|s| s.to_string()))
            .collect()
    }

    fn assert_progress_shape(&self) {
        for e in self.events.lock().unwrap().iter() {
            assert!(e["phase"].is_string(), "缺少 phase: {e}");
            assert!(e["completedBytes"].is_u64(), "缺少 completedBytes: {e}");
            assert!(e["totalBytes"].is_u64(), "缺少 totalBytes: {e}");
            assert!(e["bytesPerSecond"].is_u64(), "缺少 bytesPerSecond: {e}");
        }
    }
}

fn net(attempts_per_source: u32) -> NetOptions {
    NetOptions {
        proxy: None,
        connect_timeout_secs: 5,
        idle_timeout_secs: 15,
        attempts_per_source,
    }
}

fn plain_client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder().build().unwrap()
}

fn args_for<'a>(
    out: &'a str,
    data: &[u8],
    sha: &'a str,
    urls: &'a [String],
    net: NetOptions,
) -> DownloadArgs<'a> {
    DownloadArgs {
        out,
        bytes: data.len() as u64,
        sha256: sha,
        urls,
        net,
    }
}

#[test]
fn downloads_with_resume_and_full_result() {
    let data = Arc::new(test_bytes(400_000));
    let sha = sha256_hex(&data);
    let server = TestServer::start(
        data.clone(),
        Behavior::DropAfter {
            first_n: 1,
            bytes: 100_000,
        },
    );
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();
    let partial = partial_path(&out);

    let rec = Recorder::new();
    let sink = rec.sink();
    let urls = [server.url.clone()];
    let args = args_for(&out, &data, &sha, &urls, net(2));
    let value = download_with(&plain_client(), &args, &*sink).expect("下载应成功");
    assert_eq!(value["path"], out.as_str());
    assert_eq!(value["bytes"], data.len() as u64);
    assert_eq!(fs::read(&out).unwrap(), data.as_slice(), "文件内容应一致");
    assert!(!partial.exists(), "成功后 <目标>.partial 应已被改名移走");

    // 断点续传：第二次请求带 Range，从 <目标>.partial 的实际长度继续。
    let lines = server.request_lines();
    assert!(lines.len() >= 2, "应至少两次请求: {lines:?}");
    assert!(!lines[0].contains("bytes="), "首次请求无 Range");
    assert!(
        lines[1].contains("bytes=100000-"),
        "第二次请求应从断点续传: {lines:?}"
    );

    let phases = rec.phases();
    assert!(
        phases.contains(&"downloading".to_string()),
        "缺少 downloading 阶段: {phases:?}"
    );
    assert!(
        phases.contains(&"verifying".to_string()),
        "缺少 verifying: {phases:?}"
    );
    assert!(
        phases.contains(&"moving".to_string()),
        "缺少 moving: {phases:?}"
    );
    rec.assert_progress_shape();
}

#[test]
fn resume_across_runs_keeps_partial_next_to_target() {
    let data = Arc::new(test_bytes(300_000));
    let sha = sha256_hex(&data);
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();
    let partial = partial_path(&out);

    // 第一次：每个连接都中途断开，下载失败但断点保留。
    let drop_server = TestServer::start(
        data.clone(),
        Behavior::DropAfter {
            first_n: 99,
            bytes: 50_000,
        },
    );
    let err = download_with(
        &plain_client(),
        &args_for(&out, &data, &sha, &[drop_server.url.clone()], net(2)),
        &|_| {},
    )
    .unwrap_err();
    assert_eq!(err.code, CODE_DOWNLOAD_FAILED);
    assert_eq!(err.message, MSG_DOWNLOAD_FAILED);

    // 断点文件固定是 <目标>.partial，与目标同目录。
    assert_eq!(partial, dir.join("model.bin.partial"));
    assert!(partial.exists(), "断点文件 <目标>.partial 应保留");
    assert_eq!(fs::metadata(&partial).unwrap().len(), 100_000);

    // 第二次：从断点继续，成功后原子改名。
    let good_server = TestServer::start(data.clone(), Behavior::Normal);
    download_with(
        &plain_client(),
        &args_for(&out, &data, &sha, &[good_server.url.clone()], net(2)),
        &|_| {},
    )
    .expect("续传应成功");
    assert_eq!(fs::read(&out).unwrap(), data.as_slice());
    assert!(!partial.exists(), "成功后断点文件应改名为目标");
    let lines = good_server.request_lines();
    assert!(
        lines[0].contains("bytes=100000-"),
        "应从 <目标>.partial 的实际长度续传: {lines:?}"
    );
}

#[test]
fn checksum_mismatch_deletes_partial() {
    let data = Arc::new(test_bytes(50_000));
    let wrong_sha = sha256_hex(b"something else entirely");
    let server = TestServer::start(data.clone(), Behavior::Normal);
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();
    let partial = partial_path(&out);

    let err = download_with(
        &plain_client(),
        &args_for(&out, &data, &wrong_sha, &[server.url.clone()], net(1)),
        &|_| {},
    )
    .unwrap_err();
    assert_eq!(err.code, CODE_CHECKSUM_MISMATCH);
    assert_eq!(err.message, "文件校验不一致");
    assert!(!dir.join("model.bin").exists(), "目标文件不应生成");
    assert!(!partial.exists(), "校验失败应删除 <目标>.partial");
}

#[test]
fn mirrors_are_tried_in_order() {
    let data = Arc::new(test_bytes(20_000));
    let sha = sha256_hex(&data);
    let bad = TestServer::start(data.clone(), Behavior::Status(500));
    let good = TestServer::start(data.clone(), Behavior::Normal);
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();

    download_with(
        &plain_client(),
        &args_for(
            &out,
            &data,
            &sha,
            &[bad.url.clone(), good.url.clone()],
            net(1),
        ),
        &|_| {},
    )
    .expect("第二个镜像应成功");
    assert_eq!(fs::read(&out).unwrap(), data.as_slice());
    assert!(!bad.request_lines().is_empty(), "第一个镜像先被尝试");
    assert!(!good.request_lines().is_empty(), "然后尝试第二个镜像");
}

#[test]
fn intact_target_skips_download() {
    let data = Arc::new(test_bytes(10_000));
    let sha = sha256_hex(&data);
    let server = TestServer::start(data.clone(), Behavior::Normal);
    let dir = TestDir::new();
    let out = dir.join("model.bin");
    fs::write(&out, data.as_slice()).unwrap();

    download_with(
        &plain_client(),
        &args_for(
            out.to_str().unwrap(),
            &data,
            &sha,
            &[server.url.clone()],
            net(1),
        ),
        &|_| {},
    )
    .expect("已存在的完好文件应直接成功");
    assert!(server.request_lines().is_empty(), "不应发起网络请求");
}

#[test]
fn server_without_range_support_restarts_cleanly() {
    let data = Arc::new(test_bytes(120_000));
    let sha = sha256_hex(&data);
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();
    // 直接预置 <目标>.partial：模拟上次下到一半。
    fs::write(partial_path(&out), &data[..30_000]).unwrap();

    let no_range = TestServer::start(data.clone(), Behavior::NoRange);
    download_with(
        &plain_client(),
        &args_for(&out, &data, &sha, &[no_range.url.clone()], net(1)),
        &|_| {},
    )
    .expect("不支持断点的服务器也应完成");
    assert_eq!(fs::read(&out).unwrap(), data.as_slice());
    assert!(!partial_path(&out).exists());
    let lines = no_range.request_lines();
    assert!(
        lines[0].contains("bytes=30000-"),
        "先尝试从断点续传: {lines:?}"
    );
}

#[test]
fn per_source_attempts_are_respected() {
    let data = Arc::new(test_bytes(5_000));
    let sha = sha256_hex(&data);
    let dir = TestDir::new();

    for attempts in [1u32, 2] {
        let server = TestServer::start(data.clone(), Behavior::Status(500));
        let out = dir
            .join(&format!("m{attempts}.bin"))
            .to_str()
            .unwrap()
            .to_string();
        let err = download_with(
            &plain_client(),
            &args_for(&out, &data, &sha, &[server.url.clone()], net(attempts)),
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(err.code, CODE_DOWNLOAD_FAILED);
        assert_eq!(
            server.request_lines().len(),
            attempts as usize,
            "每个源应尝试 {attempts} 次"
        );
    }
}

#[test]
fn explicit_proxy_routes_traffic() {
    let data = Arc::new(test_bytes(20_000));
    let sha = sha256_hex(&data);
    // 用本地服务器冒充代理：收到的是绝对地址请求行。
    let proxy = TestServer::start(data.clone(), Behavior::Normal);
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();

    let net = NetOptions {
        proxy: Some(proxy.url.clone()),
        ..net(1)
    };
    let client = build_client(&net).unwrap();
    let urls = ["http://models.fake.invalid/file.bin".to_string()];
    download_with(&client, &args_for(&out, &data, &sha, &urls, net), &|_| {})
        .expect("应经代理下载成功");
    assert_eq!(fs::read(&out).unwrap(), data.as_slice());
    let lines = proxy.request_lines();
    assert!(
        lines[0].contains("http://models.fake.invalid/file.bin"),
        "代理应收到绝对地址请求: {lines:?}"
    );
}

#[test]
fn insecure_urls_are_rejected_before_any_request() {
    let data = Arc::new(test_bytes(1_000));
    let sha = sha256_hex(&data);
    let server = TestServer::start(data.clone(), Behavior::Normal);
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();

    for bad_url in [
        server.url.clone(),                            // http 明文
        "https://user:pass@127.0.0.1:1/f".to_string(), // 带凭据
        "ftp://127.0.0.1:1/f".to_string(),             // 非 https
        "not a url".to_string(),                       // 无法解析
    ] {
        let err = run(
            &args_for(&out, &data, &sha, &[bad_url.clone()], net(1)),
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(err.code, CODE_INSECURE_URL, "应拒绝: {bad_url}");
        assert_eq!(err.message, "下载地址不安全");
    }
    assert!(
        server.request_lines().is_empty(),
        "拒绝的地址不应发起任何请求"
    );
}

#[test]
fn idle_timeout_gives_up_on_stalled_connection() {
    let data = Arc::new(test_bytes(200_000));
    let sha = sha256_hex(&data);
    let server = TestServer::start(data.clone(), Behavior::Stall { after: 5_000 });
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();

    let started = Instant::now();
    let net = NetOptions {
        idle_timeout_secs: 2,
        ..net(1)
    };
    let err = download_with(
        &plain_client(),
        &args_for(&out, &data, &sha, &[server.url.clone()], net),
        &|_| {},
    )
    .unwrap_err();
    assert_eq!(err.code, CODE_DOWNLOAD_FAILED);
    assert!(
        started.elapsed().as_secs() < 20,
        "空闲超时应放弃卡死的连接，而不是一直等待: {:?}",
        started.elapsed()
    );
    assert!(
        partial_path(&out).exists(),
        "放弃的断点保留在 <目标>.partial"
    );
}

#[test]
fn stale_attempt_cannot_recreate_partial_after_restart() {
    // attempt1 卡在等响应头 → 空闲超时放弃 → attempt2 完成下载并改名；
    // 旧线程稍后才拿到响应，不得重建 / 截断 <目标>.partial。
    let data = Arc::new(test_bytes(120_000));
    let sha = sha256_hex(&data);
    let server = TestServer::start(
        data.clone(),
        Behavior::StallHead {
            first_n: 1,
            delay_ms: 2500,
        },
    );
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();
    let net = NetOptions {
        idle_timeout_secs: 1,
        ..net(2)
    };
    download_with(
        &plain_client(),
        &args_for(&out, &data, &sha, &[server.url.clone()], net),
        &|_| {},
    )
    .expect("重启的尝试应成功");
    assert_eq!(fs::read(&out).unwrap(), data.as_slice());
    // 等旧线程醒来（2.5s 后才拿到响应），确认它没有留下任何痕迹。
    std::thread::sleep(Duration::from_millis(3200));
    assert_eq!(
        fs::read(&out).unwrap(),
        data.as_slice(),
        "目标不得被旧线程改动"
    );
    assert!(
        !partial_path(&out).exists(),
        "旧线程不得重建 <目标>.partial"
    );
}

#[test]
fn stale_writer_cannot_corrupt_completed_file() {
    // attempt1 下到一半后卡住 → 空闲超时放弃 → attempt2 从断点完成；
    // 旧连接晚到的剩余数据不得写入（否则会写坏已改名的目标文件）。
    let data = Arc::new(test_bytes(200_000));
    let sha = sha256_hex(&data);
    let server = TestServer::start(
        data.clone(),
        Behavior::StallResume {
            first_n: 1,
            bytes: 50_000,
            pause_ms: 2500,
        },
    );
    let dir = TestDir::new();
    let out = dir.join("model.bin").to_str().unwrap().to_string();
    let net = NetOptions {
        idle_timeout_secs: 1,
        ..net(2)
    };
    download_with(
        &plain_client(),
        &args_for(&out, &data, &sha, &[server.url.clone()], net),
        &|_| {},
    )
    .expect("续传应成功");
    assert_eq!(fs::read(&out).unwrap(), data.as_slice());
    std::thread::sleep(Duration::from_millis(3200));
    assert_eq!(
        fs::read(&out).unwrap(),
        data.as_slice(),
        "被放弃的旧线程不得写坏目标文件"
    );
    assert!(!partial_path(&out).exists());
}

#[test]
fn invalid_sha_parameter_is_a_bad_arg() {
    let dir = TestDir::new();
    let out_path = dir.join("x.bin");
    let args = DownloadArgs {
        out: out_path.to_str().unwrap(),
        bytes: 1,
        sha256: "not-hex",
        urls: &["https://example.invalid/x".to_string()],
        net: net(1),
    };
    let err = run(&args, &|_| {}).unwrap_err();
    assert_eq!(err.code, CODE_BAD_ARGS);
}
