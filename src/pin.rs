use crate::{beautify, dbus_client, ocr};
use eframe::egui;
use image::RgbaImage;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub fn run_pin_window(image_path: PathBuf) -> eframe::Result<()> {
    let rgba = image::open(&image_path)
        .expect("Failed to open pinned image")
        .to_rgba8();
    if image_path.starts_with(std::env::temp_dir()) {
        let _ = std::fs::remove_file(&image_path);
    }

    let img_w = rgba.width() as f32;
    let img_h = rgba.height() as f32;
    let title = format!("SnappyShot Pin #{}", std::process::id());
    let app_title = title.clone();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_decorations(false)
            .with_inner_size([img_w.clamp(80.0, 1400.0), img_h.clamp(60.0, 900.0)])
            .with_resizable(true)
            .with_always_on_top(),
        ..Default::default()
    };

    eframe::run_native(
        &app_title.clone(),
        options,
        Box::new(move |cc| {
            if let Some(bytes) = crate::annotations::load_system_cjk_font_bytes() {
                let mut fonts = egui::FontDefinitions::default();
                fonts.font_data.insert(
                    "cjk_font".to_owned(),
                    egui::FontData::from_owned(bytes.to_vec()),
                );
                if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                    fam.push("cjk_font".to_owned());
                }
                cc.egui_ctx.set_fonts(fonts);
            }

            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            let texture = cc.egui_ctx.load_texture(
                "pinned_image",
                color_image,
                egui::TextureOptions::LINEAR,
            );
            Ok(Box::new(PinApp {
                rgba,
                texture,
                window_title: app_title,
                scale: 1.0,
                opacity: 1.0,
                click_through: false,
                pin_requested: false,
                toast: None,
                ocr_result: None,
            }))
        }),
    )
}

struct PinApp {
    rgba: RgbaImage,
    texture: egui::TextureHandle,
    window_title: String,
    scale: f32,
    opacity: f32,
    click_through: bool,
    pin_requested: bool,
    toast: Option<(String, Instant)>,
    ocr_result: Option<String>,
}

impl PinApp {
    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn save_image(&mut self) {
        let dir = dirs::picture_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
            .join("Screenshots");
        let _ = std::fs::create_dir_all(&dir);
        let filename = format!(
            "SnappyShot_Pin_{}.png",
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        );
        let path = dir.join(filename);
        match self.rgba.save(&path) {
            Ok(_) => self.show_toast(format!("已保存: {}", path.display())),
            Err(e) => self.show_toast(format!("保存失败: {e}")),
        }
    }
}

impl eframe::App for PinApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.pin_requested {
            self.pin_requested = true;
            let title_clone = self.window_title.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(80));
                dbus_client::pin_window(&title_clone);
            });
        }

        let close_pressed = ctx.input(|i| {
            i.key_pressed(egui::Key::Escape)
                || (i.key_pressed(egui::Key::Q) && !i.modifiers.any())
        });
        if close_pressed {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::C)) {
            match ocr::copy_png_to_clipboard(&self.rgba) {
                Ok(_) => self.show_toast("已复制到剪贴板"),
                Err(e) => self.show_toast(format!("复制失败: {e}")),
            }
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
            self.save_image();
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::O)) {
            match ocr::run_ocr_on_image(&self.rgba) {
                Ok(t) => {
                    self.ocr_result = Some(t);
                    self.show_toast("OCR 识别成功，已复制文字");
                }
                Err(e) => self.show_toast(format!("OCR: {e}")),
            }
        }

        let (scroll_y, ctrl_held) = ctx.input(|i| (i.smooth_scroll_delta.y, i.modifiers.ctrl));
        if scroll_y.abs() > 0.5 {
            if ctrl_held {
                self.opacity = (self.opacity + scroll_y * 0.002).clamp(0.25, 1.0);
            } else {
                let factor = if scroll_y > 0.0 { 1.08 } else { 1.0 / 1.08 };
                self.scale = (self.scale * factor).clamp(0.2, 4.0);
                let ppp = ctx.pixels_per_point();
                let new_w = (self.rgba.width() as f32 / ppp) * self.scale;
                let new_h = (self.rgba.height() as f32 / ppp) * self.scale;
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                    new_w.max(60.0),
                    new_h.max(40.0),
                )));
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let tint = egui::Color32::from_white_alpha((self.opacity * 255.0) as u8);
                ui.painter().image(
                    self.texture.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    tint,
                );
                ui.painter().rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(56, 189, 248)),
                );

                let resp = ui.interact(rect, ui.id().with("pin_drag"), egui::Sense::click_and_drag());
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if resp.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }

                resp.context_menu(|ui| {
                    if ui.button("复制图片 (Ctrl+C)").clicked() {
                        match ocr::copy_png_to_clipboard(&self.rgba) {
                            Ok(_) => self.show_toast("已复制到剪贴板"),
                            Err(e) => self.show_toast(format!("复制失败: {e}")),
                        }
                        ui.close_menu();
                    }
                    if ui.button("OCR 识别文字 (Ctrl+O)").clicked() {
                        match ocr::run_ocr_on_image(&self.rgba) {
                            Ok(t) => {
                                self.ocr_result = Some(t);
                                self.show_toast("OCR 识别成功，已复制文字");
                            }
                            Err(e) => self.show_toast(format!("OCR: {e}")),
                        }
                        ui.close_menu();
                    }
                    if ui.button("圆角阴影美化并复制").clicked() {
                        let nice = beautify::apply_beautify(
                            &self.rgba,
                            36,
                            12.0,
                            beautify::GradientPreset::Ocean,
                        );
                        match ocr::copy_png_to_clipboard(&nice) {
                            Ok(_) => self.show_toast("已美化并复制到剪贴板"),
                            Err(e) => self.show_toast(format!("复制失败: {e}")),
                        }
                        ui.close_menu();
                    }
                    if ui.button("保存图片 (Ctrl+S)").clicked() {
                        self.save_image();
                        ui.close_menu();
                    }
                    let ct_label = if self.click_through {
                        "关闭鼠标穿透"
                    } else {
                        "开启鼠标穿透 (半透明)"
                    };
                    if ui.button(ct_label).clicked() {
                        self.click_through = !self.click_through;
                        dbus_client::set_window_click_through(&self.window_title, self.click_through);
                        ui.close_menu();
                    }
                    if ui.button("重置 100% 缩放").clicked() {
                        self.scale = 1.0;
                        let ppp = ctx.pixels_per_point();
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                            self.rgba.width() as f32 / ppp,
                            self.rgba.height() as f32 / ppp,
                        )));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("关闭贴图 (Esc)").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close_menu();
                    }
                });

                if let Some((msg, at)) = &self.toast {
                    if at.elapsed() < Duration::from_secs(2) {
                        let badge_pos = rect.left_top() + egui::vec2(8.0, 8.0);
                        let galley = ui.painter().layout_no_wrap(
                            msg.clone(),
                            egui::FontId::proportional(13.0),
                            egui::Color32::WHITE,
                        );
                        let bg_rect = egui::Rect::from_min_size(
                            badge_pos,
                            galley.size() + egui::vec2(14.0, 8.0),
                        );
                        ui.painter().rect_filled(
                            bg_rect,
                            4.0,
                            egui::Color32::from_black_alpha(190),
                        );
                        ui.painter()
                            .galley(badge_pos + egui::vec2(7.0, 4.0), galley, egui::Color32::WHITE);
                        ctx.request_repaint_after(Duration::from_millis(100));
                    } else {
                        self.toast = None;
                    }
                }
            });

        if let Some(text) = self.ocr_result.clone() {
            egui::Window::new("OCR 结果（已复制）")
                .collapsible(false)
                .default_width(280.0)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        let mut buf = text.clone();
                        ui.add(egui::TextEdit::multiline(&mut buf).desired_width(f32::INFINITY));
                    });
                    if ui.button("关闭").clicked() {
                        self.ocr_result = None;
                    }
                });
        }
    }
}
