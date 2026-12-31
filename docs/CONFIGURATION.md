# Configuration reference

MicSwitchLite stores all settings in one JSON file, written atomically by the
application and edited live from the settings window.

## Where the file lives

| Situation | Config path |
|---|---|
| Standard build | `%APPDATA%\MicSwitchLite\config.json` |
| Portable build (`portable.txt` next to the exe) | `config.json` in the same folder as the exe |
| `--config <path>` (CLI / `app --config`) | the given path |

The portable marker is checked against the directory of the *running*
executable, so the same binary can be used in both modes.

### Loading rules

- Missing file → defaults are used and the file is created on startup.
- Missing fields inside a section → filled with defaults (every struct is
  `#[serde(default)]`).
- Malformed JSON → the CLI reports the parse error; the tray application falls
  back to defaults and shows what it can.
- Unknown fields are ignored.
- Saving validates the config first (`validate()`); if validation fails the
  settings window shows `Not applied: <reason>` and keeps the previous file.
- Saves are atomic: a temporary file `config.json.tmp` is written and renamed.

## Default config (as written on first launch)

```json
{
  "version": 1,
  "microphone": "",
  "mic_volume_enabled": false,
  "initial_state": "any",
  "mute_mode": "toggle",
  "hotkey": {
    "key": "Ctrl+Alt+M",
    "alternative": "",
    "suppress": true,
    "ignore_modifiers": false
  },
  "advanced_hotkeys_enabled": false,
  "extra_hotkeys": {
    "toggle":  { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "mute":    { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "unmute":  { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "push_to_talk": { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "push_to_mute": { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false }
  },
  "output_control": {
    "enabled": false,
    "device": "",
    "toggle":      { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "mute":        { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "unmute":      { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "volume_up":   { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false },
    "volume_down": { "key": "", "alternative": "", "suppress": true, "ignore_modifiers": false }
  },
  "notifications": {
    "enabled": false,
    "mute_sound": "beep:440:90",
    "unmute_sound": "beep:660:90",
    "volume": 100,
    "output": ""
  },
  "overlay": {
    "enabled": true,
    "x": null,
    "y": null,
    "size": 80,
    "opacity": 100,
    "locked": false,
    "visibility": "always"
  },
  "logging": {
    "enabled": false,
    "file": "",
    "max_size_kb": 512
  },
  "language": "",
  "state_toast": {
    "enabled": false
  },
  "icons": {
    "live": "",
    "muted": ""
  },
  "start_minimized": false,
  "minimize_on_close": true,
  "hide_when_minimized": false,
  "run_at_login": false
}
```

(The file written by the app is pretty-printed with the same structure.)

## Top-level fields

| Field | Type | Default | Description |
|---|---|---|---|
| `version` | integer | `1` | Schema version. `0` is treated as `1` on load. |
| `microphone` | string | `""` | Input target: `""` = system default microphone, `"all"` = every active input endpoint, otherwise an endpoint **id** or a case-insensitive substring of the friendly name. |
| `mic_volume_enabled` | bool | `false` | *Control microphone volume*: enables the microphone volume slider in the settings window and the left (microphone) half of the overlay mouse-wheel control. |
| `initial_state` | string | `"any"` | Microphone state applied at startup in toggle mode: `any` (leave as is), `muted`, `unmuted`. In the hold modes the startup state is fixed (muted for push-to-talk, unmuted for push-to-mute). |
| `mute_mode` | string | `"toggle"` | `toggle`, `push-to-talk` or `push-to-mute` — what the main hotkey does. |
| `hotkey` | object | see below | Main hotkey slot (action depends on `mute_mode`). |
| `advanced_hotkeys_enabled` | bool | `false` | Enables the five extra microphone slots. Capturing a hotkey for an advanced slot in the settings window turns this on automatically. |
| `extra_hotkeys` | object | empty slots | Slots `toggle`, `mute`, `unmute`, `push_to_talk`, `push_to_mute`. |
| `output_control` | object | disabled | Output (playback) device control slots. |
| `notifications` | object | disabled | Sound feedback on microphone state changes. |
| `overlay` | object | enabled | Always-on-top indicator window. |
| `logging` | object | disabled | Opt-in file log (see below). |
| `language` | string | `""` | UI language code: `en`, `ru`, `uk`, `zh`, `ja`, `ko`, `es`, `fr`, `de`, `pt`, `it`, `tr`, `vi`, `id`, `hi`, `ar`, `he`, `sa`; empty or `auto` = Windows UI language (English fallback). Changing it in the settings window rebuilds the window immediately; `ar`/`he` use a mirrored right-to-left layout. |
| `state_toast.enabled` | bool | `false` | Opt-in transient on-screen state indicator: on each microphone state change show an 80 px live/crossed-out badge in the lower quarter of the screen and fade it out. |
| `icons.live` / `icons.muted` | string | `""` | Optional `.ico` file paths replacing the built-in rasterized icon for the live/muted state (falls back to the built-in glyph if missing or unreadable). |
| `start_minimized` | bool | `false` | Tray app starts without opening the settings window. |
| `minimize_on_close` | bool | `true` | The close button hides the settings window to the tray instead of quitting. |
| `hide_when_minimized` | bool | `false` | When minimized, hide the window and its taskbar button; reopen it from the tray icon. |
| `run_at_login` | bool | `false` | Mirrors the `HKCU\...\Run` value managed from the settings window. |

### `hotkey` slot object (`HotkeyCfg`)

| Field | Type | Default | Description |
|---|---|---|---|
| `key` | string | `""` | Gesture, e.g. `"Ctrl+Alt+M"`, `"F11"`, `"Alt+XButton1"`, `"MediaPlayPause"`. Empty = slot unused. |
| `alternative` | string | `""` | Second gesture for the same slot. |
| `suppress` | bool | `true` | Swallow the key press while the gesture fires (the key never reaches the focused app). |
| `ignore_modifiers` | bool | `false` | Fire on the key alone even if extra modifiers are held. |

Gesture grammar: `Modifier+Modifier+Key`; modifiers `Ctrl`, `Alt`, `Shift`,
`Win`; keys:

- letters `A`–`Z`, digits `0`–`9` and the OEM symbol keys `; = , - . / \` [ \
  ] '`;
- `F1`–`F24`;
- named keys: `Space`, `Enter` (`Return`), `Tab`, `Esc` (`Escape`),
  `Backspace`, `Insert`/`Ins`, `Delete`/`Del`, `Home`, `End`,
  `PageUp`/`PgUp`, `PageDown`/`PgDn`, `Up`, `Down`, `Left`, `Right`,
  `CapsLock`, `NumLock`, `ScrollLock`, `PrintScreen`/`PrtSc`, `Pause`,
  `Apps`, `VolumeMute`, `VolumeDown`, `VolumeUp`, `MediaNext`, `MediaPrev`,
  `MediaStop`, `MediaPlayPause` (`PlayPause`);
- mouse buttons: `MouseLeft`/`LButton`/`LMB`, `MouseRight`/`RButton`/`RMB`,
  `MouseMiddle`/`MButton`/`MMB`, `XButton1`/`X1`/`Mouse4`,
  `XButton2`/`X2`/`Mouse5`.

### `extra_hotkeys` slots

Each of `toggle`, `mute`, `unmute` is a Click action; `push_to_talk` and
`push_to_mute` are Hold actions. Each value is a `HotkeyCfg` object. Only
active when `advanced_hotkeys_enabled` is `true`.

### `output_control`

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Turns the output slots on. |
| `device` | string | `""` | Render endpoint spec: `""` = default output, otherwise id or friendly-name substring. |
| `toggle`, `mute`, `unmute` | `HotkeyCfg` | empty | Click actions on the output device. |
| `volume_up`, `volume_down` | `HotkeyCfg` | empty | Hold actions; volume changes by 1 % every 10 ms while held. |

### `notifications`

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Play sounds when the microphone state actually changes. |
| `mute_sound` | string | `"beep:440:90"` | Sound played on mute. |
| `unmute_sound` | string | `"beep:660:90"` | Sound played on unmute. |
| `volume` | integer 0–100 | `100` | Playback volume (sample scaling). |
| `output` | string | `""` | Render endpoint for the sounds: `""` = default output, else id or name substring. Falls back to the default output if the device disappears. |

Sound spec: `beep:<freq_hz>[:<duration_ms>]` (synthesized tone) or a path to a
`.wav` file (PCM 8/16/24/32-bit or IEEE float 32/64-bit, plain or
`WAVE_FORMAT_EXTENSIBLE`, max 60 s).

On Bluetooth render endpoints (A2DP/HFP), clips shorter than 500 ms are
preceded by 250 ms of silence to cover the wireless link wake-up latency;
without it the first notification after the headphones went idle could be
almost entirely lost. Wired/UAC endpoints and longer clips play unchanged.

### `overlay`

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `true` | Show the overlay window. |
| `x`, `y` | integer or `null` | `null` | Top-left position in screen pixels; `null` = default top-right corner. A stored position on a disconnected monitor is ignored at startup. |
| `size` | integer 24–300 | `80` | Square side in pixels. |
| `opacity` | integer 0–100 | `100` | Constant opacity applied on top of per-pixel alpha. |
| `locked` | bool | `false` | Click-through mode (double-click toggles it at runtime). |
| `visibility` | string | `"always"` | `always`, `never`, `when-muted`, `when-unmuted`. |

Mouse wheel over the overlay icon: the left half changes the microphone volume
(5% per notch) only when `mic_volume_enabled` is `true`, and the right half
changes the output volume only when `output_control.enabled` is `true`
(disabled halves ignore the wheel and let the scroll pass through).

### `logging`

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Write a log file. Changing it takes effect on the next config apply (immediately in the settings window). |
| `file` | string | `""` | Log path; empty = `micswitchlite.log` next to the config file (in portable mode — next to the exe). |
| `max_size_kb` | integer 16–65536 | `512` | When the file would exceed this size it is renamed to `<file>.log.old` and a fresh file is started. |

Lines look like `[2026-12-29 00:13:46.017] [INFO] ...`. Logged: app start,
every applied config, hotkey actions with their results, tray commands,
external/audio-event driven changes, notification failures and errors.

## Validation rules

`validate()` rejects (with a message shown in the settings window status line):

- `initial_state` not in `any | muted | unmuted`;
- invalid gesture syntax in any hotkey slot;
- `notifications.volume` outside 0–100;
- unparsable sound spec in `mute_sound` / `unmute_sound` (empty strings are
  allowed and mean "silent");
- `overlay.size` outside 24–300;
- `overlay.opacity` outside 0–100;
- `overlay.visibility` not in `always | never | when-muted | when-unmuted`;
- `logging.max_size_kb` outside 16–65536.

## Device specification

Wherever a device can be chosen (`microphone`, `output_control.device`,
`notifications.output`):

- `""` → the default console device of that flow (may be `input` or `output`
  depending on the field);
- `"all"` → microphone fields only: every active input endpoint;
- an endpoint **id** (e.g. `{0.0.1.00000000}.{905ee73a-...}`) → exact match;
- anything else → case-insensitive substring match against the friendly name
  (first match wins). An unavailable saved device shows as `(unavailable)` in
  the settings window and is listed in the config unchanged.