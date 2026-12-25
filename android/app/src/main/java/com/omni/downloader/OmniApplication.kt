package com.omni.downloader

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.os.Build
import android.util.Log
import com.yausername.youtubedl_android.YoutubeDL
import com.yausername.ffmpeg.FFmpeg
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

class OmniApplication : Application() {

    companion object {
        const val CHANNEL_ID = "omni_downloader_channel"
        private const val TAG = "OmniApplication"
        var initError: String? = null
    }

    override fun onCreate() {
        super.onCreate()
        com.omni.downloader.data.DownloadTracker.init(this)
        initDownloadEngines()
        createNotificationChannel()
    }

    private fun initDownloadEngines() {
        try {
            // Set TMPDIR / TEMP / TMP to internal app cache so Python / yt-dlp never writes to read-only root '/'
            val tmpDir = java.io.File(cacheDir, "tmp").apply { mkdirs() }
            try {
                android.system.Os.setenv("TMPDIR", tmpDir.absolutePath, true)
                android.system.Os.setenv("TEMP", tmpDir.absolutePath, true)
                android.system.Os.setenv("TMP", tmpDir.absolutePath, true)
            } catch (envErr: Exception) {
                Log.w(TAG, "Failed setting TMPDIR env: ${envErr.message}")
            }

            // Initialize embedded CPython & yt-dlp native libraries
            YoutubeDL.getInstance().init(this)
            Log.i(TAG, "YoutubeDL engine successfully initialized.")

            // Initialize embedded FFmpeg mobile native binaries
            FFmpeg.getInstance().init(this)
            Log.i(TAG, "Embedded FFmpeg engine successfully initialized.")

            // Quietly update yt-dlp core in background (rate-limited to once every 24h)
            CoroutineScope(Dispatchers.IO).launch {
                try {
                    val prefs = getSharedPreferences("omni_engine_prefs", MODE_PRIVATE)
                    val lastCheck = prefs.getLong("last_ytdlp_check_ms", 0L)
                    val now = System.currentTimeMillis()
                    if (now - lastCheck >= 24L * 60L * 60L * 1000L) {
                        val status = YoutubeDL.getInstance().updateYoutubeDL(this@OmniApplication)
                        prefs.edit().putLong("last_ytdlp_check_ms", now).apply()
                        Log.i(TAG, "yt-dlp core background update status: $status")
                    }
                } catch (updateErr: Exception) {
                    Log.w(TAG, "yt-dlp core background update check: ${updateErr.message}")
                }
            }
        } catch (e: Exception) {
            initError = e.message ?: e.toString()
            Log.e(TAG, "Failed to initialize embedded download engine: ${e.message}", e)
        }
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val name = getString(R.string.notification_channel_name)
            val descriptionText = getString(R.string.notification_channel_desc)
            val importance = NotificationManager.IMPORTANCE_LOW
            val channel = NotificationChannel(CHANNEL_ID, name, importance).apply {
                description = descriptionText
                setShowBadge(false)
            }
            val notificationManager = getSystemService(NotificationManager::class.java)
            notificationManager?.createNotificationChannel(channel)
        }
    }
}
