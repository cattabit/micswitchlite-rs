//! The overlay window: layered per-pixel-alpha topmost popup with a dedicated
//! thread and message loop. Commands are delivered via `PostMessageW`.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BeginPaint,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, GetDC,
    HDC, HGDIOBJ, MONITOR_DEFAULTTONULL, MonitorFromRect, PAINTSTRUCT, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWL_EXSTYLE, GWLP_USERDATA, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, HHOOK, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, KillTimer, LoadCursorW,
    MA_NOACTIVATE, MSG, MSLLHOOKSTRUCT, PostMessageW, PostQuitMessage, RegisterClassExW,
    SM_CXSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW, ShowWindow, TranslateMessage,
    ULW_ALPHA, UnhookWindowsHookEx, UpdateLayeredWindow, WH_MOUSE_LL, WM_CAPTURECHANGED,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::raster::{self, MAX_SIZE, MIN_SIZE};
use crate::audio::{self, Flow};

const CLASS_NAME: PCWSTR = w!("MicSwitchLiteOverlay");
const WINDOW_TITLE: PCWSTR = w!("MicSwitchLite Overlay");

const TIMER_BLINK: usize = 1;
const TIMER_PERIOD_MS: u32 = 500;
const TIMER_HUD: usize = 2;
/// How long the output-volume HUD stays on screen after a change.
pub const HUD_DURATION_MS: u32 = 2000;

const MSG_BASE: u32 = 0x8000;
const MSG_SET_MUTED: u32 = MSG_BASE + 1;
const MSG_SET_LOCKED: u32 = MSG_BASE + 2;
const MSG_SET_OPACITY: u32 = MSG_BASE + 3;
const MSG_SET_VISIBILITY: u32 = MSG_BASE + 4;
const MSG_SET_SIZE: u32 = MSG_BASE + 5;
const MSG_SET_POS: u32 = MSG_BASE + 6;
const MSG_SHUTDOWN: u32 = MSG_BASE + 7;
const MSG_RAISE: u32 = MSG_BASE + 8;
const MSG_SHOW_HUD: u32 = MSG_BASE + 9;
const MSG_WHEEL: u32 = MSG_BASE + 10;
/// Volume change per mouse-wheel notch (5 %).
const WHEEL_VOLUME_STEP: f32 = 0.05;
/// Overlay window used by the mouse-wheel hook (shared across the thread).
static OVERLAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// Whether the wheel halves are allowed to change volume (mirrors the
/// settings options "Control microphone volume" / "Enable output control").
static WHEEL_MIC_ENABLED: AtomicBool = AtomicBool::new(false);
static WHEEL_OUT_ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum VisibilityMode {
    Always = 0,
    Never = 1,
    WhenMuted = 2,
    WhenUnmuted = 3,
}

impl VisibilityMode {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text.to_lowercase().as_str() {
            "always" => VisibilityMode::Always,
            "never" => VisibilityMode::Never,
            "when-muted" | "whenmuted" => VisibilityMode::WhenMuted,
            "when-unmuted" | "whenunmuted" => VisibilityMode::WhenUnmuted,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            VisibilityMode::Always => "always",
            VisibilityMode::Never => "never",
            VisibilityMode::WhenMuted => "when-muted",
            VisibilityMode::WhenUnmuted => "when-unmuted",
        }
    }

    fn from_usize(value: usize) -> Self {
        match value {
            1 => VisibilityMode::Never,
            2 => VisibilityMode::WhenMuted,
            3 => VisibilityMode::WhenUnmuted,
            _ => VisibilityMode::Always,
        }
    }
}

/// Audio endpoints the overlay controls with the mouse wheel: left half =
/// microphone input volume, right half = system output volume (empty string =
/// default device, `all` = every active endpoint).
#[derive(Debug, Clone, Default)]
pub struct AudioTargets {
    pub mic: String,
    pub out: String,
    pub mic_enabled: bool,
    pub out_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayOptions {
    /// Top-left position in screen pixels; `None` = top-right corner.
    pub position: Option<(i32, i32)>,
    /// Square side in pixels (clamped to MIN_SIZE..=MAX_SIZE).
    pub size: u32,
    /// Constant alpha 0..=255 applied on top of per-pixel alpha.
    pub opacity: u8,
    pub locked: bool,
    pub muted: bool,
    pub visibility: VisibilityMode,
    pub mic_spec: String,
    pub out_spec: String,
    /// Left half of the icon adjusts microphone volume only when enabled.
    pub mic_volume_enabled: bool,
    /// Right half of the icon adjusts system output only when enabled.
    pub output_volume_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    Resize,
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    kind: DragKind,
    start_cursor: POINT,
    start_left: i32,
    start_top: i32,
    start_width: i32,
}

#[derive(Debug, Clone, Copy)]
struct HudState {
    percent: u8,
    muted: bool,
    kind: raster::HudKind,
}

struct OverlayState {
    hwnd: HWND,
    size: u32,
    opacity: u8,
    muted: bool,
    locked: bool,
    blink_on: bool,
    visibility: VisibilityMode,
    drag: Option<Drag>,
    locked_shared: Arc<AtomicBool>,
    targets: Arc<Mutex<AudioTargets>>,
    hook: Option<HHOOK>,
    /// Temporary volume HUD; while set it overrides the mic icon.
    hud: Option<HudState>,
}

/// Handle to the overlay thread.
pub struct OverlayHandle {
    hwnd: isize,
    thread: Option<JoinHandle<()>>,
    /// Lock state shared with the window thread (double-click toggles it).
    /// Some accessors below are used by the upcoming settings UI/tray stage.
    #[allow(dead_code)]
    locked: Arc<AtomicBool>,
    targets: Arc<Mutex<AudioTargets>>,
}

#[allow(dead_code)]
impl OverlayHandle {
    pub fn spawn(options: OverlayOptions) -> Result<Self, String> {
        let locked = Arc::new(AtomicBool::new(options.locked));
        let thread_locked = Arc::clone(&locked);
        WHEEL_MIC_ENABLED.store(options.mic_volume_enabled, Ordering::SeqCst);
        WHEEL_OUT_ENABLED.store(options.output_volume_enabled, Ordering::SeqCst);
        let targets = Arc::new(Mutex::new(AudioTargets {
            mic: options.mic_spec.clone(),
            out: options.out_spec.clone(),
            mic_enabled: options.mic_volume_enabled,
            out_enabled: options.output_volume_enabled,
        }));
        let thread_targets = Arc::clone(&targets);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
        let thread = thread::Builder::new()
            .name("overlay".to_string())
            .spawn(move || overlay_thread(options, thread_locked, thread_targets, ready_tx))
            .map_err(|e| format!("failed to spawn overlay thread: {e}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(hwnd)) => Ok(Self {
                hwnd,
                thread: Some(thread),
                locked,
                targets,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err("overlay thread did not become ready in time".into()),
        }
    }

    /// Raw window handle (HWND as isize).
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Lock state (also toggled by double-clicking the unlocked overlay).
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    fn post(&self, msg: u32, wparam: usize, lparam: isize) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                msg,
                WPARAM(wparam),
                LPARAM(lparam),
            );
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.post(MSG_SET_MUTED, muted as usize, 0);
    }

    pub fn set_locked(&self, locked: bool) {
        self.post(MSG_SET_LOCKED, locked as usize, 0);
    }

    pub fn set_opacity(&self, opacity: u8) {
        self.post(MSG_SET_OPACITY, opacity as usize, 0);
    }

    pub fn set_visibility(&self, mode: VisibilityMode) {
        self.post(MSG_SET_VISIBILITY, mode as usize, 0);
    }

    pub fn set_size(&self, size: u32) {
        self.post(MSG_SET_SIZE, size as usize, 0);
    }

    pub fn set_position(&self, x: i32, y: i32) {
        let packed = ((y as u16 as usize) << 16) | (x as u16 as usize);
        self.post(MSG_SET_POS, 0, packed as isize);
    }

    /// Re-asserts topmost z-order (e.g. after sleep/resume or a fullscreen app).
    pub fn raise(&self) {
        self.post(MSG_RAISE, 0, 0);
    }

    /// Updates the audio endpoints and enable flags used by the mouse-wheel
    /// volume control.
    pub fn set_audio_targets(
        &self,
        mic: String,
        out: String,
        mic_enabled: bool,
        out_enabled: bool,
    ) {
        WHEEL_MIC_ENABLED.store(mic_enabled, Ordering::SeqCst);
        WHEEL_OUT_ENABLED.store(out_enabled, Ordering::SeqCst);
        if let Ok(mut targets) = self.targets.lock() {
            targets.mic = mic;
            targets.out = out;
            targets.mic_enabled = mic_enabled;
            targets.out_enabled = out_enabled;
        }
    }

    /// Shows the volume HUD for `HUD_DURATION_MS` (overrides the mic icon
    /// temporarily and is shown even when the overlay visibility is hidden).
    pub fn show_hud(&self, percent: u8, muted: bool, kind: raster::HudKind) {
        let wparam = (percent.min(100) as usize)
            | ((muted as usize) << 8)
            | ((kind == raster::HudKind::Mic) as usize) << 9;
        self.post(MSG_SHOW_HUD, wparam, 0);
    }

    pub fn stop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.post(MSG_SHUTDOWN, 0, 0);
            let _ = thread.join();
        }
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// True when the square `(x, y, size)` overlaps at least one connected
/// monitor (used to ignore a saved position on a monitor that was unplugged).
pub fn position_on_screen(x: i32, y: i32, size: u32) -> bool {
    let rect = RECT {
        left: x,
        top: y,
        right: x.saturating_add(size as i32),
        bottom: y.saturating_add(size as i32),
    };
    unsafe {
        // MONITOR_DEFAULTTONULL (0) returns null when nothing intersects.
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
        !monitor.0.is_null()
    }
}

fn overlay_thread(
    options: OverlayOptions,
    locked: Arc<AtomicBool>,
    targets: Arc<Mutex<AudioTargets>>,
    ready_tx: mpsc::Sender<Result<isize, String>>,
) {
    if let Err(e) = create_and_run(options, locked, targets, &ready_tx) {
        let _ = ready_tx.send(Err(e));
    }
}

fn create_and_run(
    options: OverlayOptions,
    locked: Arc<AtomicBool>,
    targets: Arc<Mutex<AudioTargets>>,
    ready_tx: &mpsc::Sender<Result<isize, String>>,
) -> Result<(), String> {
    let hwnd = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let hinstance = HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // Re-registering the class fails with ERROR_CLASS_ALREADY_EXISTS (harmless).
        RegisterClassExW(&class);

        let size = options.size.clamp(MIN_SIZE, MAX_SIZE);
        let (x, y) = options.position.unwrap_or_else(|| {
            let screen_width = GetSystemMetrics(SM_CXSCREEN);
            (screen_width - size as i32 - 24, 24)
        });
        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex_style,
            CLASS_NAME,
            WINDOW_TITLE,
            WS_POPUP,
            x,
            y,
            size as i32,
            size as i32,
            None,
            None,
            Some(hinstance),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        let state = Box::new(OverlayState {
            hwnd,
            size,
            opacity: options.opacity,
            muted: options.muted,
            locked: false,
            blink_on: true,
            visibility: options.visibility,
            drag: None,
            locked_shared: locked,
            targets,
            hook: None,
            hud: None,
        });
        let state_ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        let state = &mut *state_ptr;

        if options.locked {
            set_locked(state, true);
        }
        // The wheel must work even when the overlay is click-through, so a
        // low-level mouse hook watches for wheel events over the icon.
        OVERLAY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        state.hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0).ok();
        let _ = SetTimer(Some(hwnd), TIMER_BLINK, TIMER_PERIOD_MS, None);
        let _ = paint(state);
        apply_visibility(state);
        let _ = ready_tx.send(Ok(hwnd.0 as isize));
        hwnd
    };

    let _ = hwnd;

    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn effective_visible(state: &OverlayState) -> bool {
    if state.hud.is_some() {
        return true;
    }
    match state.visibility {
        VisibilityMode::Always => true,
        VisibilityMode::Never => false,
        VisibilityMode::WhenMuted => state.muted,
        VisibilityMode::WhenUnmuted => !state.muted,
    }
}

fn apply_visibility(state: &OverlayState) {
    unsafe {
        if effective_visible(state) {
            let _ = ShowWindow(state.hwnd, SW_SHOWNOACTIVATE);
        } else {
            let _ = ShowWindow(state.hwnd, SW_HIDE);
        }
    }
}

fn is_visible(state: &OverlayState) -> bool {
    unsafe { IsWindowVisible(state.hwnd).as_bool() }
}

fn set_locked(state: &mut OverlayState, locked: bool) {
    state.locked = locked;
    state.locked_shared.store(locked, Ordering::SeqCst);
    unsafe {
        let ex = GetWindowLongPtrW(state.hwnd, GWL_EXSTYLE) as u32;
        let new_ex = if locked {
            ex | WS_EX_TRANSPARENT.0
        } else {
            ex & !WS_EX_TRANSPARENT.0
        };
        SetWindowLongPtrW(state.hwnd, GWL_EXSTYLE, new_ex as isize);
    }
    if locked {
        end_drag(state);
    }
    let _ = paint(state);
}

fn begin_drag(state: &mut OverlayState, x: i32, y: i32) {
    if state.locked {
        return;
    }
    let mut rect = RECT::default();
    unsafe {
        if GetWindowRect(state.hwnd, &mut rect).is_err() {
            return;
        }
    }
    let width = rect.right - rect.left;
    let grip = (width / 3).max(10);
    let kind = if x >= width - grip && y >= width - grip {
        DragKind::Resize
    } else {
        DragKind::Move
    };
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return;
    }
    state.drag = Some(Drag {
        kind,
        start_cursor: cursor,
        start_left: rect.left,
        start_top: rect.top,
        start_width: width,
    });
    unsafe {
        let _ = SetCapture(state.hwnd);
    }
}

fn update_drag(state: &mut OverlayState) {
    let Some(drag) = state.drag else {
        return;
    };
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return;
    }
    let dx = cursor.x - drag.start_cursor.x;
    let dy = cursor.y - drag.start_cursor.y;
    match drag.kind {
        DragKind::Move => unsafe {
            let _ = SetWindowPos(
                state.hwnd,
                None,
                drag.start_left + dx,
                drag.start_top + dy,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
        },
        DragKind::Resize => {
            let candidate = drag.start_width as i64 + dx.max(dy) as i64;
            // Resize in 10 px steps (same step as the settings slider).
            let snapped = ((candidate + 5) / 10) * 10;
            let new_size = snapped.clamp(MIN_SIZE as i64, MAX_SIZE as i64) as u32;
            if new_size != state.size {
                state.size = new_size;
                let _ = paint(state);
            }
        }
    }
}

fn end_drag(state: &mut OverlayState) {
    if state.drag.take().is_some() {
        let _ = unsafe { ReleaseCapture() };
    }
}

fn paint(state: &OverlayState) -> Result<(), String> {
    let size = state.size;
    let pixels = match state.hud {
        Some(hud) => raster::render_hud(size, hud.percent, hud.muted, hud.kind),
        None => raster::render(size, state.muted, state.blink_on, !state.locked),
    };
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32), // top-down DIB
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
                return Err("CreateDIBSection returned no pixel memory".into());
            }
            let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
            let mut faded = Vec::new();
            let src_pixels: &[u8] = if state.opacity == 255 {
                &pixels
            } else {
                faded.resize(pixels.len(), 0);
                raster::scale_premultiplied(&pixels, state.opacity, &mut faded);
                &faded
            };
            std::ptr::copy_nonoverlapping(src_pixels.as_ptr(), bits as *mut u8, src_pixels.len());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let mut rect = RECT::default();
            let _ = GetWindowRect(state.hwnd, &mut rect);
            let dst = POINT {
                x: rect.left,
                y: rect.top,
            };
            let sz = SIZE {
                cx: size as i32,
                cy: size as i32,
            };
            let src = POINT { x: 0, y: 0 };
            let res = UpdateLayeredWindow(
                state.hwnd,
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

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_NCDESTROY {
        unsafe {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState;
            if !ptr.is_null() {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut OverlayState;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *ptr };
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER => {
            if wparam.0 == TIMER_BLINK {
                state.blink_on = !state.blink_on;
                if !state.muted && is_visible(state) && state.hud.is_none() {
                    let _ = paint(state);
                }
            } else if wparam.0 == TIMER_HUD {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_HUD);
                }
                state.hud = None;
                apply_visibility(state);
                let _ = paint(state);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            begin_drag(state, x, y);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            update_drag(state);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            end_drag(state);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            set_locked(state, !state.locked);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            state.drag = None;
            LRESULT(0)
        }
        MSG_SET_MUTED => {
            state.muted = wparam.0 != 0;
            apply_visibility(state);
            let _ = paint(state);
            LRESULT(0)
        }
        MSG_SET_LOCKED => {
            set_locked(state, wparam.0 != 0);
            LRESULT(0)
        }
        MSG_SET_OPACITY => {
            state.opacity = wparam.0 as u8;
            let _ = paint(state);
            LRESULT(0)
        }
        MSG_SET_VISIBILITY => {
            state.visibility = VisibilityMode::from_usize(wparam.0);
            apply_visibility(state);
            LRESULT(0)
        }
        MSG_SET_SIZE => {
            state.size = (wparam.0 as u32).clamp(MIN_SIZE, MAX_SIZE);
            let _ = paint(state);
            LRESULT(0)
        }
        MSG_SET_POS => {
            let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let _ = unsafe {
                SetWindowPos(
                    state.hwnd,
                    None,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                )
            };
            LRESULT(0)
        }
        MSG_RAISE => {
            let _ = unsafe {
                SetWindowPos(
                    state.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
            LRESULT(0)
        }
        MSG_WHEEL => {
            let delta = (wparam.0 as u16) as i16;
            let steps = wheel_steps(delta);
            let kind = if lparam.0 == 0 {
                raster::HudKind::Mic
            } else {
                raster::HudKind::Output
            };
            let (flow, spec, enabled) = {
                let (mic, out, mic_en, out_en) = state
                    .targets
                    .lock()
                    .map(|t| (t.mic.clone(), t.out.clone(), t.mic_enabled, t.out_enabled))
                    .unwrap_or_default();
                if kind == raster::HudKind::Mic {
                    (Flow::Input, mic, mic_en)
                } else {
                    (Flow::Output, out, out_en)
                }
            };
            if !enabled {
                return LRESULT(0);
            }
            if let Some((percent, muted)) = adjust_volume(flow, &spec, steps) {
                let muted = if kind == raster::HudKind::Mic {
                    state.muted
                } else {
                    muted
                };
                state.hud = Some(HudState {
                    percent,
                    muted,
                    kind,
                });
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_HUD, HUD_DURATION_MS, None);
                }
                apply_visibility(state);
                let _ = paint(state);
            }
            LRESULT(0)
        }
        MSG_SHOW_HUD => {
            let percent = ((wparam.0 & 0xFF) as u8).min(100);
            let muted = (wparam.0 >> 8) & 1 != 0;
            let kind = if (wparam.0 >> 9) & 1 != 0 {
                raster::HudKind::Mic
            } else {
                raster::HudKind::Output
            };
            state.hud = Some(HudState {
                percent,
                muted,
                kind,
            });
            unsafe {
                // SetTimer with an existing id restarts the countdown.
                let _ = SetTimer(Some(hwnd), TIMER_HUD, HUD_DURATION_MS, None);
            }
            apply_visibility(state);
            let _ = paint(state);
            LRESULT(0)
        }
        MSG_SHUTDOWN => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_BLINK);
                let _ = KillTimer(Some(hwnd), TIMER_HUD);
                if let Some(hook) = state.hook.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
                let _ = OVERLAY_HWND.compare_exchange(
                    hwnd.0 as isize,
                    0,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
                WHEEL_MIC_ENABLED.store(false, Ordering::SeqCst);
                WHEEL_OUT_ENABLED.store(false, Ordering::SeqCst);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Number of 5 % volume steps for a wheel delta (WHEEL_DELTA = 120).
fn wheel_steps(delta: i16) -> i32 {
    if delta == 0 {
        return 0;
    }
    let steps = (delta.unsigned_abs() / 120).max(1) as i32;
    if delta > 0 { steps } else { -steps }
}

/// Whether a wheel half is enabled by the two settings options.
fn wheel_half_enabled(half: u8, mic_enabled: bool, out_enabled: bool) -> bool {
    if half == 0 { mic_enabled } else { out_enabled }
}

/// Half of the overlay under a screen point: `Some(0)` = left (microphone),
/// `Some(1)` = right (output), `None` = outside the circular badge.
fn wheel_half_at_rect(rect: RECT, pt: POINT) -> Option<u8> {
    let cx = (rect.left as f32 + rect.right as f32) / 2.0;
    let cy = (rect.top as f32 + rect.bottom as f32) / 2.0;
    let radius = (rect.right - rect.left) as f32 / 2.0 + 2.0;
    let dx = pt.x as f32 - cx;
    let dy = pt.y as f32 - cy;
    if dx * dx + dy * dy > radius * radius {
        return None;
    }
    Some(if pt.x < cx as i32 { 0 } else { 1 })
}

fn wheel_half_at(hwnd: HWND, pt: POINT) -> Option<u8> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    wheel_half_at_rect(rect, pt)
}

fn adjust_volume(flow: Flow, spec: &str, steps: i32) -> Option<(u8, bool)> {
    if steps == 0 {
        return None;
    }
    let current = audio::state_any(flow, spec).ok()?;
    let base = current.volume.unwrap_or(0.5);
    let next = (base + steps as f32 * WHEEL_VOLUME_STEP).clamp(0.0, 1.0);
    let result = audio::set_volume_any(flow, spec, next).ok()?;
    let percent = (next * 100.0).round().clamp(0.0, 100.0) as u8;
    Some((percent, result.muted.unwrap_or(false)))
}

/// Low-level mouse hook: swallows wheel events over the visible overlay and
/// forwards them to the window thread (the hook itself does no audio work).
unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_MOUSEWHEEL {
        let raw = OVERLAY_HWND.load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            if unsafe { IsWindowVisible(hwnd).as_bool() } {
                let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                if let Some(half) = wheel_half_at(hwnd, info.pt) {
                    let enabled = wheel_half_enabled(
                        half,
                        WHEEL_MIC_ENABLED.load(Ordering::SeqCst),
                        WHEEL_OUT_ENABLED.load(Ordering::SeqCst),
                    );
                    // In a WH_MOUSE_LL hook the wheel delta is in the high word
                    // of MSLLHOOKSTRUCT::mouseData (wParam is just the message id).
                    let delta = ((info.mouseData >> 16) & 0xFFFF) as u16 as i16;
                    if enabled && delta != 0 {
                        let _ = unsafe {
                            PostMessageW(
                                Some(hwnd),
                                MSG_WHEEL,
                                WPARAM(delta as u16 as usize),
                                LPARAM(half as isize),
                            )
                        };
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_steps_sign_and_magnitude() {
        assert_eq!(wheel_steps(0), 0);
        assert_eq!(wheel_steps(120), 1);
        assert_eq!(wheel_steps(-120), -1);
        assert_eq!(wheel_steps(240), 2);
        assert_eq!(wheel_steps(-240), -2);
        assert_eq!(wheel_steps(30), 1, "high-resolution wheels move one step");
        assert_eq!(wheel_steps(-30), -1);
    }

    #[test]
    fn wheel_halves_follow_enable_options() {
        assert!(!wheel_half_enabled(0, false, true));
        assert!(wheel_half_enabled(0, true, false));
        assert!(!wheel_half_enabled(1, true, false));
        assert!(wheel_half_enabled(1, false, true));
        assert!(!wheel_half_enabled(0, false, false));
        assert!(!wheel_half_enabled(1, false, false));
    }

    #[test]
    fn wheel_halves_and_disc_hit_test() {
        let rect = RECT {
            left: 100,
            top: 200,
            right: 180,
            bottom: 280,
        };
        let p = |x, y| POINT { x, y };
        assert_eq!(wheel_half_at_rect(rect, p(110, 240)), Some(0), "left = mic");
        assert_eq!(
            wheel_half_at_rect(rect, p(170, 240)),
            Some(1),
            "right = output"
        );
        assert_eq!(
            wheel_half_at_rect(rect, p(140, 240)),
            Some(1),
            "exact centre counts as right"
        );
        assert_eq!(
            wheel_half_at_rect(rect, p(101, 201)),
            None,
            "corner outside the disc"
        );
        assert_eq!(wheel_half_at_rect(rect, p(139, 239)), Some(0));
        assert_eq!(wheel_half_at_rect(rect, p(141, 239)), Some(1));
    }
}
