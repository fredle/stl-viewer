//! Small persisted preferences in %LOCALAPPDATA%\StlViewer\settings.json.
//! Add app-specific fields here, always with `#[serde(default)]` so older
//! settings files keep loading.

use serde::{Deserialize, Serialize};

use crate::scene::DisplayMode;

/// How many files the recent list keeps.
pub const RECENT_MAX: usize = 8;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    /// Check for updates in the background and install them silently.
    #[serde(default = "default_true")]
    pub auto_update: bool,
    /// Unix seconds of the last background update check, to throttle to once
    /// a day.
    #[serde(default)]
    pub last_update_check: u64,
    /// Most recent first.
    #[serde(default)]
    pub recent: Vec<String>,
    #[serde(default)]
    pub display_mode: DisplayMode,
    #[serde(default = "default_true")]
    pub smooth: bool,
    /// Index into `theme::MODEL_COLORS`.
    #[serde(default)]
    pub model_color: usize,
    /// Show the file's own colours when it has them.
    #[serde(default = "default_true")]
    pub file_colors: bool,
    /// `None` follows the window theme.
    #[serde(default)]
    pub dark_backdrop: Option<bool>,
    #[serde(default = "default_true")]
    pub show_grid: bool,
    #[serde(default)]
    pub inches: bool,
    #[serde(default)]
    pub snapshot_transparent: bool,
    #[serde(default)]
    pub license_key: String,
    /// Day (since 1970) and count of conversions, for the free allowance.
    #[serde(default)]
    pub conversions_day: u32,
    #[serde(default)]
    pub conversions_used: u32,
    /// Display language; `None` follows Windows.
    #[serde(default)]
    pub language: Option<crate::i18n::Lang>,
    /// "Rate it on the Store" bookkeeping (src/rate.rs). Local only.
    #[serde(default)]
    pub rate: crate::rate::RateState,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_update: true,
            last_update_check: 0,
            recent: Vec::new(),
            display_mode: DisplayMode::Solid,
            smooth: true,
            model_color: 0,
            file_colors: true,
            dark_backdrop: None,
            show_grid: true,
            inches: false,
            snapshot_transparent: false,
            license_key: String::new(),
            conversions_day: 0,
            conversions_used: 0,
            language: None,
            rate: Default::default(),
        }
    }
}

impl Settings {
    /// Puts `path` at the top of the recent list.
    pub fn add_recent(&mut self, path: &str) {
        self.recent.retain(|p| !p.eq_ignore_ascii_case(path));
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(RECENT_MAX);
    }
}

pub fn data_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into()))
        .join("StlViewer")
}

fn settings_path() -> std::path::PathBuf {
    data_dir().join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(settings: &Settings) {
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(settings_path(), json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_list_moves_to_top_and_caps() {
        let mut s = Settings::default();
        for i in 0..10 {
            s.add_recent(&format!("C:\\m{i}.stl"));
        }
        assert_eq!(s.recent.len(), RECENT_MAX);
        s.add_recent("c:\\M5.STL");
        assert_eq!(s.recent[0], "c:\\M5.STL");
        assert_eq!(s.recent.iter().filter(|p| p.eq_ignore_ascii_case("c:\\m5.stl")).count(), 1);
    }

    #[test]
    fn old_settings_files_still_load() {
        let s: Settings = serde_json::from_str(r#"{"auto_update":false}"#).unwrap();
        assert!(!s.auto_update);
        assert!(s.smooth && s.file_colors && s.show_grid);
    }
}
