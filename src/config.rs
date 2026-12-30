//! Persistent application configuration (JSON, `%APPDATA%\MicSwitchLite\config.json`).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::hotkey::HotkeyGesture;
use crate::overlay::VisibilityMode;
use crate::sound::{DEFAULT_MUTE_SOUND, DEFAULT_UNMUTE_SOUND};

pub const CONFIG_VERSION: u32 = 1;
/// One hotkey slot: main gesture + alternative gesture, suppression and
/// modifier-matching options.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct HotkeyCfg {
    pub key: String,
    pub alternative: String,
    pub suppress: bool,
    pub ignore_modifiers: bool,
}

impl Default for HotkeyCfg {
    fn default() -> Self {
        Self {
            key: String::new(),
            alternative: String::new(),
            suppress: true,
            ignore_modifiers: false,
        }
    }
}

impl HotkeyCfg {
    /// Parses the configured gestures; empty strings are skipped.
    pub fn gestures(&self) -> Result<Vec<HotkeyGesture>, String> {
        let mut out = Vec::new();
        for raw in [self.key.trim(), self.alternative.trim()] {
            if raw.is_empty() {
                continue;
            }
            let gesture = HotkeyGesture::parse(raw).map_err(|e| format!("`{raw}`: {e}"))?;
            if !out.contains(&gesture) {
                out.push(gesture);
            }
        }
        Ok(out)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum MuteMode {
    #[default]
    Toggle,
    PushToTalk,
    PushToMute,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationsConfig {
    pub enabled: bool,
    pub mute_sound: String,
    pub unmute_sound: String,
    /// Playback volume in percent (0-100).
    pub volume: u8,
    /// Output endpoint spec: empty = default, otherwise id or name substring.
    pub output: String,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mute_sound: DEFAULT_MUTE_SOUND.to_string(),
            unmute_sound: DEFAULT_UNMUTE_SOUND.to_string(),
            volume: 100,
            output: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct OverlayConfig {
    pub enabled: bool,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub size: u32,
    /// Constant opacity in percent (0-100).
    pub opacity: u8,
    pub locked: bool,
    /// One of: always, never, when-muted, when-unmuted.
    pub visibility: String,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            x: None,
            y: None,
            size: crate::overlay::raster::DEFAULT_SIZE,
            opacity: 100,
            locked: false,
            visibility: "always".to_string(),
        }
    }
}

impl OverlayConfig {
    pub fn visibility_mode(&self) -> VisibilityMode {
        VisibilityMode::parse(&self.visibility).unwrap_or(VisibilityMode::Always)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(default)]
pub struct OutputControlConfig {
    pub enabled: bool,
    /// Render endpoint spec: empty = default, otherwise id or name substring.
    pub device: String,
    pub toggle: HotkeyCfg,
    pub mute: HotkeyCfg,
    pub unmute: HotkeyCfg,
    pub volume_up: HotkeyCfg,
    pub volume_down: HotkeyCfg,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct LoggingConfig {
    pub enabled: bool,
    /// Log file path; empty = next to the config file (`micswitchlite.log`).
    pub file: String,
    /// Rotate to `<file>.old` once the file exceeds this size (KiB).
    pub max_size_kb: u32,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            file: String::new(),
            max_size_kb: 512,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(default)]
pub struct StateToastConfig {
    /// Show a large fading microphone badge in the lower quarter of the
    /// screen whenever the mic state changes (off by default).
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(default)]
pub struct IconsConfig {
    /// Optional path to a custom .ico for the live state (empty = built-in).
    pub live: String,
    /// Optional path to a custom .ico for the muted state (empty = built-in).
    pub muted: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ExtraHotkeysConfig {
    pub toggle: HotkeyCfg,
    pub mute: HotkeyCfg,
    pub unmute: HotkeyCfg,
    pub push_to_talk: HotkeyCfg,
    pub push_to_mute: HotkeyCfg,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    /// Input target: empty = default microphone, "all" = all microphones,
    /// otherwise endpoint id or friendly-name substring.
    pub microphone: String,
    /// Allow changing microphone volume (settings slider and the overlay
    /// mouse-wheel left half).
    pub mic_volume_enabled: bool,
    /// Initial state in toggle mode: any | muted | unmuted.
    pub initial_state: String,
    pub mute_mode: MuteMode,
    pub hotkey: HotkeyCfg,
    pub advanced_hotkeys_enabled: bool,
    pub extra_hotkeys: ExtraHotkeysConfig,
    pub output_control: OutputControlConfig,
    pub notifications: NotificationsConfig,
    pub overlay: OverlayConfig,
    pub state_toast: StateToastConfig,
    pub icons: IconsConfig,
    pub logging: LoggingConfig,
    /// UI language code (`en`, `ru`, …); empty or "auto" = system language.
    pub language: String,
    pub start_minimized: bool,
    pub minimize_on_close: bool,
    pub hide_when_minimized: bool,
    pub run_at_login: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            microphone: String::new(),
            mic_volume_enabled: false,
            initial_state: "any".to_string(),
            mute_mode: MuteMode::Toggle,
            hotkey: HotkeyCfg {
                key: "Ctrl+Alt+M".to_string(),
                alternative: String::new(),
                suppress: true,
                ignore_modifiers: false,
            },
            advanced_hotkeys_enabled: false,
            extra_hotkeys: ExtraHotkeysConfig::default(),
            output_control: OutputControlConfig::default(),
            notifications: NotificationsConfig::default(),
            overlay: OverlayConfig::default(),
            state_toast: StateToastConfig::default(),
            icons: IconsConfig::default(),
            logging: LoggingConfig::default(),
            language: String::new(),
            start_minimized: false,
            minimize_on_close: true,
            hide_when_minimized: false,
            run_at_login: false,
        }
    }
}

/// Marker file placed next to the exe to enable portable mode: the config
/// then lives in the same folder (`config.json`) instead of `%APPDATA%`.
pub const PORTABLE_MARKER: &str = "portable.txt";

/// True when the portable marker sits next to the running executable.
pub fn is_portable() -> bool {
    match std::env::current_exe() {
        Ok(exe) => exe
            .parent()
            .map(|dir| dir.join(PORTABLE_MARKER).is_file())
            .unwrap_or(false),
        Err(_) => false,
    }
}

fn appdata_config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("MicSwitchLite").join("config.json")
}

/// Config path for a given executable path: in portable mode (marker file
/// next to the exe) the config lives in the same folder (`config.json`),
/// otherwise in `%APPDATA%\MicSwitchLite\config.json`.
pub fn config_path_for_exe(exe: &Path) -> PathBuf {
    if let Some(dir) = exe.parent() {
        if dir.join(PORTABLE_MARKER).is_file() {
            return dir.join("config.json");
        }
    }
    appdata_config_path()
}

impl Config {
    /// Default location: `<exe dir>\config.json` in portable mode,
    /// `%APPDATA%\MicSwitchLite\config.json` otherwise.
    pub fn default_path() -> PathBuf {
        match std::env::current_exe() {
            Ok(exe) => config_path_for_exe(&exe),
            Err(_) => appdata_config_path(),
        }
    }

    /// Loads the config; missing or malformed files fall back to defaults
    /// (malformed content is reported via the error string of `load`).
    pub fn load_or_default(path: &Path) -> Config {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Config::default(),
        }
    }

    /// Thin wrapper that reports why the config could not be used.
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("cannot read config: {e}"))?;
        let mut config: Config =
            serde_json::from_str(&text).map_err(|e| format!("invalid config JSON: {e}"))?;
        if config.version == 0 {
            config.version = CONFIG_VERSION;
        }
        Ok(config)
    }

    /// Writes the config atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("cannot create config dir: {e}"))?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| format!("cannot serialize: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes()).map_err(|e| format!("cannot write config: {e}"))?;
        fs::rename(&tmp, path)
            .or_else(|_| fs::write(path, json.as_bytes()))
            .map_err(|e| format!("cannot finalize config: {e}"))?;
        Ok(())
    }

    /// Checks gesture syntax and numeric ranges; returns the first problem.
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.initial_state.as_str(), "any" | "muted" | "unmuted") {
            return Err(format!("invalid initial_state: `{}`", self.initial_state));
        }
        self.hotkey.gestures()?;
        for (name, cfg) in [
            ("extra toggle", &self.extra_hotkeys.toggle),
            ("extra mute", &self.extra_hotkeys.mute),
            ("extra unmute", &self.extra_hotkeys.unmute),
            ("extra push-to-talk", &self.extra_hotkeys.push_to_talk),
            ("extra push-to-mute", &self.extra_hotkeys.push_to_mute),
            ("output toggle", &self.output_control.toggle),
            ("output mute", &self.output_control.mute),
            ("output unmute", &self.output_control.unmute),
            ("output volume up", &self.output_control.volume_up),
            ("output volume down", &self.output_control.volume_down),
        ] {
            cfg.gestures().map_err(|e| format!("{name}: {e}"))?;
        }
        if self.notifications.volume > 100 {
            return Err("notifications.volume out of range 0-100".into());
        }
        for (name, sound) in [
            ("mute_sound", &self.notifications.mute_sound),
            ("unmute_sound", &self.notifications.unmute_sound),
        ] {
            if !sound.trim().is_empty() {
                crate::sound::SoundSpec::parse(sound).map_err(|e| format!("{name}: {e}"))?;
            }
        }
        if !(crate::overlay::raster::MIN_SIZE..=crate::overlay::raster::MAX_SIZE)
            .contains(&self.overlay.size)
        {
            return Err(format!(
                "overlay.size out of range {}-{}",
                crate::overlay::raster::MIN_SIZE,
                crate::overlay::raster::MAX_SIZE
            ));
        }
        if self.overlay.opacity > 100 {
            return Err("overlay.opacity out of range 0-100".into());
        }
        if VisibilityMode::parse(&self.overlay.visibility).is_none() {
            return Err(format!("overlay.visibility: `{}`", self.overlay.visibility));
        }
        if !(16..=65536).contains(&self.logging.max_size_kb) {
            return Err("logging.max_size_kb out of range 16-65536".into());
        }
        let lang = self.language.trim();
        if !lang.is_empty()
            && !lang.eq_ignore_ascii_case("auto")
            && crate::i18n::Lang::from_code(lang).is_none()
        {
            return Err(format!("language: `{}` is not supported", self.language));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    #[test]
    fn defaults_are_valid_and_reasonable() {
        let config = Config::default();
        config.validate().unwrap();
        assert_eq!(config.version, CONFIG_VERSION);
        assert_eq!(config.mute_mode, MuteMode::Toggle);
        assert!(!config.hotkey.gestures().unwrap().is_empty());
        assert!(HotkeyGesture::parse(&config.hotkey.key).is_ok());
        assert!(!config.mic_volume_enabled);
        assert!(config.overlay.enabled);
        assert_eq!(config.overlay.visibility_mode(), VisibilityMode::Always);
        assert!(config.minimize_on_close);
    }

    #[test]
    fn json_roundtrip_preserves_everything() {
        let mut config = Config::default();
        config.microphone = "all".into();
        config.mic_volume_enabled = true;
        config.mute_mode = MuteMode::PushToMute;
        config.initial_state = "muted".into();
        config.hotkey.key = "Ctrl+Shift+F12".into();
        config.hotkey.alternative = "Alt+M".into();
        config.extra_hotkeys.push_to_talk.key = "XButton2".into();
        config.advanced_hotkeys_enabled = true;
        config.output_control.enabled = true;
        config.output_control.device = "Headphones".into();
        config.output_control.toggle.key = "Ctrl+Alt+F10".into();
        config.notifications.enabled = true;
        config.notifications.volume = 55;
        config.notifications.mute_sound = "beep:300:120".into();
        config.overlay.enabled = true;
        config.overlay.x = Some(100);
        config.overlay.y = Some(200);
        config.overlay.size = 160;
        config.overlay.opacity = 80;
        config.overlay.locked = true;
        config.overlay.visibility = "when-muted".into();
        config.logging.enabled = true;
        config.logging.file = "C:/tmp/msl.log".into();
        config.logging.max_size_kb = 128;
        config.language = "ru".into();
        config.start_minimized = true;
        config.run_at_login = true;

        let json = serde_json::to_string(&config).unwrap();
        let parsed: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, config);
        parsed.validate().unwrap();
        assert!(json.contains("\"push-to-mute\""));
        assert!(json.contains("\"mic_volume_enabled\":true"));
    }

    #[test]
    fn missing_and_unknown_fields_are_tolerated() {
        let parsed: Config =
            serde_json::from_str(r#"{"microphone":"all","future_stuff":42}"#).unwrap();
        assert_eq!(parsed.microphone, "all");
        assert_eq!(parsed.mute_mode, MuteMode::Toggle);
        assert_eq!(parsed.overlay.size, crate::overlay::raster::DEFAULT_SIZE);
        assert_eq!(parsed.notifications.volume, 100);

        // Partial nested object also gets defaults.
        let parsed: Config =
            serde_json::from_str(r#"{"overlay":{"size":90},"notifications":{"enabled":true}}"#)
                .unwrap();
        assert_eq!(parsed.overlay.size, 90);
        assert_eq!(parsed.overlay.visibility, "always");
        assert!(parsed.notifications.enabled);
        assert_eq!(parsed.notifications.unmute_sound, DEFAULT_UNMUTE_SOUND);
    }

    #[test]
    fn save_and_load_roundtrip_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!("micswitchlite-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut config = Config::default();
        config.notifications.enabled = true;
        config.save(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded, config);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_rejects_bad_values() {
        let mut c = Config::default();
        c.hotkey.key = "Bogus+Key".into();
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.extra_hotkeys.mute.key = "Ctrl+".into();
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.notifications.mute_sound = "beep:99999".into();
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.notifications.volume = 101;
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.overlay.size = 5;
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.overlay.visibility = "sometimes".into();
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.initial_state = "maybe".into();
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.logging.max_size_kb = 4;
        assert!(c.validate().is_err());

        let mut c = Config::default();
        c.language = "xx".into();
        assert!(c.validate().is_err());
        c.language = "ru".into();
        c.validate().unwrap();
        assert!(!Config::default().logging.enabled);
        assert_eq!(Config::default().logging.max_size_kb, 512);

        // empty sound = silent notification is allowed
        let mut c = Config::default();
        c.notifications.mute_sound = String::new();
        c.validate().unwrap();
    }

    #[test]
    fn hotkey_cfg_gestures_skip_empty_and_dedup() {
        let cfg = HotkeyCfg {
            key: "Ctrl+M".into(),
            alternative: " Ctrl+M ".into(),
            suppress: true,
            ignore_modifiers: false,
        };
        assert_eq!(cfg.gestures().unwrap().len(), 1);
        assert!(HotkeyCfg::default().gestures().unwrap().is_empty());
    }

    #[test]
    fn portable_mode_uses_config_next_to_exe() {
        let dir = std::env::temp_dir().join(format!("msl-cfg-portable-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("micswitchlite.exe");
        let standard = config_path_for_exe(&exe);
        assert!(standard.ends_with(Path::new("MicSwitchLite").join("config.json")));
        fs::write(dir.join(PORTABLE_MARKER), "portable\n").unwrap();
        assert_eq!(config_path_for_exe(&exe), dir.join("config.json"));
        let _ = fs::remove_dir_all(&dir);
    }
}
