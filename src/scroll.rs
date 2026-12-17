use crate::{dbus_client, history, ocr};
use eframe::egui;
use image::{imageops, RgbaImage};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

struct ScrollState {
    stitched: Option<RgbaImage>,
    prev_frame: Option<RgbaImage>,
    frames_count: usize,
    status: String,
}

pub fn run_scroll_capture(x: i32, y: i32, width: i32, height: i32) -> eframe::Result<()> {
    let running = Arc::new(AtomicBool::new(true));
    let state = Arc::new(Mutex::new(ScrollState {
        stitched: None,
        prev_frame: None,
        frames_count: 0,
        status: "请向下滚动目标窗口...".to_string(),
    }));

    let run_clone = running.clone();
    let state_clone = state.clone();
    std::thread::spawn(move || {
        let tmp_path = std::env::temp_dir().join(format!("snappy_scroll_{}.png", std::process::id()));
        let tmp_str = tmp_path.to_string_lossy().to_string();

        while run_clone.load(Ordering::Relaxed) {
            if dbus_client::capture_area(x, y, width, height, &tmp_str).is_ok() {
                if let Ok(dyn_img) = image::open(&tmp_path) {
                    let frame = dyn_img.to_rgba8();
                    let mut st = state_clone.lock().unwrap();
                    if st.prev_frame.is_none() {
                        st.stitched = Some(frame.clone());
                        st.prev_frame = Some(frame);
                        st.frames_count = 1;
                        st.status = "已捕获首帧，请继续向下滚动...".to_string();
                    } else if let Some(prev) = st.prev_frame.clone() {
                        if let Some(dy) = find_vertical_scroll_offset(&prev, &frame) {
                            if dy > 6 {
                                if let Some(new_h) = st.stitched.as_mut().map(|stitched| {
                                    *stitched = append_bottom_strip(stitched, &frame, dy);
                                    stitched.height()
                                }) {
                                    st.prev_frame = Some(frame);
                                    st.frames_count += 1;
                                    st.status = format!(
                                        "已拼接 {} 帧 (高度 {} px)",
                                        st.frames_count,
                                        new_h
                                    );
                                }
                            }
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(320));
        }
        let _ = std::fs::remove_file(&tmp_path);
    });

    let title = format!("SnappyShot Scroll #{}", std::process::id());
    let app_title = title.clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_decorations(false)
            .with_inner_size([320.0, 96.0])
            .with_always_on_top(),
        ..Default::default()
    };

    eframe::run_native(
        &app_title.clone(),
        options,
        Box::new(move |_cc| {
            let t = app_title.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(80));
                dbus_client::pin_window(&t);
            });
            Ok(Box::new(ScrollApp {
                running,
                state,
                done_msg: None,
            }))
        }),
    )
}

struct ScrollApp {
    running: Arc<AtomicBool>,
    state: Arc<Mutex<ScrollState>>,
    done_msg: Option<String>,
}

impl ScrollApp {
    fn finish_and_copy(&mut self, ctx: &egui::Context) {
        self.running.store(false, Ordering::Relaxed);
        let img_opt = self.state.lock().unwrap().stitched.clone();
        if let Some(img) = img_opt {
            let _ = history::push_history(&img);
            match ocr::copy_png_to_clipboard(&img) {
                Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.done_msg = Some(format!("复制失败: {e}")),
            }
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for ScrollApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter)) {
            self.finish_and_copy(ctx);
            return;
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(15, 23, 42, 240))
                    .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(56, 189, 248)))
                    .rounding(8.0)
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0)),
            )
            .show(ctx, |ui| {
                let status = self.state.lock().unwrap().status.clone();
                ui.horizontal(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(56, 189, 248), "长截图录制中");
                    let drag = ui.interact(ui.max_rect(), ui.id().with("scroll_drag"), egui::Sense::drag());
                    if drag.drag_started_by(egui::PointerButton::Primary) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                });
                ui.label(self.done_msg.as_deref().unwrap_or(&status));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("完成并复制 (Enter)").color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(14, 165, 233)),
                        )
                        .clicked()
                    {
                        self.finish_and_copy(ctx);
                    }
                    if ui.button("取消").clicked() {
                        self.running.store(false, Ordering::Relaxed);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });

        ctx.request_repaint_after(Duration::from_millis(120));
    }
}

/// Find how many pixels `curr` scrolled down relative to `prev`.
fn find_vertical_scroll_offset(prev: &RgbaImage, curr: &RgbaImage) -> Option<u32> {
    let w = prev.width().min(curr.width());
    let h = prev.height().min(curr.height());
    if w < 40 || h < 80 {
        return None;
    }

    // Use a horizontal band from the lower-middle of `prev` (avoiding fixed headers/footers)
    let band_h = 36_u32.min(h / 4);
    let ref_y = (h * 60 / 100).saturating_sub(band_h);
    let x_start = w / 6;
    let x_end = (w * 5 / 6).max(x_start + 1);
    let step_x = 4_usize;

    let mut best_dy = 0_u32;
    let mut best_sad = u64::MAX;

    let prev_raw = prev.as_raw();
    let curr_raw = curr.as_raw();
    let prev_stride = prev.width() as usize * 4;
    let curr_stride = curr.width() as usize * 4;

    let max_dy = ref_y.saturating_sub(8);
    for dy in 4..=max_dy {
        let curr_y0 = ref_y - dy;
        let mut sad = 0_u64;
        let mut count = 0_u64;
        for row in (0..band_h).step_by(2) {
            let p_row = (ref_y + row) as usize * prev_stride;
            let c_row = (curr_y0 + row) as usize * curr_stride;
            for col in (x_start..x_end).step_by(step_x) {
                let pi = p_row + col as usize * 4;
                let ci = c_row + col as usize * 4;
                sad += (prev_raw[pi] as i32 - curr_raw[ci] as i32).unsigned_abs() as u64
                    + (prev_raw[pi + 1] as i32 - curr_raw[ci + 1] as i32).unsigned_abs() as u64
                    + (prev_raw[pi + 2] as i32 - curr_raw[ci + 2] as i32).unsigned_abs() as u64;
                count += 1;
            }
        }
        let avg_sad = sad / count.max(1);
        if avg_sad < best_sad {
            best_sad = avg_sad;
            best_dy = dy;
        }
    }

    if best_sad < 18 && best_dy > 0 {
        Some(best_dy)
    } else {
        None
    }
}

fn append_bottom_strip(stitched: &RgbaImage, curr: &RgbaImage, dy: u32) -> RgbaImage {
    let w = stitched.width();
    let old_h = stitched.height();
    let ch = curr.height();
    let strip_h = dy.min(ch);
    let mut out = RgbaImage::new(w, old_h + strip_h);
    imageops::replace(&mut out, stitched, 0, 0);
    let strip = imageops::crop_imm(curr, 0, ch - strip_h, w.min(curr.width()), strip_h).to_image();
    imageops::replace(&mut out, &strip, 0, old_h as i64);
    out
}
