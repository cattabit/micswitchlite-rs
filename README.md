# MicSwitchLite (Rust)

Lightweight Windows microphone mute/unmute utility. Independent reimplementation,
inspired by [iXab3r/MicSwitch](https://github.com/iXab3r/MicSwitch) (no code or
assets taken from it).

**Status:** stages 1–5 done — full tray application: settings window, tray icon, global hotkeys, WAV notification sounds, overlay, JSON config, autostart, single instance, "all microphones" mode. Release binary ~0.58 MB.

## Current capabilities

- Enumerate active input (microphone) and output endpoints with state:
  default marker, mute flag, master volume.
- Mute / unmute / toggle the default endpoint or any endpoint matched by exact
  id or friendly-name substring.
- Set master volume of an endpoint (0–100).
- Global hotkeys via `WH_KEYBOARD_LL` + `WH_MOUSE_LL` hooks on a dedicated
  message-loop thread: multiple gestures per action, mouse buttons (incl.
  XButton1/2), Click (toggle) and Hold (push-to-talk / push-to-mute / volume
  repeat) modes, key suppression, `ignore_modifiers`, auto-repeat filtering.
  `listen` applies an action on hotkey edges; `inject` sends synthetic input
  for end-to-end testing.
- Notification sounds on mic state change: own synthesized tones
  (`beep:<freq_hz>[:<ms>]`, defaults 440 Hz mute / 660 Hz unmute) or WAV files
  (PCM 8/16/24/32-bit and IEEE float 32/64-bit, plain or extensible) played
  via WASAPI shared mode to the default or a selected render endpoint, with
  per-playback volume (sample scaling). No MP3, no audio assets shipped.
- Always-on-top overlay (`overlay`, or `listen --overlay`): layered
  per-pixel-alpha window (WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW |
  WS_EX_NOACTIVATE), no GUI framework and no image assets — the glyph is
  rasterized in code by signed-distance functions (mic glyph, red slash when
  muted, blinking green dot while live, faint resize-grip arc). Drag to move,
  drag the bottom-right quadrant to resize (24–300 px, square), double-click
  toggles click-through lock (WS_EX_TRANSPARENT); opacity via constant alpha;
  visibility modes always / never / when-muted / when-unmuted.
- Tray application (`micswitchlite` without arguments, or `app`): single
  instance (named mutex), tray icon generated from the same rasterized glyph
  with state tooltip and menu (Show main window / Mute-Unmute / Exit app),
  raw-Win32 settings window with auto-apply (device combos, mute-mode radios,
  hotkey capture buttons, advanced and output hotkeys, notification sounds
  with Play preview, overlay controls, output control, minimize-on-close,
  start-minimized, run-at-login), JSON config in `%APPDATA%\MicSwitchLite\
  config.json` (atomic write, defaults for missing fields, validation),
  autostart via `HKCU\...\Run`, microphone state polling (500 ms) so external
  changes from Windows sound settings / other tools keep tray, overlay and
  settings window in sync, and an "all microphones" target that applies
  mute/volume to every active input endpoint.
- Pure Win32 via the `windows` crate: COM is initialized per call (STA), only
  system DLLs are imported (no runtime dependencies).

## Usage

```
micswitchlite list [input|output]
micswitchlite state [input|output] [--device <id|name>]
micswitchlite mute [input|output] [--device <id|name>]
micswitchlite unmute [input|output] [--device <id|name>]
micswitchlite toggle [input|output] [--device <id|name>]
micswitchlite volume <0-100> [input|output] [--device <id|name>]

micswitchlite play <sound> [--device <id|name>] [--volume <0-100>]

micswitchlite listen --hotkey "Ctrl+Shift+M" [--hotkey "Alt+M"]
                     [--action mic-toggle|mic-ptt|mic-ptm|out-toggle
                        |out-mute|out-unmute|out-vol-up|out-vol-down]
                     [--no-suppress] [--ignore-modifiers] [--once]
                     [--max-seconds N]
                     [--notify] [--notify-mute <sound>] [--notify-unmute <sound>]
                     [--notify-output <id|name>] [--notify-volume <0-100>]
                     [--overlay] [--overlay-pos X,Y] [--overlay-size PX]
                     [--overlay-opacity 0-100] [--overlay-locked]
micswitchlite overlay [--pos X,Y] [--size PX] [--opacity 0-100] [--locked]
                      [--muted] [--visibility always|never|when-muted|when-unmuted]
                      [--max-seconds N]
micswitchlite inject --key "Ctrl+Shift+M" [--hold-ms 100]
micswitchlite capture [--max-seconds N]

micswitchlite [app] [--config <path>] [--show] [--max-seconds N]
```

`overlay` shows the always-on-top indicator; without `--pos` it appears in the
top-right corner of the primary screen. In `listen`, `--overlay` makes the
indicator follow the microphone state. Double-click toggles click-through
lock (unlock it again via the "Lock overlay" checkbox in the settings window).

Running `micswitchlite` with no arguments (or `app`) starts the tray
application with the settings window, hotkeys, overlay and sounds configured
from `%APPDATA%\MicSwitchLite\config.json`; `--config <path>` overrides the
config file, `--show` opens the settings window, `--max-seconds N` exits
automatically (useful for tests). All settings apply immediately as you edit
them in the window.

`<sound>` is `beep:<freq_hz>[:<ms>]` (built-in synthesized tone) or a path to a
PCM/IEEE-float `.wav` file. With `--notify` (or any `--notify-*` sound flag) a
sound plays when the microphone state actually changes.

Default flow is `input`; without `--device` the default endpoint is used.
Hotkey gestures: `Ctrl+Shift+M`, `Alt+XButton1`, `F11`, `MediaPlayPause`, `Win+...`.
Hotkeys are suppressed by default (`--no-suppress` lets the key through).

Quick self-test in two shells:

```
# shell 1
micswitchlite listen --hotkey "Ctrl+Alt+Shift+F11" --action mic-toggle
# shell 2
micswitchlite inject --key "Ctrl+Alt+Shift+F11"
```

## Build

Requirements: Rust (stable) and a linker for the target.

- Windows MSVC: Rust toolchain `x86_64-pc-windows-msvc` + Visual Studio Build Tools.
- Windows GNU (no Visual Studio needed, what the MVP was developed with):
  Rust toolchain `x86_64-pc-windows-gnu` + WinLibs/MinGW-w64 (`gcc`, `dlltool`, `ld` in PATH).

```
cargo build --release
cargo test
cargo clippy -- -D warnings
```

Release profile is tuned for size (`opt-level = "z"`, LTO, strip, panic=abort).

## Planned (see SPEC.md)

Output volume HUD in the overlay, custom icon files, file logging; later:
GitHub Releases updater, SignPath Foundation signing and the CI/release
pipeline.

## License

MIT — see [LICENSE](LICENSE).
