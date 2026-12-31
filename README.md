# MicSwitchLite

Lightweight Windows tray utility to mute / unmute the microphone with global
hotkeys, an always-on-top state overlay, notification sounds and full output
device control.

An independent reimplementation *inspired by*
[iXab3r/MicSwitch](https://github.com/iXab3r/MicSwitch) — no code, icons,
sounds or documentation were taken from it. Pure Win32 via the `windows`
crate, a single ~1 MB executable, no runtime dependencies, no installer.

> **Documentation index**
> [Configuration](docs/CONFIGURATION.md) ·
> [Architecture](docs/ARCHITECTURE.md) ·
> [Releasing](docs/RELEASING.md) ·
> [Code signing](docs/SIGNPATH.md) ·
> [Changelog](CHANGELOG.md) ·
> [Design spec](SPEC.md)

## Table of contents

- [Screenshots and demo](#screenshots-and-demo)
- [Features](#features)
- [Quick start](#quick-start)
- [Downloads and editions](#downloads-and-editions)
- [Portable mode](#portable-mode)
- [CLI reference](#cli-reference)
- [Hotkeys and actions](#hotkeys-and-actions)
- [Notification sounds](#notification-sounds)
- [Overlay](#overlay)
- [Configuration](#configuration)
- [Self-updater](#self-updater)
- [Building from source](#building-from-source)
- [Testing](#testing)
- [CI and releases](#ci-and-releases)
- [Project metrics](#project-metrics)
- [Roadmap](#roadmap)
- [License](#license)

## Screenshots and demo

**Settings window** — native group boxes, default Windows font, localized in 18
languages (Arabic and Hebrew switch to a mirrored RTL layout):

| English | Русский |
|---|---|
| ![Settings — English](docs/media/settings-en.png) | ![Settings — Русский](docs/media/settings-ru.png) |
| **Deutsch** | **العربية (RTL)** |
| ![Settings — Deutsch](docs/media/settings-de.png) | ![Settings — العربية](docs/media/settings-ar.png) |

**Pick the switchable microphone, activation mode and advanced hotkeys** —
demo: open the Microphone list, pick *All microphones*, switch the activation
mode to *Push-to-talk* (push-to-mute and per-action hotkeys are on the right):

![Settings tour](docs/media/settings-tour.gif)

**Live language switch** — changing the language re-renders the window at once
(EN → RU → DE → AR; Arabic flips the layout mirror):

![Language switch](docs/media/language-switch.gif)

**State feedback**:

| | |
|---|---|
| ![Title-bar/taskbar icon follows the mic state](docs/media/window-icon.gif) Title-bar & taskbar icon follow the mic state | ![Corner overlay](docs/media/overlay-toggle.gif) Corner overlay: blinking green dot while live → red slash while muted |
| ![State toast](docs/media/state-toast.gif) Opt-in state toast (Lenovo-style OSD, 80 px): muted → live, fade in / fade out | ![Volume HUD](docs/media/volume-hud.gif) Volume HUD on the overlay: speaker = system volume (wheel over the right half, requires **Enable output control**), microphone = mic volume (wheel over the left half, requires **Control microphone volume**) |

## Features

| Area | What it does |
|---|---|
| **Microphone control** | Mute / unmute / toggle one endpoint, the default endpoint, or *all microphones* at once; master volume read and set (0–100). |
| **Output control** | Optional hotkeys for the playback device: mute, unmute, toggle, volume up / down while held. |
| **Global hotkeys** | Low-level keyboard and mouse hooks (`WH_KEYBOARD_LL` + `WH_MOUSE_LL`): combinations like `Ctrl+Alt+M`, function keys, media keys, mouse buttons incl. XButton1/2; Click (toggle) and Hold (push-to-talk / push-to-mute / volume repeat) modes; key suppression; `ignore_modifiers`. |
| **Hotkey capture** | Click a hotkey button in the settings window and press the combination — no typing needed (Esc cancels). |
| **Notification sounds** | Synthesized tones (`beep:<hz>:<ms>`) or your own PCM / IEEE-float `.wav` files, played through WASAPI shared mode on the default or a selected output device, with per-playback volume. |
| **Overlay** | Always-on-top layered window with per-pixel alpha, rasterized in code (no image assets): microphone glyph, red slash when muted, blinking green dot while live. When the watched output volume or mute changes, a 2-second HUD (7-segment percentage digits, level bar, red slash on mute, speaker/microphone pictogram showing which volume is changing) replaces the microphone icon. **Mouse wheel over the icon**: right half adjusts system output volume, left half adjusts microphone volume (5% per notch), shown on the same HUD; the halves respect the settings options — the microphone half works only when *Control microphone volume* is enabled, the output half only when *Enable output control* is enabled (a disabled half ignores the wheel and lets the scroll pass through); works while locked (click-through) through a low-level mouse hook. Drag to move, resize from the bottom-right corner (24–300 px, default 80 px), double-click to lock click-through, opacity, visibility modes. |
| **Tray application** | Tray icon with state tooltip and menu (Show main window / Mute-Unmute / Check for updates / Exit), raw-Win32 settings window with auto-apply, minimize-on-close, start-minimized. |
| **Config** | JSON file with validation and atomic saves — in `%APPDATA%\MicSwitchLite\config.json` or next to the exe in [portable mode](#portable-mode). Changes made elsewhere (Windows sound settings, other tools, device hot-plug) are delivered instantly through Core Audio COM callbacks (`IMMNotificationClient` + `IAudioEndpointVolumeCallback`, 2 s poll as a safety net) and synced everywhere. |
| **File logging** | Opt-in JSON (`logging.enabled`): local-timestamped log next to the config (`micswitchlite.log`, rotated to `.log.old`) with hotkey, audio-event, tray and error records. |
| **Autostart** | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` toggle in the settings window. |
| **Single instance** | Named mutex; a second launch shows an "already running" notice. |
| **Self-updater** | Own WinHTTP client against GitHub Releases: version check, SHA-256 verification (own implementation), in-place swap of the running exe, restart. Available in the tray menu and as `micswitchlite update`. |
| **Portable edition** | Release ZIP whose settings live next to the exe; no `%APPDATA%` writes. |

## Quick start

1. Download `micswitchlite.exe` (or the portable ZIP — see below).
2. Run it: the tray icon appears and the settings window opens. The default
   hotkey is **Ctrl+Alt+M** (toggle mute).
3. Pick your microphone, adjust the hotkey / overlay / sounds, close the
   window — everything is applied immediately.
4. Right-click the tray icon for quick actions and **Exit**.

The settings window can be reopened by double-clicking the tray icon or via
*Show main window* in the tray menu.

## Downloads and editions

**Direct downloads (always the newest release):**

| Platform | Standalone exe | Portable ZIP (settings next to the exe) |
|---|---|---|
| Windows x64 | [`micswitchlite.exe`](https://github.com/cattabit/micswitchlite-rs/releases/latest/download/micswitchlite.exe) | [`MicSwitchLite-portable.zip`](https://github.com/cattabit/micswitchlite-rs/releases/latest/download/MicSwitchLite-portable.zip) |
| Windows ARM64 | [`micswitchlite-arm64.exe`](https://github.com/cattabit/micswitchlite-rs/releases/latest/download/micswitchlite-arm64.exe) | [`MicSwitchLite-arm64-portable.zip`](https://github.com/cattabit/micswitchlite-rs/releases/latest/download/MicSwitchLite-arm64-portable.zip) |

> **Code signing:** Windows releases are code signed through the SignPath
> Foundation program — free code signing provided by
> [SignPath.io](https://signpath.io), certificate by
> [SignPath Foundation](https://signpath.org).

Each direct download has a `.sha256` sibling (for example
[`micswitchlite.exe.sha256`](https://github.com/cattabit/micswitchlite-rs/releases/latest/download/micswitchlite.exe.sha256));
version-pinned assets (`MicSwitchLite-<ver>-portable.zip`,
`MicSwitchLite-<ver>-arm64-portable.zip`, checksums) live on the
[Releases page](https://github.com/cattabit/micswitchlite-rs/releases).
The ARM64 build is a native `aarch64-pc-windows-msvc` executable (static CRT,
no Visual C++ Redistributable needed); the x64 build also runs on Windows 11
on ARM under emulation.

| Asset | Contents | Settings location |
|---|---|---|
| `micswitchlite.exe` | Standalone Windows x64 binary (icon and version info embedded). | `%APPDATA%\MicSwitchLite\config.json` |
| `micswitchlite-arm64.exe` | Standalone Windows ARM64 binary. | `%APPDATA%\MicSwitchLite\config.json` |
| `micswitchlite.exe.sha256`, `micswitchlite-arm64.exe.sha256` | SHA-256 checksums of the executables (`sha256sum` format). | — |
| `version.txt` | Version string read by the updater. | — |
| `MicSwitchLite-<ver>-portable.zip` | x64 portable: `micswitchlite.exe`, `portable.txt`, `README.txt`. | `config.json` in the same folder as the exe |
| `MicSwitchLite-<ver>-arm64-portable.zip` | ARM64 portable build, same layout. | `config.json` in the same folder as the exe |
| `MicSwitchLite-portable.zip`, `MicSwitchLite-arm64-portable.zip` | Stable-named copies of the versioned portable ZIPs (for the direct download links). | — |

Verify a download before running it:

```powershell
Get-FileHash .\micswitchlite.exe -Algorithm SHA256
Get-Content .\micswitchlite.exe.sha256   # compare the hashes
```

## Portable mode

The portable ZIP ships a `portable.txt` marker next to the executable. While
that file exists, MicSwitchLite stores its settings in `config.json` **in the
same folder as the exe** and leaves `%APPDATA%` untouched. Delete `portable.txt`
to switch back to the standard per-user config.

- `config.json` is created next to the exe on first launch.
- The settings window title shows `MicSwitchLite (portable)`.
- `--config <path>` overrides the location in both modes.
- Updating works the same way (tray menu → *Check for updates...*): the exe in
  the portable folder is replaced in place and your `config.json` / marker stay
  where they are.
- *Run at login* still uses `HKCU\...\Run` pointing at the portable exe.

## CLI reference

Running with no arguments (or `app`) starts the tray application; every other
command is a one-shot CLI action that prints to stdout.

```
micswitchlite [app] [--config <path>] [--show] [--max-seconds <N>]

micswitchlite list [input|output]
micswitchlite state [input|output] [--device <id|name>]
micswitchlite mute [input|output] [--device <id|name>]
micswitchlite unmute [input|output] [--device <id|name>]
micswitchlite toggle [input|output] [--device <id|name>]
micswitchlite volume <0-100> [input|output] [--device <id|name>]

micswitchlite listen --hotkey <gesture> [--hotkey <gesture>...]
                     [--action <name>] [--no-suppress] [--ignore-modifiers]
                     [--once] [--max-seconds <N>]
                     [--notify] [--notify-mute <sound>] [--notify-unmute <sound>]
                     [--notify-output <id|name>] [--notify-volume <0-100>]
                     [--overlay] [--overlay-pos X,Y] [--overlay-size PX]
                     [--overlay-opacity 0-100] [--overlay-locked]
micswitchlite overlay [--pos X,Y] [--size PX] [--opacity 0-100] [--locked]
                      [--muted] [--visibility always|never|when-muted|when-unmuted]
                      [--hud <0-100>] [--hud-kind out|mic]
                      [--no-wheel-mic] [--no-wheel-output] [--max-seconds N]
micswitchlite play <sound> [--device <id|name>] [--volume <0-100>]
micswitchlite inject --key <gesture> [--hold-ms <ms>]
micswitchlite capture [--max-seconds <N>]
micswitchlite icon --out <path> [--muted]

micswitchlite update [--check] [--install] [--force] [--restart]
                     [--base <url>] [--timeout <seconds>]

micswitchlite --version | --help
```

| Command | Notes |
|---|---|
| `list` | Active endpoints with `*` on the default device, `[live ]` / `[MUTED]` state and volume. |
| `state` / `mute` / `unmute` / `toggle` / `volume` | Flow defaults to `input`. `--device` matches an exact endpoint id, a case-insensitive substring of the friendly name, or `all` (= every active endpoint). |
| `play` | Play `beep:<freq_hz>[:<ms>]` or a `.wav` file; `--device`, `--volume`. |
| `listen` | Installs global hooks and runs `--action` when a hotkey fires (hotkey testing / headless use). `--once` stops after the first press; `--max-seconds N` auto-exits. |
| `overlay` | Shows the overlay standalone; `--hud <0-100>` previews the volume HUD (`--hud-kind out|mic` picks the speaker or microphone pictogram); `--no-wheel-mic` / `--no-wheel-output` disable a wheel half; `--max-seconds N` closes it. |
| `inject` | Sends synthetic input (`SendInput`) — used to test hotkeys end-to-end. |
| `capture` | Waits for the next gesture and prints it (Esc cancels). |
| `icon` | Writes the multi-size `.ico` asset from the internal rasterizer. |
| `update` | Self-updater (see [Self-updater](#self-updater)). |
| `app` | Tray application: `--config <path>`, `--show` (open the settings window at start), `--max-seconds N` (auto-exit, for tests). |

Examples:

```powershell
micswitchlite list input                       # show microphones
micswitchlite toggle --device all              # mute/unmute every active microphone
micswitchlite play "beep:440:120" --volume 70  # sound check
micswitchlite icon --out icons\micswitchlite.ico --muted
```

Quick hook self-test in two shells (default flow is `input`):

```
# shell 1
micswitchlite listen --hotkey "Ctrl+Alt+Shift+F11" --action mic-toggle --once --max-seconds 10
# shell 2
micswitchlite inject --key "Ctrl+Alt+Shift+F11"
```

## Hotkeys and actions

Gesture syntax: modifiers separated by `+`, then a key —
`Ctrl+Alt+M`, `Alt+Shift+XButton1`, `F11`, `MediaPlayPause`, `MouseMiddle`,
`XButton2`, `Win+Shift+F9`. Supported modifiers: `Ctrl`, `Alt`, `Shift`, `Win`.

| Action name | Behaviour |
|---|---|
| `mic-toggle` | Toggle microphone mute (Click). |
| `mic-mute` / `mic-unmute` | Explicit mute / unmute (Click). |
| `mic-ptt` | Push-to-talk: unmuted while held (Hold). |
| `mic-ptm` | Push-to-mute: muted while held (Hold). |
| `out-toggle`, `out-mute`, `out-unmute` | Output device mute control (Click). |
| `out-vol-up`, `out-vol-down` | Output volume by 1 % steps (every 10 ms) while held (Hold, repeats). |

Each hotkey slot (main, alternative, advanced and output sets) has its own
`suppress` (swallow the key press) and `ignore_modifiers` (match the key
regardless of held modifiers) flags. Hold actions follow the push state:
release always restores.

Default gesture: `Ctrl+Alt+M` → `mic-toggle`.
The settings window has five *advanced* slots (toggle / mute / unmute /
push-to-talk / push-to-mute) and five *output control* slots.

## Notification sounds

A sound is either a synthesized tone or a WAV file:

```
beep:<freq_hz>[:<duration_ms>]      e.g. beep:440:90 (mute) / beep:660:90 (unmute)
C:\sounds\ding.wav                  PCM 8/16/24/32-bit or IEEE float 32/64-bit, plain or EXTENSIBLE
```

- Played through WASAPI shared mode on the default output device or a chosen
  one; resampled / channel-mapped to the device mix format.
- Per-playback volume by sample scaling.
- **Bluetooth A2DP/HFP output:** Bluetooth sinks drop the first ~100–250 ms
  of a freshly started stream while the wireless link wakes from idle. Short
  clips (< 500 ms) played on a Bluetooth endpoint are therefore preceded by
  250 ms of silence, so the tone itself lands after the link is awake (wired
  endpoints play unchanged; longer sounds need no lead-in).
- A sound plays only when the microphone state *actually* changes (repeated
  "mute" on an already muted mic is silent).
- Newest request wins (no queue pile-up). If the chosen output device is
  unplugged, playback falls back to the default device.
- WAV files are limited to 60 s; no MP3.

## Overlay

- Layered, topmost, non-activating tool window with per-pixel alpha; the
  glyph is rasterized in code from signed-distance functions — no image assets.
- States: red slash = muted, blinking green dot = live.
- Drag anywhere to move; drag the bottom-right corner to resize
  (24–300 px, square); double-click toggles click-through lock.
- Options: enabled, opacity 10–100 %, size, lock, visibility
  `always` / `never` / `when-muted` / `when-unmuted`.
- Output-volume HUD: a 2-second overlay card with the percentage, a level bar
  and a red slash when the output is muted. It is driven by Core Audio
  `OnNotify` events, so it also appears when the volume is changed from the
  Windows volume flyout or another app.
- A saved position on a disconnected monitor is ignored on start (the overlay
  falls back to its default top-right corner).
- After sleep / resume the runtime re-applies its settings, rebuilding hooks
  and raising the overlay back to topmost.

## Configuration

Full reference with every field and default:
**[docs/CONFIGURATION.md](docs/CONFIGURATION.md)**.

- Default file: `%APPDATA%\MicSwitchLite\config.json` (or `config.json` next to
  the exe in portable mode); `--config <path>` overrides it.
- Missing fields fall back to defaults; malformed content is reported and
  defaults are used; invalid values are rejected on save (the settings window
  shows `Not applied: <reason>`).
- Writes are atomic (temp file + rename).
- The settings window edits this file live; you can also edit it by hand and
  restart the app.
- File logging: set `"logging": { "enabled": true }` to write
  `micswitchlite.log` next to the config file (rotates to `.log.old` at
  `max_size_kb`, default 512).

## Self-updater

- Feed base URL: `https://github.com/cattabit/micswitchlite-rs/releases/latest/download`
  (override with `--base <url>` or the `MICSWITCHLITE_UPDATE_BASE` env var —
  convenient for local tests).
- Assets read: `version.txt`, `micswitchlite.exe.sha256`, `micswitchlite.exe`.
- Check: `micswitchlite update --check` → `update available: 0.1.0 -> 0.2.0`
  or `up to date: …`.
- Install: `micswitchlite update --install` (add `--force` to reinstall the
  same version, `--restart` to relaunch after install).
- In the tray app: *Check for updates...* → dialog with *Yes/No* → download,
  verify, swap the exe in place (old build kept as `micswitchlite.old.exe`
  until the next start), restart and wait for the old process to exit.
- Verification: the download is hashed while streaming and compared with the
  `.sha256` file before anything is touched; only an `MZ` image is swapped in.
- Every step was tested against a local HTTP feed (see `scripts/integration-tests.ps1`).

## Building from source

Requirements: Rust stable (`rust-version = 1.85` in `Cargo.toml`) and a
linker:

- **Windows GNU** (used for development, no Visual Studio needed):
  `x86_64-pc-windows-gnu` + WinLibs / MSYS2 MinGW-w64 (`gcc`, `dlltool`,
  `windres`, `ld` on `PATH`).
- **Windows MSVC**: `x86_64-pc-windows-msvc` + Visual Studio Build Tools
  (the build script locates `rc.exe` in the Windows SDK via `embed-resource`).

```powershell
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
```

- Release profile is tuned for size: `opt-level = "z"`, LTO, one codegen unit,
  `panic = "abort"`, stripped.
- `build.rs` embeds the application icon (`assets/micswitchlite.ico`, generated
  by `micswitchlite icon --out …`) and a `VERSIONINFO` resource kept in sync
  with `Cargo.toml`. GNU toolchains call `windres`; MSVC uses `rc.exe` through
  `embed-resource`.
- Dependencies: `windows 0.101` + `windows-core 0.101` (raw Win32 bindings and
  the `#[implement]` COM macro), `serde` / `serde_json` (config). Everything
  else — SHA-256, WAV decoder, tone synth, rasterizer, updater, HTTP, logging —
  is implemented in this repository.

## Testing

- **Unit tests** — `cargo test` (99 tests): gesture parsing, action state
  machine, audio helpers, WAV parsing, sinc resampler, rasterizer invariants,
  config defaults/validation/portable paths, i18n tables (18 languages × all
  keys, placeholder slots, RTL flags, LANGID mapping), size snapping to 10 px,
  state-toast fade curve and position, SHA-256 vectors, version comparison,
  URL parsing, icon container layout, updater helpers.
- **Integration tests** — `scripts/integration-tests.ps1` drives the release
  binary end to end on a real desktop (78 checks):
  - audio CLI roundtrips (mute/unmute/toggle/volume/play, state restored),
  - global hotkeys via `listen` + `inject` (click, push-to-mute hold,
    XButton, Pause),
  - overlay window geometry, muted pixel, HUD `--hud` preview and clean shutdown,
  - tray application: settings window, hotkey toggling, checkbox sync from
    hotkeys and from external CLI changes, advanced hotkey capture (auto-enables
    advanced hotkeys), tray menu toggle, output-volume hotkey, minimize-on-close,
    tray Show, clean exit, config persistence, opt-in file logging, COM audio
    events for external mute changes and the HUD event, version in the window
    title, live language switch (rebuilds the window in Russian), tooltip
    control ownership, Tab walking all 52 tab stops in order, Esc hiding and
    tray restore, Hide-when-minimized, opt-in state toast appearing/fading,
    window icon switching with mic state, pre-unmute anti-leak ordering log,
    state toast CLI preview (--toast), overlay mouse-wheel volume control on both halves incl. locked/click-through overlay and gating by the two volume-control options,
  - portable mode: title suffix, config created next to the exe, `%APPDATA%`
    untouched,
  - updater against a local HTTP feed (`--check`, `--install` with checksum,
    old build cleanup),
  - single-instance dialog and its dismissal.
  Sections whose prerequisites are missing (no audio device, non-interactive
  session, no Python for the feed server) are skipped, not failed.
  Use `-SkipUi` on headless machines (CI smoke runs) and `-KeepTemp` to inspect
  logs.
- **Packaging + metrics** — `scripts/package.ps1` (release build, `dist/`
  assets, size gate 3 MiB) and `scripts/metrics.ps1` (size, start time, idle
  memory).

## CI and releases

Workflows live in `.github/workflows`; details in
[docs/RELEASING.md](docs/RELEASING.md).

| Workflow | Trigger | Steps |
|---|---|---|
| `ci.yml` | push / PR / manual | `cargo fmt --check`, clippy (`-D warnings`), tests, package (size gate), smoke metrics, upload `dist/` artifact. |
| `release.yml` | `v*` tag **or** manual *Run workflow* button (optional tag) | package, verify tag == `Cargo.toml` version, create or update the GitHub release with all `dist/` assets (exe, checksums, `version.txt`, portable ZIP). |

Releases are published at
`github.com/cattabit/micswitchlite-rs/releases`; the updater consumes the
`latest/download` redirect.

Published: https://github.com/cattabit/micswitchlite-rs/releases/tag/v0.4.7

## Project metrics

Measured on the development machine (Windows 11, GNU toolchain), release build:

| Metric | Value | Target |
|---|---|---|
| Executable size | x64: 1,222,144 bytes (~1193.5 KiB) GNU build, 1,221,120 bytes (~1192.5 KiB) CI MSVC build (0.4.7); ARM64: 1,171,456 bytes (~1144 KiB) MSVC build | ≤ 3 MiB gate (goal 1.5 MiB) | ≤ 3 MiB gate (goal 1.5 MiB) | ≤ 3 MiB gate (goal 1.5 MiB) | ≤ 3 MiB gate (goal 1.5 MiB) | ≤ 3 MiB gate (goal 1.5 MiB) | ≤ 3 MiB gate (goal 1.5 MiB) | ≤ 3 MiB gate (goal 1.5 MiB) |
| Portable ZIP | x64 432,153 bytes, ARM64 408,294 bytes (CI 0.4.7) | — | — | — | — | — | — | — |
| `list input` start time | median 32.5 ms (first run after build ~120 ms incl. AV scan) | < 60 ms warm |
| Tray app idle memory | 14.1 MiB working set / 2.5 MiB private | < 15 MiB |
| Unit tests | 105 | — |
| Integration checks | 78 | — |

Size history by stage: 301 KB (MVP CLI) → 371 KB (+ hotkeys) → 409→425 KB
(+ sounds, overlay) → 576 KB (+ tray app, settings, config, serde) →
1,030 KB (+ updater, WinHTTP, icon/version resources) → 1,036 KB (+ volume HUD,
file logging, COM audio events) → 1,097 KB (+ 18 UI languages, group boxes,
default Windows font) → 1,188 KB (+ tooltips, state toast, updater dialog
strings, keyboard navigation, live window icon).

## Roadmap

Done in 0.4.0 (backlog round):

- Esc hides (minimizes) the settings window; hotkey capture keeps its own Esc.
- "Hide when minimized": drop the taskbar button while minimized; restore from
  the tray icon.
- Hover tooltips explaining every setting (localized, native tooltip control),
  including the sound spec format (`beep:440:90` = tone Hz : duration ms).
- Keyboard-only navigation: Tab reaches every control in order (52 tab stops,
  radio group as one stop), verified by an integration test.
- Transient on-screen mic state toast (Lenovo OSD style), opt-in via its own
  checkbox (`state_toast.enabled`, off by default).
- Live microphone state on the window title-bar and taskbar icon.
- Tray icon: bigger glyph and thicker red "muted" slash.
- Notification ordering when sounds are enabled: unmuting plays the
  confirmation sound first and switches the mic on after playback; muting
  switches the mic off first and plays the sound afterwards.
- Localized updater dialogs.
- Custom `.ico` files via config (`icons.live`, `icons.muted`).

Done in 0.4.5:

- Mouse-wheel control on the overlay icon: right half scrolls system (output)
  volume, left half scrolls microphone volume (5% per notch), with the
  on-icon volume HUD (speaker / microphone pictogram) showing which one is
  changing; implemented with a low-level mouse hook so it also works while
  the overlay is locked (click-through).

Done in 0.4.6:

- The overlay mouse wheel now respects the settings options: the microphone
  half only works when *Control microphone volume* is enabled and the output
  half only when *Enable output control* is enabled; a disabled half ignores
  the wheel and does not swallow it. The *Control microphone volume* checkbox
  is now persisted (`mic_volume_enabled`, off by default) and enables or
  disables the microphone volume slider.

Next:

- Backlog: optional system media pause/resume — an option to pause system
  media playback ("pause") when the microphone is turned on (unmuted), and a
  separate option to resume previously paused playback ("play") when the
  microphone is turned off (muted); only media paused by MicSwitchLite would
  be resumed.
- Code signing via SignPath Foundation (application submitted, awaiting review)

Verified on a clean Windows 10 1903 VM (VB-Cable loopback, no VC++
Redistributable installed): `scripts/integration-tests.ps1` → **53 passed,
0 failed, 0 skipped** with the 0.3.0 MSVC release asset (0.4.0 re-run 65/65; 0.4.7 local 78/78).

## License

MIT — see [LICENSE](LICENSE).

MicSwitchLite is an independent project inspired by
[iXab3r/MicSwitch](https://github.com/iXab3r/MicSwitch); it shares no code,
assets or configuration format with it.