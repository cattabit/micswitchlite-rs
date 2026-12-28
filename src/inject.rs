//! Synthetic input injection (`SendInput`), used by the CLI `inject` command
//! and integration tests to exercise the global hooks end to end.

use std::thread;
use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{XBUTTON1, XBUTTON2};

use crate::hotkey::{HotkeyGesture, Key, Modifiers};

fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err("SendInput did not deliver all events (blocked by UIPI?)".into());
    }
    Ok(())
}

fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouse_input(flags: MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn modifier_vks(modifiers: Modifiers) -> Vec<u16> {
    let mut out = Vec::new();
    if modifiers.contains(Modifiers::CTRL) {
        out.push(VK_CONTROL.0);
    }
    if modifiers.contains(Modifiers::ALT) {
        out.push(VK_MENU.0);
    }
    if modifiers.contains(Modifiers::SHIFT) {
        out.push(VK_SHIFT.0);
    }
    if modifiers.contains(Modifiers::WIN) {
        out.push(VK_LWIN.0);
    }
    out
}

/// Builds the press/release input pair for the gesture's key.
fn key_pair(key: Key) -> (INPUT, INPUT) {
    match key {
        Key::Vk(vk) => (key_input(vk, false), key_input(vk, true)),
        Key::MouseLeft => (
            mouse_input(MOUSEEVENTF_LEFTDOWN, 0),
            mouse_input(MOUSEEVENTF_LEFTUP, 0),
        ),
        Key::MouseRight => (
            mouse_input(MOUSEEVENTF_RIGHTDOWN, 0),
            mouse_input(MOUSEEVENTF_RIGHTUP, 0),
        ),
        Key::MouseMiddle => (
            mouse_input(MOUSEEVENTF_MIDDLEDOWN, 0),
            mouse_input(MOUSEEVENTF_MIDDLEUP, 0),
        ),
        Key::MouseX1 => (
            mouse_input(MOUSEEVENTF_XDOWN, XBUTTON1 as u32),
            mouse_input(MOUSEEVENTF_XUP, XBUTTON1 as u32),
        ),
        Key::MouseX2 => (
            mouse_input(MOUSEEVENTF_XDOWN, XBUTTON2 as u32),
            mouse_input(MOUSEEVENTF_XUP, XBUTTON2 as u32),
        ),
    }
}

/// Sends the gesture: modifiers down, key down, hold for `hold_ms`, key up,
/// modifiers up.
pub fn send(gesture: HotkeyGesture, hold_ms: u64) -> Result<(), String> {
    let hold_ms = hold_ms.min(5_000);
    let modifiers = modifier_vks(gesture.modifiers);

    for &vk in &modifiers {
        send_inputs(&[key_input(vk, false)])?;
        thread::sleep(Duration::from_millis(5));
    }

    let (down, up) = key_pair(gesture.key);
    send_inputs(&[down])?;
    thread::sleep(Duration::from_millis(hold_ms.max(1)));
    send_inputs(&[up])?;

    for &vk in modifiers.iter().rev() {
        thread::sleep(Duration::from_millis(5));
        send_inputs(&[key_input(vk, true)])?;
    }
    Ok(())
}
