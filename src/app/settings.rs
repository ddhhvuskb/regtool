//! Persisted user settings (JSON in %APPDATA%\regtool).
//! Every field has a serde default so older settings files keep loading.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    /// Empty = follow system language.
    pub language: String,
    /// None = follow system theme.
    pub dark: Option<bool>,
    pub auto_backup: bool,
    pub backup_dir: String,
    pub wow64_32: bool,
    pub font_size: f32,
    pub favorites: Vec<String>,
    pub recent: Vec<String>,
    pub search_limit: usize,
    pub confirm_delete: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: String::new(),
            dark: None,
            auto_backup: true,
            backup_dir: String::new(),
            wow64_32: false,
            font_size: 14.0,
            favorites: Vec::new(),
            recent: Vec::new(),
            search_limit: 1000,
            confirm_delete: true,
        }
    }
}

impl Settings {
    fn file() -> std::path::PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("regtool").join("settings.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let file = Self::file();
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(file, text);
        }
    }

    pub fn add_favorite(&mut self, path: &str) {
        if !self.favorites.iter().any(|f| f == path) {
            self.favorites.push(path.to_string());
            self.save();
        }
    }

    pub fn remove_favorite(&mut self, path: &str) {
        self.favorites.retain(|f| f != path);
        self.save();
    }

    pub fn move_favorite(&mut self, index: usize, delta: isize) {
        let target = index as isize + delta;
        if target < 0 || target as usize >= self.favorites.len() || index >= self.favorites.len() {
            return;
        }
        self.favorites.swap(index, target as usize);
        self.save();
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        self.favorites.iter().any(|f| f == path)
    }

    pub fn push_recent(&mut self, path: &str) {
        self.recent.retain(|r| r != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(30);
        self.save();
    }
}
