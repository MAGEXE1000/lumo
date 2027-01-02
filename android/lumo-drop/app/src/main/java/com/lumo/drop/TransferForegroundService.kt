package com.lumo.drop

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
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

class TransferForegroundService : Service() {

    companion object {
        const val ACTION_CANCEL = "com.lumo.drop.ACTION_CANCEL_TRANSFER"
        private const val CHANNEL_ID = "lumo_drop_transfers"
        private const val NOTIF_ID = 48321
    }

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var collectorJob: Job? = null
    private var lastUpdateMs = 0L

    override fun onCreate() {
        super.onCreate()
        ensureChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_CANCEL) {
            TransferManager.cancelActive()
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }

        val initial = buildNotification(TransferManager.state.value)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIF_ID, initial, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            startForeground(NOTIF_ID, initial)
        }

        if (collectorJob == null) {
            collectorJob = serviceScope.launch {
                TransferManager.state.collectLatest { st ->
                    val now = System.currentTimeMillis()
                    if (st.isActive) {
                        if (now - lastUpdateMs >= 160L) {
                            notifyManager(buildNotification(st))
                            lastUpdateMs = now
                        }
                    } else {
                        // Show crisp final state briefly, then detach foreground service
                        if (st.isSuccess || st.isError) {
                            notifyManager(buildNotification(st))
                        }
                        stopForeground(
                            if (st.isCanceled || st.isUnpaired) STOP_FOREGROUND_REMOVE else STOP_FOREGROUND_DETACH
                        )
                        stopSelf()
                    }
                }
            }
        }

        return START_NOT_STICKY
    }

    override fun onDestroy() {
        collectorJob?.cancel()
        serviceScope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun ensureChannel() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (nm.getNotificationChannel(CHANNEL_ID) != null) return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Drop transfers",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "Drop live transfer progress and cancel controls"
            setShowBadge(false)
        }
        nm.createNotificationChannel(channel)
    }

    private fun notifyManager(notification: Notification) {
        runCatching {
            val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            nm.notify(NOTIF_ID, notification)
        }
    }

    private fun buildNotification(st: TransferUiState): Notification {
        val openIntent = Intent(this, ShareReceiverActivity::class.java).apply {
            putExtra(ShareReceiverActivity.EXTRA_ATTACH_ONLY, true)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        }
        val openPi = PendingIntent.getActivity(
            this,
            1,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val cancelIntent = Intent(this, TransferForegroundService::class.java).apply {
            action = ACTION_CANCEL
        }
        val cancelPi = PendingIntent.getService(
            this,
            2,
            cancelIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )

        val contentText = buildString {
            append(st.subtitle)
            st.speedLabel?.takeIf { st.isActive }?.let { append(" · ").append(it) }
            st.etaLabel?.takeIf { st.isActive }?.let { append(" · ").append(it) }
        }

        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_launcher_monochrome)
            .setContentTitle(st.title)
            .setContentText(contentText)
            .setContentIntent(openPi)
            .setOnlyAlertOnce(true)
            .setColor(0xFF000000.toInt())
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)

        if (st.isActive) {
            builder
                .setOngoing(true)
                .setProgress(1000, (st.progress * 1000f).toInt().coerceIn(0, 1000), st.indeterminate)
                .addAction(0, "Cancel", cancelPi)
        } else {
            builder
                .setOngoing(false)
                .setAutoCancel(true)
                .setProgress(0, 0, false)
        }

        return builder.build()
    }
}
