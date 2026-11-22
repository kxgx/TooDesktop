# 演出窗口 v1

本阶段支持一个真实“此电脑”窗口。六种动作：window-open、window-move、window-minimize、window-maximize、window-restore、window-close。target固定this-pc；禁止renderer传入HWND、PID、命令或路径。

bounds为主屏工作区归一化x/y/width/height；尺寸0.2–1，位置与尺寸不能越界。window-move持续200–10000ms，linear或smooth（smoothstep）。后一个动作在自身起点接过正在移动的姿态。最小化/最大化/还原是系统动作，不模拟缩放系统内容。实际Explorer最小窗口尺寸由Windows限制；预览是明确标注的示意，非截图复制。

每场必须恰有一次打开，并在所有本对象动作之前；关闭必须是最后一个本对象动作。同时间按保存顺序执行。打开动作的bounds是初始位置；移动动作的bounds是目标。关闭可省略；正常完成保留最终窗口状态，只有关闭动作会关闭它。取消/失败仍清理。当前不支持重复创建、多个窗口、跨屏窗口或任意应用。

## 所有权和恢复

创建前保存已存在的顶层HWND集合，并将本次唯一空暂存目录写入恢复日志。通过系统explorer.exe /n打开这个目录，IShellWindows检查LocationURL、排除原有HWND，再取得CabinetWClass窗口并加唯一属性标记。将HWND/PID/标记持久化后，使用IWebBrowser2.Navigate2切换到shell:MyComputerFolder，保持隐藏，等window-open时间才显示。创建期间可能短暂出现Windows加载窗口，不承诺无闪现。

每次动作验证HWND/PID/属性三者；用户提前关闭窗口会终止演出，不寻找其他窗口代替。原有文件夹不由本功能关闭。WM_CLOSE清理不杀Explorer进程；只删除已知的空暂存目录，不递归删除。原生恢复守护负责控制进程死亡后的清理。失败进入共享诊断。

窗口动作在Rust原生线程按同一媒体时钟执行；React预览不触发系统操作。自动化验收传lockDesktop:false，不能锁用户输入。

0.21.1：媒体进度只确认离散动作；已开始的窗口运动由原生高精度一次性定时器按60Hz更新。两次进度之间最多外推100ms，不能越过下一个窗口动作，也不能触发未来动作；迟到样本不倒退，缺帧不积压旧坐标。停滞和取消仍走原有有限守护。

同尺寸平移直接更新真实HWND，跳过重复整数位置和无必要的尺寸重算。含尺寸变化的动作使用DWM实时窗口表示：演出专属Explorer暂移到虚拟屏幕外并保持原尺寸，原生临时窗口在其原Z序位置呈现实时内容的缩放，既不置顶也不激活；它不是静态截图。结束或后续窗口动作接手时，先将真实Explorer设置为当前剧本尺寸/位置，再移除表示层。动画中内容按比例变化，落位后Explorer按新尺寸排版；动画中的表示层不提供窗口内控件交互，其他应用和任务栏保持可用。开始前查询Windows尺寸约束，避免缩到系统最小尺寸以下再弹回。

表示层由原生进程持有，身份属性在暂移源窗口前写入；既有唯一HWND/PID/标记日志负责取消/崩溃后关闭源窗口，原生进程退出自动销毁表示层。成功标记仅在真实窗口落位后提交。不得改回每次IPC更新一次窗口，或向Explorer无界排队异步SetWindowPos。

依据：[Microsoft SetWindowPos](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos)、[高精度计时器](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-createwaitabletimerexw)、[DWM实时窗口表示](https://learn.microsoft.com/en-us/windows/win32/dwm/thumbnail-ovw)、[尺寸约束](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-getminmaxinfo)。

参考：[Microsoft IWebBrowser2 Navigate2](https://learn.microsoft.com/en-us/previous-versions/aa752134(v=vs.85))。具体签名按仓库锁定windows 0.62.2接口验证。

## 正常完成的提交边界（0.21.0）

原生按媒体时钟完成所有动作后，将 journal.completed=true 原子写入日志，再释放本次窗口属性标记；不执行 SetWindowPlacement/SetForegroundWindow，不关闭幸存窗口。原有应用窗口只响应时间线上的 show-desktop / restore-windows，结束不会隐式全部显示。守护进程重放 completed 日志也必须保持窗口原状，操作幂等；成功标记写入失败视为未提交，由既有回滚路径处理。取消、超时、断连和启动失败继续恢复已触碰的原窗口并关闭本次拥有的窗口。

该约定针对窗口状态；图标仍是临时合成，不修改 Shell 图标位置，结束后移除合成层并恢复原生图标可见性及普通壁纸。GUI 的正式演出不再隐式注入显示桌面；API 中显式 revealDesktop:true 作为调用者要求仍保留。
