# Architecture

MicSwitchLite is one executable with no runtime dependencies: raw Win32
through the `windows` crate, `serde`/`serde_json` for the config, and
everything else (SHA-256, WAV decode, tone synthesis, SDF rasterizer, WinHTTP
updater) implemented in this repository. No GUI framework, no image or audio
assets.

## Source layout

| Path | Role |
|---|---|
| `src/main.rs` | CLI entry point, argument parser, all one-shot CLI commands (`list`, `state`, `mute`, `unmute`, `toggle`, `volume`, `play`, `listen`, `overlay`, `inject`, `capture`, `icon`, `update`), `app` mode dispatch. |
| `src/app.rs` | Tray application runtime: single-instance mutex, hidden tray window + tray icon, runtime thread (hooks, action runners, overlay, notifier), state watcher, settings-window lifecycle, tray menu commands, update check/install dialogs, power-resume handling. |
| `src/settings.rs` | Raw-Win32 settings window: controls built in code, auto-apply on every change, hotkey capture buttons, live state sync, config validation feedback. |
| `src/tray.rs` | `Shell_NotifyIcon` wrapper, tray icon generated from the rasterizer (`CreateIconIndirect`), popup menu. |
| `src/config.rs` | JSON config model, defaults, validation, atomic save, portable-mode path resolution. |
| `src/autostart.rs` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` toggle. |
| `src/audio.rs` | Core Audio: endpoint enumeration, mute / volume get-set, device-spec resolution, `all` aggregation, volume repeat helper. COM initialized per call (STA). |
| `src/action.rs` | Action definitions (mic/output actions, click vs hold), `ActionRunner` state machine, volume hold thread, `ActionReport`. |
| `src/inject.rs` | `SendInput` synthetic input (keyboard, mouse buttons, XButtons). |
| `src/hotkey/gesture.rs` | Gesture parser / key names, modifier bits, display formatting. |
| `src/hotkey/engine.rs` | Pure gesture matching engine: per-gesture state, Click/Hold edges, auto-repeat filtering, suppression decisions. |
| `src/hotkey/hook.rs` | `WH_KEYBOARD_LL` / `WH_MOUSE_LL` hook thread with its own message loop; delivers `HotkeyEvent`s through a channel. |
| `src/hotkey/capture.rs` | One-shot gesture capture for the settings window (temporary hooks, modifier tracking from the hook stream, Esc cancel, timeout). |
| `src/overlay/raster.rs` | SDF rasterizer producing premultiplied BGRA pixels (mic glyph, red slash, blinking dot, resize grip). |
| `src/overlay/window.rs` | Layered topmost overlay window thread: `UpdateLayeredWindow`, drag/resize/lock, visibility modes, blink timer, message API (`set_muted`, `set_size`, `set_position`, `raise`, ...). |
| `src/sound/synth.rs` | Tone generator (`beep:<hz>:<ms>`). |
| `src/sound/wav.rs` | WAV decoder (PCM 8/16/24/32, float 32/64, EXTENSIBLE) + resampler/channel mapper. |
| `src/sound/player.rs` | WASAPI shared-mode playback to a chosen/default render endpoint. |
| `src/sound/mod.rs` | `SoundSpec`, `Notifier` worker thread (newest wins, output fallback). |
| `src/update/mod.rs` | Updater: URL parsing, WinHTTP GET, version compare, checksum verification, staged download, in-place exe swap, restart. |
| `src/update/sha256.rs` | Streaming SHA-256. |
| `src/icon.rs` | ICO container writer used to generate `assets/micswitchlite.ico`. |
| `build.rs` | Generates the `.rc` (icon + VERSIONINFO from `Cargo.toml`), compiles it with `windres` (GNU) or `embed-resource`/`rc.exe` (MSVC), links it into the binary. |
| `assets/micswitchlite.ico` | Generated icon (7 sizes); embedded into the exe and shipped as the tray-icon source. |
| `scripts/` | `package.ps1` (dist + size gate + portable zip), `metrics.ps1`, `integration-tests.ps1`. |
| `.github/workflows/` | `ci.yml` (push/PR), `release.yml` (tag or manual button). |

## Threading model

```
UI thread                          Runtime thread                 Hook thread
┌───────────────────────┐  RtMsg   ┌─────────────────────┐ events ┌──────────────┐
│ hidden tray window    │◄────────►│ config apply        │◄───────│ LL keyboard  │
│ tray icon + menu      │ (channel)│ action runners      │        │ LL mouse     │
│ settings window WndProc│         │ overlay handle      │        │ message loop │
│ message loop          │         │ notifier            │        └──────────────┘
└───────────────────────┘         └──────────┬──────────┘
        ▲                                    │ commands (PostMessage)
        │ PostMessage WM_APP_MIC_STATE       ▼
        │                          Overlay thread (layered window + timer)
        │                          Notifier worker (WASAPI playback)
        │                          Watcher thread (state poll every 500 ms)
        │                          Update workers (check / download, transient)
        │                          Capture thread (settings hotkey capture, transient)
```

- **UI thread** owns the tray window and the settings window; it never blocks
  on audio or network work.
- **Hook thread** installs both low-level hooks, pumps its own message loop
  and forwards matched events over a channel. Callbacks stay minimal (match +
  send / suppress).
- **Runtime thread** receives `RtMsg` values: `Hotkey`, `Apply` (re-read
  config, rebuild hooks and runners, update overlay / notifier), `External`
  (state change noticed by the watcher), `ToggleMute` (tray menu), `Quit`.
- **Watcher thread** polls the microphone state every 500 ms and posts
  `External` only on change, which keeps tray tooltip, settings checkbox and
  overlay in sync with changes made by Windows sound settings or other tools.
- **Overlay thread** owns the layered window and its blink timer; all external
  updates arrive as `PostMessageW` commands.
- **Notifier worker** coalesces notifications (newest wins) and plays via
  WASAPI; a missing configured output falls back to the default device.
- **Update workers** run in short-lived threads: check → `Box<UpdateOutcome>`
  posted to the UI thread; install → swap + `restart_self()` (new process gets
  `MICSWITCHLITE_WAIT_PARENT=<pid>` and waits for the old process to release
  the single-instance mutex).

## Key Win32 techniques

- **Audio**: `IMMDeviceEnumerator` → endpoint → `IAudioEndpointVolume` for
  mute/volume; COM initialized per call on STA threads and released before
  `CoUninitialize`. `"all"` expands to every active input endpoint.
- **Hooks**: `SetWindowsHookExW(WH_KEYBOARD_LL/WH_MOUSE_LL, ..., None, 0)` on
  a dedicated thread that pumps messages. Suppression returns `LRESULT(1)` for
  matched key down/up; unmatched keys pass to `CallNextHookEx`.
- **Notifications**: `IAudioClient` shared mode → `GetMixFormat` →
  `Initialize` → `IAudioRenderClient` → chunked `GetBuffer`/`ReleaseBuffer`,
  resampled/mapped to the device mix format; volume by sample scaling.
  `IAudioEndpointVolume` is never touched for notification playback.
- **Overlay**: `WS_POPUP` + `WS_EX_LAYERED|TOPMOST|TOOLWINDOW|NOACTIVATE`;
  `UpdateLayeredWindow` with a 32-bit DIBSection and premultiplied BGRA;
  opacity through `BLENDFUNCTION.SourceConstantAlpha`; click-through lock via
  `WS_EX_TRANSPARENT`; hit-testing relies on per-pixel alpha (transparent
  pixels pass clicks through); resize grip drawn inside the opaque disc.
- **Settings window**: child controls created with `CreateWindowExW`
  (IDs passed as `HMENU`), `WM_COMMAND`/`EN_CHANGE`/`WM_HSCROLL` handling,
  `WM_CTLCOLORSTATIC` white brush, trackbars (`msctls_trackbar32`), combo
  boxes, checkboxes, `BM_CLICK` friendly; state pointer travels through
  `CREATESTRUCTW.lpCreateParams`, `WM_NCCREATE` calls `DefWindowProcW` so the
  caption is stored, state freed in `WM_NCDESTROY`.
- **Tray**: hidden owner window + `Shell_NotifyIconW`; icon built from the
  rasterizer (`CreateDIBSection` + monochrome mask + `CreateIconIndirect`);
  menu commands arrive as `WM_COMMAND`.
- **Resources**: `build.rs` writes the `.rc` into `OUT_DIR` (version taken
  from `CARGO_PKG_VERSION`) and compiles it: GNU `windres` with a normalized,
  de-duplicated PATH (windres spawns its preprocessor through cmd.exe), MSVC
  via `embed-resource` (`rc.exe` from the Windows SDK).
- **Updater**: WinHTTP GET with 30 s timeouts, redirects followed (GitHub
  `latest/download`), status checked via `WINHTTP_QUERY_STATUS_CODE |
  FLAG_NUMBER`, streamed reads; `MoveFileExW` rename swap of the running exe
  with rollback; `OpenProcess(SYNCHRONIZE)` wait for the old instance on
  restart.
- **Single instance / autostart**: `CreateMutexW("Local\\MicSwitchLite")` +
  `GetLastError`; `RegCreateKeyExW`/`RegSetValueExW` on `HKCU\...\Run`.
- **GUI/console hybrid**: the binary is console-subsystem for the CLI; `app`
  mode calls `FreeConsole()` immediately so launching from Explorer doesn't
  leave a black console window behind.

## Diagram of a hotkey press

```
key press → hook thread matches gesture → suppresses key (optional)
          → sends HotkeyEvent → runtime thread
          → ActionRunner::edge(Pressed) → Core Audio set/toggle mute
          → ActionReport { mic_muted } → runtime state update:
              overlay.set_muted(), notifier.play(sound),
              PostMessage(WM_APP_MIC_STATE) → tray tooltip + settings checkbox
```

## Design constraints and known limits

- Low-level hooks require a message loop on the installing thread and do not
  see the secure desktop (UAC prompts, Ctrl+Alt+Del, lock screen).
- COM endpoints can disappear (hot-unplug); every call is fallible and falls
  back (default output for sounds, `(unavailable)` in the picker, stored
  overlay position ignored when its monitor is gone).
- The settings window uses fixed pixel coordinates (designed at 96 DPI);
  overlay size/position are user-controlled pixels.
- `IMMNotificationClient` is not wired yet — external changes are picked up by
  the 500 ms poll.
- Unsigned binary: SmartScreen "Run anyway" is expected until SignPath
  Foundation signing is set up after the public GitHub release.
- No admin rights are requested; no UAC prompt.

## Size budget

| Stage | Release exe |
|---|---|
| 1 — CLI (Core Audio) | 301 KB |
| 2 — global hotkeys | 371 KB |
| 3/4 — sounds + overlay | 425 KB |
| 5 — tray app, settings, JSON config (serde) | 576 KB |
| 6 — updater + WinHTTP + icon/version resources | 1,030 KB |
| 7 — portable support, edge-case polish | 1,030 KB |

Profile: `opt-level = "z"`, `lto = true`, `codegen-units = 1`,
`panic = "abort"`, `strip = true`. Hard gate: 3 MiB (`scripts/package.ps1`);
goal: ≤ 1.5 MiB.
