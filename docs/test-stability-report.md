# 全量 lib 测试稳定性修复报告（复审 P1）

日期：2026-11-29 ｜ 版本：0.1.8 ｜ 范围：`apps/desktop-egui` 的测试设施 + `logic/api.rs::serve()` 1 行产品修正
基线：工作区 HEAD `c2c5335`（复审记录基于 `148def3`；两处测试代码相同）

## 结论摘要

- 两个被复审点名的失败用例（`logic::api::tests::body_limit_is_exactly_64_kibibytes`、
  `logic::model_bridge::tests::configured_model_abortable_uses_fake_port_and_streams`）
  根因相同：**Windows 上 `accept()` 返回的 socket 会继承监听 socket 的非阻塞属性**。
  这不是测试之间抢端口。
- 产品侧 1 行修正（经 lead 批准）：`LocalApi::serve()` accept 后
  `stream.set_nonblocking(false)`，恢复 `set_read_timeout` 的原意；不改变协议、端点、
  鉴权或状态码。它同时修复了真实产品缺陷：64 KiB 等大正文分段到达时偶发 408。
- 测试侧：假 HTTP 服务器 accept 后恢复阻塞、请求读取按 deadline 重试、显式
  `stop + join`；新增 1 条回归用例（分两段发送 64 KiB 正文）。
- 修复后验证（debug，`cargo test --lib`）：并行 **3/3 次**、串行 **2/2 次** 全部
  `855 passed; 0 failed; 13 ignored`；`cargo fmt --check`、
  `cargo check --release --all-targets` 通过。日志见
  `apps/desktop-egui/target/stability-final-*.log`。

## 1. 失败现象与复现

### 1.1 复审与本地基线

- 复审实测：并行全量 852 passed / 2 failed（body_limit 返回 408、configured_model 报
  「模型接口返回异常或连接中断…」）；串行全量 853 passed / 1 failed（configured_model）。
- 本地未修复基线（`c2c5335`，`apps/desktop-egui/target/stability-full-baseline1.log`）：

  ```text
  test result: FAILED. 852 passed; 2 failed; 13 ignored; ... finished in 11.26s
  failures:
      logic::model_bridge::tests::configured_model_abortable_uses_fake_port_and_streams
      logic::model_bridge::tests::fake_http_cancel_stops_stream_within_one_poll
  ```

  两次失败的错误都是固定的 `MSG_GENERIC`（「模型接口返回异常或连接中断…」）。
- 历史日志中同一根因的另一种表现（`apps/desktop-egui/target/fbw-test-full3.log`）：

  ```text
  ---- logic::api::tests::body_limit_is_exactly_64_kibibytes stdout ----
  thread '<unnamed>' panicked at src\logic\api\tests.rs:168:55:
  响应体不是 JSON：
  ```

  即服务端在正文未收完时提前关闭，客户端拿到 RST/空响应；复审观测到的 408 是同一
  `WouldBlock → ReadTimeout` 路径的另一种时序。
- 单独运行两个用例都通过；修复前只跑 `logic::model_bridge::tests` 模块（14 个用例并发）
  连续 10 次有 4 次失败，单次随机挂 1–4 个用例。这排除了「只在全量测试时才被别的用例抢
  端口」的解释，指向并发下 accept 与第一次 read 的时序竞争。

### 1.2 Windows accept 的非阻塞继承（根因实验）

单独用 std `TcpListener` 复现：listener 设 `set_nonblocking(true)`，客户端连上后先不发
数据，服务端对 accept 出的 stream 调 `set_read_timeout(500ms)` 再 read，得到：

```text
set_read_timeout ok
read err kind=WouldBlock raw=Some(10035)
```

`SO_RCVTIMEO` 对非阻塞 socket 不生效，read 立即返回 `WSAEWOULDBLOCK`。该实验与
`generation/comfyui.rs` 假服务器早已写下的「Windows 的 accept 会继承监听套接字的非阻塞
模式，这里改回阻塞」一致，确认不是本机偶发环境问题。

## 2. 根因

### 2.1 本机 API：大正文被误判为读超时（408）

- `logic/api.rs:187` 监听 socket 设为非阻塞；`logic/api.rs:541` 的 `serve()` accept 后
  没有恢复阻塞。
- `handle_connection` 在 `logic/api.rs:617` 设置读超时，但在非阻塞 socket 上无效。
- `read_head` / `read_body`（`logic/api.rs:773` / `:836`）把 `WouldBlock` 归入
  `RequestError::ReadTimeout`，返回 408 并关闭连接。
- 小请求（鉴权、信封）通常一次 read 就能取全；64 KiB 正文必须经过多次 `read_body`
  循环。负载高时后续 TCP 分段到达稍晚，read 就会命中 `WouldBlock`，于是出现
  「有时 200、有时 408/空响应」。测试本身没有共享端口：每个 `Harness` 都
  `LocalApi::start` 到独立的 `127.0.0.1:0` 临时目录。

### 2.2 假 HTTP 服务器：请求未收完就回包

- `logic/model_bridge.rs` 的 `FakeHttp` 同样把 listener 设为非阻塞
  （`logic/model_bridge.rs:1438`），accept 出的 stream 继承非阻塞。
- 旧 `read_request` 遇到任意读错误（包括首包未到时的 `WouldBlock`）直接 `break`，
  随后 handler 写响应并关闭连接。客户端（WinHTTP）看到连接被提前关闭，统一收敛为
  `MSG_GENERIC`。
- 是否「首包刚好已到」取决于并发调度和 WinHTTP 的发送时序，因此单独跑通过、全量
  或并发跑偶发失败；`configured_model_abortable`、`fake_http_cancel` 和两个流式用例
  都会随机命中。

## 3. 修复

### 3.1 产品修正（1 行，经批准）

`apps/desktop-egui/src/logic/api.rs:549`：

```rust
// Windows 上 `accept` 返回的 socket 会继承 listener 的非阻塞属性。
// 必须显式恢复阻塞，否则 `handle_connection` 里设置的读超时不会生效，
// 分段到达的正文会在 `read_body` 中立刻读到 WouldBlock 并被误判成
// ReadTimeout（408）；并发/负载高时表现为大正文请求偶发失败。
let _ = stream.set_nonblocking(false);
```

影响面：只影响本机 API 服务端接受连接后的读取模式。读超时恢复为真正的「等不到数据
才超时」，64 KiB 上限、正文超限 400、401/403/404/409/429/503 语义均不变；不涉及
UI/绘制。该缺陷在真实客户端发送大正文（如长文本命令）时也会出现，不是测试专属。

回归守护：`logic/api/tests.rs:368` 新增
`body_limit_accepts_body_arriving_in_two_parts`，把同一条 64 KiB 请求分两段写、中间固定
25 ms（只用于制造确定性分段，不做任何耗时断言）。临时去掉上面的产品修正后该用例
100% 失败（`target/stability-regression-without-fix.log`：空响应），保留修正后通过。

### 3.2 测试设施：FakeHttp（`logic/model_bridge.rs`）

- `logic/model_bridge.rs:1455`：accept 后 `stream.set_nonblocking(false)`，请求读取
  恢复阻塞语义。
- `logic/model_bridge.rs:1514`：`read_request` 改为「按 Content-Length 收完」+ 5 s
  deadline + `WouldBlock`/`TimedOut` 有限重试；不再把半包当完整请求。
- 每个 `FakeHttp::spawn` 都绑定独立 `127.0.0.1:0`，状态全在实例内；不使用全局
  listener、静态端口或 `OnceLock`；线程命名便于诊断。
- `finish()`（`logic/model_bridge.rs:1496`）显式 `stop + join`；`Drop` 复用它。
  `configured_model_abortable` 与 `fake_http_cancel` 在断言后显式调用 `finish()`，
  证明客户端结束/取消后服务线程能退出，不遗留后台线程。
- `configured_model_abortable`：服务端立即写出、去掉逐块 5 ms 猜测；客户端结束后
  断言假服务器恰好收到 1 条 `POST /v1/chat/completions`，再 join。
- `fake_http_connection_failure_does_not_leak_address`：改为「假服务器收完请求后不写
  响应直接关闭」，去掉旧「bind 后 drop 端口再期望它未被复用」的 TOCTOU 竞态。

### 3.3 测试设施：本机 API 用例（`logic/api/tests.rs`）

- `pump_client` 抽出统一的客户端线程泵送逻辑；`send_raw_split` 提供确定性分两段发送。
- 所有 `Harness` 仍是一用例一 `LocalApi`/一临时目录/一独立端口；`Drop` 停监听并删目录。
- `command_timeout` / 取消 / 流式用例继续通过注入的短超时或 stop 标志协调，断言错误
  类别与固定文案，不对「100 ms 内」之类做墙钟猜测；保留的两个耗时断言是宽松上限
  （15 s / 3 s），仅防挂死。

### 3.4 `cargo fmt` 附带清理

`c2c5335` 在 21 个源文件末尾多留了空行，导致 `cargo fmt --check` 在干净 HEAD 上也会
失败。本次在 `apps/desktop-egui` 运行 `cargo fmt` 一并清理（纯 EOF 空白，无语义变更）。
`148def3` 的同一批文件是干净的，可对照确认。

## 4. 同类 nonblocking/accept 模式扫描

在 `apps/desktop-egui/src` 全量搜索 `set_nonblocking`、`.accept(`、`WouldBlock`、
`TcpListener`、`UdpSocket`、命名管道相关调用，结论：

| 位置 | 模式 | 结论 |
|---|---|---|
| `logic/api.rs:187` + `:541` + `:549` | 生产 listener 非阻塞，accept 后未恢复 | **本次修复** |
| `logic/model_bridge.rs:1438` + `:1455` | 测试 FakeHttp 非阻塞 listener，accept 后未恢复 | **本次修复** |
| `logic/generation/comfyui.rs:1458` + `:1469` | 测试 FakeServer 非阻塞 listener | 已有 `stream.set_nonblocking(false)`，无需改 |
| `logic/generation/comfyui.rs:1674` | 裸 `TcpListener::bind` + 阻塞 `accept` | 不涉及非阻塞继承 |
| `logic/sidecar.rs:951-1001` | 命名管道 `PIPE_WAIT`（阻塞），客户端 `FILE_FLAG_OVERLAPPED` | 不经过 TCP accept，无继承问题；读端用 `PeekNamedPipe` 轮询（`logic/sidecar.rs:733-820`） |

- 全 crate 只有 3 处 `set_nonblocking(true)`（上表前三行），无其他 TCP/UDP listener；
  未发现需要额外修改的同类真实缺陷。
- 命名管道的 5 ms `PeekNamedPipe` 轮询是既有设计（避免同步管道阻塞写线程），本次未动，
  因为它不涉及 accept 继承，改动会扩大范围。

## 5. 验证

环境：Windows，`rustc 1.100.0` / `cargo 1.100.0`，debug test profile。
本机 `target/debug/deps`、`target/release/deps` 曾被安全软件清理（见
`docs/security-audit.md` 对未签名 libtest 二进制被隔离的记录）。重建时 skia-bindings
的 curl 下载因非 ASCII 路径失败，改用本机已有的
`%USERPROFILE%\.cache\skia-binaries\skia-binaries-…-ganesh-gl-jpegd-jpege-pdf.tar.gz`，
通过 `SKIA_BINARIES_URL=file:///…` 复用；未关闭/绕过安全软件。`TEMP/TMP` 指向
`apps/desktop-egui/target/av-temp`。

### 5.1 全量重复运行（最终代码）

| 模式 | 次数 | 结果 | 日志 |
|---|---|---|---|
| `cargo test --lib`（并行） | 1 | 855 passed; 0 failed; 13 ignored; 10.76s | `target/stability-final-parallel-1.log` |
| 并行 | 2 | 855 passed; 0 failed; 13 ignored; 11.97s | `target/stability-final-parallel-2.log` |
| 并行 | 3 | 855 passed; 0 failed; 13 ignored; 13.40s | `target/stability-final-parallel-3.log` |
| `cargo test --lib -- --test-threads=1` | 1 | 855 passed; 0 failed; 13 ignored; 54.61s | `target/stability-final-serial-1.log` |
| 串行 | 2 | 855 passed; 0 failed; 13 ignored; 53.22s | `target/stability-final-serial-2.log` |

> 日志路径相对 `apps/desktop-egui/`。测试总数 = 855 passed + 13 ignored（共 868）。

### 5.2 定向加压

- `logic::model_bridge::tests` 模块（14 个用例并发）修复后多次连跑：50 连、100 连
  均 0 失败。
- 4 个测试进程同时并发 × 40 轮 = **160 次模块级运行**，逐轮 30 s 挂死检测：
  `worker=1..4 done fails=0 hangs=0`。
- `logic::api::tests` 模块 10 连跑 0 失败；`body_limit*` 与 `configured_model_abortable`
  不再偶发。
- 修复前模块级 10 连跑 4 次失败（单次随机挂 1–4 个）；改用确定性关连接的
  `fake_http_connection_failure` 后，上述 160 次并发加压全部通过。

### 5.3 门禁

- `cargo fmt --check`：通过（含 3.4 的 EOF 空白清理）。
- `cargo check --release --all-targets`：通过（`target/stability-release-check.log`，
  `Finished release profile … in 26.35s`）。

## 6. 遗留与说明

- 13 个 `#[ignore]` 集成用例（真实 Node 助手、ComfyUI、媒体/语音等）保持原样，需要
  真实环境，由 CI/独立环境执行。
- 修复过程中曾出现过 1 次未捕获用例名的模块级偶发失败；把唯一含端口复用竞态的
  `fake_http_connection_failure` 用例改为「服务端收完即关」的确定性路径后，
  160 次 4 进程并发加压与 5 次全量重复均未复现。
- `docs/local-api.md` 的协议未变；本次只修读取模式，不改变行为契约。
- 本机安全软件对未签名测试二进制的处理仍可能影响 CI 之外的复跑（`docs/security-audit.md`）；
  本次测试二进制本机已成功执行，若后续被拦截需按该文档在 CI 或排除目录复跑。
- 复审时记录的两例失败在本机分别以 408/空响应和固定中断文案出现，均归一到本报告的
  nonblocking 根因；若 CI 仍出现完全不同的失败，请附失败用例与日志再定位。
