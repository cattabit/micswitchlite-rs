//! Transient on-screen microphone state indicator (Lenovo-style OSD).
//!
//! Opt-in via `state_toast.enabled`: whenever the microphone state changes,
//! a large microphone badge (live or crossed-out) fades in at the centre of
//! the lower quarter of the screen and dissolves again. Drawn by the existing
//! SDF rasterizer (no image files), shown as a click-through layered window
//! on its own worker thread.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HDC,
    HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, IDC_ARROW, LoadCursorW,
    RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WM_NCCREATE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::overlay::raster;

pub const TOAST_CLASS: PCWSTR = w!("MicSwitchLiteToast");
/// Badge edge length in pixels.
pub const TOAST_SIZE: u32 = 80;
/// Fade-in, hold and fade-out durations (ms).
pub const FADE_IN_MS: u32 = 180;
pub const HOLD_MS: u32 = 850;
pub const FADE_OUT_MS: u32 = 380;
/// Total visible time (ms).
pub const TOTAL_MS: u32 = FADE_IN_MS + HOLD_MS + FADE_OUT_MS;

/// Alpha (0..=255) for an elapsed time inside the animation.
pub fn alpha_at(elapsed_ms: u32) -> Option<u8> {
    if elapsed_ms >= TOTAL_MS {
        return None;
    }
    let a = if elapsed_ms < FADE_IN_MS {
        elapsed_ms as f32 / FADE_IN_MS as f32
    } else if elapsed_ms < FADE_IN_MS + HOLD_MS {
        1.0
    } else {
        1.0 - (elapsed_ms - FADE_IN_MS - HOLD_MS) as f32 / FADE_OUT_MS as f32
    };
    Some((a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Position of the badge: horizontally centred in the lower quarter.
pub fn toast_position(screen_w: i32, screen_h: i32, size: i32) -> (i32, i32) {
    let x = (screen_w - size) / 2;
    let quarter_top = screen_h * 3 / 4;
    let y = quarter_top + (screen_h / 4 - size) / 2;
    (x.max(0), y.max(0))
}

pub struct StateToast {
    tx: Sender<bool>,
    join: Option<JoinHandle<()>>,
}

impl StateToast {
    /// Starts the toast worker thread (creates its layered window once).
    pub fn start() -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<bool>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let join = thread::Builder::new()
            .name("state-toast".to_string())
            .spawn(move || worker(rx, ready_tx))
            .map_err(|e| format!("toast thread: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err("toast worker exited".into())
            }
        }
    }

    /// Shows the badge for the given microphone state (muted = crossed out).
    pub fn show(&self, muted: bool) {
        let _ = self.tx.send(muted);
    }
}

impl Drop for StateToast {
    fn drop(&mut self) {
        // Dropping `tx` closes the channel; the worker exits its loop, destroys
        // the window and returns.
        let (empty_tx, _) = mpsc::channel::<bool>();
        let tx = std::mem::replace(&mut self.tx, empty_tx);
        drop(tx);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn worker(rx: Receiver<bool>, ready: Sender<Result<(), String>>) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            let _ = ready.send(Err("GetModuleHandleW failed".into()));
            return;
        };
        let instance = windows::Win32::Foundation::HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(toast_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: TOAST_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = match CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            TOAST_CLASS,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            TOAST_SIZE as i32,
            TOAST_SIZE as i32,
            None,
            None,
            Some(instance),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready.send(Err(format!("CreateWindowExW (toast) failed: {e}")));
                return;
            }
        };
        // Pre-render both badge states once.
        let live = raster::render(TOAST_SIZE, false, false, false);
        let muted = raster::render(TOAST_SIZE, true, false, false);
        let _ = ready.send(Ok(()));

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let (px, py) = toast_position(screen_w, screen_h, TOAST_SIZE as i32);

        let mut active: Option<(bool, Instant)> = None;
        let mut pending: Option<bool> = None;
        let mut visible = false;
        let mut frame = vec![0u8; (TOAST_SIZE * TOAST_SIZE * 4) as usize];

        loop {
            // Drain requests (newest wins).
            loop {
                match rx.try_recv() {
                    Ok(m) => pending = Some(m),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        if visible {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                        let _ = DestroyWindow(hwnd);
                        return;
                    }
                }
            }
            if let Some(m) = pending.take() {
                if !visible {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    visible = true;
                }
                active = Some((m, Instant::now()));
            }
            if let Some((m, t0)) = active {
                let elapsed = t0.elapsed().as_millis() as u32;
                match alpha_at(elapsed) {
                    Some(alpha) => {
                        let pixels: &[u8] = if m { &muted } else { &live };
                        raster::scale_premultiplied(pixels, alpha, &mut frame);
                        let _ = present(hwnd, &frame, px, py);
                    }
                    None => {
                        active = None;
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        visible = false;
                    }
                }
                thread::sleep(Duration::from_millis(16));
            } else {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(m) => pending = Some(m),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        if visible {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                        let _ = DestroyWindow(hwnd);
                        return;
                    }
                }
            }
        }
    }
}

unsafe extern "system" fn toast_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        return LRESULT(1);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Pushes one already-faded premultiplied BGRA frame to the layered window.
///
/// The fade is baked into the pixels (`raster::scale_premultiplied`) and
/// `SourceConstantAlpha` stays 255: combining `SourceConstantAlpha` with
/// `AC_SRC_ALPHA` can drop the per-pixel alpha during the fade and turn the
/// transparent corners of the badge into a black square.
fn present(hwnd: HWND, pixels: &[u8], x: i32, y: i32) -> Result<(), String> {
    let size = TOAST_SIZE;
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
        if screen_dc.0.is_null() {
            return Err("GetDC failed".into());
        }
        let mem_dc: HDC = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.0.is_null() {
            ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let result = (|| -> Result<(), String> {
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
            if bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                return Err("CreateDIBSection returned no memory".into());
            }
            let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let dst = POINT { x, y };
            let sz = SIZE {
                cx: size as i32,
                cy: size as i32,
            };
            let src = POINT { x: 0, y: 0 };
            let res = UpdateLayeredWindow(
                hwnd,
                Some(screen_dc),
                Some(&dst),
                Some(&sz),
                Some(mem_dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow failed: {e}"));
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            res
        })();
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_ramps_up_holds_and_fades_out() {
        assert_eq!(alpha_at(0), Some(0));
        assert_eq!(alpha_at(FADE_IN_MS), Some(255));
        assert_eq!(alpha_at(FADE_IN_MS + HOLD_MS / 2), Some(255));
        let end = alpha_at(TOTAL_MS - 1).unwrap();
        assert!(end < 30, "should be nearly transparent at the end: {end}");
        assert_eq!(alpha_at(TOTAL_MS), None);
        assert_eq!(alpha_at(TOTAL_MS + 100), None);
    }

    #[test]
    fn position_is_centred_in_lower_quarter() {
        assert_eq!(
            toast_position(1920, 1080, TOAST_SIZE as i32),
            ((1920 - 80) / 2, 810 + (270 - 80) / 2)
        );
        assert_eq!(
            toast_position(2560, 1440, TOAST_SIZE as i32),
            (1240, 1080 + (360 - 80) / 2)
        );
        let (x, y) = toast_position(800, 600, 100);
        assert_eq!(x, 350);
        assert!(y >= 450 && y + 100 <= 600);
    }
}
