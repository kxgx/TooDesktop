# too-core — 底层核心（Rust）接口契约

`too-core` 是 TooDesktop 的底层核心：下载、校验、解压、模型导入、硬件检测。它替换原先散落在 JS 与语音引擎中的对应逻辑，目标是**高效、可断点续传、可在网络硬盘（SMB / 映射盘）上稳定部署**。

## 通用约定

- 二进制：`too-core.exe`，每次调用一个子命令。
- **输出**：NDJSON。进度事件为若干行 `{"progress":{...}}`，最后以一行结果结束：
  - 成功：`{"ok":true,"op":"<子命令>","data":{...}}`
  - 失败：`{"ok":false,"op":"<子命令>","error":{"code":"<机器码>","message":"<用户文案>"}}`
- **文案规范**（强制）：`error.message` 与任何用户可见文本必须**通用、简洁、易懂**；禁止出现本机绝对路径、盘符、用户名、开发命令（如 `scripts\dev.cmd`）。示例：「磁盘空间不够」「文件校验不一致」「压缩包已损坏或格式不支持」「找不到要处理的文件」。
- **退出码**：`0` 成功；`1` 业务失败（结果行里带 error）；`2` 参数错误。
- **路径**：必须支持 UNC（`\\server\share`）与映射盘（`‹网络盘›:\`）路径；文件名与目录按 UTF-8 处理。

## 子命令

### 1. `download`

```
too-core download --out <目标文件> --bytes <期望字节> --sha256 <hex> --url <下载地址> [--url <镜像地址>]... [--temp <本地临时目录>] [--proxy <代理地址>] [--timeout-secs <连接超时>] [--idle-timeout-secs <空闲超时>] [--attempts <每个源重试次数>]
```

- URL 必须为无凭据的 **https**；重定向只允许 https→https（拒绝降级到 http），否则报「下载地址不安全」。
- `--proxy` 可选；未提供时读取 `HTTPS_PROXY`/`HTTP_PROXY` 环境变量。超时与重试参数缺省值合理（连接 30s、空闲 60s、每源 3 次）。

- 断点续传：已下载部分**固定保留在 `<目标>.partial`（与目标同目录）**，顺序大块写入，网络盘亦可稳定续传；完成后校验大小与 SHA-256，通过后**原子改名**为 `<目标>`。（注：此前「先落 --temp 再移动」的描述仅适用于 extract / import 的暂存；download 不使用 --temp，以便 JS 侧 `have()`/计划按 `<目标>.partial` 统一计算进度与空间。）
- 校验失败：删除 `.partial`，报「文件校验不一致」。
- **网络盘策略**：`--temp`（默认系统临时目录）仅用于 `extract` / `import` 的本地暂存；`download` 直接顺序写 `<目标>.partial`（见上条注）。
- 进度事件：`{"progress":{"phase":"downloading|verifying|moving","completedBytes":n,"totalBytes":n,"bytesPerSecond":n}}`。
- 结果：`{"ok":true,"op":"download","data":{"path":"<目标>","bytes":n}}`。

### 2. `extract`

```
too-core extract --archive <压缩包> --into <目录> [--temp <本地临时目录>]
```

- 支持 `.tar.bz2`、`.tar.gz`、`.tgz`、`.zip`。
- 安全解压：拒绝路径穿越（`..`、绝对路径、盘符前缀），单文件与总大小有合理上限（防压缩炸弹，默认总展开 ≤ 64 GiB）。
- **网络盘策略**：解压到 `--temp` 下的本地 staging 目录，完成后流式移动到 `<目录>`。
- 结果：`{"ok":true,"op":"extract","data":{"files":["<相对路径>",...],"count":n}}`。

### 3. `import`

```
too-core import --file <文件或目录> --models <模型根目录> [--temp <本地临时目录>]
```

- 语义等价于现 `packages/ai/model-import.ts` 的 `classifyModel` + `importModels`（分类规则保持一致，见下表），压缩包经 `extract` 语义解压后放入。
- 归档导入：解压到本地 staging → 仅在完整后**替换** `models/<kind>/` 的内容（保持「整目录替换」语义）；非归档按「临时文件 + 改名」拷入。
- 对话模型写 `models/llm/selected.json`。
- 分类（与现有 TS 规则一致）：
  - `*.gguf`：含 `qwen3-tts` → tts；含 `mmproj`（非 tts）→ 跳过（「这是图片理解用的附加文件，聊天不需要」）；其余 → llm。
  - `*.gguf|*.safetensors` 且名含 `qwen-image|qwen3-vl` 或 `mmproj`（非 tts）→ image。
  - `silero_vad.onnx` → vad。
  - 归档名含 `fun-asr`：含 `int8` → 跳过（int8 提示）；否则 asr。含 `kws` → wake。含 `melo|vits` → voice。含 `silero` → vad。
  - 未识别 → 跳过并给出通用提示。
- 结果：`{"ok":true,"op":"import","data":{"imported":[{"name","kind"}],"skipped":[{"name","reason"}]}}`。

### 4. `hardware`

```
too-core hardware [--llama-server <llama-server.exe 路径>]
```

- 用 **DXGI**（`IDXGIAdapter1`：Description / DedicatedVideoMemory / SharedSystemMemory）枚举显卡；**不依赖** llama-server 是否存在。
- 选择规则（修复「核显共享显存顶掉独显」问题）：
  1. 只按 **DedicatedVideoMemory（独立显存）** 排序取最大；
  2. 无独立显存的适配器（核显/虚拟）不参与主排序；
  3. 全部为核显时取共享显存最大者并在结果中标注。
- `--llama-server` 存在时附加 `llamaDevices`（解析 `--list-devices`）供交叉参考，不改变选择。
- 结果：`{"ok":true,"op":"hardware","data":{"gpu":"<名称>","vramGb":n,"ramGb":n,"dedicated":true,"source":"dxgi","llamaDevices":[...]}}`。

### 5. `verify`

```
too-core verify --file <文件> --bytes <n> --sha256 <hex>
```

- 结果：`{"ok":true,"op":"verify","data":{"path":"<文件>","bytes":n}}`，不匹配时报「文件校验不一致」。

## JS 桥（`packages/ai/core-bridge.ts`）

- 定位 `too-core.exe`：开发模式 `native/too-core/target/release/too-core.exe`；打包后 `resources/too-core/too-core.exe`（由 electron-builder `extraResources` 放入）。
- 桥接函数（保持既有 TS API 对外签名不变，内部改走 too-core）：
  - `coreHardware(llamaServerPath?) → Promise<Hardware>`（`packages/ai/hardware.ts` 的 `detectHardware` 改为薄封装）
  - `coreDownload(item, target, onProgress, signal) → Promise<void>`（对接 `packages/ai/download.ts` 的 `downloadExact` 语义：断点续传 + 校验）
  - `coreExtract(archive, into) → Promise<void>`（用作 `importModels` 的 `extract` 回调，**替代语音引擎的 extract**；拖入导入与一键下载共用）
  - `coreImport(paths, modelsDir, onProgress) → Promise<ImportResult>`
- 进程调用：`child_process.spawn`，逐行解析 NDJSON；`AbortSignal` → kill 子进程。

## 质量门槛

- `cargo fmt --check` 通过；`cargo test` 通过（含：分类规则、路径穿越防护、小样本 tar.bz2/tar.gz/zip 解压、断点续传与校验失败清理）。
- 全部用户可见文案符合上述文案规范；`rg` 自查不含盘符/绝对路径/开发命令。

---

## 实现说明（Rust 版补充，不改变上述契约）

### 文件布局

- `Cargo.toml`、`src/main.rs`（NDJSON 输出与退出码）、`src/lib.rs`。
- 模块：`cli`（参数与分发）、`download`、`extract`、`import`、`hardware`、`verify`、`fsutil`（流式移动/原子改名/staging）、`output`（NDJSON 与进度节流）、`error`（错误码与文案）。
- 测试：`tests/`（分类、解压、下载、导入、CLI 契约）+ 各模块内单元测试。

### 错误码

| code | 文案 |
| --- | --- |
| `bad_args` | 参数不正确 |
| `file_not_found` | 找不到要处理的文件 |
| `download_failed` | 下载失败，已保留下载进度，请稍后重试 |
| `insecure_url` | 下载地址不安全 |
| `checksum_mismatch` / `size_mismatch` | 文件校验不一致 |
| `bad_archive` | 压缩包已损坏或格式不支持 |
| `unsafe_path` | 压缩包里包含不安全的文件路径，已停止解压 |
| `unsafe_link` | 压缩包里包含不安全的链接文件，已停止解压 |
| `too_large` | 解压内容太大，已停止解压 |
| `too_many_files` | 压缩包里的文件太多，已停止解压 |
| `disk_full` | 磁盘空间不够 |
| `io_error` | 文件读写失败，请稍后重试 |
| `hardware_failed` | 没有检测到可用的显卡信息 |

### `download` 实现细节

- 断点文件：固定为 `<目标>.partial`（与目标同目录，顺序大块追加写入），多次调用自动续传；校验失败删除 `.partial`；校验通过后**原子改名**为 `<目标>`。`download` 不使用 `--temp`（该参数仅为兼容保留、被忽略）。
- 地址安全：所有 `--url` 必须是**无凭据的 https**，否则报「下载地址不安全」（`insecure_url`）；reqwest 使用自定义 redirect policy，只允许 https→https，https→http 降级或目标带凭据同样报「下载地址不安全」。
- 网络参数：`--proxy`（缺省读 `HTTPS_PROXY`/`HTTP_PROXY` 环境变量，显式值优先；没有代理时不读系统代理）、`--timeout-secs`（连接超时，默认 30）、`--idle-timeout-secs`（空闲超时，默认 60，卡死的连接会被放弃并按失败重试处理）、`--attempts`（每个下载源的尝试次数，默认 3）；均为正数，否则按参数错误处理。
- 多镜像：按 `--url` 顺序轮转，每个源最多尝试 `--attempts` 次（带短退避），失败保留断点，下一个源从断点继续（HTTP Range）；服务器不支持 Range 时自动从头下载；`text/html`、`application/json` 响应体视为错误页拒收。
- 并发写保护：同一次下载的全部尝试共享一把文件锁，`.partial` 的截断 / 重建 / 追加 / 写入全部在锁 + 放弃标记下进行；空闲超时被放弃的请求线程先标记放弃再尽力汇合（超时兜底），其后即使醒来也绝不再触碰文件，杜绝并发写者截断竞态。
- 磁盘满识别：写入阶段的 IO 错误按 Windows ERROR_DISK_FULL / ERROR_HANDLE_DISK_FULL 与类 Unix ENOSPC 识别，报「磁盘空间不够」（`disk_full`）且不再重试；其余 IO 失败按下载失败处理。
- 幂等：目标文件已存在且校验通过时直接成功，不发起请求。
- 进度即契约所列四个字段，约 300ms 一条。

### `extract` 实现细节

- 格式按扩展名识别（`.tar.bz2` / `.tbz2` / `.tar.gz` / `.tgz` / `.zip`，大小写不敏感），未知扩展名用文件魔数兜底。
- 条目名校验：拒绝 `..` 组件、绝对路径、盘符与 `:`、UNC、反斜杠写法、NUL；拒绝符号链接、硬链接、设备文件等特殊条目。
- 限额：总展开 ≤ 64 GiB、单文件 ≤ 64 GiB、条目数 ≤ 200 000（`ExtractLimits` 可注入，便于测试小限额）。
- 先解压到本地 staging，完整后流式移动到目标目录（同卷原子改名，跨卷流式复制）。
- 进度扩展（补充细节）：`{"progress":{"phase":"extracting|moving","completedBytes":n,"totalBytes":n,"bytesPerSecond":n}}`；tar 流无法预知总量时 `totalBytes` 为 0。
- 结果 `files` 只含文件（不含目录条目），相对路径统一用 `/` 分隔。

### `import` 实现细节

- `--file` 可重复传入，一次调用导入多个（桥的 `coreImport(paths, …)` 即如此调用）。
- 分类逐条对应 `packages/ai/model-import.ts` 的 `classifyModel`（按 basename 小写判定）。注意：上文分类表两行对 `*.gguf` + `mmproj`（非 tts）的归类互相矛盾；实现取 TS 现行行为——这类文件进 `image`（与线上一致），只有名字同时含 `tts` 且不含 `qwen3-tts` 的 `mmproj` 附加件才按「这是图片理解用的附加文件，聊天不需要」跳过。
- 归档 / 目录：本地 staging 解压或拷贝完整后，**整目录替换** `models/<kind>/`：旧目录先改名备份（同卷原子改名），新内容全部就位后删除备份；中途失败自动回滚旧目录，不会留下半份数据或残留备份。
- 单文件写 `<名称>.partial` 后原子改名。
- 对话模型写 `models/llm/selected.json`（`{"file":"<名称>"}`，原子写入）。
- 进度扩展（补充细节）：`{"progress":{"name":"<文件名>","stage":"正在解压：… / 正在放入：…（x.x / y.y GB）","progress":0..1}}`。
- 单条失败只进 `skipped`：磁盘满 →「磁盘空间不够，清出空间后再试」；解压损坏 / 不安全 / 超限 → 其对应错误文案；其余 →「没能放进去：文件可能不完整，或正被其他程序占用」。

### `hardware` 实现细节

- DXGI：`CreateDXGIFactory1` → `IDXGIFactory1::EnumAdapters1` → `IDXGIAdapter1::GetDesc1`（Description / DedicatedVideoMemory / SharedSystemMemory / Flags）；软件适配器（`DXGI_ADAPTER_FLAG_SOFTWARE`）不参与。
- 选择：独立显存最大者；全部无独立显存时取共享显存最大者，并以 `"dedicated":false` 标注。`vramGb` 取所选内存（独显 = 独立显存，核显 = 共享显存），保留一位小数；`ramGb` 为物理内存总量。
- `--llama-server` 时运行 `--list-devices`（20 秒超时），把 `编号: 名称 (N MiB)` 行解析为 `llamaDevices:[{"id","name","mib"}]`；进程缺失、超时、解析失败都只令该字段为 `[]`，不影响选择。

### 退出码

- 0 成功；1 业务失败（结果行带 error）；2 参数错误（解析失败或参数值非法，如超时/重试次数为 0、代理地址非法、SHA-256 格式错误）。参数错误同样输出一行结果（`bad_args`），解析器自带的英文提示一律不输出。

### 构建说明

- 依赖：clap、serde_json、sha2、reqwest（blocking + rustls，默认 native-tls 已禁用）、bzip2、flate2、tar、zip、windows。
- 本仓库开发机的 MSVC 在为 C 依赖生成 `/Z7` 调试信息时报 D8050（无法写调试记录），因此 `[profile.dev]` / `[profile.test]` 关闭调试信息；release 产物本就不含调试信息，不受影响。

### 测试

- `cargo test` 共 101 项：单元（分类规则、路径名校验、DXGI 选择规则含「核显不顶独显」、llama 输出解析、限额默认值、断点文件命名、URL 安全校验、重定向放行规则、代理选取优先级、网络参数缺省值、非法代理拒绝、磁盘满错误识别与文案映射、写保护放弃后拒绝文件操作）+ 集成（分类全覆盖、路径穿越与链接拒绝、运行时生成的 tar.bz2/tar.gz/zip 小样本解压、压缩炸弹限额、`<目标>.partial` 断点续传与跨次续传、校验失败清理、多镜像回退、每源尝试次数、显式代理转发、不安全地址在发请求前拒绝、空闲超时放弃卡死连接、被放弃线程不得重建 `.partial` / 写坏目标文件、目录替换回滚与备份清理、CLI 的 NDJSON 结果行 / 退出码 / 文案规范自查）。
- 测试进程的临时目录建在 `target/test-tmp`（开发沙箱限制所致），与运行时默认的系统临时目录无关；桥不传 `--temp` 时即用系统临时目录。

