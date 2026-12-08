// Circle / Region Snip & Ask: captures a screen region via Win32 GDI, saves
// last-snip.png, and asks a local Ollama vision model to explain it.

use std::path::PathBuf;
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

pub const WINDOW_LABEL: &str = "snip";
const OLLAMA_BASE: &str = "http://127.0.0.1:11434";

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SnipAnswer {
    pub prompt: String,
    pub answer: String,
    pub image_path: String,
}

pub fn last_snip_path() -> PathBuf {
    crate::settings::local_dir().join("last-snip.png")
}

// ── Minimal pure-Rust stored-deflate PNG encoder (zero extra crates) ────────

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let c = crc32(&out[start..]);
    out.extend_from_slice(&c.to_be_bytes());
}

/// Encodes tight RGBA pixels into an uncompressed valid PNG.
pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = (w as usize) * 4;
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0); // filter type None
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.extend_from_slice(&[0x78, 0x01]); // zlib header (no compression)
    for chunk in raw.chunks(65535) {
        let last = chunk.as_ptr() as usize + chunk.len() == raw.as_ptr() as usize + raw.len();
        zlib.push(if last { 0x01 } else { 0x00 });
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

pub fn capture_region_png(x: i32, y: i32, w: i32, h: i32) -> Result<Vec<u8>, String> {
    if w <= 2 || h <= 2 || w > 8192 || h > 8192 {
        return Err("region too small or invalid".into());
    }
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err("GetDC failed".into());
        }
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        if mem.is_invalid() || bmp.is_invalid() {
            if !bmp.is_invalid() { let _ = DeleteObject(bmp.into()); }
            if !mem.is_invalid() { let _ = DeleteDC(mem); }
            ReleaseDC(None, screen);
            return Err("GDI bitmap creation failed".into());
        }
        let old = SelectObject(mem, bmp.into());
        let blt = BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let rows = if blt.is_ok() {
            GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut bi, DIB_RGB_COLORS)
        } else {
            0
        };
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if rows == 0 {
            return Err("GetDIBits failed".into());
        }
    }
    // BGRA -> RGBA (opaque alpha)
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    Ok(encode_png(w as u32, h as u32, &buf))
}

fn pick_vision_model(models: &[String]) -> Option<String> {
    const VISION_HINTS: &[&str] = &[
        "qwen2.5vl", "qwen2-vl", "llama3.2-vision", "minicpm-v", "llava", "moondream", "gemma3", "bakllava",
    ];
    for hint in VISION_HINTS {
        if let Some(m) = models.iter().find(|m| m.to_lowercase().contains(hint)) {
            return Some(m.clone());
        }
    }
    models.iter().find(|m| m.to_lowercase().contains("vision") || m.to_lowercase().contains("vl")).cloned()
}

#[tauri::command]
pub fn snip_open_overlay(app: AppHandle) -> Result<(), String> {
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    if let Some(w) = app.get_webview_window(WINDOW_LABEL) {
        let _ = w.set_position(tauri::PhysicalPosition::new(vx, vy));
        let _ = w.set_size(tauri::PhysicalSize::new(vw.max(1) as u32, vh.max(1) as u32));
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, WINDOW_LABEL, WebviewUrl::App("snip.html".into()))
        .title("Winsle Snip")
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .position(vx as f64, vy as f64)
        .inner_size(vw.max(1) as f64, vh.max(1) as f64)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn snip_close_overlay(app: AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW_LABEL) {
        let _ = w.hide();
    }
}

#[tauri::command]
pub async fn snip_ask(
    app: AppHandle,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    prompt: String,
) -> Result<SnipAnswer, String> {
    snip_close_overlay(app.clone());
    tokio::time::sleep(Duration::from_millis(90)).await;

    let png = capture_region_png(x, y, w, h)?;
    let path = last_snip_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, &png);
    let image_path = path.to_string_lossy().into_owned();

    let ask_prompt = if prompt.trim().is_empty() {
        "Explain what is shown in this screenshot concisely.".to_string()
    } else {
        prompt.trim().to_string()
    };

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| e.to_string())?;

    let tags: Value = client
        .get(format!("{OLLAMA_BASE}/api/tags"))
        .send()
        .await
        .map_err(|_| format!("Ollama is not running. Snip saved to {image_path}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let models: Vec<String> = tags["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["name"].as_str().map(String::from)).collect())
        .unwrap_or_default();

    let model = pick_vision_model(&models).ok_or_else(|| {
        format!("No Ollama vision model found (e.g. ollama pull qwen2.5vl:3b). Snip saved to {image_path}")
    })?;

    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let body = json!({
        "model": model,
        "stream": false,
        "options": { "temperature": 0.2, "num_ctx": 4096 },
        "messages": [{
            "role": "user",
            "content": ask_prompt,
            "images": [b64]
        }]
    });

    let resp = client
        .post(format!("{OLLAMA_BASE}/api/chat"))
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Ollama error {}: {}", resp.status(), resp.text().await.unwrap_or_default()));
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    let answer = v["message"]["content"].as_str().unwrap_or("").trim().to_string();
    let payload = SnipAnswer { prompt: ask_prompt, answer, image_path };
    crate::live::emit(&app, "snip-answer", payload.clone());
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_header_and_chunks() {
        let rgba = [255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        let png = encode_png(2, 2, &rgba);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.windows(4).any(|w| w == b"IHDR"));
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.ends_with(b"IEND\xaeB`\x82"));
    }

    #[test]
    fn picks_vision_model() {
        let m = vec!["qwen2.5:3b-instruct".into(), "qwen2.5vl:3b".into()];
        assert_eq!(pick_vision_model(&m).as_deref(), Some("qwen2.5vl:3b"));
        assert_eq!(pick_vision_model(&["qwen2.5:3b".into()]), None);
    }
}
