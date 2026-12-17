package id.reqscope.reqscope_mobile

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.core.app.NotificationCompat
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class ReqScopeVpnService : VpnService() {

    companion object {
        const val ACTION_START = "id.reqscope.reqscope_mobile.action.START_VPN"
        const val ACTION_STOP = "id.reqscope.reqscope_mobile.action.STOP_VPN"
        const val EXTRA_APPS = "id.reqscope.reqscope_mobile.extra.APPS"

        private const val CHANNEL_ID = "reqscope_vpn_channel"
        private const val NOTIFICATION_ID = 4101
        private const val TAG = "ReqScopeVpnService"

        @Volatile
        var currentState: String = "disconnected"
            private set

        @Volatile
        private var stateListener: ((String) -> Unit)? = null

        private val mainHandler = Handler(Looper.getMainLooper())

        fun setStateListener(listener: ((String) -> Unit)?) {
            stateListener = listener
            if (listener != null) {
                val snapshot = currentState
                mainHandler.post { stateListener?.invoke(snapshot) }
            }
        }

        fun updateState(newState: String) {
            currentState = newState
            mainHandler.post { stateListener?.invoke(newState) }
        }
    }

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val cleanupScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val isRunning = AtomicBoolean(false)

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopVpnAndService()
            return START_NOT_STICKY
        }

        ensureNotificationChannel()
        startForegroundCompat(buildNotification("Starting traffic capture…"))

        if (!CoreBridge.isLoaded) {
            updateState("error:Native library reqscope_core not loaded (${CoreBridge.loadError ?: "missing"})")
            stopForegroundCompat()
            stopSelf()
            return START_NOT_STICKY
        }

        if (!isRunning.compareAndSet(false, true)) {
            return START_NOT_STICKY
        }

        updateState("connecting")
        val dataDir = filesDir.absolutePath
        val apps = intent?.getStringArrayListExtra(EXTRA_APPS)

        serviceScope.launch {
            var pfd: ParcelFileDescriptor? = null
            try {
                pfd = establishTun(apps)
                if (pfd == null) {
                    isRunning.set(false)
                    updateState("error:VPN interface establish failed (consent revoked or blocked)")
                    mainHandler.post {
                        stopForegroundCompat()
                        stopSelf()
                    }
                    return@launch
                }

                val initRc = CoreBridge.init(dataDir)
                if (initRc != 0) {
                    try {
                        pfd.close()
                    } catch (_: Exception) {
                    }
                    isRunning.set(false)
                    updateState("error:Core init failed ($initRc)")
                    mainHandler.post {
                        stopForegroundCompat()
                        stopSelf()
                    }
                    return@launch
                }

                // Rust takes ownership of the underlying OS fd via detachFd().
                val fd = pfd.detachFd()
                pfd = null

                val tunRc = CoreBridge.startTun(fd)
                if (tunRc == 0) {
                    mainHandler.post {
                        val nm = getSystemService(NotificationManager::class.java)
                        nm?.notify(NOTIFICATION_ID, buildNotification("Capturing HTTP/HTTPS traffic"))
                    }
                    updateState("connected")
                } else {
                    isRunning.set(false)
                    updateState("error:startTun failed ($tunRc)")
                    mainHandler.post {
                        stopForegroundCompat()
                        stopSelf()
                    }
                }
            } catch (t: Throwable) {
                Log.e(TAG, "Failed to start TUN", t)
                try {
                    pfd?.close()
                } catch (_: Exception) {
                }
                isRunning.set(false)
                updateState("error:${t.message ?: t.javaClass.simpleName}")
                mainHandler.post {
                    stopForegroundCompat()
                    stopSelf()
                }
            }
        }

        return START_NOT_STICKY
    }

    private fun establishTun(apps: List<String>?): ParcelFileDescriptor? {
        // IPv6 route keeps dual-stack traffic inside the TUN instead of leaking.
        return try {
            makeBuilder(apps, ipv6 = true).establish()
        } catch (e: Exception) {
            Log.w(TAG, "IPv6 route setup failed, falling back to IPv4-only: ${e.message}")
            makeBuilder(apps, ipv6 = false).establish()
        }
    }

    private fun makeBuilder(apps: List<String>?, ipv6: Boolean): Builder {
        val b = Builder()
            .setSession("We HTTP")
            .addAddress("10.215.0.2", 32)
            .addRoute("0.0.0.0", 0)
            .addDnsServer("10.215.0.1")
            .setMtu(1500)
        if (ipv6) b.addAddress("fd15:215::2", 128).addRoute("::", 0)
        // Allowed and disallowed lists are mutually exclusive. With an allow list
        // our own app is already outside the VPN, so upstream sockets never loop.
        var allowed = 0
        apps?.forEach { pkg ->
            if (pkg == packageName) return@forEach
            try {
                b.addAllowedApplication(pkg)
                allowed++
            } catch (e: Exception) {
                Log.w(TAG, "Skipping app $pkg: ${e.message}")
            }
        }
        if (allowed == 0) b.addDisallowedApplication(packageName)
        Log.i(TAG, if (allowed == 0) "VPN scope: all apps" else "VPN scope: $allowed selected app(s)")
        return b
    }

    private fun stopVpnAndService() {
        val wasRunning = isRunning.getAndSet(false)
        if (wasRunning || currentState != "disconnected") {
            cleanupScope.launch {
                if (CoreBridge.isLoaded) {
                    try {
                        CoreBridge.safeStop()
                    } catch (t: Throwable) {
                        Log.w(TAG, "CoreBridge.stop failed", t)
                    }
                }
            }
            updateState("disconnected")
        }
        stopForegroundCompat()
        stopSelf()
    }

    override fun onRevoke() {
        Log.i(TAG, "VPN revoked by system")
        stopVpnAndService()
        super.onRevoke()
    }

    override fun onDestroy() {
        stopVpnAndService()
        serviceScope.cancel()
        super.onDestroy()
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val manager = getSystemService(NotificationManager::class.java) ?: return
            val existing = manager.getNotificationChannel(CHANNEL_ID)
            if (existing == null) {
                val channel = NotificationChannel(
                    CHANNEL_ID,
                    "We HTTP Traffic Capture",
                    NotificationManager.IMPORTANCE_LOW
                ).apply {
                    description = "Active local VPN for HTTP/HTTPS traffic inspection"
                    setShowBadge(false)
                }
                manager.createNotificationChannel(channel)
            }
        }
    }

    private fun buildNotification(contentText: String): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val contentPendingIntent = PendingIntent.getActivity(
            this,
            0,
            openIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        val stopIntent = Intent(this, ReqScopeVpnService::class.java).apply {
            action = ACTION_STOP
        }
        val stopPendingIntent = PendingIntent.getService(
            this,
            1,
            stopIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle("We HTTP")
            .setContentText(contentText)
            .setContentIntent(contentPendingIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .addAction(android.R.drawable.ic_media_pause, "Stop", stopPendingIntent)
            .build()
    }

    private fun startForegroundCompat(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun stopForegroundCompat() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        } else {
            @Suppress("DEPRECATION")
            stopForeground(true)
        }
    }
}
