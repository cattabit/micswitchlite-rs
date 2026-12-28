//! Global hotkey subsystem: gesture parsing, matching engine, low-level hooks.

pub mod capture;
pub mod engine;
pub mod gesture;
mod hook;

pub use engine::{HotkeyDef, HotkeyEvent, HotkeyMode, HotkeyState};
pub use gesture::{HotkeyGesture, Key, Modifiers};
pub use hook::HotkeyHandle;

use std::sync::mpsc::Receiver;

/// Installs global keyboard + mouse hooks for the given hotkey definitions.
/// Returns a handle (dropping it unhooks) and the receiver of matched events.
pub fn start(defs: Vec<HotkeyDef>) -> Result<(HotkeyHandle, Receiver<HotkeyEvent>), String> {
    hook::start(defs)
}
