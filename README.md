# MicSwitchLite (Rust)

Lightweight Windows microphone mute/unmute utility. Independent reimplementation,
inspired by [iXab3r/MicSwitch](https://github.com/iXab3r/MicSwitch) (no code or
assets taken from it).

**Status:** stages 1–2 done — Core Audio CLI and global hotkeys over low-level hooks (still a CLI prototype, no tray/UI yet). Release binary ~0.3 MB.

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

micswitchlite listen --hotkey "Ctrl+Shift+M" [--hotkey "Alt+M"]
                     [--action mic-toggle|mic-ptt|mic-ptm|out-toggle
                        |out-mute|out-unmute|out-vol-up|out-vol-down]
                     [--no-suppress] [--ignore-modifiers] [--once]
                     [--max-seconds N]
micswitchlite inject --key "Ctrl+Shift+M" [--hold-ms 100]
```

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

Tray icon, global hotkeys (low-level keyboard/mouse hooks, Hold/Click modes),
WAV notifications, always-on-top overlay (no GIF), settings window in raw Win32,
config JSON, autostart; later: GitHub Releases updater and SignPath Foundation
signing.

## License

MIT — see [LICENSE](LICENSE).
