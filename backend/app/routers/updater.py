"""
Application and yt-dlp core updater endpoints.
"""

import os
import sys
import json
import time
import shutil
import asyncio
import logging
import zipfile
import io
import urllib.request
import importlib
import subprocess
from pathlib import Path

from fastapi import APIRouter, HTTPException

from app.config import (
    APP_VERSION,
    GITHUB_REPO,
    USER_DATA_DIR,
    ENGINE_DIR,
    SETTINGS_FILE
)
from app.core.security import NO_WINDOW_FLAG
from app.models import (
    UpdateDownloadRequest,
    UpdateApplyRequest
)
from app.updater import updater, is_version_newer

logger = logging.getLogger("OmniDownloader.UpdaterRouter")
router = APIRouter(prefix="/api", tags=["Updater"])

_ENGINE_CHECK_FILE = USER_DATA_DIR / "engine_update_check.json"
_ENGINE_CHECK_INTERVAL_SEC = 24 * 60 * 60  # Check once every 24 hours automatically
_ENGINE_PACKAGES = ("yt-dlp", "yt-dlp-ejs")
_VALID_CHANNELS = ("stable", "nightly")


def get_engine_channel() -> str:
    """Returns configured yt-dlp update channel ('stable' or 'nightly')."""
    if SETTINGS_FILE.exists():
        try:
            data = json.loads(SETTINGS_FILE.read_text(encoding="utf-8"))
            ch = str(data.get("engine_channel", "stable")).lower()
            if ch in _VALID_CHANNELS:
                return ch
        except Exception:
            pass
    return "stable"


def set_engine_channel(channel: str) -> str:
    """Persists the yt-dlp update channel ('stable' or 'nightly') in settings.json."""
    ch = str(channel or "stable").strip().lower()
    if ch not in _VALID_CHANNELS:
        raise ValueError("Channel must be 'stable' or 'nightly'.")
    settings = {}
    if SETTINGS_FILE.exists():
        try:
            settings = json.loads(SETTINGS_FILE.read_text(encoding="utf-8"))
        except Exception:
            settings = {}
    settings["engine_channel"] = ch
    SETTINGS_FILE.write_text(json.dumps(settings, indent=2), encoding="utf-8")
    return ch


def _fetch_latest_nightly_wheel(timeout: int = 15) -> tuple[str, str]:
    """Queries GitHub Releases for yt-dlp-nightly-builds pure-Python wheel."""
    req = urllib.request.Request(
        "https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest",
        headers={"User-Agent": f"OmniDownloader/{APP_VERSION}", "Accept": "application/vnd.github.v3+json"}
    )
    with urllib.request.urlopen(req, timeout=timeout) as r:
        data = json.loads(r.read().decode("utf-8"))
    version = (data.get("tag_name") or "").lstrip("vV")
    for asset in data.get("assets", []):
        name = asset.get("name", "")
        if name.endswith(".whl") and "py3-none-any" in name:
            return version, asset.get("browser_download_url", "")
    raise RuntimeError("Could not locate yt-dlp nightly wheel asset on GitHub.")


def _get_installed_pkg_version(pkg_name: str) -> str:
    """Returns installed version string for a pure-python engine package, or '0.0.0'."""
    if pkg_name == "yt-dlp":
        try:
            import yt_dlp
            return getattr(yt_dlp.version, "__version__", "0.0.0")
        except Exception:
            return "0.0.0"
    try:
        import importlib.metadata as meta
        return meta.version(pkg_name)
    except Exception:
        return "0.0.0"


def _fetch_latest_pypi_wheel(pkg_name: str, timeout: int = 15) -> tuple[str, str]:
    """Queries PyPI JSON for (latest_version, wheel_url) of a pure-Python wheel."""
    req = urllib.request.Request(
        f"https://pypi.org/pypi/{pkg_name}/json",
        headers={"User-Agent": f"OmniDownloader/{APP_VERSION}"}
    )
    with urllib.request.urlopen(req, timeout=timeout) as r:
        pypi_data = json.loads(r.read().decode("utf-8"))
    version = pypi_data.get("info", {}).get("version", "")
    urls = pypi_data.get("urls", [])
    whl_url = None
    for entry in urls:
        fn = entry.get("filename", "")
        if fn.endswith(".whl") and "py3-none-any" in fn:
            whl_url = entry.get("url")
            break
    if not whl_url and urls:
        whl_url = urls[0].get("url")
    if not version or not whl_url:
        raise RuntimeError(f"Could not locate wheel for {pkg_name} on PyPI.")
    return version, whl_url


def _cleanup_old_dist_info(pkg_prefix: str) -> None:
    """Removes stale dist-info and data directories for pkg_prefix in ENGINE_DIR."""
    if not ENGINE_DIR.exists():
        return
    for entry in ENGINE_DIR.iterdir():
        if entry.is_dir() and entry.name.startswith(pkg_prefix) and (
            entry.name.endswith(".dist-info") or entry.name.endswith(".data")
        ):
            try:
                shutil.rmtree(entry)
            except Exception:
                pass


def sync_engine_packages(force: bool = False, channel: str | None = None) -> dict:
    """
    Checks PyPI (or GitHub nightly builds when channel='nightly') for newer pure-Python
    wheels of yt-dlp and yt-dlp-ejs and updates ENGINE_DIR with backup/rollback safety.
    When force=False, skips network checks if already checked within the last 24 hours.
    """
    active_channel = channel if channel in _VALID_CHANNELS else get_engine_channel()
    now = time.time()
    if not force and _ENGINE_CHECK_FILE.exists():
        try:
            meta = json.loads(_ENGINE_CHECK_FILE.read_text(encoding="utf-8"))
            if (
                meta.get("channel", "stable") == active_channel
                and now - float(meta.get("last_check", 0)) < _ENGINE_CHECK_INTERVAL_SEC
            ):
                return {"status": "skipped", "reason": "checked_recently", "channel": active_channel}
        except Exception:
            pass

    import yt_dlp
    prev_version = getattr(yt_dlp.version, "__version__", "unknown")
    backup_dir = USER_DATA_DIR / "engine_backup"
    updated_pkgs = {}

    try:
        # Check which packages actually have a newer release
        pending: list[tuple[str, str, str, str]] = []
        for pkg in _ENGINE_PACKAGES:
            installed = _get_installed_pkg_version(pkg)
            if pkg == "yt-dlp" and active_channel == "nightly":
                try:
                    latest, whl_url = _fetch_latest_nightly_wheel()
                except Exception as n_err:
                    logger.warning(f"Nightly lookup failed, falling back to stable PyPI: {n_err}")
                    latest, whl_url = _fetch_latest_pypi_wheel(pkg)
            else:
                latest, whl_url = _fetch_latest_pypi_wheel(pkg)
            if force or is_version_newer(latest, installed):
                pending.append((pkg, installed, latest, whl_url))

        # Record check timestamp so startup doesn't re-hit network repeatedly
        try:
            _ENGINE_CHECK_FILE.write_text(
                json.dumps({"last_check": now, "channel": active_channel}),
                encoding="utf-8"
            )
        except Exception:
            pass

        if not pending:
            logger.info(f"Engine packages already up to date (yt-dlp {prev_version}, channel={active_channel}).")
            return {
                "status": "up_to_date",
                "channel": active_channel,
                "previous_version": prev_version,
                "current_version": prev_version,
                "updated": {}
            }

        # Backup existing ENGINE_DIR before modifying
        if backup_dir.exists():
            shutil.rmtree(backup_dir)
        if ENGINE_DIR.exists():
            shutil.copytree(ENGINE_DIR, backup_dir)

        for pkg, installed, latest, whl_url in pending:
            logger.info(f"Updating {pkg}: {installed} -> {latest}...")
            dl_req = urllib.request.Request(whl_url, headers={"User-Agent": f"OmniDownloader/{APP_VERSION}"})
            with urllib.request.urlopen(dl_req, timeout=45) as whl_r:
                raw_bytes = whl_r.read()
            _cleanup_old_dist_info(pkg.replace("-", "_") + "-")
            with zipfile.ZipFile(io.BytesIO(raw_bytes)) as z:
                z.extractall(str(ENGINE_DIR))
            updated_pkgs[pkg] = f"{installed} -> {latest}"

        # Invalidate caches and reload yt_dlp in-process
        importlib.invalidate_caches()
        if str(ENGINE_DIR) not in sys.path:
            sys.path.insert(0, str(ENGINE_DIR))
        importlib.reload(yt_dlp)
        new_version = getattr(yt_dlp.version, "__version__", "unknown")
        logger.info(f"Engine auto-update complete: {updated_pkgs}")
        return {
            "status": "success",
            "previous_version": prev_version,
            "current_version": new_version,
            "updated": updated_pkgs
        }
    except Exception as e:
        logger.error(f"Engine update failed, rolling back: {e}")
        if backup_dir.exists():
            try:
                if ENGINE_DIR.exists():
                    shutil.rmtree(ENGINE_DIR)
                shutil.copytree(backup_dir, ENGINE_DIR)
            except Exception as rb_err:
                logger.error(f"Rollback error: {rb_err}")
        raise
    finally:
        if backup_dir.exists():
            try:
                shutil.rmtree(backup_dir)
            except Exception:
                pass


@router.get("/engine/version")
async def get_engine_version():
    """Returns currently loaded yt-dlp version and active update channel."""
    import yt_dlp
    return {
        "installed_version": getattr(yt_dlp.version, "__version__", "unknown"),
        "channel": get_engine_channel(),
        "engine_dir": str(ENGINE_DIR)
    }


@router.post("/engine/channel")
async def update_engine_channel(payload: dict):
    """Switches yt-dlp update channel between 'stable' and 'nightly' and persists it."""
    channel = str((payload or {}).get("channel", "")).strip().lower()
    if channel not in _VALID_CHANNELS:
        raise HTTPException(status_code=400, detail="Invalid channel. Use 'stable' or 'nightly'.")
    saved = set_engine_channel(channel)
    if (payload or {}).get("update_now"):
        try:
            result = await asyncio.to_thread(sync_engine_packages, True, saved)
            return {"status": "success", "channel": saved, "update": result}
        except Exception as e:
            raise HTTPException(status_code=500, detail=f"Channel saved ({saved}), but update failed: {e}")
    return {"status": "success", "channel": saved}


@router.post("/engine/update")
async def update_engine():
    """
    Installs/updates yt-dlp and yt-dlp-ejs into isolated user data engine directory.
    Uses direct pure-python PyPI wheel extraction (works identically in dev and frozen EXE).
    """
    import yt_dlp
    prev_version = getattr(yt_dlp.version, "__version__", "unknown")
    try:
        return await asyncio.to_thread(sync_engine_packages, True)
    except Exception as e:
        raise HTTPException(
            status_code=500,
            detail=f"Engine update failed: {str(e)}. Previous version {prev_version} retained."
        )


@router.get("/app/version")
async def get_app_version():
    """Returns current OmniDownloader application version and repository."""
    return {
        "version": APP_VERSION,
        "repository": GITHUB_REPO
    }


@router.get("/app/update/check")
async def check_app_update(force: bool = False):
    """
    Checks GitHub Releases for new OmniDownloader versions.
    Supports force parameter to bypass cache.
    """
    result = await asyncio.to_thread(updater.check_for_updates, force=force)
    return result


@router.post("/app/update/download")
async def start_app_update_download(req: UpdateDownloadRequest):
    """Initiates streaming download of update installer in background."""
    from urllib.parse import urlparse
    parsed = urlparse(req.download_url)
    allowed_hosts = ("github.com", "objects.githubusercontent.com", "api.github.com")
    if parsed.scheme.lower() != "https" or parsed.netloc.lower() not in allowed_hosts:
        raise HTTPException(
            status_code=400,
            detail="Update URL must be an authorized HTTPS GitHub release URL."
        )

    result = await asyncio.to_thread(
        updater.start_download,
        download_url=req.download_url,
        expected_size=req.expected_size or 0,
        version_tag=req.version_tag or "latest"
    )
    return result


@router.get("/app/update/download-progress")
async def get_app_update_progress():
    """Returns current status and telemetry of the update download."""
    return updater.get_status()


@router.post("/app/update/cancel")
async def cancel_app_update():
    """Cancels active update download."""
    return updater.cancel_download()


@router.post("/app/update/apply")
async def apply_app_update(req: UpdateApplyRequest):
    """
    Executes the Inno Setup installer and initiates clean application restart.
    """
    try:
        result = updater.apply_update(
            installer_path=req.installer_path,
            silent=req.silent
        )
        return result
    except Exception as e:
        logger.error(f"Failed to apply update: {e}", exc_info=True)
        raise HTTPException(status_code=500, detail=str(e))
