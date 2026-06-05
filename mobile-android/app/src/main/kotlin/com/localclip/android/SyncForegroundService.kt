package com.localclip.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat

/**
 * Foreground service that keeps the LocalClip process alive AND gives it the
 * elevated process state required to read the system clipboard while another
 * app is on top. On Android 10+ background clipboard reads are blocked for
 * normal apps; binding an AccessibilityService alone is not actually enough
 * on stock AOSP / MIUI. A foreground service is the standard, supported way.
 *
 * Trade-off: Android requires a persistent notification for any foreground
 * service. We use a `MIN`-importance channel so it sits silently at the bottom
 * of the notification shade — no sound, no peek, no heads-up. It is the price
 * of background sync.
 */
class SyncForegroundService : Service() {

    override fun onCreate() {
        super.onCreate()
        ensureChannel()
        val notif = buildNotification()
        // dataSync is the appropriate fgs type for syncing app state to/from
        // network. Required from Android 14 onward.
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            startForeground(NOTIF_ID, notif)
        }
        // Wire the core: from now on, clipboard listener callbacks reach us in
        // the elevated foreground-service state, so reads succeed in the bg.
        LocalClipController.ensureStarted(applicationContext)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int = START_STICKY

    override fun onBind(intent: Intent?): IBinder? = null

    private fun ensureChannel() {
        val nm = getSystemService(NotificationManager::class.java)
        if (nm.getNotificationChannel(CHANNEL_ID) != null) return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "LocalClip background sync",
            NotificationManager.IMPORTANCE_MIN,
        ).apply {
            description = "Lets LocalClip read clipboard changes while another app is open."
            setShowBadge(false)
            enableLights(false)
            enableVibration(false)
        }
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(): Notification {
        val openApp = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentTitle("LocalClip")
            .setContentText("Syncing clipboard with your devices")
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setOngoing(true)
            .setShowWhen(false)
            .setContentIntent(openApp)
            .build()
    }

    companion object {
        private const val CHANNEL_ID = "localclip_sync"
        private const val NOTIF_ID = 1001

        fun start(ctx: Context) {
            ContextCompat.startForegroundService(ctx, Intent(ctx, SyncForegroundService::class.java))
        }
    }
}
