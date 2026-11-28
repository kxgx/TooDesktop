//! P6 记忆域：与 `character-memory.ts` 的逐字提示词/解析/召回黄金用例（Node 生成
//! fixture）、TS 写出的记忆文件互读、命令接线。
//!
//! 默认测试不 spawn、不联网。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use too_desktop_egui::logic::desktop::{Application, Reply};
use too_desktop_egui::logic::memory::{self, Memory, MemoryStore};
use too_desktop_egui::logic::store::StoreOptions;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/test-tmp")
        .join(format!(
            "p6-memory-it-{tag}-{}-{}",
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

fn golden() -> Value {
    let raw = std::fs::read_to_string(fixtures().join("memory-golden.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

/// fixture 里的 `known` 是 `[{ref, memory}]`（TS 的 `extractionPrompt` 入参）。
fn known_pairs(value: &Value) -> Vec<(String, Memory)> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["ref"].as_str().unwrap().to_string(),
                serde_json::from_value(item["memory"].clone()).unwrap(),
            )
        })
        .collect()
}

fn ok(reply: Reply) -> Value {
    assert!(reply.ok, "命令失败：{reply:?}");
    reply.data.unwrap_or(Value::Null)
}

#[test]
fn prompts_and_parsers_are_verbatim_with_ts() {
    let golden = golden();
    let known = known_pairs(&golden["prompts"]["extraction"]["known"]);
    let items: Vec<Memory> = known.iter().map(|pair| pair.1.clone()).collect();
    let today = golden["today"].as_str().unwrap();
    assert_eq!(
        memory::extraction_prompt(today, &known),
        golden["prompts"]["extraction"]["output"].as_str().unwrap()
    );
    assert_eq!(
        memory::diary_prompt(today),
        golden["prompts"]["diary"]["output"].as_str().unwrap()
    );
    let tidy_known = known_pairs(&golden["prompts"]["tidy"]["known"]);
    assert_eq!(
        memory::tidy_prompt(today, &tidy_known, "上一次的印象"),
        golden["prompts"]["tidy"]["output"].as_str().unwrap()
    );
    assert_eq!(
        memory::memory_prompt(
            &items,
            golden["prompts"]["memory"]["budget"].as_u64().unwrap() as usize,
            "TA 觉得用户很温柔。"
        ),
        golden["prompts"]["memory"]["output"].as_str().unwrap()
    );
    assert_eq!(
        memory::due_prompt(&items, today),
        golden["prompts"]["due"]["output"].as_str().unwrap()
    );

    // parseOps / parseDiary / parseTidy：与 TS 输出逐字段一致。
    let ops = memory::parse_ops(golden["ops"]["raw"].as_str().unwrap());
    assert_eq!(serde_json::to_value(&ops).unwrap(), golden["ops"]["parsed"]);
    assert_eq!(
        memory::parse_diary(golden["diary"]["raw"].as_str().unwrap()).as_deref(),
        golden["diary"]["parsed"].as_str()
    );
    for parsed in golden["diary"]["skips"].as_array().unwrap() {
        assert!(parsed.is_null());
    }
    assert!(golden["diary"]["skips"]
        .as_array()
        .unwrap()
        .iter()
        .all(Value::is_null));
    let tidy = memory::parse_tidy(golden["tidy"]["raw"].as_str().unwrap());
    assert_eq!(
        serde_json::to_value(&tidy).unwrap(),
        golden["tidy"]["parsed"]
    );

    // 文本规则。
    for pair in golden["text"]["fromUser"].as_array().unwrap() {
        assert_eq!(
            memory::from_user(pair[0].as_str().unwrap()),
            pair[1].as_str().unwrap()
        );
    }
    for pair in golden["text"]["forUser"].as_array().unwrap() {
        assert_eq!(
            memory::for_user(pair[0].as_str().unwrap()),
            pair[1].as_str().unwrap()
        );
    }
    for pair in golden["text"]["kindOf"].as_array().unwrap() {
        let expected = match pair[1].as_str().unwrap() {
            "promise" => memory::FactKind::Promise,
            _ => memory::FactKind::Profile,
        };
        assert_eq!(memory::kind_of(pair[0].as_str().unwrap()), expected);
    }
    for pair in golden["text"]["isSensitive"].as_array().unwrap() {
        assert_eq!(
            memory::is_sensitive(pair[0].as_str().unwrap()),
            pair[1].as_bool().unwrap()
        );
    }
    for pair in golden["text"]["worthRecalling"].as_array().unwrap() {
        assert_eq!(
            memory::worth_recalling(pair[0].as_str().unwrap()),
            pair[1].as_bool().unwrap(),
            "{}",
            pair[0]
        );
    }
    for pair in golden["text"]["asksAboutPast"].as_array().unwrap() {
        assert_eq!(
            memory::asks_about_past(pair[0].as_str().unwrap()),
            pair[1].as_bool().unwrap()
        );
    }
    for pair in golden["text"]["explicitMemory"].as_array().unwrap() {
        assert_eq!(
            memory::explicit_memory(pair[0].as_str().unwrap()),
            pair[1].as_bool().unwrap()
        );
    }
}

#[test]
fn recall_and_retrieval_match_ts() {
    let golden = golden();
    let items: Vec<Memory> = known_pairs(&golden["prompts"]["extraction"]["known"])
        .into_iter()
        .map(|pair| pair.1)
        .collect();
    let ids = |list: Vec<Memory>| -> Vec<String> {
        list.iter().map(|memory| memory.id.clone()).collect()
    };
    // reviewSet。
    let review = memory::review_set(
        &items,
        golden["reviewSet"]["transcript"].as_str().unwrap(),
        40,
    );
    let expected_review: Vec<String> = golden["reviewSet"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids(review), expected_review);
    // relatedEvents（共词 + 语义）。
    let related = memory::related_events(
        &items,
        golden["relatedEvents"]["message"].as_str().unwrap(),
        &HashSet::new(),
        3,
        golden["relatedEvents"]["now"].as_i64().unwrap(),
        None,
    );
    let expected_ids: Vec<String> = golden["relatedEvents"]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids(related), expected_ids);
    let semantic = &golden["relatedEvents"]["semantic"];
    let similar: BTreeMap<String, f64> = semantic["similar"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, score)| (id.clone(), score.as_f64().unwrap()))
        .collect();
    let related = memory::related_events(
        &items,
        semantic["message"].as_str().unwrap(),
        &HashSet::new(),
        3,
        golden["relatedEvents"]["now"].as_i64().unwrap(),
        Some(&similar),
    );
    let expected_semantic: Vec<String> = semantic["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids(related), expected_semantic);
    // searchPast：用 fixture 里的原始对话行（时间戳是真实毫秒）。
    let lines: Vec<memory::ChatLine> = golden["searchPast"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| memory::ChatLine {
            role: if line["role"].as_str().unwrap() == "user" {
                memory::ChatRole::User
            } else {
                memory::ChatRole::Assistant
            },
            text: line["text"].as_str().unwrap().to_string(),
            at: line["at"].as_i64().unwrap(),
        })
        .collect();
    let talks = memory::search_past(
        &lines,
        golden["searchPast"]["message"].as_str().unwrap(),
        golden["searchPast"]["recent"].as_u64().unwrap() as usize,
        golden["searchPast"]["limit"].as_u64().unwrap() as usize,
    );
    assert_eq!(
        serde_json::to_value(&talks).unwrap(),
        golden["searchPast"]["talks"]
    );
    // dueSoon（fixture 只记 id）。
    let due = memory::due_soon(&items, golden["due"]["today"].as_str().unwrap());
    let due_ids =
        |list: &[Memory]| -> Vec<String> { list.iter().map(|memory| memory.id.clone()).collect() };
    assert_eq!(
        serde_json::to_value(json!({
            "today": due_ids(&due.today),
            "tomorrow": due_ids(&due.tomorrow),
            "yesterday": due_ids(&due.yesterday),
        }))
        .unwrap(),
        golden["due"]["soon"]
    );
    // recallMark。
    let events: Vec<Memory> = golden["recallMark"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| serde_json::from_value(value.clone()).unwrap())
        .collect();
    let past: Vec<memory::PastTalk> =
        serde_json::from_value(golden["recallMark"]["past"].clone()).unwrap();
    assert_eq!(
        memory::recall_mark(&events, &past),
        golden["recallMark"]["output"].as_str().unwrap()
    );
}

#[test]
fn ts_written_memory_file_reads_and_round_trips() {
    let source = fixtures().join("memory/ts-memory-file.json");
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(&source).unwrap()).unwrap();
    let root = temp_dir("ts-file");
    let memory_root = root.join("memory");
    std::fs::create_dir_all(&memory_root).unwrap();
    std::fs::copy(&source, memory_root.join("tuling.json")).unwrap();
    let store = MemoryStore::with_today(&memory_root, Box::new(|| "2026-11-28".to_string()));
    let data = store.read("tuling").unwrap();
    assert_eq!(data.items.len(), 3);
    assert_eq!(data.pending, 0);
    assert!(data.enabled);
    assert_eq!(
        data.diary_up_to,
        expected["diaryUpTo"].as_f64().unwrap(),
        "日记标记与 TS 一致"
    );
    assert!(data
        .items
        .iter()
        .any(|memory| memory.kind == memory::MemoryKind::Promise));
    // 再写一遍：字段与顺序与 TS 的 JSON.stringify(data, null, 2) 相同。
    store.write("tuling", &data).unwrap();
    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(memory_root.join("tuling.json")).unwrap())
            .unwrap();
    assert_eq!(written, expected);
    let written_bytes = std::fs::read(memory_root.join("tuling.json")).unwrap();
    assert_eq!(
        written_bytes,
        std::fs::read(&source).unwrap(),
        "TS 写出的文件应能逐字节回写"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn memory_commands_round_trip_and_leave_files() {
    let data = temp_dir("commands");
    let mut app = Application::open_with(&data, StoreOptions::primary()).unwrap();
    // 用户自己写一句：存储形态叫「用户」，页面看到「你」。
    let added = ok(app.handle_json(&json!({"type": "memory.add", "text": "我喜欢猫"})));
    assert_eq!(added["text"], "你喜欢猫");
    assert_eq!(added["kind"], "profile");
    let id = added["id"].as_str().unwrap().to_string();
    let list = ok(app.handle_json(&json!({"type": "memory.list"})));
    assert_eq!(list["memories"].as_array().unwrap().len(), 1);
    assert_eq!(list["memories"][0]["text"], "你喜欢猫");
    assert_eq!(list["relationship"], "");
    // 编辑 / 一定记住 / 删除 → 放回。
    assert_eq!(
        ok(app.handle_json(&json!({"type": "memory.edit", "id": id, "text": "我喜欢橘猫"})))
            ["changed"],
        true
    );
    assert_eq!(
        ok(app.handle_json(&json!({"type": "memory.pin", "id": id, "pinned": true})))["changed"],
        true
    );
    let removed = ok(app.handle_json(&json!({"type": "memory.remove", "id": id})));
    assert_eq!(removed["memory"]["text"], "用户喜欢橘猫");
    ok(app.handle_json(&json!({"type": "memory.restore", "memory": removed["memory"]})));
    assert_eq!(
        ok(app.handle_json(&json!({"type": "memory.list"})))["memories"][0]["text"],
        "你喜欢橘猫"
    );
    // 开关（introduced 只接受 true）。
    let switches =
        ok(app
            .handle_json(&json!({"type": "memory.options", "enabled": false, "receipts": false})));
    assert_eq!(switches["enabled"], false);
    assert_eq!(switches["receipts"], false);
    assert!(
        !app.handle_json(&json!({"type": "memory.options", "introduced": false}))
            .ok
    );
    // 侧车回顾前把记忆与回执打开（关着时 apply 不写）。
    let switches =
        ok(app.handle_json(&json!({"type": "memory.options", "enabled": true, "receipts": true})));
    assert_eq!(switches["enabled"], true);
    assert_eq!(switches["receipts"], true);
    // TA 眼中的你：存「用户」，显示「你」。
    let relationship =
        ok(app.handle_json(&json!({"type": "memory.relationship", "text": "我是小满"})));
    assert_eq!(relationship["relationship"], "你是小满");
    let stored = std::fs::read_to_string(data.join("tuling/memory/tuling.json")).unwrap();
    assert!(stored.contains("用户是小满"));
    assert!(!stored.contains("你是小满"));
    // 侧车回顾结果：apply → note → overview 的「TA 记住了…」→ undo。
    let now = 1_795_860_000_000i64;
    let applied = ok(app.handle_json(&json!({
        "type": "memory.apply",
        "ops": [
            {"op": "add", "kind": "event", "text": "用户和TA去看了猫展", "importance": 2},
            {"op": "add", "kind": "promise", "text": "用户和TA约好周末看电影", "due": "2026-11-29"}
        ],
        "at": now
    })));
    let note_id = applied["note"]["id"].as_str().unwrap().to_string();
    assert_eq!(applied["note"]["added"].as_array().unwrap().len(), 2);
    let overview = ok(app.handle_json(&json!({"type": "memory.overview", "since": now})));
    assert_eq!(overview["count"], 3);
    assert_eq!(overview["intro"], true);
    let notes = overview["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2, "手动新增一条 + 侧车回顾一条都会留回执");
    let note = notes.last().unwrap();
    assert_eq!(note["lines"].as_array().unwrap().len(), 2);
    assert_eq!(note["more"], 0);
    // 回执关闭后不显示；再打开后撤销。
    ok(app.handle_json(&json!({"type": "memory.options", "receipts": false})));
    assert_eq!(
        ok(app.handle_json(&json!({"type": "memory.overview"})))["notes"],
        json!([])
    );
    ok(app.handle_json(&json!({"type": "memory.options", "receipts": true})));
    assert_eq!(
        ok(app.handle_json(&json!({"type": "memory.undo", "note": note_id})))["changed"],
        true
    );
    // 日记与计数。
    let diary = ok(app.handle_json(&json!({
        "type": "memory.diary",
        "text": "用户和TA聊了猫",
        "until": now + 3_600_000
    })));
    assert_eq!(
        diary["diaryUpTo"].as_f64().unwrap(),
        (now + 3_600_000) as f64
    );
    let mut due = false;
    for _ in 0..5 {
        due = ok(app.handle_json(&json!({"type": "memory.counted"})))["due"]
            .as_bool()
            .unwrap();
    }
    assert!(due, "第五次 counted 应该到回顾点");
    // 检索与向量缓存。
    let found = ok(app.handle_json(&json!({
        "type": "memory.search",
        "query": "猫",
        "kinds": ["event", "diary"],
        "limit": 5
    })));
    assert!(!found.as_array().unwrap().is_empty());
    assert!(found
        .as_array()
        .unwrap()
        .iter()
        .all(|memory| memory["kind"] == "event" || memory["kind"] == "diary"));
    let vectors = json!({"memory-1": {"t": "hash", "v": [0.1, 0.2]}});
    ok(app.handle_json(&json!({
        "type": "memory.vectors.save",
        "model": "bge-small",
        "items": vectors
    })));
    let read = ok(app.handle_json(&json!({"type": "memory.vectors", "model": "bge-small"})));
    assert_eq!(read["items"], vectors);
    assert!(read["items"]["memory-1"]["v"].is_array());
    // 清空 / forget 文件。
    let memory_file = data.join("tuling/memory/tuling.json");
    assert!(memory_file.exists());
    ok(app.handle_json(&json!({"type": "memory.clear"})));
    assert_eq!(
        ok(app.handle_json(&json!({"type": "memory.list"})))["memories"],
        json!([])
    );
    ok(app.handle_json(&json!({"type": "memory.forget"})));
    assert!(!memory_file.exists());
    let _ = std::fs::remove_dir_all(data);
}
