# 从原版导入配置（含 safeStorage/DPAPI 加密的 API Key）——设计方案

> **状态：只设计，不实现。** 本批（0.1.6 原版组件随包接入）**没有**写任何读取上游密钥的代码，也没有在 Rust 侧引入 DPAPI 调用。本文只描述后续批次实现时应遵守的接口、流程、失败语义与验收清单；文中的 Rust 类型只是接口草图，不是可编译代码。
>
> 关联文档：[`architecture.md`](architecture.md)、[`portability-inventory.md`](portability-inventory.md)、[`rust-port-plan.md`](rust-port-plan.md)、[`agent-service-report.md`](agent-service-report.md)。原版实现依据（只读，未改一行）：`apps/desktop/main/index.ts:409-417`、`packages/ai/model-router.ts:23,46-59`、`packages/core/tuling-chat.ts:204-215,802`、`packages/contracts/models.ts:6-13`。

## 1. 要解决的问题

从 Electron 原版（TooDesktop 0.16.x）切换到 Rust 新栈时，用户已经在原版里配置了：

- 在线模型的 OpenAI 兼容接口（`data/ai/models.json` 的 `profiles[*]`），其中 `secret` 字段是 `safeStorage.encryptString(apiKey).toString('base64')`；
- 在线语音识别 / 语音合成的密钥（`data/tuling/voice-keys.json` 的 `asr` / `tts`），同一套 safeStorage 密文格式；
- 少量非密钥设置（`data/tuling/settings.json`、模型展示名/端点等）。

如果什么都不做，用户升级到 Rust 版后必须逐条重新填写密钥。本方案提供**用户主动触发、一次性、只读、失败关闭**的导入能力，把原版已经加密的密文解密一次，再用 Rust 进程自己的 DPAPI 重新加密写入新栈的存储；明文只在内存中短暂存在，不落盘、不进日志、不进命令行、不经过 UI 渲染树。

Windows 上 Electron `safeStorage` 的后端就是 **DPAPI（当前 Windows 用户作用域）**，没有额外的应用级 entropy。因此：

- 同一台电脑、同一个 Windows 用户：可以解密；
- 换 Windows 用户、换电脑、重装系统、漫游配置文件到另一台机器：**不能解密**，必须重新填写；
- 我们不会、也不应该尝试通过管理员权限、备份密钥、注入原版进程或内存扫描绕过这个边界。

## 2. 原版配置事实（实现依据）

| 文件 | 结构 | 哪些字段是密文 |
| --- | --- | --- |
| `<原版 data>/ai/models.json` | `{ version: 1, profiles: [{ id, revision, name, protocol, location, baseUrl, model, vision, tools, contextWindow, maxTokens, secret? }] }` | `profiles[*].secret`：base64(DPAPI(apiKey))；没有配密钥的 profile 没有 `secret` |
| `<原版 data>/tuling/voice-keys.json` | `{ asr?: string, tts?: string }` | `asr` / `tts`：base64(DPAPI(key)) |
| `<原版 data>/tuling/settings.json` | 上游 `TulingSettings`（含在线语音端点、音色、唤醒设置等） | 不含密钥；是否导入单独决策 |
| `<原版 data>/ai` 之外 | 聊天记录、角色、素材、模型权重 | **不在本方案范围** |

原版 `data` 目录定位（`apps/desktop/main/index.ts:109`）：

- 环境变量 `TOO_DATA_DIR` 优先；
- 打包态：原版 exe 同级的 `data/`（便携包）；
- 开发态：仓库 `.data/app`。

Rust 新栈的数据目录（`logic::models::data_dir`）：环境变量 `TOO_DATA_DIR` 优先；打包态 `<新 exe 同级>/data`；开发态 `<仓库>/.data/app`。**新栈不要假设原版 data 的位置**，由用户在导入对话框里显式选择/确认；默认只向内嵌的便携包 `data` 候选做提示，不自动读取。

## 3. 目标与非目标

### 3.1 目标

1. 一次用户确认后，导入原版的**在线模型连接 + 密钥**和**在线语音密钥**（可选导入非密钥设置）。
2. 明文只存在于导入调用栈的内存中；导入结束后新栈只保留 DPAPI 密文。
3. 任何一步失败都 **fail-closed**：不写入半成品、不把明文落盘、不清空已有密钥、不静默“导入 0 条还显示成功”。
4. 全过程可审计但不泄密：只记录数量、错误码、耗时；不记录明文、密文、baseUrl/模型名（可能敏感）。
5. 用户明确知道读哪些文件、为什么读、是否会联网、能不能撤销。

### 3.2 非目标（明确不做）

- 不读取/解密原版的聊天历史、角色、记忆、素材、模型权重；
- 不做后台自动迁移、启动时扫描磁盘、静默“一键升级”；
- 不导出明文、不做“查看/复制密钥”、不把密钥写进剪贴板；
- 不绕过 DPAPI 的用户/机器边界，不请求管理员权限或 `SeBackupPrivilege`；
- 不把导入实现进 Pi 侧车/Node，也不让 UI 线程接触明文；
- 不在本批写任何实现代码（包括 `CryptUnprotectData` 调用）。

## 4. 用户流程

入口：`设置 → 模型`（或 `设置 → 运行方式`）里新增「从原版导入配置…」按钮。只在用户点击后执行；启动/切屏/首次运行都不自动触发。

1. **说明与同意（显式勾选）**
   - 文案要具体：读取原版 `data/ai/models.json`、`data/tuling/voice-keys.json`（可选 `data/tuling/settings.json`）；这些密钥用 Windows 当前用户的 DPAPI 加密；导入时在本机内存中解密一次，然后立刻用本机 DPAPI 重新加密保存；**不联网、不上传、不写回原版目录、不保留明文**。
   - 「选择原版数据目录」与「我了解…并同意导入」是两个独立动作；未勾选同意时按钮禁用。
2. **选择目录**：系统文件对话框（`rfd`），只允许选目录；选中后只读列出候选文件的存在性/大小/修改时间，不读取内容。
3. **预检（不接触密钥）**：解析两个 JSON 的**结构**，统计 profile 数、有 secret 的数量、voice key 数量、哪些条目将跳过；显示“将导入 N 条模型配置（含 K 个密钥）、M 个语音密钥”。此阶段不调用 DPAPI，不把任何密文送到 UI。
4. **最终确认**：显示覆盖策略（默认“跳过已存在的 id”，可选“覆盖同名 id”，永不删除其他配置）；提示“若原版由其他 Windows 用户/电脑创建，密钥将无法解密，需要重新填写”。
5. **导入执行**：在新栈的**专用后台线程**里完成读取 → 解密 → 重新加密 → 事务写盘。UI 只显示进行中与最终计数。
6. **结果**：
   - 成功：`已导入 N 条模型配置、M 个语音密钥；未导入 K 条（原因：…）。` 新的密钥以 `hasKey=true` 呈现，**不回显**密钥。
   - 有失败：区分“结构损坏/文件缺失/密钥无法解密/系统保护不可用”。所有失败都不得导致已成功条目被回滚以外的副作用；详细见 §7。
7. **一次性标记**：成功后写 `data/upstream-import.json`（只含时间、来源目录的稳定标识、计数、格式版本；不含密钥/密文/baseUrl）。下次进入设置时显示“已于 YYYY-MM-DD 从原版导入过”，不自动再次弹出；用户可显式“重新导入”，需再次确认。

### 4.1 建议的同意文案（实现时逐字审校）

> 将从原版 TooDesktop 的数据目录读取模型连接与 API 密钥。密钥由 Windows 的 DPAPI 按**当前用户**加密；导入时会在本机内存中解密一次，随后立即用本机 DPAPI 重新加密保存到新版本的数据目录。
>
> - 不会联网，不会上传，不会写回原版目录；
> - 不会保存明文，不会写日志，不会出现在命令行或系统临时文件；
> - 换 Windows 用户/换电脑后原密文无法解密，需要重新填写；
> - 你可以随时取消；失败时不会改动已有配置。

## 5. 组件与数据流

```
┌──────────────────────────── 新栈 Rust 进程（仅 UI 线程之外） ────────────────────────────┐
│  设置页（egui）                                                                          │
│    │ 用户点击「导入」+ 选择目录（只传路径）                                               │
│    ▼                                                                                     │
│  import::Controller（命令队列，不持有 Secret）                                            │
│    │ 后台线程                                                                            │
│    ▼                                                                                     │
│  import::Reader ── 只读打开 <src>/ai/models.json、<src>/tuling/voice-keys.json             │
│    │              严格 JSON schema / 大小上限 / 不跟随 reparse point                      │
│    ▼                                                                                     │
│  import::Dpapi（后续批次实现）                                                            │
│    │  CryptUnprotectData(CRYPTPROTECT_UI_FORBIDDEN, 无 entropy)                          │
│    │  → SecretBytes（ZeroizeOnDrop，不实现 Debug/Display/Clone）                          │
│    ▼                                                                                     │
│  import::Reencrypt                                                                        │
│    │  DPAPI 重新加密（新栈自己的存储格式 + 可选 app entropy）                              │
│    ▼                                                                                     │
│  import::Committer                                                                        │
│    │  全量校验 → 临时文件 → fsync → 原子 rename；任一步失败 → 删除临时文件、保持原状        │
│    ▼                                                                                     │
│  新栈 Store（models.json / voice-keys 的密文） + import 标记（无密钥）                     │
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

约束：

- 只有 `Reader`/`Dpapi` 所在的导入线程能看到密文/明文；UI 线程只收到 `ImportProgress`/`ImportReport`（计数与错误码）。
- 不经过 Node/Pi 侧车：Pi 只应收到“模型能力 + 受管图片像素”，不持有密钥（沿用 `architecture.md:104` 的边界）。
- 不写临时明文文件。JSON 解析、base64、DPAPI 输入输出全在内存中完成；需要落盘的只有最终 DPAPI 密文。
- 不开网络：导入路径中禁止调用 `reqwest`/`net.fetch`/模型测试；导入成功不等于“已验证可用”，不要顺手请求 provider。

## 6. 详细设计

### 6.1 只读与输入校验

- 只使用读打开（`File::open` + `read_to_end`），不创建目录、不写锁文件、不修改 mtime。
- 文件大小上限：`models.json` ≤ 1 MiB、`voice-keys.json` ≤ 64 KiB、`settings.json` ≤ 256 KiB；超过即失败，避免恶意大文件拖垮内存。
- 严格 schema：
  - `models.json`：只接受 `version === 1`；`profiles` ≤ 40；字段约束沿用 `packages/contracts/models.ts:6-13`（`name` ≤ 60、`baseUrl` 必须是 http/https 且 ≤ 500、`model` ≤ 160、`contextWindow` 在 8192..上限、`maxTokens` 在 256..上限）。未知字段忽略但记录计数（不记录值）。
  - `voice-keys.json`：只接受 `asr`/`tts` 两个字符串字段，base64 长度上限 16 KiB/个。
  - 拒绝 symlink/reparse point：选中目录后对其中的目标文件做 `metadata` 检查，不跟随 junction；文件必须在选中根目录内（规范化后前缀校验）。
- 不解析之外的内容：不要“顺手”读取 `settings.json` 里的其它字段来做展示。
- 快照一致性：先读文件元数据（大小、mtime）→ 读内容 → 再核对元数据；变化则整次导入失败（“原版目录正在被修改，请关闭原版后重试”），避免读到半写文件。

### 6.2 DPAPI 解密（后续批次实现，本批不写）

接口草图（不是实现）：

```rust
/// 只在导入线程内使用；不实现 Debug/Display/Clone/Serialize。
pub struct SecretBytes(/* zeroize::Zeroizing<Vec<u8>> */);

impl SecretBytes {
    pub fn from_base64(text: &str, max_bytes: usize) -> Result<Self, ImportError>;
    pub fn len(&self) -> usize;
}

pub trait UpstreamSecretCodec {
    /// Electron safeStorage 兼容：DPAPI 当前用户作用域，无附加 entropy。
    fn unprotect(&self, sealed: &[u8]) -> Result<SecretBytes, ImportError>;
    /// 新栈自己的存储格式；可带 app entropy / 版本前缀。
    fn protect(&self, plaintext: &SecretBytes) -> Result<Vec<u8>, ImportError>;
}
```

- 调用 `CryptUnprotectData` 时设置 `CRYPTPROTECT_UI_FORBIDDEN`，禁止任何系统 UI；不分配可执行内存；失败时只取 `GetLastError`/错误码，**不把密文或部分明文拼进错误消息**。
- `blob` 先 base64 解码；解码缓冲区与 DPAPI 输出都放进 `Zeroizing`；DPAPI 输出的 `LocalFree` 之后不得再引用。
- 校验明文：UTF-8、无控制字符（除首尾空白外）、长度 1..2000（模型）/1..4000（语音）；包含换行的密钥按失败处理（有些服务密钥是单行，避免把粘贴内容误存）。
- 如果 DPAPI 判断“不是当前用户/当前机器”的密文：返回 `ImportError::Undecryptable { entry }`，**不重试、不提权、不尝试其它用户配置**；UI 提示“此 Windows 用户/电脑无法解密，请在设置里重新填写”。

### 6.3 重新加密与存储格式

- 新栈的 `models.json` 沿用原版可读的结构（`version:1` + `profiles[*].secret`），但 `secret` 由新栈 DPAPI 生成；建议加一个明确的版本前缀（例如 `v2:` + base64），避免与 Electron 密文混淆；如果保持完全兼容，则必须记录“来源格式”与“加密实现版本”，防止未来静默误解密。
- 语音密钥存在新栈自己的 `voice-keys.json`（同样只存密文）；具体路径随 Rust 语音存储设计确定。
- 推荐使用 **app-specific entropy**（固定的、编译进二进制的 16–32 字节上下文，不放用户目录）重新加密，使“其它 Electron 应用拿 DPAPI 直接解”不可行；代价是导入后的密文只能由本应用解密，这正是我们想要的。
- 不在明文态做“合并/比较 key 内容”；合并只基于 profile `id` 和密文元数据。
- 写入采用“临时文件 + fsync + `ReplaceFileW`/原子 rename”；旧文件先备份为 `.bak`（只含密文）。任一步失败：删除临时文件、保留旧文件。

### 6.4 一次性语义

- 导入成功后在 Store 的 metadata/设置里写：`upstreamImport: { version: 1, at: ISO8601, sourceId: <sha256(目录规范路径 + 文件大小 + mtime) 前 16 hex>, counts: {...} }`。
- **不保存**原目录的密钥文件内容/散列以外的可逆信息；`sourceId` 只用于去重与审计。
- 同一 `sourceId` 再次导入：提示“已导入过，是否重新导入？”，默认取消；重新导入仍走失败关闭与覆盖策略。
- 成功后不再自动扫描；删除 `upstream-import.json` 不会让应用自动重新导入（入口永远需要用户点击）。

### 6.5 内存与进程卫生

- 导入完成后：`Zeroizing` 释放所有明文缓冲；base64 输入、UTF-8 `String`、JSON 中的 `secret` 字段都在同一作用域内清零。
- 禁止：`Debug` 打印导入结构、`anyhow` 链里带密钥、panic payload 携带明文、把明文放进 `egui` 的 `String`/`Widget`/`Snapshot`、跨线程 channel 传 `String`。
- 建议：导入线程设置 `VirtualLock` 尽力锁页（失败不致命）；关闭该线程的 WER 本地转储（进程级 `WerSetFlags` 或注册表策略需单独评审）；不生成 minidump。
- 残留风险：Windows 堆分配器、页文件、DPAPI 内部缓存可能短时保留明文副本；这是无法完全消除的，设计上只能缩小窗口并在文档里如实说明。不得声称“绝对不落盘”。

### 6.6 失败关闭（fail-closed）语义

| 失败 | 行为 |
| --- | --- |
| 选中目录缺 `models.json` 和 `voice-keys.json` | 整次失败，不写任何东西；提示“不是有效的原版数据目录” |
| JSON 损坏/版本不是 1/超限 | 整次失败；原目录不动 |
| 系统 DPAPI 不可用（例如非 Windows 或 API 失败） | 整次失败；提示“系统密钥保护不可用，未导入” |
| 某一条密文无法解密 | **整批不写**（默认策略），报告该条并提示重新填写；绝不“跳过失败条目、其余写入后显示成功” |
| 目标存储已存在同名 profile | 按用户选择：跳过（默认）或覆盖（保留原 revision+1）；不删除其他条目 |
| 写临时文件失败/磁盘满 | 删除临时文件，旧数据不变 |
| 导入线程 panic | 捕获并转成失败报告；不输出含明文的 panic 信息；不写半成品 |
| 用户取消/退出 | 作用域析构清零；不写任何部分结果 |

可配置策略：若产品决定允许“部分成功”，必须逐条显式确认、且失败条目不产生“已导入”标记；默认不这样做。

### 6.7 多用户 / 换机 / 备份限制

- DPAPI 密文与 Windows 用户 SID + 机器密钥绑定；同一台机器换用户、换机器、系统重装后不可解密。
- 导入界面要主动说明；错误信息固定为“此电脑/此用户无法解密原版保存的密钥，请重新填写”，不要提示“以管理员身份运行”或“修复密钥”——那会引导用户做危险操作。
- 不支持：`runas /user:`、计划任务以其他用户运行、从注册表 `Protect` 备份导入、Memory dump、模拟登录。所有这些都超出产品安全边界。
- 备份/迁移策略：用户应重新填写密钥；将来如有需要，做**显式的、用户口令保护的导出格式**（单独的、需评审的设计），不复用 DPAPI 密文做跨机迁移。

### 6.8 EDR / 杀软误报与代码签名

这个功能的行为（读取另一个应用的配置、调用 DPAPI、写加密后的凭据）与凭据窃取工具有相似的系统调用轮廓，容易触发 EDR/AV 启发式。设计上必须配合：

- **代码签名**：主程序、安装器/便携包引导程序用受信任证书签名（优先 EV），带 RFC 3161 时间戳；发布前验证签名链。未签名构建不启用该功能（编译期/运行时开关），避免开发版被误报后扩散。
- **用户可见、可取消**：只由设置页按钮触发，弹窗写清楚行为；不做开机自启/后台定时任务；不隐藏进程/窗口。
- **最小调用面**：一次导入只调用少量 DPAPI API；不遍历注册表、不枚举其它用户、不注入进程、不读浏览器 cookie/凭据库；不调用 PowerShell/WMI 做“辅助”。
- **不打包规避工具**：不使用 UPX/混淆/反调试；保持正常 PE 结构和版本信息；SBOM/构建可复现，便于厂商加白。
- **误报响应流程**：记录（不含敏感信息的）导入错误码 → 向 Defender/主流 EDR 厂商提交误报样本（签名后的 release 构建）→ 在 README/发布说明注明该功能会读取原版数据目录并调用 DPAPI；提供关闭该功能的配置（设置页可禁用导入入口）。
- **审计日志**：只记录 `scope=import`、`counts`、`errorCode`、`durationMs`、`sourceId` 前 8 位；不记录路径全名（可能含用户名）、不记录密文/baseUrl。
- **企业环境**：支持由管理员通过策略/注册表禁用导入（例如 `DisableUpstreamImport=1`），此时入口隐藏且不读文件。

### 6.9 威胁模型摘要

| 威胁 | 对策 |
| --- | --- |
| 恶意程序替换原版目录文件，诱导导入巨大/畸形 JSON（DoS） | 大小上限、严格 schema、条目上限、失败关闭 |
| 目录内符号链接指向敏感文件 | 不跟随 reparse point，规范化路径前缀校验 |
| 明文被日志/崩溃报告/临时文件捕获 | 禁止 Debug、零化、无临时明文、错误信息脱敏、关闭 minidump |
| 明文经 UI/渲染/剪贴板泄漏 | 导入在后台线程，UI 只收计数；不提供查看/复制 |
| 跨用户/跨机窃取密文后尝试解密 | DPAPI 天然失败；不提供绕过，错误提示固定 |
| 导入过程触发 EDR 误报 | 代码签名、用户触发、最小 API 面、误报提交流程 |
| 导入后新栈密文被其它应用复用 | 新栈 DPAPI 使用 app-specific entropy |
| 部分写入导致配置损坏 | 临时文件 + 原子替换 + 备份；全量校验后一次提交 |
| 用户误以为“导入=已验证模型可用” | 结果文案只陈述“已导入配置”，不自动联网测试 |

## 7. 验收与回归测试清单（后续实现批次）

### 7.1 单元测试（不启动 UI）

- [ ] base64 解码：正常、空、非法字符、超长、带换行；错误不包含输入内容。
- [ ] `models.json` schema：版本 1/非 1、profiles 0/40/41、超长字段、非 http(s) baseUrl、缺 `secret`、未知字段。
- [ ] `voice-keys.json` schema：缺字段、空串、超长、非字符串。
- [ ] DPAPI 往返（同一用户、同一机器）：加密 → 解密 → 重新加密 → 解密，明文逐字节相同。
- [ ] 损坏密文/截断 base64 → `Undecryptable`，不 panic、不重试、不把密文拼进错误。
- [ ] `SecretBytes` 的 `Debug`/`Display` 不可用（编译期断言或 `static_assert` 风格测试）；drop 后 canary 区域被清零。
- [ ] 全部失败路径下目标 Store 字节不变（用临时目录快照比对）。
- [ ] 成功路径：新栈密文 ≠ 原版密文；新栈密文用“原版无 entropy 的 DPAPI”无法解（若采用 app entropy）。
- [ ] 覆盖策略：默认跳过已存在 id；覆盖时 revision 递增；不删除其他条目。

### 7.2 集成与安全测试

- [ ] 用**当前用户**生成的原版测试配置（假密钥，不是真实 API Key）做端到端导入 → 重启 → 模型列表 `hasKey=true`，语音密钥可用（若该批次已实现语音在线服务）。
- [ ] 在另一个 Windows 用户/另一台机器上尝试导入同一份密文 → 明确失败，提示重新填写；不产生部分写入。
- [ ] 原版目录复制为只读/被占用/文件正在变化 → 失败关闭。
- [ ] 目录中含 junction/symlink 指向 `C:\Windows\...` → 拒绝。
- [ ] 断网（禁用网卡/防火墙）执行导入 → 成功且无任何出站连接（用 Process Monitor/WFP 审计）。
- [ ] 导入前后对 `data/` 做递归快照：原版目录零写入；新栈只新增/替换允许的文件。
- [ ] `strings`/日志/Windows 事件/临时目录扫描：测试密钥明文不出现。
- [ ] 进程命令行（WMI `Win32_Process.CommandLine`）不含密钥；环境变量不含密钥。
- [ ] 强制 panic/断电模拟：无明文临时文件；旧配置可回滚；导入标记不误置。
- [ ] 重复导入：第二次默认不自动执行；选择重新导入时提示明确。
- [ ] 企业禁用开关打开时：入口隐藏、文件零读取。

### 7.3 EDR / 发布验证

- [ ] 签名后的 release 构建在 Windows Defender 全盘/实时保护下跑完整导入，无隔离/无告警。
- [ ] 在至少一款主流 EDR（企业版）上复验；如触发，按 §6.8 提交流程处理并记录。
- [ ] SmartScreen 首次运行/下载包不出现“未知发布者”（签名 + 时间戳）。
- [ ] 发布说明和 README 增加“导入会读取原版 data 目录并调用 DPAPI”的说明与关闭方法。
- [ ] `cargo fmt --check`、`cargo check --release --all-targets`、`cargo build --release`；新增测试默认不 spawn、不联网。

## 8. 分阶段建议

| 阶段 | 内容 | 风险 |
| --- | --- | --- |
| P0（本批） | 只写本文档；不改代码、不读密钥 | 无 |
| P1 | 目录选择 + 结构预检 + 只显示计数（不解密、不写） | 低 |
| P2 | DPAPI 解密 + 重新加密 + 全量失败关闭 + 单元/同机集成测试 | 中（核心安全） |
| P3 | 语音密钥 + 设置导入 + 一次性标记 + 多用户/换机回归 | 中 |
| P4 | EDR/签名/企业禁用开关 + 发布说明 | 中 |

P2 之前先做一次**真实密文 spike**：用当前用户的原版 `models.json.secret` 验证无 entropy 的 `CryptUnprotectData` 能否解开（预期可以）。spike 只能使用假密钥，不读取真实用户密钥；结论写回本文档后再进入实现。

## 9. 未决问题

1. 新栈模型存储是否与 Electron `models.json` 完全同构，还是加 `v2:` 前缀？影响回滚与兼容性，需要在 P2 前定稿。
2. app-specific entropy 的固定上下文如何管理（编译期常量 + 版本号）？升级/轮换策略？
3. 是否允许导入 `tuling/settings.json` 的非密钥设置（语音端点、音色、唤醒词）？建议单独开关。
4. 覆盖策略默认“跳过”是否足够？是否需要按 profile 逐条勾选？
5. 是否在导入后提供“测试连接”按钮？建议不做自动测试，避免把密钥发给 provider；若做，必须再次显式同意并使用用户已配置端点。
6. 企业禁用开关的落地位置（注册表策略 vs `config/` 文件）与文档化范围。

---

**再次强调：本批只交付这份设计。没有新增 DPAPI 读取实现，也没有改动任何存储格式。**

## 补充边界（复审 P2）

1. **同用户/管理员边界**：DPAPI 是用户范围保护；同一 Windows 用户下的其它进程、以及管理员，本就能读取该用户可解密的数据。导入流程的"同意"只约束本应用行为，不构成对其他进程的隔离保证，需在提示文案中写明。
2. **SMB/便携盘**：数据目录位于网络共享时，`fsync`/原子 rename 语义依赖服务端实现；导入应采用"先写临时文件→校验→rename"，失败保留原文件，不静默覆盖，并在共享盘不可写时明确报错。
3. **上游 safeStorage 格式**：设计假设为"Windows DPAPI + 无额外 entropy 的 base64 密文"；实现前需核对上游 Electron 版本的 `safeStorage` 格式、encryption scheme（DPAPI/AES-GCM）与 entropy 参数，版本不匹配时拒绝并提示手工配置。
4. **多实例竞争**：原版应用与本应用可能同时写同一配置文件；导入只读快照 + 元数据比对，检测到变更时提示重试，不强行覆盖；需要时可用独占文件锁。
5. **实现状态**：本批只有设计，没有代码；0.1.7 不包含"从原版导入 API Key"功能。
