//! P5b 命令接线集成测试：`generation.project.save/delete/list`、`generation.generate/cancel`。
//!
//! 默认测试**不 spawn 子进程、不联网**：`generation.generate` 在临时数据根下
//! 没有 H3 生成包，期望在「保存工程 → 编译输入 → 探测运行环境」后返回
//! `h3_runtime_missing`，证明命令分派与 Store 落盘/工程校验/编译链路已接通。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use too_desktop_egui::logic::desktop::Application;
use too_desktop_egui::logic::generation::{create_generation_project, GenerationNodeKind};
use too_desktop_egui::logic::store::StoreOptions;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p5b-commands-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn app(dir: &Path) -> Application {
    Application::open_with(dir, StoreOptions::primary()).unwrap()
}

fn ok(reply: too_desktop_egui::logic::desktop::Reply) -> Value {
    assert!(reply.ok, "reply failed: {reply:?}");
    reply.data.unwrap_or(Value::Null)
}

fn project_with_prompt() -> too_desktop_egui::logic::generation::GenerationProject {
    let mut project = create_generation_project("测试工程");
    for node in &mut project.nodes {
        if let too_desktop_egui::logic::generation::GenerationNode::Prompt { text, .. } = node {
            *text = "一只猫".into();
        }
    }
    project
}

fn generator_id(project: &too_desktop_egui::logic::generation::GenerationProject) -> String {
    project
        .nodes
        .iter()
        .find(|node| node.kind() == GenerationNodeKind::H3Generate)
        .unwrap()
        .id()
        .to_string()
}

#[test]
fn project_save_list_delete_round_trip() {
    let dir = temp_dir("projects");
    let mut app = app(&dir);
    assert_eq!(
        ok(app.handle_json(&json!({"type":"generation.project.list"}))),
        json!([])
    );

    let project = project_with_prompt();
    let reply = app.handle_json(&json!({
        "type": "generation.project.save",
        "project": project
    }));
    let record = ok(reply);
    assert_eq!(record["project"]["id"], project.id);
    assert_eq!(record["project"]["name"], "测试工程");
    assert!(record["updatedAt"].as_str().is_some());

    let listed = ok(app.handle_json(&json!({"type":"generation.project.list"})));
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["project"]["id"], project.id);

    // 缺字段（文字节点没有 text）→ invalid_request，不落盘。
    let mut broken = serde_json::to_value(&project).unwrap();
    broken["nodes"][0].as_object_mut().unwrap().remove("text");
    let reply = app.handle_json(&json!({"type":"generation.project.save","project": broken}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_request"));

    let reply = app.handle_json(&json!({"type":"generation.project.delete","id": project.id}));
    ok(reply);
    assert_eq!(
        ok(app.handle_json(&json!({"type":"generation.project.list"}))),
        json!([])
    );
    let reply = app.handle_json(&json!({"type":"generation.project.delete","id":"not-a-uuid"}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_request"));
}

#[test]
fn generate_and_cancel_commands_are_wired() {
    let dir = temp_dir("generate");
    let mut app = app(&dir);
    let project = project_with_prompt();
    let generator = generator_id(&project);
    ok(app.handle_json(&json!({
        "type": "generation.project.save",
        "project": project
    })));

    // 没有安装 H3 生成包：工程已保存；先过许可门，再报模型/运行环境。
    let reply = app.handle_json(&json!({
        "type": "generation.generate",
        "project": project,
        "nodeId": generator
    }));
    assert!(!reply.ok, "{reply:?}");
    assert_eq!(reply.code.as_deref(), Some("h3_license_required"));
    assert!(
        reply.error.as_deref().unwrap_or("").contains("许可"),
        "{reply:?}"
    );

    // 接受许可后 → 模型未安装（安装动作后置，但门禁是真实的）。
    let installation = too_desktop_egui::logic::generation::H3Installation::from_embedded(
        too_desktop_egui::logic::generation::GenerationPaths::new(&dir),
    );
    installation.accept_license().unwrap();
    let reply = app.handle_json(&json!({
        "type": "generation.generate",
        "project": project,
        "nodeId": generator
    }));
    assert!(!reply.ok, "{reply:?}");
    assert_eq!(reply.code.as_deref(), Some("h3_model_missing"));

    // TS 的名字 generation.start 也接受（同一分派）。
    let reply = app.handle_json(&json!({
        "type": "generation.start",
        "project": project,
        "nodeId": generator
    }));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("h3_model_missing"));

    // 取消不存在的任务。
    let reply = app.handle_json(&json!({
        "type": "generation.cancel",
        "jobId": "11111111-1111-4111-8111-111111111111"
    }));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("generation_job_missing"));

    // 非法命令/未知字段走 invalid_request。
    let reply = app.handle_json(&json!({"type":"generation.project.list","extra":1}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_request"));
    let reply = app.handle_json(&json!({"type":"generation.generate"}));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_request"));
}

#[test]
fn generate_rejects_missing_prompt_before_runtime_probe() {
    let dir = temp_dir("empty-prompt");
    let mut app = app(&dir);
    let project = create_generation_project("空白工程");
    let generator = generator_id(&project);
    let reply = app.handle_json(&json!({
        "type": "generation.generate",
        "project": project,
        "nodeId": generator
    }));
    assert!(!reply.ok);
    assert_eq!(reply.code.as_deref(), Some("invalid_request"));
    assert!(
        reply.error.as_deref().unwrap_or("").contains("生成描述"),
        "{reply:?}"
    );
}
