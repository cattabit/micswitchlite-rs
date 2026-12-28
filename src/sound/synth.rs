//! Built-in notification tones, synthesized in code (no audio assets shipped).

use super::Pcm;

pub const SAMPLE_RATE: u32 = 48_000;

/// Amplitude of the tone (0.5 = -6 dBFS headroom).
const AMPLITUDE: f32 = 0.5;

/// Fade in/out length to avoid clicks at the edges.
const FADE_MS: u64 = 5;

/// Synthesizes a mono sine beep of `freq_hz` lasting `ms` milliseconds with
/// short linear fades.
pub fn beep(freq_hz: u32, ms: u32) -> Pcm {
    let rate = SAMPLE_RATE;
    let total = (rate as u64 * ms as u64 / 1000) as usize;
    let fade = ((rate as u64 * FADE_MS / 1000) as usize).min(total / 2);
    let step = 2.0 * std::f64::consts::PI * freq_hz as f64 / rate as f64;
    let mut samples = Vec::with_capacity(total);
    for i in 0..total {
        let envelope = if fade > 0 && i < fade {
            i as f32 / fade as f32
        } else if fade > 0 && i + fade >= total {
            (total - 1 - i) as f32 / fade as f32
        } else {
            1.0
        };
        let value = (i as f64 * step).sin() as f32 * envelope * AMPLITUDE;
        samples.push(value);
    }
    Pcm {
        sample_rate: rate,
        channels: 1,
        samples,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beep_has_expected_length_and_rate() {
        let clip = beep(440, 90);
        assert_eq!(clip.sample_rate, 48_000);
        assert_eq!(clip.channels, 1);
        assert_eq!(clip.samples.len(), 4320);
        assert_eq!(clip.duration_ms(), 90);
        clip.validate().unwrap();
    }

    #[test]
    fn beep_has_faded_edges_and_bounded_amplitude() {
        let clip = beep(660, 90);
        let first = clip.samples[0];
        let last = *clip.samples.last().unwrap();
        assert!(
            first.abs() < 0.001,
            "first sample should start at ~0: {first}"
        );
        assert!(last.abs() < 0.001, "last sample should end at ~0: {last}");
        let peak = clip.samples.iter().fold(0.0f32, |acc, s| acc.max(s.abs()));
        assert!(peak > 0.4 && peak <= AMPLITUDE + 0.001, "peak={peak}");
        // no NaN / inf anywhere
        assert!(clip.samples.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn frequency_is_correct() {
        // 1000 Hz at 48 kHz: 48 samples per period -> negative peak at 3/4 period
        let clip = beep(1000, 10);
        let a = clip.samples[36];
        let b = clip.samples[48];
        assert!(a < 0.0, "half period should be negative: {a}");
        assert!(b.abs() < 0.1, "full period should be near zero: {b}");
    }

    #[test]
    fn tiny_duration_still_valid() {
        let clip = beep(440, 10);
        assert_eq!(clip.samples.len(), 480);
        clip.validate().unwrap();
        let empty = beep(440, 0);
        assert!(empty.samples.is_empty());
    }
}
