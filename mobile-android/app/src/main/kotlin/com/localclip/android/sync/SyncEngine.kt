package com.localclip.android.sync

import android.util.Log
import com.localclip.android.clip.ClipboardPort
import com.localclip.android.clip.LocalRead
import com.localclip.android.clip.contentHash
import com.localclip.android.core.Clip
import com.localclip.android.core.ClipVersion
import com.localclip.android.core.CoreApi
import com.localclip.android.core.CoreEvent
import com.localclip.android.core.Decision
import com.localclip.android.core.FetchOutcome
import com.localclip.android.core.LocalState
import com.localclip.android.core.PullResult
import com.localclip.android.core.RemoteCandidate
import com.localclip.android.core.SendReport
import com.localclip.android.core.SyncState
import com.localclip.android.core.appliedMetaJson
import com.localclip.android.core.decideInputJson
import com.localclip.android.core.stringListJson
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** What the engine needs from the app around it. */
interface SyncHost {
    val selfId: String
    /** Running node handle, 0 when there is none. */
    fun handle(): Long
    fun isForeground(): Boolean
    fun onWifi(): Boolean
    fun groupId(): String?
    fun knownDevices(): Set<String>
    fun rememberDevices(ids: Collection<String>)
    fun peerName(id: String): String?
    fun syncState(): SyncState
    fun saveSyncState(state: SyncState)
    fun nowMs(): Long
}

/**
 * The foreground sync of plan §5.2–§5.5: one round decides one write; live
 * clips arriving meanwhile are buffered as candidates (§5.3); only what was
 * actually done is recorded.
 *
 * Own-source filter: candidates whose `source` is this phone are dropped
 * before `decide` — the phone can't learn the `source_seq` of its own sends,
 * so `remote_applied` can't cover them, and they are never news to it.
 */
class SyncEngine(
    private val core: CoreApi,
    private val clipboard: ClipboardPort,
    private val host: SyncHost,
    private val io: CoroutineDispatcher,
) {
    private val mutex = Mutex()
    /** A sync or a user action is using the node (it must not be freed). */
    val isBusy: Boolean get() = mutex.isLocked
    private val _ui = MutableStateFlow(SyncUi())
    val ui: StateFlow<SyncUi> = _ui

    private val bufferLock = Any()
    private var syncing = false
    private val buffer = mutableListOf<Live>()

    /** Hash of the last content this engine wrote, when its marker couldn't be read back. */
    @Volatile private var ownWriteHash: String? = null

    private data class Live(val ev: CoreEvent.ClipReceived, val atMs: Long) {
        fun candidate() = RemoteCandidate(ev.from, ev.version, ev.contentHash, atMs)
    }

    /** What step 4 found; `clip` is in hand only for `Changed`. */
    private data class LocalSeen(val state: LocalState, val marker: Long?, val clip: Clip?)

    private sealed class Step {
        data object Done : Step()
        data object Again : Step()
    }

    /**
     * One foreground sync. [deadlineAtMs]: the pull deadline (2.5 s after
     * returning to the foreground). Ignored while one is running.
     */
    suspend fun sync(deadlineAtMs: Long) {
        if (!mutex.tryLock()) return
        try {
            synchronized(bufferLock) { syncing = true }
            setCapsule(Capsule.Syncing)
            for (round in 0 until MAX_ROUNDS) {
                if (round(deadlineAtMs) == Step.Done) return
            }
            setCapsule(Capsule.Idle) // kept changing under us; the next tap tries again
        } finally {
            val left = synchronized(bufferLock) {
                syncing = false
                buffer.toList().also { buffer.clear() }
            }
            // Not chosen this round: listed, not written (§5.3).
            left.filter { !it.ev.sensitive }.forEach { addReceived(it.ev.clip, it.ev.fromName, it.atMs) }
            mutex.unlock()
        }
    }

    private suspend fun round(deadlineAtMs: Long): Step {
        val h = host.handle()
        if (!host.onWifi()) return unavailable(Capsule.Reason.NotOnWifi)
        if (h == 0L) return unavailable(Capsule.Reason.NoPeers)

        val remaining = (deadlineAtMs - host.nowMs()).coerceAtLeast(MIN_PULL_MS).toInt()
        val pull = withContext(io) {
            PullResult.parse(core.foregroundPull(h, stringListJson(host.knownDevices()), remaining))
        }
        host.rememberDevices(pull.online)

        if (!host.isForeground() || !clipboard.hasFocus()) return abandon()
        val group = host.groupId()
        val local = seeLocal(host.syncState())
        val state = host.syncState() // after seeLocal, which may record an own write

        val live = synchronized(bufferLock) { buffer.toList() }
        val remote = pull.candidates.filter { it.version.source != host.selfId }
            .map { RemoteCandidate(it.from, it.version, it.contentHash, it.copiedAtMs) }
        val liveCands = live.filter { !it.ev.sensitive && it.ev.version.source != host.selfId }.map { it.candidate() }
        val names = pull.candidates.associate { it.from to it.fromName } + live.associate { it.ev.from to it.ev.fromName }

        val decision = Decision.parse(
            core.decide(decideInputJson(state, local.state, remote, liveCands, pull.online.size, host.nowMs())),
        ) ?: run {
            Log.w(TAG, "decide failed")
            return unavailable(Capsule.Reason.CannotProvide)
        }

        if (!stillSame(group, local.marker)) return Step.Again
        return execute(decision, state, local, live, names)
    }

    private fun seeLocal(state: SyncState): LocalSeen {
        val marker = clipboard.marker() ?: return LocalSeen(LocalState.Unchanged, null, null)
        if (marker == state.localMarkerHandled) return LocalSeen(LocalState.Unchanged, marker, null)
        return when (val r = clipboard.read()) {
            is LocalRead.Unsupported -> LocalSeen(LocalState.Unsupported(marker), marker, null)
            is LocalRead.Content -> {
                val hash = r.clip.contentHash()
                if (hash == ownWriteHash) {
                    // Our own write whose marker we couldn't read back then.
                    host.saveSyncState(state.copy(localMarkerHandled = marker))
                    LocalSeen(LocalState.Unchanged, marker, null)
                } else {
                    LocalSeen(LocalState.Changed(marker, hash, r.sensitivity, marker), marker, r.clip)
                }
            }
        }
    }

    private suspend fun execute(
        d: Decision,
        state: SyncState,
        local: LocalSeen,
        live: List<Live>,
        names: Map<String, String>,
    ): Step {
        val handled = local.marker?.takeIf { local.state !is LocalState.Unchanged } ?: state.localMarkerHandled
        return when (d) {
            is Decision.UpToDate -> {
                host.saveSyncState(state.copy(localMarkerHandled = handled, remoteApplied = d.adopt ?: state.remoteApplied))
                setCapsule(Capsule.Synced(host.nowMs()))
                Step.Done
            }
            is Decision.NoPeers -> unavailable(Capsule.Reason.NoPeers)
            is Decision.SkipSensitive -> {
                val clip = local.clip ?: return Step.Again
                host.saveSyncState(state.copy(localMarkerHandled = handled))
                _ui.update { it.copy(capsule = Capsule.SkippedSensitive, sensitive = PendingSensitive(clip, local.marker!!)) }
                Step.Done
            }
            is Decision.SendLocal -> {
                val clip = local.clip ?: return Step.Again
                send(clip, state, handled, adopt = null)
            }
            is Decision.ApplyRemote -> {
                val clip = when (val c = contentOf(d.remote, live)) {
                    is Got.Clip -> c.clip
                    Got.Gone -> return Step.Again
                    is Got.Failed -> return unavailable(c.reason)
                }
                if (!stillSame(host.groupId(), local.marker)) return Step.Again
                apply(d.remote, clip, nameOf(d.remote.from, names), state)
            }
            is Decision.AskUser -> {
                val clip = when (val c = contentOf(d.remote, live)) {
                    is Got.Clip -> c.clip
                    Got.Gone -> return Step.Again
                    is Got.Failed -> null
                }
                val marker = local.marker ?: return Step.Again
                _ui.update {
                    it.copy(
                        capsule = Capsule.Choice,
                        choice = PendingChoice(d.remote, nameOf(d.remote.from, names), clip, local.clip, d.localSendable, marker),
                    )
                }
                Step.Done
            }
        }
    }

    /** The user picked the remote clip on the two-way card. */
    suspend fun chooseRemote() = mutex.withLock {
        val c = _ui.value.choice ?: return@withLock
        _ui.update { it.copy(choice = null) }
        if (!clipboard.hasFocus() || !stillSame(host.groupId(), c.marker)) return@withLock setCapsule(Capsule.Idle)
        val clip = c.remoteClip ?: when (val got = fetch(c.remote)) {
            is Got.Clip -> got.clip
            Got.Gone -> return@withLock setCapsule(Capsule.Unavailable(Capsule.Reason.CannotProvide))
            is Got.Failed -> return@withLock setCapsule(Capsule.Unavailable(got.reason))
        }
        apply(c.remote, clip, c.fromName, host.syncState())
        Unit
    }

    /** The user picked the phone's clip: send it if sendable, else keep it. */
    suspend fun chooseLocal() = mutex.withLock {
        val c = _ui.value.choice ?: return@withLock
        _ui.update { it.copy(choice = null) }
        if (!clipboard.hasFocus() || !stillSame(host.groupId(), c.marker)) return@withLock setCapsule(Capsule.Idle)
        val state = host.syncState()
        val clip = c.localClip
        if (c.localSendable && clip != null) {
            send(clip, state, c.marker, adopt = c.remote.version)
        } else {
            host.saveSyncState(state.copy(localMarkerHandled = c.marker, remoteApplied = c.remote.version))
            setCapsule(Capsule.Synced(host.nowMs()))
        }
        Unit
    }

    /** Send button for skipped sensitive content (§5.5). */
    suspend fun sendSensitive() = mutex.withLock {
        val p = _ui.value.sensitive ?: return@withLock
        _ui.update { it.copy(sensitive = null) }
        val h = host.handle()
        if (h == 0L || !clipboard.hasFocus() || !stillSame(host.groupId(), p.marker)) return@withLock setCapsule(Capsule.Idle)
        val report = withContext(io) { SendReport.parse(core.broadcast(h, p.clip, true)) }
        setCapsule(if (report.written >= 1) Capsule.Sent(report.written) else Capsule.Unavailable(Capsule.Reason.SentToNone))
    }

    /** A live `ClipUpdate`: buffered during a sync, else written now (§5.1). */
    suspend fun onLive(ev: CoreEvent.ClipReceived) {
        synchronized(bufferLock) {
            if (syncing) {
                buffer += Live(ev, host.nowMs())
                return
            }
        }
        mutex.withLock {
            val marker = (write(ev.clip, ev.sensitive) ?: return@withLock).marker
            val state = host.syncState()
            if (ev.sensitive) {
                host.saveSyncState(state.copy(localMarkerHandled = marker ?: state.localMarkerHandled))
                return@withLock
            }
            val h = host.handle()
            if (h != 0L) core.setLatestApplied(h, appliedMetaJson(ev.version, 0))
            host.saveSyncState(state.copy(localMarkerHandled = marker ?: state.localMarkerHandled, remoteApplied = ev.version))
            addReceived(ev.clip, ev.fromName, host.nowMs())
            setCapsule(Capsule.Received(ev.fromName))
        }
    }

    /** Leaving the foreground: drop what lives in memory only (§5.5). */
    fun onBackground() {
        synchronized(bufferLock) { buffer.clear() }
        _ui.update { it.copy(choice = null, sensitive = null, capsule = Capsule.Idle) }
    }

    /**
     * Copy button on a recent card: write [clip] again as the app's own write,
     * so the next sync doesn't take it for a new local copy and send it back.
     */
    suspend fun copyAgain(clip: Clip, sensitive: Boolean = false) = mutex.withLock {
        val w = write(clip, sensitive) ?: return@withLock
        w.marker?.let { host.saveSyncState(host.syncState().copy(localMarkerHandled = it)) }
    }

    /** New or joined group: nothing pending carries over. */
    fun reset() {
        onBackground()
        ownWriteHash = null
        _ui.update { SyncUi() }
    }

    private suspend fun send(clip: Clip, state: SyncState, marker: Long, adopt: ClipVersion?): Step {
        val h = host.handle()
        if (h == 0L) return unavailable(Capsule.Reason.NoPeers)
        val report = withContext(io) { SendReport.parse(core.broadcast(h, clip, false)) }
        if (report.error == "too_large") {
            host.saveSyncState(state.copy(localMarkerHandled = marker))
            return unavailable(Capsule.Reason.TooLarge)
        }
        if (report.error == null) core.setLatestLocal(h, clip)
        if (report.written < 1) return unavailable(Capsule.Reason.SentToNone)
        host.saveSyncState(state.copy(localMarkerHandled = marker, remoteApplied = adopt ?: state.remoteApplied))
        _ui.update {
            it.copy(
                capsule = Capsule.Sent(report.written),
                sent = (listOf(RecentItem(clip, "", host.nowMs(), report.written)) + it.sent).take(RECENT_MAX),
            )
        }
        return Step.Done
    }

    private suspend fun apply(rc: RemoteCandidate, clip: Clip, fromName: String, state: SyncState): Step {
        val marker = (write(clip, false) ?: return unavailable(Capsule.Reason.CannotProvide)).marker
        val h = host.handle()
        val age = rc.copiedAtMs?.let { host.nowMs() - it } ?: 0
        if (h != 0L) core.setLatestApplied(h, appliedMetaJson(rc.version, age))
        host.saveSyncState(state.copy(localMarkerHandled = marker ?: state.localMarkerHandled, remoteApplied = rc.version))
        addReceived(clip, fromName, host.nowMs())
        setCapsule(Capsule.Received(fromName))
        return Step.Done
    }

    /** A write that went through; [marker] is `null` when it couldn't be read back. */
    private class Written(val marker: Long?)

    /** `null`: the write failed. */
    private fun write(clip: Clip, sensitive: Boolean): Written? = try {
        val m = clipboard.write(clip, sensitive)
        ownWriteHash = if (m == null) clip.contentHash() else null
        Written(m)
    } catch (e: Exception) {
        Log.w(TAG, "clipboard write failed: ${e.javaClass.simpleName}")
        null
    }

    private sealed class Got {
        data class Clip(val clip: com.localclip.android.core.Clip) : Got()
        data object Gone : Got()
        data class Failed(val reason: Capsule.Reason) : Got()
    }

    private suspend fun contentOf(rc: RemoteCandidate, live: List<Live>): Got =
        live.firstOrNull { it.ev.version == rc.version }?.let { Got.Clip(it.ev.clip) } ?: fetch(rc)

    private suspend fun fetch(rc: RemoteCandidate): Got {
        val h = host.handle()
        if (h == 0L) return Got.Failed(Capsule.Reason.CannotProvide)
        val json = withContext(io) { core.fetchLatest(h, rc.from, rc.version.source, rc.version.sourceSeq, FETCH_TIMEOUT_MS) }
        return when (val r = FetchOutcome.parse(json)) {
            is FetchOutcome.Ok -> Got.Clip(r.clip)
            FetchOutcome.Gone -> Got.Gone
            FetchOutcome.TooLarge -> Got.Failed(Capsule.Reason.TooLarge)
            FetchOutcome.Unavailable -> Got.Failed(Capsule.Reason.CannotProvide)
        }
    }

    /** Step 6: still in the foreground, same group, same local marker. */
    private fun stillSame(group: String?, marker: Long?): Boolean =
        host.isForeground() && host.groupId() == group && group != null && clipboard.marker() == marker

    private fun nameOf(id: String, names: Map<String, String>) = names[id]?.takeIf { it.isNotEmpty() } ?: host.peerName(id) ?: id

    private fun addReceived(clip: Clip, from: String, at: Long) =
        _ui.update { it.copy(received = (listOf(RecentItem(clip, from, at)) + it.received).take(RECENT_MAX)) }

    private fun setCapsule(c: Capsule) = _ui.update { it.copy(capsule = c) }

    private fun unavailable(r: Capsule.Reason): Step {
        setCapsule(Capsule.Unavailable(r))
        return Step.Done
    }

    /** Lost focus or left the foreground: give up; the next focus starts again. */
    private fun abandon(): Step {
        setCapsule(Capsule.Idle)
        return Step.Done
    }

    companion object {
        private const val TAG = "LocalClip"
        const val PULL_DEADLINE_MS = 2_500L
        const val MAX_ROUNDS = 3
        const val MIN_PULL_MS = 300L
        const val FETCH_TIMEOUT_MS = 5_000
        const val RECENT_MAX = 5
    }
}
