//! Maps hotkey edges (press/release) to concrete audio actions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::audio::{self, Flow};

/// Volume repeat period while a volume hotkey is held (matches original).
const VOLUME_REPEAT_MS: u64 = 10;
const VOLUME_STEP: f32 = 0.01;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    MicToggle,
    MicMute,
    MicUnmute,
    MicPushToTalk,
    MicPushToMute,
    OutToggle,
    OutMute,
    OutUnmute,
    OutVolumeUp,
    OutVolumeDown,
}

impl Action {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "mic-toggle" | "toggle" => Action::MicToggle,
            "mic-mute" | "mute" => Action::MicMute,
            "mic-unmute" | "unmute" => Action::MicUnmute,
            "mic-ptt" | "ptt" => Action::MicPushToTalk,
            "mic-ptm" | "ptm" => Action::MicPushToMute,
            "out-toggle" => Action::OutToggle,
            "out-mute" => Action::OutMute,
            "out-unmute" => Action::OutUnmute,
            "out-vol-up" => Action::OutVolumeUp,
            "out-vol-down" => Action::OutVolumeDown,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Action::MicToggle => "mic-toggle",
            Action::MicMute => "mic-mute",
            Action::MicUnmute => "mic-unmute",
            Action::MicPushToTalk => "mic-ptt",
            Action::MicPushToMute => "mic-ptm",
            Action::OutToggle => "out-toggle",
            Action::OutMute => "out-mute",
            Action::OutUnmute => "out-unmute",
            Action::OutVolumeUp => "out-vol-up",
            Action::OutVolumeDown => "out-vol-down",
        }
    }

    /// Hold-style actions need both press and release edges and run while held.
    pub fn is_hold(self) -> bool {
        matches!(
            self,
            Action::MicPushToTalk
                | Action::MicPushToMute
                | Action::OutVolumeUp
                | Action::OutVolumeDown
        )
    }
}

/// Result of executing one hotkey edge.
pub struct ActionReport {
    /// Human-readable state line to print (`ep.describe()` etc.).
    pub line: String,
    /// Resulting microphone mute state, when the action touched the mic.
    pub mic_muted: Option<bool>,
}

/// Executes one action as hotkey edges arrive. Keeps the (optional) repeating
/// volume thread for the volume actions.
pub struct ActionRunner {
    action: Action,
    /// Input endpoint spec: empty = default, "all" = every microphone, else id/name.
    mic_spec: String,
    /// Render endpoint spec: empty = default, "all", else id/name.
    out_spec: String,
    volume_held: Arc<AtomicBool>,
    volume_thread: Option<JoinHandle<()>>,
}

impl ActionRunner {
    pub fn new(action: Action) -> Self {
        Self::with_devices(action, String::new(), String::new())
    }

    pub fn with_devices(action: Action, mic_spec: String, out_spec: String) -> Self {
        Self {
            action,
            mic_spec,
            out_spec,
            volume_held: Arc::new(AtomicBool::new(false)),
            volume_thread: None,
        }
    }

    /// Applies a hotkey edge (`pressed == true` for the press edge). Returns a
    /// report to print, or `None` when the edge is not applicable.
    pub fn edge(&mut self, pressed: bool) -> Option<Result<ActionReport, String>> {
        let describe = |res: Result<audio::Endpoint, String>| {
            res.map(|ep| ActionReport {
                line: ep.describe(),
                mic_muted: ep.muted,
            })
        };
        let mic = self.mic_spec.clone();
        let out = self.out_spec.clone();
        match self.action {
            Action::MicToggle if pressed => {
                Some(describe(audio::toggle_mute_any(Flow::Input, &mic)))
            }
            Action::MicMute if pressed => {
                Some(describe(audio::set_mute_any(Flow::Input, &mic, true)))
            }
            Action::MicUnmute if pressed => {
                Some(describe(audio::set_mute_any(Flow::Input, &mic, false)))
            }
            Action::MicPushToTalk => {
                Some(describe(audio::set_mute_any(Flow::Input, &mic, !pressed)))
            }
            Action::MicPushToMute => {
                Some(describe(audio::set_mute_any(Flow::Input, &mic, pressed)))
            }
            Action::OutToggle if pressed => {
                Some(describe(audio::toggle_mute_any(Flow::Output, &out)))
            }
            Action::OutMute if pressed => {
                Some(describe(audio::set_mute_any(Flow::Output, &out, true)))
            }
            Action::OutUnmute if pressed => {
                Some(describe(audio::set_mute_any(Flow::Output, &out, false)))
            }
            Action::OutVolumeUp | Action::OutVolumeDown => Some(self.volume_edge(pressed)),
            _ => None,
        }
    }

    fn volume_edge(&mut self, pressed: bool) -> Result<ActionReport, String> {
        if pressed {
            self.volume_held.store(true, Ordering::SeqCst);
            if self.volume_thread.is_none() {
                let delta = match self.action {
                    Action::OutVolumeUp => VOLUME_STEP,
                    _ => -VOLUME_STEP,
                };
                let held = Arc::clone(&self.volume_held);
                let spec = self.out_spec.clone();
                let handle = thread::Builder::new()
                    .name("volume-repeat".to_string())
                    .spawn(move || {
                        let keep_going = || held.load(Ordering::SeqCst);
                        if let Err(e) = audio::repeat_volume(
                            Flow::Output,
                            &spec,
                            delta,
                            Duration::from_millis(VOLUME_REPEAT_MS),
                            keep_going,
                        ) {
                            eprintln!("volume repeat error: {e}");
                        }
                    })
                    .map_err(|e| format!("failed to spawn volume thread: {e}"))?;
                self.volume_thread = Some(handle);
            }
            Ok(ActionReport {
                line: "volume: repeating while held".to_string(),
                mic_muted: None,
            })
        } else {
            self.volume_held.store(false, Ordering::SeqCst);
            if let Some(handle) = self.volume_thread.take() {
                let _ = handle.join();
            }
            audio::state_any(Flow::Output, &self.out_spec).map(|ep| ActionReport {
                line: format!("volume stopped at {}", ep.describe()),
                mic_muted: None,
            })
        }
    }
}

impl Drop for ActionRunner {
    fn drop(&mut self) {
        self.volume_held.store(false, Ordering::SeqCst);
        if let Some(handle) = self.volume_thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_names_roundtrip() {
        for name in [
            "mic-toggle",
            "mic-mute",
            "mic-unmute",
            "mic-ptt",
            "mic-ptm",
            "out-toggle",
            "out-mute",
            "out-unmute",
            "out-vol-up",
            "out-vol-down",
        ] {
            let a = Action::parse(name).unwrap();
            assert_eq!(a.name(), name);
        }
        assert!(Action::parse("nope").is_none());
    }

    #[test]
    fn aliases_map_to_mic_actions() {
        assert_eq!(Action::parse("toggle"), Some(Action::MicToggle));
        assert_eq!(Action::parse("mute"), Some(Action::MicMute));
        assert_eq!(Action::parse("unmute"), Some(Action::MicUnmute));
        assert_eq!(Action::parse("ptt"), Some(Action::MicPushToTalk));
        assert_eq!(Action::parse("ptm"), Some(Action::MicPushToMute));
    }

    #[test]
    fn hold_actions_are_marked() {
        assert!(Action::MicPushToTalk.is_hold());
        assert!(Action::MicPushToMute.is_hold());
        assert!(Action::OutVolumeUp.is_hold());
        assert!(Action::OutVolumeDown.is_hold());
        assert!(!Action::MicToggle.is_hold());
        assert!(!Action::OutToggle.is_hold());
    }
}
