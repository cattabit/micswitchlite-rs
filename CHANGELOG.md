# Changelog

All notable changes to MicSwitchLite are documented here. The project follows
[Semantic Versioning](https://semver.org/).

## [0.4.7] — 2026-12-31

### Fixed

- **Notification sounds were silent on Bluetooth headphones/speakers after
  the link went idle.** Short beeps (90–120 ms) were entirely lost while the
  A2DP wireless stream woke up; only longer/louder playback and subsequent
  sounds came through. The player now detects Bluetooth render endpoints via
  `PKEY_Device_EnumeratorName` (`BTHENUM`, `BTHHFENUM`, `BTHLE`) and prepends
  a 250 ms silent lead-in before clips shorter than 500 ms; the tone then
  lands after the link is active. Wired/USB endpoints and long clips play
  unchanged. Two new unit tests cover the enumerator check and lead-in padding
  (105 unit tests; 78 integration checks).

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.7

[0.4.7]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.7

## [0.4.6] — 2026-12-30

### Changed

- **Overlay mouse-wheel volume respects the settings options.** The left
  (microphone) half changes microphone volume only when *Control microphone
  volume* is enabled; the right (output) half changes output volume only when
  *Enable output control* is enabled. A disabled half ignores wheel events
  over the icon and lets the scroll pass through instead of swallowing it.
- The *Control microphone volume* checkbox now persists as
  `mic_volume_enabled` (off by default) and enables or disables the
  microphone volume slider; the slider also ignores changes while unchecked.
- CLI preview: `overlay --no-wheel-mic` / `--no-wheel-output`.
- Backlog: optional system media pause when the microphone is turned on
  (unmuted), plus a separate opt-in option to resume (play) previously paused
  media when the microphone is turned off (muted), resuming only what
  MicSwitchLite paused.
- Integration tests cover both gating options and the checkbox/slider
  behaviour (78 checks); 103 unit tests.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.6

[0.4.6]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.6

## [0.4.5] — 2026-12-30

### Added

- **Mouse-wheel volume control on the overlay icon.** Scroll over the right
  half of the icon to change system (output) volume, over the left half to
  change microphone volume, 5% per wheel notch (clamped to 0–100%). The
  volume HUD shown on the icon now carries a small pictogram — speaker for
  output, microphone for input — so it is clear which volume is being
  changed. A low-level mouse hook watches wheels over the icon, so it works
  even when the overlay is locked (click-through). The CLI preview accepts
  `--hud <0-100> --hud-kind out|mic`.
- Integration tests cover both halves and the locked (click-through) case
  (71 checks); 102 unit tests.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.5

[0.4.5]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.5

## [0.4.4] — 2026-12-30

### Fixed

- **Settings tooltips now actually appear on hover.** Two causes:
  - The executable had no application manifest declaring Common Controls
    v6, so Windows loaded comctl32 v5 and `TTM_ADDTOOLW` failed for every
    control (the tooltip control had zero tools registered). `build.rs` now
    embeds a manifest with the `Microsoft.Windows.Common-Controls` 6.0
    dependency (plus `asInvoker` and supported-OS entries).
  - The message loop passed every message to `IsDialogMessageW`, including
    mouse messages, which prevented the tooltip control's `TTF_SUBCLASS`
    hover from ever firing. Only keyboard messages now go to the dialog
    manager (Tab/arrows/Space/Esc/Enter still work as before).

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.4

[0.4.4]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.4

## [0.4.3] — 2026-12-29

### Changed

- State toast (OSD) is now **80 px** (was 192 px), matching the default overlay
  size; the toast window and its tests use the same default.
- **Fixed**: the toast no longer shows a black square while fading out. The
  fade opacity is now baked into the premultiplied pixel buffer and the
  layered window is updated with `SourceConstantAlpha = 255`, instead of
  relying on `SourceConstantAlpha` together with `AC_SRC_ALPHA` (which can
  drop per-pixel alpha while fading and turn the transparent corners of the
  badge into an opaque black square). The overlay's configurable opacity now
  uses the same pixel scaling path.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.3

[0.4.3]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.3

## [0.4.2] — 2026-12-29

### Changed

- Default overlay size reduced by 1.5x: **80 px** (was 120 px). Saved configs
  keep their `overlay.size`; slider range 24–300 px with 10 px steps is
  unchanged.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.2

[0.4.2]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.2

## [0.4.1] — 2026-12-29

### Added

- **Windows ARM64 build** (`aarch64-pc-windows-msvc`, static CRT): release
  assets `micswitchlite-arm64.exe` and
  `MicSwitchLite-<ver>-arm64-portable.zip`, built in CI alongside x64.
- **Stable-named portable ZIPs** (`MicSwitchLite-portable.zip`,
  `MicSwitchLite-arm64-portable.zip`) so direct links to
  `releases/latest/download/...` always point at the newest build.
- **README screenshots and GIF demos** (`docs/media/`): settings window in
  EN/RU/DE/AR, microphone/mode selection tour, live language switch, state
  toast, corner overlay toggle and title-bar icon state change; direct
  download links for x64 and ARM64 (exe and portable ZIP).

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.1

[0.4.1]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.1

## [0.4.0] — 2026-12-29

### Added

- **Keyboard-only navigation**: `IsDialogMessageW` in the message loop enables
  Tab / Shift+Tab (52 tab stops in creation order, group boxes excluded,
  radio group = one stop with arrow keys), Space toggles, Esc and Enter.
  Pressing **Esc** in the settings window hides it like the Close button
  (a just-finished hotkey capture keeps its own Esc).
- **Tooltips for every setting** (`tooltips_class32` with `TTF_SUBCLASS`),
  localized in all 18 UI languages — including the sound-format tooltip
  (`beep:<frequency Hz>:<duration ms>`, e.g. `beep:440:90` = 440 Hz / 90 ms =
  A4; WAV path or `@file`; empty = default).
- **"Hide when minimized"** (`hide_when_minimized` config + checkbox): when
  minimized the window and its taskbar button disappear; brought back from the
  tray icon (Show / double-click).
- **Transient on-screen state toast (Lenovo-style OSD)**, opt-in via the
  "Show state indicator (OSD)" checkbox / `state_toast.enabled` (default off):
  on every real microphone state change a large microphone badge (live or
  crossed-out) fades in at the centre of the lower quarter of the screen and
  dissolves; click-through layered window on its own thread, drawn by the SDF
  rasterizer. CLI preview: `overlay --toast live|muted --max-seconds N`.
- **Anti-leak notification ordering**: with notification sounds enabled,
  unmuting plays the confirmation sound first and switches the mic on only
  after playback has finished; muting switches the mic off first and plays the
  sound afterwards (hotkeys and the tray menu toggle). External state changes
  (other apps / CLI) keep the normal sound-after behavior.
- **Live microphone state on the window/taskbar icon**: the settings window
  title-bar and taskbar icons now mirror the tray icon (crossed-out mic while
  muted, normal while live) via `WM_SETICON`.
- **Localized updater dialogs** (all 18 languages) and the "cannot open the
  settings window" notice.
- **Custom icon files** (`icons.live` / `icons.muted` in the config): optional
  `.ico` paths replacing the built-in rasterized glyphs (fallback to built-in
  when missing or unreadable).

### Changed

- **Tray icon legibility**: larger microphone glyph (about 15% bigger) and a
  noticeably thicker red "muted" slash (also in the overlay/HUD icon).
- Settings window slightly taller (1040×730) for the new checkboxes.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.0

[0.4.0]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.0

## [0.3.0] — 2026-12-29

### Added

- **18 UI languages** (`language` in config; empty/`auto` = Windows UI
  language): English, Русский, Українська, 简体中文, 日本語, 한국어, Español,
  Français, Deutsch, Português (Brasil), Italiano, Türkçe, Tiếng Việt,
  Bahasa Indonesia, हिन्दी, العربية, עברית, संस्कृतम्. Language combo in
  "Application" rebuilds the settings window immediately; Arabic and Hebrew
  get a mirrored right-to-left layout. Tray menu, tray tooltips, status line,
  device options and the single-instance notice are translated as well
  (update dialogs remain English).
- **App version in the settings title**: `MicSwitchLite 0.3.0`
  (`(portable)` suffix in portable mode).
- **Native group boxes** (`BS_GROUPBOX`) for Microphone, Notifications,
  Overlay, Application, Hotkeys and Output control instead of text dividers.
- **Overlay size step 10 px**: the size slider snaps to 10 px steps (line/page
  = 10) and dragging the overlay corner resizes in 10 px steps too.

### Changed

- **Default Windows UI font everywhere, no bold**: the window and all controls
  use `NONCLIENTMETRICS.lfMessageFont` (Segoe UI 9 pt, fallback
  `DEFAULT_GUI_FONT`) instead of the raw Win32 system font; bold is gone.
- Settings window slightly larger (1040×710) to fit grouped sections.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.3.0

[0.3.0]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.3.0

## [0.2.1] — 2026-12-29

### Fixed

- **MSVC release exe no longer requires `VCRUNTIME140.dll`.** The MSVC target
  dynamically links the C runtime by default, so the release asset imported
  `VCRUNTIME140.dll` (comes with the VC++ Redistributable, not guaranteed on a
  clean Windows install; the Windows 10/11 built-in UCRT only covers
  `api-ms-win-crt-*`). `.cargo/config.toml` now sets
  `-C target-feature=+crt-static` for `x86_64-pc-windows-msvc`, so the MSVC
  build imports only DLLs that ship with Windows, like the GNU build.

[0.2.1]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.2.1

## [0.2.0] — 2026-12-29

### Added

- **Output-volume HUD in the overlay.** Any change of the watched output
  endpoint (output hotkeys, Windows volume flyout, other apps) shows a 2-second
  HUD in the overlay: 7-segment percentage digits, a level bar and a red slash
  with red digits while the output is muted. The overlay window is shown
  temporarily for the HUD even when its visibility mode is `never` /
  `when-muted` / `when-unmuted`; afterwards the microphone icon returns.
  `micswitchlite overlay --hud <0-100>` previews the HUD from the CLI.
- **Event-driven audio state (COM).** `IMMNotificationClient` (device
  added / removed / state / default changes) and `IAudioEndpointVolumeCallback`
  on the watched microphone and output endpoints replace the 500 ms poll as
  the primary source of external mute / volume / device changes; the poll
  remains only as a 2 s safety net. Adds the `windows-core` dependency for the
  `#[implement]` COM interface macros.
- **Opt-in file logging.** New `logging` config section (`enabled`, `file`,
  `max_size_kb` = 512): local timestamps, rotation to `<file>.log.old`, default
  file `micswitchlite.log` next to the config. Logs app start, every applied
  config, hotkey actions and their results, tray commands, external and
  audio-event driven changes, notification failures and errors.

### Changed

- `ComApartment` tolerates threads already initialized in MTA (used by the
  audio-events worker).
- Fallback state poll lowered from 2 Hz to 0.5 Hz (events are instant now).
- Overlay message API gained `show_hud(percent, muted)`.

### Tests

- 91 unit tests (+6: HUD rasterizer, file logging, logging config, audio
  events) and 50 integration checks (+5: `--hud` preview, log file written on
  start, COM mute events for external changes, output volume hotkey, HUD event
  logged). Local GNU build: exe 1,060,864 bytes (~1036 KiB), portable ZIP
  363,050 bytes.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.2.0

[0.2.0]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.2.0

## [0.1.1] — 2026-12-28

### Fixed

- **Deadlock after enabling notification sounds.** Enabling notifications and
  then changing any setting (e.g. the volume slider) froze the runtime thread:
  `Notifier::drop` joined its audio worker while the channel sender was still
  alive, so the worker never left `recv()`. Symptoms: keyboard/mouse hotkeys
  stopped toggling the microphone, and "Exit app" hung until the process was
  killed from Task Manager. The sender is now closed before the join
  (regression test `dropping_notifier_does_not_deadlock` plus integration
  checks for "notifications enabled + volume changed keeps hotkeys working").
- Notifier shutdown no longer drains stale queued notification sounds: a
  `stopping` flag is set before joining, and playback drain waits are bounded
  by the clip duration instead of waiting for the device buffer to report zero,
  so config re-apply and exit are prompt.
- Removed the `MICSWITCHLITE_DEBUG_PLAY` stderr tracing from the playback path
  (debug-only output could stall playback on a redirected stderr handle).

### Tests

- 85 unit tests, 45 integration checks. Local GNU build: exe 1,027,072
  bytes, portable ZIP 348,293 bytes.

[0.1.1]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.1.1

## [0.1.0] — 2026-12-28

First complete release: a standalone ~1 MB Windows tray application, no
installer, no runtime dependencies.

### Microphone and output control

- Mute / unmute / toggle one endpoint, the default device, or **all
  microphones**; master volume read and set.
- Optional output-device control: mute, unmute, toggle, volume up/down (1 %
  per step while held).

### Hotkeys

- Global low-level keyboard and mouse hooks: modifier combinations, function
  and media keys, mouse buttons including XButton1/2.
- Click (toggle) and Hold (push-to-talk / push-to-mute / volume repeat) modes,
  key suppression, `ignore_modifiers`, two gestures per slot.
- Main hotkey slot, five advanced microphone slots and five output slots.
- Interactive hotkey capture in the settings window (Esc cancels).

### Notifications

- Synthesized tones (`beep:<hz>:<ms>`) and WAV files (PCM 8/16/24/32-bit,
  IEEE float 32/64-bit, plain or EXTENSIBLE), played via WASAPI shared mode
  on the default or a selected output device, with volume control and default
  output fallback.
- Sound only on an actual microphone state change; newest request wins.

### Overlay

- Always-on-top layered window with per-pixel alpha, glyph rasterized in code
  by signed-distance functions: red slash when muted, blinking green dot while
  live.
- Drag to move, resize from the bottom-right corner (24–300 px), double-click
  click-through lock, opacity, visibility modes always/never/when-muted/
  when-unmuted; saved position on a disconnected monitor is ignored.

### Tray application and settings

- Tray icon generated from the same glyph, state tooltip, menu: Show main
  window / Mute-Unmute / Check for updates... / Exit app.
- Window title bar and taskbar show the embedded application icon (one class
  icon for both slots, so the artwork is identical); captions are stored
  properly (`MicSwitchLite` / `MicSwitchLite (portable)`).
- Assigning a hotkey to an advanced slot in the settings window turns
  "Enable advanced hotkeys" on automatically, so the captured combination
  starts working immediately.
- Raw-Win32 settings window with auto-apply: device pickers, mute-mode radios,
  hotkey capture buttons, notification previews, overlay controls, output
  control, minimize-on-close, start-minimized, run-at-login.
- Single instance (named mutex) with an "already running" notice.
- Microphone state synced from external changes every 500 ms.
- GUI/console hybrid: `app` mode detaches from the console (no stray console
  window when launched from Explorer); CLI subcommands keep stdout/stderr.

### Configuration

- JSON config with defaults for missing fields, validation, atomic saves and
  automatic creation on first launch.
- **Portable mode**: `portable.txt` next to the exe keeps `config.json` in the
  same folder and leaves `%APPDATA%` untouched; settings window title shows
  `(portable)`.

### Updater, packaging and CI

- Self-updater over WinHTTP against GitHub Releases: `version.txt`, streaming
  SHA-256 verification, in-place exe swap (old build kept as
  `micswitchlite.old.exe` until next start), restart that waits for the old
  instance to exit; tray menu dialog flow and `micswitchlite update` CLI.
- Application icon and VERSIONINFO resource embedded at build time
  (`windres` on GNU toolchains, `rc.exe`/`embed-resource` on MSVC);
  `micswitchlite icon --out <path>` generates the multi-size `.ico`.
- Packaging script (`scripts/package.ps1`): `dist/` assets + portable ZIP +
  SHA-256 files + 3 MiB size gate.
- Metrics script (`scripts/metrics.ps1`): exe size, start time, idle memory.
- Integration test script (`scripts/integration-tests.ps1`): 38 end-to-end
  checks covering audio CLI, hooks, overlay, tray app, portable mode, updater
  and single instance.
- GitHub Actions: `ci.yml` (fmt, clippy, tests, package, metrics, artifact)
  and `release.yml` (tag or manual *Run workflow* button → GitHub release with
  all assets).
- Edge handling: power resume re-applies hooks/overlay, overlay monitor
  validation, notification output fallback.

- Metrics (development machine)

- Release exe: 1,030,144 bytes (~1006 KiB) with the GNU toolchain; the CI
  (MSVC) build is 915,968 bytes (~895 KiB); portable ZIP: ~350 KB.
- `list input` start: median 32.9 ms; tray app idle: 13.7 MiB working set /
  2.4 MiB private.
- Tests: 84 unit + 42 integration checks.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.1.0

[0.1.0]: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.1.0