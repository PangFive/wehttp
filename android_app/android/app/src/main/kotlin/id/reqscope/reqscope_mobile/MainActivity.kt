package id.reqscope.reqscope_mobile

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Build
import android.os.Environment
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
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class MainActivity : FlutterActivity() {

    companion object {
        private const val METHOD_CHANNEL = "reqscope/core"
        private const val EVENT_CHANNEL = "reqscope/vpn_state"
        private const val VPN_PREPARE_REQUEST_CODE = 1001
        private const val NOTIFICATION_PERMISSION_REQUEST_CODE = 1002
        private const val PICK_RULES_REQUEST_CODE = 1003
        private const val MAX_RULES_FILE_BYTES = 8 * 1024 * 1024
    }

    private val activityScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var pendingVpnResult: MethodChannel.Result? = null
    // null/empty = all apps; otherwise only these packages go through the VPN.
    private var pendingVpnApps: ArrayList<String>? = null
    private var pendingPickResult: MethodChannel.Result? = null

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

            "vpnState" -> {
                result.success(ReqScopeVpnService.currentState)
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

    private fun loadLaunchableApps(): List<Map<String, Any>> {
        val pm = packageManager
        val launcher = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        @Suppress("DEPRECATION")
        val infos = pm.queryIntentActivities(launcher, 0)
        val seen = HashSet<String>()
        val out = ArrayList<Map<String, Any>>()
        for (ri in infos) {
            val pkg = ri.activityInfo.packageName
            if (pkg == packageName || !seen.add(pkg)) continue
            val label = ri.loadLabel(pm)?.toString() ?: pkg
            val icon = try {
                val d = ri.loadIcon(pm)
                val bmp = android.graphics.Bitmap.createBitmap(96, 96, android.graphics.Bitmap.Config.ARGB_8888)
                val c = android.graphics.Canvas(bmp)
                d.setBounds(0, 0, 96, 96)
                d.draw(c)
                val bos = java.io.ByteArrayOutputStream()
                bmp.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, bos)
                bos.toByteArray()
            } catch (_: Throwable) {
                ByteArray(0)
            }
            out.add(mapOf("package" to pkg, "label" to label, "icon" to icon))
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

    override fun onDestroy() {
        ReqScopeVpnService.setStateListener(null)
        activityScope.cancel()
        super.onDestroy()
    }
}
