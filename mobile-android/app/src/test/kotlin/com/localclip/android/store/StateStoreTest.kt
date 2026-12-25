package com.localclip.android.store

import com.localclip.android.core.ClipVersion
import com.localclip.android.core.SyncState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class StateStoreTest {
    @get:Rule val tmp = TemporaryFolder()

    @Test
    fun round_trip_and_no_temp_file_left() {
        val file = File(tmp.root, "state.json")
        val store = StateStore(file)
        assertNull(store.load())
        val s = AppState(
            deviceId = "d", deviceName = "Phone", groupId = "g",
            knownDevices = listOf("a", "b"),
            syncState = SyncState(42, ClipVersion("a", "i", 3), 40),
            blocked = listOf("x"),
        )
        store.save(s)
        assertEquals(s, store.load())
        assertFalse(File(tmp.root, "state.json.tmp").exists())

        store.save(s.copy(knownDevices = emptyList()))
        assertEquals(emptyList<String>(), store.load()!!.knownDevices)
    }

    @Test
    fun fields_match_the_plan_and_hold_no_code() {
        val file = File(tmp.root, "state.json")
        StateStore(file).save(AppState(deviceId = "d", deviceName = "n", groupId = "g", syncState = SyncState(1, null, 1)))
        val text = file.readText()
        for (k in listOf("device_id", "device_name", "group_id", "known_devices", "sync_state", "local_marker_handled", "joined_marker", "blocked")) {
            assertTrue("missing $k in $text", text.contains("\"$k\""))
        }
        assertFalse(text.contains("code"))
    }

    @Test
    fun corrupt_file_reads_as_missing() {
        val file = File(tmp.root, "state.json").apply { writeText("{not json") }
        assertNull(StateStore(file).load())
    }

    @Test
    fun secret_to_string_hides_the_code() {
        assertFalse(GroupSecret(code = "123456", groupId = "g").toString().contains("123456"))
    }
}
