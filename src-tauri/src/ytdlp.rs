use crate::binaries::{ensure_deno, ensure_ytdlp, locate_ffmpeg};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgressEvent {
    pub task_id: String,
    pub status: String,
    pub downloaded_bytes: Option<f64>,
    pub total_bytes: Option<f64>,
    pub speed: Option<f64>,
    pub eta: Option<f64>,
    pub filepath: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct ActiveProcesses {
    pub children: Arc<Mutex<HashMap<String, u32>>>,
}

impl ActiveProcesses {
    pub async fn register(&self, task_id: &str, pid: u32) {
        self.children.lock().await.insert(task_id.to_string(), pid);
    }

    pub async fn remove(&self, task_id: &str) {
        self.children.lock().await.remove(task_id);
    }

    pub async fn cancel(&self, task_id: &str) -> bool {
        if let Some(pid) = self.children.lock().await.remove(task_id) {
            #[cfg(windows)]
            {
                let mut cmd = std::process::Command::new("taskkill");
                cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
                let _ = cmd.status();
            }
            #[cfg(not(windows))]
            {
                let _ = std::process::Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .status();
            }
            return true;
        }
        false
    }
}

fn is_youtube_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    lower.contains("youtube.com") || lower.contains("youtu.be")
}

fn build_common_args(
    cookie_browser: Option<&str>,
    deno_path: Option<&Path>,
    ffmpeg_path: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        "--ignore-config".to_string(),
        "--no-warnings".to_string(),
        "--windows-filenames".to_string(),
    ];
    if let Some(deno) = deno_path {
        args.push("--js-runtimes".to_string());
        args.push(format!("deno:{}", deno.display()));
    }
    if let Some(ff) = ffmpeg_path {
        args.push("--ffmpeg-location".to_string());
        args.push(ff.display().to_string());
    }
    if let Some(browser) = cookie_browser {
        let b = browser.trim().to_lowercase();
        if !b.is_empty() && b != "none" {
            args.push("--cookies-from-browser".to_string());
            args.push(b);
        }
    }
    args
}

pub fn build_format_selector(quality: &str, url: &str) -> String {
    if quality == "audio_mp3" {
        return "bestaudio/best".to_string();
    }
    let avoid_opus = cfg!(windows) && is_youtube_url(url);
    let audio_sel = if avoid_opus {
        "(bestaudio[acodec!=opus]/bestaudio)"
    } else {
        "bestaudio"
    };
    match quality {
        "2160p" | "4k" => format!("bestvideo[height<=?2160]+{audio_sel}/best[height<=?2160]/bestvideo+bestaudio/best"),
        "1440p" | "2k" => format!("bestvideo[height<=?1440]+{audio_sel}/best[height<=?1440]/bestvideo+bestaudio/best"),
        "1080p" => format!("bestvideo[height<=?1080]+{audio_sel}/best[height<=?1080]/bestvideo+bestaudio/best"),
        "720p" => format!("bestvideo[height<=?720]+{audio_sel}/best[height<=?720]/bestvideo+bestaudio/best"),
        "480p" => format!("bestvideo[height<=?480]+{audio_sel}/best[height<=?480]/bestvideo+bestaudio/best"),
        "360p" => format!("bestvideo[height<=?360]+{audio_sel}/best[height<=?360]/bestvideo+bestaudio/best"),
        _ => format!("bestvideo+{audio_sel}/bestvideo+bestaudio/best"),
    }
}

pub async fn fetch_info(
    url: String,
    cookie_browser: Option<String>,
    channel: &str,
) -> Result<serde_json::Value, String> {
    let ytdlp = ensure_ytdlp(channel, false).await?;
    let deno = ensure_deno(false).await.ok();
    let ffmpeg = locate_ffmpeg();

    let mut args = vec![
        url.clone(),
        "--dump-single-json".to_string(),
        "--skip-download".to_string(),
        "--ignore-errors".to_string(),
    ];
    args.extend(build_common_args(
        cookie_browser.as_deref(),
        deno.as_deref(),
        ffmpeg.as_deref(),
    ));

    let mut cmd = Command::new(&ytdlp);
    cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output().await.map_err(|e| e.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        return Err(stderr.trim().to_string());
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

fn parse_progress_line(task_id: &str, line: &str) -> Option<DownloadProgressEvent> {
    if let Some(rest) = line.strip_prefix("OMNI;") {
        let parts: Vec<&str> = rest.split(';').collect();
        if parts.len() >= 6 {
            let total = parts[2]
                .parse::<f64>()
                .ok()
                .or_else(|| parts[3].parse::<f64>().ok());
            return Some(DownloadProgressEvent {
                task_id: task_id.to_string(),
                status: parts[0].to_string(),
                downloaded_bytes: parts[1].parse::<f64>().ok(),
                total_bytes: total,
                speed: parts[4].parse::<f64>().ok(),
                eta: parts[5].parse::<f64>().ok(),
                filepath: None,
                error: None,
            });
        }
    }
    None
}

fn is_outdated_or_403(stderr: &str) -> bool {
    let lower = stderr.to_lowercase();
    lower.contains("http error 403")
        || lower.contains("unable to extract")
        || lower.contains("signature extraction failed")
        || lower.contains("n challenge solving failed")
}

#[allow(clippy::too_many_arguments)]
pub async fn run_download(
    app: AppHandle,
    procs: ActiveProcesses,
    task_id: String,
    url: String,
    quality: String,
    output_dir: String,
    cookie_browser: Option<String>,
    channel: String,
) -> Result<Option<String>, String> {
    let mut attempt = 0;
    loop {
        let force_update = attempt > 0;
        let ytdlp = ensure_ytdlp(&channel, force_update).await?;
        let deno = ensure_deno(false).await.ok();
        let ffmpeg = locate_ffmpeg();

        let mut args = vec![
            url.clone(),
            "--progress".to_string(),
            "--newline".to_string(),
            "--progress-template".to_string(),
            "OMNI;%(progress.status)s;%(progress.downloaded_bytes)s;%(progress.total_bytes)s;%(progress.total_bytes_estimate)s;%(progress.speed)s;%(progress.eta)s".to_string(),
            "--progress-delta".to_string(),
            "0.5".to_string(),
            "--no-mtime".to_string(),
            "--paths".to_string(),
            output_dir.clone(),
            "--output".to_string(),
            "%(title).150B [%(id)s].%(ext)s".to_string(),
            "--print".to_string(),
            "after_move:filepath".to_string(),
            "--format".to_string(),
            build_format_selector(&quality, &url),
        ];

        if is_youtube_url(&url) {
            args.push("--sleep-requests".to_string());
            args.push("0.75".to_string());
            args.push("--sleep-interval".to_string());
            args.push("2".to_string());
            args.push("--max-sleep-interval".to_string());
            args.push("5".to_string());
        }

        if quality == "audio_mp3" {
            args.extend(["-x".to_string(), "--audio-format".to_string(), "mp3".to_string()]);
        } else if ffmpeg.is_some() {
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().min(12))
                .unwrap_or(4);
            args.extend([
                "--remux-video".to_string(),
                "mp4".to_string(),
                "--postprocessor-args".to_string(),
                format!("ffmpeg:-threads {threads}"),
            ]);
        }

        args.extend(build_common_args(
            cookie_browser.as_deref(),
            deno.as_deref(),
            ffmpeg.as_deref(),
        ));

        let mut cmd = Command::new(&ytdlp);
        cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        if let Some(pid) = child.id() {
            procs.register(&task_id, pid).await;
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let app_out = app.clone();
        let tid_out = task_id.clone();

        let out_handle = tokio::spawn(async move {
            let mut final_path: Option<String> = None;
            if let Some(out) = stdout {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(evt) = parse_progress_line(&tid_out, &line) {
                        let _ = app_out.emit("download-progress", evt);
                    } else if !line.trim().is_empty() && !line.starts_with('[') {
                        final_path = Some(line.trim().to_string());
                    }
                }
            }
            final_path
        });

        let err_handle = tokio::spawn(async move {
            let mut buf = String::new();
            if let Some(err) = stderr {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    buf.push_str(&line);
                    buf.push('\n');
                }
            }
            buf
        });

        let status = child.wait().await.map_err(|e| e.to_string())?;
        procs.remove(&task_id).await;
        let final_path = out_handle.await.ok().flatten();
        let err_text = err_handle.await.unwrap_or_default();

        if status.success() {
            let _ = app.emit(
                "download-progress",
                DownloadProgressEvent {
                    task_id: task_id.clone(),
                    status: "completed".to_string(),
                    downloaded_bytes: None,
                    total_bytes: None,
                    speed: None,
                    eta: None,
                    filepath: final_path.clone(),
                    error: None,
                },
            );
            return Ok(final_path);
        }

        // Auto-retry once on 403 / ENGINE_OUTDATED after forcing yt-dlp update
        if attempt == 0 && is_outdated_or_403(&err_text) {
            attempt += 1;
            continue;
        }

        let clean_err = err_text.trim().to_string();
        let _ = app.emit(
            "download-progress",
            DownloadProgressEvent {
                task_id: task_id.clone(),
                status: "failed".to_string(),
                downloaded_bytes: None,
                total_bytes: None,
                speed: None,
                eta: None,
                filepath: None,
                error: Some(clean_err.clone()),
            },
        );
        return Err(clean_err);
    }
}
