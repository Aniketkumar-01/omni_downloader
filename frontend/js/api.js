/**
 * API client module for interacting with the FastAPI backend.
 */

const API_BASE = ""; // Relative to server root

/** True when running inside the Tauri v2 desktop shell (Phase 4 hybrid adapter). */
export function isTauri() {
  return Boolean(window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke);
}

function tauriInvoke(cmd, args = {}) {
  return window.__TAURI__.core.invoke(cmd, args);
}

function normalizeTauriMediaInfo(url, raw) {
  const isPlaylist = raw?._type === "playlist" || Array.isArray(raw?.entries);
  const platform = (raw?.extractor_key || "universal").toLowerCase();
  const entries = isPlaylist ? (raw.entries || []).filter(Boolean) : [raw];
  const items = entries.map((e, i) => ({
    id: String(e?.id || i + 1),
    title: e?.title || `Item ${i + 1}`,
    url: e?.url || e?.webpage_url || url,
    duration: e?.duration ?? null,
    duration_string: e?.duration_string ?? null,
    thumbnail: e?.thumbnail || (Array.isArray(e?.thumbnails) && e.thumbnails.length ? e.thumbnails[e.thumbnails.length - 1].url : null),
    channel: e?.uploader || e?.channel || platform,
    filesize: e?.filesize || e?.filesize_approx || null,
    filesize_formatted: null,
    quality_sizes: {},
    quality_sizes_formatted: {},
  }));
  return {
    url,
    is_playlist: isPlaylist,
    title: raw?.title || items[0]?.title || "Media",
    thumbnail: raw?.thumbnail || items[0]?.thumbnail || null,
    channel: raw?.uploader || raw?.channel || platform,
    platform,
    item_count: items.length,
    items,
    available_qualities: ["best", "2160p", "1440p", "1080p", "720p", "480p", "360p", "audio_mp3"],
    quality_sizes: {},
    quality_sizes_formatted: {},
    estimated_filesize: raw?.filesize || raw?.filesize_approx || null,
    filesize_formatted: null,
  };
}

export async function syncAuthToken() {
  if (isTauri()) return "";
  if (window.__AUTH_TOKEN__) return window.__AUTH_TOKEN__;
  try {
    const res = await fetch(`${API_BASE}/api/token`);
    if (res.ok) {
      const data = await res.json();
      if (data && data.token) {
        window.__AUTH_TOKEN__ = data.token;
        return data.token;
      }
    }
  } catch (err) {
    console.warn("Could not sync auth token:", err);
  }
  return "";
}

function getAuthHeaders(extra = {}) {
  const headers = { ...extra };
  if (window.__AUTH_TOKEN__) {
    headers["X-Auth-Token"] = window.__AUTH_TOKEN__;
  }
  return headers;
}

export async function fetchMediaInfo(url, cookieBrowser = null) {
  if (isTauri()) {
    const raw = await tauriInvoke("fetch_media_info", {
      url,
      cookieBrowser: cookieBrowser === "none" ? null : (cookieBrowser || null),
    });
    return normalizeTauriMediaInfo(url, raw);
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/info`, {
    method: "POST",
    headers: getAuthHeaders({
      "Content-Type": "application/json",
    }),
    body: JSON.stringify({
      url,
      cookie_browser: cookieBrowser === "none" ? "none" : (cookieBrowser || "none"),
    }),
  });

  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}));
    let msg = errorData.message || errorData.detail || `Server error (${response.status})`;
    const err = new Error(msg);
    err.code = errorData.code || "UNKNOWN";
    err.hint = errorData.hint || "";
    err.source = errorData.source || "platform";
    err.raw = errorData;
    throw err;
  }

  return await response.json();
}

export async function fetchBatchMediaInfo(urls, cookieBrowser = null) {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/batch/info`, {
    method: "POST",
    headers: getAuthHeaders({
      "Content-Type": "application/json",
    }),
    body: JSON.stringify({
      urls,
      cookie_browser: cookieBrowser === "none" ? "none" : (cookieBrowser || "none"),
    }),
  });

  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}));
    let msg = errorData.message || errorData.detail || `Batch request failed (${response.status})`;
    const err = new Error(msg);
    err.code = errorData.code || "UNKNOWN";
    err.hint = errorData.hint || "";
    err.source = errorData.source || "platform";
    err.raw = errorData;
    throw err;
  }

  return await response.json();
}

export async function startDownload({ url, urls = null, isPlaylist, selectedVideoIds, batchItems = null, playlistTitle = null, quality, cookieBrowser = null, downloadDir = null }) {
  if (isTauri()) {
    const taskId = await tauriInvoke("start_download", {
      url,
      quality: quality || "best",
      cookieBrowser: cookieBrowser === "none" ? null : (cookieBrowser || null),
      downloadDir: downloadDir || null,
    });
    return { task_id: taskId };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/download`, {
    method: "POST",
    headers: getAuthHeaders({
      "Content-Type": "application/json",
    }),
    body: JSON.stringify({
      url,
      urls: urls || undefined,
      is_playlist: isPlaylist,
      selected_video_ids: selectedVideoIds,
      batch_items: batchItems || undefined,
      playlist_title: playlistTitle || undefined,
      quality,
      cookie_browser: cookieBrowser === "none" ? "none" : (cookieBrowser || "none"),
      save_to_local_folder: true,
      download_dir: downloadDir || undefined,
    }),
  });

  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}));
    let msg = errorData.message || errorData.detail || `Download request failed (${response.status})`;
    const err = new Error(msg);
    err.code = errorData.code || "UNKNOWN";
    err.hint = errorData.hint || "";
    err.source = errorData.source || "platform";
    err.raw = errorData;
    throw err;
  }

  return await response.json();
}

export async function cancelTask(taskId) {
  if (isTauri()) {
    const ok = await tauriInvoke("cancel_download", { taskId });
    return { status: ok ? "cancelled" : "not_found" };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/tasks/${encodeURIComponent(taskId)}/cancel`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}));
    throw new Error(errorData.message || errorData.detail || "Failed to cancel task");
  }
  return await response.json();
}

export async function pauseTask(taskId) {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/tasks/${encodeURIComponent(taskId)}/pause`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}));
    throw new Error(errorData.message || errorData.detail || "Failed to pause task");
  }
  return await response.json();
}

export async function resumeTask(taskId) {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/tasks/${encodeURIComponent(taskId)}/resume`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}));
    throw new Error(errorData.message || errorData.detail || "Failed to resume task");
  }
  return await response.json();
}

export async function getAppVersion() {
  await syncAuthToken();
  try {
    const response = await fetch(`${API_BASE}/api/app/version`, {
      headers: getAuthHeaders(),
    });
    if (response.ok) {
      return await response.json();
    }
  } catch (_) {}
  return { version: "1.3.5" };
}

export async function getClipboardText() {
  if (isTauri()) {
    try {
      return (await tauriInvoke("get_clipboard_text")) || "";
    } catch (_) {
      return "";
    }
  }
  await syncAuthToken();
  try {
    const response = await fetch(`${API_BASE}/api/clipboard`, {
      headers: getAuthHeaders(),
    });
    if (response.ok) {
      const data = await response.json();
      return (data && data.text) || "";
    }
  } catch (_) {}
  return "";
}

export async function openDownloadsFolder(taskId = null) {
  if (isTauri()) {
    await tauriInvoke("open_folder", { path: null });
    return { status: "success" };
  }
  await syncAuthToken();
  const url = taskId 
    ? `${API_BASE}/api/open-folder?task_id=${encodeURIComponent(taskId)}`
    : `${API_BASE}/api/open-folder`;

  const response = await fetch(url, { 
    method: "POST",
    headers: getAuthHeaders(),
  });
  return await response.json();
}

export async function openFile(filePathOrTaskId) {
  if (isTauri()) {
    await tauriInvoke("open_file", { path: filePathOrTaskId });
    return { status: "success" };
  }
  const response = await fetch(`${API_BASE}/api/open-file?task_id=${encodeURIComponent(filePathOrTaskId)}`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.detail || "Failed to open file");
  }
  return await response.json();
}

export async function getDownloadDir() {
  if (isTauri()) {
    const s = await tauriInvoke("get_system_status");
    return { download_dir: s.download_dir };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/download-dir`, {
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to retrieve download directory");
  }
  return await response.json();
}

export async function setDownloadDir(dirPath) {
  if (isTauri()) {
    const saved = await tauriInvoke("set_download_dir", { downloadDir: dirPath });
    return { status: "success", download_dir: saved };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/download-dir`, {
    method: "POST",
    headers: getAuthHeaders({
      "Content-Type": "application/json",
    }),
    body: JSON.stringify({ download_dir: dirPath }),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to update download directory");
  }
  return await response.json();
}

export async function chooseFolder() {
  if (isTauri()) {
    return await tauriInvoke("choose_folder");
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/choose-folder`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to launch folder picker");
  }
  return await response.json();
}

export function getDownloadFileUrl(taskId) {
  const token = window.__AUTH_TOKEN__ ? `?token=${encodeURIComponent(window.__AUTH_TOKEN__)}` : "";
  return `${API_BASE}/api/file/${taskId}${token}`;
}

export async function checkCookiesStatus() {
  const response = await fetch(`${API_BASE}/api/cookies-status`, {
    headers: getAuthHeaders(),
  });
  return await response.json();
}

export async function uploadCookiesFile(file) {
  const response = await fetch(`${API_BASE}/api/upload-cookies`, {
    method: "POST",
    headers: getAuthHeaders({
      "Content-Type": "text/plain",
    }),
    body: file,
  });
  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}));
    throw new Error(errorData.message || errorData.detail || "Failed to upload cookies file");
  }
  return await response.json();
}

export async function deleteCookiesFile() {
  const response = await fetch(`${API_BASE}/api/cookies`, {
    method: "DELETE",
    headers: getAuthHeaders(),
  });
  return await response.json();
}

export async function getSystemStatus() {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/system-status`, {
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to retrieve system status");
  }
  return await response.json();
}

export async function installFfmpeg() {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/install-ffmpeg`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Automated installation failed");
  }
  return await response.json();
}

export async function checkAppUpdates(force = false) {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/app/update/check?force=${encodeURIComponent(force)}`, {
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to check for updates");
  }
  return await response.json();
}

export async function startAppUpdateDownload(downloadUrl, expectedSize = 0, versionTag = "latest") {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/app/update/download`, {
    method: "POST",
    headers: getAuthHeaders({
      "Content-Type": "application/json",
    }),
    body: JSON.stringify({
      download_url: downloadUrl,
      expected_size: expectedSize,
      version_tag: versionTag,
    }),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to initiate update download");
  }
  return await response.json();
}

export async function getAppUpdateProgress() {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/app/update/download-progress`, {
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to get update progress");
  }
  return await response.json();
}

export async function cancelAppUpdate() {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/app/update/cancel`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  return await response.json();
}

export async function applyAppUpdate(installerPath = null, silent = true) {
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/app/update/apply`, {
    method: "POST",
    headers: getAuthHeaders({
      "Content-Type": "application/json",
    }),
    body: JSON.stringify({
      installer_path: installerPath,
      silent: silent,
    }),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to execute installer");
  }
  return await response.json();
}

export async function getEngineVersion() {
  if (isTauri()) {
    const s = await tauriInvoke("get_system_status");
    return {
      installed_version: s.ytdlp_installed ? "managed" : "missing",
      channel: s.engine_channel || "stable",
      engine_dir: s.ytdlp_path || "",
    };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/engine/version`, {
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to retrieve engine version");
  }
  return await response.json();
}

export async function updateEngine() {
  if (isTauri()) {
    const s = await tauriInvoke("ensure_runtime_binaries");
    return { status: "success", current_version: s.ytdlp_installed ? "updated" : "missing" };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/engine/update`, {
    method: "POST",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to update engine");
  }
  return await response.json();
}

export async function setEngineChannel(channel, updateNow = true) {
  if (isTauri()) {
    const saved = await tauriInvoke("set_engine_channel", { channel, updateNow });
    return { status: "success", channel: saved };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/engine/channel`, {
    method: "POST",
    headers: getAuthHeaders({ "Content-Type": "application/json" }),
    body: JSON.stringify({ channel, update_now: updateNow }),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to switch engine channel");
  }
  return await response.json();
}

export async function listDownloads() {
  if (isTauri()) {
    return await tauriInvoke("list_downloads");
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/downloads`, {
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to load downloads");
  }
  return await response.json();
}

export async function deleteDownload(filePath) {
  if (isTauri()) {
    await tauriInvoke("delete_download", { path: filePath });
    return { status: "success" };
  }
  await syncAuthToken();
  const response = await fetch(`${API_BASE}/api/downloads?path=${encodeURIComponent(filePath)}`, {
    method: "DELETE",
    headers: getAuthHeaders(),
  });
  if (!response.ok) {
    const err = await response.json().catch(() => ({}));
    throw new Error(err.message || err.detail || "Failed to delete file");
  }
  return await response.json();
}

export async function openPathInFolder(folderPath) {
  if (isTauri()) {
    await tauriInvoke("open_folder", { path: folderPath || null });
    return { status: "success" };
  }
  return await openDownloadsFolder();
}
