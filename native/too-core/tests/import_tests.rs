//! 导入测试：分类落位、整目录替换、selected.json、跳过原因。

mod common;

use std::fs;
use std::path::Path;

use common::{make_tar_bz2, make_tar_gz, make_zip, test_bytes, TestDir};
use too_core::import::{replace_dir_contents, run, ImportArgs};
use too_core::output::Sink;

fn silent_sink() -> Box<Sink> {
    Box::new(|_: &serde_json::Value| {})
}

fn import_files(files: &[String], models: &Path) -> serde_json::Value {
    let sink = silent_sink();
    // staging 也放在测试目录内（测试进程只能写工作区）。
    let temp = models.parent().unwrap().join("tmp");
    fs::create_dir_all(&temp).unwrap();
    let args = ImportArgs {
        files,
        models: models.to_str().unwrap(),
        temp: Some(temp.to_str().unwrap()),
    };
    run(&args, &*sink).expect("导入应返回结果")
}

fn write_model(dir: &Path, name: &str, content: &[u8]) -> String {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, content).unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn plain_gguf_becomes_llm_and_selected() {
    let dir = TestDir::new();
    let src = dir.join("src");
    fs::create_dir_all(&src).unwrap();
    let file = write_model(&src, "chat-model.gguf", b"gguf-data");
    let models = dir.join("models");

    let result = import_files(&[file], &models);
    assert_eq!(result["imported"][0]["name"], "chat-model.gguf");
    assert_eq!(result["imported"][0]["kind"], "llm");
    assert_eq!(
        fs::read(models.join("llm/chat-model.gguf")).unwrap(),
        b"gguf-data"
    );
    let selected: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(models.join("llm/selected.json")).unwrap())
            .unwrap();
    assert_eq!(selected["file"], "chat-model.gguf");
}

#[test]
fn llm_import_keeps_other_files_and_rewrites_selected() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    fs::create_dir_all(models.join("llm")).unwrap();
    fs::write(models.join("llm/old.gguf"), b"old").unwrap();
    fs::write(models.join("llm/selected.json"), "{\"file\":\"old.gguf\"}").unwrap();

    let file = write_model(&src, "new.gguf", b"new");
    import_files(&[file], &models);
    assert!(models.join("llm/old.gguf").exists(), "其它 GGUF 不受影响");
    let selected: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(models.join("llm/selected.json")).unwrap())
            .unwrap();
    assert_eq!(selected["file"], "new.gguf");
}

#[test]
fn qwen3_tts_goes_to_tts_without_selected() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(&src, "qwen3-tts-0.6b.gguf", b"tts");
    let result = import_files(&[file], &models);
    assert_eq!(result["imported"][0]["kind"], "tts");
    assert!(models.join("tts/qwen3-tts-0.6b.gguf").exists());
    assert!(!models.join("tts/selected.json").exists());
}

#[test]
fn mmproj_gguf_goes_to_image() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(&src, "vision-mmproj-f16.gguf", b"mm");
    let result = import_files(&[file], &models);
    assert_eq!(result["imported"][0]["kind"], "image");
}

#[test]
fn image_models_go_to_image() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let a = write_model(&src, "qwen-image-vae.safetensors", b"vae");
    let b = write_model(&src, "qwen3-vl-text.gguf", b"vl");
    let result = import_files(&[a, b], &models);
    assert_eq!(result["imported"][0]["kind"], "image");
    assert_eq!(result["imported"][1]["kind"], "image");
    assert!(models.join("image/qwen-image-vae.safetensors").exists());
}

#[test]
fn silero_vad_onnx_goes_to_vad() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(&src, "silero_vad.onnx", b"onnx");
    let result = import_files(&[file], &models);
    assert_eq!(result["imported"][0]["kind"], "vad");
}

#[test]
fn unknown_file_is_skipped_with_reason() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(&src, "random.bin", b"x");
    let result = import_files(&[file], &models);
    assert_eq!(result["imported"].as_array().unwrap().len(), 0);
    assert_eq!(
        result["skipped"][0]["reason"],
        "认不出这个文件。请放“设置 → 模型”里列出的文件"
    );
}

#[test]
fn unknown_archive_is_skipped_with_reason() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(&src, "random-pack.zip", b"x");
    let result = import_files(&[file], &models);
    assert_eq!(
        result["skipped"][0]["reason"],
        "认不出这个压缩包。请放“设置 → 模型”里列出的文件"
    );
}

#[test]
fn missing_file_is_skipped() {
    let dir = TestDir::new();
    let models = dir.join("models");
    let result = import_files(&["不存在的文件.gguf".to_string()], &models);
    assert_eq!(result["skipped"][0]["reason"], "文件不存在或打不开");
}

#[test]
fn fun_asr_archive_replaces_folder() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    // 旧内容：应被整目录替换掉。
    fs::create_dir_all(models.join("asr")).unwrap();
    fs::write(models.join("asr/old-model.onnx"), b"old").unwrap();

    let archive_bytes = make_tar_bz2(&[
        ("model.onnx", b"asr-model", b'0'),
        ("config.json", b"{}", b'0'),
    ]);
    let file = write_model(&src, "fun-asr-en.tar.bz2", &archive_bytes);
    let result = import_files(&[file], &models);
    assert_eq!(result["imported"][0]["kind"], "asr");
    assert_eq!(result["imported"][0]["name"], "fun-asr-en.tar.bz2");
    assert!(models.join("asr/model.onnx").exists());
    assert!(models.join("asr/config.json").exists());
    assert!(
        !models.join("asr/old-model.onnx").exists(),
        "归档导入应整目录替换"
    );
}

#[test]
fn fun_asr_int8_is_skipped() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(
        &src,
        "fun-asr-en-int8.tar.gz",
        &make_tar_gz(&[("m.onnx", b"x", b'0')]),
    );
    let result = import_files(&[file], &models);
    assert_eq!(
        result["skipped"][0]["reason"],
        "这是 int8 版本，很多电脑上识别不出文字，请下载不带 int8 的版本"
    );
    assert!(!models.join("asr").exists());
}

#[test]
fn kws_zip_goes_to_wake() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(&src, "kws-words.zip", &make_zip(&[("word.txt", b"hi")]));
    let result = import_files(&[file], &models);
    assert_eq!(result["imported"][0]["kind"], "wake");
    assert!(models.join("wake/word.txt").exists());
}

#[test]
fn melo_tgz_goes_to_voice() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(
        &src,
        "melo-zh.tgz",
        &make_tar_gz(&[("voice.bin", b"v", b'0')]),
    );
    let result = import_files(&[file], &models);
    assert_eq!(result["imported"][0]["kind"], "voice");
    assert!(models.join("voice/voice.bin").exists());
}

#[test]
fn directory_import_wraps_with_source_name() {
    let dir = TestDir::new();
    let models = dir.join("models");
    let source = dir.join("my-vits-pack");
    fs::create_dir_all(source.join("sub")).unwrap();
    fs::write(source.join("a.bin"), b"a").unwrap();
    fs::write(source.join("sub/b.bin"), b"b").unwrap();

    let result = import_files(&[source.to_str().unwrap().to_string()], &models);
    assert_eq!(result["imported"][0]["kind"], "voice");
    assert_eq!(
        fs::read(models.join("voice/my-vits-pack/a.bin")).unwrap(),
        b"a"
    );
    assert_eq!(
        fs::read(models.join("voice/my-vits-pack/sub/b.bin")).unwrap(),
        b"b"
    );
}

#[test]
fn corrupt_archive_is_skipped_with_chinese_reason() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let file = write_model(&src, "kws-broken.zip", b"PK\x03\x04 not really a zip");
    let result = import_files(&[file], &models);
    assert_eq!(result["skipped"][0]["reason"], "压缩包已损坏或格式不支持");
}

#[test]
fn mixed_batch_reports_both_lists() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    let good = write_model(&src, "ok.gguf", b"g");
    let bad = write_model(&src, "bad.bin", b"b");
    let result = import_files(&[good, bad, "missing.gguf".to_string()], &models);
    assert_eq!(result["imported"].as_array().unwrap().len(), 1);
    assert_eq!(result["skipped"].as_array().unwrap().len(), 2);
}

#[test]
fn progress_events_have_name_stage_and_progress() {
    use std::sync::{Arc, Mutex};
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    // 稍大的文件，保证有进度事件（完成时必发）。
    let content = test_bytes(3 * 1024 * 1024);
    let file = write_model(&src, "big-model.gguf", &content);
    let events: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: Box<Sink> = Box::new(move |v| sink_events.lock().unwrap().push(v.clone()));
    let args = ImportArgs {
        files: &[file],
        models: models.to_str().unwrap(),
        temp: None,
    };
    run(&args, &*sink).unwrap();
    let events = events.lock().unwrap();
    assert!(!events.is_empty(), "应有进度事件");
    for e in events.iter() {
        // 回调收到的是进度事件体：{name, stage, progress}。
        assert_eq!(e["name"], "big-model.gguf");
        assert!(e["stage"].as_str().unwrap().starts_with("正在放入："));
        assert!(e["progress"].as_f64().is_some());
    }
    // 文件完好（临时文件 + 改名）。
    assert_eq!(
        fs::read(models.join("llm/big-model.gguf")).unwrap(),
        content
    );
    assert!(!models.join("llm/big-model.gguf.partial").exists());
}

// ---- 整目录替换的崩溃原子性（备份 + 回滚）----

fn assert_no_backups(models: &Path) {
    for e in fs::read_dir(models).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.starts_with(".too-backup-"),
            "不应残留备份目录: {name}"
        );
    }
}

#[test]
fn replace_dir_rolls_back_when_a_move_fails() {
    let dir = TestDir::new();
    let models = dir.join("models");
    let target = models.join("llm");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("old.gguf"), b"old").unwrap();

    let staging = dir.join("staging");
    fs::create_dir_all(staging.join("sub")).unwrap();
    fs::write(staging.join("new1.gguf"), b"new1").unwrap();
    fs::write(staging.join("sub/new2.bin"), b"new2").unwrap();

    // 第二个条目移动失败：模拟替换中途崩溃。
    let mut calls = 0usize;
    let mut mover = |from: &Path, to: &Path| -> std::io::Result<()> {
        calls += 1;
        if calls >= 2 {
            return Err(std::io::Error::other("模拟失败"));
        }
        if from.is_dir() {
            too_core::fsutil::move_tree(from, to)
        } else {
            too_core::fsutil::stream_move(from, to, &mut |_| {})
        }
    };
    let err = replace_dir_contents(&target, &staging, &mut mover).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Other);
    // 回滚：旧数据完整保留，半份新内容不残留，备份目录已清理。
    assert_eq!(fs::read(target.join("old.gguf")).unwrap(), b"old");
    assert!(!target.join("new1.gguf").exists());
    assert!(!target.join("sub").exists());
    assert_no_backups(&models);
}

#[test]
fn replace_dir_swaps_content_and_cleans_backup() {
    let dir = TestDir::new();
    let models = dir.join("models");
    let target = models.join("asr");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("old-model.onnx"), b"old").unwrap();

    let staging = dir.join("staging");
    fs::create_dir_all(staging.join("sub")).unwrap();
    fs::write(staging.join("model.onnx"), b"new").unwrap();
    fs::write(staging.join("sub/part.bin"), b"part").unwrap();

    let mut mover = |from: &Path, to: &Path| -> std::io::Result<()> {
        if from.is_dir() {
            too_core::fsutil::move_tree(from, to)
        } else {
            too_core::fsutil::stream_move(from, to, &mut |_| {})
        }
    };
    replace_dir_contents(&target, &staging, &mut mover).expect("替换应成功");
    assert!(!target.join("old-model.onnx").exists(), "旧内容应被替换");
    assert_eq!(fs::read(target.join("model.onnx")).unwrap(), b"new");
    assert_eq!(fs::read(target.join("sub/part.bin")).unwrap(), b"part");
    assert_no_backups(&models);
}

#[test]
fn replace_dir_works_without_previous_content() {
    let dir = TestDir::new();
    let models = dir.join("models");
    let target = models.join("wake");
    let staging = dir.join("staging");
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join("word.txt"), b"hi").unwrap();

    let mut mover = |from: &Path, to: &Path| -> std::io::Result<()> {
        too_core::fsutil::stream_move(from, to, &mut |_| {})
    };
    replace_dir_contents(&target, &staging, &mut mover).expect("首次导入应成功");
    assert_eq!(fs::read(target.join("word.txt")).unwrap(), b"hi");
    assert_no_backups(&models);
}

#[test]
fn archive_import_leaves_no_backup_or_partial() {
    let dir = TestDir::new();
    let src = dir.join("src");
    let models = dir.join("models");
    fs::create_dir_all(models.join("voice")).unwrap();
    fs::write(models.join("voice/old.bin"), b"old").unwrap();
    let file = write_model(
        &src,
        "melo-en.tar.gz",
        &make_tar_gz(&[("voice.bin", b"v", b'0')]),
    );
    import_files(&[file], &models);
    assert!(models.join("voice/voice.bin").exists());
    assert!(!models.join("voice/old.bin").exists());
    assert_no_backups(&models);
    for e in fs::read_dir(models.join("voice")).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".partial"), "不应残留半份文件: {name}");
    }
}
