# Desktop host process v1

Users reported that TooDesktop slows down and finally crashes after running for a long time. The investigation found no unbounded leak. The most likely cause is structural. The desktop-layer windows are parented into Explorer's desktop window (`SHELLDLL_DefView` / `Progman`), but they belonged to the Electron main process, and the orb was re-attached every 3 seconds. Windows ties the input queues of a cross-process parent and child together. So a hang in Explorer stalled the whole application, and a stall in the main process (whose UI thread also runs all main-process JavaScript) stalled the desktop.

Evidence on a test PC: TooDesktop.exe crashed with 0xc000041d at the same second that explorer.exe stopped responding, and the last log line before a hard reboot was an `attach-interaction` timeout. The user chose the root fix: move these windows out of the application process.

## Rule

The TooDesktop main process owns no window that is parented into Explorer. Every desktop-layer surface lives in a separate **desktop host** process:

- The orb and its chat / interaction panel (`InteractionLauncher`).
- The desktop loading cover (`DesktopLoadingController`).
- Performance, music and rock-paper-scissors overlays, plus the RPS controls (`OverlayFactory` in `index.ts`).

Other windows stay in the main process: the main window, media probing, media editing and checks.

## Process

- The host is the same TooDesktop executable, started by the main process with `--too-desktop-host <pipe> <nonce>`. In development the app path comes first.
- `TOO_DATA_DIR` is set to the main process's data folder. The host uses its own Chromium profile (`data/electron-desktop-host`), shares the diagnostic log under the scope `desktop-host`, and never rotates that log.
- It starts lazily on the first surface. It exits when its pipe closes, so it never outlives the main process.
- It has no store, settings, models or library. It must not take the single-instance lock or run the application's startup.

## Wire (`desktop-host-wire.ts`)

- The main process listens on a private named pipe `\\.\pipe\too-desktop-host-UUID 标识`. Messages are JSON, one per line, at most 64 MB each.
- The first message from the host must be `hello` with the exact nonce and the pid of the spawned child. Anything else is closed. The pipe accepts one connection, then stops listening.
- Main process to host: `create`, `load`, `call` (window operations), `send` (renderer events), `reply` (answers to the host's requests), `ping`, `quit`.
- Host to main process: `hello`, `created` (with the HWND), `result`, `window` (`closed`, `blur`, `gone`, `unresponsive`, `fail-load`), `console`, `log`, `invoke` and `emit` (renderer IPC), `resolve` (media URL), `pong`.

## Authority stays in the main process

- Renderer IPC from host pages is forwarded only from main frames. The main process runs the same handlers with the same checks: `launcher.owns`, `interactionRequestTypes`, `rpsSurfaceRequests`, `companionOrbCommands`, and main-window-only channels.
- The `too-asset`, `too-rps`, `too-voice` and `too-tuling` schemes are served by the host only after the main process resolves the URL to a file with the same allowlists. Only GET and HEAD are allowed, with byte ranges.
- Microphone permission in the host is limited to audio on the orb surface, as in the main window's session.
- The host uses its own Chromium profile, so it cannot see the main window's `localStorage`. Shared page preferences must travel through the main process. The theme does: the main window reports its preference with `windowChrome`, and the main process forwards an `appearance` event to every host window, and again to each window after it loads.
- The native helper attaches a window if its owner is the authenticated controller, or a direct child process of the controller running the same executable image. `ownerPid` in attach and drag requests is the process that actually owns the window (`RemoteWindow.ownerPid`). Music loopback still excludes the controller's whole process tree, which includes the host.

## Failure

- The main process pings every 2 s. If no pong arrives for 8 s, it ends the host's process tree (`taskkill /T /F`), records `桌面宿主进程长时间无响应，已结束`, and treats every surface as gone.
- A host exit, a lost pipe or a startup timeout (20 s) behaves the same way. The remote windows emit `render-process-gone` and `closed`, and their owners react as they do for a local window:
  - Performances end and restore the desktop.
  - The loading cover releases.
  - The orb is recreated by the launcher's next sync.
- After three exits within 60 s, new surfaces fail immediately for 30 s (`桌面宿主进程多次异常退出，稍后自动重试`) instead of spawning in a loop.
- On quit, the main process sends `quit` and ends the tree after 1.5 s if the host is still running.

## Checks

- Smoke and Electron checks keep local surfaces unless `TOO_DESKTOP_HOST=1`.
- `tests/desktop-host.test.ts` drives the real pipe client against a stand-in process. It covers routing, ownership, crash recovery, the unresponsive kill, nonce rejection and restart backoff.
- Run the interaction check with `TOO_DESKTOP_HOST=1` to verify real desktop attachment from the host.

