package com.localclip.android.store

import com.localclip.android.core.SyncState
import com.localclip.android.core.WireJson
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import java.io.File
import java.io.FileOutputStream

/**
 * `filesDir/state.json` (plan §7.2, fields as iOS §6.5). No group code, no
 * fingerprint, no clipboard content or hashes of sensitive content.
 */
@Serializable
data class AppState(
    @SerialName("device_id") val deviceId: String,
    @SerialName("device_name") val deviceName: String,
    @SerialName("group_id") val groupId: String? = null,
    @SerialName("known_devices") val knownDevices: List<String> = emptyList(),
    @SerialName("sync_state") val syncState: SyncState = SyncState(),
    val blocked: List<String> = emptyList(),
)

class StateStore(private val file: File) {
    /** `null` when missing or unreadable (the caller starts fresh). */
    fun load(): AppState? = runCatching {
        if (!file.exists()) null else WireJson.decodeFromString(AppState.serializer(), file.readText())
    }.getOrNull()

    /** Atomic: write a temp file, sync it, rename over the old one. */
    fun save(state: AppState) {
        val tmp = File(file.parentFile, "${file.name}.tmp")
        FileOutputStream(tmp).use { out ->
            out.write(WireJson.encodeToString(AppState.serializer(), state).toByteArray(Charsets.UTF_8))
            out.fd.sync()
        }
        if (!tmp.renameTo(file)) {
            tmp.delete()
            error("state.json rename failed")
        }
    }
}
