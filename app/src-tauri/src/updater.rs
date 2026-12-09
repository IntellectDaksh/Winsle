// Direct in-app self-updater backed by GitHub Releases.
// Supports three developer-controlled tiers via GitHub Release metadata:
//   - optional   (default)
//   - beta       (GitHub prerelease=true, tag contains -beta/-rc, or body has [update:beta])
//   - compulsory (body has [update:compulsory] or [required])

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

const REPO: &str = "IntellectDaksh/Winsle";
const CHECK_DELAY: Duration = Duration::from_secs(12);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

static DOWNLOADING: AtomicBool = AtomicBool::new(false);
static LATEST: Mutex<Option<UpdateInfo>> = Mutex::new(None);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum UpdateTier {
    Optional,
    Beta,
    Compulsory,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    pub tier: UpdateTier,
    pub notes: String,
    pub download_url: String,
    pub asset_name: String,
    pub size: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded: u64,
    pub total: u64,
    pub percent: u8,
    pub stage: String,
}

#[derive(Deserialize, Debug)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Deserialize, Debug)]
struct GhRelease {
    tag_name: String,
    prerelease: bool,
    draft: bool,
    body: Option<String>,
    assets: Vec<GhAsset>,
}

/// Parses `v2.1.0-beta.1` -> ((2, 1, 0), is_pre).
pub fn parse_semver(raw: &str) -> Option<((u64, u64, u64), bool)> {
    let s = raw.trim().trim_start_matches('v');
    let (core, pre) = match s.split_once('-') {
        Some((a, b)) => (a, !b.is_empty()),
        None => (s, false),
    };
    let mut parts = core.split('.');
    let maj = parts.next()?.parse().ok()?;
    let min = parts.next().unwrap_or("0").parse().ok()?;
    let pat = parts.next().unwrap_or("0").parse().ok()?;
    Some(((maj, min, pat), pre))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    let Some((rv, rpre)) = parse_semver(remote) else { return false };
    let Some((cv, cpre)) = parse_semver(current) else { return false };
    if rv != cv {
        return rv > cv;
    }
    // Same core version: stable > prerelease
    cpre && !rpre
}

pub fn parse_tier(tag: &str, prerelease: bool, body: &str) -> UpdateTier {
    let bl = body.to_lowercase();
    if bl.contains("[update:compulsory]") || bl.contains("[compulsory]") || bl.contains("[required]") {
        return UpdateTier::Compulsory;
    }
    let tl = tag.to_lowercase();
    if prerelease || bl.contains("[update:beta]") || tl.contains("-beta") || tl.contains("-rc") {
        return UpdateTier::Beta;
    }
    UpdateTier::Optional
}

fn clean_notes(body: &str) -> String {
    body.lines()
        .filter(|l| {
            let ll = l.trim().to_lowercase();
            !ll.starts_with("[update:") && ll != "[compulsory]" && ll != "[required]"
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .chars()
        .take(500)
        .collect()
}

fn pick_release(releases: &[GhRelease], current: &str, include_beta: bool, skipped: &str) -> Option<UpdateInfo> {
    for r in releases {
        if r.draft {
            continue;
        }
        let body = r.body.as_deref().unwrap_or("");
        let tier = parse_tier(&r.tag_name, r.prerelease, body);
        if tier == UpdateTier::Beta && !include_beta {
            continue;
        }
        if !is_newer(&r.tag_name, current) {
            continue;
        }
        let ver = r.tag_name.trim().trim_start_matches('v').to_string();
        if tier != UpdateTier::Compulsory && !skipped.is_empty() && ver == skipped {
            continue;
        }
        let asset = r.assets.iter().find(|a| {
            let n = a.name.to_lowercase();
            n.ends_with("-setup.exe") || (n.ends_with(".exe") && n.contains("winsle"))
        })?;
        return Some(UpdateInfo {
            version: ver,
            current: current.to_string(),
            tier,
            notes: clean_notes(body),
            download_url: asset.browser_download_url.clone(),
            asset_name: asset.name.clone(),
            size: asset.size,
        });
    }
    None
}

async fn fetch_update(include_beta: bool, respect_skip: bool) -> Result<Option<UpdateInfo>, String> {
    let cfg = crate::settings::load();
    let skipped = if respect_skip { cfg.skipped_version.as_str() } else { "" };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("Winsle/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=10");
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("GitHub API {}", resp.status()));
    }
    let releases: Vec<GhRelease> = resp.json().await.map_err(|e| e.to_string())?;
    let found = pick_release(&releases, env!("CARGO_PKG_VERSION"), include_beta, skipped);
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = found.clone();
    Ok(found)
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CHECK_DELAY).await;
        loop {
            let cfg = crate::settings::load();
            if let Ok(Some(info)) = fetch_update(cfg.beta_updates, true).await {
                let _ = app.emit("update-available", info);
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

#[tauri::command]
pub async fn update_check(app: AppHandle, include_beta: Option<bool>) -> Result<Option<UpdateInfo>, String> {
    let beta = include_beta.unwrap_or_else(|| crate::settings::load().beta_updates);
    let found = fetch_update(beta, false).await?;
    if let Some(ref info) = found {
        let _ = app.emit("update-available", info.clone());
    }
    Ok(found)
}

#[tauri::command]
pub fn update_skip(version: String) -> Result<(), String> {
    let mut cfg = crate::settings::load();
    cfg.skipped_version = version.trim().trim_start_matches('v').to_string();
    crate::settings::save(&cfg).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub async fn update_install(app: AppHandle, download_url: Option<String>, asset_name: Option<String>) -> Result<(), String> {
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err("Update already downloading".into());
    }
    let res = do_install(&app, download_url, asset_name).await;
    DOWNLOADING.store(false, Ordering::SeqCst);
    res
}

async fn do_install(app: &AppHandle, url_arg: Option<String>, name_arg: Option<String>) -> Result<(), String> {
    let cached = LATEST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (url, name, expected_size) = match (url_arg, name_arg, cached) {
        (Some(u), n, c) => (u, n.unwrap_or_else(|| "Winsle-setup.exe".into()), c.map(|x| x.size).unwrap_or(0)),
        (None, _, Some(c)) => (c.download_url, c.asset_name, c.size),
        (None, _, None) => return Err("No update available to install".into()),
    };
    if !url.starts_with("https://") {
        return Err("Invalid update URL".into());
    }

    let safe_name: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let dest: PathBuf = std::env::temp_dir().join(if safe_name.is_empty() { "Winsle-setup.exe".into() } else { safe_name });

    let _ = app.emit("update-progress", UpdateProgress {
        downloaded: 0,
        total: expected_size,
        percent: 0,
        stage: "downloading".into(),
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent(format!("Winsle/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client.get(&url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(expected_size);
    let mut file = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
    let mut downloaded = 0u64;
    let mut last_pct = 255u8;

    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        let pct = if total > 0 { ((downloaded * 100) / total).min(100) as u8 } else { 0 };
        if pct != last_pct {
            last_pct = pct;
            let _ = app.emit("update-progress", UpdateProgress {
                downloaded,
                total,
                percent: pct,
                stage: "downloading".into(),
            });
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);

    // Sanity check PE/MZ header so a corrupt HTML error page is never launched.
    let head = std::fs::read(&dest).map_err(|e| e.to_string())?;
    if head.len() < 1024 || &head[..2] != b"MZ" {
        let _ = std::fs::remove_file(&dest);
        return Err("Downloaded installer is invalid".into());
    }

    let _ = app.emit("update-progress", UpdateProgress {
        downloaded,
        total: downloaded,
        percent: 100,
        stage: "installing".into(),
    });

    // Launch NSIS installer silently (/S) and exit Winsle so files can be replaced cleanly.
    std::process::Command::new(&dest)
        .arg("/S")
        .spawn()
        .map_err(|e| format!("Failed to launch installer: {e}"))?;

    tokio::time::sleep(Duration::from_millis(400)).await;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison() {
        assert!(is_newer("v2.1.0", "2.0.0"));
        assert!(is_newer("2.0.1", "2.0.0"));
        assert!(is_newer("2.1.0", "2.1.0-beta.1"));
        assert!(!is_newer("2.0.0", "2.0.0"));
        assert!(!is_newer("1.9.9", "2.0.0"));
    }

    #[test]
    fn tier_detection() {
        assert_eq!(parse_tier("v2.1.0", false, "Bug fixes"), UpdateTier::Optional);
        assert_eq!(parse_tier("v2.1.0-beta.1", true, "Testing"), UpdateTier::Beta);
        assert_eq!(parse_tier("v2.1.0", false, "[update:beta]\nNew"), UpdateTier::Beta);
        assert_eq!(parse_tier("v2.1.0", false, "[update:compulsory]\nSecurity fix"), UpdateTier::Compulsory);
    }

    #[test]
    fn release_selection_respects_beta_and_skip() {
        let asset = || vec![GhAsset {
            name: "Winsle_2.1.0_x64-setup.exe".into(),
            browser_download_url: "https://example.com/setup.exe".into(),
            size: 1024,
        }];
        let beta = GhRelease {
            tag_name: "v2.2.0-beta.1".into(),
            prerelease: true,
            draft: false,
            body: Some("Beta".into()),
            assets: asset(),
        };
        let stable = GhRelease {
            tag_name: "v2.1.0".into(),
            prerelease: false,
            draft: false,
            body: Some("[update:compulsory]\nMust update".into()),
            assets: asset(),
        };
        let list = [beta, stable];
        let picked = pick_release(&list, "2.0.0", false, "2.1.0").unwrap();
        assert_eq!(picked.version, "2.1.0");
        assert_eq!(picked.tier, UpdateTier::Compulsory);

        let picked_beta = pick_release(&list, "2.0.0", true, "").unwrap();
        assert_eq!(picked_beta.version, "2.2.0-beta.1");
        assert_eq!(picked_beta.tier, UpdateTier::Beta);
    }
}
