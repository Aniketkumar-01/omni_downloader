/**
 * Downloads Library / Manager Modal for OmniDownloader (Windows Tauri & FastAPI).
 * Lists downloaded media files with search, All/Video/Audio filters, Open, Show in Folder, and Delete.
 */

import { listDownloads, deleteDownload, openFile, openPathInFolder } from "../api.js";
import { showToast } from "./toast.js";

const btnOpen = document.getElementById("btn-open-downloads");
const modal = document.getElementById("downloads-library-modal");
const btnClose = document.getElementById("btn-close-downloads-modal");
const btnRefresh = document.getElementById("btn-refresh-downloads");
const btnOpenFolder = document.getElementById("btn-downloads-open-folder");
const searchInput = document.getElementById("downloads-search-input");
const filterTabs = document.querySelectorAll(".dl-filter-tab");
const summaryEl = document.getElementById("downloads-summary-text");
const listEl = document.getElementById("downloads-library-list");

let cachedItems = [];
let activeFilter = "all";
let searchQuery = "";
let currentDir = "";

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return "0 B";
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function formatDate(ms) {
  if (!ms) return "";
  try {
    return new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
  } catch (_) {
    return "";
  }
}

function escapeHtml(str) {
  return String(str || "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function renderList() {
  if (!listEl) return;
  const q = searchQuery.trim().toLowerCase();
  const filtered = cachedItems.filter((item) => {
    if (activeFilter !== "all" && item.kind !== activeFilter) return false;
    if (q && !item.name.toLowerCase().includes(q) && !(item.folder || "").toLowerCase().includes(q)) return false;
    return true;
  });

  if (summaryEl) {
    const totalBytes = filtered.reduce((acc, i) => acc + (i.size_bytes || 0), 0);
    summaryEl.textContent = `${filtered.length} ${filtered.length === 1 ? "file" : "files"} • ${formatBytes(totalBytes)}`;
  }

  if (filtered.length === 0) {
    listEl.innerHTML = `
      <div class="dl-empty-state">
        <p>${cachedItems.length === 0 ? "No downloaded media found yet." : "No files match your filter."}</p>
        <span>${currentDir ? escapeHtml(currentDir) : ""}</span>
      </div>
    `;
    return;
  }

  listEl.innerHTML = filtered
    .map(
      (item) => `
      <div class="dl-item-row" data-path="${escapeHtml(item.path)}">
        <span class="dl-kind-badge ${item.kind === "audio" ? "is-audio" : "is-video"}">
          ${item.kind === "audio" ? "AUDIO" : "VIDEO"}
        </span>
        <div class="dl-item-meta">
          <div class="dl-item-name" title="${escapeHtml(item.name)}">${escapeHtml(item.name)}</div>
          <div class="dl-item-sub">
            ${escapeHtml(item.ext.toUpperCase())} • ${formatBytes(item.size_bytes)} • ${formatDate(item.modified_ms)}${item.folder ? ` • 📁 ${escapeHtml(item.folder)}` : ""}
          </div>
        </div>
        <div class="dl-item-actions">
          <button type="button" class="dl-act-btn dl-act-play" data-action="open" title="Open / Play">
            ${item.kind === "audio" ? "Play" : "Open"}
          </button>
          <button type="button" class="dl-act-btn" data-action="folder" title="Open Folder">
            Folder
          </button>
          <button type="button" class="dl-act-btn dl-act-del" data-action="delete" title="Delete from disk">
            Delete
          </button>
        </div>
      </div>
    `
    )
    .join("");
}

async function refreshDownloads() {
  if (!listEl) return;
  listEl.innerHTML = `<div class="dl-empty-state"><p>Loading downloads...</p></div>`;
  try {
    const res = await listDownloads();
    cachedItems = Array.isArray(res?.items) ? res.items : [];
    currentDir = res?.download_dir || "";
    renderList();
  } catch (err) {
    listEl.innerHTML = `<div class="dl-empty-state"><p>Could not load downloads: ${escapeHtml(err.message)}</p></div>`;
  }
}

function openModal() {
  if (!modal) return;
  modal.style.display = "flex";
  refreshDownloads();
}

function closeModal() {
  if (!modal) return;
  modal.style.display = "none";
}

export function initDownloadsLibrary() {
  if (btnOpen) btnOpen.addEventListener("click", openModal);
  if (btnClose) btnClose.addEventListener("click", closeModal);
  if (modal) {
    modal.addEventListener("click", (e) => {
      if (e.target === modal) closeModal();
    });
  }
  if (btnRefresh) btnRefresh.addEventListener("click", refreshDownloads);
  if (btnOpenFolder) {
    btnOpenFolder.addEventListener("click", () => openPathInFolder(currentDir || null));
  }
  if (searchInput) {
    searchInput.addEventListener("input", () => {
      searchQuery = searchInput.value || "";
      renderList();
    });
  }
  filterTabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      activeFilter = tab.dataset.filter || "all";
      filterTabs.forEach((t) => t.classList.toggle("active", t === tab));
      renderList();
    });
  });

  if (listEl) {
    listEl.addEventListener("click", async (e) => {
      const btn = e.target.closest("button[data-action]");
      if (!btn) return;
      const row = btn.closest(".dl-item-row");
      const filePath = row?.dataset?.path;
      if (!filePath) return;
      const action = btn.dataset.action;

      if (action === "open") {
        try {
          await openFile(filePath);
        } catch (err) {
          showToast(err.message || "Could not open file", "error");
        }
      } else if (action === "folder") {
        const parent = filePath.replace(/[\\/][^\\/]+$/, "");
        openPathInFolder(parent || currentDir || null);
      } else if (action === "delete") {
        const name = filePath.split(/[\\/]/).pop();
        if (!window.confirm(`Delete "${name}" permanently from your PC?`)) return;
        try {
          await deleteDownload(filePath);
          cachedItems = cachedItems.filter((i) => i.path !== filePath);
          renderList();
          showToast(`Deleted ${name}`, "info");
        } catch (err) {
          showToast(err.message || "Delete failed", "error");
        }
      }
    });
  }
}
