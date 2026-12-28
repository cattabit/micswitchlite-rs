//! One-shot global hotkey capture for the settings UI: installs low-level
//! hooks temporarily and returns the first key/mouse-button gesture pressed
//! (modifiers currently held are included). Esc cancels.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_XBUTTONDOWN, XBUTTON1, XBUTTON2,
};

use super::gesture::{HotkeyGesture, Key, Modifiers};

static CAPTURE_TX: Mutex<Option<Sender<Option<HotkeyGesture>>>> = Mutex::new(None);
/// Modifier state tracked from the hook stream itself: suppressed modifier
/// key-ups do not reach the async key state, so `GetAsyncKeyState` is only
/// used to seed the initial value.
static CAPTURE_MODS: AtomicU8 = AtomicU8::new(0);

fn tracked_modifiers() -> Modifiers {
    Modifiers::from_bits(CAPTURE_MODS.load(Ordering::SeqCst))
}

/// Bit for a modifier virtual-key code, if it is one.
fn modifier_bit(vk: u16) -> Option<u8> {
    match vk {
        0x11 | 0xA2 | 0xA3 => Some(1), // Ctrl
        0x12 | 0xA4 | 0xA5 => Some(2), // Alt
        0x10 | 0xA0 | 0xA1 => Some(4), // Shift
        0x5B | 0x5C => Some(8),        // Win
        _ => None,
    }
}

fn is_down(vk: i32) -> bool {
    let state = unsafe { GetAsyncKeyState(vk) };
    (state as u16) & 0x8000 != 0
}

fn read_modifiers() -> Modifiers {
    let mut modifiers = Modifiers::NONE;
    if is_down(VK_CONTROL.0 as i32) {
        modifiers = modifiers.union(Modifiers::CTRL);
    }
    if is_down(VK_MENU.0 as i32) {
        modifiers = modifiers.union(Modifiers::ALT);
    }
    if is_down(VK_SHIFT.0 as i32) {
        modifiers = modifiers.union(Modifiers::SHIFT);
    }
    if is_down(VK_LWIN.0 as i32) || is_down(VK_RWIN.0 as i32) {
        modifiers = modifiers.union(Modifiers::WIN);
    }
    modifiers
}

fn deliver(gesture: Option<HotkeyGesture>) {
    let tx = CAPTURE_TX.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(tx) = tx {
        let _ = tx.send(gesture);
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(
            msg,
            windows::Win32::UI::WindowsAndMessaging::WM_KEYUP
                | windows::Win32::UI::WindowsAndMessaging::WM_SYSKEYUP
        );
        if down || up {
            let keyboard = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let vk = keyboard.vkCode as u16;
            if let Some(bit) = modifier_bit(vk) {
                let mut mods = CAPTURE_MODS.load(Ordering::SeqCst);
                if down {
                    mods |= bit;
                } else {
                    mods &= !bit;
                }
                CAPTURE_MODS.store(mods, Ordering::SeqCst);
                return LRESULT(1);
            }
            if down {
                let gesture = if vk == 0x1B {
                    None // Esc cancels
                } else {
                    Some(HotkeyGesture {
                        modifiers: tracked_modifiers(),
                        key: Key::Vk(vk),
                    })
                };
                deliver(gesture);
                let tid = unsafe { GetCurrentThreadId() };
                let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
            return LRESULT(1); // swallow everything while capturing
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let key = match msg {
            WM_LBUTTONDOWN => Some(Key::MouseLeft),
            WM_RBUTTONDOWN => Some(Key::MouseRight),
            WM_MBUTTONDOWN => Some(Key::MouseMiddle),
            WM_XBUTTONDOWN => {
                let mouse = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                let button = (mouse.mouseData >> 16) as u16;
                match button {
                    XBUTTON1 => Some(Key::MouseX1),
                    XBUTTON2 => Some(Key::MouseX2),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(key) = key {
            deliver(Some(HotkeyGesture {
                modifiers: tracked_modifiers(),
                key,
            }));
            let tid = unsafe { GetCurrentThreadId() };
            let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            return LRESULT(1);
        }
        if matches!(
            msg,
            windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP
                | windows::Win32::UI::WindowsAndMessaging::WM_RBUTTONUP
                | windows::Win32::UI::WindowsAndMessaging::WM_MBUTTONUP
                | windows::Win32::UI::WindowsAndMessaging::WM_XBUTTONUP
        ) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Waits for the next key/mouse gesture for up to `timeout`.
/// Returns `Ok(Some(g))` on capture, `Ok(None)` on Esc or timeout.
pub fn capture(timeout: Duration) -> Result<Option<HotkeyGesture>, String> {
    let (tx, rx) = channel::<Option<HotkeyGesture>>();
    {
        let mut slot = CAPTURE_TX.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return Err("hotkey capture is already in progress".into());
        }
        *slot = Some(tx);
    }
    let (ready_tx, ready_rx) = channel::<Result<u32, String>>();
    let thread = thread::Builder::new()
        .name("hotkey-capture".to_string())
        .spawn(move || {
            let tid = unsafe { GetCurrentThreadId() };
            let keyboard_hook =
                match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0) } {
                    Ok(hook) => hook,
                    Err(e) => {
                        *CAPTURE_TX.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        let _ = ready_tx.send(Err(format!("keyboard hook failed: {e}")));
                        return;
                    }
                };
            let mouse_hook =
                match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) } {
                    Ok(hook) => hook,
                    Err(e) => {
                        unsafe {
                            let _ = UnhookWindowsHookEx(keyboard_hook);
                        }
                        *CAPTURE_TX.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        let _ = ready_tx.send(Err(format!("mouse hook failed: {e}")));
                        return;
                    }
                };
            // Seed the modifier state with whatever is already held down.
            CAPTURE_MODS.store(read_modifiers().bits(), Ordering::SeqCst);
            let mut msg = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            }
            let _ = ready_tx.send(Ok(tid));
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
            unsafe {
                let _ = UnhookWindowsHookEx(keyboard_hook);
                let _ = UnhookWindowsHookEx(mouse_hook);
            }
        })
        .map_err(|e| format!("failed to spawn capture thread: {e}"))?;

    let thread_id = match ready_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(tid)) => tid,
        Ok(Err(e)) => {
            let _ = thread.join();
            return Err(e);
        }
        Err(_) => {
            let _ = thread.join();
            return Err("capture thread did not start".into());
        }
    };

    let result = match rx.recv_timeout(timeout) {
        Ok(gesture) => Ok(gesture), // captured (Some) or cancelled with Esc (None)
        Err(_) => {
            // Timeout: stop the capture hooks before returning.
            let mut slot = CAPTURE_TX.lock().unwrap_or_else(|e| e.into_inner());
            *slot = None;
            let _ = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            Ok(None)
        }
    };
    // Wait until the hook thread has unhooked and exited.
    if result == Ok(None) {
        // Esc/timeout already asked the thread to quit above (Esc posts WM_QUIT
        // from the hook callback; timeout posts it here).
    }
    let _ = thread.join();
    result
}
