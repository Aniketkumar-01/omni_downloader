/**
 * Module to handle real-time download progress tracking with dual-mode:
 * Server-Sent Events (SSE) + fallback polling to guarantee 100% responsiveness.
 */

export class ProgressTracker {
  constructor(taskId, { onProgress, onComplete, onError, onCancel }) {
    this.taskId = taskId;
    this.onProgress = onProgress || (() => {});
    this.onComplete = onComplete || (() => {});
    this.onError = onError || (() => {});
    this.onCancel = onCancel || (() => {});
    this.eventSource = null;
    this.pollInterval = null;
    this.tauriUnlisten = null;
    this.isFinished = false;
  }

  _formatSpeed(bytesPerSec) {
    if (!bytesPerSec || bytesPerSec <= 0) return "--";
    if (bytesPerSec >= 1024 * 1024) return `${(bytesPerSec / (1024 * 1024)).toFixed(2)} MB/s`;
    if (bytesPerSec >= 1024) return `${(bytesPerSec / 1024).toFixed(1)} KB/s`;
    return `${Math.round(bytesPerSec)} B/s`;
  }

  _formatEta(secs) {
    if (secs === null || secs === undefined || secs < 0) return "--";
    const s = Math.round(secs);
    const m = Math.floor(s / 60);
    const rem = s % 60;
    return `${String(m).padStart(2, "0")}:${String(rem).padStart(2, "0")}`;
  }

  handleUpdate(data) {
    if (this.isFinished) return;

    if (data.error) {
      this.isFinished = true;
      this.onError(data.error);
      this.close();
      return;
    }

    this.onProgress(data);

    if (data.status === "completed") {
      this.isFinished = true;
      this.onComplete(data);
      this.close();
    } else if (data.status === "error" || data.status === "failed") {
      this.isFinished = true;
      const msg = data.error_message || "An error occurred during download.";
      const err = new Error(msg);
      if (data.error_detail) {
        err.code = data.error_detail.code || "UNKNOWN";
        err.hint = data.error_detail.hint || "";
        err.source = data.error_detail.source || "platform";
      }
      this.onError(err);
      this.close();
      return;
    } else if (data.status === "cancelled") {
      this.isFinished = true;
      this.onCancel(data);
      this.close();
    }
  }

  start() {
    this.close();
    this.isFinished = false;

    // 0. Tauri v2 desktop mode: subscribe to native Rust "download-progress" events
    if (window.__TAURI__ && window.__TAURI__.event && window.__TAURI__.event.listen) {
      window.__TAURI__.event
        .listen("download-progress", (event) => {
          const p = event && event.payload;
          if (!p || p.task_id !== this.taskId) return;
          const pct =
            p.total_bytes && p.total_bytes > 0 && p.downloaded_bytes >= 0
              ? Math.min(100, (p.downloaded_bytes / p.total_bytes) * 100)
              : p.status === "completed"
                ? 100
                : 0;
          this.handleUpdate({
            task_id: p.task_id,
            status: p.status,
            progress: pct,
            downloaded_bytes: p.downloaded_bytes,
            total_bytes: p.total_bytes,
            speed_str: p.status === "completed" ? "Complete" : this._formatSpeed(p.speed),
            eta_str: p.status === "completed" ? "00:00" : this._formatEta(p.eta),
            output_files: p.filepath ? [p.filepath] : [],
            error_message: p.error || undefined,
          });
        })
        .then((unlisten) => {
          if (this.isFinished) {
            unlisten();
          } else {
            this.tauriUnlisten = unlisten;
          }
        })
        .catch((err) => console.warn("Tauri event listener error:", err));
      return;
    }

    // 1. Setup Server-Sent Events with auth token query param
    const token = window.__AUTH_TOKEN__ || "";
    const tokenParam = token ? `?token=${encodeURIComponent(token)}` : "";
    const url = `/api/progress/${encodeURIComponent(this.taskId)}${tokenParam}`;
    try {
      this.eventSource = new EventSource(url);

      this.eventSource.onmessage = (event) => {
        try {
          let raw = event.data;
          if (typeof raw === "string") {
            // Strip any accidental leading data: prefix
            raw = raw.replace(/^data:\s*/, "").trim();
          }
          const data = JSON.parse(raw);
          this.handleUpdate(data);
        } catch (err) {
          console.error("Failed to parse SSE payload:", err, event.data);
        }
      };

      this.eventSource.onerror = (err) => {
        // SSE connection dropped; fallback polling keeps progress alive seamlessly
        console.warn("SSE stream notice:", err);
      };
    } catch (e) {
      console.warn("EventSource initialization failed, using polling mode:", e);
    }

    // 2. Setup Fallback Polling (polls every 500ms) with auth header
    this.pollInterval = setInterval(async () => {
      if (this.isFinished) {
        clearInterval(this.pollInterval);
        return;
      }

      try {
        const headers = {};
        if (window.__AUTH_TOKEN__) {
          headers["X-Auth-Token"] = window.__AUTH_TOKEN__;
        }
        const response = await fetch(`/api/status/${encodeURIComponent(this.taskId)}`, { headers });
        if (!response.ok) return;
        const data = await response.json();
        this.handleUpdate(data);
      } catch (err) {
        // Ignore polling fetch hiccups
      }
    }, 500);
  }

  close() {
    if (this.tauriUnlisten) {
      this.tauriUnlisten();
      this.tauriUnlisten = null;
    }
    if (this.eventSource) {
      this.eventSource.close();
      this.eventSource = null;
    }
    if (this.pollInterval) {
      clearInterval(this.pollInterval);
      this.pollInterval = null;
    }
  }
}
