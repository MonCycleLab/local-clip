package com.localclip.android.clip

import com.localclip.android.core.Clip
import com.localclip.android.core.Sensitivity
import java.security.MessageDigest

/**
 * The system clipboard as the sync engine sees it (plan §7.3). The app uses
 * [AndroidClipboard]; tests inject a fake so they never touch the real one.
 */
interface ClipboardPort {
    /** Android 10+: only the focused app may read the clipboard. */
    fun hasFocus(): Boolean

    /** Description timestamp of the current clip; `null` when empty or unreadable. */
    fun marker(): Long?

    /** Reads the content (shows Android 12+'s paste notice, so only on a marker change). */
    fun read(): LocalRead

    /**
     * Writes [clip], with the sensitive flag when [sensitive]. Returns the new
     * marker, or `null` if it can't be read back right now. Throws on failure.
     */
    fun write(clip: Clip, sensitive: Boolean): Long?
}

sealed class LocalRead {
    data class Content(val clip: Clip, val sensitivity: Sensitivity) : LocalRead()
    /** Empty, or a format LocalClip doesn't sync. */
    data object Unsupported : LocalRead()
}

/** Hex SHA-256 of the payload bytes, as the core's `content_hash`. */
fun Clip.contentHash(): String {
    val bytes = when (this) {
        is Clip.Text -> text.toByteArray(Charsets.UTF_8)
        is Clip.Image -> png
    }
    return MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
