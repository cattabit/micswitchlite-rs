//! Generates the Windows `.ico` asset from the same rasterizer that draws the
//! tray icon (32-bit BMP entries with straight alpha, sizes 16..256).

use crate::overlay::raster;

pub const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// Builds a complete multi-size `.ico` image.
pub fn build_ico(sizes: &[u32], muted: bool) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&size| bmp_entry(size.clamp(16, 256), muted))
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (&size, image) in sizes.iter().zip(&images) {
        let size = size.clamp(16, 256);
        let dim = if size >= 256 { 0u8 } else { size as u8 };
        out.push(dim); // width (0 = 256)
        out.push(dim); // height
        out.push(0); // palette colors
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(image.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    for image in &images {
        out.extend_from_slice(image);
    }
    out
}

/// One icon image: BITMAPINFOHEADER + bottom-up 32-bit XOR bitmap (straight
/// alpha) + empty AND mask.
fn bmp_entry(size: u32, muted: bool) -> Vec<u8> {
    let pixels = raster::render(size, muted, false, false); // premultiplied BGRA, top-down
    let width = size as usize;
    let row_bytes = width * 4;
    let mask_row = width.div_ceil(32) * 4;
    let xor_size = row_bytes * width;
    let and_size = mask_row * width;
    let mut out = Vec::with_capacity(40 + xor_size + and_size);
    // BITMAPINFOHEADER
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // XOR + AND
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // resolution + palette counts
    // XOR bitmap, bottom-up, straight alpha
    for y in (0..width).rev() {
        let row = &pixels[y * row_bytes..(y + 1) * row_bytes];
        for px in row.chunks_exact(4) {
            let alpha = px[3] as u32;
            let (b, g, r) = if alpha == 0 {
                (0u8, 0u8, 0u8)
            } else if alpha >= 255 {
                (px[0], px[1], px[2])
            } else {
                let unpre = |c: u8| ((c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
                (unpre(px[0]), unpre(px[1]), unpre(px[2]))
            };
            out.push(b);
            out.push(g);
            out.push(r);
            out.push(px[3]);
        }
    }
    // AND mask: zeros — transparency comes from the alpha channel.
    out.extend(std::iter::repeat_n(0u8, and_size));
    out
}

/// Writes the default multi-size icon to `path`.
pub fn write_ico(path: &str, muted: bool) -> Result<usize, String> {
    let bytes = build_ico(&ICON_SIZES, muted);
    std::fs::write(path, &bytes).map_err(|e| format!("cannot write {path}: {e}"))?;
    Ok(bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }
    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn header_and_entries_are_consistent() {
        let sizes = [16u32, 32, 256];
        let ico = build_ico(&sizes, false);
        assert_eq!(u16_at(&ico, 0), 0);
        assert_eq!(u16_at(&ico, 2), 1);
        assert_eq!(u16_at(&ico, 4), 3);
        let mut expected_offset = 6 + 16 * sizes.len();
        for (i, size) in sizes.iter().enumerate() {
            let entry = 6 + i * 16;
            let dim = if *size == 256 { 0 } else { *size as u8 };
            assert_eq!(ico[entry], dim);
            assert_eq!(ico[entry + 1], dim);
            assert_eq!(u16_at(&ico, entry + 4), 1);
            assert_eq!(u16_at(&ico, entry + 6), 32);
            let image_len = u32_at(&ico, entry + 8) as usize;
            let image_off = u32_at(&ico, entry + 12) as usize;
            assert_eq!(image_off, expected_offset);
            let width = *size as usize;
            let mask_row = width.div_ceil(32) * 4;
            assert_eq!(image_len, 40 + width * width * 4 + mask_row * width);
            expected_offset += image_len;
        }
        assert_eq!(ico.len(), expected_offset);
    }

    #[test]
    fn pixel_data_is_straight_alpha_and_opaque_center() {
        let ico = build_ico(&[32], true);
        let image_off = u32_at(&ico, 6 + 12) as usize;
        let xor_off = image_off + 40;
        // determine a fully opaque pixel exists and no pixel has RGB > alpha
        let width = 32usize;
        let mut opaque = 0usize;
        let mut semi_transparent_bright = 0usize;
        for i in 0..width * width {
            let p = xor_off + i * 4;
            let (b, g, r, a) = (
                ico[p] as u32,
                ico[p + 1] as u32,
                ico[p + 2] as u32,
                ico[p + 3] as u32,
            );
            // Straight alpha: edge pixels may have colour channels above alpha
            // (premultiplied data could never do that).
            if a > 0 && a < 255 && b.max(g).max(r) > a {
                semi_transparent_bright += 1;
            }
            if a == 255 {
                opaque += 1;
            }
        }
        assert!(opaque > 100, "expected opaque glyph pixels, got {opaque}");
        assert!(
            semi_transparent_bright > 0,
            "antialiased edge pixels should be un-premultiplied"
        );
    }

    #[test]
    fn muted_icon_differs_from_live() {
        let live = build_ico(&[32], false);
        let muted = build_ico(&[32], true);
        assert_ne!(live, muted);
    }
}
