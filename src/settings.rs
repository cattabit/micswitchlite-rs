//! Main settings window in raw Win32: devices, hotkeys (with capture),
//! notifications, overlay, output control, behaviour checkboxes.
//!
//! The window edits a shared `Config` and calls `on_apply` after every
//! meaningful change (auto-apply; there is no separate Save button).

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, GetStockObject, WHITE_BRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, CB_ADDSTRING,
    CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW,
    DestroyWindow, EN_CHANGE, ES_AUTOHSCROLL, GWLP_USERDATA, GetDlgItem, GetWindowLongPtrW,
    GetWindowTextW, HMENU, IDC_ARROW, LoadCursorW, PostMessageW, RegisterClassExW, SW_HIDE,
    SW_SHOW, SendMessageW, SetWindowLongPtrW, SetWindowTextW, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_HSCROLL, WM_NCCREATE, WM_NCDESTROY, WNDCLASSEXW, WS_CHILD,
    WS_GROUP, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, w};

use crate::audio::{self, Endpoint, Flow};
use crate::config::{Config, HotkeyCfg, MuteMode};
use crate::hotkey;
use crate::sound::SoundSpec;

use windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;

pub const MSG_SETTINGS_STATE: u32 = 0x8000 + 30;
pub const MSG_SETTINGS_DESTROYED: u32 = 0x8000 + 31;

// Trackbar messages (comctl32; numeric values are stable ABI).
const TBM_GETPOS: u32 = 0x0400;
const TBM_SETPOS: u32 = 0x0405;
const TBM_SETRANGE: u32 = 0x0406;
const TBM_SETTICFREQ: u32 = 0x0414;
const TBS_HORZ: u32 = 0;

// Control IDs.
const ID_MIC_COMBO: i32 = 100;
const ID_MIC_STATE: i32 = 101;
const ID_MUTED_CHECK: i32 = 102;
const ID_MIC_VOL_ENABLE: i32 = 103;
const ID_MIC_VOL: i32 = 104;
const ID_MIC_VOL_LABEL: i32 = 105;
const ID_NOTIF_ENABLE: i32 = 110;
const ID_NOTIF_MUTE_EDIT: i32 = 111;
const ID_NOTIF_MUTE_PLAY: i32 = 112;
const ID_NOTIF_UNMUTE_EDIT: i32 = 113;
const ID_NOTIF_UNMUTE_PLAY: i32 = 114;
const ID_NOTIF_VOL: i32 = 115;
const ID_NOTIF_VOL_LABEL: i32 = 116;
const ID_NOTIF_OUTPUT: i32 = 117;
const ID_OVERLAY_ENABLE: i32 = 120;
const ID_OVERLAY_VIS: i32 = 121;
const ID_OVERLAY_OPACITY: i32 = 122;
const ID_OVERLAY_OPACITY_LABEL: i32 = 123;
const ID_OVERLAY_SIZE: i32 = 124;
const ID_OVERLAY_SIZE_LABEL: i32 = 125;
const ID_OVERLAY_LOCKED: i32 = 126;
const ID_MODE_TOGGLE: i32 = 130;
const ID_MODE_PTT: i32 = 131;
const ID_MODE_PTM: i32 = 132;
const ID_HK_MAIN: i32 = 133;
const ID_HK_ALT: i32 = 134;
const ID_HK_SUPPRESS: i32 = 135;
const ID_HK_IGNORE: i32 = 136;
const ID_HK_ADVANCED: i32 = 137;
const ID_HK_EXTRA_BASE: i32 = 140; // 5 slots * 2 (button, clear)
const ID_OUT_ENABLE: i32 = 160;
const ID_OUT_DEVICE: i32 = 161;
const ID_OUT_BASE: i32 = 162; // 5 slots * 2 (button, clear)
const ID_MIN_ON_CLOSE: i32 = 180;
const ID_START_MIN: i32 = 181;
const ID_RUN_AT_LOGIN: i32 = 182;
const ID_BTN_CLOSE: i32 = 190;
const ID_BTN_EXIT: i32 = 191;
const ID_STATUS: i32 = 192;

const CLASS_NAME: PCWSTR = w!("MicSwitchLiteSettings");
const CAPTURE_HINT: PCWSTR = w!("Press keys / mouse button… (Esc cancels)");

const EXTRA_LABELS: [&str; 5] = ["Toggle", "Mute", "Un-mute", "Push-to-talk", "Push-to-mute"];
const OUT_LABELS: [&str; 5] = ["Toggle", "Mute", "Un-mute", "Volume up", "Volume down"];
const VIS_LABELS: [&str; 4] = ["Always", "Never", "When muted", "When un-muted"];
const VIS_VALUES: [&str; 4] = ["always", "never", "when-muted", "when-unmuted"];

/// Callbacks and shared state provided by the application.
pub struct SettingsContext {
    pub config: Arc<Mutex<Config>>,
    pub devices_input: Vec<Endpoint>,
    pub devices_output: Vec<Endpoint>,
    /// Persist + apply the config after a UI change.
    pub on_apply: Box<dyn Fn(&Config) + Send + Sync>,
    pub on_run_at_login: Box<dyn Fn(bool) -> Result<(), String> + Send + Sync>,
    pub on_exit: Box<dyn Fn() + Send + Sync>,
}

struct SettingsState {
    hwnd: HWND,
    owner: HWND,
    ctx: Arc<SettingsContext>,
    /// endpoint spec per combo index
    mic_specs: Vec<String>,
    out_specs: Vec<String>,
    mic_muted: Option<bool>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn get_text(hwnd: HWND, id: i32) -> String {
    unsafe {
        let Ok(control) = GetDlgItem(Some(hwnd), id) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(control, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..len.min(buf.len())])
    }
}

fn set_text(hwnd: HWND, id: i32, text: &str) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id) {
            let _ = SetWindowTextW(control, PCWSTR(wide(text).as_ptr()));
        }
    }
}

fn get_check(hwnd: HWND, id: i32) -> bool {
    unsafe {
        match GetDlgItem(Some(hwnd), id) {
            Ok(control) => SendMessageW(control, BM_GETCHECK, None, None).0 != 0,
            Err(_) => false,
        }
    }
}

fn set_check(hwnd: HWND, id: i32, checked: bool) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id) {
            // BST_CHECKED == 1
            SendMessageW(
                control,
                BM_SETCHECK,
                Some(WPARAM(if checked { 1 } else { 0 })),
                None,
            );
        }
    }
}

fn combo_add(hwnd: HWND, id: i32, text: &str) {
    unsafe {
        if let Ok(combo) = GetDlgItem(Some(hwnd), id) {
            let w = wide(text);
            SendMessageW(
                combo,
                CB_ADDSTRING,
                Some(WPARAM(0)),
                Some(LPARAM(w.as_ptr() as isize)),
            );
        }
    }
}

fn combo_select(hwnd: HWND, id: i32, index: usize) {
    unsafe {
        if let Ok(combo) = GetDlgItem(Some(hwnd), id) {
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
        }
    }
}

fn combo_index(hwnd: HWND, id: i32) -> Option<usize> {
    unsafe {
        let combo = GetDlgItem(Some(hwnd), id).ok()?;
        let index = SendMessageW(combo, CB_GETCURSEL, None, None).0;
        if index < 0 {
            None
        } else {
            Some(index as usize)
        }
    }
}

fn slider_get(hwnd: HWND, id: i32) -> i32 {
    unsafe {
        match GetDlgItem(Some(hwnd), id) {
            Ok(control) => SendMessageW(control, TBM_GETPOS, None, None).0 as i32,
            Err(_) => 0,
        }
    }
}

fn slider_set(hwnd: HWND, id: i32, min: i32, max: i32, pos: i32) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id) {
            let range = ((max as u32) << 16) | (min as u32 & 0xFFFF);
            SendMessageW(
                control,
                TBM_SETRANGE,
                Some(WPARAM(1)),
                Some(LPARAM(range as isize)),
            );
            SendMessageW(
                control,
                TBM_SETTICFREQ,
                Some(WPARAM(((max - min).max(1) / 5 + 1) as usize)),
                None,
            );
            SendMessageW(
                control,
                TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM(pos as isize)),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_control(
    parent: HWND,
    class: PCWSTR,
    text: PCWSTR,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
) -> HWND {
    unsafe {
        CreateWindowExW(
            Default::default(),
            class,
            text,
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                style | WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0,
            ),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as isize as *mut c_void)),
            None,
            None,
        )
        .unwrap_or_default()
    }
}

fn label(parent: HWND, text: &str, x: i32, y: i32, w: i32, id: i32) -> HWND {
    make_control(
        parent,
        w!("STATIC"),
        PCWSTR(wide(text).as_ptr()),
        0,
        x,
        y,
        w,
        18,
        id,
    )
}

fn push_button(parent: HWND, text: &str, x: i32, y: i32, w: i32, h: i32, id: i32) -> HWND {
    make_control(
        parent,
        w!("BUTTON"),
        PCWSTR(wide(text).as_ptr()),
        0,
        x,
        y,
        w,
        h,
        id,
    )
}

fn checkbox(parent: HWND, text: &str, x: i32, y: i32, w: i32, id: i32) {
    make_control(
        parent,
        w!("BUTTON"),
        PCWSTR(wide(text).as_ptr()),
        BS_AUTOCHECKBOX as u32,
        x,
        y,
        w,
        20,
        id,
    );
}

fn radio(parent: HWND, text: &str, x: i32, y: i32, w: i32, id: i32, group_start: bool) {
    let extra = if group_start { WS_GROUP.0 } else { 0 };
    make_control(
        parent,
        w!("BUTTON"),
        PCWSTR(wide(text).as_ptr()),
        BS_AUTORADIOBUTTON as u32 | extra,
        x,
        y,
        w,
        20,
        id,
    );
}

fn combo(parent: HWND, x: i32, y: i32, w: i32, id: i32) {
    make_control(
        parent,
        w!("COMBOBOX"),
        PCWSTR::null(),
        (CBS_DROPDOWNLIST as u32) | WS_VSCROLL.0,
        x,
        y,
        w,
        220,
        id,
    );
}

fn edit(parent: HWND, x: i32, y: i32, w: i32, id: i32) {
    make_control(
        parent,
        w!("EDIT"),
        PCWSTR::null(),
        ES_AUTOHSCROLL as u32 | 0x0080_0000, // WS_BORDER
        x,
        y,
        w,
        20,
        id,
    );
}

fn slider(parent: HWND, x: i32, y: i32, w: i32, id: i32) {
    make_control(
        parent,
        w!("msctls_trackbar32"),
        PCWSTR::null(),
        TBS_HORZ,
        x,
        y - 6,
        w,
        28,
        id,
    );
}

/// Builds all child controls for a fresh window and fills them from config.
fn build_controls(state: &SettingsState) {
    let hwnd = state.hwnd;
    let config = state.ctx.config.lock().unwrap().clone();

    // ---------------- left column ----------------
    let lx = 16;
    let cx = 170; // control column
    let cw = 270;
    label(hwnd, "Microphone:", lx, 16, 150, 0);
    combo(hwnd, cx, 12, cw, ID_MIC_COMBO);
    label(hwnd, "State:", lx, 44, 60, 0);
    label(hwnd, "(unknown)", cx, 44, 240, ID_MIC_STATE);
    make_control(
        hwnd,
        w!("BUTTON"),
        w!("Muted"),
        BS_AUTOCHECKBOX as u32,
        lx,
        70,
        120,
        20,
        ID_MUTED_CHECK,
    );

    checkbox(
        hwnd,
        "Control microphone volume",
        lx,
        100,
        240,
        ID_MIC_VOL_ENABLE,
    );
    slider(hwnd, cx + 40, 100, 130, ID_MIC_VOL);
    label(hwnd, "50%", cx + 180, 100, 60, ID_MIC_VOL_LABEL);

    label(hwnd, "— Notifications —", lx, 136, 200, 0);
    checkbox(
        hwnd,
        "Enable notification sounds",
        lx,
        158,
        260,
        ID_NOTIF_ENABLE,
    );
    label(hwnd, "When muted:", lx, 186, 120, 0);
    edit(hwnd, cx, 182, 190, ID_NOTIF_MUTE_EDIT);
    push_button(hwnd, "Play", cx + 198, 181, 56, 22, ID_NOTIF_MUTE_PLAY);
    label(hwnd, "When un-muted:", lx, 214, 130, 0);
    edit(hwnd, cx, 210, 190, ID_NOTIF_UNMUTE_EDIT);
    push_button(hwnd, "Play", cx + 198, 209, 56, 22, ID_NOTIF_UNMUTE_PLAY);
    label(hwnd, "Volume:", lx, 244, 120, 0);
    slider(hwnd, cx + 40, 244, 130, ID_NOTIF_VOL);
    label(hwnd, "100%", cx + 180, 244, 60, ID_NOTIF_VOL_LABEL);
    label(hwnd, "Output device:", lx, 276, 150, 0);
    combo(hwnd, cx, 272, cw, ID_NOTIF_OUTPUT);

    label(hwnd, "— Overlay —", lx, 310, 200, 0);
    checkbox(hwnd, "Show overlay", lx, 334, 200, ID_OVERLAY_ENABLE);
    label(hwnd, "Visibility:", lx, 362, 120, 0);
    combo(hwnd, cx, 358, 180, ID_OVERLAY_VIS);
    label(hwnd, "Opacity:", lx, 392, 120, 0);
    slider(hwnd, cx + 40, 392, 130, ID_OVERLAY_OPACITY);
    label(hwnd, "100%", cx + 180, 392, 60, ID_OVERLAY_OPACITY_LABEL);
    label(hwnd, "Size:", lx, 422, 120, 0);
    slider(hwnd, cx + 40, 422, 130, ID_OVERLAY_SIZE);
    label(hwnd, "120 px", cx + 180, 422, 70, ID_OVERLAY_SIZE_LABEL);
    checkbox(
        hwnd,
        "Lock overlay (click-through, double-click unlocks)",
        lx,
        452,
        420,
        ID_OVERLAY_LOCKED,
    );

    // ---------------- right column ----------------
    let rx = 500;
    let rcx = 640;
    label(hwnd, "— Hotkeys —", rx, 16, 200, 0);
    radio(hwnd, "Toggle mute", rx, 42, 110, ID_MODE_TOGGLE, true);
    radio(hwnd, "Push-to-talk", rx + 110, 42, 110, ID_MODE_PTT, false);
    radio(hwnd, "Push-to-mute", rx + 220, 42, 110, ID_MODE_PTM, false);
    label(hwnd, "Hotkey:", rx, 74, 130, 0);
    push_button(hwnd, "(none)", rcx, 70, 190, 24, ID_HK_MAIN);
    label(hwnd, "Alternative:", rx, 102, 130, 0);
    push_button(hwnd, "(none)", rcx, 98, 190, 24, ID_HK_ALT);
    checkbox(hwnd, "Suppress key", rx, 132, 130, ID_HK_SUPPRESS);
    checkbox(hwnd, "Ignore modifiers", rx + 150, 132, 150, ID_HK_IGNORE);
    checkbox(
        hwnd,
        "Enable advanced hotkeys",
        rx,
        160,
        240,
        ID_HK_ADVANCED,
    );
    let extra_y = 190;
    for (i, text) in EXTRA_LABELS.iter().enumerate() {
        let y = extra_y + i as i32 * 28;
        label(hwnd, text, rx, y + 3, 120, 0);
        let id = ID_HK_EXTRA_BASE + i as i32 * 2;
        push_button(hwnd, "(none)", rcx, y, 190, 24, id);
        push_button(hwnd, "✕", rcx + 196, y, 26, 24, id + 1);
    }

    label(hwnd, "— Output control —", rx, 336, 220, 0);
    checkbox(hwnd, "Enable output control", rx, 360, 220, ID_OUT_ENABLE);
    label(hwnd, "Output device:", rx, 388, 130, 0);
    combo(hwnd, rcx, 384, 190, ID_OUT_DEVICE);
    let out_y = 416;
    for (i, text) in OUT_LABELS.iter().enumerate() {
        let y = out_y + i as i32 * 28;
        label(hwnd, text, rx, y + 3, 120, 0);
        let id = ID_OUT_BASE + i as i32 * 2;
        push_button(hwnd, "(none)", rcx, y, 190, 24, id);
        push_button(hwnd, "✕", rcx + 196, y, 26, 24, id + 1);
    }

    checkbox(hwnd, "Minimize on close", rx, 566, 200, ID_MIN_ON_CLOSE);
    checkbox(hwnd, "Start minimized", rx + 150, 566, 170, ID_START_MIN);
    checkbox(hwnd, "Run at login", rx, 592, 200, ID_RUN_AT_LOGIN);

    // Bottom row.
    push_button(hwnd, "Close", 500, 640, 100, 26, ID_BTN_CLOSE);
    push_button(hwnd, "Exit app", 610, 640, 100, 26, ID_BTN_EXIT);
    label(hwnd, "", 16, 644, 470, ID_STATUS);

    // Values.
    init_values(state, &config);
}

fn init_values(state: &SettingsState, config: &Config) {
    let hwnd = state.hwnd;
    // Device combos.
    for (i, ep) in state.mic_specs.iter().enumerate() {
        let text = if ep.is_empty() {
            "Default (system default)".to_string()
        } else if ep == "all" {
            "All microphones".to_string()
        } else {
            state
                .ctx
                .devices_input
                .iter()
                .find(|d| &d.id == ep)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| format!("{ep} (unavailable)"))
        };
        combo_add(hwnd, ID_MIC_COMBO, &text);
        if ep == &config.microphone {
            combo_select(hwnd, ID_MIC_COMBO, i);
        }
    }
    for (i, ep) in state.out_specs.iter().enumerate() {
        let text = if ep.is_empty() {
            "Default output".to_string()
        } else {
            state
                .ctx
                .devices_output
                .iter()
                .find(|d| &d.id == ep)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| format!("{ep} (unavailable)"))
        };
        combo_add(hwnd, ID_NOTIF_OUTPUT, &text);
        combo_add(hwnd, ID_OUT_DEVICE, &text);
        if ep == &config.notifications.output {
            combo_select(hwnd, ID_NOTIF_OUTPUT, i);
        }
        if ep == &config.output_control.device {
            combo_select(hwnd, ID_OUT_DEVICE, i);
        }
    }

    // Checkboxes.
    set_check(hwnd, ID_MIC_VOL_ENABLE, false);
    set_check(hwnd, ID_NOTIF_ENABLE, config.notifications.enabled);
    set_check(hwnd, ID_OVERLAY_ENABLE, config.overlay.enabled);
    set_check(hwnd, ID_OVERLAY_LOCKED, config.overlay.locked);
    set_check(hwnd, ID_HK_SUPPRESS, config.hotkey.suppress);
    set_check(hwnd, ID_HK_IGNORE, config.hotkey.ignore_modifiers);
    set_check(hwnd, ID_HK_ADVANCED, config.advanced_hotkeys_enabled);
    set_check(hwnd, ID_OUT_ENABLE, config.output_control.enabled);
    set_check(hwnd, ID_MIN_ON_CLOSE, config.minimize_on_close);
    set_check(hwnd, ID_START_MIN, config.start_minimized);
    set_check(hwnd, ID_RUN_AT_LOGIN, crate::autostart::is_enabled());

    // Radios.
    let mode_id = match config.mute_mode {
        MuteMode::Toggle => ID_MODE_TOGGLE,
        MuteMode::PushToTalk => ID_MODE_PTT,
        MuteMode::PushToMute => ID_MODE_PTM,
    };
    set_check(hwnd, mode_id, true);

    // Hotkey buttons.
    for (id, cfg) in hotkey_button_map(config) {
        let text = if cfg.key.trim().is_empty() {
            "(none)".to_string()
        } else {
            cfg.key.clone()
        };
        push_button_set_text(hwnd, id, &text);
    }
    push_button_set_text(
        hwnd,
        ID_HK_ALT,
        if config.hotkey.alternative.trim().is_empty() {
            "(none)"
        } else {
            &config.hotkey.alternative
        },
    );

    // Overlay visibility.
    for (i, value) in VIS_VALUES.iter().enumerate() {
        combo_add(hwnd, ID_OVERLAY_VIS, VIS_LABELS[i]);
        if *value == config.overlay.visibility {
            combo_select(hwnd, ID_OVERLAY_VIS, i);
        }
    }

    // Sliders.
    slider_set(hwnd, ID_MIC_VOL, 0, 100, 100);
    slider_set(
        hwnd,
        ID_NOTIF_VOL,
        0,
        100,
        config.notifications.volume as i32,
    );
    slider_set(
        hwnd,
        ID_OVERLAY_OPACITY,
        10,
        100,
        config.overlay.opacity as i32,
    );
    slider_set(
        hwnd,
        ID_OVERLAY_SIZE,
        crate::overlay::raster::MIN_SIZE as i32,
        crate::overlay::raster::MAX_SIZE as i32,
        config.overlay.size as i32,
    );

    // Edits + labels.
    set_text(hwnd, ID_NOTIF_MUTE_EDIT, &config.notifications.mute_sound);
    set_text(
        hwnd,
        ID_NOTIF_UNMUTE_EDIT,
        &config.notifications.unmute_sound,
    );
    set_text(
        hwnd,
        ID_NOTIF_VOL_LABEL,
        &format!("{}%", config.notifications.volume),
    );
    set_text(
        hwnd,
        ID_OVERLAY_OPACITY_LABEL,
        &format!("{}%", config.overlay.opacity),
    );
    set_text(
        hwnd,
        ID_OVERLAY_SIZE_LABEL,
        &format!("{} px", config.overlay.size),
    );
    set_text(hwnd, ID_STATUS, "");
}

fn push_button_set_text(hwnd: HWND, id: i32, text: &str) {
    set_text(hwnd, id, text);
}

/// (button id, hotkey config) pairs for all hotkey rows.
fn hotkey_button_map(config: &Config) -> Vec<(i32, &HotkeyCfg)> {
    vec![
        (ID_HK_MAIN, &config.hotkey),
        (ID_HK_EXTRA_BASE, &config.extra_hotkeys.toggle),
        (ID_HK_EXTRA_BASE + 2, &config.extra_hotkeys.mute),
        (ID_HK_EXTRA_BASE + 4, &config.extra_hotkeys.unmute),
        (ID_HK_EXTRA_BASE + 6, &config.extra_hotkeys.push_to_talk),
        (ID_HK_EXTRA_BASE + 8, &config.extra_hotkeys.push_to_mute),
        (ID_OUT_BASE, &config.output_control.toggle),
        (ID_OUT_BASE + 2, &config.output_control.mute),
        (ID_OUT_BASE + 4, &config.output_control.unmute),
        (ID_OUT_BASE + 6, &config.output_control.volume_up),
        (ID_OUT_BASE + 8, &config.output_control.volume_down),
    ]
}

fn hotkey_cfg_mut(config: &mut Config, button_id: i32) -> Option<&mut HotkeyCfg> {
    match button_id {
        ID_HK_MAIN | ID_HK_ALT => Some(&mut config.hotkey),
        ID_HK_EXTRA_BASE => Some(&mut config.extra_hotkeys.toggle),
        x if x == ID_HK_EXTRA_BASE + 2 => Some(&mut config.extra_hotkeys.mute),
        x if x == ID_HK_EXTRA_BASE + 4 => Some(&mut config.extra_hotkeys.unmute),
        x if x == ID_HK_EXTRA_BASE + 6 => Some(&mut config.extra_hotkeys.push_to_talk),
        x if x == ID_HK_EXTRA_BASE + 8 => Some(&mut config.extra_hotkeys.push_to_mute),
        ID_OUT_BASE => Some(&mut config.output_control.toggle),
        x if x == ID_OUT_BASE + 2 => Some(&mut config.output_control.mute),
        x if x == ID_OUT_BASE + 4 => Some(&mut config.output_control.unmute),
        x if x == ID_OUT_BASE + 6 => Some(&mut config.output_control.volume_up),
        x if x == ID_OUT_BASE + 8 => Some(&mut config.output_control.volume_down),
        _ => None,
    }
}

fn collect_config(state: &SettingsState) -> Config {
    let hwnd = state.hwnd;
    let snapshot = state.ctx.config.lock().unwrap().clone();
    let mut cfg = snapshot.clone();

    if let Some(index) = combo_index(hwnd, ID_MIC_COMBO) {
        if let Some(spec) = state.mic_specs.get(index) {
            cfg.microphone = spec.clone();
        }
    }
    cfg.mute_mode = if get_check(hwnd, ID_MODE_TOGGLE) {
        MuteMode::Toggle
    } else if get_check(hwnd, ID_MODE_PTT) {
        MuteMode::PushToTalk
    } else {
        MuteMode::PushToMute
    };
    cfg.hotkey.suppress = get_check(hwnd, ID_HK_SUPPRESS);
    cfg.hotkey.ignore_modifiers = get_check(hwnd, ID_HK_IGNORE);
    cfg.advanced_hotkeys_enabled = get_check(hwnd, ID_HK_ADVANCED);

    cfg.notifications.enabled = get_check(hwnd, ID_NOTIF_ENABLE);
    cfg.notifications.mute_sound = get_text(hwnd, ID_NOTIF_MUTE_EDIT).trim().to_string();
    cfg.notifications.unmute_sound = get_text(hwnd, ID_NOTIF_UNMUTE_EDIT).trim().to_string();
    cfg.notifications.volume = slider_get(hwnd, ID_NOTIF_VOL).clamp(0, 100) as u8;
    if let Some(index) = combo_index(hwnd, ID_NOTIF_OUTPUT) {
        if let Some(spec) = state.out_specs.get(index) {
            cfg.notifications.output = spec.clone();
        }
    }

    cfg.overlay.enabled = get_check(hwnd, ID_OVERLAY_ENABLE);
    if let Some(index) = combo_index(hwnd, ID_OVERLAY_VIS) {
        if let Some(value) = VIS_VALUES.get(index) {
            cfg.overlay.visibility = (*value).to_string();
        }
    }
    cfg.overlay.opacity = slider_get(hwnd, ID_OVERLAY_OPACITY).clamp(0, 100) as u8;
    cfg.overlay.size = slider_get(hwnd, ID_OVERLAY_SIZE).clamp(
        crate::overlay::raster::MIN_SIZE as i32,
        crate::overlay::raster::MAX_SIZE as i32,
    ) as u32;
    cfg.overlay.locked = get_check(hwnd, ID_OVERLAY_LOCKED);

    cfg.output_control.enabled = get_check(hwnd, ID_OUT_ENABLE);
    if let Some(index) = combo_index(hwnd, ID_OUT_DEVICE) {
        if let Some(spec) = state.out_specs.get(index) {
            cfg.output_control.device = spec.clone();
        }
    }

    cfg.minimize_on_close = get_check(hwnd, ID_MIN_ON_CLOSE);
    cfg.start_minimized = get_check(hwnd, ID_START_MIN);
    cfg.run_at_login = get_check(hwnd, ID_RUN_AT_LOGIN);
    cfg
}

fn commit(state: &SettingsState) {
    let cfg = collect_config(state);
    if let Err(e) = cfg.validate() {
        set_text(state.hwnd, ID_STATUS, &format!("Not applied: {e}"));
        return;
    }
    {
        let mut current = state.ctx.config.lock().unwrap();
        *current = cfg.clone();
    }
    (state.ctx.on_apply)(&cfg);
    set_text(state.hwnd, ID_STATUS, "Applied");
}

fn update_mic_ui(state: &SettingsState, muted: bool) {
    let hwnd = state.hwnd;
    set_check(hwnd, ID_MUTED_CHECK, muted);
    let device = state.ctx.config.lock().unwrap().microphone.clone();
    let status = format!(
        "{} — {}",
        if muted { "MUTED" } else { "live" },
        if device.is_empty() {
            "default device".to_string()
        } else if device == "all" {
            "all microphones".to_string()
        } else {
            state
                .ctx
                .devices_input
                .iter()
                .find(|d| d.id == device)
                .map(|d| d.name.clone())
                .unwrap_or(device)
        }
    );
    set_text(hwnd, ID_MIC_STATE, &status);
}

fn capture_hotkey(state: &SettingsState, button_id: i32) {
    set_text(
        state.hwnd,
        ID_STATUS,
        "Press keys / mouse button… (Esc cancels)",
    );
    match hotkey::capture::capture(Duration::from_secs(6)) {
        Ok(Some(gesture)) => {
            let text = gesture.to_string();
            let mut cfg = state.ctx.config.lock().unwrap().clone();
            let Some(slot) = hotkey_cfg_mut(&mut cfg, button_id) else {
                return;
            };
            if button_id == ID_HK_ALT {
                slot.alternative = text.clone();
            } else {
                slot.key = text.clone();
            }
            // Assigning a hotkey to an advanced slot implies the user wants
            // the advanced hotkeys active.
            let is_advanced = (ID_HK_EXTRA_BASE..ID_HK_EXTRA_BASE + 10).contains(&button_id);
            if is_advanced && !cfg.advanced_hotkeys_enabled {
                cfg.advanced_hotkeys_enabled = true;
                set_check(state.hwnd, ID_HK_ADVANCED, true);
            }
            if cfg.validate().is_ok() {
                {
                    let mut current = state.ctx.config.lock().unwrap();
                    *current = cfg.clone();
                }
                (state.ctx.on_apply)(&cfg);
                set_text(state.hwnd, button_id, &text);
                let status = if is_advanced {
                    "Hotkey set (advanced hotkeys enabled)"
                } else {
                    "Hotkey set"
                };
                set_text(state.hwnd, ID_STATUS, status);
            }
        }
        Ok(None) => {
            set_text(state.hwnd, ID_STATUS, "Capture cancelled");
        }
        Err(e) => {
            set_text(state.hwnd, ID_STATUS, &format!("Capture failed: {e}"));
        }
    }
}

fn clear_hotkey(state: &SettingsState, button_id: i32) {
    let mut cfg = state.ctx.config.lock().unwrap().clone();
    let Some(slot) = hotkey_cfg_mut(&mut cfg, button_id) else {
        return;
    };
    if button_id == ID_HK_ALT {
        slot.alternative.clear();
    } else {
        slot.key.clear();
    }
    {
        let mut current = state.ctx.config.lock().unwrap();
        *current = cfg.clone();
    }
    (state.ctx.on_apply)(&cfg);
    set_text(state.hwnd, button_id, "(none)");
    set_text(state.hwnd, ID_STATUS, "Hotkey cleared");
}

fn play_sound_preview(state: &SettingsState, edit_id: i32) {
    let Some(text) = Some(get_text(state.hwnd, edit_id).trim().to_string()) else {
        return;
    };
    if text.is_empty() {
        set_text(state.hwnd, ID_STATUS, "Empty sound");
        return;
    }
    let cfg = state.ctx.config.lock().unwrap().clone();
    match SoundSpec::parse(&text).and_then(|spec| spec.load()) {
        Ok(clip) => {
            let volume = cfg.notifications.volume as f32 / 100.0;
            match crate::sound::play(Some(cfg.notifications.output.as_str()), &clip, volume) {
                Ok(()) => set_text(state.hwnd, ID_STATUS, "Played"),
                Err(e) => set_text(state.hwnd, ID_STATUS, &format!("Play failed: {e}")),
            }
        }
        Err(e) => set_text(state.hwnd, ID_STATUS, &format!("Bad sound: {e}")),
    }
}

fn refresh_slider_labels(state: &SettingsState, control_id: i32) {
    let hwnd = state.hwnd;
    match control_id {
        ID_MIC_VOL => set_text(
            hwnd,
            ID_MIC_VOL_LABEL,
            &format!("{}%", slider_get(hwnd, ID_MIC_VOL)),
        ),
        ID_NOTIF_VOL => set_text(
            hwnd,
            ID_NOTIF_VOL_LABEL,
            &format!("{}%", slider_get(hwnd, ID_NOTIF_VOL)),
        ),
        ID_OVERLAY_OPACITY => set_text(
            hwnd,
            ID_OVERLAY_OPACITY_LABEL,
            &format!("{}%", slider_get(hwnd, ID_OVERLAY_OPACITY)),
        ),
        ID_OVERLAY_SIZE => set_text(
            hwnd,
            ID_OVERLAY_SIZE_LABEL,
            &format!("{} px", slider_get(hwnd, ID_OVERLAY_SIZE)),
        ),
        _ => {}
    }
}

fn handle_command(state: &mut SettingsState, id: i32, code: u32) {
    let hwnd = state.hwnd;
    match id {
        ID_BTN_CLOSE => unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        ID_BTN_EXIT => (state.ctx.on_exit)(),
        ID_MUTED_CHECK if code == BN_CLICKED => {
            let want = get_check(hwnd, ID_MUTED_CHECK);
            let cfg = state.ctx.config.lock().unwrap().clone();
            let res = audio::set_mute_any(Flow::Input, &cfg.microphone, want);
            match res {
                Ok(ep) => {
                    state.mic_muted = ep.muted;
                    if let Some(muted) = ep.muted {
                        update_mic_ui(state, muted);
                    }
                }
                Err(e) => set_text(hwnd, ID_STATUS, &format!("Mute failed: {e}")),
            }
        }
        ID_MIC_VOL => {}
        ID_NOTIF_MUTE_PLAY => play_sound_preview(state, ID_NOTIF_MUTE_EDIT),
        ID_NOTIF_UNMUTE_PLAY => play_sound_preview(state, ID_NOTIF_UNMUTE_EDIT),
        ID_RUN_AT_LOGIN if code == BN_CLICKED => {
            let want = get_check(hwnd, ID_RUN_AT_LOGIN);
            match (state.ctx.on_run_at_login)(want) {
                Ok(()) => commit(state),
                Err(e) => {
                    set_check(hwnd, ID_RUN_AT_LOGIN, !want);
                    set_text(hwnd, ID_STATUS, &format!("Autostart failed: {e}"));
                }
            }
        }
        ID_HK_MAIN | ID_HK_ALT => {
            if code == BN_CLICKED {
                capture_hotkey(state, id);
            }
        }
        _ => {
            // Extra/output hotkey buttons and their clear buttons.
            let extra_button = (ID_HK_EXTRA_BASE..ID_HK_EXTRA_BASE + 10).contains(&id)
                || (ID_OUT_BASE..ID_OUT_BASE + 10).contains(&id);
            if extra_button && code == BN_CLICKED {
                if id % 2 == 1 {
                    clear_hotkey(state, id - 1);
                } else {
                    capture_hotkey(state, id);
                }
                return;
            }
            match code {
                BN_CLICKED | CBN_SELCHANGE => {
                    commit(state);
                    if id == ID_MUTED_CHECK {
                        // handled above
                    }
                }
                EN_CHANGE => commit(state),
                _ => {}
            }
        }
    }
}

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // The state pointer travels in CREATESTRUCTW.lpCreateParams.
        unsafe {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            let state_ptr = create.lpCreateParams as *mut SettingsState;
            if !state_ptr.is_null() {
                (*state_ptr).hwnd = hwnd;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
            }
        }
        // Let DefWindowProc see WM_NCCREATE so the window caption is stored.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_NCDESTROY {
        unsafe {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
            if !ptr.is_null() {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let state = Box::from_raw(ptr);
                let _ = PostMessageW(
                    Some(state.owner),
                    MSG_SETTINGS_DESTROYED,
                    WPARAM(0),
                    LPARAM(0),
                );
                drop(state);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SettingsState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };
    match msg {
        WM_CREATE => {
            build_controls(state);
            let muted = audio::state_any(
                Flow::Input,
                &state.ctx.config.lock().unwrap().microphone.clone(),
            )
            .ok()
            .and_then(|ep| ep.muted);
            state.mic_muted = muted;
            if let Some(muted) = muted {
                update_mic_ui(state, muted);
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let brush = unsafe { GetStockObject(WHITE_BRUSH) };
            LRESULT(brush.0 as isize)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            handle_command(state, id, code);
            LRESULT(0)
        }
        WM_HSCROLL => {
            let control = HWND(lparam.0 as *mut c_void);
            let control_id =
                unsafe { windows::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(control) };
            match control_id {
                ID_MIC_VOL => {
                    refresh_slider_labels(state, ID_MIC_VOL);
                    let cfg = state.ctx.config.lock().unwrap().clone();
                    let scalar = slider_get(hwnd, ID_MIC_VOL) as f32 / 100.0;
                    let _ = audio::set_volume_any(Flow::Input, &cfg.microphone, scalar);
                }
                ID_NOTIF_VOL | ID_OVERLAY_OPACITY | ID_OVERLAY_SIZE => {
                    refresh_slider_labels(state, control_id);
                    commit(state);
                }
                _ => {}
            }
            LRESULT(0)
        }
        MSG_SETTINGS_STATE => {
            let muted = wparam.0 != 0;
            state.mic_muted = Some(muted);
            update_mic_ui(state, muted);
            LRESULT(0)
        }
        WM_CLOSE => {
            let minimize = state.ctx.config.lock().unwrap().minimize_on_close;
            if minimize {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, SW_HIDE);
                }
            } else {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Creates the settings window (starts hidden; caller shows it).
pub fn create(owner: HWND, ctx: Arc<SettingsContext>) -> Result<HWND, String> {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: windows::Win32::UI::Controls::INITCOMMONCONTROLSEX_ICC(
                ICC_BAR_CLASSES.0 | ICC_STANDARD_CLASSES.0,
            ),
        };
        let _ = InitCommonControlsEx(&icc);
        let module = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let instance = windows::Win32::Foundation::HINSTANCE(module.0);
        let app_icon = crate::tray::load_app_icon(instance).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(settings_proc),
            hInstance: instance,
            // One icon for both slots: identical artwork in the title bar and
            // the taskbar.
            hIcon: app_icon,
            hIconSm: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                (COLOR_WINDOW.0 + 1) as isize as *mut c_void,
            ),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        RegisterClassExW(&class);

        // Build device spec lists.
        let mut mic_specs = vec![String::new(), "all".to_string()];
        for ep in &ctx.devices_input {
            mic_specs.push(ep.id.clone());
        }
        if !ctx
            .devices_input
            .iter()
            .any(|d| d.id == ctx.config.lock().unwrap().microphone)
        {
            let current = ctx.config.lock().unwrap().microphone.clone();
            if !current.is_empty() && current != "all" {
                mic_specs.push(current);
            }
        }
        let mut out_specs = vec![String::new()];
        for ep in &ctx.devices_output {
            out_specs.push(ep.id.clone());
        }
        {
            let cfg = ctx.config.lock().unwrap();
            for spec in [&cfg.notifications.output, &cfg.output_control.device] {
                if !spec.is_empty() && !out_specs.contains(spec) {
                    out_specs.push(spec.clone());
                }
            }
        }

        let state = Box::new(SettingsState {
            hwnd: HWND::default(),
            owner,
            ctx,
            mic_specs,
            out_specs,
            mic_muted: None,
        });
        let state_ptr = Box::into_raw(state);
        let style = windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;
        let style = windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
            style.0
                & !windows::Win32::UI::WindowsAndMessaging::WS_THICKFRAME.0
                & !windows::Win32::UI::WindowsAndMessaging::WS_MAXIMIZEBOX.0,
        );
        let title = if crate::config::is_portable() {
            "MicSwitchLite (portable)"
        } else {
            "MicSwitchLite"
        };
        let title_w = wide(title);
        let created = CreateWindowExW(
            Default::default(),
            CLASS_NAME,
            PCWSTR(title_w.as_ptr()),
            style,
            120,
            80,
            1000,
            730,
            None,
            None,
            Some(instance),
            Some(state_ptr as *const c_void),
        );
        match created {
            Ok(hwnd) => Ok(hwnd),
            Err(e) => {
                // Window creation failed: reclaim the box (WM_NCCREATE never ran).
                drop(Box::from_raw(state_ptr));
                Err(format!("CreateWindowExW(settings) failed: {e}"))
            }
        }
    }
}

/// Shows / hides the settings window.
pub fn show(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, SW_SHOW);
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
    }
}

const _: [PCWSTR; 1] = [CAPTURE_HINT];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::VisibilityMode;

    #[test]
    fn visibility_tables_align() {
        assert_eq!(VIS_LABELS.len(), 4);
        assert_eq!(VIS_VALUES.len(), 4);
        for value in VIS_VALUES {
            assert!(VisibilityMode::parse(value).is_some());
        }
        assert_eq!(EXTRA_LABELS.len() * 2, 10);
        assert_eq!(OUT_LABELS.len() * 2, 10);
    }
}
