# 架构决定

2026-10-22 桌面猜拳：RpsGame维护临时回合、独立随机出拳和单次结算；复用唯一EventCoordinator的game会话（零动作、不锁鼠标、认证pipe），分别附着全屏视频和小型操作子窗口。DesktopPlayback暂挂日常时钟，结束恢复原暂停/音量，列表不变。七条模板通过固定白名单too-rps本地协议读取，不入素材库或91段装扮目录。见contracts/rps-game-v1.md。

2026-10-10：13套四枪媒体继续走内置ZIP目录、现有素材归属/桌面应用/互动池。两条替换使用wardrobe-superres-20261010-v1的精确旧哈希迁移；兼容学院720/2K两个已知来源及衬衣历史清单与产品ID不同的显式sourceId。仍只升级原发布首版引用的sample视频，保留素材ID和不可变恢复指针，不重导入已编辑作品。其余11包映射独立作品/媒体/轨道/动作/片段/关联ID，并复制修正后的衬衣全部编排。来源及哈希记录于resources/builtin-events/wardrobe-superres-20261010-provenance.json。

2026-10-08：图零零日常改为整套预加载的持久 Lively WebView2 页面。DesktopPlayback 传本次拟提交的 mode/state，Application 按实际目标及归属生成当前组，LivelyBackend 根据文件/布局/几何/fit 身份判断暖切换并控制 loading 边界；暖切换不关闭/重建播放器。OutfitPlayer 的临时私有 loopback 服务仅提供编号媒体（含 range）、SSE 状态与版本化解码回执，逐屏确认全部媒体与当前选择。页面保留首帧画布到实际视频帧交接，处理后台暂停导致的 seek 延后；无轮播计时器，暂停非当前片段，复制只一处音频。退出可取消准备，关闭临时流/项目并清除引擎临时布局。普通壁纸仍用原 Lively 媒体 CLI；互动仍由 EventCoordinator/SequenceVideo。无数据库迁移。见 contracts/desktop-loading-v1.md。

2026-10-08：五套新图沿用静态资产入口，Three人物平面按实际图片比例计算宽度而保留高度/脚部锚点；alpha测量重新生成装饰避让数据。学院服三视频以独立TooDesktop v2演出包进入现有内置安装链路，先复制精确修正主屏坐标的衬衣模板再映射全部身份，只替换真实媒体/预览/名称。character-catalog声明academy-v1的三组日常名称/作品ID，既有归属、应用桌面和互动池流程复用；旧目录初始化后仅补充新增素材成员，不更换用户列表或归属。日常显示名称从各装扮元数据解析，取消仅衬衣的写死标签。

2026-10-08：DesktopLoadingPort 是主进程展示依赖，Application/EventCoordinator 在既有播放边界申请和释放；DesktopLoadingController 管理多屏、可取消、引用计数的原生桌面 cover。SequenceVideo 仍拥有唯一媒体时钟，waiting 回执经所属 overlay/current session 进入相同 cover owner。原生 attach-desktop-loading 认证窗口归属，SHELLDLL_DefView 图标上方、非顶置、物理窗口和客户区一致；不修改数据或系统图标可见性。见 contracts/desktop-loading-v1.md。

2026-10-08：新增严格typed命令desktop.outfit.apply，renderer仅提交冻结的outfitId和单屏ID/全部复制目标。DesktopPlayback在既有exclusive边界内按Store当前资产、发布与显式归属解析全部日常，验证列表容量/每项媒体/显示器后替换所选图零零列表并启用顺序、duration接播，复用既有applySettings→LivelyBackend路径。成功后单次持久提交，失败复用原桌面回滚和诊断；不新增播放器/存储/数据库迁移。屏幕草案留在DesktopLibrary，衣橱浏览仍用outfit.select，互动触发未改变。

2026-09-30后续：衣橱/本套内容改为同一固定侧栏，面板和查询仍是renderer展示状态；DesktopLibrary的已选内容从完整候选集合解析，不随搜索结果变化而隐式重选。DesktopPlayer承接图零零屏幕设置与共享播放选项，继续调用原typed命令和WallpaperPlacement；无新增播放器、状态存储或数据迁移。舞台仅改变视口和侧栏预留宽度，运动/资源生命周期不变。见plans/character-focus-2026-09-30.md。

2026-09-30：沉浸衣橱B的抽屉开合、内容弹窗和运动状态均在renderer，沿用既有typed播放/收藏/内容归属接口，无数据迁移。wardrobe-style提供60套服装的配色/纹样元数据，Three适配器复用单张纹样画布，颜色来自共享主题token；WardrobeMotion统一驱动抽屉平移、加权呼吸和原回转。可见聚焦待机最多30fps，弹窗、失焦、隐藏、减少动态效果和卸载停帧。见plans/character-immersive-b-2026-09-30.md。

2026-09-29追加：衣橱扩充为60套，稳定ID与三个独立透明资产的目录结构不变；collection-v1和collection-v2统一解析为构建资源。图库固定3×3、每页9项，页码/筛选仅属展示状态。舞台只预载当前及相邻两套姿态/装饰，避免一次解码整个目录；分页中的封面按可见项加载。保留WardrobeMotion与DesktopPlayback的边界，无数据库迁移。见plans/character-wardrobe-60-2026-09-29.md。

2026-09-29：十二套装扮以character-catalog稳定ID声明cover/portrait/decor，renderer的character-art仅解析随构建打包的展示URL。CharacterStage与纯WardrobeMotion分离，RAF直接更新空间变换，交换静态图片时才更新React状态；换装、鼠标轻视差和重播均不调用桌面播放器。用户原有内容归属与播放契约不变。参考docs/plans/character-wardrobe-motion-2026-09-29.md。

2026-09-27：衣橱收藏通过 desktop.outfit.favorite 写入 DesktopState.favoriteOutfitIds，沿用 Store 元数据持久化与统一命令校验；旧数据缺字段默认空列表。系列为开发者目录元数据；搜索、筛选、页码和密度仅为 renderer 浏览状态，不接管播放器。

2026-09-23 / 0.32.0：DesktopPlayback 统一接管两套桌面、原 wallpaper.* 与 event.trigger，串行切换、独立持久化、失败回滚、单调度器接播。下层仍为 LivelyBackend 与 EventCoordinator。详见 [独立桌面契约](contracts/desktop-modes-v1.md)。

0.31.1：图标/力场增加coordinateSpace字段，packages/events/coordinates.ts统一转换主屏归一化坐标与Shell虚拟桌面物理坐标。预览/正式场景共享编译入口，编辑器范围框使用同一坐标基准。默认包原始动作通过builtin-coordinates.ts精确匹配修正，Store以事务迁移并保存原始数据。见contracts/event-coordinates-v1.md。

0.31.0新增packages/events/builtin.ts，按resources/builtin-events/catalog.json初始化默认演出。复用EventPackageService的完整ZIP校验、探测和ID重映射，Store在同一导入事务内记录安装标记；更新只补齐未安装项，不覆盖用户修改。旧样例精确识别后归档清理，媒体保持以兼容其他引用。启动错误进入共享诊断/运行状态；发布前与最终包校验内置ZIP哈希。见contracts/builtin-events-v1.md。

0.30.0 增加 qwen-iq4.ts 受管部署描述；既有 llama 安装/服务/运行器接收模型配置，复用资源、取消和诊断逻辑。新增独立 IQ4 身份、目录及 11437 端口，预算仍为 128K/32K，Pi 压缩不换模型。见 contracts/qwen-iq4-v1.md。

0.29.0 新增受管 FlashNextService / FlashNextInstallation / FlashNextRuntime，沿用 ModelRouter 与 InferenceResources，保留原 Ollama 27B / H3 链路。模型身份与预算独立，状态进入 localAIModels，安装命令携带 modelId。见 contracts/flash-next-v1.md。

0.28.0新增独立force-field动作与field轨道。packages/events/force-fields.ts编译空间区域和方向，rigid-scene.ts在共用固定步接触世界叠加场力；EventCoordinator获取真实桌面并将场开始翻译成已有原生图标合成标记。ForceFieldGuide仅在编辑器呈现，不进入正式媒体surface。完整契约见 contracts/icon-force-fields-v1.md。

0.27.0 supersedes the historical 30-second event limits below: editor/contracts/native accept finite script lengths without a fixed duration cap. The independent guardian reads the saved duration and retains a 3-second stale-pulse recovery boundary after startup. Shared icon animation uses a deterministic Matter.js world at 120Hz with scaled coordinates, actual contacts, dormant-body collision wake and supported rest. See contracts/icon-physics-v2.md.

0.26.0将视频编辑集中到packages/events/video-editing.ts纯事务层：插入/删除/裁剪/换序/分割/替换、源帧动作关联、锁定和冲突验证、内容结束推导一次提交。videoFrameAt统一普通播放帧与停留帧，SequenceVideo在加载/seek暂停全局时间，在空档/停帧继续单调计时。actionLinks仅供编辑并由主进程验证编译时间，原生仍消费绝对动作；ZIP导入重映射所有关联身份。videoEditing为可选字段，无数据库迁移，旧版本读取不改写。

0.25.0新增可选videoClips契约和packages/events/video.ts纯时间映射，旧assetId单视频由只读兼容适配器解释。EditorLibrary负责素材选择/追加，VideoTrack负责片段手势，VideoInspector负责源入点与编排；SequenceVideo作为预览和生产overlay共用的单解码器/全局时钟控制器，加载/seek暂停时间、黑场连续计时。主进程获取并校验所有媒体引用，EventCoordinator继续拥有唯一原生会话。ZIP v2扩展为去重媒体数组，Store分阶段探测后原子提交；无SQLite结构迁移。详见 contracts/event-video-v1.md。

0.24.0新增 EventPackageService（packages/events/archive.ts）：Application持有单实例与取消状态，Electron适配原生文件对话框及真实媒体探测，React只提交作品ID和版本来源。主进程使用yazl/yauzl有界流式处理ZIP，严格校验清单与资源；Store将新素材、草稿和可选发布版本放入同一事务，失败由素材导入层清理文件。没有数据库迁移，不调用EventCoordinator演出。作品库与新建/最近编辑导航独立为event-library.tsx，Editor通过导航守卫刷新自动保存后切换。见 contracts/event-package-v1.md。

0.21.1窗口动画：event_clock负责可中断的60Hz高精度原生帧时钟、最多100ms的媒体样本外推；离散动作仍只由已确认媒体进度驱动。event_window负责直接平移、尺寸约束和精确落位；window_visual在缩放期间持有原生DWM实时表示，暂将唯一拥有的Explorer移出虚拟屏幕，避免逐帧触发Explorer重排。表示层在源窗口原Z序，不置顶、不激活；取消/崩溃通过原有所有权日志清理源窗口，成功在源窗口落位后才提交completed。详见 contracts/event-window-v1.md。

0.20.0新增演出专用Explorer窗口。窗口动作经契约、EventCoordinator完整传入Rust，原生Session按媒体时间插值；预览由packages/events/window-preview.ts确定性计算。窗口只在演出准备阶段创建，唯一暂存目录+新HWND+PID+窗口属性标记共同限定所有权，恢复日志在导航与显示前写入。带窗口准备的守护上限46秒（含最多8秒发现窗口），无窗口的既有34秒上限不变；演出仍最多30秒。见 contracts/event-window-v1.md。

0.19.0新增BrowserPort与Electron AssistantBrowser，主进程持有隔离的WebContentsView和有界操作，在聊天右侧嵌入浏览区。AgentService通过类型化browser_open/read/action创建真实回执，文件成果可运行HTML；静态预览由受限loopback服务提供，代码/命令继续使用Pi公开工具。网页不加载应用preload，不取得Node或主界面IPC。见[网页与编程契约](contracts/assistant-browser-v1.md)。

0.18.0 扩展 Pi 公开 SDK 的文件/命令工具、资源加载、会话树、导入导出和扩展交互。主进程继续冻结模型与工作区；Pi 工具经回执 IPC 调用原版工具实现。启用 shell 后可执行本机程序和联网，它不是文件路径沙箱；只读工作区禁用 write/edit/shell/扩展。内置 npm 12.0.2 随独立 Agent 载荷部署，缓存和 Pi 配置保存在软件数据目录。功能与边界见 [Pi 能力契约](contracts/assistant-pi-v1.md)。


0.17.0新增WorkspaceService：跨会话托管/关联目录、长期要求、只读/读写、路径校验、分页搜索、文件版本检查与修改备份。AgentStore schema3仅新增工作区元数据和会话归属，旧AssistantFiles与Pi正文保持原位置；任务保存主进程解析后的范围。React通过助手设置与文件侧栏调用类型化命令，不持有任意路径授权。详见 [工作区契约](contracts/assistant-workspaces-v1.md)。

0.16.0 助手采用主进程 ModelRouter：内置 Qwen → LocalAIService；其他本机接口 → InferenceResources + Ollama / OpenAI 兼容适配器；明确选择的远程接口 → 相同协议适配器。React只提交配置和选择，Pi只收到模型能力与受管图片像素，密钥由主进程使用 Windows safeStorage 加密保存。所有对话与压缩请求沿用任务冻结的模型ID和配置版本，不自动回退。详见 [模型接入契约](contracts/assistant-models-v1.md)。

0.14.0 增加助手通用任务基础，见 [任务契约 v2](contracts/assistant-task-v2.md)。AgentService拥有持久提问、待发送队列和纠正回执，AssistantFiles拥有每会话资料与不可覆盖的成果版本；PDF在Worker中解析。React只投影状态与提交类型化命令，Pi继续独占已发送会话正文。待发送队列不是第二份聊天历史。

2026-09-07：助手首版采用 Pi 公开 SDK，已接通本地对话与桌面工具。具体协议见 [助手 v1](contracts/assistant-v1.md)，后续提醒、扩展和桌宠按 Pi 助手方案 继续实施。

0.13.0 增加有版本的工具结果联合和 React ToolViewRegistry。卡片直接操作仍由 AgentService 记录、验证与执行，经 Pi 公开自定义消息入口同步到下一轮上下文；界面只投影持久回执和真实业务状态，不另建调度器或从模型文字推断控件数据。

采用模块化核心、契约优先、事件状态机。UI 使用 React 状态与组件模型，业务不存放在组件中。

0.11.0 接入共用 LocalAIService（Qwen3.8 文字 / 视觉理解）和 InferenceResources。GenerationService 在 H3 之前自动调用 H3IntentPreparer，保留原始输入，单独保存内部执行描述。其他模块复用该服务；GPU 切换时等待上一方的受管进程退出。细节、安装路径和用户无感约束见 [共用本地 AI 服务](contracts/local-ai-v1.md)。0.12.0 的助手 UI / 工具循环也复用此服务。

0.8.0 增加本地媒体派生端口：renderer 发送严格的资产 ID 与编辑参数，Application 调用 MediaEditPort。主进程持有唯一活动操作、取消信号与临时文件；隔离的隐藏 renderer 只解码 / 编码该素材，经 Store 再次验证后原子导入，退出前等待清理。图片为 PNG，短片段为随包 Chromium 输出的 WebM，不依赖外部 FFmpeg。生成任务的解析输入和包版本写入 GenerationJob，界面草稿、显示版本与真实执行快照分离，SQLite schema 4 接受旧数据并拒绝旧程序反向写新版数据。

壁纸播放与桌面事件是确定性的媒体/系统能力。AI 生成媒体或提出调用请求；事件时序和恢复不依赖模型临时输出。

```mermaid
flowchart TD
  UI[React 管理界面] --> IPC[类型化 Preload / IPC]
  Pet[独立二维桌宠窗口] --> IPC
  IPC --> Core[Electron 主进程 / 模块化核心]
  Ext[本机扩展接口] --> Core
  Core --> DB[(SQLite / 资产文件)]
  Core --> Wallpaper[WallpaperService]
  Wallpaper --> Lively[Lively 普通壁纸]
  Wallpaper --> Events[EventCoordinator]
  Events --> Native[Rust 原生桌面运行器]
  Core --> Agent[AgentService / Pi Node Host]
  Agent --> Router[ModelRouter / 冻结模型选择]
  Router --> AI[LocalAIService / InferenceResources]
  Router --> External[用户配置的本机或远程接口]
  AI --> Model[受管 Ollama / 本地 Qwen3.8]
  Core --> Gen[ComfyUI / H3]
```

图中的助手桌面工具与本地生成已有实现，独立桌宠、提醒和第三方扩展仍待后续阶段。是否接通以各模块的契约和验收记录为准。

- Electron 主进程：产品配置、窗口与进程生命周期、公共 IPC、用户素材索引。主窗口采用原生 titleBarOverlay，页面标题和命令复用一个 React Portal 窗口栏；主题色只由主界面通过校验过的 windowChrome 方法同步到原生按钮，媒体窗口不能调用它。
- Windows 发行：electron-builder 生成 x64 免安装 ZIP。Lively 是依赖框架的 .NET 9 应用，发行包同时携带锁定的 x64 .NET 基础运行时与 Windows Desktop Runtime；主进程通过 `DOTNET_ROOT_X64` 将 apphost 固定到包内路径。打包时写入 HTTPS 清单地址；自有更新控制器校验严格清单、字节数和 SHA-256，解压到 `data/updates`。退出恢复完成后，复制到 `data` 的原生帮助程序先备份再切换根目录中 `data` 以外的程序载荷，失败回滚并重启旧版。
- packages/contracts：Zod 请求/响应与状态定义；所有 UI 和扩展共用。
- packages/core/application.ts：素材应用、播放状态、多屏布局、画面适配、轮播与统一命令入口；packages/integrations/lively.ts 接收解析后的壁纸计划并映射为 Lively 的 per/duplicate/span、屏幕序号和 scaler 命令。
- packages/core/diagnostics.ts：统一追加、轮换和脱敏诊断；生成可复制报告时合并当前状态与最新 Lively 日志。渲染器不能读取日志文件或直接访问系统剪贴板。
- packages/events：排队、取消、演出时间线、恢复；Windows 原生进程是输入接管的唯一所有者。
- packages/agent：受管 Node 中的 Pi 公开会话 SDK；父子 IPC 桥接共用模型和受控核心工具。Pi 保存会话正文，AgentService 保存索引与执行账本。每次模型请求单独获取 / 释放资源，工具执行期间不持有 Qwen 租约。
- packages/integrations：Ollama、ComfyUI、Lively 探测和任务适配。
- packages/pet：PixiJS 渲染，形象与壁纸独立。
- native/desktop-runtime：Rust + windows-rs；有界事件和原生 watchdog。

进程通信使用带版本和请求 ID 的类型化消息。受管模型端点只允许本机环回地址，运行器禁用云功能；生成工作流不得引入远程 AI 推理。助手可通过 ModelRouter 使用用户显式配置的远程服务；扩展不能自行切换端点或取得密钥。本机接口标签要求环回地址，但不保证第三方服务本身不会转发云端。

UI 的纯视觉事件预览应清楚标识，不执行真实桌面动作。正式事件要求原生运行时就绪，不以网页遮罩假冒系统输入接管。

正式演出窗口使用非置顶子窗口，挂载至 Windows 的 WorkerW 壁纸宿主，位于图标与普通应用窗口下面。原生端按显示器完整像素边界定位，不能使用扣除任务栏的工作区。准备顺序为原生挂载→Electron showInactive 同步 Chromium 可见性→再次原生挂载校正物理坐标→开始媒体和原生动作。仅调用原生 ShowWindow 会导致内部截图可见但真实桌面没有呈现；单独调用 showInactive 又会使用旧顶层坐标，必须成对处理。所有显示动作发生在已经挂到桌面以后，绝不切回顶层或置顶。挂载失败则终止准备，结束时只销毁自己的媒体窗口，保留已有壁纸宿主与播放器。

应用数据使用 SQLite 和文件。资源导入复制到应用资产目录，索引使用资产 ID；避免把任意文件路径直接暴露给渲染进程。Ollama 与 TooDesktop 使用独立目录。Lively 2.2.1.0 的公开 CLI 没有数据目录参数；免安装包运行前临时保留固定 `%LOCALAPPDATA%` 入口中的独立配置，再建立受控目录联接，使 TooDesktop 配置落在 `data/lively`，引擎关闭后删除联接并原样恢复独立配置。交换记录支持下一次启动恢复被中断的交换；其他目标的联接仍返回冲突。开发版继续使用已显式归属的原配置。

## 数据所有权

| 状态 | 唯一所有者 | 其他模块如何访问 |
| --- | --- | --- |
| 资产、普通壁纸选择、轮播、音量、桌宠皮肤 | 产品核心 / SQLite | 类型化查询与命令 |
| 当前事件与恢复上下文 | EventCoordinator + 原生运行器 | 状态订阅、触发、取消 |
| 会话正文 / 上下文压缩 | Pi SessionManager | 父子 IPC 投影到 GUI，原始记录不双写 |
| 会话元信息 / 任务 / 工具执行账本 | AgentService / 独立 SQLite | 类型化助手命令与单调序号事件；重启不自动重放 |
| 提醒调度 | 后续 ReminderService | 尚未实现，不由 renderer 建立私有计时器 |
| 模型权重与载入状态 | Ollama / ComfyUI | 运行器 API；核心决定资源租约 |
| 用户窗口与图标原始状态 | Windows；原生运行器持有临时快照 | 不复制到 React 状态作为恢复依据 |

数据库写入使用事务，资产复制失败不创建有效素材，应用失败不覆盖最后成功配置。升级数据结构使用显式 schema version；不靠删除用户数据库解决迁移问题。

开发态数据位于工程 `.data`；免安装版数据位于 `TooDesktop.exe` 同级的 `data`。Electron `userData` 也指向 `data/electron`，不在用户配置目录另存持久状态。更新包不得包含 `data`，原生更新器移动根目录其他顶层项时显式跳过它。打包态从 `process.resourcesPath` 解析 Lively、原生运行器、品牌和样例，不从源码目录或编译目标目录取文件。

## 进程与故障

- Electron 主进程管理窗口、托盘、运行器和单实例。关闭管理窗口可以继续运行壁纸；退出动作必须有完整清理。
- Renderer 开启 contextIsolation 与 sandbox，不启用 nodeIntegration。只暴露应用需要的 preload 方法，不暴露通用 ipcRenderer。
- 正式演出和测试都以普通权限启动原生进程，不再使用 RunAs/UAC 或 BlockInput。输入钩子由独立线程持有。按2026-09-09最新需求，正式演出独占鼠标，只放行本次会话标记的注入；用户和其他来源的移动、按键、滚轮被抑制。Ctrl+Alt+Esc始终可结束演出，底部独立提示窗不抢焦点且鼠标穿透。录制仅操作预览DOM；协议、60Hz播放和崩溃释放详见 contracts/event-mouse-v1.md。
- 连接支持标准输入和一次性随机命名管道，管道校验服务端 PID 与令牌，采用重叠 I/O。不接受 Shell 或任意文件操作。
- 原生进程独立维护演出截止与心跳。主进程崩溃时仍须恢复临时状态；取消一个未启动的会话也会明确返回恢复完成，不伪报恢复超时。
- 原生演出还启动独立守护进程，先写入将要修改的状态日志，再修改 Windows。原生进程被终止时，守护进程恢复日志中的状态；父进程无响应的最后截止为 34 秒。正常事件上限 30 秒，常规超时余量 1 秒。主进程收到恢复确认、状态日志完成清理后才释放执行权。
- 输入接管前要求守护进程取得父进程句柄并完成就绪握手。握手失败不开始演出。事件过程中检查桌面窗口的句柄和所属进程；桌面重建时终止事件，不再操作旧句柄。
- 每次演出有独立取消信号与恢复 Promise。媒体准备响应取消并销毁隐藏窗口；迟到的媒体和原生回调只能作用于所属演出；重复取消等待相同的恢复过程。
- Lively 通过其公开 CLI 独立运行，壁纸参数使用参数数组。不得假定 CLI 返回就代表画面已显示，须结合实际后端状态或验证证据。
- 启动 Lively 前检查包内 `hostfxr`、`Microsoft.NETCore.App` 与 `Microsoft.WindowsDesktop.App` 三部分。所有 Lively 启动和 CLI 子进程使用同一包内运行时；12 秒只用于等待已经进入托管代码的通信服务，不能用延长等待掩盖依赖缺失。
- LivelyBackend 的 ensure/close 管理完整引擎生命周期。启动前在引擎停止状态下设置 SysTrayIcon=false、Startup=false、IsFirstRun=false，保留其他设置与首次迁移备份；重复并发启动共用 Promise。以 gRPC 命名管道出现作为启动就绪，使用公开 CLI 关闭界面和独立开机启动。停止壁纸保留引擎，退出产品使用 --shutdown true 并等待实际进程退出；退出失败写入日志。关闭产品窗口仍驻留自己的托盘。
- 当前是原版引擎的后台配置，不是删去上游 UI 的定制二进制。Windows 任务管理器保持可见，用户主动启动原版 UI 仍可访问；产品没有通向该 UI 的日常入口。不要通过删除 UI 文件制造缺文件弹窗。
- Pi 由锁定 Node 24.19.0 的真实进程运行，不能把 Electron process.execPath 当成 Node；配置位于产品 data/assistant，与用户已有安装隔离。基础包携带独立助手依赖树，拒绝开发目录联接。
- 运行器启动失败显示具体故障。只重启本产品持有的进程，不自动杀死占用同一端口的其他程序。
- 主进程为每次会话、后台组件初始化、壁纸应用、事件失败、渲染器崩溃和未处理异常写入 `data/logs/too-desktop.log`。日志按 2 MiB 轮换一代；“复制诊断信息”生成 `diagnostic-latest.txt`，通过主进程写入剪贴板。报告不包含素材内容、访问令牌、本地 API 凭据或真实用户目录。Lively 启动记录挂载配置、发现/启动进程、等待 gRPC 和隐藏 UI 等阶段，方便区分“进程未启动”与“进程存在但接口超时”。

## 一次事件的路径

用户或扩展发出触发请求后，核心验证事件和素材、锁定执行权、暂停轮播并准备媒体。媒体就绪后，原生进程保存要改变的桌面状态，并启动有硬截止时间的演出。媒体完成后持久化 completed 成功标记，清理临时合成层与输入保护，保留剧本最后的窗口位置/显隐/最小化状态，不抢焦点。演出新建且未关闭的此电脑解除所有权后保留。取消、超时或进程故障进入回滚；守护进程读取成功标记，成功后即使进程退出也不回滚窗口。清理确认后才释放执行权并恢复普通壁纸调度。

擦图标效果使用合成与图标可见性控制，不操作真实桌面文件。事件播放窗口不能自行取得任意 Windows 操作权限。

图标动画通过 Shell COM 的 IFolderView2 读取位置，组合绝对 PIDL 后使用 IShellItemImageFactory 提取实际图标；PNG 只在本地内存传递。原生端同时枚举显示器完整边界与工作区边界，供落地模式避开任务栏。packages/events/animation.ts 是预览与正式合成共用的确定性场景模型；`createIconScenePlayer` 先把动作编译为每个图标实体的状态转换链，动作发生时依据实体的当前位置与透明度选择目标，并在相邻帧之间增量推进落地物理。离场实体不进入后续选择，运动中和落地实体从当前姿态衔接新动作，`show-icons` 才产生回到原位的重置转换。`settleAtBottom` 开启时以种子计算初始动量、旋转、回弹和简单堆叠，关闭时沿用离开画面的行为。首次掉落后隐藏原图标列表，并在 WorkerW 媒体子窗口中合成图标；后续显隐作用于合成层。图标节点只创建一次，每帧仅直接更新 transform/opacity，不让媒体时钟驱动 React 组件树，也不从主进程强制整窗重绘。副屏区域保持透明，视频仍在主屏。媒体时钟使用独立定时器，不能依赖遮挡后可能停止的 requestAnimationFrame。性能设计与 500 图标门槛见 `evidence/icon-performance-2026-09-04.md`。

SQLite schema 2 接受旧 schema 1 数据并只升级元信息，不重写既有发布快照。时间线新增字段由严格动作联合类型验证；真实图标数量导致的级联总时长在准备阶段再次验证。

编辑器插入与示例位于 `packages/events/editing.ts`，稳定轨道、一次旧草稿分配、像素阈值吸附和执行时刻实体查询位于 `packages/events/timeline.ts`；动画仍由共享场景模型计算。React 管理选择、播放头和有界撤销历史，自动保存串行写入同一草稿，发布等待已有保存完成。本地 `too-asset` 协议提供标准字节范围响应，使 Chromium 可以直接 seek 到任意可解码帧；所有播放头入口即时更新图标预览并在媒体 seek 完成时校正到最新目标。编辑状态、草稿和发布版本分开，临时 `revealDesktop` 只修改执行副本。UI 不直接访问数据库或执行 Windows 动作。

## 前端主题与工作区

`renderer/src/app.tsx` 管理导航与壁纸/演出库，`editor.tsx` 管理剪辑工作台；`main.tsx` 保留媒体入口。`appearance.ts` 是主工作区主题偏好的唯一所有者，支持 system/light/dark，监听系统主题并在 renderer localStorage 持久化。主题不是业务配置，不改变数据库、演出副本或媒体运行时。

`themes.css` 集中定义品牌常量、浅深色语义变量及固定深色预览区域。`style.css` / `editor.css` 仅使用变量；`media.css` 独立保持真实桌面合成色彩。构建前 `scripts/check-ui.mjs` 检查颜色、变量和直角规则。组件样式与交互准则见 `frontend-design.md`。

Studio v6 由 `studio.css` 统一外壳槽位、字体与密度。一级导航为桌面壁纸、演出编辑、AI 创作；任务中心和设置/诊断为侧边弹层。`ui/select.tsx` 包装 Chromium 原生可定制下拉，保留浏览器值与键盘语义；`ui/dialog.tsx` 负责通用弹层焦点管理。没有替换 Electron/React 技术栈或增加第二套 UI 依赖。

`generation-workspace.tsx` 将 React Flow 的节点/边投影到契约 `GenerationProject`，页面切换保留会话状态和视口，`use-generation-project.ts` 串行自动保存，切换项目及提交生成前等待保存。撤销历史只保留当前项目最近 50 次操作，不写入数据库；模型安装与运行包选择由 `generation-runtime.tsx` 显示在系统侧栏。普通渲染器不访问文件或数据库。

`packages/generation/graph.ts` 维护连接合法性、目标输入位置分配和变体复制；素材只定义图片 / 视频 / 音频，首尾帧用途属于生成任务的引用边。旧节点用途只在读取已有连接时兼容，新连线和历史恢复都写边，不修改共享素材。循环、重复引用与非法目标在 UI 和编译端拒绝。生成节点兼容可选的内联 prompt，旧文字节点与 output 节点无需迁移。下游生成引用在主进程提交时解析到同项目上游最近成功素材的 ID，再送入原有任务队列；复制节点不复制任务与输出，也不触发推理。

## GPU 协调（后续生成阶段）

核心为语言推理和视频生成维护单一资源租约。H3 任务先等待已有语言请求完成，要求 Ollama 卸载并核实状态，再开始生成。期间新的语言请求进入明确的等待状态；用户取消生成后执行同样的清理和资源释放。不能为了让两个模型同时工作而静默切换到云端。

## H3 创作画布与可插拔 ComfyUI

画布保存 `GenerationProject` 的语义节点和连线，经 `compileH3Project` 校验后生成与 ComfyUI 无关的 H3 请求。`GenerationService` 是任务、取消、持久化、结果入库和诊断的唯一所有者；渲染器只发送类型化命令。`GenerationBackend` 隔离运行实现，当前实现为受管 `ComfyUIGenerationBackend`。

ComfyUI 不属于基础应用载荷。`data/generation/engines` 保存可替换的 ComfyUI/Python/节点引擎包，`data/generation/packages` 保存轻量工作流包，`data/generation/models` 保存多个包共用的已校验 H3 权重；活动配置选择一对兼容组合。工作流使用语义占位符绑定提示词、尺寸、时长、种子和多模态参考，因此更换内部节点方案不改写画布项目。模型仓库按配置文件安装，支持断点续传、国内源优先、大小和 SHA-256 校验；目录和清单见 `contracts/generation-pack-v1.md`。

受管进程只监听环回地址、后台启动且不暴露 ComfyUI UI。存在来源不明的同端口服务时拒绝连接。生成进程关闭代理和常见模型下载入口，缺少权重时由包管理器先完成下载与 SHA-256 校验，运行时不临时访问云模型。生成结果进入统一素材库，后续壁纸和演出使用同一资产 ID。

H3 安装器将模型许可与技术载荷分开处理。应用包内附官方社区许可全文，安装按钮在本地接受记录存在前保持禁用；用户勾选后把许可标识和接受时间写入 `data/generation/receipts/minimax-h3-license.json`。许可版本变化会使旧记录失效并重新提示。画布和商业界面持续显示“MiniMax H3”。

## 扩展边界（后续助手阶段）

Skill 描述工作方法，插件提供工具实现。工具用结构化参数调用产品核心，不直接操作原生进程。网络数据访问可以联网；模型调用只经本地模型策略。不同来源扩展的状态、依赖与错误可见，不把所有 Codex 扩展都视为可直接兼容。

参考来源见 ../../windows-local-ai-architecture-research-2026-09-03.md 的工作区调研文档。具体协议以已安装锁定版本的包与文档为准。

语言模型配置见 models.md 与 config/models.json。GPU 调度由核心服务统一持有；视频生成与语言推理不各自争抢显存。

批量连接由 `planGenerationConnections` 对完整选区预检，按视觉顺序分配边用途，再由 `connectGenerationNodes` 一次提交新边。既有连接去重，首尾帧位置和全参考数量限制包含已有输入；遇到非法选择不改原项目。`canvas-batch-connections.tsx` 只持有临时拖拽与菜单状态，屏幕坐标命中目标后由画布所有者检查任务锁并提交一次撤销事务。组手柄和预览层不添加虚假业务节点，不改 React Flow 的测量缓存。


2026-09-09 编辑器 v2：EditorLibrary / EditorInspector / EditorTimeline 分离，editor-layout 管理布局偏好，editor.css 唯一拥有编辑器几何，studio.css 只保留共享外壳。时间线手势仅绘制临时片段，松手提交一次，Esc 不写草稿；选择、播放头与目标工具分离。可选 action.trackId 和 draft.tracks（顺序、名称、编辑锁定）不进入原生执行协议。数据库 schema7 在升级前 VACUUM INTO 一份 schema6 备份，不重写既有发布版本。
