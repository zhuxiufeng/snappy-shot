mod annotations;
mod beautify;
mod config;
mod dbus_client;
mod gallery;
mod history;
mod ocr;
mod overlay;
mod pin;
mod scroll;

use std::path::PathBuf;
use std::process;
use std::time::Duration;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();

    if args.len() >= 2 && (args[1] == "--help" || args[1] == "-h") {
        println!(
            "SnappyShot v0.2 - Fast Wayland screenshot, annotation, pin, scroll & OCR tool\n\
             Usage:\n  \
               snappy-shot                  Capture screen and open interactive overlay\n  \
               snappy-shot --fullscreen     Capture full screen directly to clipboard\n  \
               snappy-shot --delay <SEC>    Delay N seconds before capturing\n  \
               snappy-shot --repeat         Re-open overlay with last selection pre-loaded\n  \
               snappy-shot --paste          Pin image or text directly from Wayland clipboard\n  \
               snappy-shot --gallery        Open visual history gallery window\n  \
               snappy-shot --history [IDX]  List recent captures or pin entry #IDX (0 = latest)\n  \
               snappy-shot --pin <PNG>      Open an image as an always-on-top floating pin window\n  \
               snappy-shot --scroll x y w h Start scroll-capture stitching on area"
        );
        return Ok(());
    }

    if args.len() >= 2 && args[1] == "--gallery" {
        return gallery::run_gallery_window();
    }

    if args.len() >= 3 && args[1] == "--pin" {
        return pin::run_pin_window(PathBuf::from(&args[2]));
    }

    if args.len() >= 2 && args[1] == "--paste" {
        match beautify::read_clipboard_as_image() {
            Ok(img) => {
                let tmp = config::fast_temp_dir().join(format!("snappy_paste_{}.png", process::id()));
                if let Err(e) = img.save(&tmp) {
                    eprintln!("Failed to save clipboard image: {e}");
                    process::exit(1);
                }
                return pin::run_pin_window(tmp);
            }
            Err(e) => {
                eprintln!("Paste error: {e}");
                process::exit(1);
            }
        }
    }

    if args.len() >= 2 && args[1] == "--history" {
        let items = history::list_history();
        if args.len() >= 3 {
            let idx: usize = args[2].parse().unwrap_or(0);
            if let Some(path) = items.get(idx) {
                return pin::run_pin_window(path.clone());
            } else {
                eprintln!("No history entry at index {idx}");
                process::exit(1);
            }
        } else {
            if items.is_empty() {
                println!("No screenshot history yet.");
            } else {
                for (i, p) in items.iter().enumerate() {
                    println!("[{i}] {}", p.display());
                }
            }
            return Ok(());
        }
    }

    if args.len() >= 6 && args[1] == "--scroll" {
        let x: i32 = args[2].parse().unwrap_or(0);
        let y: i32 = args[3].parse().unwrap_or(0);
        let w: i32 = args[4].parse().unwrap_or(600);
        let h: i32 = args[5].parse().unwrap_or(600);
        return scroll::run_scroll_capture(x, y, w, h);
    }

    let mut delay_secs: u64 = 0;
    let mut repeat_last = false;
    let mut fullscreen_direct = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--fullscreen" | "-f" => {
                fullscreen_direct = true;
                i += 1;
            }
            "--delay" if i + 1 < args.len() => {
                delay_secs = args[i + 1].parse().unwrap_or(0);
                i += 2;
            }
            "--repeat" => {
                repeat_last = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    if delay_secs > 0 {
        std::thread::sleep(Duration::from_secs(delay_secs));
    }

    let tmp_capture = config::fast_temp_dir().join(format!("snappy_capture_{}.png", process::id()));
    let tmp_str = tmp_capture.to_string_lossy().to_string();

    if let Err(err) = dbus_client::capture_screen(&tmp_str) {
        eprintln!("Error: {err}");
        eprintln!("Hint: Make sure the GNOME Shell extension 'snappy-shot@zxf.local' is installed and enabled.");
        process::exit(1);
    }

    if fullscreen_direct {
        match image::open(&tmp_capture) {
            Ok(dyn_img) => {
                let rgba = dyn_img.to_rgba8();
                let _ = history::push_history(&rgba);
                let _ = std::fs::remove_file(&tmp_capture);
                if let Err(e) = ocr::copy_png_to_clipboard(&rgba) {
                    eprintln!("Clipboard copy failed: {e}");
                    process::exit(1);
                }
                return Ok(());
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp_capture);
                eprintln!("Failed to read captured image: {e}");
                process::exit(1);
            }
        }
    }

    let window_rects = dbus_client::get_window_rects();
    let monitors = dbus_client::get_monitors();
    let cursor_pos = dbus_client::get_cursor_position();

    overlay::run_overlay(tmp_capture, window_rects, monitors, cursor_pos, repeat_last)
}
