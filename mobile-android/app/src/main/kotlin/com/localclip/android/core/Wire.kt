package com.localclip.android.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import java.util.Base64

/** JSON shapes of the core's bridge (v0.5.0 plan §4.5, §4.7). */
val WireJson = Json { ignoreUnknownKeys = true; explicitNulls = false; encodeDefaults = true }

@Serializable
data class ClipVersion(
    val source: String,
    @SerialName("source_instance") val sourceInstance: String = "",
    @SerialName("source_seq") val sourceSeq: Long,
)

/** Persisted per group (plan §4.5 `SyncState`). */
@Serializable
data class SyncState(
    @SerialName("local_marker_handled") val localMarkerHandled: Long = 0,
    @SerialName("remote_applied") val remoteApplied: ClipVersion? = null,
    @SerialName("joined_marker") val joinedMarker: Long? = null,
)

@Serializable
data class RemoteCandidate(
    val from: String,
    val version: ClipVersion,
    @SerialName("content_hash") val contentHash: String,
    @SerialName("copied_at_ms") val copiedAtMs: Long? = null,
)

enum class Sensitivity(val wire: String) {
    Sensitive("sensitive"),
    NotSensitive("not_sensitive"),
    Unknown("unknown");

    val sendable get() = this == NotSensitive
}

/** `Local` of `DecideInput`. */
sealed class LocalState {
    data object Unchanged : LocalState()
    data class Changed(val marker: Long, val hash: String, val sensitivity: Sensitivity, val copiedAtMs: Long?) : LocalState()
    data class Unsupported(val marker: Long) : LocalState()

    fun toJson(): JsonObject = when (this) {
        Unchanged -> buildJsonObject { put("state", "unchanged") }
        is Changed -> buildJsonObject {
            put("state", "changed")
            put("version_hint", marker)
            put("hash", hash)
            put("sensitivity", sensitivity.wire)
            copiedAtMs?.let { put("copied_at_ms", it) }
        }
        is Unsupported -> buildJsonObject {
            put("state", "unsupported")
            put("marker", marker)
        }
    }
}

fun decideInputJson(
    state: SyncState,
    local: LocalState,
    remote: List<RemoteCandidate>,
    live: List<RemoteCandidate>,
    onlinePeers: Int,
    nowMs: Long,
): String = JsonObject(
    mapOf(
        "state" to WireJson.encodeToJsonElement(state),
        "local" to local.toJson(),
        "remote" to WireJson.encodeToJsonElement(remote),
        "live" to WireJson.encodeToJsonElement(live),
        "online_peers" to JsonPrimitive(onlinePeers),
        "now_ms" to JsonPrimitive(nowMs),
    ),
).toString()

sealed class Decision {
    data class UpToDate(val adopt: ClipVersion?) : Decision()
    data class ApplyRemote(val remote: RemoteCandidate) : Decision()
    data object SendLocal : Decision()
    data object SkipSensitive : Decision()
    data class AskUser(val remote: RemoteCandidate, val localSendable: Boolean) : Decision()
    data object NoPeers : Decision()

    companion object {
        /** `null` for an error or an unknown decision. */
        fun parse(json: String): Decision? = runCatching {
            val o = WireJson.parseToJsonElement(json).jsonObject
            fun cand() = WireJson.decodeFromJsonElement<RemoteCandidate>(o.getValue("remote"))
            when (o.str("decision")) {
                "up_to_date" -> UpToDate(o["adopt"]?.takeIf { it !is JsonNull }?.let { WireJson.decodeFromJsonElement<ClipVersion>(it) })
                "apply_remote" -> ApplyRemote(cand())
                "send_local" -> SendLocal
                "skip_sensitive" -> SkipSensitive
                "ask_user" -> AskUser(cand(), o.bool("local_sendable") ?: false)
                "no_peers" -> NoPeers
                else -> null
            }
        }.getOrNull()
    }
}

/** One answer of a foreground pull (metadata only). */
data class PullCandidate(
    val from: String,
    val fromName: String,
    val version: ClipVersion,
    val contentHash: String,
    val kind: String,
    val fetchable: Boolean,
    val copiedAtMs: Long?,
)

data class PullResult(val online: List<String>, val candidates: List<PullCandidate>) {
    companion object {
        fun parse(json: String): PullResult = runCatching {
            val o = WireJson.parseToJsonElement(json).jsonObject
            val online = o["online"]?.jsonArray.orEmpty().mapNotNull { it.jsonObject.str("device_id") }
            val cands = o["candidates"]?.jsonArray.orEmpty().map { e ->
                val c = e.jsonObject
                PullCandidate(
                    from = c.str("from") ?: "",
                    fromName = c.str("from_name") ?: "",
                    version = ClipVersion(c.str("source") ?: "", c.str("source_instance") ?: "", c.long("source_seq") ?: 0),
                    contentHash = c.str("content_hash") ?: "",
                    kind = c.str("kind") ?: "",
                    fetchable = c.bool("fetchable") ?: false,
                    copiedAtMs = c.long("copied_at_ms"),
                )
            }
            PullResult(online, cands)
        }.getOrDefault(PullResult(emptyList(), emptyList()))
    }
}

sealed class FetchOutcome {
    data class Ok(val clip: Clip) : FetchOutcome()
    data object Gone : FetchOutcome()
    data object TooLarge : FetchOutcome()
    /** unavailable, timeout, not_connected, or anything unexpected. */
    data object Unavailable : FetchOutcome()

    companion object {
        fun parse(json: String): FetchOutcome = runCatching {
            val o = WireJson.parseToJsonElement(json).jsonObject
            when (o.str("result")) {
                "ok" -> o["payload"]?.jsonObject?.let(::clipOf)?.let { Ok(it) } ?: Unavailable
                "gone" -> Gone
                "too_large" -> TooLarge
                else -> Unavailable
            }
        }.getOrDefault(Unavailable)
    }
}

/** A `ClipPayload` JSON (`kind` text / image with base64 `data`). */
fun clipOf(p: JsonObject): Clip? = when (p.str("kind")) {
    "text" -> p.str("text")?.let { Clip.Text(it) }
    "image" -> p.str("data")?.let { Clip.Image(Base64.getDecoder().decode(it), p.int("width") ?: 0, p.int("height") ?: 0) }
    else -> null
}

/** `SendReport`, or `written = 0` with `error` set. */
data class SendReport(val written: Int, val error: String? = null) {
    companion object {
        fun parse(json: String): SendReport = runCatching {
            val o = WireJson.parseToJsonElement(json).jsonObject
            SendReport(o.int("written") ?: 0, o.str("error"))
        }.getOrDefault(SendReport(0, "invalid"))
    }
}

/** Node events the app handles (`embed::event_to_json`). */
sealed class CoreEvent {
    data class PeerOnline(val deviceId: String, val name: String, val platform: String) : CoreEvent()
    data class PeerOffline(val deviceId: String) : CoreEvent()
    data class PeerIncompatible(val deviceId: String?, val name: String?) : CoreEvent()
    data class PeerIncompatibleGone(val deviceId: String) : CoreEvent()
    data class ClipReceived(
        val from: String,
        val fromName: String,
        val version: ClipVersion,
        val contentHash: String,
        val clip: Clip,
        val sensitive: Boolean,
    ) : CoreEvent()

    companion object {
        fun parse(json: String): CoreEvent? = runCatching {
            val o = WireJson.parseToJsonElement(json).jsonObject
            fun received(clip: Clip): ClipReceived {
                val from = o.str("from") ?: ""
                return ClipReceived(
                    from = from,
                    fromName = o.str("from_name") ?: "",
                    version = ClipVersion(from, o.str("source_instance") ?: "", o.long("seq") ?: 0),
                    contentHash = o.str("content_hash") ?: "",
                    clip = clip,
                    sensitive = o.bool("sensitive") ?: false,
                )
            }
            when (o.str("type")) {
                "peer_online" -> PeerOnline(o.str("device_id") ?: "", o.str("device_name") ?: "", o.str("platform") ?: "")
                "peer_offline" -> PeerOffline(o.str("device_id") ?: "")
                "peer_incompatible" -> PeerIncompatible(o.str("device_id"), o.str("device_name"))
                "peer_incompatible_gone" -> PeerIncompatibleGone(o.str("device_id") ?: "")
                "clip_received_text" -> received(Clip.Text(o.str("text") ?: return@runCatching null))
                "clip_received_image" -> received(
                    Clip.Image(Base64.getDecoder().decode(o.str("data_b64") ?: ""), o.int("width") ?: 0, o.int("height") ?: 0),
                )
                else -> null
            }
        }.getOrNull()
    }
}

/** `AppliedMeta` for `set_latest_applied`. */
fun appliedMetaJson(v: ClipVersion, ageMs: Long): String = buildJsonObject {
    put("source", v.source)
    put("source_instance", v.sourceInstance)
    put("source_seq", v.sourceSeq)
    put("age_ms", ageMs.coerceAtLeast(0))
}.toString()

fun stringListJson(items: Collection<String>): String = JsonArray(items.map { JsonPrimitive(it) }).toString()

private fun JsonObject.prim(k: String): JsonPrimitive? = (this[k] as? JsonPrimitive)?.takeIf { it !is JsonNull }
internal fun JsonObject.str(k: String): String? = prim(k)?.contentOrNull
internal fun JsonObject.long(k: String): Long? = prim(k)?.longOrNull
internal fun JsonObject.int(k: String): Int? = prim(k)?.intOrNull
internal fun JsonObject.bool(k: String): Boolean? = prim(k)?.booleanOrNull

@Suppress("unused")
private fun JsonElement.ignored() = Unit
