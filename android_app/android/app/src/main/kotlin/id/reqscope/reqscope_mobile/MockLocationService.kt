package id.reqscope.reqscope_mobile

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.location.Criteria
import android.location.Location
import android.location.LocationManager
import android.location.provider.ProviderProperties
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.core.app.NotificationCompat
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.random.Random
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

class MockLocationService : Service() {

    companion object {
        const val ACTION_START = "id.reqscope.reqscope_mobile.action.START_MOCK_LOC"
        const val ACTION_UPDATE = "id.reqscope.reqscope_mobile.action.UPDATE_MOCK_LOC"
        const val ACTION_STOP = "id.reqscope.reqscope_mobile.action.STOP_MOCK_LOC"

        const val EXTRA_LAT = "lat"
        const val EXTRA_LNG = "lng"
        const val EXTRA_ALTITUDE = "altitude"
        const val EXTRA_ACCURACY = "accuracy"
        const val EXTRA_JITTER = "jitter"
        const val EXTRA_INTERVAL_MS = "intervalMs"
        const val EXTRA_ALL_PROVIDERS = "allProviders"

        private const val CHANNEL_ID = "reqscope_mock_loc_channel"
        private const val NOTIFICATION_ID = 4102
        private const val TAG = "MockLocationService"

        @Volatile
        var currentState: String = "stopped"
            private set

        @Volatile
        var currentLat: Double = -6.191240

        @Volatile
        var currentLng: Double = 106.872110

        @Volatile
        var currentAltitude: Double = 15.0

        @Volatile
        var currentAccuracy: Float = 5.0f

        @Volatile
        var currentJitterMeters: Double = 2.0

        @Volatile
        var currentIntervalMs: Long = 1000L

        @Volatile
        var currentAllProviders: Boolean = true

        @Volatile
        private var stateListener: ((String) -> Unit)? = null

        private val mainHandler = Handler(Looper.getMainLooper())

        fun setStateListener(listener: ((String) -> Unit)?) {
            stateListener = listener
            if (listener != null) {
                val snap = currentState
                mainHandler.post { stateListener?.invoke(snap) }
            }
        }

        fun updateState(newState: String) {
            currentState = newState
            mainHandler.post { stateListener?.invoke(newState) }
        }
    }

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var loopJob: Job? = null
    private val activeProviders = mutableListOf<String>()
    private val isRunning = AtomicBoolean(false)
    private lateinit var locationManager: LocationManager

    override fun onCreate() {
        super.onCreate()
        locationManager = getSystemService(Context.LOCATION_SERVICE) as LocationManager
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val action = intent?.action
        if (action == ACTION_STOP) {
            stopMockingAndSelf()
            return START_NOT_STICKY
        }

        if (intent != null) {
            if (intent.hasExtra(EXTRA_LAT)) currentLat = intent.getDoubleExtra(EXTRA_LAT, currentLat)
            if (intent.hasExtra(EXTRA_LNG)) currentLng = intent.getDoubleExtra(EXTRA_LNG, currentLng)
            if (intent.hasExtra(EXTRA_ALTITUDE)) {
                currentAltitude = intent.getDoubleExtra(EXTRA_ALTITUDE, currentAltitude).coerceIn(-500.0, 9000.0)
            }
            if (intent.hasExtra(EXTRA_ACCURACY)) {
                currentAccuracy = intent.getFloatExtra(EXTRA_ACCURACY, currentAccuracy).coerceIn(1f, 200f)
            }
            if (intent.hasExtra(EXTRA_JITTER)) {
                currentJitterMeters = intent.getDoubleExtra(EXTRA_JITTER, currentJitterMeters).coerceIn(0.0, 100.0)
            }
            if (intent.hasExtra(EXTRA_INTERVAL_MS)) {
                currentIntervalMs = intent.getLongExtra(EXTRA_INTERVAL_MS, currentIntervalMs).coerceIn(250L, 10000L)
            }
            if (intent.hasExtra(EXTRA_ALL_PROVIDERS)) {
                val prevAll = currentAllProviders
                currentAllProviders = intent.getBooleanExtra(EXTRA_ALL_PROVIDERS, currentAllProviders)
                if (isRunning.get() && prevAll != currentAllProviders) {
                    teardownProviders()
                    setupProviders()
                }
            }
        }

        if (action == ACTION_UPDATE && isRunning.get()) {
            updateNotification()
            pushTick()
            return START_STICKY
        }

        ensureNotificationChannel()
        try {
            startForegroundCompat(buildNotification())
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to start foreground location service", t)
            updateState("error:${t.message ?: t.javaClass.simpleName}")
            stopSelf()
            return START_NOT_STICKY
        }

        if (isRunning.compareAndSet(false, true)) {
            val err = setupProviders()
            if (err != null) {
                isRunning.set(false)
                teardownProviders()
                updateState("error:$err")
                stopForegroundCompat()
                stopSelf()
                return START_NOT_STICKY
            }
            updateState("running")
            startLoop()
        } else {
            updateNotification()
            pushTick()
        }

        return START_STICKY
    }

    private fun desiredProviders(): List<String> {
        val list = mutableListOf(LocationManager.GPS_PROVIDER)
        if (currentAllProviders) {
            list.add(LocationManager.NETWORK_PROVIDER)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                list.add(LocationManager.FUSED_PROVIDER)
            }
        }
        return list
    }

    private fun setupProviders(): String? {
        activeProviders.clear()
        var securityError = false
        for (provider in desiredProviders()) {
            try {
                try {
                    locationManager.removeTestProvider(provider)
                } catch (_: Throwable) {
                }
                addTestProviderCompat(provider)
                locationManager.setTestProviderEnabled(provider, true)
                activeProviders.add(provider)
            } catch (se: SecurityException) {
                Log.w(TAG, "SecurityException adding test provider $provider", se)
                if (provider == LocationManager.GPS_PROVIDER) {
                    securityError = true
                }
            } catch (t: Throwable) {
                Log.w(TAG, "Could not register test provider $provider: ${t.message}")
            }
        }
        if (activeProviders.isEmpty()) {
            return if (securityError) "MOCK_APP_NOT_SELECTED" else "Failed to register mock location provider"
        }
        return null
    }

    @Suppress("DEPRECATION")
    private fun addTestProviderCompat(provider: String) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val props = ProviderProperties.Builder()
                .setHasNetworkRequirement(provider == LocationManager.NETWORK_PROVIDER)
                .setHasSatelliteRequirement(provider == LocationManager.GPS_PROVIDER)
                .setHasCellRequirement(false)
                .setHasMonetaryCost(false)
                .setHasAltitudeSupport(true)
                .setHasSpeedSupport(true)
                .setHasBearingSupport(true)
                .setPowerUsage(ProviderProperties.POWER_USAGE_LOW)
                .setAccuracy(ProviderProperties.ACCURACY_FINE)
                .build()
            locationManager.addTestProvider(provider, props)
        } else {
            locationManager.addTestProvider(
                provider,
                provider == LocationManager.NETWORK_PROVIDER,
                provider == LocationManager.GPS_PROVIDER,
                false,
                false,
                true,
                true,
                true,
                Criteria.POWER_LOW,
                Criteria.ACCURACY_FINE
            )
        }
    }

    private fun startLoop() {
        loopJob?.cancel()
        loopJob = serviceScope.launch {
            while (isActive && isRunning.get()) {
                val err = pushTick()
                if (err != null) {
                    updateState("error:$err")
                    stopMockingAndSelf()
                    return@launch
                }
                delay(currentIntervalMs)
            }
        }
    }

    private fun pushTick(): String? {
        val baseLat = currentLat
        val baseLng = currentLng
        val jitter = currentJitterMeters
        val (lat, lng) = if (jitter > 0.0) {
            val radius = jitter * sqrt(Random.nextDouble())
            val angle = Random.nextDouble() * 2.0 * Math.PI
            val dLat = (radius * cos(angle)) / 111111.0
            val cosLat = cos(Math.toRadians(baseLat)).coerceAtLeast(0.01)
            val dLng = (radius * sin(angle)) / (111111.0 * cosLat)
            Pair((baseLat + dLat).coerceIn(-90.0, 90.0), (baseLng + dLng).coerceIn(-180.0, 180.0))
        } else {
            Pair(baseLat, baseLng)
        }

        val now = System.currentTimeMillis()
        val elapsed = SystemClock.elapsedRealtimeNanos()
        val acc = if (jitter > 0.0) {
            (currentAccuracy + (Random.nextFloat() - 0.5f) * 1.2f).coerceAtLeast(1.0f)
        } else {
            currentAccuracy
        }
        val alt = if (jitter > 0.0) {
            currentAltitude + (Random.nextDouble() - 0.5) * 1.0
        } else {
            currentAltitude
        }

        var anyOk = false
        var secErr = false
        for (provider in activeProviders.toList()) {
            val loc = Location(provider).apply {
                latitude = lat
                longitude = lng
                altitude = alt
                accuracy = acc
                speed = 0.0f
                bearing = 0.0f
                time = now
                elapsedRealtimeNanos = elapsed
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    verticalAccuracyMeters = 3.0f
                    speedAccuracyMetersPerSecond = 0.5f
                    bearingAccuracyDegrees = 5.0f
                }
            }
            try {
                locationManager.setTestProviderLocation(provider, loc)
                anyOk = true
            } catch (se: SecurityException) {
                Log.w(TAG, "Lost mock location permission for $provider", se)
                secErr = true
            } catch (t: Throwable) {
                Log.w(TAG, "setTestProviderLocation failed for $provider: ${t.message}")
            }
        }
        if (!anyOk && secErr) {
            return "MOCK_APP_NOT_SELECTED"
        }
        return null
    }

    private fun teardownProviders() {
        for (provider in activeProviders.toList()) {
            try {
                locationManager.setTestProviderEnabled(provider, false)
            } catch (_: Throwable) {
            }
            try {
                locationManager.removeTestProvider(provider)
            } catch (_: Throwable) {
            }
        }
        activeProviders.clear()
    }

    private fun stopMockingAndSelf() {
        isRunning.set(false)
        loopJob?.cancel()
        loopJob = null
        teardownProviders()
        if (!currentState.startsWith("error:")) {
            updateState("stopped")
        }
        stopForegroundCompat()
        stopSelf()
    }

    override fun onDestroy() {
        isRunning.set(false)
        loopJob?.cancel()
        teardownProviders()
        if (currentState == "running") {
            updateState("stopped")
        }
        serviceScope.cancel()
        super.onDestroy()
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java)
            val ch = NotificationChannel(
                CHANNEL_ID,
                "We HTTP Mock Location",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "Shows when We HTTP is spoofing GPS location"
                setShowBadge(false)
            }
            nm.createNotificationChannel(ch)
        }
    }

    private fun buildNotification(): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val openPending = PendingIntent.getActivity(
            this,
            0,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val stopIntent = Intent(this, MockLocationService::class.java).apply {
            action = ACTION_STOP
        }
        val stopPending = PendingIntent.getService(
            this,
            1,
            stopIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val coords = String.format(Locale.US, "%.6f, %.6f", currentLat, currentLng)
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("We HTTP · Mock Location active")
            .setContentText(coords)
            .setSmallIcon(android.R.drawable.ic_menu_mylocation)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(openPending)
            .addAction(android.R.drawable.ic_menu_close_clear_cancel, "Stop", stopPending)
            .build()
    }

    private fun updateNotification() {
        try {
            val nm = getSystemService(NotificationManager::class.java)
            nm.notify(NOTIFICATION_ID, buildNotification())
        } catch (_: Throwable) {
        }
    }

    private fun startForegroundCompat(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION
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
