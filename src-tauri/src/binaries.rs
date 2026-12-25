use crate::settings::user_data_dir;
use std::fs::{self, File};
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const DENO_CHECK_INTERVAL_SECS: u64 = 30 * 24 * 60 * 60; // 30 days
const YTDLP_CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60; // 24 hours

pub fn bin_dir() -> PathBuf {
    let dir = user_data_dir().join("bin");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_last_check(name: &str) -> u64 {
    let path = user_data_dir().join(format!("{name}_check.json"));
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("last_check").and_then(|n| n.as_u64()))
        .unwrap_or(0)
}

fn write_last_check(name: &str) {
    let path = user_data_dir().join(format!("{name}_check.json"));
    let body = serde_json::json!({ "last_check": now_secs() }).to_string();
    let _ = fs::write(path, body);
}

fn find_in_path(binary: &str) -> Option<PathBuf> {
    let target = exe_name(binary);
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(&target);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn locate_ytdlp() -> Option<PathBuf> {
    let local = bin_dir().join(exe_name("yt-dlp"));
    if local.is_file() {
        return Some(local);
    }
    find_in_path("yt-dlp")
}

pub fn locate_deno() -> Option<PathBuf> {
    let local = bin_dir().join(exe_name("deno"));
    if local.is_file() {
        return Some(local);
    }
    if let Some(p) = find_in_path("deno") {
        return Some(p);
    }
    // Check existing Parabolic / user-local deno.exe location
    if let Some(local_app) = dirs::data_local_dir() {
        let cand = local_app.join(exe_name("deno"));
        if cand.is_file() {
            return Some(cand);
        }
    }
    if let Some(home) = dirs::home_dir() {
        let cand = home.join(".deno").join("bin").join(exe_name("deno"));
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn locate_ffmpeg() -> Option<PathBuf> {
    let root_local = user_data_dir().join(exe_name("ffmpeg"));
    if root_local.is_file() {
        return Some(root_local);
    }
    let managed = bin_dir().join(exe_name("ffmpeg"));
    if managed.is_file() {
        return Some(managed);
    }
    find_in_path("ffmpeg")
}

fn deno_asset_name() -> &'static str {
    if cfg!(windows) {
        if cfg!(target_arch = "aarch64") {
            "deno-aarch64-pc-windows-msvc.zip"
        } else {
            "deno-x86_64-pc-windows-msvc.zip"
        }
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "deno-aarch64-apple-darwin.zip"
        } else {
            "deno-x86_64-apple-darwin.zip"
        }
    } else if cfg!(target_arch = "aarch64") {
        "deno-aarch64-unknown-linux-gnu.zip"
    } else {
        "deno-x86_64-unknown-linux-gnu.zip"
    }
}

fn ytdlp_asset_name() -> &'static str {
    if cfg!(windows) {
        if cfg!(target_arch = "aarch64") {
            "yt-dlp_arm64.exe"
        } else {
            "yt-dlp.exe"
        }
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp_linux"
    }
}

fn make_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("OmniDownloader/1.5.1")
        .build()
        .map_err(|e| e.to_string())
}

async fn atomic_download_file(url: &str, dest: &Path) -> Result<(), String> {
    let client = make_client()?;
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Download failed with status {} for {url}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let tmp = dest.with_extension("tmp");
    fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755));
    }
    fs::rename(&tmp, dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

async fn download_and_extract_zip_binary(
    url: &str,
    target_name: &str,
    dest: &Path,
) -> Result<(), String> {
    let client = make_client()?;
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Download failed with status {} for {url}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let tmp = dest.with_extension("tmp");

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut found = false;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        if name.ends_with(target_name) {
            let mut out = File::create(&tmp).map_err(|e| e.to_string())?;
            io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            found = true;
            break;
        }
    }
    if !found {
        return Err(format!("Binary '{target_name}' not found inside zip archive."));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755));
    }
    fs::rename(&tmp, dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Ensures yt-dlp binary exists and checks for updates (stable or nightly) every 24h.
pub async fn ensure_ytdlp(channel: &str, force_update: bool) -> Result<PathBuf, String> {
    let dest = bin_dir().join(exe_name("yt-dlp"));
    let needs_download = !dest.is_file()
        || force_update
        || now_secs().saturating_sub(read_last_check("ytdlp")) >= YTDLP_CHECK_INTERVAL_SECS;

    if needs_download {
        let repo = if channel == "nightly" {
            "yt-dlp/yt-dlp-nightly-builds"
        } else {
            "yt-dlp/yt-dlp"
        };
        let url = format!("https://github.com/{repo}/releases/latest/download/{}", ytdlp_asset_name());
        if let Err(e) = atomic_download_file(&url, &dest).await {
            if !dest.is_file() {
                return Err(e);
            }
        } else {
            write_last_check("ytdlp");
        }
    }
    Ok(dest)
}

/// Ensures deno binary exists and checks for updates every 30 days.
pub async fn ensure_deno(force_update: bool) -> Result<PathBuf, String> {
    if !force_update {
        if let Some(existing) = locate_deno() {
            if now_secs().saturating_sub(read_last_check("deno")) < DENO_CHECK_INTERVAL_SECS {
                return Ok(existing);
            }
        }
    }
    let dest = bin_dir().join(exe_name("deno"));
    let url = format!(
        "https://github.com/denoland/deno/releases/latest/download/{}",
        deno_asset_name()
    );
    match download_and_extract_zip_binary(&url, &exe_name("deno"), &dest).await {
        Ok(()) => {
            write_last_check("deno");
            Ok(dest)
        }
        Err(e) => locate_deno().ok_or(e),
    }
}

/// Ensures ffmpeg binary exists (reuses existing installs before downloading).
pub async fn ensure_ffmpeg() -> Result<PathBuf, String> {
    if let Some(existing) = locate_ffmpeg() {
        return Ok(existing);
    }
    let dest = user_data_dir().join(exe_name("ffmpeg"));
    let url = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";
    download_and_extract_zip_binary(url, &exe_name("ffmpeg"), &dest).await?;
    Ok(dest)
}
