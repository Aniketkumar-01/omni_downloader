pub mod binaries;
pub mod settings;
pub mod ytdlp;

use crate::binaries::{ensure_deno, ensure_ffmpeg, ensure_ytdlp, locate_deno, locate_ffmpeg, locate_ytdlp};
use crate::settings::{get_effective_download_dir, load_settings, save_settings};
use crate::ytdlp::{fetch_info, run_download, ActiveProcesses};
use serde::Serialize;
use tauri::{AppHandle, State};
use uuid::Uuid;

#[derive(Serialize)]
struct SystemStatus {
    ytdlp_installed: bool,
    ytdlp_path: Option<String>,
    deno_installed: bool,
    deno_path: Option<String>,
    ffmpeg_installed: bool,
    ffmpeg_path: Option<String>,
    engine_channel: String,
    download_dir: String,
}

#[tauri::command]
fn get_system_status() -> SystemStatus {
    let s = load_settings();
    let ytdlp = locate_ytdlp();
    let deno = locate_deno();
    let ffmpeg = locate_ffmpeg();
    SystemStatus {
        ytdlp_installed: ytdlp.is_some(),
        ytdlp_path: ytdlp.map(|p| p.display().to_string()),
        deno_installed: deno.is_some(),
        deno_path: deno.map(|p| p.display().to_string()),
        ffmpeg_installed: ffmpeg.is_some(),
        ffmpeg_path: ffmpeg.map(|p| p.display().to_string()),
        engine_channel: s.engine_channel,
        download_dir: get_effective_download_dir().display().to_string(),
    }
}

#[tauri::command]
async fn set_download_dir(download_dir: String) -> Result<String, String> {
    let mut s = load_settings();
    let cleaned = download_dir.trim().trim_matches('"').to_string();
    if cleaned.is_empty() {
        return Err("Download directory cannot be empty.".to_string());
    }
    s.download_dir = Some(cleaned.clone());
    save_settings(&s)?;
    Ok(get_effective_download_dir().display().to_string())
}

#[tauri::command]
async fn set_engine_channel(channel: String, update_now: bool) -> Result<String, String> {
    let ch = channel.trim().to_lowercase();
    if ch != "stable" && ch != "nightly" {
        return Err("Channel must be 'stable' or 'nightly'.".to_string());
    }
    let mut s = load_settings();
    s.engine_channel = ch.clone();
    save_settings(&s)?;
    if update_now {
        let _ = ensure_ytdlp(&ch, true).await?;
    }
    Ok(ch)
}

#[tauri::command]
async fn ensure_runtime_binaries() -> Result<SystemStatus, String> {
    let s = load_settings();
    let _ = ensure_ytdlp(&s.engine_channel, false).await?;
    let _ = ensure_deno(false).await;
    let _ = ensure_ffmpeg().await;
    Ok(get_system_status())
}

#[tauri::command]
async fn fetch_media_info(
    url: String,
    cookie_browser: Option<String>,
) -> Result<serde_json::Value, String> {
    let s = load_settings();
    fetch_info(url, cookie_browser, &s.engine_channel).await
}

#[tauri::command]
async fn start_download(
    app: AppHandle,
    procs: State<'_, ActiveProcesses>,
    url: String,
    quality: String,
    cookie_browser: Option<String>,
    download_dir: Option<String>,
) -> Result<String, String> {
    let s = load_settings();
    let out_dir = download_dir
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| get_effective_download_dir().display().to_string());
    let task_id = Uuid::new_v4().to_string()[..8].to_string();
    let procs_clone = ActiveProcesses {
        children: procs.children.clone(),
    };
    let tid = task_id.clone();
    let ch = s.engine_channel.clone();

    tokio::spawn(async move {
        let _ = run_download(app, procs_clone, tid, url, quality, out_dir, cookie_browser, ch).await;
    });

    Ok(task_id)
}

#[tauri::command]
async fn cancel_download(procs: State<'_, ActiveProcesses>, task_id: String) -> Result<bool, String> {
    Ok(procs.cancel(&task_id).await)
}

#[tauri::command]
fn get_clipboard_text() -> String {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Get-Clipboard -Raw"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                return String::from_utf8_lossy(&o.stdout).trim_end_matches(['\r', '\n']).to_string();
            }
        }
    }
    String::new()
}

#[tauri::command]
async fn choose_folder() -> Result<serde_json::Value, String> {
    let current = get_effective_download_dir().display().to_string();
    #[cfg(windows)]
    {
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.SelectedPath = '{}'; if ($d.ShowDialog() -eq 'OK') {{ Write-Output $d.SelectedPath }}",
            current.replace('\'', "''")
        );
        let out = tokio::task::spawn_blocking(move || {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-STA", "-Command", &script])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

        let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if selected.is_empty() {
            return Ok(serde_json::json!({ "status": "cancelled", "download_dir": current, "path": current }));
        }
        let mut s = load_settings();
        s.download_dir = Some(selected.clone());
        save_settings(&s)?;
        return Ok(serde_json::json!({ "status": "success", "download_dir": selected, "path": selected }));
    }
    #[cfg(not(windows))]
    Ok(serde_json::json!({ "status": "error", "message": "Native folder picker not supported on this OS.", "download_dir": current }))
}

#[tauri::command]
fn open_folder(path: Option<String>) -> Result<(), String> {
    let target = path
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| get_effective_download_dir().display().to_string());
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(&target)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(&target).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(&target).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[derive(Serialize)]
struct DownloadedFileItem {
    path: String,
    name: String,
    folder: String,
    ext: String,
    kind: String,
    size_bytes: u64,
    modified_ms: u64,
}

#[tauri::command]
fn list_downloads() -> Result<serde_json::Value, String> {
    let root = get_effective_download_dir();
    let video_exts = ["mp4", "mkv", "webm", "mov", "avi", "m4v"];
    let audio_exts = ["mp3", "m4a", "wav", "opus", "flac", "ogg"];
    let mut items: Vec<DownloadedFileItem> = Vec::new();

    let mut scan_dirs = vec![root.clone()];
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                scan_dirs.push(p);
            }
        }
    }

    for dir in scan_dirs {
        let folder_label = if dir == root {
            String::new()
        } else {
            dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        };
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();
                let kind = if video_exts.contains(&ext.as_str()) {
                    "video"
                } else if audio_exts.contains(&ext.as_str()) {
                    "audio"
                } else {
                    continue;
                };
                if let Ok(meta) = entry.metadata() {
                    let modified_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    items.push(DownloadedFileItem {
                        path: p.display().to_string(),
                        name: p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                        folder: folder_label.clone(),
                        ext,
                        kind: kind.to_string(),
                        size_bytes: meta.len(),
                        modified_ms,
                    });
                }
            }
        }
    }

    items.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    let total_bytes: u64 = items.iter().map(|i| i.size_bytes).sum();
    Ok(serde_json::json!({
        "download_dir": root.display().to_string(),
        "total_count": items.len(),
        "total_bytes": total_bytes,
        "items": items
    }))
}

#[tauri::command]
fn delete_download(path: String) -> Result<bool, String> {
    let root = get_effective_download_dir()
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let target = std::path::PathBuf::from(&path)
        .canonicalize()
        .map_err(|_| "File not found.".to_string())?;
    if !target.starts_with(&root) || !target.is_file() {
        return Err("Refused to delete file outside the download directory.".to_string());
    }
    std::fs::remove_file(&target).map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
fn open_file(path: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("No file path provided.".to_string());
    }
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &path])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(&path).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(&path).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(ActiveProcesses::default())
        .setup(|_app| {
            // Non-blocking background check for yt-dlp (24h) and deno (30d)
            tauri::async_runtime::spawn(async {
                let s = load_settings();
                let _ = ensure_ytdlp(&s.engine_channel, false).await;
                let _ = ensure_deno(false).await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_system_status,
            set_download_dir,
            set_engine_channel,
            ensure_runtime_binaries,
            fetch_media_info,
            start_download,
            cancel_download,
            get_clipboard_text,
            choose_folder,
            open_folder,
            open_file,
            list_downloads,
            delete_download
        ])
        .run(tauri::generate_context!())
        .expect("error while running OmniDownloader");
}
