# 桌面加载画面

用户要求视频加载/切换时，桌面显示粉色 TooDesktop loading；后续明确降低对比度、避免灰脏的颜色，并完整覆盖副屏及桌面图标。

2026-10-08 最新修正：图零零桌面在应用另一套装扮时统一准备本套全部真实日常视频/图片，同套日常轮播不重复显示「准备桌面」。播放器保持，后台内切换已经解码的画面；不能只隐藏 loading 而仍关闭/重建播放器。首次启动恢复、目标显示布局/画面适配变化、媒体变更或播放器失效需要重新准备。普通壁纸和独立互动演出的准备/缓冲契约不变。

- 固定浅樱粉品牌画面、现有正式图标、粉色字标、无百分比的短加载条；颜色由 themes.css 的 desktop-loading 语义 token 统一持有，亮暗主题不改变此品牌画面。减少动态效果时加载条静止。
- Application 在 Lively 初始化之前和冷应用之前获取 cover；暖的同套日常切换不申请 cover。LivelyBackend 实际播放器截图确认、整套媒体与当前选择回执、播放设置成功之后释放。单屏仅对应屏幕，复制/跨屏覆盖全部，分屏覆盖所用屏幕，切换时兼顾上次播放范围。单纯暂停/音量调整不显示。
- EventCoordinator 获取演出准备 cover，解码、桌面附着和原生 start 成功后释放；演出取消/准备失败同样释放。SequenceVideo 加载/seek/缓冲冻结既有媒体时钟，真实可播放帧恢复后去掉覆盖；buffering 恢复使用当时的源位置，不能跳回入点。空段/保帧不伪装成加载。
- loading 是展示 port，不持久化、不修改播放列表或装扮，不新增调度器。Main 的 DesktopLoadingController 使用引用计数 lease，AbortSignal 取消尚在创建的窗口；过期 release 不能移除后续操作的 cover。后台失败保持原有回滚与复制诊断路径。
- 每个屏幕一个经过主进程选择的 cover。Native attach-desktop-loading 只接受当前认证 controller 所有的 Chromium HWND，验证有限整数及虚拟桌面范围，使用 DIP→物理屏幕坐标及 MapWindowPoints；非激活、无顶置、无窗口边框。附着到 SHELLDLL_DefView 的图标上方，应用/任务栏仍在上层。视觉遮盖不改变系统图标的可见性、位置或选择状态。
- Chromium 必须在桌面附着后 showInactive 发布真实合成内容，并立即修复父窗口坐标；检查实际屏幕与 GetClientRect，不能只验证 renderer capturePage。等待期间低频维护桌面子窗口层级，结束销毁，不长驻全屏窗口。悬浮球暂时隐藏，结束恢复既有位置/设置。
- loading surface 仅有主进程固定资源和 ready/error 媒体回执，不能请求 snapshot 或桌面命令。视频 waiting 只接受所属已准备 overlay 的布尔回执，沿当前 EventCoordinator session 申请/释放 cover；过期回执不能影响新演出。

验证使用独立 TOO_DATA_DIR 和后台/输入替身，真实原生桌面附着可检查，但不得自动开启全局鼠标锁。正常 dev 启动可验证实际 Lively 第一帧与 loading 释放。

## 当前装扮播放器

DesktopPlayback 将本次拟提交的 mode/state 连同 settings 传给 Application；后者从实际目标素材和显式归属解析整套日常，排除音频/未应用屏幕上的旧分配。只准备当前组，不预加载全衣橱。组身份含媒体路径/类型/字节数/修改时间、实际显示器几何、布局和 fit，不含本次选中的片段。

LivelyBackend 通过公开 CLI 设置自有 WebView2 项目，保留每个目标屏幕的页面。OutfitPlayer 只在 127.0.0.1 随机端口提供当前组的编号媒体与私有状态/回执流，短期随机 capability 不进入应用 API、持久业务状态或诊断。支持视频字节范围；只允许本次本地页面的精确虚拟源/null/服务源，拒绝任意文件路径、外站和应用命令。项目源适配基于锁定的 Lively 2.2.1 本地页面映射；不修改引擎代码。

全部媒体均完成元数据与首帧解码，每个视频保留暂停元素和首帧画布；每个屏幕都确认整套数量及当前版本/选择后才能结束准备。轮播不卸载 src、不重建进程，先显示已解码首帧，再由 requestVideoFrameCallback 交接实际视频帧。系统暂停隐藏壁纸时，seek 不造成黑屏/假超时。只有当前视频播放，全部复制时只有一处输出音频。图零零列表的推进仍仅属于 DesktopPlayback，页面没有轮播计时器。

失效、停止、普通壁纸切换和退出关闭流/媒体并删除经过绝对父目录与独有名称校验的临时项目。退出先清除 Lively 的临时项目布局，避免下次恢复过期连接。准备等待接受 Application 的退出 AbortSignal；失败沿原诊断/队列回滚，不保存新队列成功状态。

参考：[Lively CLI](https://github.com/lively-community/lively/wiki/Command-Line-Controls)、[WebView2 视频支持](https://github.com/lively-community/lively/wiki/Web-Guide-VI-:-Webpage-Video-Support)、[播放暂停通知](https://github.com/lively-community/lively/wiki/Web-Guide-V-:-System-Data)、[2.2.1 本地页面源映射](https://github.com/rocksdanister/lively/blob/v2.2.1.0/src/Lively/Lively.Player.WebView2/Extensions/WebView2/CoreWebView2Extensions.cs)。
