# 安全与病毒检查说明

日期：2026-11-29 ｜ 版本：0.1.7

## 结论摘要

- 本机安全软件（实时防护 6.0.12.3）把 **Rust 测试用的未签名 libtest 二进制**判为 Trojan/Lakaboy 并隔离（2026-11-29 14:15–14:26，6 个不同内容/11 个副本）。**产品可执行文件 TooDesktop.exe 从未出现在隔离/报警记录中。**
- 本机 Windows Defender 服务处于停止状态（WinDefend Stopped，MpCmdRun.exe 无法执行扫描），因此**未完成独立杀毒复核**；未关闭/未加白安全软件、未恢复隔离文件、未绕过。
- 源码审计（本次）：应用源码中无混淆载荷、无可疑外联地址（出现的 URL 均为 127.0.0.1/localhost 本地服务、.invalid 测试域名或 ComfyUI 本地端点）；Command::new 调用仅用于既定组件（too-core、桌面运行器、ffmpeg、Lively、Node 助手宿主、语音引擎、ComfyUI）。
- 结论：判断为**未签名 Rust 测试二进制的启发式误报**，不是产品包被植入恶意代码。仍需在干净机器/云端多引擎复核，并在正式分发前做代码签名。

## 发布物哈希（SHA-256）

| 对象 | SHA-256 |
| --- | --- |
| 发行包 TooDesktop-Portable-0.1.7-x64.zip | $zipHash |
| 本地 release 构建 	oo-desktop-egui.exe | $exeHash |

CI 构建产物与本地构建来自同一提交、同一工具链；如需逐字节复核可对比 CI 产物哈希。

## 建议处置

1. **不要恢复**被隔离的测试二进制；在安全软件隔离区删除即可。
2. 如需本机复跑测试：对 CARGO_TARGET_DIR 所在目录做安全软件排除，或改用干净机器/CI（CI 已运行全量测试）。
3. 向安全软件厂商提交误报（附被隔离文件哈希与用途说明）；被隔离 SHA1：88BBD124…、DDF3E615…、218AE589…、8CA47104…、CA24E0C0…、99C85D55…。
4. 正式分发的安装器/主程序建议做 **Authenticode 签名**，可显著降低启发式误报。
5. 用户侧复核：用多引擎扫描上述哈希/发行包；本仓库不含第三方二进制以外的可执行载荷（ffmpeg 为官方构建、语音引擎由本仓库 .NET 源码构建、Node/Pi 为官方发行）。

## 范围说明

- 本文件是工程记录，不构成对任何安全产品的替代结论。
- 0.1.7 发行包中的 esources/ffmpeg、esources/node、esources/voice-engine、esources/agent 均来自官方发行或本仓库源码构建，许可证见 THIRD_PARTY.md。
