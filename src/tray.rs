//! Notification-area (tray) icon: generated from the same rasterized glyph as
//! the overlay, plus the context menu.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HGDIOBJ, ReleaseDC,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFY_ICON_DATA_FLAGS, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    GetSystemMetrics, HICON, ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR, LR_LOADFROMFILE, LoadImageW,
    MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXICON, SM_CYICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::PCWSTR;

use crate::i18n::{self, Key, Lang};

use crate::overlay::raster;

pub const TRAY_ICON_ID: u32 = 1;

pub const CMD_SHOW: u32 = 1;
pub const CMD_TOGGLE_MUTE: u32 = 2;
pub const CMD_EXIT: u32 = 3;
pub const CMD_CHECK_UPDATE: u32 = 4;

/// Builds an HICON from the rasterized overlay glyph (32-bit color bitmap with
/// alpha + empty monochrome mask).
pub fn make_icon(size: u32, muted: bool) -> Result<HICON, String> {
    let size = size.clamp(16, 64);
    let pixels = raster::render(size, muted, false, false);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        bmiColors: Default::default(),
    };
    unsafe {
        let screen_dc = GetDC(None);
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(color.0));
            ReleaseDC(None, screen_dc);
            return Err("CreateDIBSection returned no memory".into());
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, None);
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info).map_err(|e| format!("CreateIconIndirect failed: {e}"));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        let _ = DeleteObject(HGDIOBJ(color.0));
        ReleaseDC(None, screen_dc);
        icon
    }
}

/// Loads the application icon embedded into the exe (resource id 1 from
/// build.rs) at the system large icon size. The same handle is used for both
/// the big and the small window class icon so the title bar and the taskbar
/// always show identical artwork (the title bar scales it down).
pub fn load_app_icon(instance: HINSTANCE) -> Option<HICON> {
    unsafe {
        let cx = GetSystemMetrics(SM_CXICON);
        let cy = GetSystemMetrics(SM_CYICON);
        // MAKEINTRESOURCEW(1): the resource id lives in the pointer slot
        // itself (id 1 is intentionally unaligned, so ptr::dangling is wrong).
        #[allow(clippy::manual_dangling_ptr)]
        let name = PCWSTR(1 as *const u16);
        LoadImageW(Some(instance), name, IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR)
            .ok()
            .map(|handle| HICON(handle.0))
    }
}

/// Loads an `.ico` file from disk at the given size (custom icon config).
pub fn load_icon_file(path: &str, size: u32) -> Option<HICON> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    let w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        LoadImageW(
            None,
            PCWSTR(w.as_ptr()),
            IMAGE_ICON,
            size as i32,
            size as i32,
            LR_LOADFROMFILE,
        )
        .ok()
        .map(|handle| HICON(handle.0))
    }
}

/// Frees an icon created by `make_icon`.
pub fn destroy_icon(icon: HICON) {
    unsafe {
        let _ = DestroyIcon(icon);
    }
}

fn make_nid(
    hwnd: HWND,
    flags: NOTIFY_ICON_DATA_FLAGS,
    callback_message: u32,
    icon: Option<HICON>,
    tip: Option<&str>,
) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = flags;
    nid.uCallbackMessage = callback_message;
    if let Some(icon) = icon {
        nid.hIcon = icon;
    }
    if let Some(tip) = tip {
        let wide: Vec<u16> = tip.encode_utf16().take(127).collect();
        nid.szTip[..wide.len()].copy_from_slice(&wide);
    }
    nid
}

/// Owned tray icon; `remove()` on drop.
pub struct TrayIcon {
    hwnd: HWND,
}

impl TrayIcon {
    pub fn add(hwnd: HWND, callback_message: u32, icon: HICON, tip: &str) -> Result<Self, String> {
        let nid = make_nid(
            hwnd,
            NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            callback_message,
            Some(icon),
            Some(tip),
        );
        if !unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
            return Err("Shell_NotifyIconW(NIM_ADD) failed".into());
        }
        Ok(Self { hwnd })
    }

    pub fn update(&self, icon: HICON, tip: &str) {
        let nid = make_nid(
            self.hwnd,
            NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            0,
            Some(icon),
            Some(tip),
        );
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn remove(&self) {
        let nid = make_nid(self.hwnd, NOTIFY_ICON_DATA_FLAGS(0), 0, None, None);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Shows the tray context menu at the cursor. Commands come back as
/// WM_COMMAND with wparam = CMD_* on `hwnd`.
pub fn show_tray_menu(hwnd: HWND, muted: bool, lang: Lang) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let show = wide(i18n::t(lang, Key::MenuShow));
        let toggle = wide(i18n::t(
            lang,
            if muted {
                Key::MenuUnmute
            } else {
                Key::MenuMute
            },
        ));
        let update = wide(i18n::t(lang, Key::MenuCheckUpdate));
        let exit = wide(i18n::t(lang, Key::MenuExit));
        let _ = AppendMenuW(menu, MF_STRING, CMD_SHOW as usize, PCWSTR(show.as_ptr()));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_TOGGLE_MUTE as usize,
            PCWSTR(toggle.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_CHECK_UPDATE as usize,
            PCWSTR(update.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, PCWSTR(exit.as_ptr()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}
