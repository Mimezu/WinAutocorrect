//! The tray icon, drawn in code at any size (WowHelper's `icon.rs` shape, Mosaic's palette):
//! a rounded square and a bold check mark. One look per state, told apart at 16 px: on (a solid
//! purple square, white check), off (near-black, grey check), paused (near-black, purple check),
//! incognito (purple square, hollow white check), problem (near-black, grey check, red dot).
//! Pure parts (tested): the rendering.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    On,
    Off,
    Paused,
    Incognito,
    Problem,
}

const BG: [f32; 3] = [0x16 as f32, 0x16 as f32, 0x16 as f32];
const ACCENT: [f32; 3] = [0x8b as f32, 0x6f as f32, 0xd4 as f32];
const GREY: [f32; 3] = [0x70 as f32, 0x70 as f32, 0x70 as f32];
const RED: [f32; 3] = [0xe0 as f32, 0x55 as f32, 0x55 as f32];
const WHITE: [f32; 3] = [0xff as f32, 0xff as f32, 0xff as f32];

/// (x0, y0, x1, y1, radius) on a 256 grid.
type RRect = (f32, f32, f32, f32, f32);
const SQUIRCLE: RRect = (8.0, 8.0, 248.0, 248.0, 56.0);
/// The check mark: two strokes, on the 256 grid.
const CHECK: [((f32, f32), (f32, f32)); 2] = [((62.0, 134.0), (112.0, 184.0)), ((112.0, 184.0), (198.0, 82.0))];
const STROKE: f32 = 17.0;
const DOT: (f32, f32, f32) = (196.0, 196.0, 34.0);

/// Signed distance to a rounded rectangle (negative inside).
fn sd_rrect(p: (f32, f32), r: RRect) -> f32 {
    let (x0, y0, x1, y1, rad) = r;
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (hx, hy) = ((x1 - x0) / 2.0 - rad, (y1 - y0) / 2.0 - rad);
    let (qx, qy) = ((p.0 - cx).abs() - hx, (p.1 - cy).abs() - hy);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - rad
}

/// Distance from a point to a segment.
fn d_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let (apx, apy) = (p.0 - a.0, p.1 - a.1);
    let t = ((apx * abx + apy * aby) / (abx * abx + aby * aby)).clamp(0.0, 1.0);
    let (qx, qy) = (a.0 + t * abx - p.0, a.1 + t * aby - p.1);
    (qx * qx + qy * qy).sqrt()
}

/// Signed distance to the check mark's stroke (negative inside the stroke).
fn sd_check(p: (f32, f32)) -> f32 {
    CHECK.iter().map(|(a, b)| d_segment(p, *a, *b)).fold(f32::MAX, f32::min) - STROKE
}

/// Straight (not premultiplied) RGBA, top-down, `size` x `size`.
pub fn render_rgba(size: usize, look: Look) -> Vec<u8> {
    // (square, check, hollow check, red dot)
    let (bg, colour, hollow, dot) = match look {
        Look::On => (ACCENT, WHITE, false, false),
        Look::Off => (BG, GREY, false, false),
        Look::Paused => (BG, ACCENT, false, false),
        Look::Incognito => (ACCENT, WHITE, true, false),
        Look::Problem => (BG, GREY, false, true),
    };
    let scale = 256.0 / size as f32;
    const SS: usize = 4;
    let mut out = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let p = ((x as f32 + (sx as f32 + 0.5) / SS as f32) * scale, (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale);
                    if sd_rrect(p, SQUIRCLE) > 0.0 {
                        continue;
                    }
                    let mut c = bg;
                    let d = sd_check(p);
                    let in_check = if hollow { d < 0.0 && d > -STROKE * 0.55 } else { d < 0.0 };
                    if in_check {
                        c = colour;
                    }
                    if dot {
                        let (dx, dy) = (p.0 - DOT.0, p.1 - DOT.1);
                        if (dx * dx + dy * dy).sqrt() < DOT.2 {
                            c = RED;
                        }
                    }
                    for j in 0..3 {
                        acc[j] += c[j];
                    }
                    acc[3] += 1.0;
                }
            }
            let n = (SS * SS) as f32;
            let i = (y * size + x) * 4;
            let al = acc[3] / n;
            for j in 0..3 {
                out[i + j] = if al > 0.0 { (acc[j] / n / al).round().clamp(0.0, 255.0) as u8 } else { 0 };
            }
            out[i + 3] = (al * 255.0).round() as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &[u8], size: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * size + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    }

    #[test]
    fn on_is_a_purple_square_off_is_dark() {
        let s = 64;
        let on = render_rgba(s, Look::On);
        assert_eq!(px(&on, s, 0, 0)[3], 0, "corner transparent");
        assert_eq!(px(&on, s, 8, 8), [0x8b, 0x6f, 0xd4, 255], "on: the square is the accent");
        // the elbow of the check (112,184 on the 256 grid)
        assert_eq!(px(&on, s, 28, 46), [0xff, 0xff, 0xff, 255], "on: a white check");
        let off = render_rgba(s, Look::Off);
        assert_eq!(px(&off, s, 8, 8), [0x16, 0x16, 0x16, 255], "off: a near-black square");
        assert_eq!(px(&off, s, 28, 46), [0x70, 0x70, 0x70, 255], "off: a grey check");
        let paused = render_rgba(s, Look::Paused);
        assert_eq!(px(&paused, s, 8, 8), [0x16, 0x16, 0x16, 255]);
        assert_eq!(px(&paused, s, 28, 46), [0x8b, 0x6f, 0xd4, 255], "paused: a purple check on dark");
        let problem = render_rgba(s, Look::Problem);
        assert_eq!(px(&problem, s, 49, 49), [0xe0, 0x55, 0x55, 255], "the red dot");
        let hollow = render_rgba(s, Look::Incognito);
        assert_eq!(px(&hollow, s, 28, 46), [0x8b, 0x6f, 0xd4, 255], "incognito: the stroke's middle shows the square");
        assert_ne!(render_rgba(16, Look::On).len(), 0);
    }
}
