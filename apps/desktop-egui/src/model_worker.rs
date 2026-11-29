//! 模型请求的**单 worker 串行执行层**（把同步模型桥移出 UI 线程）。
//!
//! 复审遗留（`docs/model-bridge-report.md` §8.1）：`AgentService::pump` 原来在 UI 线程
//! 同步调用 [`ModelBridge::chat`]（WinHTTP + SSE/NDJSON），一次请求可能持续数十秒到
//! 30 分钟：期间 egui 不重绘，取消只能等请求返回，`model-cancel` 也只能回一条错误。
//!
//! 本模块按 `media_worker` 的同一模式，把模型请求搬到一个命名 worker 线程：
//!
//! - UI 线程只 [`ModelWorker::enqueue`]（一次 mpsc send，不碰网络），每帧
//!   [`ModelWorker::try_recv`] 非阻塞收取 [`ModelEvent`]（delta/完成/取消），再由
//!   `AgentService` 逐条回复宿主——增量不再攒到结束；
//! - 请求**串行**执行（宿主同时只会有一个 `model` RPC 在等，串行最稳，也不会并发
//!   解密/联网）；`cancel(call_id)` 先在共享取消集合里登记，再投递取消命令：
//!   正在执行的请求由 [`ModelBridge::chat_abortable`] 的 `abort` 回调在阻塞读的
//!   轮询间隔（250 ms）内看到并中止 HTTP 流；还在排队的请求直接丢弃；
//! - **取消/完成竞态**：每个 `call_id` 只产生一个终态事件。worker 维护 `finished`
//!   集合，取消只对未完成的请求生效；UI 侧再用 `model_calls` 待回复表去重，因此
//!   宿主不会收到重复回复；
//! - **退出**：[`ModelWorker::shutdown_bounded`] 先关闭取消集合（正在执行的请求
//!   立即停止），再投递 `Shutdown` 并最多等待 `timeout`；`on_exit` 用 2 s，超时
//!   只记录后继续退出（与媒体 worker 相同策略）；
//! - **默认不 spawn**：`ModelWorker::new` 只保存桥，首次 `enqueue` 才起线程；
//!   测试注入假桥，不联网、不 spawn Node。
//!
//! 线程边界：
//! ```text
//! UI 线程                               worker 线程
//! ───────                               ───────────
//! enqueue(chat) ────mpsc──────────────> 串行执行 ModelBridge::chat_abortable
//! cancel(id) ──共享取消集合 + mpsc────> abort 回调轮询 → 中止 HTTP 读
//! try_recv() <──────mpsc─────────────── delta / done / cancelled
//! ```

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::logic::agent_service::ModelBridge;

/// 退出时有界等待 worker 的时间（`on_exit` 与媒体 worker 一致）。
pub const MODEL_WORKER_SHUTDOWN: Duration = Duration::from_secs(2);

/// 一次模型请求。`call_id` 是宿主 `model` RPC 的 id（回复/增量都用它）。
#[derive(Debug, Clone)]
pub struct ModelJob {
    /// 宿主请求 id。
    pub call_id: String,
    /// `AIChatRequest` 原始 JSON（由模型桥自行解析/校验）。
    pub request: Value,
}

/// UI → worker 的命令。
#[derive(Debug, Clone)]
enum ModelCommand {
    /// 执行一次模型请求。
    Chat(ModelJob),
    /// 取消指定请求（共享取消集合已先登记，这里是唤醒 worker 清理排队项）。
    Cancel(String),
    /// 退出收尾。
    Shutdown,
}

/// worker → UI 的事件。
#[derive(Debug)]
pub enum ModelEvent {
    /// 一段流式增量（立即转给宿主）。
    Delta {
        /// 宿主请求 id。
        call_id: String,
        /// 增量正文。
        text: String,
    },
    /// 请求完成（`Ok` 为 `AIChatResult`，`Err` 为固定文案）。
    Done {
        /// 宿主请求 id。
        call_id: String,
        /// 模型桥结果。
        result: Result<Value, String>,
    },
    /// 请求被取消（宿主侧回复 `模型请求已取消`）。
    Cancelled {
        /// 宿主请求 id。
        call_id: String,
    },
    /// worker 已处理 `Shutdown`。
    Shutdown,
}

#[derive(Debug, Default)]
struct CancelState {
    ids: HashSet<String>,
    /// 退出后所有请求都视为取消（挡住正在执行的同步读）。
    closed: bool,
}

/// 取消集合：UI 线程登记，worker / 模型桥的 `abort` 回调只读。
#[derive(Clone, Debug, Default)]
struct CancelSet {
    inner: Arc<Mutex<CancelState>>,
}

impl CancelSet {
    fn request(&self, call_id: &str) {
        let mut state = self.lock();
        state.ids.insert(call_id.to_string());
    }

    /// 是否已请求取消（含 worker 退出）。
    fn is_requested(&self, call_id: &str) -> bool {
        let state = self.lock();
        state.closed || state.ids.contains(call_id)
    }

    /// 取出并清除某个请求的取消标记（`true` = 取消发生在完成之前）。
    fn take(&self, call_id: &str) -> bool {
        let mut state = self.lock();
        state.closed || state.ids.remove(call_id)
    }

    fn is_closed(&self) -> bool {
        self.lock().closed
    }

    fn close(&self) {
        self.lock().closed = true;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CancelState> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// 单 worker 句柄：UI 线程只持有它。
pub struct ModelWorker {
    model: Option<Arc<dyn ModelBridge>>,
    sender: Option<Sender<ModelCommand>>,
    events: Option<Receiver<ModelEvent>>,
    handle: Option<JoinHandle<()>>,
    cancel: CancelSet,
    shutdown_sent: bool,
}

impl ModelWorker {
    /// 生产/测试构造：只保存模型桥，**不 spawn**。
    pub fn new(model: Arc<dyn ModelBridge>) -> Self {
        Self {
            model: Some(model),
            sender: None,
            events: None,
            handle: None,
            cancel: CancelSet::default(),
            shutdown_sent: false,
        }
    }

    /// 是否已经启动 worker 线程（诊断/测试）。
    pub fn started(&self) -> bool {
        self.sender.is_some()
    }

    /// 投递一次模型请求。首次调用启动 worker 线程；本调用只做一次 mpsc send。
    pub fn enqueue(&mut self, call_id: impl Into<String>, request: Value) -> Result<(), String> {
        if self.shutdown_sent {
            return Err("模型 worker 已关闭".to_string());
        }
        self.ensure_started()?;
        let job = ModelJob {
            call_id: call_id.into(),
            request,
        };
        let sent = self
            .sender
            .as_ref()
            .ok_or_else(|| "模型 worker 未启动".to_string())?
            .send(ModelCommand::Chat(job));
        match sent {
            Ok(()) => Ok(()),
            Err(_) => {
                self.sender = None;
                self.events = None;
                Err("模型 worker 已退出".to_string())
            }
        }
    }

    /// 登记取消并投递取消命令。
    ///
    /// 返回 `false` 表示命令没有送达（worker 未启动/已退出），调用方应直接回复宿主。
    pub fn cancel(&mut self, call_id: &str) -> bool {
        if self.shutdown_sent {
            return false;
        }
        self.cancel.request(call_id);
        match self.sender.as_ref() {
            Some(sender) => sender
                .send(ModelCommand::Cancel(call_id.to_string()))
                .is_ok(),
            None => false,
        }
    }

    /// 非阻塞读取一条事件（UI 每帧调用）。
    pub fn try_recv(&mut self) -> Option<ModelEvent> {
        match self.events.as_ref().map(Receiver::try_recv) {
            Some(Ok(event)) => Some(event),
            Some(Err(TryRecvError::Empty)) | None => None,
            Some(Err(TryRecvError::Disconnected)) => {
                self.events = None;
                None
            }
        }
    }

    /// 退出收尾：先关取消集合，再投递 `Shutdown`，最多等 `timeout`。
    ///
    /// 返回 `false` 表示同步模型调用仍未返回（例如 UDP/驱动层卡住），
    /// `on_exit` 会记录后继续退出，不阻塞 UI 超过有界时间。
    pub fn shutdown_bounded(&mut self, timeout: Duration) -> bool {
        if !self.shutdown_sent {
            self.shutdown_sent = true;
            self.cancel.close();
            if let Some(sender) = self.sender.as_ref() {
                let _ = sender.send(ModelCommand::Shutdown);
            }
        }
        self.wait_finished(timeout)
    }

    fn ensure_started(&mut self) -> Result<(), String> {
        if self.sender.is_some() {
            return Ok(());
        }
        let Some(model) = self.model.take() else {
            return Err("模型 worker 已启动".to_string());
        };
        let (command_tx, command_rx) = mpsc::channel::<ModelCommand>();
        let (event_tx, event_rx) = mpsc::channel::<ModelEvent>();
        let cancel = self.cancel.clone();
        let handle = thread::Builder::new()
            .name("too-model-worker".to_string())
            .spawn(move || worker_main(model, command_rx, event_tx, cancel))
            .map_err(|error| format!("模型 worker 启动失败：{error}"))?;
        self.sender = Some(command_tx);
        self.events = Some(event_rx);
        self.handle = Some(handle);
        Ok(())
    }

    fn wait_finished(&mut self, timeout: Duration) -> bool {
        if self.handle.is_none() {
            // 从未启动（默认不 spawn）：没有线程要等，不能白等满 timeout。
            return true;
        }
        let deadline = Instant::now() + timeout;
        loop {
            let finished = self.handle.as_ref().is_some_and(JoinHandle::is_finished);
            if finished {
                if let Some(handle) = self.handle.take() {
                    let _ = handle.join();
                }
                return true;
            }
            if Instant::now() >= deadline {
                return self.handle.is_none();
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn worker_main(
    model: Arc<dyn ModelBridge>,
    command_rx: Receiver<ModelCommand>,
    event_tx: Sender<ModelEvent>,
    cancel: CancelSet,
) {
    let mut queue: VecDeque<ModelJob> = VecDeque::new();
    let mut finished: HashSet<String> = HashSet::new();

    loop {
        // 1) 先处理已经到达的命令（不阻塞）：排队请求的取消在这里生效，
        //    Shutdown 会清空队列并退出。
        let mut shutdown = false;
        loop {
            match command_rx.try_recv() {
                Ok(ModelCommand::Chat(job)) => queue.push_back(job),
                Ok(ModelCommand::Cancel(call_id)) => {
                    cancel_queued(&mut queue, &mut finished, &event_tx, &cancel, call_id);
                }
                Ok(ModelCommand::Shutdown) | Err(TryRecvError::Disconnected) => {
                    shutdown = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if shutdown {
            finish_queue(&mut queue, &mut finished, &event_tx);
            let _ = event_tx.send(ModelEvent::Shutdown);
            return;
        }

        // 2) 队列空：阻塞等待下一条命令。取消命令能到这里说明没有正在执行的请求。
        let Some(job) = queue.pop_front() else {
            match command_rx.recv() {
                Ok(ModelCommand::Chat(job)) => queue.push_back(job),
                Ok(ModelCommand::Cancel(call_id)) => {
                    cancel_queued(&mut queue, &mut finished, &event_tx, &cancel, call_id);
                }
                Ok(ModelCommand::Shutdown) | Err(_) => {
                    finish_queue(&mut queue, &mut finished, &event_tx);
                    let _ = event_tx.send(ModelEvent::Shutdown);
                    return;
                }
            }
            continue;
        };

        // 3) 串行执行一个请求。
        if finished.contains(&job.call_id) {
            continue;
        }
        if cancel.take(&job.call_id) {
            finished.insert(job.call_id.clone());
            let _ = event_tx.send(ModelEvent::Cancelled {
                call_id: job.call_id,
            });
            continue;
        }
        let call_id = job.call_id.clone();
        let result = {
            let mut delta = |text: &str| {
                if !text.is_empty() {
                    let _ = event_tx.send(ModelEvent::Delta {
                        call_id: call_id.clone(),
                        text: text.to_string(),
                    });
                }
            };
            model.chat_abortable(
                &job.request,
                &|| cancel.is_requested(&job.call_id),
                &mut delta,
            )
        };
        if !finished.insert(call_id.clone()) {
            continue;
        }
        if cancel.take(&call_id) || cancel.is_closed() {
            let _ = event_tx.send(ModelEvent::Cancelled { call_id });
        } else {
            let _ = event_tx.send(ModelEvent::Done { call_id, result });
        }
    }
}

/// 排队中的请求被取消：直接丢弃并回一个终态；正在执行的请求由取消集合处理。
fn cancel_queued(
    queue: &mut VecDeque<ModelJob>,
    finished: &mut HashSet<String>,
    event_tx: &Sender<ModelEvent>,
    cancel: &CancelSet,
    call_id: String,
) {
    if finished.contains(&call_id) {
        // 已完成/已取消：不再产生第二个终态事件。
        cancel.take(&call_id);
        return;
    }
    let mut removed = false;
    queue.retain(|job| {
        if job.call_id == call_id {
            removed = true;
            false
        } else {
            true
        }
    });
    if removed {
        finished.insert(call_id.clone());
        cancel.take(&call_id);
        let _ = event_tx.send(ModelEvent::Cancelled { call_id });
    }
    // 未在队列里：要么正在执行（取消集合已登记），要么从未入队（忽略）。
}

/// 退出时把还没执行的请求全部按取消收尾，避免 UI 侧等待表悬挂。
fn finish_queue(
    queue: &mut VecDeque<ModelJob>,
    finished: &mut HashSet<String>,
    event_tx: &Sender<ModelEvent>,
) {
    for job in queue.drain(..) {
        if finished.insert(job.call_id.clone()) {
            let _ = event_tx.send(ModelEvent::Cancelled {
                call_id: job.call_id,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Condvar;

    use serde_json::json;

    use super::*;
    use crate::logic::agent_service::MSG_MODEL_CANCELLED;

    /// 可配置的假模型桥：按顺序发 delta，可延迟，可阻塞，取消时按 abort 回调退出。
    struct FakeBridge {
        deltas: Vec<String>,
        delay: Duration,
        reply: Result<Value, String>,
        /// `Some` 时用这个闸门卡住请求（模拟慢模型）。
        gate: Option<Arc<(Mutex<bool>, Condvar)>>,
        calls: Arc<AtomicUsize>,
    }

    impl FakeBridge {
        fn new(deltas: Vec<&str>, delay: Duration) -> Arc<Self> {
            Arc::new(Self {
                deltas: deltas.into_iter().map(str::to_string).collect(),
                delay,
                reply: Ok(json!({
                    "text": "完成",
                    "calls": [],
                    "inputTokens": 1,
                    "outputTokens": 1,
                })),
                gate: None,
                calls: Arc::new(AtomicUsize::new(0)),
            })
        }

        fn gated() -> (Arc<Self>, Arc<(Mutex<bool>, Condvar)>) {
            let gate = Arc::new((Mutex::new(false), Condvar::new()));
            let bridge = Arc::new(Self {
                deltas: vec!["慢".into()],
                delay: Duration::ZERO,
                reply: Ok(json!({"text": "慢", "calls": [], "inputTokens": 0, "outputTokens": 0})),
                gate: Some(gate.clone()),
                calls: Arc::new(AtomicUsize::new(0)),
            });
            (bridge, gate)
        }
    }

    impl ModelBridge for FakeBridge {
        fn available(&self) -> bool {
            true
        }

        fn chat(&self, _request: &Value, delta: &mut dyn FnMut(&str)) -> Result<Value, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            for text in &self.deltas {
                delta(text);
            }
            self.reply.clone()
        }

        fn chat_abortable(
            &self,
            _request: &Value,
            abort: &dyn Fn() -> bool,
            delta: &mut dyn FnMut(&str),
        ) -> Result<Value, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(gate) = &self.gate {
                let (lock, condvar) = &**gate;
                let mut open = lock.lock().unwrap_or_else(|error| error.into_inner());
                while !*open {
                    let (next, timeout) = condvar
                        .wait_timeout(open, Duration::from_millis(20))
                        .unwrap_or_else(|error| error.into_inner());
                    open = next;
                    if timeout.timed_out() && abort() {
                        return Err(MSG_MODEL_CANCELLED.to_string());
                    }
                }
            }
            for text in &self.deltas {
                if !self.delay.is_zero() {
                    // 分成小段睡，取消时能在 20 ms 内退出（模拟读轮询）。
                    let step = Duration::from_millis(10);
                    let mut slept = Duration::ZERO;
                    while slept < self.delay {
                        if abort() {
                            return Err(MSG_MODEL_CANCELLED.to_string());
                        }
                        thread::sleep(step.min(self.delay - slept));
                        slept += step;
                    }
                }
                if abort() {
                    return Err(MSG_MODEL_CANCELLED.to_string());
                }
                delta(text);
            }
            if abort() {
                return Err(MSG_MODEL_CANCELLED.to_string());
            }
            self.reply.clone()
        }
    }

    fn wait_event(worker: &mut ModelWorker, timeout: Duration) -> Option<ModelEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(event) = worker.try_recv() {
                return Some(event);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_events(worker: &mut ModelWorker, timeout: Duration) -> Vec<ModelEvent> {
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();
        loop {
            match worker.try_recv() {
                Some(event) => {
                    let shutdown = matches!(event, ModelEvent::Shutdown);
                    events.push(event);
                    if shutdown {
                        break;
                    }
                }
                None if Instant::now() >= deadline => break,
                None => thread::sleep(Duration::from_millis(2)),
            }
        }
        events
    }

    #[test]
    fn worker_is_lazy_and_streams_deltas_before_done() {
        let bridge = FakeBridge::new(vec!["你", "好"], Duration::ZERO);
        let mut worker = ModelWorker::new(bridge.clone());
        assert!(!worker.started(), "构造不得 spawn 线程");

        worker
            .enqueue(
                "call-1",
                json!({"messages": [], "tools": [], "maxTokens": 8}),
            )
            .unwrap();
        assert!(worker.started());

        let events = wait_events(&mut worker, Duration::from_secs(2));
        let mut kinds = Vec::new();
        let mut text = String::new();
        for event in events {
            match event {
                ModelEvent::Delta {
                    call_id,
                    text: delta,
                } => {
                    assert_eq!(call_id, "call-1");
                    text.push_str(&delta);
                    kinds.push("delta");
                }
                ModelEvent::Done { call_id, result } => {
                    assert_eq!(call_id, "call-1");
                    assert_eq!(result.unwrap()["text"], "完成");
                    kinds.push("done");
                }
                other => panic!("意外事件：{other:?}"),
            }
        }
        assert_eq!(text, "你好");
        assert_eq!(kinds, vec!["delta", "delta", "done"]);
        assert!(bridge.calls.load(Ordering::SeqCst) == 1, "只调用一次模型桥");
        assert!(worker.shutdown_bounded(Duration::from_secs(2)));
    }

    #[test]
    fn cancel_stops_running_request_and_emits_one_terminal_event() {
        // 每个 delta 前 80 ms：取消应在一个轮询步内中止。
        let bridge = FakeBridge::new(vec!["一", "二", "三", "四"], Duration::from_millis(80));
        let mut worker = ModelWorker::new(bridge);
        worker
            .enqueue(
                "call-2",
                json!({"messages": [], "tools": [], "maxTokens": 8}),
            )
            .unwrap();
        // 等到第一段 delta，确认请求真的在执行（而不是仍排队）。
        let first = wait_event(&mut worker, Duration::from_secs(2));
        assert!(matches!(first, Some(ModelEvent::Delta { .. })));

        let started = Instant::now();
        assert!(worker.cancel("call-2"), "运行中的 worker 必须收到取消");
        let mut terminal = None;
        while started.elapsed() < Duration::from_secs(2) {
            match worker.try_recv() {
                Some(ModelEvent::Cancelled { call_id }) => {
                    assert_eq!(call_id, "call-2");
                    terminal = Some("cancelled");
                    break;
                }
                Some(ModelEvent::Done { .. }) => {
                    terminal = Some("done");
                    break;
                }
                Some(ModelEvent::Delta { .. }) | Some(ModelEvent::Shutdown) => {}
                None => thread::sleep(Duration::from_millis(2)),
            }
        }
        assert_eq!(terminal, Some("cancelled"), "取消必须先于完成收敛");
        assert!(
            started.elapsed() < Duration::from_millis(900),
            "取消应在一次读轮询内生效（elapsed={:?}）",
            started.elapsed()
        );

        // 取消命令之后不会再有第二个终态事件。
        let rest = wait_events(&mut worker, Duration::from_millis(120));
        assert!(
            !rest.iter().any(|event| matches!(
                event,
                ModelEvent::Done { .. } | ModelEvent::Cancelled { .. }
            )),
            "不得重复终态：{rest:?}"
        );
        assert!(worker.shutdown_bounded(Duration::from_secs(2)));
    }

    #[test]
    fn cancel_queued_request_is_dropped_without_running_it() {
        let (bridge, gate) = FakeBridge::gated();
        let calls = bridge.calls.clone();
        let mut worker = ModelWorker::new(bridge);
        worker
            .enqueue("slow", json!({"messages": [], "tools": [], "maxTokens": 8}))
            .unwrap();
        worker
            .enqueue(
                "queued",
                json!({"messages": [], "tools": [], "maxTokens": 8}),
            )
            .unwrap();
        // 等慢请求开始执行（calls == 1）。
        let deadline = Instant::now() + Duration::from_secs(2);
        while calls.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 当前请求正在执行：取消命令要等它返回后才会被 worker 读到
        // （执行中的取消由共享取消集合立即生效）。放行慢请求后，
        // 排队请求必须在执行前被丢弃。
        assert!(worker.cancel("queued"));
        {
            let (lock, condvar) = &*gate;
            *lock.lock().unwrap_or_else(|error| error.into_inner()) = true;
            condvar.notify_all();
        }
        let events = wait_events(&mut worker, Duration::from_secs(2));
        let mut saw_done = false;
        let mut saw_cancel = false;
        for event in &events {
            match event {
                ModelEvent::Done { call_id, .. } if call_id == "slow" => saw_done = true,
                ModelEvent::Cancelled { call_id } if call_id == "queued" => saw_cancel = true,
                _ => {}
            }
        }
        assert!(saw_done, "慢请求应正常完成：{events:?}");
        assert!(saw_cancel, "排队中的请求应被取消：{events:?}");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "被取消的请求不得执行");
        assert!(worker.shutdown_bounded(Duration::from_secs(2)));
    }

    #[test]
    fn errors_are_reported_once_and_shutdown_is_bounded() {
        let bridge = Arc::new(FakeBridge {
            deltas: vec!["半".into()],
            delay: Duration::ZERO,
            reply: Err("模型接口返回异常或连接中断，请检查设置并复制诊断".into()),
            gate: None,
            calls: Arc::new(AtomicUsize::new(0)),
        });
        let mut worker = ModelWorker::new(bridge);
        worker
            .enqueue(
                "call-3",
                json!({"messages": [], "tools": [], "maxTokens": 8}),
            )
            .unwrap();
        let events = wait_events(&mut worker, Duration::from_secs(2));
        assert!(matches!(events.first(), Some(ModelEvent::Delta { .. })));
        let terminal: Vec<_> = events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    ModelEvent::Done { .. } | ModelEvent::Cancelled { .. }
                )
            })
            .collect();
        assert_eq!(terminal.len(), 1, "只回一个终态");
        match terminal[0] {
            ModelEvent::Done { result, .. } => {
                assert_eq!(
                    result.as_ref().unwrap_err(),
                    "模型接口返回异常或连接中断，请检查设置并复制诊断"
                );
            }
            other => panic!("期望错误终态：{other:?}"),
        }

        // 退出：worker 已空闲，应立即退出且不再接受新请求。
        let started = Instant::now();
        assert!(worker.shutdown_bounded(Duration::from_secs(2)));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(worker
            .enqueue("late", json!({"messages": [], "tools": [], "maxTokens": 8}))
            .is_err());
        assert!(!worker.cancel("late"));
    }

    #[test]
    fn shutdown_is_bounded_even_if_model_ignores_abort() {
        // 默认 `chat` 不检查 abort；worker 卡在同步调用里时，shutdown 必须有界返回 false。
        struct Unabortable {
            started: Arc<AtomicBool>,
        }
        impl ModelBridge for Unabortable {
            fn available(&self) -> bool {
                true
            }
            fn chat(
                &self,
                _request: &Value,
                _delta: &mut dyn FnMut(&str),
            ) -> Result<Value, String> {
                self.started.store(true, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(600));
                Ok(json!({"text": "慢", "calls": [], "inputTokens": 0, "outputTokens": 0}))
            }
        }
        let started = Arc::new(AtomicBool::new(false));
        let mut worker = ModelWorker::new(Arc::new(Unabortable {
            started: started.clone(),
        }));
        worker
            .enqueue(
                "stuck",
                json!({"messages": [], "tools": [], "maxTokens": 8}),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !started.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(started.load(Ordering::SeqCst), "模型调用应已开始");
        let shutdown_started = Instant::now();
        let finished = worker.shutdown_bounded(Duration::from_millis(150));
        let elapsed = shutdown_started.elapsed();
        assert!(!finished, "同步调用未返回时不能假装已退出");
        assert!(
            elapsed >= Duration::from_millis(140) && elapsed < Duration::from_millis(500),
            "有界等待 elapsed={elapsed:?}"
        );
    }
}
