//! Local GUI settings. These never change the orchestrator API host or hold a key.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectChoice {
    /// Try `orchestre serve`, then start the fake server.
    #[default]
    Auto,
    Fake,
    /// `orchestre serve` only. On Windows this is the named pipe.
    Pipe,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub theme: ThemeChoice,
    #[serde(default = "default_font")]
    pub font_px: f32,
    #[serde(default)]
    pub connect: ConnectChoice,
    #[serde(default)]
    pub workspace: String,
    #[serde(default = "default_scrollback")]
    pub terminal_scrollback: usize,
}

fn default_font() -> f32 {
    13.0
}

fn default_scrollback() -> usize {
    10_000
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            font_px: default_font(),
            connect: ConnectChoice::Auto,
            workspace: String::new(),
            terminal_scrollback: default_scrollback(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).unwrap_or_else(|_| String::new());
        fs::write(path, text)
    }
}

/// Settings live next to the orchestrator config, never inside a workspace.
pub fn settings_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("Orchestre").join("gui.toml");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".config")
            .join("orchestre")
            .join("gui.toml");
    }
    PathBuf::from("orchestre-gui.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gui.toml");
        let settings = Settings {
            theme: ThemeChoice::Dark,
            font_px: 14.0,
            connect: ConnectChoice::Fake,
            workspace: "project".into(),
            terminal_scrollback: 2000,
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
    }
}
