package id.reqscope.reqscope_mobile

import android.Manifest
import android.app.Activity
import android.app.AppOpsManager
import android.content.ActivityNotFoundException
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.location.Address
import android.location.Geocoder
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.net.VpnService
import android.os.Build
import android.os.CancellationSignal
import android.os.Environment
import android.os.Looper
import android.os.Process
import android.provider.MediaStore
import android.provider.Settings
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.Locale
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

class MainActivity : FlutterActivity() {

    companion object {
        private const val METHOD_CHANNEL = "reqscope/core"
        private const val EVENT_CHANNEL = "reqscope/vpn_state"
        private const val MOCK_LOC_EVENT_CHANNEL = "reqscope/mock_location_state"
        private const val VPN_PREPARE_REQUEST_CODE = 1001
        private const val NOTIFICATION_PERMISSION_REQUEST_CODE = 1002
        private const val PICK_RULES_REQUEST_CODE = 1003
        private const val LOCATION_PERMISSION_REQUEST_CODE = 1004
        private const val EXPORT_RULES_REQUEST_CODE = 1005
        private const val MAX_RULES_FILE_BYTES = 8 * 1024 * 1024
    }

    private val activityScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var pendingVpnResult: MethodChannel.Result? = null
    // null/empty = all apps; otherwise only these packages go through the VPN.
    private var pendingVpnApps: ArrayList<String>? = null
    private var pendingPickResult: MethodChannel.Result? = null
    private var pendingExportResult: MethodChannel.Result? = null
    private var pendingExportContent: String? = null
    private var pendingExportFileName: String = "we-http-rules.htkrules"
    private var pendingLocPermResult: MethodChannel.Result? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)

        EventChannel(flutterEngine.dartExecutor.binaryMessenger, EVENT_CHANNEL)
            .setStreamHandler(object : EventChannel.StreamHandler {
                override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
                    ReqScopeVpnService.setStateListener { state ->
                        events?.success(state)
                    }
                }

                override fun onCancel(arguments: Any?) {
                    ReqScopeVpnService.setStateListener(null)
                }
            })

        EventChannel(flutterEngine.dartExecutor.binaryMessenger, MOCK_LOC_EVENT_CHANNEL)
            .setStreamHandler(object : EventChannel.StreamHandler {
                override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
                    MockLocationService.setStateListener { state ->
                        events?.success(state)
                    }
                }

                override fun onCancel(arguments: Any?) {
                    MockLocationService.setStateListener(null)
                }
            })

        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, METHOD_CHANNEL)
            .setMethodCallHandler { call, result ->
                handleMethodCall(call, result)
            }
    }

    private fun handleMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "init" -> {
                if (!ensureCoreLoaded(result)) return
                val dataDir = filesDir.absolutePath
                activityScope.launch {
                    try {
                        val rc = withContext(Dispatchers.IO) { CoreBridge.init(dataDir) }
                        if (rc == 0) {
                            result.success(0)
                        } else {
                            result.error("INIT_FAILED", "CoreBridge.init failed with code $rc", rc)
                        }
                    } catch (t: Throwable) {
                        result.error("INIT_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "startVpn" -> {
                if (!ensureCoreLoaded(result)) return
                pendingVpnApps = call.argument<List<String>>("apps")?.let { ArrayList(it) }
                requestNotificationPermissionIfNeeded()

                val prepareIntent = VpnService.prepare(this)
                if (prepareIntent != null) {
                    pendingVpnResult?.success(false)
                    pendingVpnResult = result
                    ReqScopeVpnService.updateState("connecting")
                    @Suppress("DEPRECATION")
                    startActivityForResult(prepareIntent, VPN_PREPARE_REQUEST_CODE)
                } else {
                    startReqScopeVpnService()
                    result.success(true)
                }
            }

            "stopVpn" -> {
                try {
                    val stopIntent = Intent(this, ReqScopeVpnService::class.java).apply {
                        action = ReqScopeVpnService.ACTION_STOP
                    }
                    startService(stopIntent)
                } catch (_: Exception) {
                }

                activityScope.launch {
                    withContext(Dispatchers.IO) {
                        if (CoreBridge.isLoaded) {
                            try {
                                CoreBridge.safeStop()
                            } catch (_: Throwable) {
                            }
                        }
                    }
                    ReqScopeVpnService.updateState("disconnected")
                    result.success(true)
                }
            }

            "startProxy" -> {
                if (!ensureCoreLoaded(result)) return
                val port = (call.argument<Number>("port"))?.toInt() ?: 8000
                activityScope.launch {
                    try {
                        val rc = withContext(Dispatchers.IO) { CoreBridge.startProxy(port) }
                        if (rc == 0) {
                            result.success(0)
                        } else {
                            result.error("PROXY_FAILED", "CoreBridge.startProxy($port) returned $rc", rc)
                        }
                    } catch (t: Throwable) {
                        result.error("PROXY_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "caCertPem" -> {
                if (!ensureCoreLoaded(result)) return
                activityScope.launch {
                    try {
                        val pem = withContext(Dispatchers.IO) { CoreBridge.caCertPem() }
                        result.success(pem)
                    } catch (t: Throwable) {
                        result.error("CA_PEM_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "installCa" -> {
                if (!ensureCoreLoaded(result)) return
                activityScope.launch {
                    try {
                        val savedPath = withContext(Dispatchers.IO) {
                            val der = CoreBridge.caCertDer()
                            if (der.isEmpty()) {
                                throw IllegalStateException("CA certificate DER is empty; initialize core first.")
                            }
                            exportCaToDownloads(der)
                        }
                        openSecuritySettings()
                        result.success(savedPath)
                    } catch (t: Throwable) {
                        result.error("INSTALL_CA_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "pollEvents" -> {
                if (!ensureCoreLoaded(result)) return
                val sinceId = (call.argument<Number>("sinceId"))?.toLong() ?: 0L
                activityScope.launch {
                    try {
                        val json = withContext(Dispatchers.IO) { CoreBridge.pollEvents(sinceId) }
                        result.success(json)
                    } catch (t: Throwable) {
                        result.error("POLL_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "getExchange" -> {
                if (!ensureCoreLoaded(result)) return
                val id = (call.argument<Number>("id"))?.toLong() ?: 0L
                activityScope.launch {
                    try {
                        val json = withContext(Dispatchers.IO) { CoreBridge.getExchange(id) }
                        result.success(json)
                    } catch (t: Throwable) {
                        result.error("EXCHANGE_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "setRules" -> {
                if (!ensureCoreLoaded(result)) return
                val json = call.argument<String>("json") ?: ""
                activityScope.launch {
                    try {
                        val rc = withContext(Dispatchers.IO) { CoreBridge.setRules(json) }
                        result.success(rc)
                    } catch (t: Throwable) {
                        result.error("RULES_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "getRules" -> {
                if (!ensureCoreLoaded(result)) return
                activityScope.launch {
                    try {
                        val json = withContext(Dispatchers.IO) { CoreBridge.getRules() }
                        result.success(json)
                    } catch (t: Throwable) {
                        result.error("RULES_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "clear" -> {
                if (!ensureCoreLoaded(result)) return
                activityScope.launch {
                    try {
                        val rc = withContext(Dispatchers.IO) { CoreBridge.clear() }
                        result.success(rc)
                    } catch (t: Throwable) {
                        result.error("CLEAR_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "stats" -> {
                if (!ensureCoreLoaded(result)) return
                activityScope.launch {
                    try {
                        val json = withContext(Dispatchers.IO) { CoreBridge.stats() }
                        result.success(json)
                    } catch (t: Throwable) {
                        result.error("STATS_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "pickRulesFile" -> {
                // System document picker; .htkrules has no registered MIME type.
                pendingPickResult?.success(null)
                pendingPickResult = result
                val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    type = "*/*"
                    putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/json", "application/octet-stream", "text/plain", "*/*"))
                }
                try {
                    @Suppress("DEPRECATION")
                    startActivityForResult(intent, PICK_RULES_REQUEST_CODE)
                } catch (e: ActivityNotFoundException) {
                    pendingPickResult = null
                    result.error("NO_PICKER", "No file picker available on this device", null)
                }
            }

            "exportRulesFile" -> {
                val content = call.argument<String>("content") ?: ""
                val fileName = call.argument<String>("fileName")?.takeIf { it.isNotBlank() }
                    ?: "we-http-rules.htkrules"
                pendingExportResult?.success(null)
                pendingExportResult = result
                pendingExportContent = content
                pendingExportFileName = fileName
                val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                    addCategory(Intent.CATEGORY_OPENABLE)
                    type = "application/octet-stream"
                    putExtra(Intent.EXTRA_TITLE, fileName)
                }
                try {
                    @Suppress("DEPRECATION")
                    startActivityForResult(intent, EXPORT_RULES_REQUEST_CODE)
                } catch (_: ActivityNotFoundException) {
                    pendingExportResult = null
                    pendingExportContent = null
                    activityScope.launch {
                        try {
                            val saved = withContext(Dispatchers.IO) {
                                exportTextToDownloads(fileName, content)
                            }
                            result.success(saved)
                        } catch (t: Throwable) {
                            result.error("EXPORT_FAILED", t.message ?: t.javaClass.simpleName, null)
                        }
                    }
                }
            }

            "listApps" -> {
                activityScope.launch {
                    try {
                        val apps = withContext(Dispatchers.IO) { loadLaunchableApps() }
                        result.success(apps)
                    } catch (t: Throwable) {
                        result.error("LIST_APPS_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "setPassthrough" -> {
                if (!ensureCoreLoaded(result)) return
                val json = call.argument<String>("json") ?: "{}"
                activityScope.launch {
                    try {
                        val rc = withContext(Dispatchers.IO) { CoreBridge.setPassthrough(json) }
                        result.success(rc)
                    } catch (t: Throwable) {
                        result.error("SET_PASSTHROUGH_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "getPassthrough" -> {
                if (!ensureCoreLoaded(result)) return
                activityScope.launch {
                    try {
                        val json = withContext(Dispatchers.IO) { CoreBridge.getPassthrough() }
                        result.success(json)
                    } catch (t: Throwable) {
                        result.error("GET_PASSTHROUGH_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "setLocationOverride" -> {
                if (!ensureCoreLoaded(result)) return
                val json = call.argument<String>("json") ?: "{}"
                activityScope.launch {
                    try {
                        val rc = withContext(Dispatchers.IO) { CoreBridge.setLocationOverride(json) }
                        result.success(rc)
                    } catch (t: Throwable) {
                        result.error("SET_LOC_OVERRIDE_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "getLocationOverride" -> {
                if (!ensureCoreLoaded(result)) return
                activityScope.launch {
                    try {
                        val json = withContext(Dispatchers.IO) { CoreBridge.getLocationOverride() }
                        result.success(json)
                    } catch (t: Throwable) {
                        result.error("GET_LOC_OVERRIDE_ERROR", t.message ?: t.javaClass.simpleName, null)
                    }
                }
            }

            "reverseGeocode" -> {
                val lat = call.argument<Number>("lat")?.toDouble()
                val lng = call.argument<Number>("lng")?.toDouble()
                if (lat == null || lng == null) {
                    result.success(null)
                    return
                }
                activityScope.launch {
                    try {
                        val data = reverseGeocodeNative(lat, lng)
                        result.success(data)
                    } catch (_: Throwable) {
                        result.success(null)
                    }
                }
            }

            "vpnState" -> {
                result.success(ReqScopeVpnService.currentState)
            }

            "mockLocationStatus" -> {
                result.success(
                    mapOf(
                        "state" to MockLocationService.currentState,
                        "running" to (MockLocationService.currentState == "running"),
                        "hasLocationPermission" to hasLocationPermission(),
                        "isMockAppSelected" to isMockLocationAppSelected(),
                        "lat" to MockLocationService.currentLat,
                        "lng" to MockLocationService.currentLng,
                        "altitude" to MockLocationService.currentAltitude,
                    )
                )
            }

            "requestLocationPermission" -> {
                if (hasLocationPermission()) {
                    requestNotificationPermissionIfNeeded()
                    result.success(true)
                } else {
                    pendingLocPermResult?.success(false)
                    pendingLocPermResult = result
                    val perms = mutableListOf(
                        Manifest.permission.ACCESS_FINE_LOCATION,
                        Manifest.permission.ACCESS_COARSE_LOCATION
                    )
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                        ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
                        PackageManager.PERMISSION_GRANTED
                    ) {
                        perms.add(Manifest.permission.POST_NOTIFICATIONS)
                    }
                    ActivityCompat.requestPermissions(
                        this,
                        perms.toTypedArray(),
                        LOCATION_PERMISSION_REQUEST_CODE
                    )
                }
            }

            "openDeveloperSettings" -> {
                openDeveloperSettings()
                result.success(true)
            }

            "getCurrentLocation" -> {
                if (!hasLocationPermission()) {
                    result.success(null)
                } else {
                    val cached = getLastKnownRealLocation()
                    if (cached != null) {
                        result.success(cached)
                    } else {
                        activityScope.launch {
                            val fresh = requestFreshRealLocation()
                            result.success(fresh)
                        }
                    }
                }
            }

            "startMockLocation" -> {
                if (!hasLocationPermission()) {
                    result.error("LOCATION_PERMISSION_DENIED", "Location permission is required", null)
                    return
                }
                if (!isMockLocationAppSelected()) {
                    result.error("MOCK_APP_NOT_SELECTED", "Select We HTTP as Mock location app in Developer Options", null)
                    return
                }
                requestNotificationPermissionIfNeeded()
                val intent = buildMockLocationIntent(MockLocationService.ACTION_START, call)
                try {
                    ContextCompat.startForegroundService(this, intent)
                    result.success(true)
                } catch (t: Throwable) {
                    result.error("START_MOCK_LOC_ERROR", t.message ?: t.javaClass.simpleName, null)
                }
            }

            "updateMockLocation" -> {
                if (MockLocationService.currentState == "running") {
                    val intent = buildMockLocationIntent(MockLocationService.ACTION_UPDATE, call)
                    try {
                        startService(intent)
                    } catch (_: Throwable) {
                    }
                }
                result.success(true)
            }

            "stopMockLocation" -> {
                try {
                    val stopIntent = Intent(this, MockLocationService::class.java).apply {
                        action = MockLocationService.ACTION_STOP
                    }
                    startService(stopIntent)
                } catch (_: Throwable) {
                }
                MockLocationService.updateState("stopped")
                result.success(true)
            }

            else -> result.notImplemented()
        }
    }

    private fun ensureCoreLoaded(result: MethodChannel.Result): Boolean {
        if (!CoreBridge.isLoaded) {
            result.error(
                "CORE_NOT_LOADED",
                "Native library libreqscope_core.so not loaded (${CoreBridge.loadError ?: "missing"})",
                null
            )
            return false
        }
        return true
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            ActivityCompat.requestPermissions(
                this,
                arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                NOTIFICATION_PERMISSION_REQUEST_CODE
            )
        }
    }

    private fun startReqScopeVpnService() {
        ReqScopeVpnService.updateState("connecting")
        val intent = Intent(this, ReqScopeVpnService::class.java).apply {
            action = ReqScopeVpnService.ACTION_START
            pendingVpnApps?.takeIf { it.isNotEmpty() }?.let {
                putStringArrayListExtra(ReqScopeVpnService.EXTRA_APPS, it)
            }
        }
        ContextCompat.startForegroundService(this, intent)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == PICK_RULES_REQUEST_CODE) {
            val pending = pendingPickResult
            pendingPickResult = null
            val uri = data?.data
            if (resultCode != Activity.RESULT_OK || uri == null || pending == null) {
                pending?.success(null)
                return
            }
            activityScope.launch {
                try {
                    val picked = withContext(Dispatchers.IO) { readPickedFile(uri) }
                    pending.success(picked)
                } catch (t: Throwable) {
                    pending.error("READ_FAILED", t.message ?: t.javaClass.simpleName, null)
                }
            }
            return
        }
        if (requestCode == EXPORT_RULES_REQUEST_CODE) {
            val pending = pendingExportResult
            val content = pendingExportContent
            val fallbackName = pendingExportFileName
            pendingExportResult = null
            pendingExportContent = null
            val uri = data?.data
            if (resultCode != Activity.RESULT_OK || uri == null || pending == null || content == null) {
                pending?.success(null)
                return
            }
            activityScope.launch {
                try {
                    val savedName = withContext(Dispatchers.IO) {
                        contentResolver.openOutputStream(uri, "wt")?.use { out ->
                            out.write(content.toByteArray(Charsets.UTF_8))
                            out.flush()
                        } ?: throw IllegalStateException("Cannot open destination file")
                        var display = fallbackName
                        contentResolver.query(
                            uri,
                            arrayOf(android.provider.OpenableColumns.DISPLAY_NAME),
                            null,
                            null,
                            null
                        )?.use { c ->
                            if (c.moveToFirst()) c.getString(0)?.let { display = it }
                        }
                        display
                    }
                    pending.success(savedName)
                } catch (t: Throwable) {
                    pending.error("EXPORT_FAILED", t.message ?: t.javaClass.simpleName, null)
                }
            }
            return
        }
        if (requestCode == VPN_PREPARE_REQUEST_CODE) {
            val pending = pendingVpnResult
            pendingVpnResult = null
            if (resultCode == Activity.RESULT_OK) {
                startReqScopeVpnService()
                pending?.success(true)
            } else {
                ReqScopeVpnService.updateState("disconnected")
                pending?.success(false)
            }
        }
    }

    private fun readPickedFile(uri: android.net.Uri): Map<String, Any> {
        var name = uri.lastPathSegment ?: "rules"
        contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getString(0)?.let { name = it }
        }
        val bytes = contentResolver.openInputStream(uri)?.use { input ->
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                out.write(buf, 0, n)
                if (out.size() > MAX_RULES_FILE_BYTES) throw IllegalStateException("File is larger than 8 MB")
            }
            out.toByteArray()
        } ?: throw IllegalStateException("Cannot open file")
        return mapOf("name" to name, "text" to String(bytes, Charsets.UTF_8))
    }

    private fun exportTextToDownloads(fileName: String, text: String): String {
        val bytes = text.toByteArray(Charsets.UTF_8)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                contentResolver.delete(
                    MediaStore.Downloads.EXTERNAL_CONTENT_URI,
                    "${MediaStore.MediaColumns.DISPLAY_NAME} = ?",
                    arrayOf(fileName)
                )
            } catch (_: Exception) {
            }
            val values = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, fileName)
                put(MediaStore.MediaColumns.MIME_TYPE, "application/octet-stream")
                put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }
            val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: throw IllegalStateException("MediaStore failed to insert $fileName")
            contentResolver.openOutputStream(uri)?.use { out ->
                out.write(bytes)
                out.flush()
            } ?: throw IllegalStateException("Unable to open output stream for $uri")
            contentResolver.update(
                uri,
                ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) },
                null,
                null
            )
            val downloadsDir =
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            return File(downloadsDir, fileName).absolutePath
        } else {
            val publicDownloads =
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            publicDownloads.mkdirs()
            val outFile = File(publicDownloads, fileName)
            outFile.writeBytes(bytes)
            return outFile.absolutePath
        }
    }

    @Synchronized
    private fun loadLaunchableApps(): List<Map<String, Any>> {
        val pm = packageManager
        val launcher = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val seen = HashSet<String>()
        val out = ArrayList<Map<String, Any>>()

        fun renderIcon(drawable: android.graphics.drawable.Drawable): ByteArray = try {
            val bmp = android.graphics.Bitmap.createBitmap(64, 64, android.graphics.Bitmap.Config.ARGB_8888)
            try {
                val c = android.graphics.Canvas(bmp)
                drawable.setBounds(0, 0, 64, 64)
                drawable.draw(c)
                val bos = java.io.ByteArrayOutputStream()
                bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 90, bos)
                bos.toByteArray()
            } finally {
                bmp.recycle()
            }
        } catch (_: Throwable) {
            ByteArray(0)
        }

        val infos = try {
            @Suppress("DEPRECATION")
            pm.queryIntentActivities(launcher, 0)
        } catch (_: Throwable) {
            null
        }

        if (infos != null) {
            for (ri in infos) {
                val pkg = ri.activityInfo.packageName
                if (pkg == packageName || !seen.add(pkg)) continue
                val label = try { ri.loadLabel(pm)?.toString() ?: pkg } catch (_: Throwable) { pkg }
                val icon = try { renderIcon(ri.loadIcon(pm)) } catch (_: Throwable) { ByteArray(0) }
                out.add(mapOf("package" to pkg, "label" to label, "icon" to icon))
            }
        } else {
            @Suppress("DEPRECATION")
            val apps = pm.getInstalledApplications(0)
            for (ai in apps) {
                val pkg = ai.packageName
                if (pkg == packageName || !seen.add(pkg)) continue
                if (pm.getLaunchIntentForPackage(pkg) == null) continue
                val label = try { pm.getApplicationLabel(ai)?.toString() ?: pkg } catch (_: Throwable) { pkg }
                val icon = try { renderIcon(pm.getApplicationIcon(ai)) } catch (_: Throwable) { ByteArray(0) }
                out.add(mapOf("package" to pkg, "label" to label, "icon" to icon))
            }
        }

        out.sortBy { (it["label"] as String).lowercase() }
        return out
    }

    private fun exportCaToDownloads(der: ByteArray): String {
        val fileName = "we-http-ca.crt"
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                contentResolver.delete(
                    MediaStore.Downloads.EXTERNAL_CONTENT_URI,
                    "${MediaStore.MediaColumns.DISPLAY_NAME} = ?",
                    arrayOf(fileName)
                )
            } catch (_: Exception) {
            }

            val values = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, fileName)
                put(MediaStore.MediaColumns.MIME_TYPE, "application/x-x509-ca-cert")
                put(MediaStore.MediaColumns.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS)
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }

            val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: throw IllegalStateException("MediaStore failed to insert $fileName")

            contentResolver.openOutputStream(uri)?.use { out ->
                out.write(der)
                out.flush()
            } ?: throw IllegalStateException("Unable to open output stream for $uri")

            val readyValues = ContentValues().apply {
                put(MediaStore.MediaColumns.IS_PENDING, 0)
            }
            contentResolver.update(uri, readyValues, null, null)

            val downloadsDir =
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            return File(downloadsDir, fileName).absolutePath
        } else {
            val publicDownloads =
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            return try {
                publicDownloads.mkdirs()
                val outFile = File(publicDownloads, fileName)
                outFile.writeBytes(der)
                outFile.absolutePath
            } catch (_: Exception) {
                val appDownloads = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: filesDir
                appDownloads.mkdirs()
                val fallbackFile = File(appDownloads, fileName)
                fallbackFile.writeBytes(der)
                fallbackFile.absolutePath
            }
        }
    }

    private suspend fun reverseGeocodeNative(lat: Double, lng: Double): Map<String, String>? {
        if (!Geocoder.isPresent()) return null
        val geocoder = Geocoder(this, Locale("id", "ID"))
        val addr: Address? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val deferred = CompletableDeferred<Address?>()
            try {
                geocoder.getFromLocation(lat, lng, 1, object : Geocoder.GeocodeListener {
                    override fun onGeocode(addresses: MutableList<Address>) {
                        deferred.complete(addresses.firstOrNull())
                    }

                    override fun onError(errorMessage: String?) {
                        deferred.complete(null)
                    }
                })
            } catch (_: Throwable) {
                deferred.complete(null)
            }
            withTimeoutOrNull(6000L) { deferred.await() }
        } else {
            withTimeoutOrNull(6000L) {
                withContext(Dispatchers.IO) {
                    try {
                        @Suppress("DEPRECATION")
                        geocoder.getFromLocation(lat, lng, 1)?.firstOrNull()
                    } catch (_: Throwable) {
                        null
                    }
                }
            }
        }
        if (addr == null) return null

        fun clean(s: String?): String = s?.trim() ?: ""
        val rawFeature = clean(addr.featureName)
        // Skip bare house numbers, postal codes, or Plus Codes (e.g. "42FX+QR")
        val feature = if (
            rawFeature.isEmpty() ||
            rawFeature.all { it.isDigit() || it == '-' || it == '/' || it == ' ' } ||
            rawFeature.contains('+')
        ) {
            ""
        } else {
            rawFeature
        }
        val locality = clean(addr.locality)
        val subLocality = clean(addr.subLocality)
        val subAdminArea = clean(addr.subAdminArea)
        val adminArea = clean(addr.adminArea)
        val thoroughfare = clean(addr.thoroughfare)
        val addressLine = clean(addr.getAddressLine(0))

        return mapOf(
            "featureName" to feature,
            "locality" to locality,
            "subLocality" to subLocality,
            "subAdminArea" to subAdminArea,
            "adminArea" to adminArea,
            "thoroughfare" to thoroughfare,
            "addressLine" to addressLine,
        )
    }

    private fun openSecuritySettings() {
        val intent = Intent(Settings.ACTION_SECURITY_SETTINGS).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        try {
            startActivity(intent)
        } catch (_: ActivityNotFoundException) {
            val fallback = Intent(Settings.ACTION_SETTINGS).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(fallback)
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == LOCATION_PERMISSION_REQUEST_CODE) {
            val pending = pendingLocPermResult
            pendingLocPermResult = null
            pending?.success(hasLocationPermission())
        }
    }

    private fun hasLocationPermission(): Boolean {
        return ContextCompat.checkSelfPermission(this, Manifest.permission.ACCESS_FINE_LOCATION) ==
            PackageManager.PERMISSION_GRANTED ||
            ContextCompat.checkSelfPermission(this, Manifest.permission.ACCESS_COARSE_LOCATION) ==
            PackageManager.PERMISSION_GRANTED
    }

    private fun isMockLocationAppSelected(): Boolean {
        return try {
            val ops = getSystemService(Context.APP_OPS_SERVICE) as AppOpsManager
            val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                ops.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_MOCK_LOCATION, Process.myUid(), packageName)
            } else {
                @Suppress("DEPRECATION")
                ops.checkOpNoThrow(AppOpsManager.OPSTR_MOCK_LOCATION, Process.myUid(), packageName)
            }
            mode == AppOpsManager.MODE_ALLOWED
        } catch (_: Throwable) {
            false
        }
    }

    private fun openDeveloperSettings() {
        val intent = Intent(Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        try {
            startActivity(intent)
        } catch (_: ActivityNotFoundException) {
            val fallback = Intent(Settings.ACTION_SETTINGS).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(fallback)
        }
    }

    @Suppress("DEPRECATION")
    private fun isMockLoc(loc: android.location.Location): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            loc.isMock
        } else {
            loc.isFromMockProvider
        }
    }

    private fun locationToMap(chosen: Location, altSource: Location? = null): Map<String, Any?> {
        val alt = if (chosen.hasAltitude()) chosen else altSource
        return mapOf(
            "lat" to chosen.latitude,
            "lng" to chosen.longitude,
            "hasAltitude" to (alt != null && alt.hasAltitude()),
            "altitude" to if (alt != null && alt.hasAltitude()) alt.altitude else null,
            "accuracy" to chosen.accuracy.toDouble(),
            "provider" to (chosen.provider ?: "gps"),
        )
    }

    private fun getLastKnownRealLocation(): Map<String, Any?>? {
        return try {
            val lm = getSystemService(Context.LOCATION_SERVICE) as LocationManager
            val providers = mutableListOf(
                LocationManager.GPS_PROVIDER,
                LocationManager.NETWORK_PROVIDER,
                LocationManager.PASSIVE_PROVIDER,
            )
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                providers.add(0, LocationManager.FUSED_PROVIDER)
            }
            var best: Location? = null
            var bestWithAlt: Location? = null
            for (p in providers) {
                try {
                    @Suppress("MissingPermission")
                    val loc = lm.getLastKnownLocation(p) ?: continue
                    if (isMockLoc(loc)) continue
                    if (best == null || loc.time > best.time) {
                        best = loc
                    }
                    if (loc.hasAltitude() && (bestWithAlt == null || loc.time > bestWithAlt.time)) {
                        bestWithAlt = loc
                    }
                } catch (_: Throwable) {
                }
            }
            val chosen = best ?: return null
            locationToMap(chosen, bestWithAlt)
        } catch (_: Throwable) {
            null
        }
    }

    private suspend fun requestFreshRealLocation(): Map<String, Any?>? {
        val lm = getSystemService(Context.LOCATION_SERVICE) as? LocationManager ?: return null
        val providers = mutableListOf<String>()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            providers.add(LocationManager.FUSED_PROVIDER)
        }
        providers.add(LocationManager.NETWORK_PROVIDER)
        providers.add(LocationManager.GPS_PROVIDER)

        val enabled = providers.filter {
            try {
                lm.isProviderEnabled(it)
            } catch (_: Throwable) {
                false
            }
        }
        if (enabled.isEmpty()) return null

        val deferred = CompletableDeferred<Location?>()
        val signals = mutableListOf<CancellationSignal>()
        val listeners = mutableListOf<LocationListener>()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val exec = ContextCompat.getMainExecutor(this)
            for (p in enabled) {
                try {
                    val sig = CancellationSignal()
                    signals.add(sig)
                    @Suppress("MissingPermission")
                    lm.getCurrentLocation(p, sig, exec) { loc ->
                        if (loc != null && !isMockLoc(loc)) {
                            deferred.complete(loc)
                        }
                    }
                } catch (_: Throwable) {
                }
            }
        } else {
            for (p in enabled) {
                try {
                    val listener = object : LocationListener {
                        override fun onLocationChanged(loc: Location) {
                            if (!isMockLoc(loc)) {
                                deferred.complete(loc)
                            }
                        }
                        @Deprecated("Deprecated in Java")
                        override fun onStatusChanged(provider: String?, status: Int, extras: android.os.Bundle?) {}
                        override fun onProviderEnabled(provider: String) {}
                        override fun onProviderDisabled(provider: String) {}
                    }
                    listeners.add(listener)
                    @Suppress("MissingPermission", "DEPRECATION")
                    lm.requestSingleUpdate(p, listener, Looper.getMainLooper())
                } catch (_: Throwable) {
                }
            }
        }

        val loc = withTimeoutOrNull(6000L) { deferred.await() }
        for (s in signals) {
            try { s.cancel() } catch (_: Throwable) {}
        }
        for (l in listeners) {
            try { lm.removeUpdates(l) } catch (_: Throwable) {}
        }
        return loc?.let { locationToMap(it) }
    }

    private fun buildMockLocationIntent(action: String, call: MethodCall): Intent {
        val lat = (call.argument<Number>("lat"))?.toDouble() ?: MockLocationService.currentLat
        val lng = (call.argument<Number>("lng"))?.toDouble() ?: MockLocationService.currentLng
        val altitude = (call.argument<Number>("altitude"))?.toDouble() ?: MockLocationService.currentAltitude
        val accuracy = (call.argument<Number>("accuracy"))?.toFloat() ?: MockLocationService.currentAccuracy
        val jitter = (call.argument<Number>("jitter"))?.toDouble() ?: MockLocationService.currentJitterMeters
        val intervalMs = (call.argument<Number>("intervalMs"))?.toLong() ?: MockLocationService.currentIntervalMs
        val allProviders = call.argument<Boolean>("allProviders") ?: MockLocationService.currentAllProviders
        return Intent(this, MockLocationService::class.java).apply {
            this.action = action
            putExtra(MockLocationService.EXTRA_LAT, lat)
            putExtra(MockLocationService.EXTRA_LNG, lng)
            putExtra(MockLocationService.EXTRA_ALTITUDE, altitude)
            putExtra(MockLocationService.EXTRA_ACCURACY, accuracy)
            putExtra(MockLocationService.EXTRA_JITTER, jitter)
            putExtra(MockLocationService.EXTRA_INTERVAL_MS, intervalMs)
            putExtra(MockLocationService.EXTRA_ALL_PROVIDERS, allProviders)
        }
    }

    override fun onDestroy() {
        ReqScopeVpnService.setStateListener(null)
        MockLocationService.setStateListener(null)
        activityScope.cancel()
        super.onDestroy()
    }
}
