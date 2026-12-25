package com.localclip.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import com.localclip.android.core.Clip
import com.localclip.android.core.CoreEvent
import com.localclip.android.core.NativeCore
import com.localclip.android.core.PullResult
import com.localclip.android.core.Sensitivity
import com.localclip.android.core.SyncState
import com.localclip.android.sync.Capsule
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Plan §10.2 on the emulator: the phone's [com.localclip.android.sync.SyncEngine]
 * over the real core, against a second real node in this process ("desk")
 * reached through the test-only `nativeAddTestPeer`. The phone's id sorts
 * after the desk's, so it only connects in time because it dials (dial_all).
 */
@RunWith(AndroidJUnit4::class)
class ForegroundSyncTest {
    private lateinit var desk: TestNode
    private lateinit var phone: PhoneUnderTest

    @Before
    fun setUp() {
        val code = NativeCore.generateGroupCode()
        desk = TestNode("desk-a", code)
        phone = PhoneUnderTest(code)
        assertTrue(NativeBridge.nativeAddTestPeer(phone.node.handle, "127.0.0.1:${desk.port}"))
    }

    @After
    fun tearDown() {
        phone.node.close()
        desk.close()
    }

    @Test
    fun receives_the_desks_current_clip_on_foreground() {
        NativeCore.setLatestLocal(desk.handle, Clip.Text("from desk"))
        phone.sync() // connects within the pull deadline
        assertEquals(Capsule.Received("desk-a"), phone.capsule)
        assertEquals(Clip.Text("from desk"), phone.clipboard.clip)
        assertEquals("desk-a", phone.applied?.source)

        // No echo: the next foreground sends nothing back.
        phone.sync()
        assertTrue(phone.capsule is Capsule.Synced)
        Thread.sleep(300)
        assertTrue(desk.clips().isEmpty())
    }

    @Test
    fun sends_a_new_phone_copy_and_offers_it_as_latest() {
        phone.node.waitOnline("desk-a")
        phone.clipboard.copy(Clip.Text("from phone"))
        phone.sync()
        assertEquals(Capsule.Sent(1), phone.capsule)
        desk.waitFor(what = "clip at desk") { desk.clips().any { it.clip == Clip.Text("from phone") } }

        val pull = PullResult.parse(NativeCore.foregroundPull(desk.handle, "[]", 2_000))
        assertEquals("zz-phone", pull.candidates.single().version.source)
    }

    @Test
    fun sensitive_copy_is_skipped_until_send() {
        phone.node.waitOnline("desk-a")
        phone.clipboard.copy(Clip.Text("pw"), Sensitivity.Sensitive)
        phone.sync()
        assertEquals(Capsule.SkippedSensitive, phone.capsule)
        Thread.sleep(300)
        assertTrue(desk.clips().isEmpty())

        runBlocking { phone.engine.sendSensitive() }
        assertEquals(Capsule.Sent(1), phone.capsule)
        desk.waitFor(what = "sensitive clip at desk") { desk.clips().any { it.sensitive && it.clip == Clip.Text("pw") } }
        // Not offered as latest.
        val pull = PullResult.parse(NativeCore.foregroundPull(desk.handle, "[]", 1_000))
        assertTrue(pull.candidates.isEmpty())
    }

    @Test
    fun content_from_before_joining_is_not_sent() {
        phone.node.waitOnline("desk-a")
        phone.clipboard.copy(Clip.Text("old"))
        phone.state = SyncState(localMarkerHandled = 0, joinedMarker = phone.clipboard.markerValue)
        phone.sync()
        assertTrue(phone.capsule is Capsule.Synced)
        Thread.sleep(300)
        assertTrue(desk.clips().isEmpty())
    }

    @Test
    fun both_changed_newer_wins_by_copy_time() {
        phone.node.waitOnline("desk-a")
        NativeCore.setLatestLocal(desk.handle, Clip.Text("desk now"))
        phone.clipboard.copy(Clip.Text("phone earlier"), at = System.currentTimeMillis() - 60_000)
        phone.sync()
        assertEquals(Clip.Text("desk now"), phone.clipboard.clip)
        assertTrue(desk.clips().isEmpty())

        // The core doesn't trust copy times in the future, so the desk's
        // clip is made older instead (more than the 2 s ask window).
        NativeCore.setLatestLocal(desk.handle, Clip.Text("desk again"))
        Thread.sleep(2_600)
        phone.clipboard.copy(Clip.Text("phone later"))
        phone.sync()
        assertEquals(Capsule.Sent(1), phone.capsule)
        desk.waitFor(what = "phone later at desk") { desk.clips().any { it.clip == Clip.Text("phone later") } }
    }

    @Test
    fun both_changed_within_two_seconds_asks() {
        phone.node.waitOnline("desk-a")
        NativeCore.setLatestLocal(desk.handle, Clip.Text("desk"))
        phone.clipboard.copy(Clip.Text("phone"))
        phone.sync()
        assertEquals(Capsule.Choice, phone.capsule)
        val choice = phone.engine.ui.value.choice!!
        assertEquals(Clip.Text("desk"), choice.remoteClip)

        runBlocking { phone.engine.chooseRemote() }
        assertEquals(Clip.Text("desk"), phone.clipboard.clip)
        assertTrue(desk.clips().isEmpty())
    }

    @Test
    fun live_clip_while_idle_is_written() {
        phone.node.waitOnline("desk-a")
        desk.waitOnline("zz-phone")
        NativeCore.broadcast(desk.handle, Clip.Text("live"), false)
        phone.node.waitFor(what = "live write") { phone.clipboard.clip == Clip.Text("live") }
        assertEquals("desk-a", phone.applied?.source)
        assertTrue(phone.node.events.any { it is CoreEvent.ClipReceived })
    }
}
