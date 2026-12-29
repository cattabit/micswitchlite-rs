# SPEC — micswitchlite-rs

Independent lightweight reimplementation of MicSwitch's feature set for Windows.
Not a clone: own code, own config format, own icons/sounds, no imported settings.

> User documentation: [README](README.md) · [Configuration](docs/CONFIGURATION.md) ·
> [Architecture](docs/ARCHITECTURE.md) · [Releasing](docs/RELEASING.md) ·
> [Changelog](CHANGELOG.md)

## Fixed decisions

| Item | Decision |
|---|---|
| Language / UI | Rust + `windows` crate, raw Win32 (no GUI framework) |
| Target metrics | exe <= 3 MB (goal 1.5 MB), idle RSS < 15 MB, start < 60 ms |
| Architecture | single exe, no plugins/DI; UI thread (windows + hooks), audio thread (COM STA) |
| Audio | Core Audio: `IMMDeviceEnumerator`, `IMMNotificationClient` + `IAudioEndpointVolumeCallback` (event-driven, 2 s fallback poll), `IAudioEndpointVolume` |
| Mute modes | ToggleMute, PushToTalk, PushToMute; initial state Any/Mute/Unmute |
| Hotkeys | Low-level hooks `WH_KEYBOARD_LL` + `WH_MOUSE_LL`; Click (toggle) and Hold; suppress; ignore modifiers; XButton1/2; separate hotkeys per action (main set + output set) |
| Notifications | WAV only (own tones synthesized in-project, custom files allowed); playback via WASAPI shared mode on selected `IMMDevice`; per-playback volume by sample scaling; no MP3 |
| Overlay | Own layered topmost window; lock = click-through; opacity; drag/resize; visibility Always/Never/WhenMuted/WhenUnmuted; `.ico`/`.png` icons only, no GIF; "live" indicator = blinking own icon drawn by app |
| Tray | `Shell_NotifyIcon`, state icon + menu (Show / Mute-Unmute / Check for updates... / Exit) |
| Settings UI | Raw Win32 controls + hotkey recorder |
| Config | Own JSON in `%APPDATA%\MicSwitchLite\config.json`; **portable mode**: `portable.txt` next to the exe switches it to `config.json` in the exe folder (no `%APPDATA%` writes, window title `MicSwitchLite (portable)`); `--config <path>` overrides both; no import of old MicSwitch config |
| Autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
| Single instance | Named mutex |
| Updater | Own WinHTTP updater against GitHub Releases (`latest/download/version.txt`, `latest/download/micswitchlite.exe.sha256`, `latest/download/micswitchlite.exe`; streaming SHA-256; running exe renamed to `micswitchlite.old.exe`, swapped in place, deleted next start; default feed `https://github.com/cattabit/micswitchlite-rs/releases/latest/download`, overridable via `--base`/`MICSWITCHLITE_UPDATE_BASE`) |
| Logging | Opt-in file log (`logging` config section: `enabled`, `file`, `max_size_kb`; local timestamps, rotation `<file>.log.old`; default `micswitchlite.log` next to the config) |
| Signing | None for v1; free path only — SignPath Foundation after public release; own SHA-256 in releases until then |
| CI | GitHub Actions workflows in repo (`ci.yml` on push/PR: fmt, clippy, tests, package + size gate, smoke metrics; `release.yml`: v* tag or manual button -> GitHub Release assets incl. portable ZIP). Local integration script `scripts/integration-tests.ps1` (50 checks) runs on a real desktop; a clean Windows VM pass is still TODO |
| Repo name | `micswitchlite-rs` (Forgejo origin; GitHub mirror/public later) |
| License | MIT (own code). No code, icons, sounds or docs copied from upstream; upstream is archived, unlicensed (all rights reserved), .NET 6 EOL |

## Feature parity checklist (target)

- [x] Core Audio: enumerate endpoints, mute/unmute/toggle, volume read/set (MVP CLI)
- [x] "All microphones" virtual target (apply mute + volume to every active input; newly plugged devices are picked up by the next operation)
- [x] React to external state changes and device hot-plug (`IMMNotificationClient`, endpoint volume callback) — event-driven via COM (`audio_events.rs`), 2 s poll kept as a safety net
- [x] Output device control: mute/unmute/toggle + volume up/down while held (config + settings UI + runtime wiring done)
- [x] Global hotkeys: toggle / push-to-talk / push-to-mute, suppress key, ignore modifiers, XButtons (engine + hooks done; CLI `listen`/`inject`)
- [x] Separate hotkeys per action (toggle, mute, unmute, PTT, PTM, output actions) at engine level; "advanced hotkeys" toggle and list UI pending
- [x] WAV notifications on mute/unmute, built-in tones, custom file, volume, output device selector (core done: synth/WAV/WASAPI/Notifier + CLI `play` and `--notify*`; the "play" button and settings UI come with the window)
- [x] Overlay window: icon by state, blinking live indicator, opacity, move/resize, lock (click-through), visibility modes (own SDF-rasterized glyph, no GIF; custom icon files / reset position pending the settings stage)
- [x] Output volume HUD in overlay for 2 s after change (7-segment digits + level bar + red slash on mute; driven by `IAudioEndpointVolumeCallback`; `overlay --hud` CLI preview)
- [x] Self-updater: own WinHTTP client against GitHub Releases (`version.txt`, `micswitchlite.exe.sha256`, `micswitchlite.exe`), version compare, streaming SHA-256, in-place rename swap, tray menu check/install/restart
- [x] Packaging + CI/release pipeline: icon + VERSIONINFO resources, `scripts/package.ps1` (size gate), `scripts/metrics.ps1`, GitHub Actions `ci.yml` + manual `release.yml`
- [x] Tray icon by state, context menu (Show / Mute-Unmute / Exit), minimize on close, start minimized
- [x] Settings window: device pickers, sliders, radios, hotkey capture buttons + clear, notification preview, auto-apply (own icon pickers/custom icon files not implemented)
- [x] Config persistence + defaults + validation (JSON, atomic write, serde defaults, validate())
- [x] Autostart toggle, single instance
- [x] Logging to file (opt-in `logging` config section, rotation, local timestamps)
- [x] Size gate <= 3 MB, smoke metrics (start/RSS) — release exe ~1 MB, `list input` median ~33 ms, tray idle ~13.7 MiB WS / 2.4 MiB private
- [x] Portable edition: `portable.txt` marker -> `config.json` next to the exe, `%APPDATA%` untouched, portable ZIP in release assets
- [x] Integration tests: `scripts/integration-tests.ps1` — 53 end-to-end checks (audio CLI, hooks via listen/inject, overlay geometry/pixel, tray app incl. hotkeys/sync/menu/exit, settings title version check and live RU language switch, portable mode, local updater feed, single instance); skips sections whose prerequisites are missing
- [x] Edge cases: sleep/resume re-applies runtime (hooks rebuilt, overlay raised, state re-read); saved overlay position ignored if its monitor is gone; notification output falls back to the default device when unplugged; console detached in app mode (no stray console window)

## UI/UX feedback round (done in 0.3.0)

- [x] Application version in the settings window title (`MicSwitchLite 0.3.0`)
- [x] Default Windows UI font everywhere (`NONCLIENTMETRICS.lfMessageFont`), no bold text
- [x] Native Windows group boxes (`BS_GROUPBOX`) with captions (Microphone, Notifications, Overlay, Application, Hotkeys, Output control)
- [x] Localization (`src/i18n.rs`): English, Russian, Ukrainian, Chinese (Simplified), Japanese, Korean, Spanish, French, German, Portuguese (BR), Italian, Turkish, Vietnamese, Indonesian, Hindi, Arabic, Hebrew, Sanskrit — language selector in settings, system-language default, mirrored RTL layout for Arabic/Hebrew (manual x-mirroring + `WS_EX_RTLREADING` so the title bar stays normal and Arabic shapes correctly); tray menu, tooltips, status line, device options and single-instance notice translated
- [x] Overlay size slider in 10 px steps (and drag-resize snapping to 10 px)

## Next up

- [ ] **Esc minimizes the settings window**: pressing Esc inside the settings window minimizes (hides) it, like the Close button with "minimize on close" — handy after a keyboard-only navigation pass; must not cancel hotkey capture (capture already owns Esc while active).
- [ ] **"Hide when minimized" option**: when the settings window is minimized, remove its taskbar button (hide the window, drop it from the taskbar/Alt-Tab); bring it back only through the tray icon (tray Show / double-click). A config flag plus a checkbox in the "Application" group.
- [ ] **Tooltips for every setting**: add a hover tooltip (native `TOOLTIPS_CLASS` control, `TTF_SUBCLASS`) explaining what each setting does, localized in all 18 UI languages — checkboxes, radios, combos, sliders and sound-format fields.
- [ ] **Keyboard-only navigation, tested**: verify every control can be reached sequentially with Tab in a sensible order (group boxes excluded, radios as a single tab stop with arrow keys), that Space toggles checkboxes/radios, arrows move sliders/combos, and add an integration check that walks the focus through all tab stops.
- [ ] **Transient on-screen state toast (Lenovo-style OSD)** — question/feature: on every actual microphone state change, pop up a large microphone badge centered horizontally in the lower quarter of the screen: mic turned ON → "live" microphone image fades in and dissolves smoothly; mic turned OFF → crossed-out (muted) microphone image at the same spot fades in and dissolves. Independent of the small corner overlay toggle (its own visibility/persistence, survives `overlay.enabled=false`), using the SDF rasterizer like the existing overlay/HUD (no image files). **Opt-in**: off by default, enabled by a separate checkbox in the settings window (e.g. "Show state indicator on screen"), persisted as its own config section (e.g. `state_toast { enabled: false }`).
- [ ] **Live mic state on the window/taskbar icon**: the settings window title-bar and taskbar icon must mirror the tray icon — show the crossed-out (muted) microphone while the mic is muted and the normal icon while live (switch via `WM_SETICON` using the rasterized `make_icon` HICONs, not a static resource icon).
- [ ] **Tray icon legibility**: make the tray icon slightly larger and draw the red "muted" slash a bit thicker so the state reads clearly at 16 px.
- [ ] **Notification ordering when sounds are enabled** (anti-leak to the other party): off→on (unmute) plays the confirmation sound first and only switches the mic on after playback finishes; on→off (mute) mutes the mic immediately and plays the confirmation sound afterwards. Applies only while notification sounds are enabled.
- [ ] **Tooltip for the sound spec format** in the settings window (`When muted:` / `When un-muted:` fields): explain `beep:440:90` — `beep:<frequency Hz>:<duration ms>` (e.g. tone 440 Hz = A4, duration 90 ms), plus the WAV/`@file` form.
- [ ] Localize the updater dialogs (still English)
- [ ] Custom icon files as an alternative to the rasterized glyph
- [x] Clean-VM integration test pass (Windows 10 1903 VM, VB-Cable loopback, 0.3.0 MSVC asset without VC++ Redistributable): 53 passed / 0 failed / 0 skipped
- [ ] SignPath signing

## Work plan (phases)

| # | Phase | Est. |
|---|---|---|
| 0 | Spec & decisions (this document) | done |
| 1 | Core Audio skeleton + CLI (list/state/mute/unmute/toggle/volume) + tests | done (MVP) |
| 2 | Hotkeys: hook thread, gesture parser, Click/Hold, suppress, mouse XButtons; full hotkey set + output-volume hotkeys | done |
| 3 | WAV notifications (own tones) + WASAPI playback to selected endpoint | done |
| 4 | Overlay window (layered, drag/resize/lock, visibility modes, blink, custom icons) | done |
| 5 | Main settings window (raw Win32), tray, config JSON, autostart, single instance, "all microphones" | done |
| 6 | Updater (GitHub Releases via WinHTTP), packaging, CI/release pipeline, size metrics | done |
| 7 | Integration tests, edge cases (sleep/resume, multi-monitor), portable edition, documentation, polish | done (local integration script + docs; clean-VM/VB-Cable pass still open) |

## Known constraints / pitfalls

- Low-level hooks require a message loop on the installing thread; callback must
  be < ~300 ms (only match + post message to audio thread).
- LL hooks do not see secure desktop (UAC, Ctrl+Alt+Del, lock screen).
- COM: STA; endpoints can disappear (hot-unplug) - all calls fallible.
- Overlay: multi-monitor + DPI awareness; restore position only if the monitor exists (implemented via `MonitorFromRect` + `MONITOR_DEFAULTTONULL`).
- No admin rights required by the app; no UAC prompt.
- Unsigned exe: SmartScreen "Run anyway" expected until SignPath signing is set up.