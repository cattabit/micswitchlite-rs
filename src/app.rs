//! Application runtime: single instance, tray icon, global hotkeys, overlay,
//! notification sounds, microphone state polling and the settings window.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_ACCESS_RIGHTS, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HICON,
    IDC_ARROW, IDYES, IsChild, IsDialogMessageW, LoadCursorW, MB_ICONINFORMATION, MB_ICONQUESTION,
    MB_ICONWARNING, MB_OK, MB_YESNO, MSG, MessageBoxW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SetForegroundWindow, TranslateMessage, WM_CHAR, WM_COMMAND, WM_CONTEXTMENU,
    WM_DEADCHAR, WM_DESTROY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCCREATE,
    WM_POWERBROADCAST, WM_RBUTTONUP, WM_SYSCHAR, WM_SYSDEADCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{PCWSTR, w};

use crate::action::{Action, ActionRunner};
use crate::audio::{self, Flow};
use crate::audio_events::{AudioEvent, AudioWatch, WatchSpec};
use crate::config::{Config, HotkeyCfg, LoggingConfig, MuteMode};
use crate::hotkey::{self, HotkeyDef, HotkeyEvent, HotkeyHandle, HotkeyMode, HotkeyState};
use crate::i18n::{self, Key, Lang};
use crate::log;
use crate::overlay::{HudKind, OverlayHandle, OverlayOptions, position_on_screen};
use crate::settings::{self, MSG_SETTINGS_DESTROYED, MSG_SETTINGS_STATE, SettingsContext};
use crate::sound::{Notifier, SoundSpec};
use crate::toast::StateToast;
use crate::tray::{self, CMD_CHECK_UPDATE, CMD_EXIT, CMD_SHOW, CMD_TOGGLE_MUTE, TrayIcon};
use crate::update;

const WM_APP_TRAY: u32 = 0x8000 + 20;
const WM_APP_MIC_STATE: u32 = 0x8000 + 21;
const WM_APP_STOP: u32 = 0x8000 + 22;
const WM_APP_UPDATE_DONE: u32 = 0x8000 + 23;
const WM_APP_REOPEN: u32 = 0x8000 + 24;

/// Options for `app` (also the default no-argument mode).
#[derive(Debug, Clone, Default)]
pub struct AppOptions {
    pub config_path: Option<PathBuf>,
    pub show_settings: bool,
    pub max_seconds: Option<u64>,
}

/// Result delivered from the updater worker thread to the UI thread.
enum UpdateOutcome {
    Checked(update::UpdateStatus),
    Installed(update::InstallReport),
    Error(String),
}

fn wide_text(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn show_message(
    hwnd: HWND,
    text: &str,
    style: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE,
) -> i32 {
    let text_w = wide_text(text);
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text_w.as_ptr()),
            w!("MicSwitchLite"),
            style,
        )
        .0
    }
}

fn post_update_outcome(hwnd: HWND, outcome: UpdateOutcome) {
    let ptr = Box::into_raw(Box::new(outcome));
    unsafe {
        if PostMessageW(
            Some(hwnd),
            WM_APP_UPDATE_DONE,
            WPARAM(0),
            LPARAM(ptr as isize),
        )
        .is_err()
        {
            // Window gone: reclaim the box.
            drop(Box::from_raw(ptr));
        }
    }
}

fn spawn_update_check(hwnd: HWND) {
    let hwnd_isize = hwnd.0 as isize;
    let spawned = thread::Builder::new()
        .name("update-check".to_string())
        .spawn(move || {
            let base = update::base_url(None);
            let outcome = match update::check(&base, 30_000) {
                Ok(status) => UpdateOutcome::Checked(status),
                Err(error) => UpdateOutcome::Error(error),
            };
            post_update_outcome(HWND(hwnd_isize as *mut c_void), outcome);
        });
    if let Err(error) = spawned {
        let lang = current_lang();
        show_message(
            hwnd,
            &fill1(i18n::t(lang, Key::UpdStartCheckFailed), &error.to_string()),
            MB_OK | MB_ICONWARNING,
        );
    }
}

fn spawn_update_install(hwnd: HWND) {
    let hwnd_isize = hwnd.0 as isize;
    let spawned = thread::Builder::new()
        .name("update-install".to_string())
        .spawn(move || {
            let base = update::base_url(None);
            let outcome = match update::install(&base, 30_000, true) {
                Ok(report) => UpdateOutcome::Installed(report),
                Err(error) => UpdateOutcome::Error(error),
            };
            post_update_outcome(HWND(hwnd_isize as *mut c_void), outcome);
        });
    if let Err(error) = spawned {
        let lang = current_lang();
        show_message(
            hwnd,
            &fill1(
                i18n::t(lang, Key::UpdStartInstallFailed),
                &error.to_string(),
            ),
            MB_OK | MB_ICONWARNING,
        );
    }
}

fn finish_update_ui(hwnd: HWND, outcome: UpdateOutcome) {
    let lang = current_lang();
    match outcome {
        UpdateOutcome::Checked(status) => {
            if status.newer {
                let text = fill2(
                    i18n::t(lang, Key::UpdInstallQuestion),
                    &status.latest,
                    &status.current,
                );
                if show_message(hwnd, &text, MB_YESNO | MB_ICONQUESTION) == IDYES.0 {
                    spawn_update_install(hwnd);
                }
            } else {
                let text = fill1(i18n::t(lang, Key::UpdUpToDate), &status.current);
                show_message(hwnd, &text, MB_OK | MB_ICONINFORMATION);
            }
        }
        UpdateOutcome::Installed(report) => {
            if let Err(error) = update::restart_self() {
                let text = fill2(
                    i18n::t(lang, Key::UpdRestartFailed),
                    &report.version,
                    &error,
                );
                show_message(hwnd, &text, MB_OK | MB_ICONWARNING);
                return;
            }
            request_exit(hwnd);
        }
        UpdateOutcome::Error(error) => {
            show_message(
                hwnd,
                &fill1(i18n::t(lang, Key::UpdFailed), &error),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
}

enum RtMsg {
    Hotkey(HotkeyEvent),
    Apply,
    External(bool),
    Audio(AudioEvent),
    ToggleMute,
    Quit,
}

fn wide_i18n(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Replaces the first `{}` placeholder.
fn fill1(template: &str, a: &str) -> String {
    template.replacen("{}", a, 1)
}

/// Replaces two `{}` placeholders in order.
fn fill2(template: &str, a: &str, b: &str) -> String {
    template.replacen("{}", a, 1).replacen("{}", b, 1)
}

/// Log file location: explicit config path, otherwise next to the config file.
fn resolve_log_path(config_path: &std::path::Path, logging: &LoggingConfig) -> PathBuf {
    let custom = logging.file.trim();
    if custom.is_empty() {
        log::default_path(config_path)
    } else {
        PathBuf::from(custom)
    }
}

struct ActiveHotkeys {
    handle: HotkeyHandle,
    forwarder: Option<JoinHandle<()>>,
}

impl Drop for ActiveHotkeys {
    fn drop(&mut self) {
        self.handle.stop();
        if let Some(forwarder) = self.forwarder.take() {
            let _ = forwarder.join();
        }
    }
}

/// AppState is only touched from the UI thread (window procedures and the
/// message-loop host), so the raw Win32 handles inside are safe to send.
struct SendApp(Box<AppState>);
unsafe impl Send for SendApp {}
impl std::ops::Deref for SendApp {
    type Target = AppState;
    fn deref(&self) -> &AppState {
        &self.0
    }
}
impl std::ops::DerefMut for SendApp {
    fn deref_mut(&mut self) -> &mut AppState {
        &mut self.0
    }
}

struct AppState {
    config: Arc<Mutex<Config>>,
    #[allow(dead_code)]
    config_path: PathBuf,
    tray: TrayIcon,
    icon_live: HICON,
    icon_muted: HICON,
    tray_hwnd: HWND,
    hwnd_settings: Option<HWND>,
    #[allow(dead_code)]
    settings_ctx: Option<Arc<SettingsContext>>,
    rt_tx: Sender<RtMsg>,
    rt_thread: Option<JoinHandle<()>>,
    mic_muted: bool,
}

static APP: Mutex<Option<SendApp>> = Mutex::new(None);

fn percent_to_alpha(percent: u8) -> u8 {
    ((percent.min(100) as u16 * 255 + 50) / 100) as u8
}

/// The window procedure of the hidden tray window.
unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Let DefWindowProc store the window caption.
        WM_NCCREATE => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        WM_APP_TRAY => {
            let event = lparam.0 as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_settings_window(),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let muted = current_mic_muted();
                    tray::show_tray_menu(hwnd, muted, current_lang());
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u32;
            match id {
                CMD_SHOW => show_settings_window(),
                CMD_TOGGLE_MUTE => send_rt(RtMsg::ToggleMute),
                CMD_CHECK_UPDATE => {
                    log::info("tray: check for updates");
                    spawn_update_check(hwnd);
                }
                CMD_EXIT => {
                    log::info("tray: exit");
                    request_exit(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_UPDATE_DONE => {
            let ptr = lparam.0 as *mut UpdateOutcome;
            if !ptr.is_null() {
                let outcome = unsafe { *Box::from_raw(ptr) };
                finish_update_ui(hwnd, outcome);
            }
            LRESULT(0)
        }
        WM_APP_MIC_STATE => {
            update_tray_state(wparam.0 != 0);
            LRESULT(0)
        }
        MSG_SETTINGS_DESTROYED => {
            let destroyed = lparam.0;
            if let Ok(mut guard) = APP.lock() {
                if let Some(app) = guard.as_mut() {
                    // Ignore stale notices from a window that was already
                    // replaced (language switch re-creates the window).
                    if app.hwnd_settings.map(|h| h.0 as isize) == Some(destroyed) {
                        app.hwnd_settings = None;
                        app.settings_ctx = None;
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_REOPEN => {
            // Re-create the settings window (language / RTL layout change).
            let old = APP
                .lock()
                .ok()
                .and_then(|mut guard| guard.as_mut().and_then(|app| app.hwnd_settings.take()));
            if let Some(hwnd) = old {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            show_settings_window();
            LRESULT(0)
        }
        WM_APP_STOP => {
            request_exit(hwnd);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            // After sleep/resume re-apply the runtime config: hooks are rebuilt,
            // the overlay is raised and the microphone state is re-read.
            // PBT_APMRESUMESUSPEND = 0x07, PBT_APMRESUMEAUTOMATIC = 0x12.
            let event = wparam.0 as u32;
            if event == 0x07 || event == 0x12 {
                send_rt(RtMsg::Apply);
            }
            LRESULT(1)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn current_lang() -> Lang {
    APP.lock()
        .ok()
        .and_then(|guard| {
            guard.as_ref().and_then(|app| {
                app.config
                    .lock()
                    .ok()
                    .map(|cfg| i18n::resolve(&cfg.language))
            })
        })
        .unwrap_or(Lang::En)
}

fn current_mic_muted() -> bool {
    APP.lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|app| app.mic_muted))
        .unwrap_or(false)
}

fn send_rt(msg: RtMsg) {
    if let Ok(guard) = APP.lock() {
        if let Some(app) = guard.as_ref() {
            let _ = app.rt_tx.send(msg);
        }
    }
}

fn update_tray_state(muted: bool) {
    if let Ok(mut guard) = APP.lock() {
        if let Some(app) = guard.as_mut() {
            app.mic_muted = muted;
            let icon = if muted { app.icon_muted } else { app.icon_live };
            let lang = app
                .config
                .lock()
                .map(|cfg| i18n::resolve(&cfg.language))
                .unwrap_or(Lang::En);
            let tip = i18n::t(lang, if muted { Key::TrayMuted } else { Key::TrayLive });
            app.tray.update(icon, tip);
            if let Some(settings_hwnd) = app.hwnd_settings {
                settings::update_state_icon(settings_hwnd, muted, app.icon_live, app.icon_muted);
                unsafe {
                    let _ = PostMessageW(
                        Some(settings_hwnd),
                        MSG_SETTINGS_STATE,
                        WPARAM(muted as usize),
                        LPARAM(0),
                    );
                }
            }
        }
    }
}

fn show_settings_window() {
    let mut guard = match APP.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    let Some(app) = guard.as_mut() else {
        return;
    };
    if let Some(hwnd) = app.hwnd_settings {
        settings::update_state_icon(hwnd, app.mic_muted, app.icon_live, app.icon_muted);
        settings::show(hwnd);
        return;
    }
    let tray_hwnd = app.tray_hwnd;
    let config = Arc::clone(&app.config);
    let config_path = app.config_path.clone();
    let rt_tx = app.rt_tx.clone();
    let devices_input = audio::list(Flow::Input).unwrap_or_default();
    let devices_output = audio::list(Flow::Output).unwrap_or_default();

    let apply_cfg = Arc::clone(&config);
    let apply_path = config_path.clone();
    let apply_tx = rt_tx.clone();
    let on_apply = Box::new(move |cfg: &Config| {
        if let Ok(mut current) = apply_cfg.lock() {
            *current = cfg.clone();
        }
        if let Err(e) = cfg.save(&apply_path) {
            eprintln!("config save failed: {e}");
            log::error(&format!("config save failed: {e}"));
        }
        let _ = apply_tx.send(RtMsg::Apply);
    });
    let on_run_at_login = Box::new(|enable: bool| crate::autostart::set_enabled(enable));
    let tray_isize = tray_hwnd.0 as isize;
    let on_exit = Box::new(move || unsafe {
        let _ = PostMessageW(
            Some(HWND(tray_isize as *mut c_void)),
            WM_COMMAND,
            WPARAM(CMD_EXIT as usize),
            LPARAM(0),
        );
    });
    let relayout_tray = tray_hwnd.0 as isize;
    let on_relayout = Box::new(move || unsafe {
        let _ = PostMessageW(
            Some(HWND(relayout_tray as *mut c_void)),
            WM_APP_REOPEN,
            WPARAM(0),
            LPARAM(0),
        );
    });
    let ctx = Arc::new(SettingsContext {
        config,
        devices_input,
        devices_output,
        on_apply,
        on_run_at_login,
        on_exit,
        on_relayout,
    });
    match settings::create(tray_hwnd, Arc::clone(&ctx)) {
        Ok(hwnd) => {
            app.hwnd_settings = Some(hwnd);
            app.settings_ctx = Some(ctx);
            settings::update_state_icon(hwnd, app.mic_muted, app.icon_live, app.icon_muted);
            settings::show(hwnd);
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
        }
        Err(e) => {
            eprintln!("settings window failed: {e}");
            let text = wide_i18n(i18n::t(current_lang(), Key::DlgSettingsFailed));
            unsafe {
                let _ = MessageBoxW(
                    Some(tray_hwnd),
                    PCWSTR(text.as_ptr()),
                    w!("MicSwitchLite"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
    }
}

fn request_exit(tray_hwnd: HWND) {
    let taken = APP.lock().ok().and_then(|mut guard| guard.take());
    if let Some(mut app) = taken {
        let _ = app.rt_tx.send(RtMsg::Quit);
        if let Some(runtime) = app.rt_thread.take() {
            let _ = runtime.join();
        }
        app.tray.remove();
        unsafe {
            if let Some(settings_hwnd) = app.hwnd_settings {
                let _ = DestroyWindow(settings_hwnd);
            }
            let _ = DestroyWindow(tray_hwnd);
        }
        tray::destroy_icon(app.icon_live);
        tray::destroy_icon(app.icon_muted);
        let _ = app.rt_tx.send(RtMsg::Quit);
        // AppState (and TrayIcon) dropped here.
    }
}

struct Runtime {
    rx: Receiver<RtMsg>,
    tx: Sender<RtMsg>,
    config: Arc<Mutex<Config>>,
    config_path: PathBuf,
    ui_hwnd: isize,
    hooks: Option<ActiveHotkeys>,
    runners: HashMap<u32, ActionRunner>,
    overlay: Option<OverlayHandle>,
    notifier: Option<Notifier>,
    notify_specs: Option<(SoundSpec, SoundSpec)>,
    /// Synchronous unmute confirmation sound for anti-leak ordering.
    pre_unmute_sound: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Opt-in transient on-screen mic state indicator.
    toast: Option<StateToast>,
    audio_watch: Option<AudioWatch>,
    last_mic: Option<bool>,
}

impl Runtime {
    fn new(
        rx: Receiver<RtMsg>,
        tx: Sender<RtMsg>,
        config: Arc<Mutex<Config>>,
        config_path: PathBuf,
        ui_hwnd: isize,
    ) -> Self {
        let watch_tx = tx.clone();
        let audio_watch = AudioWatch::start(move |event| {
            let _ = watch_tx.send(RtMsg::Audio(event));
        });
        Self {
            rx,
            tx,
            config,
            config_path,
            ui_hwnd,
            hooks: None,
            runners: HashMap::new(),
            overlay: None,
            notifier: None,
            notify_specs: None,
            pre_unmute_sound: None,
            toast: None,
            audio_watch: Some(audio_watch),
            last_mic: None,
        }
    }

    fn post_state(&self, muted: bool) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.ui_hwnd as *mut c_void)),
                WM_APP_MIC_STATE,
                WPARAM(muted as usize),
                LPARAM(0),
            );
        }
    }

    fn apply_mic_state(&mut self, muted: bool, allow_sound: bool) {
        let changed = self.last_mic != Some(muted);
        self.last_mic = Some(muted);
        if let Some(overlay) = &self.overlay {
            overlay.set_muted(muted);
        }
        if changed {
            if let Some(toast) = &self.toast {
                toast.show(muted);
            }
        }
        if allow_sound && changed {
            if let (Some(notifier), Some((mute_spec, unmute_spec))) =
                (&self.notifier, &self.notify_specs)
            {
                notifier.play(if muted {
                    mute_spec.clone()
                } else {
                    unmute_spec.clone()
                });
            }
        }
        self.post_state(muted);
    }

    #[allow(clippy::too_many_arguments)]
    fn add_slot(
        &mut self,
        defs: &mut Vec<HotkeyDef>,
        next_id: &mut u32,
        slot: &HotkeyCfg,
        action: Action,
        hold: bool,
        mic_spec: &str,
        out_spec: &str,
    ) {
        let Ok(gestures) = slot.gestures() else {
            return;
        };
        if gestures.is_empty() {
            return;
        }
        let id = *next_id;
        *next_id += 1;
        let mode = if hold {
            HotkeyMode::Hold
        } else {
            HotkeyMode::Click
        };
        for gesture in gestures {
            defs.push(HotkeyDef {
                id,
                gesture,
                mode,
                suppress: slot.suppress,
                ignore_modifiers: slot.ignore_modifiers,
            });
        }
        let mut runner =
            ActionRunner::with_devices(action, mic_spec.to_string(), out_spec.to_string());
        if let Some(hook) = self.pre_unmute_sound.clone() {
            runner.set_before_unmute(Box::new(move || hook()));
        }
        self.runners.insert(id, runner);
    }

    fn apply_config(&mut self) {
        let cfg = self.config.lock().unwrap().clone();

        // Logging follows the config too (enabling at runtime opens the file).
        let log_path = resolve_log_path(&self.config_path, &cfg.logging);
        log::configure(
            cfg.logging.enabled,
            &log_path,
            cfg.logging.max_size_kb as u64 * 1024,
        );
        log::info(&format!(
            "config applied: microphone=\"{}\" mute_mode={:?} initial={} hotkey=\"{}\" advanced={} output_control={} notifications={}({}%) overlay={} size={} logging={}",
            cfg.microphone,
            cfg.mute_mode,
            cfg.initial_state,
            cfg.hotkey.key,
            cfg.advanced_hotkeys_enabled,
            cfg.output_control.enabled,
            cfg.notifications.enabled,
            cfg.notifications.volume,
            cfg.overlay.enabled,
            cfg.overlay.size,
            cfg.logging.enabled
        ));

        // Anti-leak ordering: build the synchronous unmute confirmation sound
        // (played before the mic is switched on when notifications are on).
        self.pre_unmute_sound = if cfg.notifications.enabled {
            let volume = cfg.notifications.volume as f32 / 100.0;
            let output = if cfg.notifications.output.trim().is_empty() {
                None
            } else {
                Some(cfg.notifications.output.clone())
            };
            match SoundSpec::parse(&cfg.notifications.unmute_sound).and_then(|spec| spec.load()) {
                Ok(clip) => Some(Arc::new(move || {
                    log::info("notification: pre-unmute sound before unmute");
                    if let Err(e) = crate::sound::play(output.as_deref(), &clip, volume) {
                        log::error(&format!("pre-unmute sound failed: {e}"));
                    }
                })),
                Err(_) => None,
            }
        } else {
            None
        };

        // Drop previous hooks/runners first.
        self.hooks = None;
        self.runners.clear();

        let mic_spec = cfg.microphone.clone();
        let out_spec = cfg.output_control.device.clone();
        let mut defs: Vec<HotkeyDef> = Vec::new();
        let mut next_id: u32 = 0;

        let main_action = match cfg.mute_mode {
            MuteMode::Toggle => Action::MicToggle,
            MuteMode::PushToTalk => Action::MicPushToTalk,
            MuteMode::PushToMute => Action::MicPushToMute,
        };
        self.add_slot(
            &mut defs,
            &mut next_id,
            &cfg.hotkey,
            main_action,
            main_action.is_hold(),
            &mic_spec,
            &out_spec,
        );

        if cfg.advanced_hotkeys_enabled {
            let slots: [(&HotkeyCfg, Action, bool); 5] = [
                (&cfg.extra_hotkeys.toggle, Action::MicToggle, false),
                (&cfg.extra_hotkeys.mute, Action::MicMute, false),
                (&cfg.extra_hotkeys.unmute, Action::MicUnmute, false),
                (&cfg.extra_hotkeys.push_to_talk, Action::MicPushToTalk, true),
                (&cfg.extra_hotkeys.push_to_mute, Action::MicPushToMute, true),
            ];
            for (slot, action, hold) in slots {
                self.add_slot(
                    &mut defs,
                    &mut next_id,
                    slot,
                    action,
                    hold,
                    &mic_spec,
                    &out_spec,
                );
            }
        }

        if cfg.output_control.enabled {
            let slots: [(&HotkeyCfg, Action, bool); 5] = [
                (&cfg.output_control.toggle, Action::OutToggle, false),
                (&cfg.output_control.mute, Action::OutMute, false),
                (&cfg.output_control.unmute, Action::OutUnmute, false),
                (&cfg.output_control.volume_up, Action::OutVolumeUp, true),
                (&cfg.output_control.volume_down, Action::OutVolumeDown, true),
            ];
            for (slot, action, hold) in slots {
                self.add_slot(
                    &mut defs,
                    &mut next_id,
                    slot,
                    action,
                    hold,
                    &mic_spec,
                    &out_spec,
                );
            }
        }

        if !defs.is_empty() {
            match hotkey::start(defs) {
                Ok((handle, events)) => {
                    let tx = self.tx.clone();
                    let forwarder = thread::Builder::new()
                        .name("hotkey-forward".to_string())
                        .spawn(move || {
                            while let Ok(event) = events.recv() {
                                if tx.send(RtMsg::Hotkey(event)).is_err() {
                                    break;
                                }
                            }
                        })
                        .ok();
                    self.hooks = Some(ActiveHotkeys { handle, forwarder });
                }
                Err(e) => {
                    eprintln!("hotkey hooks failed: {e}");
                    log::error(&format!("hotkey hooks failed: {e}"));
                }
            }
        }

        // Overlay.
        let overlay_cfg = cfg.overlay.clone();
        if overlay_cfg.enabled {
            let visibility = overlay_cfg.visibility_mode();
            let muted = self.last_mic.unwrap_or(false);
            // Ignore a stored position whose monitor is no longer connected.
            let position = match (overlay_cfg.x, overlay_cfg.y) {
                (Some(x), Some(y)) if position_on_screen(x, y, overlay_cfg.size) => Some((x, y)),
                _ => None,
            };
            if let Some(handle) = &self.overlay {
                handle.set_size(overlay_cfg.size);
                handle.set_opacity(percent_to_alpha(overlay_cfg.opacity));
                handle.set_locked(overlay_cfg.locked);
                handle.set_visibility(visibility);
                handle.set_muted(muted);
                handle.set_audio_targets(
                    cfg.microphone.clone(),
                    cfg.output_control.device.clone(),
                    cfg.mic_volume_enabled,
                    cfg.output_control.enabled,
                );
                handle.raise();
                if let Some((x, y)) = position {
                    handle.set_position(x, y);
                }
            } else {
                match OverlayHandle::spawn(OverlayOptions {
                    position,
                    size: overlay_cfg.size,
                    opacity: percent_to_alpha(overlay_cfg.opacity),
                    locked: overlay_cfg.locked,
                    muted,
                    visibility,
                    mic_spec: cfg.microphone.clone(),
                    out_spec: cfg.output_control.device.clone(),
                    mic_volume_enabled: cfg.mic_volume_enabled,
                    output_volume_enabled: cfg.output_control.enabled,
                }) {
                    Ok(handle) => self.overlay = Some(handle),
                    Err(e) => {
                        eprintln!("overlay failed: {e}");
                        log::error(&format!("overlay failed: {e}"));
                    }
                }
            }
        } else if let Some(mut handle) = self.overlay.take() {
            handle.stop();
        }

        // Notifications.
        if cfg.notifications.enabled {
            let volume = cfg.notifications.volume as f32 / 100.0;
            let output = if cfg.notifications.output.trim().is_empty() {
                None
            } else {
                Some(cfg.notifications.output.clone())
            };
            self.notifier = Some(Notifier::new(output, volume));
            let mute = SoundSpec::parse(&cfg.notifications.mute_sound).ok();
            let unmute = SoundSpec::parse(&cfg.notifications.unmute_sound).ok();
            self.notify_specs = match (mute, unmute) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            };
        } else {
            self.notifier = None;
            self.notify_specs = None;
        }

        // Opt-in transient on-screen state indicator.
        if cfg.state_toast.enabled {
            if self.toast.is_none() {
                match StateToast::start() {
                    Ok(toast) => self.toast = Some(toast),
                    Err(e) => log::error(&format!("state toast failed: {e}")),
                }
            }
        } else {
            self.toast = None;
        }

        // Event-driven audio watcher follows the configured endpoints.
        if let Some(watch) = &self.audio_watch {
            watch.resubscribe(WatchSpec {
                input: mic_spec.clone(),
                output: cfg.output_control.device.clone(),
            });
        }
    }

    fn on_event(&mut self, event: HotkeyEvent) {
        let pressed = event.state == HotkeyState::Pressed;
        let Some(runner) = self.runners.get_mut(&event.id) else {
            return;
        };
        let Some(result) = runner.edge(pressed) else {
            return;
        };
        match result {
            Ok(report) => {
                log::info(&format!(
                    "hotkey id={} pressed={} -> {}",
                    event.id, pressed, report.line
                ));
                if let Some(muted) = report.mic_muted {
                    if self.last_mic != Some(muted) {
                        // The pre-unmute sound already played before the state
                        // change, so do not play the unmute sound a second time.
                        self.apply_mic_state(muted, !report.pre_sound);
                    } else {
                        self.last_mic = Some(muted);
                    }
                }
            }
            Err(e) => {
                eprintln!("action error: {e}");
                log::error(&format!("action error (hotkey id={}): {e}", event.id));
            }
        }
    }

    /// Handles COM audio events: external mute changes, output volume changes
    /// (drives the overlay HUD) and device topology changes (re-subscribes).
    fn on_audio_event(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::InputMute(muted) => {
                if self.last_mic != Some(muted) {
                    log::info(&format!("audio event: input mute -> muted={muted}"));
                    self.apply_mic_state(muted, true);
                }
            }
            AudioEvent::OutputVolume { percent, muted } => {
                log::info(&format!(
                    "audio event: output volume -> {percent}% muted={muted}"
                ));
                if let Some(overlay) = &self.overlay {
                    overlay.show_hud(percent, muted, HudKind::Output);
                }
            }
            AudioEvent::DevicesChanged(reason) => {
                log::info(&format!(
                    "audio event: devices changed ({reason}); re-syncing"
                ));
                let cfg = self.config.lock().unwrap().clone();
                if let Some(watch) = &self.audio_watch {
                    watch.resubscribe(WatchSpec {
                        input: cfg.microphone.clone(),
                        output: cfg.output_control.device.clone(),
                    });
                }
                if let Ok(ep) = audio::state_any(Flow::Input, &cfg.microphone) {
                    if let Some(muted) = ep.muted {
                        if self.last_mic != Some(muted) {
                            self.apply_mic_state(muted, true);
                        }
                    }
                }
            }
        }
    }

    fn run(mut self) {
        let cfg = self.config.lock().unwrap().clone();
        let spec = cfg.microphone.clone();
        let initial_muted = match cfg.mute_mode {
            MuteMode::PushToTalk => Some(true),
            MuteMode::PushToMute => Some(false),
            MuteMode::Toggle => match cfg.initial_state.as_str() {
                "muted" => Some(true),
                "unmuted" => Some(false),
                _ => None,
            },
        };
        if let Some(target) = initial_muted {
            match audio::set_mute_any(Flow::Input, &spec, target) {
                Ok(ep) => self.last_mic = ep.muted,
                Err(e) => eprintln!("initial mute failed: {e}"),
            }
        } else if let Ok(ep) = audio::state_any(Flow::Input, &spec) {
            self.last_mic = ep.muted;
        }
        self.apply_config();
        if let Some(muted) = self.last_mic {
            if let Some(overlay) = &self.overlay {
                overlay.set_muted(muted);
            }
            self.post_state(muted);
        }

        while let Ok(message) = self.rx.recv() {
            match message {
                RtMsg::Hotkey(event) => self.on_event(event),
                RtMsg::Apply => self.apply_config(),
                RtMsg::Audio(event) => self.on_audio_event(event),
                RtMsg::External(muted) => {
                    if self.last_mic != Some(muted) {
                        log::info(&format!(
                            "external microphone change (fallback poll): muted={muted}"
                        ));
                        self.apply_mic_state(muted, true);
                    }
                }
                RtMsg::ToggleMute => {
                    let spec = self.config.lock().unwrap().microphone.clone();
                    // Anti-leak ordering for the tray toggle too: when unmuting,
                    // play the confirmation sound before switching the mic on.
                    let mut pre_sound = false;
                    if audio::state_any(Flow::Input, &spec)
                        .ok()
                        .and_then(|ep| ep.muted)
                        == Some(true)
                    {
                        if let Some(hook) = self.pre_unmute_sound.clone() {
                            hook();
                            pre_sound = true;
                        }
                    }
                    match audio::toggle_mute_any(Flow::Input, &spec) {
                        Ok(ep) => {
                            log::info(&format!("tray toggle: {}", ep.describe()));
                            if let Some(muted) = ep.muted {
                                self.apply_mic_state(muted, !pre_sound);
                            }
                        }
                        Err(e) => {
                            eprintln!("toggle failed: {e}");
                            log::error(&format!("tray toggle failed: {e}"));
                        }
                    }
                }
                RtMsg::Quit => break,
            }
        }
        log::info("runtime stopping");
        self.hooks = None;
        self.audio_watch = None;
        if let Some(mut overlay) = self.overlay.take() {
            overlay.stop();
        }
    }
}

fn watcher_loop(config: Arc<Mutex<Config>>, tx: Sender<RtMsg>) {
    let mut last: Option<bool> = None;
    loop {
        let spec = config.lock().unwrap().microphone.clone();
        let muted = audio::state_any(Flow::Input, &spec)
            .ok()
            .and_then(|ep| ep.muted);
        if let Some(muted) = muted {
            if last != Some(muted) {
                last = Some(muted);
                if tx.send(RtMsg::External(muted)).is_err() {
                    break;
                }
            }
        }
        // Safety-net poll: COM callbacks are the primary (instant) source now.
        thread::sleep(Duration::from_millis(2000));
    }
}

fn create_tray_window() -> Result<HWND, String> {
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let instance = HINSTANCE(module.0);
        let class_name: PCWSTR = w!("MicSwitchLiteTray");
        let app_icon = tray::load_app_icon(instance).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_proc),
            hInstance: instance,
            hIcon: app_icon,
            hIconSm: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&class);
        CreateWindowExW(
            Default::default(),
            class_name,
            w!("MicSwitchLite"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| format!("CreateWindowExW(tray) failed: {e}"))
    }
}

/// Runs the tray application (blocks until exit).
/// Custom `.ico` from the config when it loads, otherwise the built-in glyph.
fn make_or_load_icon(path: &str, muted: bool) -> Result<HICON, String> {
    let path = path.trim();
    if !path.is_empty() {
        if let Some(icon) = tray::load_icon_file(path, 32) {
            return Ok(icon);
        }
        log::error(&format!("custom icon could not be loaded: {path}"));
    }
    tray::make_icon(32, muted).map_err(|e| format!("icon: {e}"))
}

pub fn run(options: AppOptions) -> Result<(), String> {
    // When relaunched right after an in-place update, wait for the old
    // process to exit (it holds the single-instance mutex and the exe image).
    if let Ok(pid_text) = std::env::var("MICSWITCHLITE_WAIT_PARENT") {
        if let Ok(pid) = pid_text.parse::<u32>() {
            unsafe {
                // PROCESS_SYNCHRONIZE = 0x0010_0000
                if let Ok(handle) = OpenProcess(PROCESS_ACCESS_RIGHTS(0x0010_0000), false, pid) {
                    let _ = WaitForSingleObject(handle, 10_000);
                    let _ = CloseHandle(handle);
                }
            }
        }
    }
    update::cleanup_old_exe();

    // Load the config first so the single-instance notice can use the
    // configured UI language.
    let config_path = options
        .config_path
        .clone()
        .unwrap_or_else(Config::default_path);
    let mut config = Config::load_or_default(&config_path);
    if let Ok(loaded) = Config::load(&config_path) {
        config = loaded;
    }
    if !config_path.exists() {
        let _ = config.save(&config_path);
    }
    let lang = i18n::resolve(&config.language);

    // Single instance.
    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\MicSwitchLite"))
            .map_err(|e| format!("CreateMutexW failed: {e}"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let body = wide_i18n(i18n::t(lang, Key::DlgAlreadyRunning));
            let title: Vec<u16> = "MicSwitchLite"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let _ = MessageBoxW(
                None,
                windows::core::PCWSTR(body.as_ptr()),
                windows::core::PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONWARNING,
            );
            return Ok(());
        }
        let _ = mutex;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    {
        let logging = config.logging.clone();
        let log_path = resolve_log_path(&config_path, &logging);
        log::configure(
            logging.enabled,
            &log_path,
            logging.max_size_kb as u64 * 1024,
        );
        log::info(&format!(
            "app started: version {} config={} log={} portable={}",
            env!("CARGO_PKG_VERSION"),
            config_path.display(),
            log_path.display(),
            crate::config::is_portable()
        ));
    }
    let custom_live = config.icons.live.clone();
    let custom_muted = config.icons.muted.clone();
    let config = Arc::new(Mutex::new(config));

    let icon_live = make_or_load_icon(&custom_live, false)?;
    let icon_muted = make_or_load_icon(&custom_muted, true)?;

    let tray_hwnd = create_tray_window()?;

    let initial_muted = {
        let cfg = config.lock().unwrap();
        audio::state_any(Flow::Input, &cfg.microphone)
            .ok()
            .and_then(|ep| ep.muted)
            .unwrap_or(false)
    };

    let tray_tip = i18n::t(
        lang,
        if initial_muted {
            Key::TrayMuted
        } else {
            Key::TrayLive
        },
    );
    let tray = TrayIcon::add(
        tray_hwnd,
        WM_APP_TRAY,
        if initial_muted { icon_muted } else { icon_live },
        tray_tip,
    )
    .map_err(|e| format!("tray: {e}"))?;

    let (rt_tx, rt_rx) = mpsc::channel::<RtMsg>();
    let runtime = Runtime::new(
        rt_rx,
        rt_tx.clone(),
        Arc::clone(&config),
        config_path.clone(),
        tray_hwnd.0 as isize,
    );
    let rt_thread = thread::Builder::new()
        .name("runtime".to_string())
        .spawn(move || runtime.run())
        .map_err(|e| format!("runtime thread failed: {e}"))?;

    let watcher_cfg = Arc::clone(&config);
    let watcher_tx = rt_tx.clone();
    let _watcher = thread::Builder::new()
        .name("state-watcher".to_string())
        .spawn(move || watcher_loop(watcher_cfg, watcher_tx))
        .ok();

    {
        let mut guard = APP.lock().map_err(|_| "APP state poisoned")?;
        *guard = Some(SendApp(Box::new(AppState {
            config: Arc::clone(&config),
            config_path: config_path.clone(),
            tray,
            icon_live,
            icon_muted,
            tray_hwnd,
            hwnd_settings: None,
            settings_ctx: None,
            rt_tx,
            rt_thread: Some(rt_thread),
            mic_muted: initial_muted,
        })));
    }

    let start_minimized = config.lock().unwrap().start_minimized;
    if options.show_settings || !start_minimized {
        show_settings_window();
    }

    if let Some(seconds) = options.max_seconds {
        let hwnd_isize = tray_hwnd.0 as isize;
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(seconds));
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_isize as *mut c_void)),
                    WM_APP_STOP,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        // Keyboard navigation (Tab / Shift+Tab / arrows / Space / Esc / Enter)
        // for the settings window through the standard dialog manager. Only
        // keyboard messages may go to IsDialogMessageW: feeding it mouse
        // messages as well prevents the tooltip control's TTF_SUBCLASS from
        // ever seeing the hover and the tooltips stay invisible.
        let is_keyboard = matches!(
            msg.message,
            WM_KEYDOWN
                | WM_KEYUP
                | WM_CHAR
                | WM_DEADCHAR
                | WM_SYSKEYDOWN
                | WM_SYSKEYUP
                | WM_SYSCHAR
                | WM_SYSDEADCHAR
        );
        if is_keyboard {
            let settings_hwnd = APP
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().and_then(|app| app.hwnd_settings));
            if let Some(settings) = settings_hwnd {
                let belongs =
                    msg.hwnd == settings || unsafe { IsChild(settings, msg.hwnd).as_bool() };
                if belongs && unsafe { IsDialogMessageW(settings, &msg).as_bool() } {
                    continue;
                }
            }
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_to_alpha_maps_ends_and_midpoint() {
        assert_eq!(percent_to_alpha(0), 0);
        assert_eq!(percent_to_alpha(100), 255);
        assert_eq!(percent_to_alpha(50), 128);
        assert_eq!(percent_to_alpha(200), 255);
    }
}
