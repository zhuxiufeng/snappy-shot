use crate::{annotations, history, ocr};
use eframe::egui;
use image::imageops::FilterType;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

struct HistoryEntry {
    path: PathBuf,
    label: String,
    dims: (u32, u32),
    texture: egui::TextureHandle,
}

pub fn run_gallery_window() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SnappyShot 历史截图画廊")
            .with_inner_size([820.0, 560.0])
            .with_resizable(true),
        ..Default::default()
    };

    eframe::run_native(
        "SnappyShot 历史截图画廊",
        options,
        Box::new(|cc| {
            if let Some(bytes) = annotations::load_system_cjk_font_bytes() {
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

            let mut entries = Vec::new();
            for (idx, path) in history::list_history().into_iter().enumerate() {
                if let Ok(dyn_img) = image::open(&path) {
                    let dims = (dyn_img.width(), dyn_img.height());
                    let thumb = dyn_img.resize(240, 150, FilterType::Triangle).to_rgba8();
                    let ci = egui::ColorImage::from_rgba_unmultiplied(
                        [thumb.width() as usize, thumb.height() as usize],
                        thumb.as_raw(),
                    );
                    let tex = cc.egui_ctx.load_texture(
                        format!("hist_{idx}"),
                        ci,
                        egui::TextureOptions::LINEAR,
                    );
                    let label = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("shot")
                        .to_string();
                    entries.push(HistoryEntry {
                        path,
                        label,
                        dims,
                        texture: tex,
                    });
                }
            }

            Ok(Box::new(GalleryApp {
                entries,
                toast: None,
            }))
        }),
    )
}

struct GalleryApp {
    entries: Vec<HistoryEntry>,
    toast: Option<(String, Instant)>,
}

impl GalleryApp {
    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }
}

impl eframe::App for GalleryApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(format!("最近截图历史（{} 张）", self.entries.len()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("清空全部").clicked() {
                        for e in &self.entries {
                            let _ = std::fs::remove_file(&e.path);
                        }
                        self.entries.clear();
                        self.show_toast("已清空历史记录");
                    }
                });
            });
            ui.separator();

            if self.entries.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label("暂无历史截图，按 Print 或 Ctrl+Alt+A 开始截图。");
                });
            } else {
                let mut delete_idx: Option<usize> = None;
                let mut toast_msg: Option<String> = None;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let cols = ((ui.available_width() / 260.0).floor() as usize).max(1);
                    egui::Grid::new("history_grid")
                        .spacing([12.0, 12.0])
                        .show(ui, |ui| {
                            for (idx, entry) in self.entries.iter().enumerate() {
                                egui::Frame::none()
                                    .fill(egui::Color32::from_rgb(30, 41, 59))
                                    .stroke(egui::Stroke::new(
                                        1.0_f32,
                                        egui::Color32::from_rgb(51, 65, 85),
                                    ))
                                    .rounding(8.0)
                                    .inner_margin(8.0)
                                    .show(ui, |ui| {
                                        ui.set_width(240.0);
                                        let size = entry.texture.size_vec2();
                                        let scale = (224.0 / size.x).min(140.0 / size.y).min(1.0);
                                        ui.add(egui::Image::new((
                                            entry.texture.id(),
                                            size * scale,
                                        )));
                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} ({}×{})",
                                                entry.label, entry.dims.0, entry.dims.1
                                            ))
                                            .size(11.5)
                                            .color(egui::Color32::from_rgb(203, 213, 225)),
                                        );
                                        ui.horizontal(|ui| {
                                            if ui.button("贴图").clicked() {
                                                if let Ok(exe) = std::env::current_exe() {
                                                    let _ = Command::new(exe)
                                                        .arg("--pin")
                                                        .arg(&entry.path)
                                                        .spawn();
                                                }
                                            }
                                            if ui.button("复制").clicked() {
                                                if let Ok(img) = image::open(&entry.path) {
                                                    if ocr::copy_png_to_clipboard(&img.to_rgba8())
                                                        .is_ok()
                                                    {
                                                        toast_msg = Some("已复制到剪贴板".to_string());
                                                    }
                                                }
                                            }
                                            if ui.button("OCR").clicked() {
                                                if let Ok(img) = image::open(&entry.path) {
                                                    match ocr::run_ocr_on_image(&img.to_rgba8()) {
                                                        Ok(_) => toast_msg = Some("OCR 已复制文字".to_string()),
                                                        Err(e) => {
                                                            toast_msg = Some(format!("OCR: {e}"));
                                                        }
                                                    }
                                                }
                                            }
                                            if ui.button("删").clicked() {
                                                delete_idx = Some(idx);
                                            }
                                        });
                                    });
                                if (idx + 1) % cols == 0 {
                                    ui.end_row();
                                }
                            }
                        });
                });
                if let Some(m) = toast_msg {
                    self.show_toast(m);
                }
                if let Some(idx) = delete_idx {
                    let removed = self.entries.remove(idx);
                    let _ = std::fs::remove_file(removed.path);
                }
            }
        });

        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(2) {
                egui::Area::new(egui::Id::new("gallery_toast"))
                    .anchor(egui::Align2::CENTER_TOP, [0.0, 12.0])
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_black_alpha(210))
                            .rounding(6.0)
                            .inner_margin(egui::Margin::symmetric(12.0, 6.0))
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
