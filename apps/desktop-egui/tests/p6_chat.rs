//! P6 聊天域：TS fixture 互读（Pi 正文/指针）、分页/顺序/最近会话、命令接线。
//!
//! 默认测试不 spawn、不联网：fixture 由 `tools/p6-fixtures.mjs` 用
//! `packages/core/character-prompt.ts` 生成，测试只读。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use too_desktop_egui::logic::chat;
use too_desktop_egui::logic::desktop::{Application, Reply};
use too_desktop_egui::logic::store::StoreOptions;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p6-chat-it-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("p6")
}

fn expected() -> Value {
    let raw = std::fs::read_to_string(fixtures().join("chat/expected.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn copy_dir(source: &Path, target: &Path) {
    std::fs::create_dir_all(target).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let destination = target.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &destination);
        } else {
            std::fs::copy(entry.path(), destination).unwrap();
        }
    }
}

fn fixture_root() -> PathBuf {
    fixtures().join("chat/root")
}

fn ok(reply: Reply) -> Value {
    assert!(reply.ok, "命令失败：{reply:?}");
    reply.data.unwrap_or(Value::Null)
}

fn texts(messages: &[chat::ChatMessage]) -> Vec<&str> {
    messages
        .iter()
        .map(|message| message.text.as_str())
        .collect()
}

#[test]
fn pointer_transcript_and_helpers_match_ts() {
    let root = fixture_root();
    let expected = expected();
    let builtin_session = expected["builtinSession"].as_str().unwrap();
    let character_session = expected["characterSession"].as_str().unwrap();
    let character_id = expected["characterId"].as_str().unwrap();

    // 指针：图零零用 session.json，用户角色用 session-<id>.json。
    assert_eq!(
        chat::read_session_id(&root, None).unwrap().as_deref(),
        Some(builtin_session)
    );
    assert_eq!(
        chat::read_session_id(&root, Some(character_id))
            .unwrap()
            .as_deref(),
        Some(character_session)
    );

    // Pi 正文：时间顺序、隐藏标记与表情标记被剥掉、坏行跳过。
    let transcript = chat::read_transcript(&root, builtin_session).unwrap();
    let expected_messages = expected["builtin"]["messages"].as_array().unwrap();
    assert_eq!(transcript.len(), expected_messages.len());
    for (message, expected) in transcript.iter().zip(expected_messages) {
        assert_eq!(message.text, expected["text"].as_str().unwrap());
        assert_eq!(message.at, expected["at"].as_i64().unwrap());
        let role = expected["role"].as_str().unwrap();
        assert_eq!(
            message.role,
            if role == "user" {
                chat::ChatRole::User
            } else {
                chat::ChatRole::Assistant
            }
        );
    }

    // 文本规则与 TS 逐字一致。
    assert_eq!(
        chat::without_time_stamp(&format!(
            "{}你好",
            expected["helpers"]["timeStamp"].as_str().unwrap()
        )),
        expected["helpers"]["withoutTimeStamp"].as_str().unwrap()
    );
    assert_eq!(
        chat::without_expression_tags("【害羞】你好"),
        expected["helpers"]["withoutExpressionTags"]
            .as_str()
            .unwrap()
    );
    assert_eq!(
        chat::without_partial_tag("你好【开"),
        expected["helpers"]["withoutPartialTag"].as_str().unwrap()
    );
    assert_eq!(
        chat::sentence_expression("【生气】别这样").0,
        Some(
            match expected["helpers"]["sentenceExpression"]["mood"]
                .as_str()
                .unwrap()
            {
                "angry" => "angry",
                other => panic!("未知表情 {other}"),
            }
        )
    );
    assert_eq!(
        chat::sentence_expression("【生气】别这样").1,
        expected["helpers"]["sentenceExpression"]["text"]
            .as_str()
            .unwrap()
    );
}

#[test]
fn merged_history_pages_and_recency_follow_ts() {
    let root = fixture_root();
    let expected = expected();
    let builtin_session = expected["builtinSession"].as_str().unwrap();
    let merged = chat::history(&root, None, Some(builtin_session)).unwrap();
    let expected_merged = expected["builtin"]["merged"].as_array().unwrap();
    assert_eq!(merged.len(), expected_merged.len());
    for (message, expected) in merged.iter().zip(expected_merged) {
        assert_eq!(message.text, expected["text"].as_str().unwrap());
        assert_eq!(message.at, expected["at"].as_i64().unwrap());
        assert_eq!(
            message.role,
            if expected["role"].as_str().unwrap() == "user" {
                chat::ChatRole::User
            } else {
                chat::ChatRole::Assistant
            }
        );
    }
    // 分页：offset/limit/total/hasMore。
    let page = chat::page(&merged, 1, 2);
    assert_eq!(page.total, 5);
    assert_eq!(page.offset, 1);
    assert_eq!(page.limit, 2);
    assert!(page.has_more);
    assert_eq!(
        texts(&page.messages),
        expected["builtin"]["page"]["texts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap())
            .collect::<Vec<_>>()
    );
    assert!(!chat::page(&merged, 3, 2).has_more);
    assert_eq!(chat::recent(&merged, 1)[0].text, "这是本机回执");
    let state = chat::session_state(&root, None, Some(builtin_session.to_string()), 3).unwrap();
    assert_eq!(state.total, 5);
    assert_eq!(state.messages.len(), 3);
    assert_eq!(state.character_id, "tuling");

    // 最近会话：按最后一条消息倒序；标题与 TS assistant.rename 一致。
    let character_id = expected["characterId"].as_str().unwrap();
    let mut names = std::collections::BTreeMap::new();
    names.insert(character_id.to_string(), "小满".to_string());
    let sessions = chat::recent_sessions(&root, &names).unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].character_id, character_id);
    assert_eq!(sessions[0].title, "和小满聊天");
    assert_eq!(sessions[0].last_text, "角色自己的一条");
    assert_eq!(sessions[0].message_count, 2);
    assert_eq!(sessions[1].character_id, "tuling");
    assert_eq!(sessions[1].title, "和图零零聊天");
    assert_eq!(sessions[1].message_count, 5);
}

#[test]
fn commands_persist_pointer_appended_messages_and_clear() {
    let data = temp_dir("commands");
    // fixture 的 tuling 目录就是聊天根（指针/正文/显示层消息）。
    let tuling = data.join("tuling");
    copy_dir(&fixture_root(), &tuling);
    let mut app = Application::open_with(&data, StoreOptions::primary()).unwrap();
    let expected = expected();
    let builtin_session = expected["builtinSession"].as_str().unwrap();

    // 读会话：指针里的 Pi 正文 + 本机显示层消息。
    let state = ok(app.handle_json(&json!({"type": "chat.session.get"})));
    assert_eq!(state["sessionId"], builtin_session);
    assert_eq!(state["total"], 5);
    assert_eq!(state["messages"].as_array().unwrap().len(), 5);

    // 分页读取。
    let page = ok(app.handle_json(&json!({
        "type": "chat.session.messages",
        "offset": 1,
        "limit": 2
    })));
    assert_eq!(page["total"], 5);
    assert_eq!(page["messages"][0]["text"], "你好！");
    assert_eq!(page["messages"][1]["text"], "再说说");
    assert_eq!(page["hasMore"], true);

    // 追加：落到 <data>/tuling/chat/tuling.jsonl，并参与合并读取。
    let appended = ok(app.handle_json(&json!({
        "type": "chat.session.append",
        "message": {"role": "assistant", "text": "  追加的一条  ", "at": 1795860005000i64}
    })));
    assert_eq!(appended["text"], "追加的一条");
    assert_eq!(appended["at"], 1_795_860_005_000i64);
    let state = ok(app.handle_json(&json!({"type": "chat.session.get"})));
    assert_eq!(state["total"], 6);
    assert_eq!(
        state["messages"].as_array().unwrap().last().unwrap()["text"],
        "追加的一条"
    );
    assert!(tuling.join("chat").join("tuling.jsonl").exists());

    // 最近会话里图零零的最后一条是本机追加的消息（用户角色的会话更晚，排前面）。
    let list = ok(app.handle_json(&json!({"type": "chat.session.list"})));
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let tuling_session = list
        .iter()
        .find(|session| session["characterId"] == "tuling")
        .unwrap();
    assert_eq!(tuling_session["lastText"], "追加的一条");
    assert_eq!(
        list[0]["characterId"],
        "char-323e4567-e89b-42d3-a456-426614174000"
    );

    // 回写指针（侧车建好 Pi 会话后）与清空。
    let session = "323e4567-e89b-42d3-a456-426614174000";
    ok(app.handle_json(&json!({
        "type": "chat.session.attach",
        "sessionId": session
    })));
    assert_eq!(
        chat::read_session_id(&tuling, None).unwrap().as_deref(),
        Some(session)
    );
    ok(app.handle_json(&json!({"type": "chat.session.clear"})));
    assert_eq!(
        std::fs::read_to_string(tuling.join("session.json")).unwrap(),
        "{}"
    );
    // 清空后只剩本机显示层消息（fixture 一条 + 刚追加的一条）。
    let state = ok(app.handle_json(&json!({"type": "chat.session.get"})));
    assert_eq!(state["total"], 2);
    assert_eq!(state["messages"][0]["text"], "这是本机回执");
    assert_eq!(state["messages"][1]["text"], "追加的一条");
    assert!(state.get("sessionId").is_none());

    // forget：只允许用户角色，删除指针与日志。
    assert!(!app.handle_json(&json!({"type": "chat.session.forget"})).ok);
    let character = "char-323e4567-e89b-42d3-a456-426614174000";
    ok(app.handle_json(&json!({
        "type": "chat.session.attach",
        "characterId": character,
        "sessionId": session
    })));
    ok(app.handle_json(&json!({
        "type": "chat.session.append",
        "characterId": character,
        "message": {"role": "user", "text": "她的消息"}
    })));
    ok(app.handle_json(&json!({"type": "chat.session.forget", "characterId": character})));
    assert!(!tuling.join(format!("session-{character}.json")).exists());
    assert!(!tuling
        .join("chat")
        .join(format!("{character}.jsonl"))
        .exists());

    // 非法输入按契约拒绝。
    assert!(
        !app.handle_json(&json!({"type": "chat.session.attach", "sessionId": "nope"}))
            .ok
    );
    assert!(
        !app.handle_json(
            &json!({"type": "chat.session.append", "message": {"role": "user", "text": ""}})
        )
        .ok
    );
    assert!(
        !app.handle_json(
            &json!({"type": "chat.session.append", "message": {"role": "system", "text": "x"}})
        )
        .ok
    );
    assert!(
        !app.handle_json(&json!({"type": "chat.session.messages", "extra": 1}))
            .ok
    );
    let _ = std::fs::remove_dir_all(data);
}
