use crate::beautify::GradientPreset;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub save_dir: PathBuf,
    pub copy_on_save: bool,
    pub default_stroke_width: f32,
    pub default_beautify: bool,
    pub default_gradient: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let save_dir = dirs::picture_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
            .join("Screenshots");
        Self {
            save_dir,
            copy_on_save: true,
            default_stroke_width: 2.5,
            default_beautify: false,
            default_gradient: "Ocean".to_string(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config"))
            .join("snappy-shot/config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str(&raw) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn gradient_preset(&self) -> GradientPreset {
        match self.default_gradient.as_str() {
            "Sunset" => GradientPreset::Sunset,
            "Mint" => GradientPreset::Mint,
            "Slate" => GradientPreset::Slate,
            _ => GradientPreset::Ocean,
        }
    }
}

/// Prefer /dev/shm (RAM tmpfs) for zero-disk-I/O temporary image handoff.
pub fn fast_temp_dir() -> PathBuf {
    let shm = PathBuf::from("/dev/shm");
    if shm.is_dir() {
        shm
    } else {
        std::env::temp_dir()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_roundtrip_and_presets() {
        let cfg = AppConfig {
            default_gradient: "Sunset".to_string(),
            ..AppConfig::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let decoded: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.default_gradient, "Sunset");
        assert!(matches!(decoded.gradient_preset(), GradientPreset::Sunset));
        assert!(decoded.copy_on_save);
    }
}
