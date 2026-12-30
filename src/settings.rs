//! Main settings window in raw Win32: devices, hotkeys (with capture),
//! notifications, overlay, output control, behaviour checkboxes.
//!
//! The window edits a shared `Config` and calls `on_apply` after every
//! meaningful change (auto-apply; there is no separate Save button).

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, CreateFontIndirectW, DEFAULT_GUI_FONT, DeleteObject, GetStockObject, HFONT,
    HGDIOBJ, WHITE_BRUSH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_GROUPBOX,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, CreateWindowExW,
    DefWindowProcW, DestroyWindow, EN_CHANGE, ES_AUTOHSCROLL, EnumChildWindows, GWL_STYLE,
    GWLP_USERDATA, GetClientRect, GetDlgItem, GetWindowLongPtrW, GetWindowTextW, HMENU,
    HWND_BOTTOM, HWND_TOP, IDC_ARROW, LoadCursorW, NONCLIENTMETRICSW, PostMessageW,
    RegisterClassExW, SPI_GETNONCLIENTMETRICS, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SendMessageW, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, SystemParametersInfoW,
    WINDOW_EX_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_HSCROLL, WM_NCCREATE, WM_NCDESTROY, WM_SETFONT, WM_SIZE, WNDCLASSEXW, WS_CHILD,
    WS_EX_RTLREADING, WS_GROUP, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::BOOL;
use windows::core::{PCWSTR, w};

use crate::audio::{self, Endpoint, Flow};
use crate::config::{Config, HotkeyCfg, MuteMode};
use crate::hotkey;
use crate::i18n::{self, Key, Lang};
use crate::sound::SoundSpec;

use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{CREATESTRUCTW, HICON};

pub const MSG_SETTINGS_STATE: u32 = 0x8000 + 30;
pub const MSG_SETTINGS_DESTROYED: u32 = 0x8000 + 31;

// Trackbar messages (comctl32; numeric values are stable ABI).
const TBM_GETPOS: u32 = 0x0400;
const TBM_SETPOS: u32 = 0x0405;
const TBM_SETRANGE: u32 = 0x0406;
const TBM_SETTICFREQ: u32 = 0x0414;
const TBM_SETLINESIZE: u32 = 0x0415;
const TBM_SETPAGESIZE: u32 = 0x0417;
const TBS_HORZ: u32 = 0;
/// Overlay size slider and drag-resize step in pixels.
const SIZE_STEP: i32 = 10;

thread_local! {
    /// When the last hotkey capture finished (its Esc must not minimize).
    static LAST_CAPTURE: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

thread_local! {
    /// RTL layout state used while a settings window is being built:
    /// `(mirror, client_width)`. Instead of `WS_EX_LAYOUTRTL` on the frame
    /// (which also mirrors the title bar), x coordinates are mirrored here and
    /// text controls get `WS_EX_RTLREADING` so Arabic/Hebrew shape correctly.
    static MIRROR: std::cell::Cell<(bool, i32)> = const { std::cell::Cell::new((false, 0)) };
}

fn mirror_x(x: i32, w: i32) -> i32 {
    MIRROR.with(|m| {
        let (on, width) = m.get();
        if on { width - x - w } else { x }
    })
}

fn is_mirrored() -> bool {
    MIRROR.with(|m| m.get().0)
}

thread_local! {
    /// Temporarily suppress `WS_EX_RTLREADING` (numeric / latin value labels).
    static NO_RTL_READING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Controls and group boxes created during the current build, in creation
    /// order (used to establish the Tab order and group box z-order).
    static CREATED: std::cell::RefCell<Vec<HWND>> = const { std::cell::RefCell::new(Vec::new()) };
    static GROUPS: std::cell::RefCell<Vec<HWND>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn is_rtl_reading() -> bool {
    is_mirrored() && !NO_RTL_READING.with(|c| c.get())
}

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
const ID_LANG: i32 = 200;
const ID_HIDE_MIN_ON: i32 = 201;
const ID_STATE_TOAST: i32 = 202;

// Dialog manager notifications (IsDialogMessage).
const IDOK: i32 = 1;
const IDCANCEL: i32 = 2;

// Tooltips (comctl32).
const TTM_ADDTOOLW: u32 = 0x0400 + 50;
const TTM_SETMAXTIPWIDTH: u32 = 0x0400 + 24;
const TTS_ALWAYSTIP: u32 = 0x01;
const TTS_NOPREFIX: u32 = 0x02;
const TTF_IDISHWND: u32 = 0x0001;
const TTF_SUBCLASS: u32 = 0x0010;

const CLASS_NAME: PCWSTR = w!("MicSwitchLiteSettings");

const EXTRA_KEYS: [Key; 5] = [
    Key::ActToggle,
    Key::ActMute,
    Key::ActUnmute,
    Key::ActPtt,
    Key::ActPtm,
];
const OUT_KEYS: [Key; 5] = [
    Key::ActToggle,
    Key::ActMute,
    Key::ActUnmute,
    Key::ActVolUp,
    Key::ActVolDown,
];
const VIS_KEYS: [Key; 4] = [
    Key::VisAlways,
    Key::VisNever,
    Key::VisWhenMuted,
    Key::VisWhenUnmuted,
];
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
    /// Asks the app to recreate the window (language / RTL layout changed).
    pub on_relayout: Box<dyn Fn() + Send + Sync>,
}

struct SettingsState {
    hwnd: HWND,
    owner: HWND,
    ctx: Arc<SettingsContext>,
    /// endpoint spec per combo index
    mic_specs: Vec<String>,
    out_specs: Vec<String>,
    mic_muted: Option<bool>,
    lang: Lang,
    font: HFONT,
    /// First tab stop, focused when the window is activated.
    first_tab: HWND,
    tooltip: HWND,
    /// Owns the wide strings passed to the tooltip control.
    tip_texts: Vec<Vec<u16>>,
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

fn slider_set_pos(hwnd: HWND, id: i32, pos: i32) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id) {
            SendMessageW(
                control,
                TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM(pos as isize)),
            );
        }
    }
}

fn slider_set_steps(hwnd: HWND, id: i32, line: i32, page: i32) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id) {
            SendMessageW(
                control,
                TBM_SETLINESIZE,
                Some(WPARAM(0)),
                Some(LPARAM(line as isize)),
            );
            SendMessageW(
                control,
                TBM_SETPAGESIZE,
                Some(WPARAM(0)),
                Some(LPARAM(page as isize)),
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
    tabstop: bool,
) -> HWND {
    let x = mirror_x(x, w);
    let ex = if is_rtl_reading() {
        WS_EX_RTLREADING
    } else {
        WINDOW_EX_STYLE(0)
    };
    let tabs = if tabstop { WS_TABSTOP.0 } else { 0 };
    let handle = unsafe {
        CreateWindowExW(
            ex,
            class,
            text,
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                style | WS_CHILD.0 | WS_VISIBLE.0 | tabs,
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
    };
    if !handle.0.is_null() {
        CREATED.with(|c| c.borrow_mut().push(handle));
    }
    handle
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
        false,
    )
}

/// Value label ("100%", "120 px"): always read left-to-right, even in RTL.
fn value_label(parent: HWND, text: &str, x: i32, y: i32, w: i32, id: i32) {
    NO_RTL_READING.with(|c| c.set(true));
    label(parent, text, x, y, w, id);
    NO_RTL_READING.with(|c| c.set(false));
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
        true,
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
        true,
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
        group_start,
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
        true,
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
        true,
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
        true,
    );
}

/// Native Windows group box (`BS_GROUPBOX`) with a caption; child controls
/// are created afterwards so they sit above it in z-order.
fn group_box(parent: HWND, text: &str, x: i32, y: i32, w: i32, h: i32) {
    let x = mirror_x(x, w);
    let ex = if is_mirrored() {
        WS_EX_RTLREADING
    } else {
        WINDOW_EX_STYLE(0)
    };
    let handle = unsafe {
        CreateWindowExW(
            ex,
            w!("BUTTON"),
            PCWSTR(wide(text).as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                BS_GROUPBOX as u32 | WS_CHILD.0 | WS_VISIBLE.0,
            ),
            x,
            y,
            w,
            h,
            Some(parent),
            None,
            None,
            None,
        )
        .unwrap_or_default()
    };
    if !handle.0.is_null() {
        GROUPS.with(|c| c.borrow_mut().push(handle));
    }
}

/// Default Windows UI font (NONCLIENTMETRICS.lfMessageFont, e.g. Segoe UI 9pt;
/// falls back to the stock DEFAULT_GUI_FONT). No bold.
fn default_ui_font() -> HFONT {
    unsafe {
        let mut ncm = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        if SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            ncm.cbSize,
            Some(&mut ncm as *mut NONCLIENTMETRICSW as *mut c_void),
            Default::default(),
        )
        .is_ok()
        {
            let font = CreateFontIndirectW(&ncm.lfMessageFont);
            if !font.0.is_null() {
                return font;
            }
        }
        HFONT(GetStockObject(DEFAULT_GUI_FONT).0)
    }
}

unsafe extern "system" fn set_font_proc(child: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        SendMessageW(
            child,
            WM_SETFONT,
            Some(WPARAM(lparam.0 as usize)),
            Some(LPARAM(1)),
        );
    }
    BOOL(1)
}

fn apply_font(hwnd: HWND, font: HFONT) {
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        let _ = EnumChildWindows(Some(hwnd), Some(set_font_proc), LPARAM(font.0 as isize));
    }
}

/// Replaces the single `{}` placeholder in a translated template.
fn fill(template: &str, value: &str) -> String {
    template.replacen("{}", value, 1)
}

/// Builds all child controls for a fresh window and fills them from config.
fn build_controls(state: &mut SettingsState) {
    let hwnd = state.hwnd;
    let l = state.lang;
    let s = |k: Key| i18n::t(l, k);
    let config = state.ctx.config.lock().unwrap().clone();

    // ---------------- left column ----------------
    let lx = 26;
    let lw = 130;
    let cx = 160;
    let cw = 320;

    // Microphone group.
    group_box(hwnd, s(Key::GrpMicrophone), 12, 8, 488, 128);
    label(hwnd, s(Key::LblMicrophone), lx, 32, lw, 0);
    combo(hwnd, cx, 28, cw, ID_MIC_COMBO);
    label(hwnd, s(Key::LblState), lx, 58, lw, 0);
    label(hwnd, s(Key::StateUnknown), cx, 58, cw, ID_MIC_STATE);
    checkbox(hwnd, s(Key::ChkMuted), lx, 84, 140, ID_MUTED_CHECK);
    checkbox(hwnd, s(Key::ChkMicVolume), lx, 110, 236, ID_MIC_VOL_ENABLE);
    slider(hwnd, 270, 110, 130, ID_MIC_VOL);
    value_label(hwnd, "100%", 404, 110, 60, ID_MIC_VOL_LABEL);

    // Notifications group.
    group_box(hwnd, s(Key::GrpNotifications), 12, 144, 488, 164);
    checkbox(hwnd, s(Key::ChkNotifEnable), lx, 170, 330, ID_NOTIF_ENABLE);
    label(hwnd, s(Key::LblWhenMuted), lx, 198, lw, 0);
    edit(hwnd, cx, 194, 174, ID_NOTIF_MUTE_EDIT);
    push_button(
        hwnd,
        s(Key::BtnPlay),
        cx + 180,
        193,
        80,
        22,
        ID_NOTIF_MUTE_PLAY,
    );
    label(hwnd, s(Key::LblWhenUnmuted), lx, 224, lw, 0);
    edit(hwnd, cx, 220, 174, ID_NOTIF_UNMUTE_EDIT);
    push_button(
        hwnd,
        s(Key::BtnPlay),
        cx + 180,
        219,
        80,
        22,
        ID_NOTIF_UNMUTE_PLAY,
    );
    label(hwnd, s(Key::LblVolume), lx, 252, lw, 0);
    slider(hwnd, 270, 252, 130, ID_NOTIF_VOL);
    value_label(hwnd, "100%", 404, 252, 60, ID_NOTIF_VOL_LABEL);
    label(hwnd, s(Key::LblOutputDevice), lx, 280, lw, 0);
    combo(hwnd, cx, 276, cw, ID_NOTIF_OUTPUT);

    // Overlay group.
    group_box(hwnd, s(Key::GrpOverlay), 12, 316, 488, 190);
    checkbox(
        hwnd,
        s(Key::ChkOverlayShow),
        lx,
        342,
        300,
        ID_OVERLAY_ENABLE,
    );
    label(hwnd, s(Key::LblVisibility), lx, 370, lw, 0);
    combo(hwnd, cx, 366, 200, ID_OVERLAY_VIS);
    label(hwnd, s(Key::LblOpacity), lx, 398, lw, 0);
    slider(hwnd, 270, 398, 130, ID_OVERLAY_OPACITY);
    value_label(hwnd, "100%", 404, 398, 60, ID_OVERLAY_OPACITY_LABEL);
    label(hwnd, s(Key::LblSize), lx, 426, lw, 0);
    slider(hwnd, 270, 426, 130, ID_OVERLAY_SIZE);
    value_label(hwnd, "120 px", 404, 426, 70, ID_OVERLAY_SIZE_LABEL);
    checkbox(
        hwnd,
        s(Key::ChkOverlayLock),
        lx,
        452,
        450,
        ID_OVERLAY_LOCKED,
    );
    checkbox(hwnd, s(Key::ChkStateToast), lx, 478, 450, ID_STATE_TOAST);

    // Application group.
    group_box(hwnd, s(Key::GrpApplication), 12, 514, 488, 118);
    checkbox(hwnd, s(Key::ChkMinOnClose), lx, 540, 220, ID_MIN_ON_CLOSE);
    checkbox(
        hwnd,
        s(Key::ChkHideMinimized),
        252,
        540,
        228,
        ID_HIDE_MIN_ON,
    );
    checkbox(hwnd, s(Key::ChkStartMin), lx, 566, 220, ID_START_MIN);
    checkbox(hwnd, s(Key::ChkRunAtLogin), 252, 566, 228, ID_RUN_AT_LOGIN);
    label(hwnd, s(Key::LblLanguage), lx, 598, lw, 0);
    combo(hwnd, cx, 594, 236, ID_LANG);

    // ---------------- right column ----------------
    let rx = 524;
    let rw = 150;
    let rcx = 680;
    let rbtn = 214;

    // Hotkeys group.
    group_box(hwnd, s(Key::GrpHotkeys), 512, 8, 500, 306);
    radio(hwnd, s(Key::ModeToggle), 520, 34, 158, ID_MODE_TOGGLE, true);
    radio(hwnd, s(Key::ModePtt), 678, 34, 158, ID_MODE_PTT, false);
    radio(hwnd, s(Key::ModePtm), 836, 34, 158, ID_MODE_PTM, false);
    label(hwnd, s(Key::LblHotkey), rx, 66, rw, 0);
    push_button(hwnd, s(Key::HkNone), rcx, 62, rbtn, 24, ID_HK_MAIN);
    label(hwnd, s(Key::LblAlternative), rx, 94, rw, 0);
    push_button(hwnd, s(Key::HkNone), rcx, 90, rbtn, 24, ID_HK_ALT);
    checkbox(hwnd, s(Key::ChkSuppress), rx, 120, 160, ID_HK_SUPPRESS);
    checkbox(
        hwnd,
        s(Key::ChkIgnoreMods),
        rx + 170,
        120,
        210,
        ID_HK_IGNORE,
    );
    checkbox(hwnd, s(Key::ChkAdvanced), rx, 146, 320, ID_HK_ADVANCED);
    let extra_y = 172;
    for (i, key) in EXTRA_KEYS.iter().enumerate() {
        let y = extra_y + i as i32 * 27;
        label(hwnd, s(*key), rx, y + 3, rw, 0);
        let id = ID_HK_EXTRA_BASE + i as i32 * 2;
        push_button(hwnd, s(Key::HkNone), rcx, y, rbtn, 24, id);
        push_button(hwnd, "✕", rcx + rbtn + 6, y, 28, 24, id + 1);
    }

    // Output control group.
    group_box(hwnd, s(Key::GrpOutput), 512, 322, 500, 226);
    checkbox(hwnd, s(Key::ChkOutputEnable), rx, 348, 320, ID_OUT_ENABLE);
    label(hwnd, s(Key::LblOutputDevice), rx, 378, rw, 0);
    combo(hwnd, rcx, 374, rbtn, ID_OUT_DEVICE);
    let out_y = 404;
    for (i, key) in OUT_KEYS.iter().enumerate() {
        let y = out_y + i as i32 * 27;
        label(hwnd, s(*key), rx, y + 3, rw, 0);
        let id = ID_OUT_BASE + i as i32 * 2;
        push_button(hwnd, s(Key::HkNone), rcx, y, rbtn, 24, id);
        push_button(hwnd, "✕", rcx + rbtn + 6, y, 28, 24, id + 1);
    }

    // Bottom row.
    push_button(hwnd, s(Key::BtnClose), 648, 642, 140, 28, ID_BTN_CLOSE);
    push_button(hwnd, s(Key::BtnExit), 798, 642, 146, 28, ID_BTN_EXIT);
    label(hwnd, "", 16, 648, 660, ID_STATUS);

    // Native default Windows font for the window and every child control.
    apply_font(hwnd, state.font);

    // Tab order (z-order of tab-stop siblings) and group-box paint order.
    arrange_controls(state);

    // Tooltips for every setting (native tooltip control, localized).
    build_tooltips(state);

    // Values.
    init_values(state, &config);
}

/// Restores creation order as the Tab order: children are created top-most in
/// z-order, so they are re-stacked in reverse; group boxes go to the bottom
/// (painted first, never covering their children) and do not take tab stops.
fn arrange_controls(state: &mut SettingsState) {
    let controls = CREATED.with(|c| c.borrow().clone());
    let groups = GROUPS.with(|c| c.borrow().clone());
    unsafe {
        for h in controls.iter().rev() {
            let _ = SetWindowPos(
                *h,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        for g in &groups {
            let _ = SetWindowPos(
                *g,
                Some(HWND_BOTTOM),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    CREATED.with(|c| c.borrow_mut().clear());
    GROUPS.with(|c| c.borrow_mut().clear());
    state.first_tab = controls
        .iter()
        .copied()
        .find(|h| unsafe { GetWindowLongPtrW(*h, GWL_STYLE) as u32 & WS_TABSTOP.0 != 0 })
        .unwrap_or_default();
}

#[repr(C)]
#[allow(clippy::upper_case_acronyms)]
struct TTTOOLINFOW {
    cb_size: u32,
    u_flags: u32,
    hwnd: HWND,
    u_id: usize,
    rect: RECT,
    hinst: windows::Win32::Foundation::HINSTANCE,
    lpsz_text: *mut u16,
    l_param: isize,
    lp_reserved: *mut c_void,
}

fn add_tooltip(state: &mut SettingsState, id: i32, text: &str) {
    if state.tooltip.0.is_null() {
        return;
    }
    let Ok(ctrl) = (unsafe { GetDlgItem(Some(state.hwnd), id) }) else {
        return;
    };
    let w = wide(text);
    state.tip_texts.push(w);
    let ptr = state.tip_texts.last_mut().unwrap().as_mut_ptr();
    let info = TTTOOLINFOW {
        cb_size: size_of::<TTTOOLINFOW>() as u32,
        u_flags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd: state.hwnd,
        u_id: ctrl.0 as usize,
        rect: RECT::default(),
        hinst: Default::default(),
        lpsz_text: ptr,
        l_param: 0,
        lp_reserved: std::ptr::null_mut(),
    };
    unsafe {
        SendMessageW(
            state.tooltip,
            TTM_ADDTOOLW,
            Some(WPARAM(0)),
            Some(LPARAM(&info as *const TTTOOLINFOW as isize)),
        );
    }
}

/// Creates the tooltip control owned by the settings window and attaches a
/// localized tooltip to every setting control.
fn build_tooltips(state: &mut SettingsState) {
    let hwnd = state.hwnd;
    let tip = unsafe {
        let tip = CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST,
            w!("tooltips_class32"),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                windows::Win32::UI::WindowsAndMessaging::WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX,
            ),
            0,
            0,
            0,
            0,
            Some(hwnd),
            None,
            None,
            None,
        )
        .unwrap_or_default();
        if !tip.0.is_null() {
            SendMessageW(tip, TTM_SETMAXTIPWIDTH, Some(WPARAM(0)), Some(LPARAM(360)));
        }
        tip
    };
    state.tooltip = tip;
    let l = state.lang;
    let mut specs: Vec<(i32, Key)> = vec![
        (ID_MIC_COMBO, Key::TipMicrophone),
        (ID_MUTED_CHECK, Key::TipMuted),
        (ID_MIC_VOL_ENABLE, Key::TipMicVolume),
        (ID_MIC_VOL, Key::TipMicVolSlider),
        (ID_NOTIF_ENABLE, Key::TipNotifEnable),
        (ID_NOTIF_MUTE_EDIT, Key::TipSoundMuted),
        (ID_NOTIF_UNMUTE_EDIT, Key::TipSoundUnmuted),
        (ID_NOTIF_VOL, Key::TipNotifVolume),
        (ID_NOTIF_OUTPUT, Key::TipNotifOutput),
        (ID_OVERLAY_ENABLE, Key::TipOverlayShow),
        (ID_OVERLAY_VIS, Key::TipOverlayVis),
        (ID_OVERLAY_OPACITY, Key::TipOverlayOpacity),
        (ID_OVERLAY_SIZE, Key::TipOverlaySize),
        (ID_OVERLAY_LOCKED, Key::TipOverlayLock),
        (ID_STATE_TOAST, Key::TipStateToast),
        (ID_MIN_ON_CLOSE, Key::TipMinOnClose),
        (ID_HIDE_MIN_ON, Key::TipHideMinimized),
        (ID_START_MIN, Key::TipStartMin),
        (ID_RUN_AT_LOGIN, Key::TipRunAtLogin),
        (ID_LANG, Key::TipLanguage),
        (ID_MODE_TOGGLE, Key::TipModeToggle),
        (ID_MODE_PTT, Key::TipModePtt),
        (ID_MODE_PTM, Key::TipModePtm),
        (ID_HK_MAIN, Key::TipHotkey),
        (ID_HK_ALT, Key::TipAlternative),
        (ID_HK_SUPPRESS, Key::TipSuppress),
        (ID_HK_IGNORE, Key::TipIgnoreMods),
        (ID_HK_ADVANCED, Key::TipAdvanced),
        (ID_OUT_ENABLE, Key::TipOutputEnable),
        (ID_OUT_DEVICE, Key::TipOutputDevice),
        (ID_BTN_CLOSE, Key::TipClose),
        (ID_BTN_EXIT, Key::TipExit),
    ];
    for i in 0..5 {
        specs.push((ID_HK_EXTRA_BASE + i * 2, Key::TipHkSlot));
        specs.push((ID_HK_EXTRA_BASE + i * 2 + 1, Key::TipHkSlot));
        specs.push((ID_OUT_BASE + i * 2, Key::TipOutputSlot));
        specs.push((ID_OUT_BASE + i * 2 + 1, Key::TipOutputSlot));
    }
    for (id, key) in specs {
        add_tooltip(state, id, i18n::t(l, key));
    }
}

fn init_values(state: &SettingsState, config: &Config) {
    let hwnd = state.hwnd;
    let l = state.lang;
    let s = |k: Key| i18n::t(l, k);
    // Device combos.
    for (i, ep) in state.mic_specs.iter().enumerate() {
        let text = if ep.is_empty() {
            s(Key::OptDefaultMic).to_string()
        } else if ep == "all" {
            s(Key::OptAllMics).to_string()
        } else {
            state
                .ctx
                .devices_input
                .iter()
                .find(|d| &d.id == ep)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| fill(s(Key::OptUnavailable), ep))
        };
        combo_add(hwnd, ID_MIC_COMBO, &text);
        if ep == &config.microphone {
            combo_select(hwnd, ID_MIC_COMBO, i);
        }
    }
    for (i, ep) in state.out_specs.iter().enumerate() {
        let text = if ep.is_empty() {
            s(Key::OptDefaultOut).to_string()
        } else {
            state
                .ctx
                .devices_output
                .iter()
                .find(|d| &d.id == ep)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| fill(s(Key::OptUnavailable), ep))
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

    // Language selector: index 0 = system default, then all languages.
    combo_add(hwnd, ID_LANG, s(Key::LangSystem));
    for lang in i18n::ALL {
        combo_add(hwnd, ID_LANG, lang.native_name());
    }
    let lang_index =
        if config.language.trim().is_empty() || config.language.eq_ignore_ascii_case("auto") {
            0
        } else {
            i18n::Lang::from_code(&config.language)
                .and_then(|code| i18n::ALL.iter().position(|&x| x == code))
                .map(|i| i + 1)
                .unwrap_or(0)
        };
    combo_select(hwnd, ID_LANG, lang_index);

    // Checkboxes.
    set_check(hwnd, ID_MIC_VOL_ENABLE, config.mic_volume_enabled);
    set_mic_volume_control_enabled(hwnd, config.mic_volume_enabled);
    set_check(hwnd, ID_NOTIF_ENABLE, config.notifications.enabled);
    set_check(hwnd, ID_OVERLAY_ENABLE, config.overlay.enabled);
    set_check(hwnd, ID_OVERLAY_LOCKED, config.overlay.locked);
    set_check(hwnd, ID_HK_SUPPRESS, config.hotkey.suppress);
    set_check(hwnd, ID_HK_IGNORE, config.hotkey.ignore_modifiers);
    set_check(hwnd, ID_HK_ADVANCED, config.advanced_hotkeys_enabled);
    set_check(hwnd, ID_OUT_ENABLE, config.output_control.enabled);
    set_check(hwnd, ID_MIN_ON_CLOSE, config.minimize_on_close);
    set_check(hwnd, ID_HIDE_MIN_ON, config.hide_when_minimized);
    set_check(hwnd, ID_START_MIN, config.start_minimized);
    set_check(hwnd, ID_RUN_AT_LOGIN, crate::autostart::is_enabled());
    set_check(hwnd, ID_STATE_TOAST, config.state_toast.enabled);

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
            s(Key::HkNone).to_string()
        } else {
            cfg.key.clone()
        };
        push_button_set_text(hwnd, id, &text);
    }
    push_button_set_text(
        hwnd,
        ID_HK_ALT,
        if config.hotkey.alternative.trim().is_empty() {
            s(Key::HkNone)
        } else {
            &config.hotkey.alternative
        },
    );

    // Overlay visibility.
    for (i, value) in VIS_VALUES.iter().enumerate() {
        combo_add(hwnd, ID_OVERLAY_VIS, s(VIS_KEYS[i]));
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
        snap_size(config.overlay.size as i32),
    );
    slider_set_steps(hwnd, ID_OVERLAY_SIZE, SIZE_STEP, SIZE_STEP);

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
        &format!("{} px", snap_size(config.overlay.size as i32)),
    );
    set_text(hwnd, ID_STATUS, "");
}

/// Snaps a size value to the 10 px slider / drag step inside the valid range.
fn snap_size(v: i32) -> i32 {
    let snapped = ((v + SIZE_STEP / 2) / SIZE_STEP) * SIZE_STEP;
    snapped.clamp(
        crate::overlay::raster::MIN_SIZE as i32,
        crate::overlay::raster::MAX_SIZE as i32,
    )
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
    cfg.mic_volume_enabled = get_check(hwnd, ID_MIC_VOL_ENABLE);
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
    cfg.overlay.size = snap_size(slider_get(hwnd, ID_OVERLAY_SIZE)) as u32;
    cfg.overlay.locked = get_check(hwnd, ID_OVERLAY_LOCKED);

    cfg.output_control.enabled = get_check(hwnd, ID_OUT_ENABLE);
    if let Some(index) = combo_index(hwnd, ID_OUT_DEVICE) {
        if let Some(spec) = state.out_specs.get(index) {
            cfg.output_control.device = spec.clone();
        }
    }

    cfg.minimize_on_close = get_check(hwnd, ID_MIN_ON_CLOSE);
    cfg.hide_when_minimized = get_check(hwnd, ID_HIDE_MIN_ON);
    cfg.start_minimized = get_check(hwnd, ID_START_MIN);
    cfg.state_toast.enabled = get_check(hwnd, ID_STATE_TOAST);
    cfg.run_at_login = get_check(hwnd, ID_RUN_AT_LOGIN);
    cfg.language = match combo_index(hwnd, ID_LANG) {
        Some(0) | None => String::new(),
        Some(i) => i18n::ALL
            .get(i - 1)
            .map(|l| l.code().to_string())
            .unwrap_or_default(),
    };
    cfg
}

fn commit(state: &SettingsState) {
    let l = state.lang;
    let cfg = collect_config(state);
    if let Err(e) = cfg.validate() {
        set_text(
            state.hwnd,
            ID_STATUS,
            &fill(i18n::t(l, Key::StatusNotApplied), &e),
        );
        return;
    }
    {
        let mut current = state.ctx.config.lock().unwrap();
        *current = cfg.clone();
    }
    (state.ctx.on_apply)(&cfg);
    set_text(state.hwnd, ID_STATUS, i18n::t(l, Key::StatusApplied));
}

fn update_mic_ui(state: &SettingsState, muted: bool) {
    let hwnd = state.hwnd;
    let l = state.lang;
    set_check(hwnd, ID_MUTED_CHECK, muted);
    let device = state.ctx.config.lock().unwrap().microphone.clone();
    let status = format!(
        "{} — {}",
        i18n::t(
            l,
            if muted {
                Key::StateMuted
            } else {
                Key::StateLive
            }
        ),
        if device.is_empty() {
            i18n::t(l, Key::StateDefaultDevice).to_string()
        } else if device == "all" {
            i18n::t(l, Key::StateAllMics).to_string()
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
        i18n::t(state.lang, Key::StatusCaptureHint),
    );
    let capture_result = hotkey::capture::capture(Duration::from_secs(6));
    LAST_CAPTURE.with(|c| c.set(Some(std::time::Instant::now())));
    match capture_result {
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
                let key = if is_advanced {
                    Key::StatusHotkeySetAdv
                } else {
                    Key::StatusHotkeySet
                };
                set_text(state.hwnd, ID_STATUS, i18n::t(state.lang, key));
            }
        }
        Ok(None) => {
            set_text(
                state.hwnd,
                ID_STATUS,
                i18n::t(state.lang, Key::StatusCaptureCancelled),
            );
        }
        Err(e) => {
            set_text(
                state.hwnd,
                ID_STATUS,
                &fill(i18n::t(state.lang, Key::StatusCaptureFailed), &e),
            );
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
    set_text(state.hwnd, button_id, i18n::t(state.lang, Key::HkNone));
    set_text(
        state.hwnd,
        ID_STATUS,
        i18n::t(state.lang, Key::StatusHotkeyCleared),
    );
}

fn play_sound_preview(state: &SettingsState, edit_id: i32) {
    let Some(text) = Some(get_text(state.hwnd, edit_id).trim().to_string()) else {
        return;
    };
    if text.is_empty() {
        set_text(
            state.hwnd,
            ID_STATUS,
            i18n::t(state.lang, Key::StatusEmptySound),
        );
        return;
    }
    let cfg = state.ctx.config.lock().unwrap().clone();
    match SoundSpec::parse(&text).and_then(|spec| spec.load()) {
        Ok(clip) => {
            let volume = cfg.notifications.volume as f32 / 100.0;
            match crate::sound::play(Some(cfg.notifications.output.as_str()), &clip, volume) {
                Ok(()) => set_text(
                    state.hwnd,
                    ID_STATUS,
                    i18n::t(state.lang, Key::StatusPlayed),
                ),
                Err(e) => set_text(
                    state.hwnd,
                    ID_STATUS,
                    &fill(i18n::t(state.lang, Key::StatusPlayFailed), &e),
                ),
            }
        }
        Err(e) => set_text(
            state.hwnd,
            ID_STATUS,
            &fill(i18n::t(state.lang, Key::StatusBadSound), &e),
        ),
    }
}

/// Enables/disables the microphone volume slider along with the checkbox.
fn set_mic_volume_control_enabled(hwnd: HWND, enabled: bool) {
    unsafe {
        if let Ok(slider) = GetDlgItem(Some(hwnd), ID_MIC_VOL) {
            let _ = EnableWindow(slider, enabled);
        }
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
                Err(e) => set_text(
                    hwnd,
                    ID_STATUS,
                    &fill(i18n::t(state.lang, Key::StatusMuteFailed), &e),
                ),
            }
        }
        ID_MIC_VOL => {}
        ID_MIC_VOL_ENABLE if code == BN_CLICKED => {
            let enabled = get_check(hwnd, ID_MIC_VOL_ENABLE);
            set_mic_volume_control_enabled(hwnd, enabled);
            commit(state);
        }
        ID_NOTIF_MUTE_PLAY => play_sound_preview(state, ID_NOTIF_MUTE_EDIT),
        ID_NOTIF_UNMUTE_PLAY => play_sound_preview(state, ID_NOTIF_UNMUTE_EDIT),
        ID_RUN_AT_LOGIN if code == BN_CLICKED => {
            let want = get_check(hwnd, ID_RUN_AT_LOGIN);
            match (state.ctx.on_run_at_login)(want) {
                Ok(()) => commit(state),
                Err(e) => {
                    set_check(hwnd, ID_RUN_AT_LOGIN, !want);
                    set_text(
                        hwnd,
                        ID_STATUS,
                        &fill(i18n::t(state.lang, Key::StatusAutostartFailed), &e),
                    );
                }
            }
        }
        ID_HK_MAIN | ID_HK_ALT => {
            if code == BN_CLICKED {
                capture_hotkey(state, id);
            }
        }
        ID_LANG => {
            if code == CBN_SELCHANGE {
                let selected = match combo_index(hwnd, ID_LANG) {
                    Some(0) | None => String::new(),
                    Some(i) => i18n::ALL
                        .get(i - 1)
                        .map(|l| l.code().to_string())
                        .unwrap_or_default(),
                };
                let new_lang = i18n::resolve(&selected);
                commit(state);
                if new_lang != state.lang {
                    // Rebuild the window in the new language (also flips RTL).
                    (state.ctx.on_relayout)();
                }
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

/// Close button / Esc behavior: hide to tray when "minimize on close" is on,
/// otherwise destroy the window.
fn close_or_minimize(state: &SettingsState) {
    let minimize = state.ctx.config.lock().unwrap().minimize_on_close;
    unsafe {
        if minimize {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(state.hwnd, SW_HIDE);
        } else {
            let _ = DestroyWindow(state.hwnd);
        }
    }
}

/// Updates the window/taskbar icon to match the microphone state.
pub fn update_state_icon(hwnd: HWND, muted: bool, live: HICON, muted_icon: HICON) {
    let icon = if muted { muted_icon } else { live };
    if icon.0.is_null() {
        return;
    }
    unsafe {
        // ICON_BIG = 1, ICON_SMALL = 0, WM_SETICON = 0x0080.
        SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_SETICON,
            Some(WPARAM(1)),
            Some(LPARAM(icon.0 as isize)),
        );
        SendMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_SETICON,
            Some(WPARAM(0)),
            Some(LPARAM(icon.0 as isize)),
        );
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
                if !state.tooltip.0.is_null() {
                    let _ = DestroyWindow(state.tooltip);
                }
                if !state.font.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(state.font.0));
                }
                let _ = PostMessageW(
                    Some(state.owner),
                    MSG_SETTINGS_DESTROYED,
                    WPARAM(0),
                    LPARAM(hwnd.0 as isize),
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
            state.font = default_ui_font();
            let mut client = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut client);
            }
            MIRROR.with(|m| m.set((state.lang.is_rtl(), client.right)));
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
            if id == IDCANCEL {
                // Esc (via IsDialogMessage) behaves like Close; ignore the Esc
                // that belonged to a hotkey capture that just finished.
                let recent = LAST_CAPTURE.with(|c| {
                    let recent = c
                        .get()
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(350));
                    c.set(None);
                    recent
                });
                if !recent {
                    close_or_minimize(state);
                }
                return LRESULT(0);
            }
            if id == IDOK {
                return LRESULT(0);
            }
            handle_command(state, id, code);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) != 0 && !state.first_tab.0.is_null() {
                unsafe {
                    let _ = SetFocus(Some(state.first_tab));
                }
            }
            LRESULT(0)
        }
        WM_SIZE => {
            // "Hide when minimized": drop the taskbar button while minimized.
            let minimize = wparam.0 as u32 == 1; // SIZE_MINIMIZED
            if minimize && state.ctx.config.lock().unwrap().hide_when_minimized {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_HSCROLL => {
            let control = HWND(lparam.0 as *mut c_void);
            let control_id =
                unsafe { windows::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(control) };
            match control_id {
                ID_MIC_VOL => {
                    refresh_slider_labels(state, ID_MIC_VOL);
                    if get_check(hwnd, ID_MIC_VOL_ENABLE) {
                        let cfg = state.ctx.config.lock().unwrap().clone();
                        let scalar = slider_get(hwnd, ID_MIC_VOL) as f32 / 100.0;
                        let _ = audio::set_volume_any(Flow::Input, &cfg.microphone, scalar);
                    }
                }
                ID_OVERLAY_SIZE => {
                    let pos = slider_get(hwnd, ID_OVERLAY_SIZE);
                    let snapped = snap_size(pos);
                    if snapped != pos {
                        slider_set_pos(hwnd, ID_OVERLAY_SIZE, snapped);
                    }
                    refresh_slider_labels(state, ID_OVERLAY_SIZE);
                    commit(state);
                }
                ID_NOTIF_VOL | ID_OVERLAY_OPACITY => {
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
            close_or_minimize(state);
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

        let lang = i18n::resolve(&ctx.config.lock().unwrap().language);
        let state = Box::new(SettingsState {
            hwnd: HWND::default(),
            owner,
            ctx,
            mic_specs,
            out_specs,
            mic_muted: None,
            lang,
            font: HFONT::default(),
            first_tab: HWND::default(),
            tooltip: HWND::default(),
            tip_texts: Vec::new(),
        });
        let state_ptr = Box::into_raw(state);
        let style = windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;
        let style = windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
            style.0
                & !windows::Win32::UI::WindowsAndMessaging::WS_THICKFRAME.0
                & !windows::Win32::UI::WindowsAndMessaging::WS_MAXIMIZEBOX.0,
        );
        let portable_suffix = if crate::config::is_portable() {
            i18n::t(lang, Key::PortableSuffix)
        } else {
            ""
        };
        let title = format!(
            "MicSwitchLite {}{}",
            env!("CARGO_PKG_VERSION"),
            portable_suffix
        );
        let title_w = wide(&title);
        // RTL languages mirror child coordinates manually (see MIRROR), so
        // the frame keeps the normal LTR title bar.
        let created = CreateWindowExW(
            Default::default(),
            CLASS_NAME,
            PCWSTR(title_w.as_ptr()),
            style,
            120,
            80,
            1040,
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
        // SW_SHOWNORMAL: restores the window even if it was minimized and
        // hidden ("hide when minimized") or only hidden to the tray.
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::VisibilityMode;

    #[test]
    fn visibility_tables_align() {
        assert_eq!(VIS_KEYS.len(), 4);
        assert_eq!(VIS_VALUES.len(), 4);
        for value in VIS_VALUES {
            assert!(VisibilityMode::parse(value).is_some());
        }
        assert_eq!(EXTRA_KEYS.len() * 2, 10);
        assert_eq!(OUT_KEYS.len() * 2, 10);
    }

    #[test]
    fn size_snapping_uses_ten_pixel_steps() {
        assert_eq!(snap_size(120), 120);
        assert_eq!(snap_size(124), 120);
        assert_eq!(snap_size(126), 130);
        assert_eq!(snap_size(0), crate::overlay::raster::MIN_SIZE as i32);
        assert_eq!(snap_size(9999), crate::overlay::raster::MAX_SIZE as i32);
        for v in (25..300).step_by(7) {
            let s = snap_size(v);
            assert_eq!((s % 10), 0);
        }
    }
}
