package com.localclip.android.core

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Base64

/** The bridge JSON shapes (plan §4.7) as the core emits them. */
class WireTest {
    @Test
    fun pull_result() {
        val r = PullResult.parse(
            """{"online":[{"device_id":"a","device_name":"A","online":true,"platform":"windows"}],
               "candidates":[{"from":"a","from_name":"A","source":"b","source_seq":9,"source_instance":"i","content_hash":"h",
               "kind":"image","bytes":10,"age_ms":null,"fetchable":false,"copied_at_ms":null,"rtt_ms":3}],
               "without_latest":1,"missing_known":["c"]}""",
        )
        assertEquals(listOf("a"), r.online)
        val c = r.candidates.single()
        assertEquals(ClipVersion("b", "i", 9), c.version)
        assertNull(c.copiedAtMs)
        assertEquals(false, c.fetchable)
        assertEquals(PullResult(emptyList(), emptyList()), PullResult.parse("garbage"))
    }

    @Test
    fun fetch_results() {
        val png = byteArrayOf(1, 2, 3)
        val ok = FetchOutcome.parse(
            """{"result":"ok","payload":{"kind":"image","format":"png","width":2,"height":3,"data":"${Base64.getEncoder().encodeToString(png)}"}}""",
        ) as FetchOutcome.Ok
        val img = ok.clip as Clip.Image
        assertArrayEquals(png, img.png)
        assertEquals(2, img.width)
        assertEquals(FetchOutcome.Gone, FetchOutcome.parse("""{"result":"gone"}"""))
        assertEquals(FetchOutcome.TooLarge, FetchOutcome.parse("""{"result":"too_large"}"""))
        for (r in listOf("unavailable", "timeout", "not_connected")) {
            assertEquals(FetchOutcome.Unavailable, FetchOutcome.parse("""{"result":"$r"}"""))
        }
    }

    @Test
    fun decisions() {
        val rc = """{"from":"a","version":{"source":"a","source_instance":"","source_seq":1},"content_hash":"h"}"""
        assertEquals(Decision.UpToDate(null), Decision.parse("""{"decision":"up_to_date","adopt":null}"""))
        assertEquals(Decision.UpToDate(ClipVersion("a", "", 1)), Decision.parse("""{"decision":"up_to_date","adopt":{"source":"a","source_seq":1}}"""))
        assertEquals(Decision.ApplyRemote(RemoteCandidate("a", ClipVersion("a", "", 1), "h")), Decision.parse("""{"decision":"apply_remote","remote":$rc}"""))
        assertTrue(Decision.parse("""{"decision":"ask_user","remote":$rc,"local_sendable":false}""") is Decision.AskUser)
        assertEquals(Decision.NoPeers, Decision.parse("""{"decision":"no_peers"}"""))
        assertNull(Decision.parse("""{"error":"input","detail":"x"}"""))
    }

    @Test
    fun send_report_and_error() {
        assertEquals(SendReport(2), SendReport.parse("""{"written":2,"queued_only":0,"failed":1,"skipped_no_cap":0}"""))
        assertEquals("too_large", SendReport.parse("""{"error":"too_large","bytes":1,"limit":0}""").error)
    }

    @Test
    fun events() {
        val e = CoreEvent.parse(
            """{"type":"clip_received_text","from":"a","from_name":"A","timestamp_ms":1,"seq":5,"content_hash":"h","source_instance":"i","sensitive":true,"text":"t"}""",
        ) as CoreEvent.ClipReceived
        assertEquals(ClipVersion("a", "i", 5), e.version)
        assertEquals(true, e.sensitive)
        assertEquals(Clip.Text("t"), e.clip)
        assertEquals(CoreEvent.PeerOffline("a"), CoreEvent.parse("""{"type":"peer_offline","device_id":"a"}"""))
        assertNull(CoreEvent.parse("""{"type":"discovery_denied"}"""))
    }

    @Test
    fun decide_input_shape() {
        val json = decideInputJson(
            SyncState(3, null, 2),
            LocalState.Changed(4, "h", Sensitivity.Unknown, 4),
            listOf(RemoteCandidate("a", ClipVersion("a", "i", 1), "x", 7)),
            emptyList(), 1, 99,
        )
        val o = WireJson.parseToJsonElement(json).toString()
        assertTrue(o.contains("\"local_marker_handled\":3"))
        assertTrue(o.contains("\"joined_marker\":2"))
        assertTrue(o.contains("\"state\":\"changed\""))
        assertTrue(o.contains("\"sensitivity\":\"unknown\""))
        assertTrue(o.contains("\"online_peers\":1"))
    }
}
