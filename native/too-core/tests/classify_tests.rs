//! 分类规则全覆盖测试（与 packages/ai/model-import.ts 的 classifyModel 语义一致）。

mod common;

use too_core::import::{classify_model, Classification, ModelKind, REASON_ALL};

fn kind_of(path: &str, is_dir: bool) -> Option<ModelKind> {
    match classify_model(path, is_dir) {
        Classification::Import { kind, .. } => Some(kind),
        Classification::Skip { .. } => None,
    }
}

fn skip_of(path: &str, is_dir: bool) -> &'static str {
    match classify_model(path, is_dir) {
        Classification::Skip { reason } => reason,
        Classification::Import { .. } => panic!("应为跳过: {path}"),
    }
}

#[test]
fn gguf_goes_to_llm() {
    assert_eq!(
        kind_of("qwen2.5-7b-instruct-q4_k_m.gguf", false),
        Some(ModelKind::Llm)
    );
    assert_eq!(kind_of("C:\\下载\\model.gguf", false), Some(ModelKind::Llm));
    assert_eq!(
        kind_of("/home/user/MODEL.GGUF", false),
        Some(ModelKind::Llm)
    );
}

#[test]
fn qwen3_tts_gguf_goes_to_tts() {
    assert_eq!(kind_of("qwen3-tts-0.6b.gguf", false), Some(ModelKind::Tts));
    assert_eq!(kind_of("Qwen3-TTS-Voice.gguf", false), Some(ModelKind::Tts));
}

#[test]
fn mmproj_gguf_goes_to_image_like_ts() {
    // 与 TS 一致：*.gguf|*.safetensors 且含 mmproj（非 tts）→ image（见 README「实现说明」）。
    assert_eq!(
        kind_of("llava-mmproj-f16.gguf", false),
        Some(ModelKind::Image)
    );
    assert_eq!(
        kind_of("qwen2-vl-mmproj.safetensors", false),
        Some(ModelKind::Image)
    );
    // mmproj + tts（非 qwen3-tts）→ 跳过
    assert_eq!(
        skip_of("clip-mmproj-tts.gguf", false),
        "这是图片理解用的附加文件，聊天不需要"
    );
}

#[test]
fn qwen_image_and_qwen3_vl_go_to_image() {
    assert_eq!(
        kind_of("qwen-image-vae.safetensors", false),
        Some(ModelKind::Image)
    );
    assert_eq!(
        kind_of("qwen_image_text_encoder.gguf", false),
        Some(ModelKind::Image)
    );
    assert_eq!(kind_of("qwen-image-q8.gguf", false), Some(ModelKind::Image));
    assert_eq!(kind_of("qwen3-vl-4b.gguf", false), Some(ModelKind::Image));
    assert_eq!(
        kind_of("qwen3-vl-text-encoder.safetensors", false),
        Some(ModelKind::Image)
    );
    assert_eq!(
        kind_of("qwen3vl-mmproj.safetensors", false),
        Some(ModelKind::Image)
    );
}

#[test]
fn silero_vad_onnx_goes_to_vad() {
    assert_eq!(kind_of("silero_vad.onnx", false), Some(ModelKind::Vad));
    assert_eq!(kind_of("SILERO_VAD.ONNX", false), Some(ModelKind::Vad));
}

#[test]
fn unknown_plain_file_is_skipped() {
    assert_eq!(
        skip_of("model.bin", false),
        "认不出这个文件。请放“设置 → 模型”里列出的文件"
    );
    assert_eq!(
        skip_of("kws.txt", false),
        "认不出这个文件。请放“设置 → 模型”里列出的文件"
    );
    assert_eq!(
        skip_of("melo.zip.exe", false),
        "认不出这个文件。请放“设置 → 模型”里列出的文件"
    );
}

#[test]
fn fun_asr_archives_go_to_asr_or_skip_int8() {
    assert_eq!(kind_of("fun-asr-en.tar.bz2", false), Some(ModelKind::Asr));
    assert_eq!(kind_of("funasr-zip.zip", false), Some(ModelKind::Asr));
    assert_eq!(kind_of("Fun-ASR-Model.tgz", false), Some(ModelKind::Asr));
    assert_eq!(
        skip_of("fun-asr-en-int8.tar.gz", false),
        "这是 int8 版本，很多电脑上识别不出文字，请下载不带 int8 的版本"
    );
    assert_eq!(
        skip_of("funasr-int8.zip", false),
        "这是 int8 版本，很多电脑上识别不出文字，请下载不带 int8 的版本"
    );
}

#[test]
fn kws_archives_go_to_wake() {
    assert_eq!(kind_of("kws-hotword.tar.gz", false), Some(ModelKind::Wake));
    assert_eq!(kind_of("my-kws-pack.zip", false), Some(ModelKind::Wake));
}

#[test]
fn melo_and_vits_go_to_voice() {
    assert_eq!(kind_of("melo-en.zip", false), Some(ModelKind::Voice));
    assert_eq!(kind_of("vits-voice.tar.bz2", false), Some(ModelKind::Voice));
    assert_eq!(kind_of("MeloTTS.tgz", false), Some(ModelKind::Voice));
}

#[test]
fn silero_archives_go_to_vad() {
    assert_eq!(kind_of("silero-vad.tar.gz", false), Some(ModelKind::Vad));
    assert_eq!(kind_of("SileroPack.zip", false), Some(ModelKind::Vad));
}

#[test]
fn unknown_archive_is_skipped() {
    assert_eq!(
        skip_of("random-stuff.zip", false),
        "认不出这个压缩包。请放“设置 → 模型”里列出的文件"
    );
    assert_eq!(
        skip_of("mystery.tar.gz", false),
        "认不出这个压缩包。请放“设置 → 模型”里列出的文件"
    );
}

#[test]
fn directories_are_classified_by_name() {
    assert_eq!(
        kind_of("D:\\models\\fun-asr-en", true),
        Some(ModelKind::Asr)
    );
    assert_eq!(kind_of("kws-dir", true), Some(ModelKind::Wake));
    assert_eq!(kind_of("vits-voices", true), Some(ModelKind::Voice));
    assert_eq!(kind_of("silero-vad", true), Some(ModelKind::Vad));
    assert_eq!(
        skip_of("随便一个目录", true),
        "认不出这个压缩包。请放“设置 → 模型”里列出的文件"
    );
}

#[test]
fn extract_flag_matches_archive_type() {
    match classify_model("fun-asr-en.tar.bz2", false) {
        Classification::Import { extract, .. } => assert!(extract),
        _ => panic!(),
    }
    match classify_model("fun-asr-en", true) {
        Classification::Import { extract, .. } => assert!(!extract),
        _ => panic!(),
    }
    match classify_model("a.gguf", false) {
        Classification::Import { extract, .. } => assert!(!extract),
        _ => panic!(),
    }
}

#[test]
fn all_reasons_are_simple_chinese_without_paths() {
    for text in REASON_ALL {
        assert!(
            text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "{text} 应为中文"
        );
        assert!(!text.contains('\\'), "{text} 不得含路径分隔符");
        assert!(!text.contains(':'), "{text} 不得含冒号");
    }
}

#[test]
fn base_name_handles_both_separators() {
    use too_core::import::base_name;
    assert_eq!(base_name("C:\\a\\b.gguf"), "b.gguf");
    assert_eq!(base_name("/x/y/z.zip"), "z.zip");
    assert_eq!(base_name("plain.bin"), "plain.bin");
}
