# 本机壁纸 API v1

应用启动后仅监听 `127.0.0.1` 的随机空闲端口。开发版 `.data/app/local-api.json`、免安装版 `data/local-api.json` 保存当前 `endpoint`、`token` 与协议版本；重启时令牌和端口更新。文件是本机客户端的连接配置，不提交 Git，不放进日志或网页。

请求为 `POST /v1/commands`，头部 `Authorization: Bearer <token>`。带 `Origin` 的浏览器请求被拒绝。单个正文最多 64 KiB，读取超时 10 秒。请求 ID 在当前进程内保存 5 分钟，重复 ID 返回 409；这不是跨重启的永久幂等保证。

```json
{
  "v": 1,
  "requestId": "一个新的 UUID",
  "command": { "type": "event.trigger", "revisionId": "已发布版本的 UUID" }
}
```

响应包含 `v`、`requestId`、`ok`，成功有 `data`；失败有 `code` 与 `error`。参数详情以 `packages/contracts/index.ts` 的 Zod 契约为准。

| 命令 | 内容 |
| --- | --- |
| snapshot | 素材、草稿、发布版本、当前壁纸、事件状态 |
| wallpaper.apply | assetId，应用本机已导入的素材 |
| wallpaper.stop | 停止本应用的主屏壁纸，关闭轮播 |
| wallpaper.settings | patch：paused、volume、rotationIds、rotationMinutes |
| draft.save | spec：保存可继续编辑的草稿 |
| draft.delete | id：删除草稿，不删除发布版本 |
| event.publish | spec：验证并建立新的不可变发布版本 |
| event.trigger | revisionId：正式执行该版本；可选 revealDesktop=true 在本次执行开头显示桌面 |
| event.cancel | 取消当前演出并恢复 |

导入文件与打开数据文件夹只允许本应用 GUI 调用。本机 API 不接受任意文件路径、Shell 命令或用户脚本。未知字段与未知动作被拒绝。

当前动作：`show-desktop`、`restore-windows`、`hide-icons`、`show-icons`、`icons-fall`，详见 `contracts/timeline-v2.md`。隐藏图标是立即隐藏；掉落是读取真实图标后进行临时视觉合成，不动文件和原始位置。事件通过真实视频时间驱动动作。已有演出运行或恢复中时，新触发返回 busy。

事件无需 UAC，原生运行器以普通权限执行。触发响应包含媒体准备过程，调用方应为读取图标和视频解码预留时间；失败明确返回错误，不启动另一种演出替代。

`revealDesktop` 默认 false，保留原时间线。设为 true 时只在本次执行副本中补充 0 秒的 `show-desktop`，不修改草稿或发布版本；已有 0 秒动作时不重复添加。达到 64 动作限制且需要新增动作时返回 `timeline_limit`。GUI 对没有显示桌面动作的旧演出使用“显示桌面并演出”按钮，明确表达该行为；有定时显示桌面动作时仍按原编排执行。

正式演出期间光标自由移动，只拦截桌面的点击、拖拽、滚动与键盘操作。应用窗口和任务栏继续可用，Ctrl+Alt+Esc 取消。正常上限 30 秒，保留故障守护。
