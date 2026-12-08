// Link to Dictator (local push-to-talk dictation app).
// Reads %APPDATA%\Dictator\{config.json,runtime.json,history.jsonl}, checks if
// Dictator is installed/running, launches it, and triggers its hotkey or copies
// recent dictations.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
    VK_LWIN, VK_MENU, VK_SHIFT, VK_SPACE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DictatorStatus {
    pub installed: bool,
    pub running: bool,
    pub enabled: bool,
    pub model: String,
    pub device: String,
    pub hotkey: String,
    pub hotkey_mode: String,
    pub last_text: String,
    pub recent: Vec<String>,
    pub launcher_path: String,
}

fn app_data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Dictator")
}

fn find_launcher(custom: &str) -> Option<PathBuf> {
    if !custom.trim().is_empty() {
        let p = PathBuf::from(custom.trim());
        if p.exists() {
            return Some(p);
        }
    }
    let candidates = [
        PathBuf::from(r"E:\Code Base\03_micro-apps\dictator\Dictator.bat"),
        std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join(r"Dictator\Dictator.exe"))
            .unwrap_or_default(),
        std::env::var_os("USERPROFILE")
            .map(|p| PathBuf::from(p).join(r"Dictator\Dictator.bat"))
            .unwrap_or_default(),
    ];
    candidates.into_iter().find(|p| !p.as_os_str().is_empty() && p.exists())
}

fn is_dictator_running() -> bool {
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                if name == "dictator.exe" || name == "pythonw.exe" {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

fn read_recent_history(dir: &Path, limit: usize) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(dir.join("history.jsonl")) else {
        return Vec::new();
    };
    raw.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| v["text"].as_str().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .take(limit)
        .collect()
}

fn format_hotkey(mods: &[String]) -> String {
    if mods.is_empty() {
        return "Ctrl+Win".into();
    }
    mods.iter()
        .map(|m| match m.to_lowercase().as_str() {
            "ctrl" | "control" => "Ctrl",
            "win" | "super" => "Win",
            "alt" => "Alt",
            "shift" => "Shift",
            "space" => "Space",
            other => {
                let _ = other;
                m.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[tauri::command]
pub fn dictator_status() -> DictatorStatus {
    let cfg_settings = crate::settings::load();
    let dir = app_data_dir();
    let cfg: Value = std::fs::read_to_string(dir.join("config.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let rt: Value = std::fs::read_to_string(dir.join("runtime.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);

    let launcher = find_launcher(&cfg_settings.dictator_path);
    let installed = launcher.is_some() || dir.join("config.json").exists();
    let running = installed && (is_dictator_running() && rt["whisper_loaded"].as_bool().unwrap_or(false));

    let mods: Vec<String> = cfg["hotkey_mods"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();

    DictatorStatus {
        installed,
        running,
        enabled: rt["enabled"].as_bool().unwrap_or(cfg["enabled"].as_bool().unwrap_or(false)),
        model: rt["model_size"]
            .as_str()
            .or_else(|| cfg["model_size"].as_str())
            .unwrap_or("")
            .to_string(),
        device: rt["whisper_device"].as_str().unwrap_or("").to_string(),
        hotkey: format_hotkey(&mods),
        hotkey_mode: cfg["hotkey_mode"].as_str().unwrap_or("hold").to_string(),
        last_text: rt["last_text"].as_str().unwrap_or("").to_string(),
        recent: read_recent_history(&dir, 5),
        launcher_path: launcher.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
    }
}

#[tauri::command]
pub fn dictator_launch() -> Result<bool, String> {
    let cfg = crate::settings::load();
    let launcher = find_launcher(&cfg.dictator_path)
        .ok_or_else(|| "Dictator not found. Install Dictator or set its path in Settings → General.".to_string())?;
    if launcher.extension().is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd")) {
        std::process::Command::new("cmd")
            .args(["/C", &launcher.to_string_lossy()])
            .current_dir(launcher.parent().unwrap_or(Path::new(".")))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
    } else {
        std::process::Command::new(&launcher)
            .current_dir(launcher.parent().unwrap_or(Path::new(".")))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(true)
}

fn vk_for(name: &str) -> Option<VIRTUAL_KEY> {
    match name.to_lowercase().as_str() {
        "ctrl" | "control" => Some(VK_CONTROL),
        "win" | "super" => Some(VK_LWIN),
        "alt" => Some(VK_MENU),
        "shift" => Some(VK_SHIFT),
        "space" => Some(VK_SPACE),
        _ => None,
    }
}

#[tauri::command]
pub fn dictator_trigger() -> Result<String, String> {
    let st = dictator_status();
    if !st.installed {
        return Err("Dictator is not installed. Install & run Dictator to use voice dictation.".into());
    }
    if !st.running {
        let _ = dictator_launch()?;
        return Ok("Launching Dictator…".into());
    }
    let cfg: Value = std::fs::read_to_string(app_data_dir().join("config.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let mods: Vec<VIRTUAL_KEY> = cfg["hotkey_mods"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().and_then(vk_for)).collect())
        .unwrap_or_else(|| vec![VK_CONTROL, VK_LWIN]);

    if mods.is_empty() {
        return Err("No supported hotkey modifiers configured in Dictator".into());
    }
    let mut inputs = Vec::with_capacity(mods.len() * 2);
    for &vk in &mods {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, ..Default::default() } },
        });
    }
    for &vk in mods.iter().rev() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: vk, dwFlags: KEYEVENTF_KEYUP, ..Default::default() },
            },
        });
    }
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
    Ok(format!("Dictator ready — hold {} to speak ({} mode)", st.hotkey, st.hotkey_mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_hotkey() {
        assert_eq!(format_hotkey(&["ctrl".into(), "win".into()]), "Ctrl+Win");
        assert_eq!(format_hotkey(&[]), "Ctrl+Win");
    }
}
