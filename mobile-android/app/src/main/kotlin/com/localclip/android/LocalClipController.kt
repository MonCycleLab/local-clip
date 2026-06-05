package com.localclip.android

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.net.wifi.WifiManager
import android.util.Base64
import android.util.Log
import androidx.core.content.FileProvider
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Process-wide brain for the Android app. Owns the native node handle, all
 * persistence, the clipboard monitor, and the event loop. Both the Activity
 * (foreground UI) and the AccessibilityService (background liveness) call
 * [ensureStarted]; it is idempotent.
 */
object LocalClipController {
    private const val TAG = "LocalClip"
    private const val PREFS = "localclip"
    private const val SECURE_PREFS = "localclip_secure"
    private const val K_DEVICE_ID = "deviceId"
    private const val K_DEVICE_NAME = "deviceName"
    private const val K_PORT = "port"
    private const val K_BLOCKED = "blocked"
    private const val K_CODE = "groupCode"

    data class PeerUi(val deviceId: String, val deviceName: String, val online: Boolean)
    data class UiState(
        val deviceName: String = "",
        val groupCode: String = "",
        val peers: List<PeerUi> = emptyList(),
        val lastReceived: String? = null,
        val accessibilityEnabled: Boolean = false,
    )

    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    private lateinit var app: Context
    private val started = AtomicBoolean(false)
    private var handle: Long = 0L

    lateinit var deviceId: String
        private set
    var deviceName: String = "Android"
        private set
    var groupCode: String = ""
        private set

    private val blocked = mutableSetOf<String>()
    /** Live, currently-connected peers (id -> name). No persistence: the list
     *  shows only the devices that are presently in the group, mirroring the
     *  Mac side so both screens agree. */
    private val online = mutableMapOf<String, String>()

    private var scope: CoroutineScope? = null
    private var multicastLock: WifiManager.MulticastLock? = null
    private var clipListener: ClipboardManager.OnPrimaryClipChangedListener? = null

    /** Set just before we write a peer's clip locally, so we don't echo it back. */
    @Volatile private var suppressNextClip = false

    // ---- lifecycle -------------------------------------------------------

    fun ensureStarted(context: Context) {
        if (started.getAndSet(true)) return
        app = context.applicationContext
        NativeBridge.nativeInitLogging()

        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        deviceId = prefs.getString(K_DEVICE_ID, null) ?: UUID.randomUUID().toString().take(12).also {
            prefs.edit().putString(K_DEVICE_ID, it).apply()
        }
        deviceName = prefs.getString(K_DEVICE_NAME, null) ?: (android.os.Build.MODEL ?: "Android")
        blocked.addAll(prefs.getStringSet(K_BLOCKED, emptySet()) ?: emptySet())

        val secure = securePrefs()
        var code = secure.getString(K_CODE, null)?.filter { it.isDigit() }
        if (code == null || code.length != 6) {
            code = NativeBridge.nativeGenerateGroupCode()
            secure.edit().putString(K_CODE, code).apply()
        }
        groupCode = code

        rebuildState()
        acquireMulticastLock()
        startNode()
        registerClipListener()
        // Debug aid (debug builds): surfaces the group code in logcat so the
        // dev smoke can join the same group. Harmless for a 6-digit LAN code.
        Log.i(TAG, "ready device=$deviceName id=$deviceId code=$groupCode")
    }

    private fun securePrefs() = EncryptedSharedPreferences.create(
        app,
        SECURE_PREFS,
        MasterKey.Builder(app).setKeyScheme(MasterKey.KeyScheme.AES256_GCM).build(),
        EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
        EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
    )

    private fun startNode() {
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val preferredPort = prefs.getInt(K_PORT, 0)
        handle = NativeBridge.nativeStart(deviceId, deviceName, groupCode, preferredPort)
        if (handle == 0L) {
            Log.e(TAG, "nativeStart failed")
            return
        }
        val actual = NativeBridge.nativeListenPort(handle)
        prefs.edit().putInt(K_PORT, actual).apply()
        for (id in blocked) NativeBridge.nativeBlockDevice(handle, id)
        startEventLoop()
    }

    private fun restartNode() {
        stopEventLoop()
        if (handle != 0L) {
            NativeBridge.nativeFree(handle)
            handle = 0L
        }
        startNode()
    }

    private fun startEventLoop() {
        val s = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        scope = s
        s.launch {
            while (true) {
                drainEvents()
                delay(150)
            }
        }
    }

    private fun stopEventLoop() {
        scope?.coroutineContext?.let { ctx ->
            (ctx[kotlinx.coroutines.Job])?.cancel()
        }
        scope = null
    }

    // ---- group / device management --------------------------------------

    fun joinGroup(code: String) {
        val n = code.filter { it.isDigit() }
        if (n.length != 6 || n == groupCode) return
        switchToGroup(n)
    }

    fun resetGroup() = switchToGroup(NativeBridge.nativeGenerateGroupCode())

    private fun switchToGroup(newCode: String) {
        groupCode = newCode
        securePrefs().edit().putString(K_CODE, newCode).apply()
        online.clear()
        rebuildState()
        restartNode()
    }

    fun renameDevice(name: String) {
        val t = name.trim()
        if (t.isEmpty() || t == deviceName) return
        deviceName = t
        app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(K_DEVICE_NAME, t).apply()
        rebuildState()
        restartNode()
    }

    fun kick(id: String) {
        blocked.add(id)
        app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putStringSet(K_BLOCKED, blocked).apply()
        if (handle != 0L) NativeBridge.nativeBlockDevice(handle, id)
        online.remove(id)
        rebuildState()
    }

    fun refreshAccessibilityState() {
        _state.value = _state.value.copy(
            accessibilityEnabled = AccessibilityUtil.isEnabled(app)
        )
    }

    /**
     * Explicitly read the current clipboard and broadcast it.
     *
     * Called from MainActivity.onResume so that if the user copied something
     * in another app while LocalClip was backgrounded *and* the system did
     * not deliver the listener callback (Android 10+ background clipboard
     * read is restricted), we still pick it up the moment they come back to
     * the app.
     *
     * Safe to call freely: the Rust core's LoopbackGuard suppresses the
     * broadcast if the same content was just received from a peer, so this
     * never causes a Mac → Android → Mac echo.
     */
    fun readCurrentClipboard() {
        if (handle == 0L) return
        val clip = try { cm().primaryClip } catch (e: Exception) { null } ?: return
        if (clip.itemCount == 0) return
        val item = clip.getItemAt(0)
        val text = item.text?.toString()
        if (!text.isNullOrEmpty()) {
            Log.i(TAG, "resume read: broadcasting text len=${text.length}")
            NativeBridge.nativeBroadcastText(handle, text)
            return
        }
        val uri = item.uri
        if (uri != null) {
            val mime = try { app.contentResolver.getType(uri) } catch (e: Exception) { null }
            if (mime != null && mime.startsWith("image/")) {
                Log.i(TAG, "resume read: broadcasting image $mime")
                readImageAndBroadcast(uri)
            }
        }
    }

    // ---- event loop ------------------------------------------------------

    private fun drainEvents() {
        if (handle == 0L) return
        var dirty = false
        while (true) {
            val json = NativeBridge.nativePollEvent(handle) ?: break
            try {
                val o = JSONObject(json)
                when (o.getString("type")) {
                    "peer_online" -> {
                        val id = o.getString("device_id")
                        if (id !in blocked) {
                            online[id] = o.getString("device_name")
                            dirty = true
                        }
                    }
                    "peer_offline" -> {
                        val id = o.getString("device_id")
                        online.remove(id)
                        dirty = true
                    }
                    "clip_received_text" -> {
                        val text = o.getString("text")
                        writeTextToClipboard(text)
                        _state.value = _state.value.copy(lastReceived = text)
                    }
                    "clip_received_image" -> {
                        val bytes = Base64.decode(o.getString("data_b64"), Base64.DEFAULT)
                        val w = o.optInt("width"); val h = o.optInt("height")
                        writeImageToClipboard(bytes)
                        _state.value = _state.value.copy(lastReceived = "[image ${w}×${h}]")
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "bad event json: $json", e)
            }
        }
        if (dirty) rebuildState()
    }

    // ---- clipboard -------------------------------------------------------

    private fun cm(): ClipboardManager = app.getSystemService(ClipboardManager::class.java)

    private fun registerClipListener() {
        if (clipListener != null) return
        val listener = ClipboardManager.OnPrimaryClipChangedListener { onClipChanged() }
        clipListener = listener
        cm().addPrimaryClipChangedListener(listener)
    }

    private fun onClipChanged() {
        Log.i(TAG, "onClipChanged fired (suppress=$suppressNextClip, handle=$handle)")
        if (suppressNextClip) {
            suppressNextClip = false
            return
        }
        if (handle == 0L) return
        val clip = try { cm().primaryClip } catch (e: Exception) {
            Log.w(TAG, "primaryClip read failed: $e")
            null
        } ?: run {
            Log.i(TAG, "primaryClip returned null (background read denied?)")
            return
        }
        if (clip.itemCount == 0) { Log.i(TAG, "primaryClip empty"); return }
        val item = clip.getItemAt(0)

        // Prefer text; fall back to an image URI (mirrors the macOS policy).
        val text = item.text?.toString()
        if (!text.isNullOrEmpty()) {
            Log.i(TAG, "broadcasting text len=${text.length}")
            NativeBridge.nativeBroadcastText(handle, text)
            return
        }
        val uri = item.uri
        if (uri != null) {
            val mime = try { app.contentResolver.getType(uri) } catch (e: Exception) { null }
            Log.i(TAG, "clip uri=$uri mime=$mime")
            if (mime != null && mime.startsWith("image/")) {
                readImageAndBroadcast(uri)
            }
        } else {
            Log.i(TAG, "clip had no text and no uri (item=$item)")
        }
    }

    private fun readImageAndBroadcast(uri: Uri) {
        try {
            val raw = app.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return
            val bmp = BitmapFactory.decodeByteArray(raw, 0, raw.size) ?: return
            val png = ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
            NativeBridge.nativeBroadcastImage(handle, "png", bmp.width, bmp.height, png)
        } catch (e: Exception) {
            Log.w(TAG, "failed to read clipboard image", e)
        }
    }

    private fun writeTextToClipboard(text: String) {
        suppressNextClip = true
        try {
            cm().setPrimaryClip(ClipData.newPlainText("LocalClip", text))
        } catch (e: Exception) {
            suppressNextClip = false
            Log.w(TAG, "failed to set clipboard text", e)
        }
    }

    private fun writeImageToClipboard(png: ByteArray) {
        try {
            val dir = File(app.cacheDir, "clip_images").apply { mkdirs() }
            val f = File(dir, "clip.png")
            f.writeBytes(png)
            val uri = FileProvider.getUriForFile(app, "com.localclip.android.fileprovider", f)
            suppressNextClip = true
            val clip = ClipData.newUri(app.contentResolver, "LocalClip image", uri)
            cm().setPrimaryClip(clip)
        } catch (e: Exception) {
            suppressNextClip = false
            Log.w(TAG, "failed to set clipboard image", e)
        }
    }

    // ---- state helpers --------------------------------------------------

    private fun rebuildState() {
        val peers = online.entries
            .map { (id, name) -> PeerUi(id, name, true) }
            .sortedBy { it.deviceName.lowercase() }
        _state.value = _state.value.copy(
            deviceName = deviceName,
            groupCode = groupCode,
            peers = peers,
        )
    }

    private fun acquireMulticastLock() {
        if (multicastLock != null) return
        try {
            val wifi = app.getSystemService(WifiManager::class.java)
            multicastLock = wifi.createMulticastLock("localclip-mdns").apply {
                setReferenceCounted(false)
                acquire()
            }
        } catch (e: Exception) {
            Log.w(TAG, "failed to acquire multicast lock", e)
        }
    }

}
