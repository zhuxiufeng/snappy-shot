use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use image::{imageops, Rgba, RgbaImage};
use std::sync::OnceLock;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Select,
    Rect,
    Ellipse,
    Arrow,
    Brush,
    Highlighter,
    Mosaic,
    Blur,
    Text,
    Step,
}

#[derive(Debug, Clone)]
pub enum AnnotationKind {
    Rect { x1: f32, y1: f32, x2: f32, y2: f32 },
    Ellipse { x1: f32, y1: f32, x2: f32, y2: f32 },
    Arrow { x1: f32, y1: f32, x2: f32, y2: f32 },
    Brush { points: Vec<(f32, f32)> },
    Highlighter { points: Vec<(f32, f32)> },
    Mosaic { x1: f32, y1: f32, x2: f32, y2: f32, block_size: u32 },
    Blur { x1: f32, y1: f32, x2: f32, y2: f32, radius: u32 },
    Text { x: f32, y: f32, content: String, font_size: f32 },
    Step { x: f32, y: f32, number: u32, radius: f32 },
}

#[derive(Debug, Clone)]
pub struct Annotation {
    pub color: [u8; 4],
    pub stroke_width: f32,
    pub kind: AnnotationKind,
}

static FONT_BYTES: OnceLock<Option<Vec<u8>>> = OnceLock::new();

pub fn load_system_cjk_font_bytes() -> Option<&'static [u8]> {
    FONT_BYTES
        .get_or_init(|| {
            let candidates = [
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            ];
            for path in candidates {
                if let Ok(bytes) = std::fs::read(path) {
                    return Some(bytes);
                }
            }
            None
        })
        .as_deref()
}

/// Crop `base` to `(cx, cy, cw, ch)` and rasterize all annotations onto it.
pub fn render_annotated_crop(
    base: &RgbaImage,
    cx: u32,
    cy: u32,
    cw: u32,
    ch: u32,
    annotations: &[Annotation],
) -> RgbaImage {
    let cw = cw.max(1).min(base.width().saturating_sub(cx));
    let ch = ch.max(1).min(base.height().saturating_sub(cy));
    let mut out = imageops::crop_imm(base, cx, cy, cw, ch).to_image();

    // 1. Apply Mosaic & Blur pixel effects directly to image pixels first
    for ann in annotations {
        match ann.kind {
            AnnotationKind::Mosaic {
                x1,
                y1,
                x2,
                y2,
                block_size,
            } => {
                apply_mosaic(
                    &mut out,
                    x1 - cx as f32,
                    y1 - cy as f32,
                    x2 - cx as f32,
                    y2 - cy as f32,
                    block_size,
                );
            }
            AnnotationKind::Blur {
                x1,
                y1,
                x2,
                y2,
                radius,
            } => {
                apply_blur(
                    &mut out,
                    x1 - cx as f32,
                    y1 - cy as f32,
                    x2 - cx as f32,
                    y2 - cy as f32,
                    radius,
                );
            }
            _ => {}
        }
    }

    // 2. Render vector shapes with tiny-skia
    if let Some(mut pixmap) = Pixmap::new(cw, ch) {
        // Copy RGBA -> premultiplied RGBA into tiny-skia pixmap using integer math
        let src_raw = out.as_raw();
        let dst_raw = pixmap.data_mut();
        for (src_px, dst_px) in src_raw.chunks_exact(4).zip(dst_raw.chunks_exact_mut(4)) {
            let a = src_px[3];
            if a == 255 {
                dst_px[0] = src_px[0];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[2];
                dst_px[3] = 255;
            } else if a == 0 {
                dst_px.copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let af = a as u16;
                dst_px[0] = ((src_px[0] as u16 * af + 127) / 255) as u8;
                dst_px[1] = ((src_px[1] as u16 * af + 127) / 255) as u8;
                dst_px[2] = ((src_px[2] as u16 * af + 127) / 255) as u8;
                dst_px[3] = a;
            }
        }

        let ox = cx as f32;
        let oy = cy as f32;

        for ann in annotations {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(
                ann.color[0],
                ann.color[1],
                ann.color[2],
                ann.color[3],
            ));
            paint.anti_alias = true;

            let mut stroke = Stroke::default();
            stroke.width = ann.stroke_width;
            stroke.line_cap = tiny_skia::LineCap::Round;
            stroke.line_join = tiny_skia::LineJoin::Round;

            match &ann.kind {
                AnnotationKind::Rect { x1, y1, x2, y2 } => {
                    let rx = x1.min(*x2) - ox;
                    let ry = y1.min(*y2) - oy;
                    let rw = (x1 - x2).abs();
                    let rh = (y1 - y2).abs();
                    if let Some(rect) = tiny_skia::Rect::from_xywh(rx, ry, rw.max(1.0), rh.max(1.0)) {
                        let path = PathBuilder::from_rect(rect);
                        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    }
                }
                AnnotationKind::Ellipse { x1, y1, x2, y2 } => {
                    let rx = x1.min(*x2) - ox;
                    let ry = y1.min(*y2) - oy;
                    let rw = (x1 - x2).abs();
                    let rh = (y1 - y2).abs();
                    if let Some(rect) = tiny_skia::Rect::from_xywh(rx, ry, rw.max(1.0), rh.max(1.0)) {
                        if let Some(path) = PathBuilder::from_oval(rect) {
                            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                        }
                    }
                }
                AnnotationKind::Arrow { x1, y1, x2, y2 } => {
                    draw_arrow_skia(
                        &mut pixmap,
                        x1 - ox,
                        y1 - oy,
                        x2 - ox,
                        y2 - oy,
                        ann.stroke_width,
                        &paint,
                    );
                }
                AnnotationKind::Brush { points } => {
                    if points.len() >= 2 {
                        let mut pb = PathBuilder::new();
                        pb.move_to(points[0].0 - ox, points[0].1 - oy);
                        for &(px, py) in &points[1..] {
                            pb.line_to(px - ox, py - oy);
                        }
                        if let Some(path) = pb.finish() {
                            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                        }
                    }
                }
                AnnotationKind::Highlighter { points } => {
                    if points.len() >= 2 {
                        let mut hl_paint = Paint::default();
                        hl_paint.set_color(Color::from_rgba8(
                            ann.color[0],
                            ann.color[1],
                            ann.color[2],
                            105,
                        ));
                        hl_paint.anti_alias = true;
                        let mut hl_stroke = Stroke::default();
                        hl_stroke.width = ann.stroke_width * 4.5;
                        hl_stroke.line_cap = tiny_skia::LineCap::Round;
                        hl_stroke.line_join = tiny_skia::LineJoin::Round;

                        let mut pb = PathBuilder::new();
                        pb.move_to(points[0].0 - ox, points[0].1 - oy);
                        for &(px, py) in &points[1..] {
                            pb.line_to(px - ox, py - oy);
                        }
                        if let Some(path) = pb.finish() {
                            pixmap.stroke_path(&path, &hl_paint, &hl_stroke, Transform::identity(), None);
                        }
                    }
                }
                AnnotationKind::Step { x, y, radius, .. } => {
                    if let Some(path) = PathBuilder::from_circle(x - ox, y - oy, *radius) {
                        pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
                AnnotationKind::Mosaic { .. }
                | AnnotationKind::Blur { .. }
                | AnnotationKind::Text { .. } => {}
            }
        }

        // Copy back un-premultiplied RGBA
        let raw_out = out.as_mut();
        for (src_px, dst_px) in pixmap.data().chunks_exact(4).zip(raw_out.chunks_exact_mut(4)) {
            let a = src_px[3];
            if a == 255 {
                dst_px[0] = src_px[0];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[2];
                dst_px[3] = 255;
            } else if a > 0 {
                let af = a as f32 / 255.0;
                dst_px[0] = (src_px[0] as f32 / af).min(255.0) as u8;
                dst_px[1] = (src_px[1] as f32 / af).min(255.0) as u8;
                dst_px[2] = (src_px[2] as f32 / af).min(255.0) as u8;
                dst_px[3] = a;
            }
        }
    }

    // 3. Render Text & Step numbers using ab_glyph
    if let Some(font_bytes) = load_system_cjk_font_bytes() {
        if let Ok(font) = FontRef::try_from_slice(font_bytes) {
            let ox = cx as f32;
            let oy = cy as f32;
            for ann in annotations {
                match &ann.kind {
                    AnnotationKind::Text {
                        x,
                        y,
                        content,
                        font_size,
                    } => {
                        if !content.is_empty() {
                            draw_text_ab_glyph(
                                &mut out,
                                &font,
                                content,
                                x - ox,
                                y - oy,
                                *font_size,
                                ann.color,
                                true,
                            );
                        }
                    }
                    AnnotationKind::Step {
                        x,
                        y,
                        number,
                        radius,
                    } => {
                        let label = number.to_string();
                        let font_size = radius * 1.25;
                        let scaled = font.as_scaled(PxScale::from(font_size));
                        let mut text_w = 0.0_f32;
                        for ch in label.chars() {
                            text_w += scaled.h_advance(font.glyph_id(ch));
                        }
                        let tx = (x - ox) - text_w * 0.5;
                        let ty = (y - oy) - font_size * 0.55;
                        draw_text_ab_glyph(
                            &mut out,
                            &font,
                            &label,
                            tx,
                            ty,
                            font_size,
                            [255, 255, 255, 255],
                            false,
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    out
}

pub fn apply_mosaic(img: &mut RgbaImage, x1: f32, y1: f32, x2: f32, y2: f32, block_size: u32) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let min_x = (x1.min(x2).floor() as i32).clamp(0, w);
    let max_x = (x1.max(x2).ceil() as i32).clamp(0, w);
    let min_y = (y1.min(y2).floor() as i32).clamp(0, h);
    let max_y = (y1.max(y2).ceil() as i32).clamp(0, h);
    let bs = block_size.max(4) as i32;

    let mut by = min_y;
    while by < max_y {
        let mut bx = min_x;
        while bx < max_x {
            let ex = (bx + bs).min(max_x);
            let ey = (by + bs).min(max_y);
            let mut r_sum: u64 = 0;
            let mut g_sum: u64 = 0;
            let mut b_sum: u64 = 0;
            let mut count: u64 = 0;

            for py in by..ey {
                for px in bx..ex {
                    let p = img.get_pixel(px as u32, py as u32);
                    r_sum += p[0] as u64;
                    g_sum += p[1] as u64;
                    b_sum += p[2] as u64;
                    count += 1;
                }
            }
            if count > 0 {
                let avg = Rgba([
                    (r_sum / count) as u8,
                    (g_sum / count) as u8,
                    (b_sum / count) as u8,
                    255,
                ]);
                for py in by..ey {
                    for px in bx..ex {
                        img.put_pixel(px as u32, py as u32, avg);
                    }
                }
            }
            bx += bs;
        }
        by += bs;
    }
}

fn draw_arrow_skia(
    pixmap: &mut Pixmap,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    stroke_width: f32,
    paint: &Paint,
) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 2.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;

    let head_len = (stroke_width * 4.2).clamp(12.0, len * 0.45);
    let head_half_w = head_len * 0.48;

    let shaft_end_x = x2 - ux * (head_len * 0.65);
    let shaft_end_y = y2 - uy * (head_len * 0.65);

    let mut stroke = Stroke::default();
    stroke.width = stroke_width;
    stroke.line_cap = tiny_skia::LineCap::Round;

    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(shaft_end_x, shaft_end_y);
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(&path, paint, &stroke, Transform::identity(), None);
    }

    let base_x = x2 - ux * head_len;
    let base_y = y2 - uy * head_len;
    let perp_x = -uy * head_half_w;
    let perp_y = ux * head_half_w;

    let mut head_pb = PathBuilder::new();
    head_pb.move_to(x2, y2);
    head_pb.line_to(base_x + perp_x, base_y + perp_y);
    head_pb.line_to(base_x - perp_x, base_y - perp_y);
    head_pb.close();
    if let Some(head_path) = head_pb.finish() {
        pixmap.fill_path(&head_path, paint, FillRule::Winding, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_ab_glyph(
    img: &mut RgbaImage,
    font: &FontRef,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    color: [u8; 4],
    shadow: bool,
) {
    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    let line_height = scaled.height() + scaled.line_gap();
    let mut cursor_y = y + scaled.ascent();

    for line in text.split('\n') {
        let mut cursor_x = x;
        let mut prev_id = None;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(prev) = prev_id {
                cursor_x += scaled.kern(prev, gid);
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, cursor_y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if shadow {
                        blend_pixel(img, px + 1, py + 1, [0, 0, 0, 180], cov);
                    }
                    blend_pixel(img, px, py, color, cov);
                });
            }
            cursor_x += scaled.h_advance(gid);
            prev_id = Some(gid);
        }
        cursor_y += line_height;
    }
}

fn blend_pixel(img: &mut RgbaImage, px: i32, py: i32, color: [u8; 4], cov: f32) {
    if px < 0 || py < 0 || px >= img.width() as i32 || py >= img.height() as i32 {
        return;
    }
    let alpha = (color[3] as f32 / 255.0) * cov;
    if alpha <= 0.001 {
        return;
    }
    let dst = img.get_pixel_mut(px as u32, py as u32);
    let inv = 1.0 - alpha;
    dst[0] = (color[0] as f32 * alpha + dst[0] as f32 * inv).round() as u8;
    dst[1] = (color[1] as f32 * alpha + dst[1] as f32 * inv).round() as u8;
    dst[2] = (color[2] as f32 * alpha + dst[2] as f32 * inv).round() as u8;
    dst[3] = 255;
}

/// Fast O(W*H) separable sliding-window box blur (repeated twice for Gaussian-like smoothness).
pub fn apply_blur(img: &mut RgbaImage, x1: f32, y1: f32, x2: f32, y2: f32, radius: u32) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let min_x = (x1.min(x2).floor() as i32).clamp(0, w);
    let max_x = (x1.max(x2).ceil() as i32).clamp(0, w);
    let min_y = (y1.min(y2).floor() as i32).clamp(0, h);
    let max_y = (y1.max(y2).ceil() as i32).clamp(0, h);
    let rw = (max_x - min_x) as usize;
    let rh = (max_y - min_y) as usize;
    if rw < 2 || rh < 2 {
        return;
    }
    let rad = radius.clamp(2, 24) as usize;

    let mut buf: Vec<[u8; 4]> = Vec::with_capacity(rw * rh);
    let raw = img.as_raw();
    let stride = img.width() as usize * 4;
    for py in min_y as usize..max_y as usize {
        let row_start = py * stride + min_x as usize * 4;
        for chunk in raw[row_start..row_start + rw * 4].chunks_exact(4) {
            buf.push([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
    }
    let mut tmp = vec![[0u8; 4]; rw * rh];

    for _pass in 0..2 {
        // Horizontal sliding-window pass O(W*H)
        for y in 0..rh {
            let row = y * rw;
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let init_end = rad.min(rw - 1);
            for kx in 0..=init_end {
                let p = buf[row + kx];
                r += p[0] as u32;
                g += p[1] as u32;
                b += p[2] as u32;
            }
            for x in 0..rw {
                let x0 = x.saturating_sub(rad);
                let x1 = (x + rad).min(rw - 1);
                let c = (x1 - x0 + 1) as u32;
                tmp[row + x] = [(r / c) as u8, (g / c) as u8, (b / c) as u8, 255];

                if x + rad + 1 < rw {
                    let add_p = buf[row + x + rad + 1];
                    r += add_p[0] as u32;
                    g += add_p[1] as u32;
                    b += add_p[2] as u32;
                }
                if x >= rad {
                    let sub_p = buf[row + x - rad];
                    r -= sub_p[0] as u32;
                    g -= sub_p[1] as u32;
                    b -= sub_p[2] as u32;
                }
            }
        }

        // Vertical sliding-window pass O(W*H)
        for x in 0..rw {
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let init_end = rad.min(rh - 1);
            for ky in 0..=init_end {
                let p = tmp[ky * rw + x];
                r += p[0] as u32;
                g += p[1] as u32;
                b += p[2] as u32;
            }
            for y in 0..rh {
                let y0 = y.saturating_sub(rad);
                let y1 = (y + rad).min(rh - 1);
                let c = (y1 - y0 + 1) as u32;
                buf[y * rw + x] = [(r / c) as u8, (g / c) as u8, (b / c) as u8, 255];

                if y + rad + 1 < rh {
                    let add_p = tmp[(y + rad + 1) * rw + x];
                    r += add_p[0] as u32;
                    g += add_p[1] as u32;
                    b += add_p[2] as u32;
                }
                if y >= rad {
                    let sub_p = tmp[(y - rad) * rw + x];
                    r -= sub_p[0] as u32;
                    g -= sub_p[1] as u32;
                    b -= sub_p[2] as u32;
                }
            }
        }
    }

    let out_raw = img.as_mut();
    for y in 0..rh {
        let dst_start = (min_y as usize + y) * stride + min_x as usize * 4;
        for (x, px) in buf[y * rw..(y + 1) * rw].iter().enumerate() {
            let off = dst_start + x * 4;
            out_raw[off..off + 4].copy_from_slice(px);
        }
    }
}

pub fn annotation_bounds(ann: &Annotation) -> (f32, f32, f32, f32) {
    match &ann.kind {
        AnnotationKind::Rect { x1, y1, x2, y2 }
        | AnnotationKind::Ellipse { x1, y1, x2, y2 }
        | AnnotationKind::Arrow { x1, y1, x2, y2 }
        | AnnotationKind::Mosaic { x1, y1, x2, y2, .. }
        | AnnotationKind::Blur { x1, y1, x2, y2, .. } => {
            (x1.min(*x2), y1.min(*y2), x1.max(*x2), y1.max(*y2))
        }
        AnnotationKind::Brush { points } | AnnotationKind::Highlighter { points } => {
            if points.is_empty() {
                return (0.0, 0.0, 0.0, 0.0);
            }
            let mut min_x = f32::MAX;
            let mut min_y = f32::MAX;
            let mut max_x = f32::MIN;
            let mut max_y = f32::MIN;
            for &(px, py) in points {
                min_x = min_x.min(px);
                min_y = min_y.min(py);
                max_x = max_x.max(px);
                max_y = max_y.max(py);
            }
            (min_x, min_y, max_x, max_y)
        }
        AnnotationKind::Text {
            x,
            y,
            content,
            font_size,
        } => {
            let lines = content.lines().count().max(1) as f32;
            let max_chars = content.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f32;
            let w = (max_chars * font_size * 0.75).max(30.0);
            let h = lines * font_size * 1.3;
            (*x, *y, *x + w, *y + h)
        }
        AnnotationKind::Step { x, y, radius, .. } => (x - radius, y - radius, x + radius, y + radius),
    }
}

pub fn hit_test_annotation(ann: &Annotation, ix: f32, iy: f32, tol: f32) -> bool {
    match &ann.kind {
        AnnotationKind::Arrow { x1, y1, x2, y2 } => {
            dist_point_to_segment(ix, iy, *x1, *y1, *x2, *y2) <= tol + ann.stroke_width
        }
        AnnotationKind::Rect { x1, y1, x2, y2 } => {
            let min_x = x1.min(*x2);
            let max_x = x1.max(*x2);
            let min_y = y1.min(*y2);
            let max_y = y1.max(*y2);
            let t = tol + ann.stroke_width;
            let in_outer = ix >= min_x - t && ix <= max_x + t && iy >= min_y - t && iy <= max_y + t;
            let in_inner = ix > min_x + t && ix < max_x - t && iy > min_y + t && iy < max_y - t;
            in_outer && !in_inner
        }
        AnnotationKind::Brush { points } | AnnotationKind::Highlighter { points } => {
            let t = tol + ann.stroke_width * 2.0;
            points.windows(2).any(|w| dist_point_to_segment(ix, iy, w[0].0, w[0].1, w[1].0, w[1].1) <= t)
        }
        _ => {
            let (x1, y1, x2, y2) = annotation_bounds(ann);
            ix >= x1 - tol && ix <= x2 + tol && iy >= y1 - tol && iy <= y2 + tol
        }
    }
}

fn dist_point_to_segment(px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-4 {
        return (px - x1).hypot(py - y1);
    }
    let t = (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = x1 + t * dx;
    let proj_y = y1 + t * dy;
    (px - proj_x).hypot(py - proj_y)
}

pub fn translate_annotation(ann: &mut Annotation, dx: f32, dy: f32) {
    match &mut ann.kind {
        AnnotationKind::Rect { x1, y1, x2, y2 }
        | AnnotationKind::Ellipse { x1, y1, x2, y2 }
        | AnnotationKind::Arrow { x1, y1, x2, y2 }
        | AnnotationKind::Mosaic { x1, y1, x2, y2, .. }
        | AnnotationKind::Blur { x1, y1, x2, y2, .. } => {
            *x1 += dx;
            *y1 += dy;
            *x2 += dx;
            *y2 += dy;
        }
        AnnotationKind::Brush { points } | AnnotationKind::Highlighter { points } => {
            for (px, py) in points {
                *px += dx;
                *py += dy;
            }
        }
        AnnotationKind::Text { x, y, .. } | AnnotationKind::Step { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mosaic_and_blur_modify_region_only() {
        let mut img = RgbaImage::from_pixel(64, 64, Rgba([20, 40, 60, 255]));
        for y in 10..30 {
            for x in 10..30 {
                let v = ((x + y) % 2 * 200) as u8;
                img.put_pixel(x, y, Rgba([v, v, v, 255]));
            }
        }
        let mut mosaic_img = img.clone();
        apply_mosaic(&mut mosaic_img, 10.0, 10.0, 30.0, 30.0, 10);
        // Outside region unchanged
        assert_eq!(mosaic_img.get_pixel(0, 0).0, [20, 40, 60, 255]);
        // Inside 10x10 block becomes uniform average (~100)
        let p = mosaic_img.get_pixel(12, 12).0;
        assert_eq!(p, mosaic_img.get_pixel(15, 15).0);

        let mut blur_img = img.clone();
        apply_blur(&mut blur_img, 10.0, 10.0, 30.0, 30.0, 4);
        assert_eq!(blur_img.get_pixel(0, 0).0, [20, 40, 60, 255]);
        assert_ne!(blur_img.get_pixel(15, 15).0[0], 0);
    }

    #[test]
    fn test_hit_test_and_translate() {
        let mut rect_ann = Annotation {
            color: [255, 0, 0, 255],
            stroke_width: 2.0,
            kind: AnnotationKind::Rect {
                x1: 100.0,
                y1: 100.0,
                x2: 200.0,
                y2: 200.0,
            },
        };
        // Edge hit should be true, center hollow area should be false
        assert!(hit_test_annotation(&rect_ann, 100.0, 150.0, 6.0));
        assert!(!hit_test_annotation(&rect_ann, 150.0, 150.0, 6.0));

        translate_annotation(&mut rect_ann, 20.0, -10.0);
        assert!(hit_test_annotation(&rect_ann, 120.0, 140.0, 6.0));

        let arrow_ann = Annotation {
            color: [255, 0, 0, 255],
            stroke_width: 2.0,
            kind: AnnotationKind::Arrow {
                x1: 0.0,
                y1: 0.0,
                x2: 100.0,
                y2: 100.0,
            },
        };
        assert!(hit_test_annotation(&arrow_ann, 50.0, 50.0, 5.0));
        assert!(!hit_test_annotation(&arrow_ann, 90.0, 10.0, 5.0));
    }

    #[test]
    fn test_render_annotated_crop_dimensions() {
        let base = RgbaImage::from_pixel(200, 150, Rgba([10, 20, 30, 255]));
        let anns = vec![
            Annotation {
                color: [239, 68, 68, 255],
                stroke_width: 3.0,
                kind: AnnotationKind::Arrow {
                    x1: 30.0,
                    y1: 30.0,
                    x2: 90.0,
                    y2: 80.0,
                },
            },
            Annotation {
                color: [56, 189, 248, 255],
                stroke_width: 2.0,
                kind: AnnotationKind::Step {
                    x: 60.0,
                    y: 60.0,
                    number: 1,
                    radius: 14.0,
                },
            },
        ];
        let out = render_annotated_crop(&base, 20, 20, 100, 80, &anns);
        assert_eq!(out.width(), 100);
        assert_eq!(out.height(), 80);
    }
}
