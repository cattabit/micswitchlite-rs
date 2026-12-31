//! WASAPI shared-mode playback of decoded PCM clips to a render endpoint.
//!
//! The shared-mode mix format of the device dictates sample rate, channel
//! count and sample type (f32 or i16); clips are converted/resampled on the
//! fly (linear interpolation, good enough for short notification tones).

use std::thread;
use std::time::Duration;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_EnumeratorName;
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, IAudioClient, IAudioRenderClient, IMMDevice, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree, STGM_READ};
use windows::core::GUID;

use super::Pcm;
use crate::audio::{self, Flow};

const WFORMAT_PCM: u32 = 1;
const WFORMAT_IEEE_FLOAT: u32 = 3;
const WFORMAT_EXTENSIBLE: u32 = 0xFFFE;
const SUBTYPE_PCM: GUID = GUID::from_u128(0x0000_0001_0000_0010_8000_00aa_0038_9b71);
const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);

/// Render buffer duration requested from the audio engine.
const BUFFER_HNS: i64 = 200 * 10_000; // 200 ms in 100 ns units

/// Bluetooth A2DP / HFP sinks sleep when idle and drop the first ~100-250 ms
/// of a freshly started stream while the wireless link wakes up. Short
/// notification beeps on such an endpoint are therefore preceded by this much
/// silence so the tone itself lands after the link is active.
const BT_WAKE_LEAD_IN_MS: u32 = 250;
/// Only clips shorter than this need the Bluetooth lead-in; longer sounds are
/// still audible even if their first moment is lost.
const BT_LEAD_IN_THRESHOLD_MS: u32 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SampleFormat {
    F32,
    I16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MixFormat {
    sample_rate: u32,
    channels: u16,
    format: SampleFormat,
}

impl MixFormat {
    fn bytes_per_frame(&self) -> usize {
        self.channels as usize
            * match self.format {
                SampleFormat::F32 => 4,
                SampleFormat::I16 => 2,
            }
    }
}

fn parse_mix_format(fmt: *const WAVEFORMATEX) -> Result<MixFormat, String> {
    let base = unsafe { *fmt };
    let tag = base.wFormatTag as u32;
    let effective = if tag == WFORMAT_EXTENSIBLE {
        if base.cbSize < 22 {
            return Err("extensible mix format is too small".into());
        }
        let ext = unsafe { &*(fmt as *const WAVEFORMATEXTENSIBLE) };
        let sub = ext.SubFormat;
        if sub == SUBTYPE_IEEE_FLOAT {
            WFORMAT_IEEE_FLOAT
        } else if sub == SUBTYPE_PCM {
            WFORMAT_PCM
        } else {
            return Err(format!("unsupported mix subformat {sub:?}"));
        }
    } else {
        tag
    };
    if base.nChannels == 0 {
        return Err("mix format has 0 channels".into());
    }
    let format = match (effective, base.wBitsPerSample) {
        (WFORMAT_IEEE_FLOAT, 32) => SampleFormat::F32,
        (WFORMAT_PCM, 16) => SampleFormat::I16,
        (t, bits) => return Err(format!("unsupported mix format: tag={t} bits={bits}")),
    };
    Ok(MixFormat {
        sample_rate: base.nSamplesPerSec,
        channels: base.nChannels,
        format,
    })
}

/// Converts `clip` to the device mix format: resamples (linear), maps
/// channels (mono is duplicated, extra device channels repeat the source
/// pattern) and applies `volume` (`0.0..=1.0`).
fn render_clip(clip: &Pcm, mix: &MixFormat, volume: f32) -> Vec<u8> {
    let volume = volume.clamp(0.0, 1.0);
    let src_frames = clip.frames();
    let src_channels = clip.channels as usize;
    let dst_channels = mix.channels as usize;
    let dst_frames = if src_frames == 0 {
        0
    } else {
        ((src_frames as u64 * mix.sample_rate as u64 + clip.sample_rate as u64 / 2)
            / clip.sample_rate as u64) as usize
    };
    let sample_bytes = match mix.format {
        SampleFormat::F32 => 4,
        SampleFormat::I16 => 2,
    };
    let mut out = Vec::with_capacity(dst_frames * dst_channels * sample_bytes);

    let step = clip.sample_rate as f64 / mix.sample_rate as f64;
    for t in 0..dst_frames {
        let pos = t as f64 * step;
        let i0 = (pos.floor() as usize).min(src_frames - 1);
        let i1 = (i0 + 1).min(src_frames - 1);
        let frac = (pos - pos.floor()) as f32;
        for ch in 0..dst_channels {
            let src_ch = if dst_channels == src_channels {
                ch
            } else if src_channels == 1 {
                0
            } else {
                ch % src_channels
            };
            let s0 = clip.samples[i0 * src_channels + src_ch];
            let s1 = clip.samples[i1 * src_channels + src_ch];
            let value = ((s0 + (s1 - s0) * frac) * volume).clamp(-1.0, 1.0);
            match mix.format {
                SampleFormat::F32 => out.extend_from_slice(&value.to_le_bytes()),
                SampleFormat::I16 => {
                    let q = (value * i16::MAX as f32).round().clamp(-32768.0, 32767.0) as i16;
                    out.extend_from_slice(&q.to_le_bytes());
                }
            }
        }
    }
    out
}

/// Plays `clip` on the default render endpoint or on the one matching
/// `output` (id or friendly-name substring of a render device). Blocking
/// until playback finishes or fails.
pub fn play(output: Option<&str>, clip: &Pcm, volume: f32) -> Result<(), String> {
    clip.validate()?;
    audio::with_device(Flow::Output, output, |device| {
        let client: IAudioClient = unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }
            .map_err(|e| format!("Activate(IAudioClient) failed: {e}"))?;
        let fmt_ptr =
            unsafe { client.GetMixFormat() }.map_err(|e| format!("GetMixFormat failed: {e}"))?;
        if fmt_ptr.is_null() {
            return Err("GetMixFormat returned a null pointer".into());
        }
        let lead_in_ms =
            if is_bluetooth_endpoint(device) && clip.duration_ms() < BT_LEAD_IN_THRESHOLD_MS {
                crate::log::info(&format!(
                    "audio: bluetooth wake-up lead-in {BT_WAKE_LEAD_IN_MS} ms before a {}-ms clip",
                    clip.duration_ms()
                ));
                BT_WAKE_LEAD_IN_MS
            } else {
                0
            };
        let result = play_with_format(&client, fmt_ptr, clip, volume, lead_in_ms);
        unsafe { CoTaskMemFree(Some(fmt_ptr as *const std::ffi::c_void)) };
        result
    })
}

/// True for Bluetooth audio endpoints (A2DP / HFP / LE): their enumerator
/// name starts with BTH. Falls back to false when the property is missing.
fn is_bluetooth_endpoint(device: &IMMDevice) -> bool {
    let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else {
        return false;
    };
    let Ok(value) = (unsafe { store.GetValue(&PKEY_Device_EnumeratorName) }) else {
        return false;
    };
    is_bluetooth_enumerator(&value.to_string())
}

fn is_bluetooth_enumerator(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    upper.contains("BTH") || upper.contains("BLUETOOTH")
}

/// Prepends `frames` silent frames to the rendered PCM buffer.
fn pad_lead_in(data: &mut Vec<u8>, frames: u32, bytes_per_frame: usize) {
    if frames == 0 || data.is_empty() || bytes_per_frame == 0 {
        return;
    }
    let bytes = frames as usize * bytes_per_frame;
    let mut padded = vec![0u8; bytes + data.len()];
    padded[bytes..].copy_from_slice(data);
    *data = padded;
}

fn play_with_format(
    client: &IAudioClient,
    fmt_ptr: *const WAVEFORMATEX,
    clip: &Pcm,
    volume: f32,
    lead_in_ms: u32,
) -> Result<(), String> {
    let mix = parse_mix_format(fmt_ptr)?;
    unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, fmt_ptr, None) }
        .map_err(|e| format!("IAudioClient::Initialize failed: {e}"))?;

    let render: IAudioRenderClient = unsafe { client.GetService::<IAudioRenderClient>() }
        .map_err(|e| format!("GetService(IAudioRenderClient) failed: {e}"))?;
    let buffer_frames =
        unsafe { client.GetBufferSize() }.map_err(|e| format!("GetBufferSize failed: {e}"))?;
    if buffer_frames == 0 {
        return Err("audio engine reported a zero-sized buffer".into());
    }

    let bytes_per_frame = mix.bytes_per_frame();
    let mut data = render_clip(clip, &mix, volume);
    let lead_in_frames = (mix.sample_rate as u64 * lead_in_ms as u64 / 1000) as u32;
    pad_lead_in(&mut data, lead_in_frames, bytes_per_frame);
    let total_frames = (data.len() / bytes_per_frame) as u32;

    unsafe { client.Start() }.map_err(|e| format!("IAudioClient::Start failed: {e}"))?;

    let mut written: u32 = 0;
    while written < total_frames {
        let padding = unsafe { client.GetCurrentPadding() }
            .map_err(|e| format!("GetCurrentPadding failed: {e}"))?;
        let writable = buffer_frames.saturating_sub(padding);
        if writable == 0 {
            thread::sleep(Duration::from_millis(2));
            continue;
        }
        let chunk = writable.min(total_frames - written);
        let ptr = unsafe { render.GetBuffer(chunk) }
            .map_err(|e| format!("IAudioRenderClient::GetBuffer failed: {e}"))?;
        let start = written as usize * bytes_per_frame;
        let len = chunk as usize * bytes_per_frame;
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr().add(start), ptr, len);
        }
        unsafe { render.ReleaseBuffer(chunk, 0) }
            .map_err(|e| format!("IAudioRenderClient::ReleaseBuffer failed: {e}"))?;
        written += chunk;
        let chunk_ms = chunk as u64 * 1000 / mix.sample_rate.max(1) as u64;
        thread::sleep(Duration::from_millis(chunk_ms.clamp(1, 10)));
    }

    // Let the device drain the clip, bounded by its own duration + latency
    // margin (waiting for the endpoint padding to reach zero can stall for
    // much longer than the clip itself when the engine keeps a buffer open).
    let clip_ms = total_frames as u64 * 1000 / mix.sample_rate.max(1) as u64;
    let deadline = std::time::Instant::now() + Duration::from_millis(clip_ms + 80);
    while std::time::Instant::now() < deadline {
        match unsafe { client.GetCurrentPadding() } {
            Ok(0) | Err(_) => break,
            Ok(_) => thread::sleep(Duration::from_millis(5)),
        }
    }
    unsafe {
        let _ = client.Stop();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    fn fmt(tag: u16, channels: u16, rate: u32, bits: u16) -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: tag,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * channels as u32 * bits as u32 / 8,
            nBlockAlign: channels * bits / 8,
            wBitsPerSample: bits,
            cbSize: 0,
        }
    }

    #[test]
    fn parses_plain_mix_formats() {
        let f = fmt(1, 2, 48_000, 16);
        let mix = parse_mix_format(&f as *const _).unwrap();
        assert_eq!(
            mix,
            MixFormat {
                sample_rate: 48_000,
                channels: 2,
                format: SampleFormat::I16
            }
        );
        let f = fmt(3, 2, 44_100, 32);
        let mix = parse_mix_format(&f as *const _).unwrap();
        assert_eq!(mix.format, SampleFormat::F32);
        assert_eq!(mix.sample_rate, 44_100);
    }

    #[test]
    fn parses_extensible_mix_formats() {
        let mut ext = WAVEFORMATEXTENSIBLE::default();
        ext.Format = fmt(0xFFFE, 2, 48_000, 32);
        ext.Format.cbSize = 22;
        ext.SubFormat = SUBTYPE_IEEE_FLOAT;
        let mix = parse_mix_format(&ext as *const _ as *const WAVEFORMATEX).unwrap();
        assert_eq!(mix.format, SampleFormat::F32);
        assert_eq!(mix.channels, 2);

        let mut ext = WAVEFORMATEXTENSIBLE::default();
        ext.Format = fmt(0xFFFE, 1, 22_050, 16);
        ext.Format.cbSize = 22;
        ext.SubFormat = SUBTYPE_PCM;
        let mix = parse_mix_format(&ext as *const _ as *const WAVEFORMATEX).unwrap();
        assert_eq!(mix.format, SampleFormat::I16);
        assert_eq!(mix.sample_rate, 22_050);
    }

    #[test]
    fn rejects_unsupported_mix_formats() {
        let f = fmt(1, 2, 48_000, 8); // 8-bit PCM mix format is not supported
        assert!(parse_mix_format(&f as *const _).is_err());
        let f = fmt(2, 2, 48_000, 16); // ADPCM tag
        assert!(parse_mix_format(&f as *const _).is_err());
        let mut ext = WAVEFORMATEXTENSIBLE::default();
        ext.Format = fmt(0xFFFE, 2, 48_000, 32);
        ext.Format.cbSize = 22;
        ext.SubFormat = GUID::from_u128(1); // unknown subformat
        assert!(parse_mix_format(&ext as *const _ as *const WAVEFORMATEX).is_err());
        let mut f = fmt(1, 0, 48_000, 16);
        f.nChannels = 0;
        assert!(parse_mix_format(&f as *const _).is_err());
    }

    #[test]
    fn converts_mono_to_stereo_f32_and_resamples() {
        // 2 frames of mono 440-ish data at 24 kHz -> 4 frames at 48 kHz stereo f32
        let clip = Pcm {
            sample_rate: 24_000,
            channels: 1,
            samples: vec![1.0, -1.0],
        };
        let mix = MixFormat {
            sample_rate: 48_000,
            channels: 2,
            format: SampleFormat::F32,
        };
        let out = render_clip(&clip, &mix, 1.0);
        assert_eq!(out.len(), 4 * 2 * 4); // 4 frames * 2ch * 4 bytes
        let samples: Vec<f32> = out
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        // frame 0: both channels = 1.0; frame 1: interpolation between 1.0 and -1.0 = 0.0
        assert!((samples[0] - 1.0).abs() < 1e-6);
        assert!((samples[1] - 1.0).abs() < 1e-6);
        assert!(samples[2].abs() < 1e-6);
        assert!(samples[3].abs() < 1e-6);
        // frame 2: -1.0 (pos = 1.0), frame 3: clamped at last sample -1.0
        assert!((samples[4] + 1.0).abs() < 1e-6);
        assert!((samples[7] + 1.0).abs() < 1e-6);
    }

    #[test]
    fn applies_volume_and_i16_quantization() {
        let clip = Pcm {
            sample_rate: 48_000,
            channels: 1,
            samples: vec![1.0, -1.0],
        };
        let mix = MixFormat {
            sample_rate: 48_000,
            channels: 1,
            format: SampleFormat::I16,
        };
        let out = render_clip(&clip, &mix, 0.5);
        assert_eq!(out.len(), 2 * 2);
        let a = i16::from_le_bytes([out[0], out[1]]);
        let b = i16::from_le_bytes([out[2], out[3]]);
        assert!((a as i32 - 16_384).abs() <= 1);
        assert!((b as i32 + 16_384).abs() <= 1);
        let silent = render_clip(&clip, &mix, 0.0);
        assert_eq!(silent, vec![0u8; 4]);
    }

    #[test]
    fn bluetooth_enumerator_detection() {
        assert!(is_bluetooth_enumerator("BTHENUM"));
        assert!(is_bluetooth_enumerator("bthhfenum"));
        assert!(is_bluetooth_enumerator("  BTHLE  "));
        assert!(!is_bluetooth_enumerator("HDAUDIO"));
        assert!(!is_bluetooth_enumerator("USB"));
        assert!(!is_bluetooth_enumerator("SWD"));
        assert!(!is_bluetooth_enumerator(""));
    }

    #[test]
    fn lead_in_padding_prepends_silence() {
        let mut data = vec![1u8, 2, 3, 4];
        pad_lead_in(&mut data, 2, 4);
        assert_eq!(data.len(), 12);
        assert!(data[..8].iter().all(|b| *b == 0));
        assert_eq!(&data[8..], &[1, 2, 3, 4]);

        let mut unchanged = vec![1u8, 2, 3, 4];
        pad_lead_in(&mut unchanged, 0, 4);
        assert_eq!(unchanged, vec![1, 2, 3, 4]);

        let mut empty: Vec<u8> = Vec::new();
        pad_lead_in(&mut empty, 5, 4);
        assert!(empty.is_empty());

        let mut zero_bpf = vec![1u8, 2, 3, 4];
        pad_lead_in(&mut zero_bpf, 2, 0);
        assert_eq!(zero_bpf.len(), 4);
    }

    #[test]
    fn empty_clip_produces_no_bytes() {
        let clip = Pcm {
            sample_rate: 48_000,
            channels: 1,
            samples: vec![],
        };
        let mix = MixFormat {
            sample_rate: 48_000,
            channels: 2,
            format: SampleFormat::F32,
        };
        assert!(render_clip(&clip, &mix, 1.0).is_empty());
    }
}
