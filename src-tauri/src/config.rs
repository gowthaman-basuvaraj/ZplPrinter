use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    In,
    Cm,
    Mm,
}

impl Unit {
    /// How many of this unit make one inch.
    pub fn per_inch(self) -> f64 {
        match self {
            Unit::In => 1.0,
            Unit::Cm => 2.54,
            Unit::Mm => 25.4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileType {
    Png,
    Pdf,
}

impl FileType {
    pub fn extension(self) -> &'static str {
        match self {
            FileType::Png => "png",
            FileType::Pdf => "pdf",
        }
    }
}

/// Which engine turns ZPL into an image.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    /// Built-in offline renderer (labelize).
    Offline,
    /// The Labelary web service.
    Labelary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Whether the printer should be listening when the app starts.
    pub is_on: bool,
    pub renderer: Renderer,
    /// Print density in dots per millimetre (6, 8, 12 or 24).
    pub density: u8,
    pub width: f64,
    pub height: f64,
    pub unit: Unit,
    pub host: String,
    pub port: u16,
    pub buffer_size: usize,
    pub keep_tcp_socket: bool,
    pub save_labels: bool,
    pub file_type: FileType,
    pub path: Option<String>,
    /// Sequence number used for saved file names (LBL000001.png, ...).
    pub counter: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            is_on: true,
            renderer: Renderer::Offline,
            density: 8,
            width: 4.0,
            height: 6.0,
            unit: Unit::In,
            host: "127.0.0.1".into(),
            port: 9100,
            buffer_size: 4096,
            keep_tcp_socket: false,
            save_labels: false,
            file_type: FileType::Png,
            path: None,
            counter: 1,
        }
    }
}

impl Config {
    pub fn width_in(&self) -> f64 {
        self.width / self.unit.per_inch()
    }

    pub fn height_in(&self) -> f64 {
        self.height / self.unit.per_inch()
    }

    pub fn validate(&self) -> Result<(), String> {
        if ![6, 8, 12, 24].contains(&self.density) {
            return Err(format!("Unsupported print density: {} dpmm", self.density));
        }
        let (w, h) = (self.width_in(), self.height_in());
        if !(w > 0.0 && w <= 15.0 && h > 0.0 && h <= 15.0) {
            return Err("Label size must be between 0 and 15 inches on each side".into());
        }
        if self.host.trim().is_empty() {
            return Err("Host must not be empty".into());
        }
        if self.port == 0 {
            return Err("Port must be between 1 and 65535".into());
        }
        if self.buffer_size < 1024 {
            return Err("Buffer size must be at least 1024 bytes".into());
        }
        if self.save_labels && self.path.as_deref().is_none_or(|p| p.trim().is_empty()) {
            return Err("Choose a folder to save labels into".into());
        }
        Ok(())
    }
}

fn config_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("config.json"))
}

pub fn load(app: &AppHandle) -> Config {
    config_file(app)
        .and_then(|f| fs::read_to_string(f).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(app: &AppHandle, config: &Config) -> Result<(), String> {
    let file = config_file(app).ok_or("Could not resolve the config directory")?;
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    fs::write(file, json).map_err(|e| e.to_string())
}
