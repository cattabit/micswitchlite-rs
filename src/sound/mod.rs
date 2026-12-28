//! Notification sounds: built-in synthesized beeps, WAV decoding and WASAPI
//! shared-mode playback to a chosen render endpoint.

pub mod player;
pub mod synth;
pub mod wav;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread::{self, JoinHandle};

/// Decoded PCM audio: interleaved `f32` samples in `[-1.0, 1.0]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    pub fn duration_ms(&self) -> u32 {
        if self.sample_rate == 0 {
            0
        } else {
            (self.frames() as u64 * 1000 / self.sample_rate as u64) as u32
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.channels == 0 {
            return Err("audio has 0 channels".into());
        }
        if self.sample_rate == 0 {
            return Err("audio has 0 sample rate".into());
        }
        if self.samples.len() % self.channels as usize != 0 {
            return Err("audio sample count is not a multiple of channels".into());
        }
        Ok(())
    }
}

/// Default built-in notification sounds (own synthesized tones).
pub const DEFAULT_MUTE_SOUND: &str = "beep:440:90";
pub const DEFAULT_UNMUTE_SOUND: &str = "beep:660:90";

/// Where a notification sound comes from: `beep:<freq_hz>[:<ms>]` (built-in
/// synthesized tone, default 90 ms) or a path to a PCM/float WAV file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundSpec {
    Beep { freq_hz: u32, ms: u32 },
    File(String),
}

impl SoundSpec {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty sound spec".into());
        }
        if let Some(rest) = text.strip_prefix("beep:") {
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.is_empty() || parts.len() > 2 {
                return Err(format!(
                    "invalid beep spec `{text}` (expected beep:<freq_hz>[:<ms>])"
                ));
            }
            let freq_hz: u32 = parts[0]
                .parse()
                .map_err(|_| format!("invalid beep frequency in `{text}`"))?;
            if !(100..=8000).contains(&freq_hz) {
                return Err(format!("beep frequency out of range 100-8000: {freq_hz}"));
            }
            let ms: u32 = match parts.get(1) {
                Some(raw) => raw
                    .parse()
                    .map_err(|_| format!("invalid beep duration in `{text}`"))?,
                None => 90,
            };
            if !(10..=2000).contains(&ms) {
                return Err(format!("beep duration out of range 10-2000 ms: {ms}"));
            }
            Ok(SoundSpec::Beep { freq_hz, ms })
        } else {
            Ok(SoundSpec::File(text.to_string()))
        }
    }

    /// Decodes the sound into PCM (synthesizes the tone or reads+parses a WAV).
    pub fn load(&self) -> Result<Pcm, String> {
        match self {
            SoundSpec::Beep { freq_hz, ms } => Ok(synth::beep(*freq_hz, *ms)),
            SoundSpec::File(path) => {
                let bytes =
                    std::fs::read(path).map_err(|e| format!("cannot read `{path}`: {e}"))?;
                wav::parse(&bytes).map_err(|e| format!("`{path}`: {e}"))
            }
        }
    }

    pub fn label(&self) -> String {
        match self {
            SoundSpec::Beep { freq_hz, ms } => format!("beep {freq_hz} Hz, {ms} ms"),
            SoundSpec::File(path) => Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
        }
    }
}

/// Plays `clip` on the default render endpoint or on the one matching
/// `output` (id or friendly-name substring). Blocking until playback ends.
pub fn play(output: Option<&str>, clip: &Pcm, volume: f32) -> Result<(), String> {
    player::play(output, clip, volume)
}

/// Fire-and-forget notification player: requests go to a worker thread and
/// only the newest pending request is played (like the original app, which
/// switched to the latest notification instead of queueing them all).
pub struct Notifier {
    /// `None` only after `Drop` closed the channel; keeping it optional lets
    /// `Drop` close the sender *before* joining the worker (joining while the
    /// sender is still alive would deadlock: the worker blocks in `recv`).
    tx: Option<Sender<SoundSpec>>,
    /// Set by `Drop`: the worker must stop without playing queued sounds so
    /// shutdown/apply does not wait for stale notifications.
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Notifier {
    pub fn new(output: Option<String>, volume: f32) -> Self {
        let (tx, rx) = channel::<SoundSpec>();
        let worker_output = output;
        let worker_volume = volume;
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stopping = Arc::clone(&stopping);
        let worker = thread::Builder::new()
            .name("notify-audio".to_string())
            .spawn(move || {
                loop {
                    let Ok(mut spec) = rx.recv() else { return };
                    if worker_stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    while let Ok(newer) = rx.try_recv() {
                        spec = newer;
                    }
                    if worker_stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    match spec.load() {
                        Ok(clip) => {
                            let mut result =
                                play(worker_output.as_deref(), &clip, worker_volume);
                            if result.is_err() {
                                // The configured output device may have been
                                // unplugged: fall back to the default output.
                                if let Some(configured) = &worker_output {
                                    eprintln!(
                                        "notification output `{configured}` is unavailable; using the default output"
                                    );
                                    crate::log::warn(&format!(
                                        "notification output `{configured}` is unavailable; using the default output"
                                    ));
                                    result = play(None, &clip, worker_volume);
                                }
                            }
                            if let Err(e) = result {
                                eprintln!("notification playback failed: {e}");
                                crate::log::warn(&format!("notification playback failed: {e}"));
                            }
                        }
                        Err(e) => {
                            eprintln!("notification sound error: {e}");
                            crate::log::warn(&format!("notification sound error: {e}"));
                        }
                    }
                    if worker_stopping.load(Ordering::SeqCst) {
                        return;
                    }
                }
            })
            .ok();
        Self {
            tx: Some(tx),
            stopping,
            worker,
        }
    }

    pub fn play(&self, spec: SoundSpec) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(spec);
        }
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        // Close the channel first: dropping the sender wakes the worker
        // (`recv` -> Err) so it exits and `join` returns. Joining before the
        // sender is dropped deadlocks forever, which used to freeze the
        // runtime thread on the next config re-apply (hotkeys dead, Exit hung).
        self.stopping.store(true, Ordering::SeqCst);
        drop(self.tx.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_beep_specs() {
        assert_eq!(
            SoundSpec::parse("beep:440").unwrap(),
            SoundSpec::Beep {
                freq_hz: 440,
                ms: 90
            }
        );
        assert_eq!(
            SoundSpec::parse("beep:660:120").unwrap(),
            SoundSpec::Beep {
                freq_hz: 660,
                ms: 120
            }
        );
        assert_eq!(
            SoundSpec::parse("  beep:500:10  ").unwrap(),
            SoundSpec::Beep {
                freq_hz: 500,
                ms: 10
            }
        );
        assert!(SoundSpec::parse("beep:").is_err());
        assert!(SoundSpec::parse("beep:abc").is_err());
        assert!(SoundSpec::parse("beep:50").is_err());
        assert!(SoundSpec::parse("beep:9000").is_err());
        assert!(SoundSpec::parse("beep:440:5").is_err());
        assert!(SoundSpec::parse("beep:440:5000").is_err());
        assert!(SoundSpec::parse("beep:440:90:1").is_err());
        assert!(SoundSpec::parse("").is_err());
    }

    #[test]
    fn treats_other_text_as_file_path() {
        let s = SoundSpec::parse("C:/sounds/ding.wav").unwrap();
        assert_eq!(s, SoundSpec::File("C:/sounds/ding.wav".into()));
        assert_eq!(s.label(), "ding.wav");
        // beep files are not synthesized
        let loaded = s.load();
        assert!(loaded.is_err());
    }

    #[test]
    fn beep_specs_load_as_tones() {
        let clip = SoundSpec::parse("beep:440:90").unwrap().load().unwrap();
        assert_eq!(clip.channels, 1);
        assert_eq!(clip.sample_rate, synth::SAMPLE_RATE);
        assert_eq!(clip.duration_ms(), 90);
        clip.validate().unwrap();
    }

    #[test]
    fn dropping_notifier_does_not_deadlock() {
        let notifier = Notifier::new(None, 1.0);
        let (done_tx, done_rx) = channel::<()>();
        thread::spawn(move || {
            drop(notifier);
            let _ = done_tx.send(());
        });
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .is_ok(),
            "Notifier::drop deadlocked while joining the worker"
        );
    }

    #[test]
    fn pcm_metrics_and_validation() {
        let clip = Pcm {
            sample_rate: 48_000,
            channels: 2,
            samples: vec![0.0; 9600],
        };
        assert_eq!(clip.frames(), 4800);
        assert_eq!(clip.duration_ms(), 100);
        clip.validate().unwrap();

        let bad = Pcm {
            sample_rate: 48_000,
            channels: 2,
            samples: vec![0.0; 9601],
        };
        assert!(bad.validate().is_err());
        let zero = Pcm {
            sample_rate: 0,
            channels: 1,
            samples: vec![],
        };
        assert!(zero.validate().is_err());
    }
}
