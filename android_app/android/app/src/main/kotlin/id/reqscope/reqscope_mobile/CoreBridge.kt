package id.reqscope.reqscope_mobile

import android.util.Log

object CoreBridge {
    private const val TAG = "ReqScopeCoreBridge"
    private val stopLock = Any()

    @Volatile
    var isLoaded: Boolean = false
        private set

    @Volatile
    var loadError: String? = null
        private set

    init {
        try {
            System.loadLibrary("reqscope_core")
            isLoaded = true
            Log.i(TAG, "Loaded native library reqscope_core")
        } catch (t: Throwable) {
            isLoaded = false
            loadError = t.message ?: t.javaClass.simpleName
            Log.w(TAG, "Native library reqscope_core not available: $loadError")
        }
    }

    fun safeStop(): Int {
        if (!isLoaded) return -1
        synchronized(stopLock) {
            return stop()
        }
    }

    external fun init(dataDir: String): Int
    external fun startProxy(port: Int): Int
    external fun startTun(fd: Int): Int
    external fun stop(): Int
    external fun caCertPem(): String
    external fun caCertDer(): ByteArray
    external fun pollEvents(sinceId: Long): String
    external fun getExchange(id: Long): String
    external fun setRules(json: String): Int
    external fun getRules(): String
    external fun setPassthrough(json: String): Int
    external fun getPassthrough(): String
    external fun setLocationOverride(json: String): Int
    external fun getLocationOverride(): String
    external fun clear(): Int
    external fun stats(): String
}