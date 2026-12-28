//! Minimal WAV (RIFF/WAVE) decoder: PCM 8/16/24/32-bit and IEEE float 32/64-bit,
//! plain or WAVE_FORMAT_EXTENSIBLE. Compressed formats are rejected.

use super::Pcm;

const WAVE_FORMAT_PCM: u32 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u32 = 3;
const WAVE_FORMAT_EXTENSIBLE: u32 = 0xFFFE;
const SUBTYPE_PCM: [u8; 16] = [
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];
const SUBTYPE_IEEE_FLOAT: [u8; 16] = [
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

/// Safety cap: files longer than this are truncated (notifications are short).
const MAX_SECONDS: u32 = 60;

#[derive(Debug, Clone, Copy)]
struct Fmt {
    format_tag: u32,
    channels: u16,
    sample_rate: u32,
    bits: u16,
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Parses a WAV file from memory.
pub fn parse(bytes: &[u8]) -> Result<Pcm, String> {
    if bytes.len() < 12 {
        return Err("file is too small to be a WAV".into());
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }

    let mut pos = 12usize;
    let mut fmt: Option<Fmt> = None;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32_at(bytes, pos + 4) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " {
            fmt = Some(parse_fmt(body)?);
        } else if id == b"data" {
            data = Some(body);
        }
        pos = body_start.saturating_add(size).saturating_add(size & 1);
    }

    let fmt = fmt.ok_or("WAV has no fmt chunk")?;
    let data = data.ok_or("WAV has no data chunk")?;
    decode(fmt, data)
}

fn parse_fmt(body: &[u8]) -> Result<Fmt, String> {
    if body.len() < 16 {
        return Err("fmt chunk is too small".into());
    }
    let mut format_tag = u16_at(body, 0) as u32;
    let channels = u16_at(body, 2);
    let sample_rate = u32_at(body, 4);
    let bits = u16_at(body, 14);

    if format_tag == WAVE_FORMAT_EXTENSIBLE {
        if body.len() < 40 {
            return Err("extensible fmt chunk is too small".into());
        }
        let sub: [u8; 16] = body[24..40].try_into().expect("slice length checked");
        format_tag = if sub == SUBTYPE_PCM {
            WAVE_FORMAT_PCM
        } else if sub == SUBTYPE_IEEE_FLOAT {
            WAVE_FORMAT_IEEE_FLOAT
        } else {
            return Err("unsupported WAV subformat".into());
        };
    }

    if channels == 0 || channels > 8 {
        return Err(format!("unsupported channel count: {channels}"));
    }
    if sample_rate == 0 || sample_rate > 768_000 {
        return Err(format!("unsupported sample rate: {sample_rate}"));
    }
    if bits == 0 || bits > 64 {
        return Err(format!("unsupported bit depth: {bits}"));
    }
    Ok(Fmt {
        format_tag,
        channels,
        sample_rate,
        bits,
    })
}

fn decode(fmt: Fmt, data: &[u8]) -> Result<Pcm, String> {
    let bytes_per_sample = (fmt.bits / 8) as usize;
    if fmt.bits % 8 != 0 {
        return Err(format!("unsupported bit depth: {}", fmt.bits));
    }
    let block_align = bytes_per_sample * fmt.channels as usize;
    if block_align == 0 || data.len() < block_align {
        return Err("WAV data chunk is empty".into());
    }
    let mut frames = data.len() / block_align;
    let max_frames = fmt.sample_rate as usize * MAX_SECONDS as usize;
    frames = frames.min(max_frames);

    let total_samples = frames * fmt.channels as usize;
    let mut samples = Vec::with_capacity(total_samples);

    let read = |index: usize| -> f32 {
        let off = index * bytes_per_sample;
        match (fmt.format_tag, fmt.bits) {
            (WAVE_FORMAT_PCM, 8) => (data[off] as f32 - 128.0) / 128.0,
            (WAVE_FORMAT_PCM, 16) => u16_at(data, off) as i16 as f32 / 32_768.0,
            (WAVE_FORMAT_PCM, 24) => {
                let v = (data[off] as i32)
                    | ((data[off + 1] as i32) << 8)
                    | ((data[off + 2] as i32) << 16);
                // sign-extend 24 -> 32 bits
                let v = (v << 8) >> 8;
                v as f32 / 8_388_608.0
            }
            (WAVE_FORMAT_PCM, 32) => u32_at(data, off) as i32 as f32 / 2_147_483_648.0,
            (WAVE_FORMAT_IEEE_FLOAT, 32) => {
                f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
            }
            (WAVE_FORMAT_IEEE_FLOAT, 64) => {
                let v = f64::from_le_bytes(data[off..off + 8].try_into().expect("8 bytes"));
                v as f32
            }
            (WAVE_FORMAT_PCM, bits) => {
                let _ = bits;
                f32::NAN // unreachable: rejected in validate_format
            }
            (tag, bits) => {
                let _ = (tag, bits);
                f32::NAN
            }
        }
    };

    if matches!(fmt.format_tag, WAVE_FORMAT_PCM) && !matches!(fmt.bits, 8 | 16 | 24 | 32) {
        return Err(format!("unsupported PCM bit depth: {}", fmt.bits));
    }
    if fmt.format_tag == WAVE_FORMAT_IEEE_FLOAT && !matches!(fmt.bits, 32 | 64) {
        return Err(format!("unsupported float bit depth: {}", fmt.bits));
    }
    if !matches!(fmt.format_tag, WAVE_FORMAT_PCM | WAVE_FORMAT_IEEE_FLOAT) {
        return Err(format!("unsupported WAV format tag: {}", fmt.format_tag));
    }

    for index in 0..total_samples {
        let s = read(index);
        if !s.is_finite() {
            return Err("WAV contains non-finite float samples".into());
        }
        samples.push(s);
    }

    Ok(Pcm {
        sample_rate: fmt.sample_rate,
        channels: fmt.channels,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(tag: u32, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
        let block_align = channels * bits / 8;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&(tag as u16).to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * block_align as u32).to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        let riff_size = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&riff_size.to_le_bytes());
        out
    }

    #[test]
    fn decodes_pcm16_stereo() {
        let mut data = Vec::new();
        for &v in &[0i16, 16_384, -16_384, 32_767] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let wav = tag(1, 2, 44_100, 16, &data);
        let pcm = parse(&wav).unwrap();
        assert_eq!(pcm.channels, 2);
        assert_eq!(pcm.sample_rate, 44_100);
        assert_eq!(pcm.samples.len(), 4);
        assert_eq!(pcm.samples[0], 0.0);
        assert!((pcm.samples[1] - 0.5).abs() < 1e-4);
        assert!((pcm.samples[2] + 0.5).abs() < 1e-4);
        assert!(pcm.samples[3] > 0.999);
    }

    #[test]
    fn decodes_pcm8_mono() {
        let wav = tag(1, 1, 8_000, 8, &[128, 255, 0]);
        let pcm = parse(&wav).unwrap();
        assert_eq!(pcm.samples.len(), 3);
        assert_eq!(pcm.samples[0], 0.0);
        assert!((pcm.samples[1] - (127.0 / 128.0)).abs() < 1e-6);
        assert_eq!(pcm.samples[2], -1.0);
    }

    #[test]
    fn decodes_pcm24_mono() {
        // 0x7FFFFF = +1.0-ish, 0x800000 = -1.0, 0x400000 = +0.5
        let data = [0xFF, 0xFF, 0x7F, 0x00, 0x00, 0x80, 0x00, 0x00, 0x40];
        let wav = tag(1, 1, 8_000, 24, &data);
        let pcm = parse(&wav).unwrap();
        assert!(pcm.samples[0] > 0.999);
        assert_eq!(pcm.samples[1], -1.0);
        assert!((pcm.samples[2] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn decodes_float32_and_pcm32() {
        let mut data = Vec::new();
        for &v in &[0.0f32, 0.5, -0.5] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let pcm = parse(&tag(3, 1, 48_000, 32, &data)).unwrap();
        assert_eq!(pcm.samples, vec![0.0, 0.5, -0.5]);

        let mut data = Vec::new();
        for &v in &[0i32, 1_073_741_824] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let pcm = parse(&tag(1, 1, 48_000, 32, &data)).unwrap();
        assert_eq!(pcm.samples[0], 0.0);
        assert!((pcm.samples[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn decodes_float64() {
        let data = 0.25f64.to_le_bytes();
        let pcm = parse(&tag(3, 1, 48_000, 64, &data)).unwrap();
        assert_eq!(pcm.samples, vec![0.25]);
    }

    #[test]
    fn decodes_extensible_subformat() {
        // WAVE_FORMAT_EXTENSIBLE with PCM subformat
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&0xFFFEu16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // channels
        out.extend_from_slice(&48_000u32.to_le_bytes());
        out.extend_from_slice(&96_000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        out.extend_from_slice(&16u16.to_le_bytes()); // valid bits
        out.extend_from_slice(&4u32.to_le_bytes()); // channel mask
        out.extend_from_slice(&SUBTYPE_PCM);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&16_384i16.to_le_bytes());
        let riff_size = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&riff_size.to_le_bytes());
        let pcm = parse(&out).unwrap();
        assert_eq!(pcm.samples.len(), 1);
        assert!((pcm.samples[0] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn skips_unknown_chunks_with_padding() {
        // LIST chunk with odd size (5 bytes -> padded to 6) before data
        let mut out = tag(1, 1, 8_000, 16, &[0i16.to_le_bytes()[0], 0, 10, 0]);
        // insert LIST chunk right after WAVE header (offset 12)
        let mut patched = Vec::new();
        patched.extend_from_slice(&out[0..12]);
        patched.extend_from_slice(b"LIST");
        patched.extend_from_slice(&5u32.to_le_bytes());
        patched.extend_from_slice(b"hello");
        patched.push(0); // pad byte
        patched.extend_from_slice(&out[12..]);
        let riff_size = (patched.len() - 8) as u32;
        patched[4..8].copy_from_slice(&riff_size.to_le_bytes());
        out = patched;
        let pcm = parse(&out).unwrap();
        assert_eq!(pcm.samples.len(), 2);
        assert!((pcm.samples[1] - 10.0 / 32_768.0).abs() < 1e-7);
    }

    #[test]
    fn rejects_broken_inputs() {
        assert!(parse(b"").is_err());
        assert!(parse(b"not a wav file at all").is_err());
        assert!(parse(b"RIFF\x00\x00\x00\x00WAVE").is_err()); // no chunks
        // compressed format tag (ADPCM = 2)
        assert!(parse(&tag(2, 1, 8_000, 4, &[0u8; 8])).is_err());
        // unsupported bit depth
        assert!(parse(&tag(1, 1, 8_000, 12, &[0u8; 8])).is_err());
        // zero channels
        assert!(parse(&tag(1, 0, 8_000, 16, &[0u8; 8])).is_err());
        // empty data
        let wav = tag(1, 1, 8_000, 16, &[]);
        assert!(parse(&wav).is_err());
        // truncated file: data size claims more than present -> decodes what is there
        let mut wav = tag(1, 1, 8_000, 16, &[0i16.to_le_bytes()[0], 0, 1, 0]);
        wav.truncate(wav.len() - 1); // cut the last byte -> partial second sample
        assert!(parse(&wav).is_ok());
    }

    #[test]
    fn truncates_long_files() {
        let frames = 8_000 * 61; // 61 seconds at 8 kHz
        let data = vec![0u8; frames * 2];
        let wav = tag(1, 1, 8_000, 16, &data);
        let pcm = parse(&wav).unwrap();
        assert_eq!(pcm.samples.len(), 8_000 * 60);
    }
}
