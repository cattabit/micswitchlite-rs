//! Global low-level keyboard and mouse hooks (`WH_KEYBOARD_LL` /
//! `WH_MOUSE_LL`) running on a dedicated thread with its own message loop.
//!
//! The hook callbacks only match the event against the registered hotkeys and
//! push `HotkeyEvent` into a channel; they never touch audio or block.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1, XBUTTON2,
};

use super::engine::{Engine, HotkeyDef, HotkeyEvent, Outcome};
use super::gesture::{Key, Modifiers};

struct Shared {
    engine: Mutex<Engine>,
    tx: Mutex<Sender<HotkeyEvent>>,
}

/// Hook callbacks are plain `extern "system"` functions, so they reach the
/// engine through this process-wide slot (set while the hook thread runs).
static SHARED: Mutex<Option<Arc<Shared>>> = Mutex::new(None);

/// Handle to the hook thread. Dropping (or calling `stop`) unhooks and joins.
pub struct HotkeyHandle {
    thread: Option<JoinHandle<()>>,
    thread_id: u32,
}

impl HotkeyHandle {
    pub fn stop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = thread.join();
        }
    }
}

impl Drop for HotkeyHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Installs global keyboard + mouse hooks and starts the message loop thread.
/// Returns the handle and a receiver of matched hotkey events.
pub fn start(defs: Vec<HotkeyDef>) -> Result<(HotkeyHandle, Receiver<HotkeyEvent>), String> {
    let (tx, rx) = channel::<HotkeyEvent>();
    let (ready_tx, ready_rx) = channel::<Result<u32, String>>();
    let thread = thread::Builder::new()
        .name("hotkey-hook".to_string())
        .spawn(move || hook_thread_main(defs, tx, ready_tx))
        .map_err(|e| format!("failed to spawn hook thread: {e}"))?;
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(thread_id)) => Ok((
            HotkeyHandle {
                thread: Some(thread),
                thread_id,
            },
            rx,
        )),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => Err("hook thread did not become ready in time".into()),
    }
}

fn hook_thread_main(
    defs: Vec<HotkeyDef>,
    tx: Sender<HotkeyEvent>,
    ready_tx: Sender<Result<u32, String>>,
) {
    let shared = Arc::new(Shared {
        engine: Mutex::new(Engine::new(defs)),
        tx: Mutex::new(tx),
    });
    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = Some(shared);

    let clear_shared = || {
        *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    };

    let thread_id = unsafe { GetCurrentThreadId() };

    let keyboard_hook =
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0) } {
            Ok(hook) => hook,
            Err(e) => {
                clear_shared();
                let _ = ready_tx.send(Err(format!(
                    "SetWindowsHookExW(WH_KEYBOARD_LL) failed: {e}"
                )));
                return;
            }
        };
    let mouse_hook = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) } {
        Ok(hook) => hook,
        Err(e) => {
            unsafe {
                let _ = UnhookWindowsHookEx(keyboard_hook);
            }
            clear_shared();
            let _ = ready_tx.send(Err(format!("SetWindowsHookExW(WH_MOUSE_LL) failed: {e}")));
            return;
        }
    };

    // Make sure the thread message queue exists before publishing readiness,
    // so that a later PostThreadMessageW(WM_QUIT) always lands.
    let mut msg = MSG::default();
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }
    let _ = ready_tx.send(Ok(thread_id));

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
    clear_shared();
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

fn dispatch(key: Key, down: bool) -> Outcome {
    let shared = { SHARED.lock().unwrap_or_else(|e| e.into_inner()).clone() };
    let Some(shared) = shared else {
        return Outcome::pass();
    };
    let mut engine = shared.engine.lock().unwrap_or_else(|e| e.into_inner());
    let outcome = engine.on_input(key, down, read_modifiers());
    if let Some(event) = outcome.event {
        let tx = shared.tx.lock().unwrap_or_else(|e| e.into_inner());
        let _ = tx.send(event);
    }
    outcome
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let down = match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
            WM_KEYUP | WM_SYSKEYUP => Some(false),
            _ => None,
        };
        if let Some(down) = down {
            let keyboard = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let outcome = dispatch(Key::Vk(keyboard.vkCode as u16), down);
            if outcome.suppress {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let parsed = match msg {
            WM_LBUTTONDOWN => Some((Key::MouseLeft, true)),
            WM_LBUTTONUP => Some((Key::MouseLeft, false)),
            WM_RBUTTONDOWN => Some((Key::MouseRight, true)),
            WM_RBUTTONUP => Some((Key::MouseRight, false)),
            WM_MBUTTONDOWN => Some((Key::MouseMiddle, true)),
            WM_MBUTTONUP => Some((Key::MouseMiddle, false)),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let mouse = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                if std::env::var_os("MICSWITCHLITE_DEBUG_HOOK").is_some() {
                    eprintln!(
                        "debug hook: mouse msg={msg:#x} mouseData={:#x}",
                        mouse.mouseData
                    );
                }
                let button = (mouse.mouseData >> 16) as u16;
                let key = match button {
                    XBUTTON1 => Some(Key::MouseX1),
                    XBUTTON2 => Some(Key::MouseX2),
                    _ => None,
                };
                key.map(|key| (key, msg == WM_XBUTTONDOWN))
            }
            _ => None,
        };
        if let Some((key, down)) = parsed {
            if dispatch(key, down).suppress {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
