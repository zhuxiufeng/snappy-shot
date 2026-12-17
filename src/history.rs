use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SavedRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn cache_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("snappy-shot")
}

fn history_dir() -> PathBuf {
    cache_dir().join("history")
}

pub fn save_last_selection(rect: SavedRect) {
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("last_selection.json");
    if let Ok(json) = serde_json::to_string(&rect) {
        let _ = std::fs::write(path, json);
    }
}

pub fn load_last_selection() -> Option<SavedRect> {
    let path = cache_dir().join("last_selection.json");
    let data = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&data).ok()
}

pub fn push_history(img: &RgbaImage) -> Option<PathBuf> {
    let dir = history_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let filename = format!(
        "shot_{}.png",
        chrono::Local::now().format("%Y%m%d_%H%M%S_%3f")
    );
    let path = dir.join(filename);
    img.save(&path).ok()?;

    // Keep at most 20 most recent entries
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("png"))
            .collect();
        files.sort();
        if files.len() > 20 {
            for old in &files[..files.len() - 20] {
                let _ = std::fs::remove_file(old);
            }
        }
    }
    Some(path)
}

pub fn list_history() -> Vec<PathBuf> {
    let dir = history_dir();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("png"))
        .collect();
    files.sort();
    files.reverse();
    files
}
