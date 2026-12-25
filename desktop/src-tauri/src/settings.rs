//! Persistent desktop TOML configuration and Linux XDG autostart integration.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use wavelink_protocol::{AudioConfig, StreamMode};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopSettings {
    pub device_name: String,
    pub theme: String,    // "dark" | "light"
    pub language: String, // "en" | "ar"
    pub launch_on_startup: bool,
    pub minimize_to_tray: bool,
    pub udp_fallback_discovery: bool,
    pub selected_capture_device: Option<String>,
    pub selected_playback_device: Option<String>,
    pub preferred_mode: StreamMode,
    pub audio_config: AudioConfig,
}

impl DesktopSettings {
    pub fn default_with_name(device_name: String) -> Self {
        Self {
            device_name,
            theme: "dark".into(),
            language: "en".into(),
            launch_on_startup: false,
            minimize_to_tray: true,
            udp_fallback_discovery: true,
            selected_capture_device: None,
            selected_playback_device: None,
            preferred_mode: StreamMode::DesktopToAndroid,
            audio_config: AudioConfig::default(),
        }
    }

    pub fn load(config_dir: &Path, default_name: &str) -> Self {
        let path = config_dir.join("config.toml");
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(mut parsed) = toml::from_str::<DesktopSettings>(&raw) {
                    if parsed.audio_config.validate().is_err() {
                        parsed.audio_config = AudioConfig::default();
                    }
                    return parsed;
                }
            }
        }
        Self::default_with_name(default_name.to_string())
    }

    pub fn save(&self, config_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(config_dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
        let path = config_dir.join("config.toml");
        let serialized =
            toml::to_string_pretty(self).map_err(|e| format!("Failed to serialize settings: {e}"))?;
        fs::write(&path, serialized).map_err(|e| format!("Failed to write config.toml: {e}"))?;
        self.sync_xdg_autostart()?;
        Ok(())
    }

    /// Configures OS-native login autostart across Linux (XDG), macOS (LaunchAgents), and Windows (Startup folder).
    pub fn sync_xdg_autostart(&self) -> Result<(), String> {
        let exec_path = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "wavelink".to_string());

        #[cfg(target_os = "linux")]
        {
            let Some(autostart_dir) = xdg_autostart_dir() else {
                return Ok(());
            };
            let entry_path = autostart_dir.join("wavelink.desktop");
            if self.launch_on_startup {
                fs::create_dir_all(&autostart_dir)
                    .map_err(|e| format!("Failed to create autostart dir: {e}"))?;
                let desktop_file = format!(
                    "[Desktop Entry]\nType=Application\nName=WaveLink\nComment=Your Sound. Everywhere.\nExec={exec_path}\nTerminal=false\nCategories=AudioVideo;Audio;Network;\nX-GNOME-Autostart-enabled=true\n"
                );
                fs::write(&entry_path, desktop_file)
                    .map_err(|e| format!("Failed to write autostart desktop entry: {e}"))?;
            } else if entry_path.exists() {
                let _ = fs::remove_file(&entry_path);
            }
        }

        #[cfg(target_os = "macos")]
        {
            if let Ok(home) = std::env::var("HOME") {
                let dir = PathBuf::from(home).join("Library/LaunchAgents");
                let plist_path = dir.join("com.wavelink.desktop.plist");
                if self.launch_on_startup {
                    let _ = fs::create_dir_all(&dir);
                    let plist = format!(
                        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>com.wavelink.desktop</string>\n<key>ProgramArguments</key><array><string>{exec_path}</string></array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n"
                    );
                    let _ = fs::write(&plist_path, plist);
                } else if plist_path.exists() {
                    let _ = fs::remove_file(&plist_path);
                }
            }
        }

        #[cfg(target_os = "windows")]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                let startup = PathBuf::from(appdata)
                    .join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
                let vbs_path = startup.join("WaveLink.vbs");
                if self.launch_on_startup {
                    let _ = fs::create_dir_all(&startup);
                    let escaped = exec_path.replace('"', "\"\"");
                    let vbs = format!(
                        "Set WshShell = CreateObject(\"WScript.Shell\")\r\nWshShell.Run \"\"\"{escaped}\"\"\", 0, False\r\n"
                    );
                    let _ = fs::write(&vbs_path, vbs);
                } else if vbs_path.exists() {
                    let _ = fs::remove_file(&vbs_path);
                }
            }
        }

        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn xdg_autostart_dir() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return Some(PathBuf::from(xdg).join("autostart"));
        }
    }
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".config").join("autostart"))
}
