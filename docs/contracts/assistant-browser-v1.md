# 助手编程与网页 · 0.19.0

0.30.1修复：browser_open使用顶层object的url/path/fileId可见字段，避免部分本地模型模板忽略anyOf内的属性而持续生成空参数。三选一条件仍由主进程superRefine严格校验，空对象、多目标和未知字段拒绝执行，不猜测目标。真实IQ4+Pi+Electron验证网址打开、点击和读取，以及三种目标参数生成；见 evidence/browser-open-0.30.1-2026-09-15.md。

用户要求助手具备编写代码、运行项目和浏览网页的基础流程。沿用已接入的 Pi read/write/edit、目录搜索、PowerShell/Bash 与内置 Node/npm；新增网页适配器，不替换 Pi，不复制其他产品 UI。

## 产品行为

- 当前会话即有可用工作目录，长期项目可绑定工作区。编程优先使用 Pi 文件与命令工具；单文件成果也可通过 file_write 保存。成果/附件新增 HTML、CSS、JS、TS、Python 等常见 UTF-8 代码格式，保留旧版本，源码在文件面板按纯文字阅读。
- HTML 成果增加“运行网页”。“打开”仍查看源码。browser_open 接受 HTTP(S) 网址、当前工作目录相对 HTML 路径或当前会话真实 fileId，三选一。静态 HTML 使用相对资源路径；需要构建的框架项目通过命令构建或启动服务，再打开 localhost 网址。
- 网页以内置 WebContentsView 嵌入助手右侧，与聊天并排；顶栏“面板”进入统一工作面板，从添加菜单选择浏览器，地址栏支持直接输入网址，提供前进、后退、刷新和收起。每个会话保留一个页面，最多同时四个；切换后可重新打开所属页面，收起不销毁，工具close才关闭页面。设置、菜单和模态打开时暂时卸载原生视图，防止盖住React界面。退出应用统一关闭全部网页和本地服务。
- browser_read 返回当前正文、可见控件与链接、截断提示；可选真实视口截图。browser_action 支持点击、填写、按键、滚动、前进/后退、刷新、显示与关闭。点击/填写必须提交最新 snapshot UUID 与真实整数 ref，页面导航后旧引用失效。
- 网页调用显示类型化执行记录，提供当前网页入口与可折叠历史正文。展示本地预览文件名，避免在常规界面展示内部服务令牌。错误仍进入统一诊断。

## 统一工作面板

按用户最新要求移除侧边对话和Shell面板，右侧仅保留文件与浏览器。当前每种类型一个标签，标签间保留内容与输入。移除的是右侧手动命令界面，助手执行编程任务所用的现有命令工具保持原有契约。已保存的会话仍在历史中保留，移除入口不删除正文或会话记录。

文件区使用集中工具栏、全部/成果/资料筛选与文件名搜索。空目录仅有一个空状态；打开文件后才显示文件标签。右侧默认宽度380–640px，用户可拖动分隔线调整并记忆宽度，最小380px且为聊天保留440px；切换文件/浏览器保持宽度稳定。窗口缩小时暂时限制宽度，不覆盖首选值。双击恢复默认，键盘可调整。原生网页跟随视口测量更新边界，页面不重载。预览、版本、运行网页和目录操作沿用真实文件接口。

## 所有权与边界

- 契约在 packages/contracts/browser.ts；AgentService 验证被冻结工具集合，持久执行回执，转发 BrowserPort。Electron AssistantBrowser 持有页面与生命周期，主窗口只挂载当前可见页面。React通过严格的layout契约报告浏览视口，原生端再次裁剪到窗口和固定标题/底栏边界。React 不能直接操作 BrowserWindow 或提交任意执行脚本。
- 网页使用独立临时 session、sandbox、contextIsolation，无应用 preload、Node 或 TooDesktop IPC。拒绝敏感设备权限、自动下载、新窗口及非 HTTP(S) 导航。内置预览仅提供所选根内已验证的静态文件，拒绝路径越界、隐藏文件和链接；随机路径、loopback Host 校验及无目录列表约束 HTTP 服务。
- DOM 读取/操作在独立 JavaScript world 中维护控件引用，不暴露通用 evaluate 工具。网页正文和截图是不可信资料，不能覆盖用户指令。发布、购买、提交等操作必须符合用户授权；密码和文件选择由用户在网页中完成。
- 工具操作有取消信号和20秒期限，失败后允许重读。不会以“网络空闲”等待拖住动态网页；结果只证明当时实际观察到的内容，打开成功不等于项目测试完成。
- 不接管用户现有 Chrome/Edge 登录资料，不承诺所有网站反自动化、登录、下载、iframe 或 canvas 控件自动识别。canvas 可截图和使用按键；复杂网页能力可后续扩展。没有新增专用搜索引擎 API，公开搜索网站可通过浏览器访问。
- 模型、凭据与压缩仍走原 ModelRouter；联网浏览不改变推理目的地。Shell 的已有机器权限和后台进程行为不由网页适配器扩权。

## 依据

核对 [Electron webContents API](https://www.electronjs.org/docs/latest/api/web-contents/) 与 [Electron 安全规范](https://www.electronjs.org/docs/latest/tutorial/security)。使用公开 [WebContentsView](https://www.electronjs.org/docs/latest/api/web-contents-view)、isolated world、capturePage 与 navigationHistory 接口，不增加浏览器引擎下载或修改上游。
