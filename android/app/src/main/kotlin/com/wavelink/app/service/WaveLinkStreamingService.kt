package com.wavelink.app.service

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import com.wavelink.app.MainActivity
import com.wavelink.app.R
import com.wavelink.app.session.WaveLinkSessionManager
import com.wavelink.core.protocol.StreamMode
import dagger.hilt.android.AndroidEntryPoint
import javax.inject.Inject

/**
 * Foreground service keeping audio capture and playback alive during active WaveLink streaming.
 * Uses strict dynamic ForegroundServiceType declarations matching the active stream mode & permissions.
 */
@AndroidEntryPoint
class WaveLinkStreamingService : Service() {

    @Inject
    lateinit var sessionManager: WaveLinkSessionManager

    companion object {
        private const val CHANNEL_ID = "wavelink_streaming_channel"
        private const val NOTIFICATION_ID = 4820
        private const val ACTION_START = "com.wavelink.action.START"
        private const val ACTION_STOP = "com.wavelink.action.STOP"
        private const val ACTION_TOGGLE_MUTE = "com.wavelink.action.TOGGLE_MUTE"
        private const val ACTION_DISCONNECT = "com.wavelink.action.DISCONNECT"
        private const val EXTRA_DEVICE_NAME = "device_name"
        private const val EXTRA_MODE = "stream_mode"

        fun start(context: Context, deviceName: String, mode: StreamMode) {
            val intent = Intent(context, WaveLinkStreamingService::class.java).apply {
                action = ACTION_START
                putExtra(EXTRA_DEVICE_NAME, deviceName)
                putExtra(EXTRA_MODE, mode.name)
            }
            ContextCompat.startForegroundService(context, intent)
        }

        fun stop(context: Context) {
            val intent = Intent(context, WaveLinkStreamingService::class.java).apply {
                action = ACTION_STOP
            }
            runCatching { context.stopService(intent) }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
                return START_NOT_STICKY
            }

            ACTION_TOGGLE_MUTE -> {
                sessionManager.toggleMute()
                return START_STICKY
            }

            ACTION_DISCONNECT -> {
                sessionManager.disconnect()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
                return START_NOT_STICKY
            }

            else -> {
                val deviceName = intent?.getStringExtra(EXTRA_DEVICE_NAME) ?: "Desktop"
                val modeName = intent?.getStringExtra(EXTRA_MODE) ?: StreamMode.DESKTOP_TO_ANDROID.name
                val mode = runCatching { StreamMode.valueOf(modeName) }.getOrDefault(StreamMode.DESKTOP_TO_ANDROID)
                ensureChannel()
                val notification = buildNotification(deviceName, mode)
                val fgsType = resolveForegroundServiceTypes(mode)
                ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, fgsType)
                return START_STICKY
            }
        }
    }

    private fun resolveForegroundServiceTypes(mode: StreamMode): Int {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return 0
        var mask = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
        val hasMic = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && hasMic &&
            (mode == StreamMode.ANDROID_MIC_TO_DESKTOP || mode == StreamMode.TWO_WAY)
        ) {
            mask = mask or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        }
        if (mode == StreamMode.ANDROID_AUDIO_TO_DESKTOP) {
            mask = mask or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        }
        return mask
    }

    private fun ensureChannel() {
        val nm = getSystemService(NotificationManager::class.java)
        val channel = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.notification_channel_name),
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "Persistent status notification while WaveLink audio streaming is active"
            setShowBadge(false)
        }
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(deviceName: String, mode: StreamMode): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val muteIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, WaveLinkStreamingService::class.java).apply { action = ACTION_TOGGLE_MUTE },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val disconnectIntent = PendingIntent.getService(
            this,
            2,
            Intent(this, WaveLinkStreamingService::class.java).apply { action = ACTION_DISCONNECT },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_wavelink_launcher)
            .setContentTitle(getString(R.string.notification_title))
            .setContentText("$deviceName • ${mode.name.replace('_', ' ').lowercase()}")
            .setContentIntent(openIntent)
            .setOngoing(true)
            .addAction(0, getString(R.string.mute), muteIntent)
            .addAction(0, getString(R.string.disconnect), disconnectIntent)
            .build()
    }
}
