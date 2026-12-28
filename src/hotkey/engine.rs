//! Pure hotkey matching engine, no Win32 calls - unit-testable.
//!
//! Feed it raw key/mouse edges (down/up) with the current modifier state and
//! it returns whether the input matched a registered hotkey, whether it must
//! be suppressed, and the hotkey event to deliver.

use std::collections::{HashMap, HashSet};

use super::gesture::{HotkeyGesture, Key, Modifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyMode {
    /// Fire an action on the press edge (toggle-style hotkeys).
    Click,
    /// Report both press and release edges (hold-style hotkeys).
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyState {
    Pressed,
    Released,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyEvent {
    pub id: u32,
    pub state: HotkeyState,
}

#[derive(Debug, Clone)]
pub struct HotkeyDef {
    pub id: u32,
    pub gesture: HotkeyGesture,
    pub mode: HotkeyMode,
    pub suppress: bool,
    pub ignore_modifiers: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    pub event: Option<HotkeyEvent>,
    pub suppress: bool,
}

impl Outcome {
    pub const fn pass() -> Self {
        Self {
            event: None,
            suppress: false,
        }
    }
}

#[derive(Debug)]
struct ActivePress {
    def_index: usize,
    suppress: bool,
}

#[derive(Debug, Default)]
pub struct Engine {
    defs: Vec<HotkeyDef>,
    /// Keys currently held down (also used to ignore auto-repeat).
    pressed: HashSet<Key>,
    /// Key -> hotkey that matched its press (kept until the key is released).
    active: HashMap<Key, ActivePress>,
}

impl Engine {
    pub fn new(defs: Vec<HotkeyDef>) -> Self {
        Self {
            defs,
            ..Default::default()
        }
    }

    pub fn on_input(&mut self, key: Key, down: bool, modifiers: Modifiers) -> Outcome {
        if down {
            if self.pressed.contains(&key) {
                // Auto-repeat of a held key: no new event; keep suppression
                // consistent with the original press.
                let suppress = self.active.get(&key).is_some_and(|a| a.suppress);
                return Outcome {
                    event: None,
                    suppress,
                };
            }
            self.pressed.insert(key);
            let matched = self
                .defs
                .iter()
                .position(|d| d.gesture.matches(key, modifiers, d.ignore_modifiers));
            match matched {
                Some(def_index) => {
                    let def = &self.defs[def_index];
                    self.active.insert(
                        key,
                        ActivePress {
                            def_index,
                            suppress: def.suppress,
                        },
                    );
                    Outcome {
                        event: Some(HotkeyEvent {
                            id: def.id,
                            state: HotkeyState::Pressed,
                        }),
                        suppress: def.suppress,
                    }
                }
                None => Outcome::pass(),
            }
        } else {
            self.pressed.remove(&key);
            match self.active.remove(&key) {
                Some(active) => {
                    let def = &self.defs[active.def_index];
                    // Click-style hotkeys only report the press edge; hold-style
                    // hotkeys report the release edge too.
                    let event = (def.mode == HotkeyMode::Hold).then_some(HotkeyEvent {
                        id: def.id,
                        state: HotkeyState::Released,
                    });
                    Outcome {
                        event,
                        suppress: active.suppress,
                    }
                }
                None => Outcome::pass(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(id: u32, gesture: &str, suppress: bool, ignore_modifiers: bool) -> HotkeyDef {
        HotkeyDef {
            id,
            gesture: HotkeyGesture::parse(gesture).unwrap(),
            mode: HotkeyMode::Click,
            suppress,
            ignore_modifiers,
        }
    }

    fn ctrl() -> Modifiers {
        Modifiers::CTRL
    }

    fn m() -> Key {
        Key::Vk(b'M' as u16)
    }

    fn press(engine: &mut Engine, mods: Modifiers) -> Outcome {
        engine.on_input(m(), true, mods)
    }

    fn release(engine: &mut Engine, mods: Modifiers) -> Outcome {
        engine.on_input(m(), false, mods)
    }

    #[test]
    fn click_press_matches_and_release_is_suppressed_without_event() {
        let mut e = Engine::new(vec![def(7, "Ctrl+M", true, false)]);
        let o = press(&mut e, ctrl());
        assert_eq!(
            o.event,
            Some(HotkeyEvent {
                id: 7,
                state: HotkeyState::Pressed
            })
        );
        assert!(o.suppress);

        // release is suppressed as well, even if modifiers were let go first,
        // but Click-style hotkeys do not emit a release event
        let o = release(&mut e, Modifiers::NONE);
        assert_eq!(o.event, None);
        assert!(o.suppress);
    }

    #[test]
    fn hold_mode_reports_press_and_release_edges() {
        let mut def = def(7, "Ctrl+M", true, false);
        def.mode = HotkeyMode::Hold;
        let mut e = Engine::new(vec![def]);
        let o = press(&mut e, ctrl());
        assert_eq!(
            o.event,
            Some(HotkeyEvent {
                id: 7,
                state: HotkeyState::Pressed
            })
        );
        let o = release(&mut e, Modifiers::NONE);
        assert_eq!(
            o.event,
            Some(HotkeyEvent {
                id: 7,
                state: HotkeyState::Released
            })
        );
        assert!(o.suppress);
        // a second release without a press produces nothing
        assert_eq!(release(&mut e, Modifiers::NONE), Outcome::pass());
    }

    #[test]
    fn non_matching_modifiers_pass_through_untouched() {
        let mut e = Engine::new(vec![def(1, "Ctrl+M", true, false)]);
        let o = press(&mut e, Modifiers::CTRL.union(Modifiers::SHIFT));
        assert_eq!(o, Outcome::pass());
        let o = release(&mut e, Modifiers::CTRL.union(Modifiers::SHIFT));
        assert_eq!(o, Outcome::pass());
    }

    #[test]
    fn auto_repeat_does_not_duplicate_press_and_keeps_suppressing() {
        let mut e = Engine::new(vec![def(1, "Ctrl+M", true, false)]);
        assert!(press(&mut e, ctrl()).event.is_some());
        for _ in 0..5 {
            let o = press(&mut e, ctrl());
            assert_eq!(o.event, None);
            assert!(o.suppress);
        }
        let o = release(&mut e, ctrl());
        assert_eq!(o.event, None);
        assert!(o.suppress);
    }

    #[test]
    fn auto_repeat_of_unmatched_key_is_not_suppressed() {
        let mut e = Engine::new(vec![def(1, "Ctrl+M", true, false)]);
        assert_eq!(press(&mut e, Modifiers::NONE), Outcome::pass());
        assert_eq!(press(&mut e, Modifiers::NONE), Outcome::pass());
        assert_eq!(release(&mut e, Modifiers::NONE), Outcome::pass());
    }

    #[test]
    fn ignore_modifiers_matches_with_any_modifier_state() {
        let mut e = Engine::new(vec![def(3, "M", true, true)]);
        for mods in [
            Modifiers::NONE,
            ctrl(),
            Modifiers::SHIFT.union(Modifiers::ALT),
        ] {
            let o = press(&mut e, mods);
            assert_eq!(o.event.unwrap().id, 3);
            assert!(o.suppress);
            release(&mut e, mods);
        }
    }

    #[test]
    fn first_matching_definition_wins() {
        let mut e = Engine::new(vec![
            def(1, "M", false, true),
            def(2, "Ctrl+M", true, false),
        ]);
        // With ignore_modifiers on the first def, Ctrl+M resolves to id 1 and
        // is not suppressed.
        let o = press(&mut e, ctrl());
        assert_eq!(o.event.unwrap().id, 1);
        assert!(!o.suppress);
        release(&mut e, ctrl());
    }

    #[test]
    fn unsuppressed_hotkey_still_emits_events() {
        let mut def = def(5, "Ctrl+M", false, false);
        def.mode = HotkeyMode::Hold;
        let mut e = Engine::new(vec![def]);
        let o = press(&mut e, ctrl());
        assert_eq!(o.event.unwrap().id, 5);
        assert!(!o.suppress);
        let o = release(&mut e, ctrl());
        assert_eq!(o.event.unwrap().state, HotkeyState::Released);
        assert!(!o.suppress);
    }

    #[test]
    fn mouse_xbutton_gesture_matches() {
        let mut def = def(9, "Ctrl+XButton1", true, false);
        def.mode = HotkeyMode::Hold;
        let mut e = Engine::new(vec![def]);
        let o = e.on_input(Key::MouseX1, true, ctrl());
        assert_eq!(o.event.unwrap().id, 9);
        assert!(o.suppress);
        let o = e.on_input(Key::MouseX1, false, ctrl());
        assert_eq!(o.event.unwrap().state, HotkeyState::Released);
        assert!(o.suppress);
    }

    #[test]
    fn unrelated_key_press_and_release_do_not_affect_state() {
        let mut def = def(1, "Ctrl+M", true, false);
        def.mode = HotkeyMode::Hold;
        let mut e = Engine::new(vec![def]);
        let o = e.on_input(Key::Vk(b'N' as u16), true, ctrl());
        assert_eq!(o, Outcome::pass());
        assert!(press(&mut e, ctrl()).event.is_some());
        let o = e.on_input(Key::Vk(b'N' as u16), false, ctrl());
        assert_eq!(o, Outcome::pass());
        // M still active until its own release
        assert_eq!(
            release(&mut e, ctrl()).event.unwrap().state,
            HotkeyState::Released
        );
    }
}
