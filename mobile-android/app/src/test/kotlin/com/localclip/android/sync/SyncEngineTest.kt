package com.localclip.android.sync

import com.localclip.android.clip.contentHash
import com.localclip.android.core.Clip
import com.localclip.android.core.ClipVersion
import com.localclip.android.core.CoreApi
import com.localclip.android.core.CoreEvent
import com.localclip.android.core.Sensitivity
import com.localclip.android.core.SyncState
import com.localclip.android.core.WireJson
import com.localclip.android.testing.FakeClipboard
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Plan §5.2–§5.5 orchestration over a scripted core and a fake clipboard. */
class SyncEngineTest {
    private var now = 1_000_000L
    private val clipboard = FakeClipboard { now }
    private val core = FakeCore()
    private val host = FakeHost()
    private val engine = SyncEngine(core, clipboard, host, Dispatchers.Unconfined)

    private fun sync() = runBlocking { engine.sync(now + 2_500) }
    private val capsule get() = engine.ui.value.capsule

    private fun remote(seq: Long, hash: String = "h$seq", from: String = "desk") =
        """{"from":"$from","version":{"source":"$from","source_instance":"i","source_seq":$seq},"content_hash":"$hash","copied_at_ms":${now - 500}}"""

    private fun candidateJson(seq: Long, source: String = "desk") =
        """{"from":"$source","from_name":"Desk","source":"$source","source_seq":$seq,"source_instance":"i","content_hash":"h$seq","kind":"text","bytes":3,"age_ms":500,"fetchable":true,"copied_at_ms":${now - 500},"rtt_ms":2}"""

    @Test
    fun apply_remote_fetches_writes_and_records_it() {
        core.pull = """{"online":[{"device_id":"desk","device_name":"Desk","online":true,"platform":"macos"}],"candidates":[${candidateJson(7)}],"without_latest":0,"missing_known":[]}"""
        core.decision = { """{"decision":"apply_remote","remote":${remote(7)}}""" }
        core.fetch = """{"result":"ok","payload":{"kind":"text","text":"from desk"}}"""
        sync()

        assertEquals(Clip.Text("from desk"), clipboard.clip)
        assertEquals(listOf(Clip.Text("from desk") to false), clipboard.writes)
        assertEquals(Capsule.Received("Desk"), capsule)
        assertEquals(ClipVersion("desk", "i", 7), host.state.remoteApplied)
        assertEquals(clipboard.markerValue, host.state.localMarkerHandled)
        val meta = WireJson.parseToJsonElement(core.applied.single()).jsonObject
        assertEquals("desk", meta["source"]!!.jsonPrimitive.content)
        assertEquals(500L, meta["age_ms"]!!.jsonPrimitive.content.toLong())
        assertEquals(setOf("desk"), host.known)
        assertEquals("Desk", engine.ui.value.received.single().device)
    }

    @Test
    fun copy_again_is_an_own_write_not_a_new_local_copy() {
        runBlocking { engine.copyAgain(Clip.Text("427315"), sensitive = true) }
        assertEquals(listOf(Clip.Text("427315") to true), clipboard.writes)
        assertEquals(clipboard.markerValue, host.state.localMarkerHandled)
        core.decision = { """{"decision":"up_to_date"}""" }
        sync()
        assertEquals("unchanged", core.lastInput!!["local"]!!.jsonObject["state"]!!.jsonPrimitive.content)
        assertTrue(core.broadcasts.isEmpty())
    }

    @Test
    fun send_local_sets_latest_and_advances_only_when_written() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.decision = { """{"decision":"send_local"}""" }
        core.report = """{"written":2,"queued_only":0,"failed":0,"skipped_no_cap":0}"""
        sync()
        assertEquals(Capsule.Sent(2), capsule)
        assertEquals(listOf(Clip.Text("phone") to false), core.broadcasts)
        assertEquals(1, core.latestLocal.size)
        assertEquals(5L, host.state.localMarkerHandled)
        assertNull(host.state.remoteApplied)
        assertEquals(2, engine.ui.value.sent.single().sentTo)

        // The local input carried the hash, the sensitivity and the copy time.
        val local = core.lastInput!!["local"]!!.jsonObject
        assertEquals("changed", local["state"]!!.jsonPrimitive.content)
        assertEquals(Clip.Text("phone").contentHash(), local["hash"]!!.jsonPrimitive.content)
        assertEquals("not_sensitive", local["sensitivity"]!!.jsonPrimitive.content)
        assertEquals("5", local["copied_at_ms"]!!.jsonPrimitive.content)
    }

    @Test
    fun send_to_none_keeps_the_marker_for_next_time() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.decision = { """{"decision":"send_local"}""" }
        core.report = """{"written":0,"queued_only":1,"failed":0,"skipped_no_cap":0}"""
        sync()
        assertEquals(Capsule.Unavailable(Capsule.Reason.SentToNone), capsule)
        assertEquals(1, core.latestLocal.size) // set however many it reached (§5.2 step 7)
        assertEquals(0L, host.state.localMarkerHandled)
    }

    @Test
    fun sensitive_is_skipped_then_sent_on_request_only_to_capable_peers() {
        clipboard.copy(Clip.Text("secret"), Sensitivity.Sensitive, at = 9)
        core.decision = { """{"decision":"skip_sensitive"}""" }
        sync()
        assertEquals(Capsule.SkippedSensitive, capsule)
        assertTrue(core.broadcasts.isEmpty())
        assertEquals(9L, host.state.localMarkerHandled)
        assertNotNull(engine.ui.value.sensitive)

        core.report = """{"written":1,"queued_only":0,"failed":0,"skipped_no_cap":1}"""
        runBlocking { engine.sendSensitive() }
        assertEquals(listOf(Clip.Text("secret") to true), core.broadcasts)
        assertTrue(core.latestLocal.isEmpty())
        assertEquals(Capsule.Sent(1), capsule)
        assertNull(engine.ui.value.sensitive)
    }

    @Test
    fun sensitive_send_rechecks_the_marker() {
        clipboard.copy(Clip.Text("secret"), Sensitivity.Sensitive, at = 9)
        core.decision = { """{"decision":"skip_sensitive"}""" }
        sync()
        clipboard.copy(Clip.Text("other"), at = 10)
        runBlocking { engine.sendSensitive() }
        assertTrue(core.broadcasts.isEmpty())
    }

    @Test
    fun no_peers_advances_nothing() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.decision = { """{"decision":"no_peers"}""" }
        sync()
        assertEquals(Capsule.Unavailable(Capsule.Reason.NoPeers), capsule)
        assertEquals(SyncState(), host.state)
    }

    @Test
    fun not_on_wifi_does_not_pull() {
        host.wifi = false
        sync()
        assertEquals(Capsule.Unavailable(Capsule.Reason.NotOnWifi), capsule)
        assertEquals(0, core.pulls)
    }

    @Test
    fun lost_focus_gives_up_without_reading() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.onPull = { clipboard.focus = false }
        sync()
        assertEquals(Capsule.Idle, capsule)
        assertEquals(0, clipboard.reads)
        assertNull(core.lastInput)
    }

    @Test
    fun own_source_candidates_are_not_news() {
        core.pull = """{"online":[],"candidates":[${candidateJson(3, source = "me")}],"without_latest":0,"missing_known":[]}"""
        core.decision = { """{"decision":"up_to_date"}""" }
        sync()
        assertEquals(0, core.lastInput!!["remote"]!!.jsonArray.size)
        assertTrue(capsule is Capsule.Synced)
    }

    @Test
    fun unchanged_marker_is_not_read() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        host.state = SyncState(localMarkerHandled = 5)
        core.decision = { """{"decision":"up_to_date"}""" }
        sync()
        assertEquals(0, clipboard.reads)
        assertEquals("unchanged", core.lastInput!!["local"]!!.jsonObject["state"]!!.jsonPrimitive.content)
    }

    @Test
    fun live_clip_during_the_pull_is_a_candidate_not_a_write() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.onPull = { runBlocking { engine.onLive(live(11, "live text")) } }
        core.decision = { """{"decision":"apply_remote","remote":${remote(11)}}""" }
        sync()
        assertEquals(1, core.lastInput!!["live"]!!.jsonArray.size)
        assertEquals(0, core.fetches) // content was already in hand
        assertEquals(listOf(Clip.Text("live text") to false), clipboard.writes)
        assertEquals(ClipVersion("desk", "i", 11), host.state.remoteApplied)
    }

    @Test
    fun live_clip_not_chosen_is_listed_not_written() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.onPull = { runBlocking { engine.onLive(live(11, "live text")) } }
        core.decision = { """{"decision":"send_local"}""" }
        sync()
        assertTrue(clipboard.writes.isEmpty())
        assertEquals(Clip.Text("live text"), engine.ui.value.received.single().clip)
    }

    @Test
    fun live_clip_outside_a_sync_is_written_and_recorded() {
        runBlocking { engine.onLive(live(4, "hello")) }
        assertEquals(listOf(Clip.Text("hello") to false), clipboard.writes)
        assertEquals(ClipVersion("desk", "i", 4), host.state.remoteApplied)
        assertEquals(clipboard.markerValue, host.state.localMarkerHandled)
        assertEquals(0L, WireJson.parseToJsonElement(core.applied.single()).jsonObject["age_ms"]!!.jsonPrimitive.content.toLong())
    }

    @Test
    fun sensitive_live_clip_is_written_marked_and_not_kept() {
        runBlocking { engine.onLive(live(4, "pw", sensitive = true)) }
        assertEquals(listOf(Clip.Text("pw") to true), clipboard.writes)
        assertTrue(core.applied.isEmpty())
        assertTrue(engine.ui.value.received.isEmpty())
        assertNull(host.state.remoteApplied)
    }

    @Test
    fun changed_marker_before_executing_restarts_the_round() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        var calls = 0
        core.decision = {
            calls++
            if (calls == 1) clipboard.copy(Clip.Text("newer"), at = 6)
            """{"decision":"send_local"}"""
        }
        core.report = """{"written":1,"queued_only":0,"failed":0,"skipped_no_cap":0}"""
        sync()
        assertEquals(2, calls)
        assertEquals(listOf(Clip.Text("newer") to false), core.broadcasts)
        assertEquals(6L, host.state.localMarkerHandled)
    }

    @Test
    fun gone_restarts_and_unavailable_shows_the_reason() {
        var fetches = 0
        core.decision = { """{"decision":"apply_remote","remote":${remote(7)}}""" }
        core.fetchFn = {
            fetches++
            if (fetches == 1) """{"result":"gone"}""" else """{"result":"timeout"}"""
        }
        sync()
        assertEquals(2, fetches)
        assertEquals(Capsule.Unavailable(Capsule.Reason.CannotProvide), capsule)
        assertTrue(clipboard.writes.isEmpty())
        assertNull(host.state.remoteApplied)

        core.fetchFn = { """{"result":"too_large"}""" }
        sync()
        assertEquals(Capsule.Unavailable(Capsule.Reason.TooLarge), capsule)
    }

    @Test
    fun ask_user_then_send_the_phones_records_the_remote_as_handled() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.decision = { """{"decision":"ask_user","remote":${remote(7)},"local_sendable":true}""" }
        core.fetch = """{"result":"ok","payload":{"kind":"text","text":"desk text"}}"""
        sync()
        val choice = engine.ui.value.choice!!
        assertEquals(Capsule.Choice, capsule)
        assertEquals(Clip.Text("desk text"), choice.remoteClip)
        assertEquals(Clip.Text("phone"), choice.localClip)
        assertEquals(0L, host.state.localMarkerHandled) // nothing advanced before the choice

        core.report = """{"written":1,"queued_only":0,"failed":0,"skipped_no_cap":0}"""
        runBlocking { engine.chooseLocal() }
        assertEquals(listOf(Clip.Text("phone") to false), core.broadcasts)
        assertEquals(ClipVersion("desk", "i", 7), host.state.remoteApplied)
        assertEquals(5L, host.state.localMarkerHandled)
        assertTrue(clipboard.writes.isEmpty())
    }

    @Test
    fun ask_user_then_use_the_remote_writes_it() {
        clipboard.copy(Clip.Text("phone"), at = 5)
        core.decision = { """{"decision":"ask_user","remote":${remote(7)},"local_sendable":true}""" }
        core.fetch = """{"result":"ok","payload":{"kind":"text","text":"desk text"}}"""
        sync()
        runBlocking { engine.chooseRemote() }
        assertEquals(listOf(Clip.Text("desk text") to false), clipboard.writes)
        assertEquals(ClipVersion("desk", "i", 7), host.state.remoteApplied)
        assertNull(engine.ui.value.choice)
    }

    @Test
    fun own_write_without_a_marker_is_not_sent_back() {
        clipboard.hideMarkerOnWrite = true
        runBlocking { engine.onLive(live(4, "hello")) }
        val markerAfterWrite = clipboard.markerValue!!
        assertEquals(0L, host.state.localMarkerHandled)

        core.decision = { """{"decision":"up_to_date"}""" }
        sync()
        assertEquals("unchanged", core.lastInput!!["local"]!!.jsonObject["state"]!!.jsonPrimitive.content)
        assertEquals(markerAfterWrite, host.state.localMarkerHandled)
        assertTrue(core.broadcasts.isEmpty())
    }

    @Test
    fun background_drops_pending_sensitive_content() {
        clipboard.copy(Clip.Text("secret"), Sensitivity.Sensitive, at = 9)
        core.decision = { """{"decision":"skip_sensitive"}""" }
        sync()
        engine.onBackground()
        assertNull(engine.ui.value.sensitive)
        assertFalse(engine.ui.value.capsule is Capsule.SkippedSensitive)
    }

    private fun live(seq: Long, text: String, sensitive: Boolean = false) = CoreEvent.ClipReceived(
        from = "desk", fromName = "Desk", version = ClipVersion("desk", "i", seq),
        contentHash = "h$seq", clip = Clip.Text(text), sensitive = sensitive,
    )

    private inner class FakeHost : SyncHost {
        var state = SyncState()
        var wifi = true
        val known = mutableSetOf<String>()
        override val selfId = "me"
        override fun handle() = 1L
        override fun isForeground() = true
        override fun onWifi() = wifi
        override fun groupId() = "g"
        override fun knownDevices() = known.toSet()
        override fun rememberDevices(ids: Collection<String>) { known += ids }
        override fun peerName(id: String): String? = null
        override fun syncState() = state
        override fun saveSyncState(state: SyncState) { this.state = state }
        override fun nowMs() = now
    }

    private class FakeCore : CoreApi {
        var pull = """{"online":[{"device_id":"desk","device_name":"Desk","online":true,"platform":"macos"}],"candidates":[],"without_latest":0,"missing_known":[]}"""
        var onPull: () -> Unit = {}
        var pulls = 0
        var decision: () -> String = { """{"decision":"up_to_date"}""" }
        var lastInput: JsonObject? = null
        var fetch = """{"result":"unavailable"}"""
        var fetchFn: (() -> String)? = null
        var fetches = 0
        var report = """{"written":1,"queued_only":0,"failed":0,"skipped_no_cap":0}"""
        val broadcasts = mutableListOf<Pair<Clip, Boolean>>()
        val latestLocal = mutableListOf<Clip>()
        val applied = mutableListOf<String>()

        override fun start(configJson: String) = 1L
        override fun free(handle: Long) = Unit
        override fun listenPort(handle: Long) = 0
        override fun pollEvent(handle: Long): String? = null
        override fun block(handle: Long, deviceId: String) = Unit
        override fun setLatestLocal(handle: Long, clip: Clip) { latestLocal += clip }
        override fun setLatestApplied(handle: Long, metaJson: String) { applied += metaJson }
        override fun invalidateLatest(handle: Long) = Unit
        override fun foregroundPull(handle: Long, knownJson: String, deadlineMs: Int): String {
            pulls++
            onPull()
            return pull
        }
        override fun fetchLatest(handle: Long, from: String, source: String, sourceSeq: Long, timeoutMs: Int): String {
            fetches++
            return fetchFn?.invoke() ?: fetch
        }
        override fun decide(inputJson: String): String {
            lastInput = WireJson.parseToJsonElement(inputJson).jsonObject
            return decision()
        }
        override fun broadcast(handle: Long, clip: Clip, sensitive: Boolean): String {
            broadcasts += clip to sensitive
            return report
        }
        override fun generateGroupCode() = "123456"
    }
}
