use crate::annotations::{self, Annotation, AnnotationKind, ToolKind};
use crate::beautify::{self, GradientPreset};
use crate::config::{self, AppConfig};
use crate::dbus_client::{MonitorInfo, WindowRect};
use crate::history::{self, SavedRect};
use crate::ocr;
use eframe::egui;
use image::{imageops, RgbaImage};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PALETTE: [[u8; 4]; 8] = [
    [239, 68, 68, 255],   // Red
    [249, 115, 22, 255],  // Orange
    [234, 179, 8, 255],   // Yellow
    [34, 197, 94, 255],   // Green
    [56, 189, 248, 255],  // Sky Blue
    [168, 85, 247, 255],  // Purple
    [255, 255, 255, 255], // White
    [15, 23, 42, 255],    // Dark
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum DragMode {
    None,
    CreatingSelection { start: egui::Pos2 },
    MovingSelection { offset: egui::Vec2 },
    ResizingSelection { handle: ResizeHandle },
    MovingAnnotation { idx: usize, last_img_pos: (f32, f32) },
    DrawingAnnotation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

struct PendingText {
    screen_pos: egui::Pos2,
    img_pos: (f32, f32),
    text: String,
    just_opened: bool,
}

pub fn run_overlay(
    screenshot_path: PathBuf,
    window_rects: Vec<WindowRect>,
    monitors: Vec<MonitorInfo>,
    cursor_pos: Option<(i32, i32)>,
    repeat_last: bool,
) -> eframe::Result<()> {
    let full_rgba = image::open(&screenshot_path)
        .expect("Failed to open captured screenshot")
        .to_rgba8();
    if screenshot_path.starts_with(std::env::temp_dir()) || screenshot_path.starts_with("/dev/shm") {
        let _ = std::fs::remove_file(&screenshot_path);
    }

    // Determine active monitor based on cursor position (for multi-monitor setups)
    let active_mon = pick_active_monitor(&monitors, cursor_pos);
    let (mon_x, mon_y, rgba, adjusted_windows) = if let Some(m) = active_mon {
        // Compute total logical bounding box of all monitors to map logical -> pixel coordinates
        let max_lx = monitors.iter().map(|mm| mm.x + mm.width).max().unwrap_or(m.x + m.width).max(1) as f32;
        let max_ly = monitors.iter().map(|mm| mm.y + mm.height).max().unwrap_or(m.y + m.height).max(1) as f32;
        let px_scale_x = full_rgba.width() as f32 / max_lx;
        let px_scale_y = full_rgba.height() as f32 / max_ly;

        let cx = ((m.x as f32) * px_scale_x).round().max(0.0) as u32;
        let cy = ((m.y as f32) * px_scale_y).round().max(0.0) as u32;
        let cw = ((m.width as f32) * px_scale_x)
            .round()
            .clamp(1.0, full_rgba.width().saturating_sub(cx) as f32) as u32;
        let ch = ((m.height as f32) * px_scale_y)
            .round()
            .clamp(1.0, full_rgba.height().saturating_sub(cy) as f32) as u32;

        let cropped = if monitors.len() > 1 {
            imageops::crop_imm(&full_rgba, cx, cy, cw, ch).to_image()
        } else {
            full_rgba
        };
        let adj_wins = window_rects
            .into_iter()
            .map(|mut w| {
                w.x -= m.x;
                w.y -= m.y;
                w
            })
            .collect();
        (m.x, m.y, cropped, adj_wins)
    } else {
        (0, 0, full_rgba, window_rects)
    };

    let initial_selection = if repeat_last {
        history::load_last_selection().map(|r| {
            egui::Rect::from_min_size(egui::pos2(r.x, r.y), egui::vec2(r.width, r.height))
        })
    } else {
        None
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SnappyShot Overlay")
            .with_decorations(false)
            .with_fullscreen(true)
            .with_always_on_top(),
        ..Default::default()
    };

    eframe::run_native(
        "SnappyShot Overlay",
        options,
        Box::new(move |cc| {
            setup_cjk_fonts(&cc.egui_ctx);
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            let texture = cc.egui_ctx.load_texture(
                "screen_capture",
                color_image,
                egui::TextureOptions::LINEAR,
            );
            let cfg = AppConfig::load();
            let default_sw = cfg.default_stroke_width;
            let default_beautify = cfg.default_beautify;
            let default_preset = cfg.gradient_preset();
            Ok(Box::new(OverlayApp {
                rgba,
                texture,
                window_rects: adjusted_windows,
                mon_x,
                mon_y,
                selection: initial_selection,
                hovered_window: None,
                drag_mode: DragMode::None,
                tool: ToolKind::Select,
                color_idx: 0,
                stroke_width: default_sw,
                annotations: Vec::new(),
                redo_stack: Vec::new(),
                selected_ann: None,
                in_progress: None,
                next_step_num: 1,
                pending_text: None,
                beautify_enabled: default_beautify,
                beautify_preset: default_preset,
                cfg,
                show_settings: false,
                toast: None,
                ocr_result: None,
                ocr_pending: Arc::new(Mutex::new(None)),
                ocr_running: false,
                redact_pending: Arc::new(Mutex::new(None)),
                redact_origin: (0.0, 0.0),
                redact_running: false,
                effect_cache: HashMap::new(),
            }))
        }),
    )
}

fn pick_active_monitor(
    monitors: &[MonitorInfo],
    cursor_pos: Option<(i32, i32)>,
) -> Option<&MonitorInfo> {
    if monitors.is_empty() {
        return None;
    }
    if let Some((cx, cy)) = cursor_pos {
        if let Some(m) = monitors.iter().find(|m| {
            cx >= m.x && cx < m.x + m.width && cy >= m.y && cy < m.y + m.height
        }) {
            return Some(m);
        }
    }
    monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first())
}

fn setup_cjk_fonts(ctx: &egui::Context) {
    if let Some(bytes) = annotations::load_system_cjk_font_bytes() {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "cjk_font".to_owned(),
            egui::FontData::from_owned(bytes.to_vec()),
        );
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            fam.push("cjk_font".to_owned());
        }
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            fam.push("cjk_font".to_owned());
        }
        ctx.set_fonts(fonts);
    }
}

struct OverlayApp {
    rgba: RgbaImage,
    texture: egui::TextureHandle,
    window_rects: Vec<WindowRect>,
    mon_x: i32,
    mon_y: i32,
    selection: Option<egui::Rect>,
    hovered_window: Option<WindowRect>,
    drag_mode: DragMode,
    tool: ToolKind,
    color_idx: usize,
    stroke_width: f32,
    annotations: Vec<Annotation>,
    redo_stack: Vec<Annotation>,
    selected_ann: Option<usize>,
    in_progress: Option<Annotation>,
    next_step_num: u32,
    pending_text: Option<PendingText>,
    beautify_enabled: bool,
    beautify_preset: GradientPreset,
    cfg: AppConfig,
    show_settings: bool,
    toast: Option<(String, Instant)>,
    ocr_result: Option<String>,
    ocr_pending: Arc<Mutex<Option<Result<String, String>>>>,
    ocr_running: bool,
    redact_pending: Arc<Mutex<Option<Result<Vec<ocr::OcrBox>, String>>>>,
    redact_origin: (f32, f32),
    redact_running: bool,
    effect_cache: HashMap<[i32; 6], egui::TextureHandle>,
}

impl OverlayApp {
    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn screen_to_img(&self, pos: egui::Pos2, screen_rect: egui::Rect) -> (f32, f32) {
        let sx = self.rgba.width() as f32 / screen_rect.width().max(1.0);
        let sy = self.rgba.height() as f32 / screen_rect.height().max(1.0);
        (
            ((pos.x - screen_rect.min.x) * sx).clamp(0.0, self.rgba.width() as f32),
            ((pos.y - screen_rect.min.y) * sy).clamp(0.0, self.rgba.height() as f32),
        )
    }

    fn img_to_screen(&self, ix: f32, iy: f32, screen_rect: egui::Rect) -> egui::Pos2 {
        let sx = screen_rect.width() / self.rgba.width().max(1) as f32;
        let sy = screen_rect.height() / self.rgba.height().max(1) as f32;
        egui::pos2(screen_rect.min.x + ix * sx, screen_rect.min.y + iy * sy)
    }

    fn img_scale(&self, screen_rect: egui::Rect) -> f32 {
        self.rgba.width() as f32 / screen_rect.width().max(1.0)
    }

    fn export_cropped(&self, screen_rect: egui::Rect, apply_frame: bool) -> Option<RgbaImage> {
        let sel = self.selection?;
        history::save_last_selection(SavedRect {
            x: sel.min.x,
            y: sel.min.y,
            width: sel.width(),
            height: sel.height(),
        });

        let (x1, y1) = self.screen_to_img(sel.min, screen_rect);
        let (x2, y2) = self.screen_to_img(sel.max, screen_rect);
        let cx = x1.round().max(0.0) as u32;
        let cy = y1.round().max(0.0) as u32;
        let cw = (x2 - x1).round().max(1.0) as u32;
        let ch = (y2 - y1).round().max(1.0) as u32;
        let mut out = annotations::render_annotated_crop(
            &self.rgba,
            cx,
            cy,
            cw,
            ch,
            &self.annotations,
        );
        if apply_frame && self.beautify_enabled {
            out = beautify::apply_beautify(&out, 36, 12.0, self.beautify_preset);
        }
        Some(out)
    }

    fn commit_pending_text(&mut self) {
        if let Some(pt) = self.pending_text.take() {
            let trimmed = pt.text.trim().to_string();
            if !trimmed.is_empty() {
                self.annotations.push(Annotation {
                    color: PALETTE[self.color_idx],
                    stroke_width: self.stroke_width,
                    kind: AnnotationKind::Text {
                        x: pt.img_pos.0,
                        y: pt.img_pos.1,
                        content: trimmed,
                        font_size: (self.stroke_width * 6.5).clamp(16.0, 40.0),
                    },
                });
                self.redo_stack.clear();
            }
        }
    }

    fn action_copy_and_exit(&mut self, ctx: &egui::Context, screen_rect: egui::Rect) {
        self.commit_pending_text();
        if let Some(img) = self.export_cropped(screen_rect, true) {
            let _ = history::push_history(&img);
            match ocr::copy_png_to_clipboard(&img) {
                Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.show_toast(format!("复制失败: {e}")),
            }
        }
    }

    fn action_save_and_exit(&mut self, ctx: &egui::Context, screen_rect: egui::Rect) {
        self.commit_pending_text();
        if let Some(img) = self.export_cropped(screen_rect, true) {
            let _ = history::push_history(&img);
            let dir = &self.cfg.save_dir;
            let _ = std::fs::create_dir_all(dir);
            let filename = format!(
                "SnappyShot_{}.png",
                chrono::Local::now().format("%Y%m%d_%H%M%S")
            );
            let path = dir.join(filename);
            match img.save(&path) {
                Ok(_) => {
                    if self.cfg.copy_on_save {
                        let _ = ocr::copy_png_to_clipboard(&img);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => self.show_toast(format!("保存失败: {e}")),
            }
        }
    }

    fn action_pin_and_exit(&mut self, ctx: &egui::Context, screen_rect: egui::Rect) {
        self.commit_pending_text();
        if let Some(img) = self.export_cropped(screen_rect, true) {
            let _ = history::push_history(&img);
            let tmp = config::fast_temp_dir().join(format!(
                "snappy_pin_{}_{}.png",
                std::process::id(),
                chrono::Local::now().timestamp_millis()
            ));
            if let Err(e) = img.save(&tmp) {
                self.show_toast(format!("创建贴图失败: {e}"));
                return;
            }
            if let Ok(exe) = std::env::current_exe() {
                match Command::new(exe).arg("--pin").arg(&tmp).spawn() {
                    Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e) => self.show_toast(format!("启动贴图进程失败: {e}")),
                }
            }
        }
    }

    fn action_scroll_capture(&mut self, ctx: &egui::Context) {
        let Some(sel) = self.selection else {
            return;
        };
        let gx = self.mon_x + sel.min.x.round() as i32;
        let gy = self.mon_y + sel.min.y.round() as i32;
        let gw = sel.width().round().max(40.0) as i32;
        let gh = sel.height().round().max(80.0) as i32;
        if let Ok(exe) = std::env::current_exe() {
            match Command::new(exe)
                .arg("--scroll")
                .arg(gx.to_string())
                .arg(gy.to_string())
                .arg(gw.to_string())
                .arg(gh.to_string())
                .spawn()
            {
                Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.show_toast(format!("启动长截图失败: {e}")),
            }
        }
    }

    fn action_auto_redact(&mut self, ctx: &egui::Context, screen_rect: egui::Rect) {
        if self.redact_running {
            return;
        }
        self.commit_pending_text();
        let Some(sel) = self.selection else {
            return;
        };
        let (x1, y1) = self.screen_to_img(sel.min, screen_rect);
        self.redact_origin = (x1.round().max(0.0), y1.round().max(0.0));
        if let Some(img) = self.export_cropped(screen_rect, false) {
            self.redact_running = true;
            self.show_toast("正在扫描敏感信息...");
            let pending = self.redact_pending.clone();
            let ctx_clone = ctx.clone();
            std::thread::spawn(move || {
                let res = ocr::run_ocr_boxes(&img);
                *pending.lock().unwrap() = Some(res);
                ctx_clone.request_repaint();
            });
        }
    }

    fn action_ocr(&mut self, ctx: &egui::Context, screen_rect: egui::Rect) {
        if self.ocr_running {
            return;
        }
        self.commit_pending_text();
        if let Some(img) = self.export_cropped(screen_rect, false) {
            self.ocr_running = true;
            self.show_toast("正在 OCR 识别...");
            let pending = self.ocr_pending.clone();
            let ctx_clone = ctx.clone();
            std::thread::spawn(move || {
                let res = ocr::run_ocr_on_image(&img);
                *pending.lock().unwrap() = Some(res);
                ctx_clone.request_repaint();
            });
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context, screen_rect: egui::Rect) {
        if self.pending_text.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.pending_text = None;
            }
            return;
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if ctx.input(|i| {
            (i.modifiers.ctrl && i.key_pressed(egui::Key::A))
                || (!i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(egui::Key::F))
        }) {
            self.selection = Some(screen_rect);
            self.show_toast("已选中全屏");
        }

        if self.selection.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.selection = Some(screen_rect);
            self.action_copy_and_exit(ctx, screen_rect);
            return;
        }

        if ctx.input(|i| i.key_pressed(egui::Key::F3)) {
            if let Some(r) = history::load_last_selection() {
                self.selection = Some(
                    egui::Rect::from_min_size(egui::pos2(r.x, r.y), egui::vec2(r.width, r.height))
                        .intersect(screen_rect),
                );
                self.show_toast("已恢复上次选区");
            }
        }

        if ctx.input(|i| i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::Z)) {
            if let Some(last) = self.annotations.pop() {
                self.redo_stack.push(last);
                self.selected_ann = None;
            } else {
                self.selection = None;
                self.tool = ToolKind::Select;
            }
        }

        if ctx.input(|i| {
            (i.modifiers.ctrl && i.key_pressed(egui::Key::Y))
                || (i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(egui::Key::Z))
        }) {
            if let Some(ann) = self.redo_stack.pop() {
                self.annotations.push(ann);
            }
        }

        // Delete selected annotation
        if let Some(idx) = self.selected_ann {
            if ctx.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
            {
                if idx < self.annotations.len() {
                    let removed = self.annotations.remove(idx);
                    self.redo_stack.push(removed);
                }
                self.selected_ann = None;
            }
        }

        if ctx.input(|i| i.key_pressed(egui::Key::C) && !i.modifiers.ctrl) {
            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                let (ix, iy) = self.screen_to_img(pos, screen_rect);
                let px = (ix as u32).min(self.rgba.width().saturating_sub(1));
                let py = (iy as u32).min(self.rgba.height().saturating_sub(1));
                let p = self.rgba.get_pixel(px, py);
                let hex = format!("#{:02X}{:02X}{:02X}", p[0], p[1], p[2]);
                if ocr::copy_text_to_clipboard(&hex).is_ok() {
                    self.show_toast(format!("已复制色值 {hex}"));
                }
            }
        }

        if self.selection.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.action_copy_and_exit(ctx, screen_rect);
                return;
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
                self.action_save_and_exit(ctx, screen_rect);
                return;
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::P)) {
                self.action_pin_and_exit(ctx, screen_rect);
                return;
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::O)) {
                self.action_ocr(ctx, screen_rect);
                return;
            }

            if ctx.input(|i| !i.modifiers.ctrl && !i.modifiers.alt) {
                let switched = ctx.input(|i| {
                    if i.key_pressed(egui::Key::V) {
                        Some(ToolKind::Select)
                    } else if i.key_pressed(egui::Key::R) {
                        Some(ToolKind::Rect)
                    } else if i.key_pressed(egui::Key::E) {
                        Some(ToolKind::Ellipse)
                    } else if i.key_pressed(egui::Key::A) {
                        Some(ToolKind::Arrow)
                    } else if i.key_pressed(egui::Key::B) {
                        Some(ToolKind::Brush)
                    } else if i.key_pressed(egui::Key::H) {
                        Some(ToolKind::Highlighter)
                    } else if i.key_pressed(egui::Key::M) {
                        Some(ToolKind::Mosaic)
                    } else if i.key_pressed(egui::Key::L) {
                        Some(ToolKind::Blur)
                    } else if i.key_pressed(egui::Key::T) {
                        Some(ToolKind::Text)
                    } else if i.key_pressed(egui::Key::N) {
                        Some(ToolKind::Step)
                    } else {
                        None
                    }
                });
                if let Some(tk) = switched {
                    self.tool = tk;
                    if tk != ToolKind::Select {
                        self.selected_ann = None;
                    }
                }
            }

            // Pixel-level selection nudge (Arrow) or bottom-right edge resize (Ctrl+Arrow)
            let step = if ctx.input(|i| i.modifiers.shift) {
                10.0
            } else {
                1.0 / self.img_scale(screen_rect)
            };
            let ctrl = ctx.input(|i| i.modifiers.ctrl);
            let mut delta = egui::Vec2::ZERO;
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                delta.x -= step;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                delta.x += step;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                delta.y -= step;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                delta.y += step;
            }
            if delta != egui::Vec2::ZERO {
                if let Some(sel) = &mut self.selection {
                    if ctrl {
                        sel.max = (sel.max + delta).clamp(sel.min + egui::vec2(10.0, 10.0), screen_rect.max);
                    } else {
                        *sel = sel.translate(delta).intersect(screen_rect);
                    }
                }
            }
        }
    }
}

impl eframe::App for OverlayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let ocr_done = self.ocr_pending.lock().unwrap().take();
        if let Some(res) = ocr_done {
            self.ocr_running = false;
            match res {
                Ok(text) => {
                    self.ocr_result = Some(text);
                    self.show_toast("OCR 识别成功，文字已复制到剪贴板");
                }
                Err(e) => self.show_toast(format!("OCR: {e}")),
            }
        }
        let redact_done = self.redact_pending.lock().unwrap().take();
        if let Some(res) = redact_done {
            self.redact_running = false;
            match res {
                Ok(boxes) => {
                    let (ox, oy) = self.redact_origin;
                    let mut count = 0usize;
                    for b in boxes {
                        if ocr::is_sensitive_text(&b.text) {
                            self.annotations.push(Annotation {
                                color: [0, 0, 0, 255],
                                stroke_width: 2.0,
                                kind: AnnotationKind::Mosaic {
                                    x1: ox + b.x1,
                                    y1: oy + b.y1,
                                    x2: ox + b.x2,
                                    y2: oy + b.y2,
                                    block_size: 14,
                                },
                            });
                            count += 1;
                        }
                    }
                    if count > 0 {
                        self.redo_stack.clear();
                        self.show_toast(format!("已自动对 {count} 处敏感信息打码"));
                    } else {
                        self.show_toast("未检测到明显的敏感信息（密钥/手机/邮箱/IP）");
                    }
                }
                Err(e) => self.show_toast(format!("自动脱敏失败: {e}")),
            }
        }
        let screen_rect = ctx.screen_rect();
        self.handle_shortcuts(ctx, screen_rect);

        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let painter = ui.painter();

                painter.image(
                    self.texture.id(),
                    screen_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );

                let dim_color = egui::Color32::from_black_alpha(120);
                if let Some(sel) = self.selection {
                    painter.rect_filled(
                        egui::Rect::from_min_max(screen_rect.min, egui::pos2(screen_rect.max.x, sel.min.y)),
                        0.0,
                        dim_color,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(screen_rect.min.x, sel.max.y), screen_rect.max),
                        0.0,
                        dim_color,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(screen_rect.min.x, sel.min.y), egui::pos2(sel.min.x, sel.max.y)),
                        0.0,
                        dim_color,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(sel.max.x, sel.min.y), egui::pos2(screen_rect.max.x, sel.max.y)),
                        0.0,
                        dim_color,
                    );
                } else {
                    painter.rect_filled(screen_rect, 0.0, dim_color);
                    let hint = "拖拽框选 · 点击窗口吸附 · F / Ctrl+A 选中全屏 · Enter 直接复制全屏 · Esc 退出";
                    let galley = painter.layout_no_wrap(
                        hint.to_string(),
                        egui::FontId::proportional(13.0),
                        egui::Color32::WHITE,
                    );
                    let hpos = egui::pos2(
                        (screen_rect.center().x - galley.size().x * 0.5).max(8.0),
                        16.0,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_size(hpos - egui::vec2(12.0, 6.0), galley.size() + egui::vec2(24.0, 12.0)),
                        8.0,
                        egui::Color32::from_black_alpha(185),
                    );
                    painter.galley(hpos, galley, egui::Color32::WHITE);
                }

                let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
                if self.selection.is_none() && self.drag_mode == DragMode::None {
                    self.hovered_window = pointer_pos.and_then(|pos| {
                        self.window_rects
                            .iter()
                            .find(|w| {
                                pos.x >= w.x as f32
                                    && pos.x <= (w.x + w.width) as f32
                                    && pos.y >= w.y as f32
                                    && pos.y <= (w.y + w.height) as f32
                            })
                            .cloned()
                    });
                    if let Some(win) = &self.hovered_window {
                        let wrect = egui::Rect::from_min_size(
                            egui::pos2(win.x as f32, win.y as f32),
                            egui::vec2(win.width as f32, win.height as f32),
                        )
                        .intersect(screen_rect);
                        painter.rect_stroke(
                            wrect,
                            2.0,
                            egui::Stroke::new(2.5_f32, egui::Color32::from_rgb(56, 189, 248)),
                        );
                        if !win.title.is_empty() {
                            let badge = format!("{} ({}×{})", win.title, win.width, win.height);
                            let galley = painter.layout_no_wrap(
                                badge,
                                egui::FontId::proportional(12.0),
                                egui::Color32::WHITE,
                            );
                            let bpos = egui::pos2(wrect.min.x + 6.0, (wrect.min.y - 24.0).max(6.0));
                            painter.rect_filled(
                                egui::Rect::from_min_size(bpos, galley.size() + egui::vec2(10.0, 4.0)),
                                4.0,
                                egui::Color32::from_black_alpha(190),
                            );
                            painter.galley(bpos + egui::vec2(5.0, 2.0), galley, egui::Color32::WHITE);
                        }
                    }
                }

                if let Some(sel) = self.selection {
                    for ann in &self.annotations {
                        Self::ensure_effect_cached(&self.rgba, &mut self.effect_cache, ctx, ann);
                    }
                    let clipped = painter.with_clip_rect(sel);
                    for (idx, ann) in self.annotations.iter().enumerate() {
                        if let Some(key) = Self::effect_key(&self.rgba, ann) {
                            if let Some(tex) = self.effect_cache.get(&key) {
                                let (bx1, by1, bx2, by2) = annotations::annotation_bounds(ann);
                                let r = egui::Rect::from_two_pos(
                                    self.img_to_screen(bx1, by1, screen_rect),
                                    self.img_to_screen(bx2, by2, screen_rect),
                                );
                                clipped.image(
                                    tex.id(),
                                    r,
                                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                    egui::Color32::WHITE,
                                );
                            } else {
                                self.paint_annotation(&clipped, ann, screen_rect);
                            }
                        } else {
                            self.paint_annotation(&clipped, ann, screen_rect);
                        }
                        if self.selected_ann == Some(idx) {
                            let (bx1, by1, bx2, by2) = annotations::annotation_bounds(ann);
                            let br = egui::Rect::from_two_pos(
                                self.img_to_screen(bx1, by1, screen_rect),
                                self.img_to_screen(bx2, by2, screen_rect),
                            )
                            .expand(4.0);
                            clipped.rect_stroke(
                                br,
                                2.0,
                                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(56, 189, 248)),
                            );
                        }
                    }
                    if let Some(ann) = &self.in_progress {
                        self.paint_annotation(&clipped, ann, screen_rect);
                    }

                    painter.rect_stroke(
                        sel,
                        0.0,
                        egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(56, 189, 248)),
                    );
                    for (_, hrect) in selection_handles(sel) {
                        painter.rect_filled(hrect, 1.5, egui::Color32::WHITE);
                        painter.rect_stroke(
                            hrect,
                            1.5,
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(14, 165, 233)),
                        );
                    }

                    let (ix1, iy1) = self.screen_to_img(sel.min, screen_rect);
                    let (ix2, iy2) = self.screen_to_img(sel.max, screen_rect);
                    let size_text = format!(
                        "{} × {} px",
                        (ix2 - ix1).round() as i32,
                        (iy2 - iy1).round() as i32
                    );
                    let galley = painter.layout_no_wrap(
                        size_text,
                        egui::FontId::proportional(12.0),
                        egui::Color32::WHITE,
                    );
                    let bpos = egui::pos2(sel.min.x, (sel.min.y - 24.0).max(4.0));
                    painter.rect_filled(
                        egui::Rect::from_min_size(bpos, galley.size() + egui::vec2(10.0, 4.0)),
                        4.0,
                        egui::Color32::from_black_alpha(190),
                    );
                    painter.galley(bpos + egui::vec2(5.0, 2.0), galley, egui::Color32::WHITE);
                }

                let bg_resp = ui.interact(
                    screen_rect,
                    ui.id().with("canvas_bg"),
                    egui::Sense::click_and_drag(),
                );

                if bg_resp.clicked_by(egui::PointerButton::Secondary) {
                    if self.pending_text.is_some() {
                        self.pending_text = None;
                    } else if self.selection.is_some() {
                        self.selection = None;
                        self.annotations.clear();
                        self.redo_stack.clear();
                        self.selected_ann = None;
                        self.tool = ToolKind::Select;
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }

                if bg_resp.double_clicked()
                    && self.selection.is_some()
                    && self.tool == ToolKind::Select
                    && self.selected_ann.is_none()
                {
                    self.action_copy_and_exit(ctx, screen_rect);
                    return;
                }

                self.handle_canvas_pointer(&bg_resp, screen_rect);

                let show_magnifier = matches!(
                    self.drag_mode,
                    DragMode::CreatingSelection { .. } | DragMode::ResizingSelection { .. }
                ) || self.selection.is_none();
                if show_magnifier {
                    if let Some(pos) = pointer_pos {
                        self.draw_magnifier(painter, pos, screen_rect);
                    }
                }
            });

        self.draw_pending_text_input(ctx);

        if let Some(sel) = self.selection {
            if !matches!(
                self.drag_mode,
                DragMode::CreatingSelection { .. } | DragMode::ResizingSelection { .. }
            ) {
                self.draw_toolbar(ctx, sel, screen_rect);
            }
        }

        if let Some(text) = self.ocr_result.clone() {
            egui::Window::new("OCR 识别结果（已复制）")
                .collapsible(false)
                .resizable(true)
                .default_width(360.0)
                .anchor(egui::Align2::RIGHT_TOP, [-20.0, 20.0])
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        let mut buf = text.clone();
                        ui.add(egui::TextEdit::multiline(&mut buf).desired_width(f32::INFINITY));
                    });
                    ui.horizontal(|ui| {
                        if ui.button("重新复制").clicked() {
                            let _ = ocr::copy_text_to_clipboard(&text);
                            self.show_toast("已复制到剪贴板");
                        }
                        if ui.button("关闭").clicked() {
                            self.ocr_result = None;
                        }
                    });
                });
        }

        if self.show_settings {
            let mut open = self.show_settings;
            egui::Window::new("SnappyShot 设置")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(340.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("保存目录:");
                        let mut dir_str = self.cfg.save_dir.to_string_lossy().to_string();
                        if ui.text_edit_singleline(&mut dir_str).changed() {
                            self.cfg.save_dir = PathBuf::from(dir_str);
                        }
                    });
                    ui.checkbox(&mut self.cfg.copy_on_save, "保存时同步复制到剪贴板");
                    ui.checkbox(&mut self.cfg.default_beautify, "默认开启圆角阴影美化");
                    ui.horizontal(|ui| {
                        ui.label("默认粗细:");
                        for (w, lbl) in [(1.8_f32, "细"), (2.8_f32, "中"), (5.0_f32, "粗")] {
                            if ui
                                .selectable_label((self.cfg.default_stroke_width - w).abs() < 0.4, lbl)
                                .clicked()
                            {
                                self.cfg.default_stroke_width = w;
                                self.stroke_width = w;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("默认美化配色:");
                        for name in ["Ocean", "Sunset", "Mint", "Slate"] {
                            if ui
                                .selectable_label(self.cfg.default_gradient == name, name)
                                .clicked()
                            {
                                self.cfg.default_gradient = name.to_string();
                                self.beautify_preset = self.cfg.gradient_preset();
                            }
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("保存设置").clicked() {
                            self.cfg.save();
                            self.show_toast("设置已保存");
                        }
                        ui.label(
                            egui::RichText::new("提示: 拖拽选区时按住 Shift 可锁定 1:1 正方形")
                                .size(11.0)
                                .color(egui::Color32::GRAY),
                        );
                    });
                });
            self.show_settings = open;
        }

        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(2) {
                egui::Area::new(egui::Id::new("overlay_toast"))
                    .anchor(egui::Align2::CENTER_TOP, [0.0, 20.0])
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_black_alpha(210))
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(14.0, 8.0))
                            .show(ui, |ui| {
                                ui.colored_label(egui::Color32::WHITE, msg);
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(100));
            } else {
                self.toast = None;
            }
        }
    }
}

impl OverlayApp {
    fn handle_canvas_pointer(&mut self, resp: &egui::Response, screen_rect: egui::Rect) {
        let pointer_pos = resp.interact_pointer_pos();

        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(pos) = pointer_pos {
                self.commit_pending_text();
                if let Some(sel) = self.selection {
                    if let Some((h, _)) = selection_handles(sel)
                        .into_iter()
                        .find(|(_, r)| r.expand(5.0).contains(pos))
                    {
                        self.drag_mode = DragMode::ResizingSelection { handle: h };
                    } else if sel.contains(pos) {
                        if self.tool == ToolKind::Select {
                            let (ix, iy) = self.screen_to_img(pos, screen_rect);
                            let tol = 8.0 * self.img_scale(screen_rect);
                            if let Some(hit_idx) = self
                                .annotations
                                .iter()
                                .rposition(|a| annotations::hit_test_annotation(a, ix, iy, tol))
                            {
                                self.selected_ann = Some(hit_idx);
                                self.drag_mode = DragMode::MovingAnnotation {
                                    idx: hit_idx,
                                    last_img_pos: (ix, iy),
                                };
                            } else {
                                self.selected_ann = None;
                                self.drag_mode = DragMode::MovingSelection {
                                    offset: pos - sel.min,
                                };
                            }
                        } else {
                            self.selected_ann = None;
                            self.start_annotation_drag(pos, screen_rect);
                        }
                    } else if self.tool == ToolKind::Select {
                        self.selected_ann = None;
                        self.drag_mode = DragMode::CreatingSelection { start: pos };
                        self.annotations.clear();
                        self.redo_stack.clear();
                    }
                } else {
                    self.drag_mode = DragMode::CreatingSelection { start: pos };
                }
            }
        }

        if resp.dragged_by(egui::PointerButton::Primary) {
            if let Some(pos) = pointer_pos {
                match self.drag_mode {
                    DragMode::CreatingSelection { start } => {
                        let shift = resp.ctx.input(|i| i.modifiers.shift);
                        let end = if shift {
                            let dx = pos.x - start.x;
                            let dy = pos.y - start.y;
                            let side = dx.abs().max(dy.abs());
                            egui::pos2(
                                start.x + side * if dx >= 0.0 { 1.0 } else { -1.0 },
                                start.y + side * if dy >= 0.0 { 1.0 } else { -1.0 },
                            )
                        } else {
                            pos
                        };
                        self.selection = Some(egui::Rect::from_two_pos(start, end).intersect(screen_rect));
                    }
                    DragMode::MovingSelection { offset } => {
                        if let Some(sel) = self.selection {
                            let size = sel.size();
                            let new_min = egui::pos2(
                                (pos.x - offset.x).clamp(screen_rect.min.x, screen_rect.max.x - size.x),
                                (pos.y - offset.y).clamp(screen_rect.min.y, screen_rect.max.y - size.y),
                            );
                            self.selection = Some(egui::Rect::from_min_size(new_min, size));
                        }
                    }
                    DragMode::ResizingSelection { handle } => {
                        if let Some(mut sel) = self.selection {
                            match handle {
                                ResizeHandle::TopLeft => sel.min = pos,
                                ResizeHandle::Top => sel.min.y = pos.y,
                                ResizeHandle::TopRight => {
                                    sel.min.y = pos.y;
                                    sel.max.x = pos.x;
                                }
                                ResizeHandle::Right => sel.max.x = pos.x,
                                ResizeHandle::BottomRight => sel.max = pos,
                                ResizeHandle::Bottom => sel.max.y = pos.y,
                                ResizeHandle::BottomLeft => {
                                    sel.min.x = pos.x;
                                    sel.max.y = pos.y;
                                }
                                ResizeHandle::Left => sel.min.x = pos.x,
                            }
                            self.selection = Some(egui::Rect::from_two_pos(sel.min, sel.max).intersect(screen_rect));
                        }
                    }
                    DragMode::MovingAnnotation { idx, last_img_pos } => {
                        let (ix, iy) = self.screen_to_img(pos, screen_rect);
                        let dx = ix - last_img_pos.0;
                        let dy = iy - last_img_pos.1;
                        if let Some(ann) = self.annotations.get_mut(idx) {
                            annotations::translate_annotation(ann, dx, dy);
                        }
                        self.drag_mode = DragMode::MovingAnnotation {
                            idx,
                            last_img_pos: (ix, iy),
                        };
                    }
                    DragMode::DrawingAnnotation => {
                        self.update_annotation_drag(pos, screen_rect);
                    }
                    DragMode::None => {}
                }
            }
        }

        if resp.drag_stopped_by(egui::PointerButton::Primary) {
            if self.drag_mode == DragMode::DrawingAnnotation {
                if let Some(ann) = self.in_progress.take() {
                    self.annotations.push(ann);
                    self.redo_stack.clear();
                }
            } else if matches!(self.drag_mode, DragMode::CreatingSelection { .. }) {
                if let Some(sel) = self.selection {
                    if sel.width() < 6.0 || sel.height() < 6.0 {
                        self.selection = None;
                    }
                }
            }
            self.drag_mode = DragMode::None;
        }

        if resp.clicked_by(egui::PointerButton::Primary) {
            if let Some(pos) = pointer_pos {
                if self.selection.is_none() {
                    if let Some(win) = &self.hovered_window {
                        let wrect = egui::Rect::from_min_size(
                            egui::pos2(win.x as f32, win.y as f32),
                            egui::vec2(win.width as f32, win.height as f32),
                        )
                        .intersect(screen_rect);
                        if wrect.width() > 6.0 && wrect.height() > 6.0 {
                            self.selection = Some(wrect);
                        }
                    }
                } else if let Some(sel) = self.selection {
                    if sel.contains(pos) {
                        let (ix, iy) = self.screen_to_img(pos, screen_rect);
                        let img_scale = self.img_scale(screen_rect);
                        match self.tool {
                            ToolKind::Select => {
                                let tol = 8.0 * img_scale;
                                self.selected_ann = self
                                    .annotations
                                    .iter()
                                    .rposition(|a| annotations::hit_test_annotation(a, ix, iy, tol));
                            }
                            ToolKind::Text => {
                                self.commit_pending_text();
                                self.pending_text = Some(PendingText {
                                    screen_pos: pos,
                                    img_pos: (ix, iy),
                                    text: String::new(),
                                    just_opened: true,
                                });
                            }
                            ToolKind::Step => {
                                self.annotations.push(Annotation {
                                    color: PALETTE[self.color_idx],
                                    stroke_width: self.stroke_width * img_scale,
                                    kind: AnnotationKind::Step {
                                        x: ix,
                                        y: iy,
                                        number: self.next_step_num,
                                        radius: (14.0 + self.stroke_width * 1.2) * img_scale,
                                    },
                                });
                                self.redo_stack.clear();
                                self.next_step_num += 1;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn start_annotation_drag(&mut self, pos: egui::Pos2, screen_rect: egui::Rect) {
        let (ix, iy) = self.screen_to_img(pos, screen_rect);
        let scale = self.img_scale(screen_rect);
        let sw = self.stroke_width * scale;
        let color = PALETTE[self.color_idx];

        let kind = match self.tool {
            ToolKind::Rect => AnnotationKind::Rect { x1: ix, y1: iy, x2: ix, y2: iy },
            ToolKind::Ellipse => AnnotationKind::Ellipse { x1: ix, y1: iy, x2: ix, y2: iy },
            ToolKind::Arrow => AnnotationKind::Arrow { x1: ix, y1: iy, x2: ix, y2: iy },
            ToolKind::Brush => AnnotationKind::Brush { points: vec![(ix, iy)] },
            ToolKind::Highlighter => AnnotationKind::Highlighter { points: vec![(ix, iy)] },
            ToolKind::Mosaic => AnnotationKind::Mosaic {
                x1: ix,
                y1: iy,
                x2: ix,
                y2: iy,
                block_size: (12.0 * scale).round() as u32,
            },
            ToolKind::Blur => AnnotationKind::Blur {
                x1: ix,
                y1: iy,
                x2: ix,
                y2: iy,
                radius: (8.0 * scale).round() as u32,
            },
            _ => return,
        };
        self.in_progress = Some(Annotation {
            color,
            stroke_width: sw,
            kind,
        });
        self.drag_mode = DragMode::DrawingAnnotation;
    }

    fn update_annotation_drag(&mut self, pos: egui::Pos2, screen_rect: egui::Rect) {
        let (ix, iy) = self.screen_to_img(pos, screen_rect);
        if let Some(ann) = &mut self.in_progress {
            match &mut ann.kind {
                AnnotationKind::Rect { x2, y2, .. }
                | AnnotationKind::Ellipse { x2, y2, .. }
                | AnnotationKind::Arrow { x2, y2, .. }
                | AnnotationKind::Mosaic { x2, y2, .. }
                | AnnotationKind::Blur { x2, y2, .. } => {
                    *x2 = ix;
                    *y2 = iy;
                }
                AnnotationKind::Brush { points } | AnnotationKind::Highlighter { points } => {
                    if let Some(&last) = points.last() {
                        if (last.0 - ix).hypot(last.1 - iy) > 2.0 {
                            points.push((ix, iy));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn effect_key(rgba: &RgbaImage, ann: &Annotation) -> Option<[i32; 6]> {
        let (x1, y1, x2, y2, is_mosaic, param) = match ann.kind {
            AnnotationKind::Mosaic { x1, y1, x2, y2, block_size } => (x1, y1, x2, y2, 1, block_size as i32),
            AnnotationKind::Blur { x1, y1, x2, y2, radius } => (x1, y1, x2, y2, 0, radius as i32),
            _ => return None,
        };
        let cx = x1.min(x2).floor().max(0.0) as i32;
        let cy = y1.min(y2).floor().max(0.0) as i32;
        let cw = (x1.max(x2).ceil() as i32 - cx).max(1).min(rgba.width() as i32 - cx);
        let ch = (y1.max(y2).ceil() as i32 - cy).max(1).min(rgba.height() as i32 - cy);
        if cw <= 1 || ch <= 1 {
            return None;
        }
        Some([cx, cy, cw, ch, is_mosaic, param])
    }

    fn ensure_effect_cached(
        rgba: &RgbaImage,
        cache: &mut HashMap<[i32; 6], egui::TextureHandle>,
        ctx: &egui::Context,
        ann: &Annotation,
    ) {
        let Some(key) = Self::effect_key(rgba, ann) else {
            return;
        };
        if cache.contains_key(&key) {
            return;
        }
        let [cx, cy, cw, ch, is_mosaic, param] = key;
        let mut patch = imageops::crop_imm(rgba, cx as u32, cy as u32, cw as u32, ch as u32).to_image();
        if is_mosaic == 1 {
            annotations::apply_mosaic(&mut patch, 0.0, 0.0, cw as f32, ch as f32, param as u32);
        } else {
            annotations::apply_blur(&mut patch, 0.0, 0.0, cw as f32, ch as f32, param as u32);
        }
        let color_image = egui::ColorImage::from_rgba_unmultiplied([cw as usize, ch as usize], patch.as_raw());
        let opts = if is_mosaic == 1 { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
        let tex = ctx.load_texture(format!("effect_{cx}_{cy}_{cw}_{ch}_{is_mosaic}"), color_image, opts);
        cache.insert(key, tex);
    }

    fn paint_annotation(&self, painter: &egui::Painter, ann: &Annotation, screen_rect: egui::Rect) {
        let color = egui::Color32::from_rgba_unmultiplied(
            ann.color[0],
            ann.color[1],
            ann.color[2],
            ann.color[3],
        );
        let sw = ann.stroke_width / self.img_scale(screen_rect).max(0.1);
        let stroke = egui::Stroke::new(sw, color);

        match &ann.kind {
            AnnotationKind::Rect { x1, y1, x2, y2 } => {
                let r = egui::Rect::from_two_pos(
                    self.img_to_screen(*x1, *y1, screen_rect),
                    self.img_to_screen(*x2, *y2, screen_rect),
                );
                painter.rect_stroke(r, 0.0, stroke);
            }
            AnnotationKind::Ellipse { x1, y1, x2, y2 } => {
                let r = egui::Rect::from_two_pos(
                    self.img_to_screen(*x1, *y1, screen_rect),
                    self.img_to_screen(*x2, *y2, screen_rect),
                );
                let center = r.center();
                let rx = r.width() * 0.5;
                let ry = r.height() * 0.5;
                let pts: Vec<egui::Pos2> = (0..=48)
                    .map(|i| {
                        let a = (i as f32 / 48.0) * std::f32::consts::TAU;
                        egui::pos2(center.x + rx * a.cos(), center.y + ry * a.sin())
                    })
                    .collect();
                painter.add(egui::Shape::line(pts, stroke));
            }
            AnnotationKind::Arrow { x1, y1, x2, y2 } => {
                let p1 = self.img_to_screen(*x1, *y1, screen_rect);
                let p2 = self.img_to_screen(*x2, *y2, screen_rect);
                let d = p2 - p1;
                let len = d.length();
                if len >= 2.0 {
                    let u = d / len;
                    let head_len = (sw * 4.2).clamp(12.0, len * 0.45);
                    let head_hw = head_len * 0.48;
                    let shaft_end = p2 - u * (head_len * 0.65);
                    painter.line_segment([p1, shaft_end], stroke);
                    let base = p2 - u * head_len;
                    let perp = egui::vec2(-u.y * head_hw, u.x * head_hw);
                    painter.add(egui::Shape::convex_polygon(
                        vec![p2, base + perp, base - perp],
                        color,
                        egui::Stroke::NONE,
                    ));
                }
            }
            AnnotationKind::Brush { points } => {
                if points.len() >= 2 {
                    let pts: Vec<egui::Pos2> = points
                        .iter()
                        .map(|&(px, py)| self.img_to_screen(px, py, screen_rect))
                        .collect();
                    painter.add(egui::Shape::line(pts, stroke));
                }
            }
            AnnotationKind::Highlighter { points } => {
                if points.len() >= 2 {
                    let hl_color = egui::Color32::from_rgba_unmultiplied(
                        ann.color[0],
                        ann.color[1],
                        ann.color[2],
                        105,
                    );
                    let hl_stroke = egui::Stroke::new(sw * 4.5, hl_color);
                    let pts: Vec<egui::Pos2> = points
                        .iter()
                        .map(|&(px, py)| self.img_to_screen(px, py, screen_rect))
                        .collect();
                    painter.add(egui::Shape::line(pts, hl_stroke));
                }
            }
            AnnotationKind::Mosaic {
                x1,
                y1,
                x2,
                y2,
                block_size,
            } => {
                let min_x = x1.min(*x2);
                let max_x = x1.max(*x2);
                let min_y = y1.min(*y2);
                let max_y = y1.max(*y2);
                let bs = (*block_size).max(8) as f32;
                let mut iy = min_y;
                while iy < max_y {
                    let mut ix = min_x;
                    while ix < max_x {
                        let cx = ((ix + bs * 0.5) as u32).min(self.rgba.width().saturating_sub(1));
                        let cy = ((iy + bs * 0.5) as u32).min(self.rgba.height().saturating_sub(1));
                        let p = self.rgba.get_pixel(cx, cy);
                        let cell_r = egui::Rect::from_two_pos(
                            self.img_to_screen(ix, iy, screen_rect),
                            self.img_to_screen((ix + bs).min(max_x), (iy + bs).min(max_y), screen_rect),
                        );
                        painter.rect_filled(cell_r, 0.0, egui::Color32::from_rgb(p[0], p[1], p[2]));
                        ix += bs;
                    }
                    iy += bs;
                }
            }
            AnnotationKind::Blur { x1, y1, x2, y2, .. } => {
                // Live coarse-block frosted preview in overlay; full separable blur rendered on export
                let min_x = x1.min(*x2);
                let max_x = x1.max(*x2);
                let min_y = y1.min(*y2);
                let max_y = y1.max(*y2);
                let bs = 18.0_f32 * self.img_scale(screen_rect);
                let mut iy = min_y;
                while iy < max_y {
                    let mut ix = min_x;
                    while ix < max_x {
                        let cx = ((ix + bs * 0.5) as u32).min(self.rgba.width().saturating_sub(1));
                        let cy = ((iy + bs * 0.5) as u32).min(self.rgba.height().saturating_sub(1));
                        let p = self.rgba.get_pixel(cx, cy);
                        let cell_r = egui::Rect::from_two_pos(
                            self.img_to_screen(ix, iy, screen_rect),
                            self.img_to_screen((ix + bs).min(max_x), (iy + bs).min(max_y), screen_rect),
                        );
                        painter.rect_filled(
                            cell_r,
                            0.0,
                            egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], 220),
                        );
                        ix += bs;
                    }
                    iy += bs;
                }
                let r = egui::Rect::from_two_pos(
                    self.img_to_screen(min_x, min_y, screen_rect),
                    self.img_to_screen(max_x, max_y, screen_rect),
                );
                painter.rect_stroke(
                    r,
                    0.0,
                    egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(150)),
                );
            }
            AnnotationKind::Text {
                x,
                y,
                content,
                font_size,
            } => {
                let p = self.img_to_screen(*x, *y, screen_rect);
                let fs = font_size / self.img_scale(screen_rect).max(0.1);
                painter.text(
                    p + egui::vec2(1.0, 1.0),
                    egui::Align2::LEFT_TOP,
                    content,
                    egui::FontId::proportional(fs),
                    egui::Color32::from_black_alpha(180),
                );
                painter.text(
                    p,
                    egui::Align2::LEFT_TOP,
                    content,
                    egui::FontId::proportional(fs),
                    color,
                );
            }
            AnnotationKind::Step {
                x,
                y,
                number,
                radius,
            } => {
                let p = self.img_to_screen(*x, *y, screen_rect);
                let r = radius / self.img_scale(screen_rect).max(0.1);
                painter.circle_filled(p, r, color);
                painter.text(
                    p,
                    egui::Align2::CENTER_CENTER,
                    number.to_string(),
                    egui::FontId::proportional(r * 1.25),
                    egui::Color32::WHITE,
                );
            }
        }
    }

    fn draw_magnifier(&self, painter: &egui::Painter, pos: egui::Pos2, screen_rect: egui::Rect) {
        let (ix, iy) = self.screen_to_img(pos, screen_rect);
        let px = (ix as i32).clamp(0, self.rgba.width() as i32 - 1);
        let py = (iy as i32).clamp(0, self.rgba.height() as i32 - 1);

        let grid_r = 7_i32;
        let cell = 7.0_f32;
        let box_size = (grid_r * 2 + 1) as f32 * cell;
        let mut origin = pos + egui::vec2(18.0, 18.0);
        if origin.x + box_size + 12.0 > screen_rect.max.x {
            origin.x = pos.x - box_size - 18.0;
        }
        if origin.y + box_size + 46.0 > screen_rect.max.y {
            origin.y = pos.y - box_size - 52.0;
        }

        let box_rect = egui::Rect::from_min_size(origin, egui::vec2(box_size, box_size));
        painter.rect_filled(
            box_rect.expand(2.0),
            4.0,
            egui::Color32::from_black_alpha(220),
        );

        for dy in -grid_r..=grid_r {
            for dx in -grid_r..=grid_r {
                let sx = (px + dx).clamp(0, self.rgba.width() as i32 - 1) as u32;
                let sy = (py + dy).clamp(0, self.rgba.height() as i32 - 1) as u32;
                let p = self.rgba.get_pixel(sx, sy);
                let cell_rect = egui::Rect::from_min_size(
                    egui::pos2(
                        origin.x + (dx + grid_r) as f32 * cell,
                        origin.y + (dy + grid_r) as f32 * cell,
                    ),
                    egui::vec2(cell, cell),
                );
                painter.rect_filled(
                    cell_rect,
                    0.0,
                    egui::Color32::from_rgb(p[0], p[1], p[2]),
                );
            }
        }

        let center_rect = egui::Rect::from_min_size(
            egui::pos2(
                origin.x + grid_r as f32 * cell,
                origin.y + grid_r as f32 * cell,
            ),
            egui::vec2(cell, cell),
        );
        painter.rect_stroke(
            center_rect,
            0.0,
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(56, 189, 248)),
        );
        painter.rect_stroke(
            box_rect,
            2.0,
            egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
        );

        let cp = self.rgba.get_pixel(px as u32, py as u32);
        let hex = format!("#{:02X}{:02X}{:02X}", cp[0], cp[1], cp[2]);
        let info = format!("({px},{py}) {hex} [C复制]");
        let info_rect = egui::Rect::from_min_size(
            egui::pos2(origin.x - 2.0, origin.y + box_size + 4.0),
            egui::vec2(box_size + 4.0, 22.0),
        );
        painter.rect_filled(info_rect, 3.0, egui::Color32::from_black_alpha(210));
        painter.text(
            info_rect.center(),
            egui::Align2::CENTER_CENTER,
            info,
            egui::FontId::monospace(10.5),
            egui::Color32::WHITE,
        );
    }

    fn draw_pending_text_input(&mut self, ctx: &egui::Context) {
        let mut commit = false;
        if let Some(pt) = &mut self.pending_text {
            egui::Area::new(egui::Id::new("pending_text_area"))
                .fixed_pos(pt.screen_pos)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_black_alpha(200))
                        .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(56, 189, 248)))
                        .rounding(4.0)
                        .inner_margin(4.0)
                        .show(ui, |ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut pt.text)
                                    .hint_text("输入文字，Enter 确认")
                                    .desired_width(200.0),
                            );
                            if pt.just_opened {
                                resp.request_focus();
                                pt.just_opened = false;
                            }
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                commit = true;
                            }
                        });
                });
        }
        if commit {
            self.commit_pending_text();
        }
    }

    fn draw_toolbar(&mut self, ctx: &egui::Context, sel: egui::Rect, screen_rect: egui::Rect) {
        let tb_width = 710.0_f32;
        let tb_height = 72.0_f32;
        let mut tx = sel.max.x - tb_width;
        if tx < screen_rect.min.x + 8.0 {
            tx = sel.min.x.max(screen_rect.min.x + 8.0);
        }
        if tx + tb_width > screen_rect.max.x - 8.0 {
            tx = (screen_rect.max.x - tb_width - 8.0).max(8.0);
        }

        let mut ty = sel.max.y + 10.0;
        if ty + tb_height > screen_rect.max.y - 8.0 {
            ty = sel.min.y - tb_height - 10.0;
            if ty < screen_rect.min.y + 8.0 {
                ty = (sel.max.y - tb_height - 10.0).max(8.0);
            }
        }

        egui::Area::new(egui::Id::new("snappy_toolbar"))
            .fixed_pos(egui::pos2(tx, ty))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(15, 23, 42, 235))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        egui::Color32::from_rgba_unmultiplied(148, 163, 184, 70),
                    ))
                    .rounding(10.0)
                    .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                        ui.horizontal(|ui| {
                            let tools = [
                                (ToolKind::Select, "选区", "V"),
                                (ToolKind::Rect, "矩形", "R"),
                                (ToolKind::Ellipse, "椭圆", "E"),
                                (ToolKind::Arrow, "箭头", "A"),
                                (ToolKind::Brush, "画笔", "B"),
                                (ToolKind::Highlighter, "荧光", "H"),
                                (ToolKind::Mosaic, "马赛克", "M"),
                                (ToolKind::Blur, "模糊", "L"),
                                (ToolKind::Text, "文字", "T"),
                                (ToolKind::Step, "序号", "N"),
                            ];
                            for (tk, label, key) in tools {
                                let active = self.tool == tk;
                                let btn = egui::Button::new(
                                    egui::RichText::new(label).size(12.5).color(if active {
                                        egui::Color32::WHITE
                                    } else {
                                        egui::Color32::from_rgb(203, 213, 225)
                                    }),
                                )
                                .fill(if active {
                                    egui::Color32::from_rgb(14, 165, 233)
                                } else {
                                    egui::Color32::from_rgba_unmultiplied(30, 41, 59, 180)
                                })
                                .rounding(6.0);
                                if ui.add(btn).on_hover_text(format!("快捷键: {key}")).clicked() {
                                    self.commit_pending_text();
                                    self.tool = tk;
                                    if tk != ToolKind::Select {
                                        self.selected_ann = None;
                                    }
                                }
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    !self.annotations.is_empty(),
                                    egui::Button::new("撤销").rounding(6.0),
                                )
                                .on_hover_text("Ctrl+Z")
                                .clicked()
                            {
                                if let Some(last) = self.annotations.pop() {
                                    self.redo_stack.push(last);
                                    self.selected_ann = None;
                                }
                            }
                            if ui
                                .add_enabled(
                                    !self.redo_stack.is_empty(),
                                    egui::Button::new("重做").rounding(6.0),
                                )
                                .on_hover_text("Ctrl+Y")
                                .clicked()
                            {
                                if let Some(ann) = self.redo_stack.pop() {
                                    self.annotations.push(ann);
                                }
                            }
                        });

                        ui.add_space(4.0);

                        ui.horizontal(|ui| {
                            for (idx, c) in PALETTE.iter().enumerate() {
                                let col = egui::Color32::from_rgb(c[0], c[1], c[2]);
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(16.0, 16.0),
                                    egui::Sense::click(),
                                );
                                ui.painter().circle_filled(rect.center(), 6.5, col);
                                if self.color_idx == idx {
                                    ui.painter().circle_stroke(
                                        rect.center(),
                                        8.5,
                                        egui::Stroke::new(2.0_f32, egui::Color32::WHITE),
                                    );
                                }
                                if resp.clicked() {
                                    self.color_idx = idx;
                                }
                            }

                            ui.separator();
                            for (w, lbl) in [(1.8_f32, "细"), (2.8_f32, "中"), (5.0_f32, "粗")] {
                                let active = (self.stroke_width - w).abs() < 0.4;
                                let btn = egui::Button::new(
                                    egui::RichText::new(lbl).size(12.0).color(if active {
                                        egui::Color32::WHITE
                                    } else {
                                        egui::Color32::from_rgb(203, 213, 225)
                                    }),
                                )
                                .fill(if active {
                                    egui::Color32::from_rgb(51, 65, 85)
                                } else {
                                    egui::Color32::TRANSPARENT
                                })
                                .rounding(5.0);
                                if ui.add(btn).clicked() {
                                    self.stroke_width = w;
                                }
                            }

                            ui.separator();
                            let b_btn = egui::Button::new(
                                egui::RichText::new("美化").size(12.0).color(if self.beautify_enabled {
                                    egui::Color32::WHITE
                                } else {
                                    egui::Color32::from_rgb(203, 213, 225)
                                }),
                            )
                            .fill(if self.beautify_enabled {
                                egui::Color32::from_rgb(168, 85, 247)
                            } else {
                                egui::Color32::from_rgba_unmultiplied(30, 41, 59, 180)
                            })
                            .rounding(6.0);
                            if ui
                                .add(b_btn)
                                .on_hover_text("开启/切换圆角阴影渐变背景 (右键切换配色)")
                                .clicked()
                            {
                                self.beautify_enabled = !self.beautify_enabled;
                            }
                            if self.beautify_enabled {
                                if ui.button("配色").clicked() {
                                    self.beautify_preset = match self.beautify_preset {
                                        GradientPreset::Ocean => GradientPreset::Sunset,
                                        GradientPreset::Sunset => GradientPreset::Mint,
                                        GradientPreset::Mint => GradientPreset::Slate,
                                        GradientPreset::Slate => GradientPreset::Ocean,
                                    };
                                }
                            }

                            if ui.add(egui::Button::new("长截图").rounding(6.0)).clicked() {
                                self.action_scroll_capture(ctx);
                            }
                            if ui
                                .add(egui::Button::new("脱敏").rounding(6.0))
                                .on_hover_text("自动识别密钥/手机/邮箱/IP并打码")
                                .clicked()
                            {
                                self.action_auto_redact(ctx, screen_rect);
                            }
                            if ui.add(egui::Button::new("OCR").rounding(6.0)).on_hover_text("Ctrl+O").clicked() {
                                self.action_ocr(ctx, screen_rect);
                            }
                            if ui.add(egui::Button::new("贴图").rounding(6.0)).on_hover_text("Ctrl+P").clicked() {
                                self.action_pin_and_exit(ctx, screen_rect);
                            }
                            if ui.add(egui::Button::new("保存").rounding(6.0)).on_hover_text("Ctrl+S").clicked() {
                                self.action_save_and_exit(ctx, screen_rect);
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("复制 ✓").color(egui::Color32::WHITE),
                                    )
                                    .fill(egui::Color32::from_rgb(14, 165, 233))
                                    .rounding(6.0),
                                )
                                .on_hover_text("Enter 或双击选区")
                                .clicked()
                            {
                                self.action_copy_and_exit(ctx, screen_rect);
                            }
                            if ui.add(egui::Button::new("⚙").rounding(6.0)).on_hover_text("设置").clicked() {
                                self.show_settings = !self.show_settings;
                            }
                            if ui.add(egui::Button::new("取消").rounding(6.0)).on_hover_text("Esc").clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    });
            });
    }
}

fn selection_handles(sel: egui::Rect) -> [(ResizeHandle, egui::Rect); 8] {
    let s = 8.0;
    let sz = egui::vec2(s, s);
    let c = sel.center();
    [
        (ResizeHandle::TopLeft, egui::Rect::from_center_size(sel.left_top(), sz)),
        (ResizeHandle::Top, egui::Rect::from_center_size(egui::pos2(c.x, sel.top()), sz)),
        (ResizeHandle::TopRight, egui::Rect::from_center_size(sel.right_top(), sz)),
        (ResizeHandle::Right, egui::Rect::from_center_size(egui::pos2(sel.right(), c.y), sz)),
        (ResizeHandle::BottomRight, egui::Rect::from_center_size(sel.right_bottom(), sz)),
        (ResizeHandle::Bottom, egui::Rect::from_center_size(egui::pos2(c.x, sel.bottom()), sz)),
        (ResizeHandle::BottomLeft, egui::Rect::from_center_size(sel.left_bottom(), sz)),
        (ResizeHandle::Left, egui::Rect::from_center_size(egui::pos2(sel.left(), c.y), sz)),
    ]
}
