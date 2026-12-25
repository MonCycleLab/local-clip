package com.localclip.android

import com.localclip.android.core.ClipVersion
import com.localclip.android.core.CoreEvent
import com.localclip.android.core.NativeCore
import com.localclip.android.core.SyncState
import com.localclip.android.sync.SyncEngine
import com.localclip.android.sync.SyncHost
import com.localclip.android.testing.FakeClipboard
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/** A real core node driven by the test: events collected on a thread. */
class TestNode(val id: String, code: String, discovery: String = "external") {
    val handle: Long = NativeCore.start(
        """{"device_id":"$id","name":"$id","code":"$code","port":0,"platform":"android","app_version":"test","dial_all":true,"discovery":"$discovery"}""",
    )
    val events = CopyOnWriteArrayList<CoreEvent>()
    var onClip: (CoreEvent.ClipReceived) -> Unit = {}
    @Volatile private var running = true
    private val poller: Thread

    init {
        check(handle != 0L) { "node start failed" }
        poller = thread(name = "poll-$id") {
            while (running) {
                val json = NativeCore.pollEvent(handle)
                if (json == null) {
                    Thread.sleep(20)
                    continue
                }
                val ev = CoreEvent.parse(json) ?: continue
                events += ev
                if (ev is CoreEvent.ClipReceived) onClip(ev)
            }
        }
    }

    val port get() = NativeCore.listenPort(handle)

    fun clips() = events.filterIsInstance<CoreEvent.ClipReceived>()

    fun waitFor(timeoutMs: Long = 8_000, what: String, cond: () -> Boolean) {
        val end = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < end) {
            if (cond()) return
            Thread.sleep(50)
        }
        throw AssertionError("timed out waiting for $what")
    }

    fun waitOnline(peer: String, timeoutMs: Long = 8_000) =
        waitFor(timeoutMs, "$peer online") { events.any { it is CoreEvent.PeerOnline && it.deviceId == peer } }

    fun close() {
        running = false
        poller.join(1_000)
        NativeCore.free(handle)
    }
}

/** The phone side: a [SyncEngine] over a real node and a fake clipboard. */
class PhoneUnderTest(code: String, val id: String = "zz-phone") {
    val node = TestNode(id, code)
    val clipboard = FakeClipboard()
    var state = SyncState()
    val known = mutableSetOf<String>()
    val engine = SyncEngine(NativeCore, clipboard, object : SyncHost {
        override val selfId = id
        override fun handle() = node.handle
        override fun isForeground() = true
        override fun onWifi() = true
        override fun groupId() = "g"
        override fun knownDevices() = known.toSet()
        override fun rememberDevices(ids: Collection<String>) { known += ids }
        override fun peerName(id: String): String? = null
        override fun syncState() = state
        override fun saveSyncState(state: SyncState) { this@PhoneUnderTest.state = state }
        override fun nowMs() = System.currentTimeMillis()
    }, Dispatchers.IO)

    init {
        node.onClip = { ev -> runBlocking { engine.onLive(ev) } }
    }

    fun sync() = runBlocking { engine.sync(System.currentTimeMillis() + SyncEngine.PULL_DEADLINE_MS) }
    val capsule get() = engine.ui.value.capsule
    val applied: ClipVersion? get() = state.remoteApplied
}
