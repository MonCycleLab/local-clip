package com.localclip.android.sync

import com.localclip.android.core.Clip
import com.localclip.android.core.RemoteCandidate

/** Capsule states (plan §5.6). */
sealed class Capsule {
    /** Before the first sync of this foreground session. */
    data object Idle : Capsule()
    data class Synced(val atMs: Long) : Capsule()
    data object Syncing : Capsule()
    data class Sent(val count: Int) : Capsule()
    data class Received(val fromName: String) : Capsule()
    data object Choice : Capsule()
    data object SkippedSensitive : Capsule()
    data class Unavailable(val reason: Reason) : Capsule()

    enum class Reason { NoPeers, NotOnWifi, SentToNone, TooLarge, CannotProvide }
}

/** The two-way card of an `AskUser` decision. */
data class PendingChoice(
    val remote: RemoteCandidate,
    val fromName: String,
    /** `null` when the preview fetch failed; fetched again on choosing it. */
    val remoteClip: Clip?,
    val localClip: Clip?,
    val localSendable: Boolean,
    val marker: Long,
)

/** Sensitive local content waiting for the Send button (memory only). */
data class PendingSensitive(val clip: Clip, val marker: Long)

/** "Recently received / sent" cards; memory only (plan §5.6). */
data class RecentItem(val clip: Clip, val device: String, val atMs: Long, val sentTo: Int = 0)

data class SyncUi(
    val capsule: Capsule = Capsule.Idle,
    val choice: PendingChoice? = null,
    val sensitive: PendingSensitive? = null,
    val received: List<RecentItem> = emptyList(),
    val sent: List<RecentItem> = emptyList(),
)
