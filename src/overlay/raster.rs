//! Software rasterizer for the overlay icon: no GDI drawing, no image assets.
//!
//! Produces premultiplied BGRA pixels (top-down) for `UpdateLayeredWindow`.
//! Shapes are signed-distance functions with 1 px analytic anti-aliasing.

pub const DEFAULT_SIZE: u32 = 80;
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

/// Which volume the HUD is showing (drawn as a small pictogram under the bar).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HudKind {
    /// System / output volume (speaker pictogram).
    Output,
    /// Microphone input volume (microphone pictogram).
    Mic,
}

/// Signed distance to a filled triangle (negative inside).
fn sd_triangle(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let cross = |u: (f32, f32), v: (f32, f32)| u.0 * v.1 - u.1 * v.0;
    let edge = |a: (f32, f32), b: (f32, f32)| cross((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let c1 = edge(a, b);
    let c2 = edge(b, c);
    let c3 = edge(c, a);
    let d = sd_segment(p.0, p.1, a.0, a.1, b.0, b.1)
        .min(sd_segment(p.0, p.1, b.0, b.1, c.0, c.1))
        .min(sd_segment(p.0, p.1, c.0, c.1, a.0, a.1));
    let inside = (c1 >= 0.0 && c2 >= 0.0 && c3 >= 0.0) || (c1 <= 0.0 && c2 <= 0.0 && c3 <= 0.0);
    if inside { -d } else { d }
}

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
            let body = sd_rounded_box(px, py, cx, cy - 0.11 * s, 0.118 * s, 0.215 * s, 0.118 * s);

            let arc_cx = cx;
            let arc_cy = cy - 0.025 * s;
            let arc_r = 0.24 * s;
            let stroke_half = 0.038 * s;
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
            let stem = sd_segment(px, py, cx, cy + 0.215 * s, cx, cy + 0.285 * s) - stroke_half;
            let base = sd_segment(
                px,
                py,
                cx - 0.155 * s,
                cy + 0.285 * s,
                cx + 0.155 * s,
                cy + 0.285 * s,
            ) - stroke_half;
            let glyph = body.min(arc).min(stem).min(base);
            blend(GLYPH, coverage(glyph) * GLYPH_ALPHA);

            // Muted slash.
            if muted {
                let slash = sd_segment(
                    px,
                    py,
                    cx - 0.30 * s,
                    cy - 0.30 * s,
                    cx + 0.30 * s,
                    cy + 0.30 * s,
                ) - 0.060 * s;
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

/// Scales a premultiplied BGRA buffer by a constant opacity (`0..=255`).
///
/// Fading/opacity is applied to the pixels themselves instead of relying on
/// `BLENDFUNCTION::SourceConstantAlpha` together with `AC_SRC_ALPHA`: on some
/// systems that combination ignores the per-pixel alpha channel and shows the
/// bitmap's transparent corners as an opaque black square during a fade.
pub fn scale_premultiplied(src: &[u8], opacity: u8, dst: &mut [u8]) {
    debug_assert_eq!(src.len(), dst.len());
    if opacity == 255 {
        dst.copy_from_slice(src);
        return;
    }
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        for i in 0..4 {
            d[i] = ((s[i] as u32 * opacity as u32 + 127) / 255) as u8;
        }
    }
}

/// Seven-segment digit bitmask (a=1, b=2, c=4, d=8, e=16, f=32, g=64).
fn digit_segments(digit: u8) -> u8 {
    match digit {
        0 => 63,
        1 => 6,
        2 => 91,
        3 => 79,
        4 => 102,
        5 => 109,
        6 => 125,
        7 => 7,
        8 => 127,
        9 => 111,
        _ => 0,
    }
}

fn digit_distance(p: (f32, f32), rect: (f32, f32, f32, f32), t: f32, mask: u8) -> f32 {
    let (px, py) = p;
    let (x0, x1, y0, y1) = rect;
    let xl = x0 + t;
    let xr = x1 - t;
    let yt = y0 + t;
    let yb = y1 - t;
    let ym = (y0 + y1) * 0.5;
    let mut d = f32::MAX;
    let mut seg = |ax: f32, ay: f32, bx: f32, by: f32| {
        d = d.min(sd_segment(px, py, ax, ay, bx, by) - t * 0.55);
    };
    if mask & 1 != 0 {
        seg(xl, yt, xr, yt);
    }
    if mask & 2 != 0 {
        seg(xr, yt, xr, ym);
    }
    if mask & 4 != 0 {
        seg(xr, ym, xr, yb);
    }
    if mask & 8 != 0 {
        seg(xl, yb, xr, yb);
    }
    if mask & 16 != 0 {
        seg(xl, ym, xl, yb);
    }
    if mask & 32 != 0 {
        seg(xl, yt, xl, ym);
    }
    if mask & 64 != 0 {
        seg(xl, ym, xr, ym);
    }
    d
}

/// Renders the volume HUD: percentage digits (7-segment), a level bar, a red
/// slash on the bar while muted, and a small pictogram under the bar showing
/// whether output (speaker) or microphone volume is being changed. Same
/// premultiplied BGRA layout as `render`.
pub fn render_hud(size: u32, percent: u8, muted: bool, kind: HudKind) -> Vec<u8> {
    let size = size.clamp(MIN_SIZE, MAX_SIZE);
    let s = size as f32;
    let cx = s / 2.0;
    let cy = s / 2.0;
    let percent = percent.min(100);
    let text = percent.to_string();
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len() as f32;

    // Digit geometry.
    let h = 0.24 * s;
    let w = h * 0.56;
    let t = (h * 0.10).max(1.0);
    let gap = w * 0.32;
    let pct_w = w * 0.80;
    let total_w = n * w + n * gap + pct_w;
    let start_x = cx - total_w / 2.0;
    let y0 = 0.115 * s;
    let y1 = y0 + h;
    // Bar geometry.
    let bar_cy = 0.535 * s;
    let bar_hx = 0.29 * s;
    let bar_hy = 0.040 * s;
    let inset = 0.012 * s;
    let frac = percent as f32 / 100.0;
    // Source pictogram geometry (under the bar).
    let glyph_cy = 0.775 * s;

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
            let bg_radius = s / 2.0 - 0.5;
            blend(BG, coverage(dist_bg - bg_radius) * BG_ALPHA);
            let ring_half = 0.018 * s;
            let ring_radius = bg_radius - ring_half - 0.5;
            blend(
                RING,
                coverage((dist_bg - ring_radius).abs() - ring_half) * RING_ALPHA,
            );

            // Digits + percent sign.
            let label_color = if muted { SLASH } else { GLYPH };
            let mut label_d = f32::MAX;
            let mut cursor = start_x;
            for ch in &chars {
                let digit = ch.to_digit(10).unwrap_or(0) as u8;
                label_d = label_d.min(digit_distance(
                    (px, py),
                    (cursor, cursor + w, y0, y1),
                    t,
                    digit_segments(digit),
                ));
                cursor += w + gap;
            }
            let px0 = cursor;
            let px1 = cursor + pct_w;
            let dot_r = t * 1.15;
            let d1 = sd_circle(px, py, px0 + pct_w * 0.28, y0 + h * 0.24, dot_r);
            let d2 = sd_circle(px, py, px0 + pct_w * 0.72, y1 - h * 0.24, dot_r);
            let diag = sd_segment(
                px,
                py,
                px1 - pct_w * 0.12,
                y0 + h * 0.12,
                px0 + pct_w * 0.12,
                y1 - h * 0.12,
            ) - t * 0.55;
            label_d = label_d.min(d1).min(d2).min(diag);
            blend(label_color, coverage(label_d) * GLYPH_ALPHA);

            // Volume bar track.
            let track = sd_rounded_box(px, py, cx, bar_cy, bar_hx, bar_hy, bar_hy);
            blend(RING, coverage(track) * 0.26);

            // Fill (muted: no fill, red slash instead).
            if muted {
                let slash = sd_segment(
                    px,
                    py,
                    cx - 0.24 * s,
                    bar_cy - 0.060 * s,
                    cx + 0.24 * s,
                    bar_cy + 0.060 * s,
                ) - 0.016 * s;
                blend(SLASH, coverage(slash) * SLASH_ALPHA);
            } else if frac > 0.0 {
                let inner_hx = bar_hx - inset;
                let inner_hy = bar_hy - inset;
                let fill_hx = (inner_hx * frac).max(inner_hy);
                let fill_cx = (cx - inner_hx + fill_hx).min(cx + inner_hx - fill_hx);
                let rd = fill_hx.min(inner_hy);
                let fill = sd_rounded_box(px, py, fill_cx, bar_cy, fill_hx, inner_hy, rd);
                blend(GLYPH, coverage(fill) * GLYPH_ALPHA);
            }

            // Source pictogram: speaker (output) or microphone (input).
            let glyph_d = match kind {
                HudKind::Output => {
                    let box_d = sd_rounded_box(
                        px,
                        py,
                        cx - 0.095 * s,
                        glyph_cy,
                        0.030 * s,
                        0.034 * s,
                        0.010 * s,
                    );
                    let (x0, x1) = (cx - 0.068 * s, cx + 0.015 * s);
                    let top = sd_triangle(
                        (px, py),
                        (x0, glyph_cy - 0.032 * s),
                        (x0, glyph_cy + 0.032 * s),
                        (x1, glyph_cy - 0.070 * s),
                    );
                    let bot = sd_triangle(
                        (px, py),
                        (x0, glyph_cy + 0.032 * s),
                        (x1, glyph_cy + 0.070 * s),
                        (x1, glyph_cy - 0.070 * s),
                    );
                    let wave_cx = cx + 0.030 * s;
                    let w1 = sd_arc(
                        (px, py),
                        (wave_cx, glyph_cy),
                        0.046 * s,
                        0.010 * s,
                        (-0.9, 0.9),
                    );
                    let w2 = sd_arc(
                        (px, py),
                        (wave_cx, glyph_cy),
                        0.076 * s,
                        0.010 * s,
                        (-0.9, 0.9),
                    );
                    box_d.min(top).min(bot).min(w1).min(w2)
                }
                HudKind::Mic => {
                    let body = sd_rounded_box(
                        px,
                        py,
                        cx,
                        glyph_cy - 0.026 * s,
                        0.040 * s,
                        0.066 * s,
                        0.040 * s,
                    );
                    let arc = sd_arc(
                        (px, py),
                        (cx, glyph_cy - 0.006 * s),
                        0.078 * s,
                        0.014 * s,
                        (0.10, std::f32::consts::PI - 0.10),
                    );
                    let stem =
                        sd_segment(px, py, cx, glyph_cy + 0.066 * s, cx, glyph_cy + 0.092 * s)
                            - 0.014 * s;
                    let base = sd_segment(
                        px,
                        py,
                        cx - 0.046 * s,
                        glyph_cy + 0.092 * s,
                        cx + 0.046 * s,
                        glyph_cy + 0.092 * s,
                    ) - 0.014 * s;
                    body.min(arc).min(stem).min(base)
                }
            };
            blend(RING, coverage(glyph_d) * 0.85);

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

    #[test]
    fn hud_renders_digits_bar_and_stays_deterministic() {
        for size in [MIN_SIZE, 64, DEFAULT_SIZE, MAX_SIZE] {
            let buf = render_hud(size, 65, false, HudKind::Output);
            assert_eq!(buf.len(), (size * size * 4) as usize);
        }
        assert_eq!(
            render_hud(64, 40, false, HudKind::Output),
            render_hud(64, 40, false, HudKind::Output)
        );
        assert_ne!(
            render_hud(64, 40, false, HudKind::Output),
            render_hud(64, 70, false, HudKind::Output)
        );
        assert_ne!(
            render_hud(64, 40, false, HudKind::Output),
            render_hud(64, 40, true, HudKind::Output)
        );
        assert_ne!(
            render_hud(64, 40, false, HudKind::Output),
            render_hud(64, 40, false, HudKind::Mic),
            "output and mic HUDs differ by the pictogram"
        );
        assert_ne!(
            render_hud(64, 40, false, HudKind::Output),
            render(64, false, false, false)
        );
        let buf = render_hud(64, 100, false, HudKind::Output);
        for chunk in buf.chunks_exact(4) {
            let a = chunk[3] as u16;
            assert!(chunk[0] as u16 <= a + 1, "premultiplied b");
            assert!(chunk[1] as u16 <= a + 1, "premultiplied g");
            assert!(chunk[2] as u16 <= a + 1, "premultiplied r");
        }
    }

    #[test]
    fn hud_bar_fills_proportionally_and_muted_shows_red() {
        let size = 120;
        let row = (0.535 * size as f32) as u32;
        let bright = |buf: &[u8], from_x: u32, to_x: u32| -> usize {
            (from_x..to_x)
                .filter(|&x| {
                    let p = pixel(buf, size, x, row);
                    p[3] > 200 && p[0] > 180 && p[1] > 180
                })
                .count()
        };
        let full = render_hud(size, 100, false, HudKind::Output);
        let low = render_hud(size, 20, false, HudKind::Output);
        assert!(
            bright(&full, 20, 50) > 10,
            "100% fills the left half of the bar"
        );
        assert!(
            bright(&full, 70, 100) > 10,
            "100% fills the right half of the bar"
        );
        assert_eq!(bright(&low, 70, 100), 0, "20% must not reach the right end");
        let muted = render_hud(size, 100, true, HudKind::Output);
        let is_red = |c: &[u8]| c[2] as i32 > c[0] as i32 + 40 && c[3] > 150;
        let reds = muted.chunks_exact(4).filter(|c| is_red(c)).count();
        assert!(reds > 30, "muted HUD shows red digits/slash, got {reds}");
        assert_eq!(full.chunks_exact(4).filter(|c| is_red(c)).count(), 0);
    }

    #[test]
    fn scale_premultiplied_fades_all_channels() {
        let src = [0u8, 0, 0, 0, 200, 100, 50, 255];
        let mut dst = [9u8; 8];
        scale_premultiplied(&src, 255, &mut dst);
        assert_eq!(dst, src);
        scale_premultiplied(&src, 0, &mut dst);
        assert_eq!(dst, [0u8; 8]);
        scale_premultiplied(&src, 128, &mut dst);
        assert_eq!(
            &dst[0..4],
            &[0, 0, 0, 0],
            "transparent pixel must stay transparent"
        );
        assert!(dst[4] >= 99 && dst[4] <= 101, "blue: {}", dst[4]);
        assert!(dst[5] >= 49 && dst[5] <= 51, "green: {}", dst[5]);
        assert!(dst[6] >= 24 && dst[6] <= 26, "red: {}", dst[6]);
        assert!(dst[7] >= 127 && dst[7] <= 129, "alpha: {}", dst[7]);
    }
}
