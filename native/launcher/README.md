# too-launcher — TooDesktop 便携版应急启动器

解决「SMB 网络盘上双击 `TooDesktop.exe` 打不开」的问题：Chromium 沙箱无法从
网络盘派生子进程，Electron 在 GPU/渲染进程 launch-failed 后 FATAL 退出。
启动器检测到网络盘时自动以 `--no-sandbox` 拉起真正的 Electron 主程序
（实测该参数可正常启动）；本地盘原样透传参数、保留沙箱安全性。

## 打包约定（接入 CI 时）

1. 发布时把真正的 Electron 主程序 `TooDesktop.exe` 改名为 `TooDesktop-app.exe`；
2. 本启动器（`too-launcher.exe`）改名为 `TooDesktop.exe`；
3. 两者放在同一目录，`resources/`、`data/` 布局保持不变。

## 行为

- **网络盘判定**：UNC（`\\` 或 `\\?\UNC\` 前缀）一律视为网络盘；盘符路径用
  `GetDriveTypeW` 判定，`DRIVE_REMOTE`（映射盘）即网络盘。
- **参数拼装**：网络盘 = `--no-sandbox` + 原始参数（过滤已有的
  `--no-sandbox` / `-no-sandbox` / `--no-sandbox=*` 各种大小写变体，避免重复）；
  本地盘 = 原样透传，不加任何开关。
- **透传**：子进程继承环境变量与工作目录；启动器退出码 = 子进程退出码。
- **生命周期**：子进程创建后先挂起、纳入 `KILL_ON_JOB_CLOSE` 的 Job Object 再恢复，
  启动器退出/被杀时子进程一并终止。
- **缺文件**：`TooDesktop-app.exe` 不存在时弹出简明中文消息框，退出码 2；
  拉起失败退出码 3；启动器自身异常退出码 4。

## 构建

```sh
cargo fmt --check
cargo test
cargo build --release   # 产出 target/release/too-launcher.exe
```

静态 CRT 由 `.cargo/config.toml` 的 `-C target-feature=+crt-static` 保证：
单 exe、无 VC 运行时依赖，可直接分发。
