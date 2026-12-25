package com.localclip.android

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import android.os.Build
import android.provider.Settings
import android.util.Log
import com.localclip.android.clip.AndroidClipboard
import com.localclip.android.clip.ClipboardPort
import com.localclip.android.core.Clip
import com.localclip.android.core.CoreApi
import com.localclip.android.core.CoreEvent
import com.localclip.android.core.NativeCore
import com.localclip.android.core.SyncState
import com.localclip.android.store.AppState
import com.localclip.android.store.GroupSecret
import com.localclip.android.store.KeystoreSecretStore
import com.localclip.android.store.SecretRead
import com.localclip.android.store.SecretStore
import com.localclip.android.store.StateStore
import com.localclip.android.sync.SyncEngine
import com.localclip.android.sync.SyncHost
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.File
import java.util.UUID

/** What the screen shows besides the sync state. */
data class AppUi(
    val deviceName: String = "",
    /** Shown on the invite card only; never logged or stored outside [SecretStore]. */
    val groupCode: String? = null,
    val peers: List<Peer> = emptyList(),
    /** The stored code couldn't be read: back to joining, never a new code (plan §6.5). */
    val secretLost: Boolean = false,
    /** Wi‑Fi (or Ethernet) is the active network; drives the "Not on Wi‑Fi" row. */
    val onWifi: Boolean = true,
) {
    data class Peer(val deviceId: String, val name: String, val platform: String)

    override fun toString() = "AppUi(peers=${peers.size}, grouped=${groupCode != null}, secretLost=$secretLost, onWifi=$onWifi)"
}

/**
 * Plan §5.1 / §7: the node runs only while the app is in the foreground
 * (started in `onStart` with `dial_all`, freed in `onStop`); the first window
 * focus of each foreground session runs a sync; no services, no background.
 */
class AppController(
    private val context: Context,
    private val core: CoreApi = NativeCore,
    private val secrets: SecretStore = KeystoreSecretStore(File(context.filesDir, "secret.bin")),
    private val stateStore: StateStore = StateStore(File(context.filesDir, "state.json")),
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val nodeLock = Mutex()

    @Volatile private var handle = 0L
    @Volatile private var foreground = false
    @Volatile private var focused = false
    private var foregroundAtMs = 0L
    private var syncedThisSession = false
    private var pollJob: Job? = null
    private var multicast: WifiManager.MulticastLock? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var secret: GroupSecret? = null
    private val online = linkedMapOf<String, AppUi.Peer>()

    private var state: AppState = loadState()
    private val _ui = MutableStateFlow(AppUi(deviceName = state.deviceName))
    val ui: StateFlow<AppUi> = _ui

    val clipboard: ClipboardPort = AndroidClipboard(context) { focused }
    private val host = Host()
    val engine = SyncEngine(core, clipboard, host, Dispatchers.IO)

    init {
        when (val r = secrets.load()) {
            is SecretRead.Ok -> if (r.secret.groupId == state.groupId) secret = r.secret else _ui.update { it.copy(secretLost = state.groupId != null) }
            SecretRead.Unreadable -> _ui.update { it.copy(secretLost = state.groupId != null) }
            SecretRead.None -> if (state.groupId != null) _ui.update { it.copy(secretLost = true) }
        }
        _ui.update { it.copy(groupCode = secret?.code) }
    }

    // ---- lifecycle (MainActivity) ----

    fun onStart() {
        foreground = true
        foregroundAtMs = System.currentTimeMillis()
        syncedThisSession = false
        watchNetwork()
        scope.launch { startNode() }
    }

    fun onWindowFocusChanged(hasFocus: Boolean) {
        focused = hasFocus
        if (hasFocus && foreground && !syncedThisSession && secret != null) {
            syncedThisSession = true
            val deadline = foregroundAtMs + SyncEngine.PULL_DEADLINE_MS
            scope.launch {
                nodeLock.withLock { } // the node started in onStart is up (or failed)
                engine.sync(deadline)
            }
        }
    }

    fun onStop() {
        foreground = false
        focused = false
        engine.onBackground()
        unwatchNetwork()
        scope.launch { stopNode() }
    }

    /** Capsule tap: sync again (node already up). */
    fun syncNow() {
        if (secret == null) return
        scope.launch { engine.sync(System.currentTimeMillis() + SyncEngine.PULL_DEADLINE_MS) }
    }

    fun chooseRemote() = scope.launch { engine.chooseRemote() }
    fun chooseLocal() = scope.launch { engine.chooseLocal() }
    fun sendSensitive() = scope.launch { engine.sendSensitive() }

    /** Copy button on a recent card: back onto the clipboard as the app's own write. */
    fun copyAgain(clip: Clip) = scope.launch { engine.copyAgain(clip) }

    /** "Copy code": marked sensitive and taken as the app's own write, so it is never sent (D27). */
    fun copyGroupCode() {
        val code = secret?.code ?: return
        scope.launch { engine.copyAgain(Clip.Text(code), sensitive = true) }
    }

    // ---- group ----

    fun createGroup() = enterGroup(core.generateGroupCode())

    /** False if [code] isn't 6 digits. */
    fun joinGroup(code: String): Boolean {
        val c = code.filter { it.isDigit() }
        if (c.length != 6) return false
        enterGroup(c)
        return true
    }

    private fun enterGroup(code: String) {
        val groupId = UUID.randomUUID().toString()
        val s = GroupSecret(code = code, groupId = groupId)
        secrets.save(s)
        secret = s
        // M11: remember the marker at joining, without reading the content.
        val joined = clipboard.marker()
        state = state.copy(
            groupId = groupId,
            knownDevices = emptyList(),
            blocked = emptyList(),
            syncState = SyncState(localMarkerHandled = joined ?: 0, joinedMarker = joined),
        )
        saveState()
        engine.reset()
        _ui.update { it.copy(groupCode = code, secretLost = false, peers = emptyList()) }
        scope.launch {
            stopNode()
            if (foreground) startNode()
        }
    }

    /** Settings: new device name; peers see it after the node restarts. */
    fun rename(name: String) {
        val n = name.trim().take(MAX_NAME)
        if (n.isEmpty() || n == state.deviceName) return
        state = state.copy(deviceName = n)
        saveState()
        _ui.update { it.copy(deviceName = n) }
        scope.launch {
            stopNode()
            if (foreground) startNode()
        }
    }

    fun block(deviceId: String) {
        state = state.copy(blocked = (state.blocked + deviceId).distinct())
        saveState()
        handle.takeIf { it != 0L }?.let { core.block(it, deviceId) }
    }

    // ---- node ----

    private suspend fun startNode() = nodeLock.withLock {
        val s = secret ?: return@withLock
        if (handle != 0L || !foreground) return@withLock
        val config = buildJsonObject {
            put("device_id", state.deviceId)
            put("name", state.deviceName)
            put("code", s.code)
            put("port", 0)
            put("platform", "android")
            put("app_version", BuildConfig.VERSION_NAME)
            put("dial_all", true)
            put("blocked", JsonArray(state.blocked.map { JsonPrimitive(it) }))
        }.toString()
        acquireMulticast()
        val h = withContext(Dispatchers.IO) { core.start(config) }
        if (h == 0L) {
            Log.w(TAG, "node start failed")
            releaseMulticast()
            return@withLock
        }
        handle = h
        Log.i(TAG, "node started")
        pollJob = scope.launch { pollEvents(h) }
    }

    private suspend fun stopNode() = nodeLock.withLock {
        val h = handle
        if (h == 0L) return@withLock
        handle = 0L
        // Calls already on their way to the core finish first (pull and
        // fetch have deadlines, a send waits at most about 2 s).
        while (engine.isBusy) delay(50)
        pollJob?.cancel()
        pollJob = null
        online.clear()
        _ui.update { it.copy(peers = emptyList()) }
        withContext(Dispatchers.IO) { core.free(h) }
        releaseMulticast()
        Log.i(TAG, "node stopped")
    }

    private suspend fun pollEvents(h: Long) {
        while (scope.isActive && handle == h) {
            var any = false
            while (true) {
                val json = core.pollEvent(h) ?: break
                any = true
                // Event JSON may carry clipboard content: parse, never log it.
                when (val ev = CoreEvent.parse(json)) {
                    is CoreEvent.PeerOnline -> {
                        online[ev.deviceId] = AppUi.Peer(ev.deviceId, ev.name, ev.platform)
                        host.rememberDevices(listOf(ev.deviceId))
                        publishPeers()
                    }
                    is CoreEvent.PeerOffline -> {
                        online.remove(ev.deviceId)
                        publishPeers()
                    }
                    is CoreEvent.ClipReceived -> scope.launch { engine.onLive(ev) }
                    else -> Unit
                }
            }
            delay(if (any) 20 else 150)
        }
    }

    private fun publishPeers() = _ui.update { it.copy(peers = online.values.toList()) }

    // ---- environment ----

    private fun onWifi(): Boolean {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return false
        val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return false
        return caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
    }

    private fun watchNetwork() {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return
        _ui.update { it.copy(onWifi = onWifi()) }
        if (networkCallback != null) return
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                val wifi = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
                _ui.update { it.copy(onWifi = wifi) }
            }

            override fun onLost(network: Network) = _ui.update { it.copy(onWifi = false) }
        }
        runCatching { cm.registerDefaultNetworkCallback(cb) }.onSuccess { networkCallback = cb }
    }

    private fun unwatchNetwork() {
        val cb = networkCallback ?: return
        networkCallback = null
        runCatching { context.getSystemService(ConnectivityManager::class.java)?.unregisterNetworkCallback(cb) }
    }

    private fun acquireMulticast() {
        if (multicast?.isHeld == true) return
        val wifi = context.applicationContext.getSystemService(WifiManager::class.java) ?: return
        multicast = wifi.createMulticastLock("localclip").apply {
            setReferenceCounted(false)
            acquire()
        }
    }

    private fun releaseMulticast() {
        multicast?.takeIf { it.isHeld }?.release()
        multicast = null
    }

    private fun loadState(): AppState = stateStore.load() ?: AppState(
        deviceId = UUID.randomUUID().toString(),
        deviceName = defaultName(),
    ).also { stateStore.save(it) }

    private fun defaultName(): String =
        runCatching { Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME) }.getOrNull()
            ?.takeIf { it.isNotBlank() } ?: Build.MODEL ?: "Android"

    @Synchronized private fun saveState() {
        runCatching { stateStore.save(state) }.onFailure { Log.w(TAG, "state save failed: ${it.javaClass.simpleName}") }
    }

    private inner class Host : SyncHost {
        override val selfId get() = state.deviceId
        override fun handle() = handle
        override fun isForeground() = foreground
        override fun onWifi() = this@AppController.onWifi()
        override fun groupId() = state.groupId
        override fun knownDevices() = state.knownDevices.toSet()
        override fun rememberDevices(ids: Collection<String>) {
            val add = ids.filter { it !in state.knownDevices }
            if (add.isEmpty()) return
            state = state.copy(knownDevices = state.knownDevices + add)
            saveState()
        }
        override fun peerName(id: String) = online[id]?.name
        override fun syncState() = state.syncState
        override fun saveSyncState(state: SyncState) {
            this@AppController.state = this@AppController.state.copy(syncState = state)
            saveState()
        }
        override fun nowMs() = System.currentTimeMillis()
    }

    private companion object {
        const val TAG = "LocalClip"
        const val MAX_NAME = 64
    }
}
