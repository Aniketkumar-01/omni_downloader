use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub download_dir: Option<String>,
    #[serde(default = "default_channel")]
    pub engine_channel: String,
    #[serde(default = "default_cookie_browser")]
    pub cookie_browser: String,
}

fn default_channel() -> String {
    "stable".to_string()
}

fn default_cookie_browser() -> String {
    "none".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            download_dir: None,
            engine_channel: default_channel(),
            cookie_browser: default_cookie_browser(),
        }
    }
}

/// Shared with the Python backend: %LOCALAPPDATA%\OmniDownloader (Windows)
pub fn user_data_dir() -> PathBuf {
    let base = dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("OmniDownloader");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn settings_file() -> PathBuf {
    user_data_dir().join("settings.json")
}

pub fn default_download_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| user_data_dir().join("downloads"))
}

pub fn load_settings() -> AppSettings {
    let path = settings_file();
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(parsed) = serde_json::from_str::<AppSettings>(&raw) {
            return parsed;
        }
    }
    AppSettings::default()
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_file();
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

pub fn get_effective_download_dir() -> PathBuf {
    let s = load_settings();
    if let Some(ref d) = s.download_dir {
        let p = PathBuf::from(d.trim().trim_matches('"'));
        if !d.trim().is_empty() {
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    let fallback = default_download_dir();
    let _ = fs::create_dir_all(&fallback);
    fallback
}
