use crate::annotations;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use image::{Rgba, RgbaImage};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientPreset {
    Ocean,
    Sunset,
    Mint,
    Slate,
}

impl GradientPreset {
    pub fn colors(self) -> ([u8; 3], [u8; 3]) {
        match self {
            Self::Ocean => ([56, 189, 248], [99, 102, 241]),
            Self::Sunset => ([251, 146, 60], [236, 72, 153]),
            Self::Mint => ([52, 211, 153], [14, 165, 233]),
            Self::Slate => ([51, 65, 85], [15, 23, 42]),
        }
    }
}

/// Apply Shottr/CleanShot-style gradient padding, rounded corners, and soft drop shadow.
pub fn apply_beautify(
    img: &RgbaImage,
    padding: u32,
    corner_radius: f32,
    preset: GradientPreset,
) -> RgbaImage {
    let iw = img.width();
    let ih = img.height();
    let ow = iw + padding * 2;
    let oh = ih + padding * 2;
    let mut out = RgbaImage::new(ow, oh);

    let (c1, c2) = preset.colors();
    for y in 0..oh {
        let ty = y as f32 / oh.max(1) as f32;
        for x in 0..ow {
            let tx = x as f32 / ow.max(1) as f32;
            let t = (tx * 0.6 + ty * 0.4).clamp(0.0, 1.0);
            let r = (c1[0] as f32 * (1.0 - t) + c2[0] as f32 * t).round() as u8;
            let g = (c1[1] as f32 * (1.0 - t) + c2[1] as f32 * t).round() as u8;
            let b = (c1[2] as f32 * (1.0 - t) + c2[2] as f32 * t).round() as u8;
            out.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }

    // Soft drop shadow behind the rounded rectangle
    let shadow_offset_y = (padding as f32 * 0.22).round() as i32;
    let shadow_spread = (padding as f32 * 0.45).max(8.0);
    let sx0 = padding as i32;
    let sy0 = padding as i32 + shadow_offset_y;
    let sx1 = (padding + iw) as i32;
    let sy1 = (padding + ih) as i32 + shadow_offset_y;

    let min_x = (sx0 - shadow_spread as i32).max(0) as u32;
    let max_x = (sx1 + shadow_spread as i32).min(ow as i32) as u32;
    let min_y = (sy0 - shadow_spread as i32).max(0) as u32;
    let max_y = (sy1 + shadow_spread as i32).min(oh as i32) as u32;

    for y in min_y..max_y {
        for x in min_x..max_x {
            let dx = if (x as i32) < sx0 {
                (sx0 - x as i32) as f32
            } else if (x as i32) > sx1 {
                (x as i32 - sx1) as f32
            } else {
                0.0
            };
            let dy = if (y as i32) < sy0 {
                (sy0 - y as i32) as f32
            } else if (y as i32) > sy1 {
                (y as i32 - sy1) as f32
            } else {
                0.0
            };
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < shadow_spread {
                let alpha = (1.0 - dist / shadow_spread).powi(2) * 0.42;
                let dst = out.get_pixel_mut(x, y);
                let inv = 1.0 - alpha;
                dst[0] = (dst[0] as f32 * inv).round() as u8;
                dst[1] = (dst[1] as f32 * inv).round() as u8;
                dst[2] = (dst[2] as f32 * inv).round() as u8;
            }
        }
    }

    // Composite rounded foreground image
    let r = corner_radius.min(iw as f32 * 0.5).min(ih as f32 * 0.5);
    for y in 0..ih {
        for x in 0..iw {
            let alpha = rounded_rect_alpha(x as f32 + 0.5, y as f32 + 0.5, iw as f32, ih as f32, r);
            if alpha <= 0.001 {
                continue;
            }
            let src = img.get_pixel(x, y);
            let dst = out.get_pixel_mut(padding + x, padding + y);
            let a = (src[3] as f32 / 255.0) * alpha;
            let inv = 1.0 - a;
            dst[0] = (src[0] as f32 * a + dst[0] as f32 * inv).round() as u8;
            dst[1] = (src[1] as f32 * a + dst[1] as f32 * inv).round() as u8;
            dst[2] = (src[2] as f32 * a + dst[2] as f32 * inv).round() as u8;
            dst[3] = 255;
        }
    }

    out
}

fn rounded_rect_alpha(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    if r <= 0.5 {
        return 1.0;
    }
    let cx = if x < r {
        r - x
    } else if x > w - r {
        x - (w - r)
    } else {
        0.0
    };
    let cy = if y < r {
        r - y
    } else if y > h - r {
        y - (h - r)
    } else {
        0.0
    };
    if cx <= 0.0 || cy <= 0.0 {
        return 1.0;
    }
    let dist = (cx * cx + cy * cy).sqrt();
    (r - dist + 0.5).clamp(0.0, 1.0)
}

/// Read Wayland clipboard (image/png first, then text/plain) and convert to an RgbaImage for pinning.
pub fn read_clipboard_as_image() -> Result<RgbaImage, String> {
    if let Ok(out) = Command::new("wl-paste").args(["--type", "image/png"]).output() {
        if out.status.success() && !out.stdout.is_empty() {
            if let Ok(dyn_img) = image::load_from_memory(&out.stdout) {
                return Ok(dyn_img.to_rgba8());
            }
        }
    }

    let text_out = Command::new("wl-paste")
        .arg("--no-newline")
        .output()
        .map_err(|e| format!("Failed to run wl-paste: {e}"))?;
    if !text_out.status.success() || text_out.stdout.is_empty() {
        return Err("剪贴板中没有可用的图片或文本".to_string());
    }
    let text = String::from_utf8_lossy(&text_out.stdout).to_string();
    Ok(render_text_note_image(&text))
}

fn render_text_note_image(text: &str) -> RgbaImage {
    let font_size = 20.0_f32;
    let pad_x = 24.0_f32;
    let pad_y = 20.0_f32;
    let max_lines = 30;
    let lines: Vec<&str> = text.lines().take(max_lines).collect();
    let lines = if lines.is_empty() { vec![""] } else { lines };

    let font_bytes = annotations::load_system_cjk_font_bytes();
    let font = font_bytes.and_then(|b| FontRef::try_from_slice(b).ok());

    let mut max_w = 180.0_f32;
    let line_h = font_size * 1.45;
    if let Some(ref f) = font {
        let scaled = f.as_scaled(PxScale::from(font_size));
        for line in &lines {
            let mut w = 0.0_f32;
            for ch in line.chars().take(120) {
                w += scaled.h_advance(f.glyph_id(ch));
            }
            if w > max_w {
                max_w = w;
            }
        }
    } else {
        for line in &lines {
            max_w = max_w.max(line.chars().count() as f32 * 12.0);
        }
    }

    let w = (max_w + pad_x * 2.0).ceil().clamp(220.0, 1100.0) as u32;
    let h = (lines.len() as f32 * line_h + pad_y * 2.0)
        .ceil()
        .clamp(80.0, 900.0) as u32;

    let mut img = RgbaImage::from_pixel(w, h, Rgba([24, 32, 48, 255]));
    if let Some(ref f) = font {
        let scale = PxScale::from(font_size);
        let scaled = f.as_scaled(scale);
        let mut cy = pad_y + scaled.ascent();
        for line in lines {
            let mut cx = pad_x;
            for ch in line.chars().take(120) {
                let gid = f.glyph_id(ch);
                let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cx, cy));
                if let Some(outlined) = f.outline_glyph(glyph) {
                    let bounds = outlined.px_bounds();
                    outlined.draw(|gx, gy, cov| {
                        let px = bounds.min.x as i32 + gx as i32;
                        let py = bounds.min.y as i32 + gy as i32;
                        if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                            let dst = img.get_pixel_mut(px as u32, py as u32);
                            let inv = 1.0 - cov;
                            dst[0] = (241.0 * cov + dst[0] as f32 * inv).round() as u8;
                            dst[1] = (245.0 * cov + dst[1] as f32 * inv).round() as u8;
                            dst[2] = (249.0 * cov + dst[2] as f32 * inv).round() as u8;
                            dst[3] = 255;
                        }
                    });
                }
                cx += scaled.h_advance(gid);
            }
            cy += line_h;
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apply_beautify_dimensions_and_corners() {
        let src = RgbaImage::from_pixel(100, 60, Rgba([255, 255, 255, 255]));
        let out = apply_beautify(&src, 20, 10.0, GradientPreset::Ocean);
        assert_eq!(out.width(), 140);
        assert_eq!(out.height(), 100);
        // Outer padding pixel should be opaque gradient color, not pure white
        assert_eq!(out.get_pixel(2, 2).0[3], 255);
        assert_ne!(out.get_pixel(2, 2).0, [255, 255, 255, 255]);
    }
}
