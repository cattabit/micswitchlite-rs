//! Software rasterizer for the overlay icon: no GDI drawing, no image assets.
//!
//! Produces premultiplied BGRA pixels (top-down) for `UpdateLayeredWindow`.
//! Shapes are signed-distance functions with 1 px analytic anti-aliasing.

pub const DEFAULT_SIZE: u32 = 120;
pub const MIN_SIZE: u32 = 24;
pub const MAX_SIZE: u32 = 300;

const BG: [f32; 3] = [0.10, 0.11, 0.14];
const BG_ALPHA: f32 = 0.82;
const RING: [f32; 3] = [1.0, 1.0, 1.0];
const RING_ALPHA: f32 = 0.22;
const GLYPH: [f32; 3] = [0.96, 0.97, 0.99];
const GLYPH_ALPHA: f32 = 1.0;
const SLASH: [f32; 3] = [0.93, 0.33, 0.33];
const SLASH_ALPHA: f32 = 1.0;
const DOT: [f32; 3] = [0.36, 0.86, 0.50];
const DOT_ALPHA: f32 = 1.0;
const GRIP: [f32; 3] = [1.0, 1.0, 1.0];
const GRIP_ALPHA: f32 = 0.45;

fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r
}

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Coverage of a shape with signed distance `d` (negative inside), in pixels.
fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Distance to a circular arc of radius `r` around `center` between angles
/// `angles.0..=angles.1` (radians, screen coordinates: 0 = right, positive =
/// down) with a stroke half-width `half_thick`.
fn sd_arc(p: (f32, f32), center: (f32, f32), r: f32, half_thick: f32, angles: (f32, f32)) -> f32 {
    let dx = p.0 - center.0;
    let dy = p.1 - center.1;
    let dist = (dx * dx + dy * dy).sqrt();
    let ang = dy.atan2(dx);
    if ang >= angles.0 && ang <= angles.1 {
        (dist - r).abs() - half_thick
    } else {
        let p0x = center.0 + r * angles.0.cos();
        let p0y = center.1 + r * angles.0.sin();
        let p1x = center.0 + r * angles.1.cos();
        let p1y = center.1 + r * angles.1.sin();
        let d0 = ((p.0 - p0x).powi(2) + (p.1 - p0y).powi(2)).sqrt();
        let d1 = ((p.0 - p1x).powi(2) + (p.1 - p1y).powi(2)).sqrt();
        d0.min(d1) - half_thick
    }
}

/// Renders the overlay icon into `size * size * 4` premultiplied BGRA bytes.
///
/// * `muted` - draw the red slash (microphone muted);
/// * `blink_on` - phase of the activity dot; the dot is shown only when
///   unmuted and `blink_on` is true;
/// * `show_grip` - draw the bottom-right resize hint arc (hidden when the
///   overlay is locked).
pub fn render(size: u32, muted: bool, blink_on: bool, show_grip: bool) -> Vec<u8> {
    let size = size.clamp(MIN_SIZE, MAX_SIZE);
    let s = size as f32;
    let cx = s / 2.0;
    let cy = s / 2.0;
    let mut out = Vec::with_capacity((size * size * 4) as usize);

    for y in 0..size {
        let py = y as f32 + 0.5;
        for x in 0..size {
            let px = x as f32 + 0.5;
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut a = 0.0f32;
            let mut blend = |color: [f32; 3], alpha: f32| {
                if alpha <= 0.0 {
                    return;
                }
                let inv = 1.0 - alpha;
                r = color[0] * alpha + r * inv;
                g = color[1] * alpha + g * inv;
                b = color[2] * alpha + b * inv;
                a = alpha + a * inv;
            };

            let dx = px - cx;
            let dy = py - cy;
            let dist_bg = (dx * dx + dy * dy).sqrt();

            // Backing disc + subtle ring.
            let bg_radius = s / 2.0 - 0.5;
            blend(BG, coverage(dist_bg - bg_radius) * BG_ALPHA);
            let ring_half = 0.018 * s;
            let ring_radius = bg_radius - ring_half - 0.5;
            blend(
                RING,
                coverage((dist_bg - ring_radius).abs() - ring_half) * RING_ALPHA,
            );

            // Microphone glyph: capsule body, lower-half arc stand, stem, base.
            let body = sd_rounded_box(px, py, cx, cy - 0.10 * s, 0.105 * s, 0.19 * s, 0.105 * s);

            let arc_cx = cx;
            let arc_cy = cy - 0.02 * s;
            let arc_r = 0.21 * s;
            let stroke_half = 0.032 * s;
            let adx = px - arc_cx;
            let ady = py - arc_cy;
            let adist = (adx * adx + ady * ady).sqrt();
            let arc = if ady >= 0.0 {
                (adist - arc_r).abs() - stroke_half
            } else {
                let e1 = ((adx + arc_r).powi(2) + ady * ady).sqrt();
                let e2 = ((adx - arc_r).powi(2) + ady * ady).sqrt();
                e1.min(e2) - stroke_half
            };
            let stem = sd_segment(px, py, cx, cy + 0.19 * s, cx, cy + 0.25 * s) - stroke_half;
            let base = sd_segment(
                px,
                py,
                cx - 0.13 * s,
                cy + 0.25 * s,
                cx + 0.13 * s,
                cy + 0.25 * s,
            ) - stroke_half;
            let glyph = body.min(arc).min(stem).min(base);
            blend(GLYPH, coverage(glyph) * GLYPH_ALPHA);

            // Muted slash.
            if muted {
                let slash = sd_segment(
                    px,
                    py,
                    cx - 0.27 * s,
                    cy - 0.27 * s,
                    cx + 0.27 * s,
                    cy + 0.27 * s,
                ) - 0.035 * s;
                blend(SLASH, coverage(slash) * SLASH_ALPHA);
            }

            // Live activity dot (blinking).
            if !muted && blink_on {
                let dot = sd_circle(px, py, cx + 0.27 * s, cy - 0.27 * s, 0.075 * s);
                blend(DOT, coverage(dot) * DOT_ALPHA);
            }

            // Resize hint: a short arc in the bottom-right quadrant.
            if show_grip {
                let grip = sd_arc((px, py), (cx, cy), 0.40 * s, 0.018 * s, (0.35, 1.15));
                blend(GRIP, coverage(grip) * GRIP_ALPHA);
            }

            // Premultiplied BGRA.
            out.push((b * 255.0).round().clamp(0.0, 255.0) as u8);
            out.push((g * 255.0).round().clamp(0.0, 255.0) as u8);
            out.push((r * 255.0).round().clamp(0.0, 255.0) as u8);
            out.push((a * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(buf: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    #[test]
    fn buffer_has_expected_size_for_every_stage_size() {
        for size in [MIN_SIZE, 64, DEFAULT_SIZE, MAX_SIZE] {
            let buf = render(size, false, true, false);
            assert_eq!(buf.len(), (size * size * 4) as usize);
        }
        // out-of-range sizes are clamped
        assert_eq!(
            render(1, false, true, false).len(),
            (MIN_SIZE * MIN_SIZE * 4) as usize
        );
        assert_eq!(
            render(9999, false, true, false).len(),
            (MAX_SIZE * MAX_SIZE * 4) as usize
        );
    }

    #[test]
    fn corners_are_fully_transparent_and_center_is_opaque_background() {
        let size = 64;
        let buf = render(size, false, true, false);
        for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63)] {
            assert_eq!(
                pixel(&buf, size, x, y)[3],
                0,
                "corner ({x},{y}) must be clear"
            );
        }
        // background disc near the edge but inside (sample at left-middle, away from glyph)
        let p = pixel(&buf, size, 2, 32);
        assert!(
            p[3] > 150,
            "inside disc must be visible, got alpha {}",
            p[3]
        );
    }

    #[test]
    fn premultiplied_alpha_invariant_holds_for_all_pixels() {
        for (size, muted, blink) in [(48, false, true), (48, true, false), (120, false, false)] {
            let buf = render(size, muted, blink, false);
            for chunk in buf.chunks_exact(4) {
                let a = chunk[3] as u16;
                assert!(chunk[0] as u16 <= a + 1, "b={} a={a}", chunk[0]);
                assert!(chunk[1] as u16 <= a + 1, "g={} a={a}", chunk[1]);
                assert!(chunk[2] as u16 <= a + 1, "r={} a={a}", chunk[2]);
            }
        }
    }

    #[test]
    fn muted_state_adds_red_slash() {
        let size = 96;
        let live = render(size, false, true, false);
        let muted = render(size, true, false, false);
        let is_red = |c: &[u8]| c[2] as i32 > c[0] as i32 + 40 && c[3] > 200;
        let muted_red = muted.chunks_exact(4).filter(|c| is_red(c)).count();
        let live_red = live.chunks_exact(4).filter(|c| is_red(c)).count();
        assert!(muted_red > 50, "expected red slash pixels, got {muted_red}");
        assert_eq!(live_red, 0, "live frame should have no red slash");
        assert_ne!(live, muted);
    }

    #[test]
    fn blink_toggles_live_dot() {
        let size = 96;
        let dot_x = (96.0 * 0.77) as u32; // cx + 0.27*s = 0.77*s
        let dot_y = (96.0 * 0.23) as u32; // cy - 0.27*s = 0.23*s
        let on = render(size, false, true, false);
        let off = render(size, false, false, false);
        let p_on = pixel(&on, size, dot_x, dot_y);
        let p_off = pixel(&off, size, dot_x, dot_y);
        // green channel dominates at the dot only when blink is on
        assert!(
            p_on[1] > p_on[2] + 30,
            "dot should be green when on, got {p_on:?}"
        );
        assert!(
            p_off[1] <= p_off[2] + 30,
            "dot should be absent when off, got {p_off:?}"
        );
        // muted state never shows the dot (even with blink_on)
        let muted_blink = render(size, true, true, false);
        let pm = pixel(&muted_blink, size, dot_x, dot_y);
        assert!(pm[1] <= pm[2] + 30, "no dot while muted, got {pm:?}");
    }

    #[test]
    fn glyph_is_drawn_white_at_the_capsule_center() {
        let size = 96;
        let buf = render(size, false, false, false);
        // capsule center: (cx, cy - 0.10*s)
        let p = pixel(&buf, size, 48, (48.0 - 9.6) as u32);
        assert!(p[3] > 240, "capsule interior must be opaque: {p:?}");
        assert!(
            p[0] > 200 && p[1] > 200 && p[2] > 200,
            "glyph is near-white: {p:?}"
        );
    }

    #[test]
    fn grip_arc_is_drawn_only_when_requested() {
        let size = 96;
        let with_grip = render(size, false, false, true);
        let without_grip = render(size, false, false, false);
        assert_ne!(with_grip, without_grip);
        // sample a point on the grip arc: centre + 0.40*s at 40 degrees
        let ang: f32 = 40f32.to_radians();
        let x = (48.0 + 96.0 * 0.40 * ang.cos()) as u32;
        let y = (48.0 + 96.0 * 0.40 * ang.sin()) as u32;
        let p_with = pixel(&with_grip, size, x, y);
        let p_without = pixel(&without_grip, size, x, y);
        assert!(
            p_with[3] > p_without[3] + 15,
            "grip point should be more opaque with grip: {p_with:?} vs {p_without:?}"
        );
    }

    #[test]
    fn render_is_deterministic() {
        assert_eq!(render(64, true, true, false), render(64, true, true, false));
        assert_eq!(
            render(64, false, false, false),
            render(64, false, false, false)
        );
    }
}
