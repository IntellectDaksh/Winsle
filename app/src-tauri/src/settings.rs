// Preferences, stored as plain JSON in %APPDATA%\Winsle\settings.json.
// No secret ever lands here — API keys live in the Windows Credential Manager.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub sound_enabled: bool,
    pub sound_volume: f64,
    pub auto_close_interval: f64,
    pub absence_interval: f64,
    pub active_integrations: Vec<String>,
    /// "primary" = the main display, "cursor" = whichever display the mouse is on.
    pub screen: String,
    pub autostart: bool,
    pub hooks_installed: bool,
    /// ai_assistant model used by the chat. Changeable in the settings window.
    /// Defaulted explicitly so a settings.json written by an older build still loads.
    #[serde(default = "default_model")]
    pub model: String,
    /// Folders watched for growing render outputs (Premiere, After Effects, Resolve…).
    #[serde(default)]
    pub render_dirs: Vec<String>,
    /// Folder quick-capture notes are appended to (inbox.md). Empty = Documents\Winsle.
    #[serde(default)]
    pub capture_dir: String,
    /// Home tiles shown next to the VS Code card, in order.
    #[serde(default = "default_home_widgets")]
    pub home_widgets: Vec<String>,
    /// Keywords/apps blocked or warned during Focus sessions.
    #[serde(default = "default_focus_blocklist")]
    pub focus_blocklist: Vec<String>,
    /// "warn" = flash Mochi alert, "minimize" = minimize window + warn.
    #[serde(default = "default_focus_guard_action")]
    pub focus_guard_action: String,
    /// Optional path to Dictator launcher (Dictator.bat / exe). Empty = auto-detect.
    #[serde(default)]
    pub dictator_path: String,
    /// Local MCP server on 127.0.0.1:47821.
    #[serde(default = "default_mcp_enabled")]
    pub mcp_enabled: bool,
    /// Opt-in to testing / beta pre-release updates.
    #[serde(default)]
    pub beta_updates: bool,
    /// Version skipped by user for optional updates.
    #[serde(default)]
    pub skipped_version: String,
}

fn default_focus_blocklist() -> Vec<String> {
    ["youtube", "reddit", "twitter", "x.com", "tiktok", "instagram", "twitch", "discord", "steam"]
        .into_iter()
        .map(String::from)
        .collect()
}

fn default_focus_guard_action() -> String {
    "warn".into()
}

fn default_mcp_enabled() -> bool {
    true
}

fn default_home_widgets() -> Vec<String> {
    vec!["media".into(), "calendar".into(), "integrations".into()]
}

fn default_model() -> String {
    crate::ai_assistant::DEFAULT_MODEL.to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sound_enabled: true,
            sound_volume: 0.12,
            auto_close_interval: 6.0,
            absence_interval: 180.0,
            active_integrations: vec![
                "integration_github".into(),
                "integration_supabase".into(),
                "integration_vercel".into(),
                "integration_n8n".into(),
            ],
            screen: "primary".into(),
            autostart: true,
            hooks_installed: false,
            model: default_model(),
            render_dirs: Vec::new(),
            capture_dir: String::new(),
            home_widgets: default_home_widgets(),
            focus_blocklist: default_focus_blocklist(),
            focus_guard_action: default_focus_guard_action(),
            dictator_path: String::new(),
            mcp_enabled: default_mcp_enabled(),
            beta_updates: false,
            skipped_version: String::new(),
        }
    }
}

/// %APPDATA%\Winsle
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Winsle")
}

/// %LOCALAPPDATA%\Winsle — where winsle-hook.exe and the log live.
pub fn local_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Winsle")
}

pub fn hook_exe_path() -> PathBuf {
    local_dir().join("bin").join("winsle-hook.exe")
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn load() -> Settings {
    match std::fs::read(settings_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

pub fn save(settings: &Settings) -> std::io::Result<()> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(settings_path(), json)
}
