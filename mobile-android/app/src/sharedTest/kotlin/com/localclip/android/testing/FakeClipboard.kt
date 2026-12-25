package com.localclip.android.testing

import com.localclip.android.clip.ClipboardPort
import com.localclip.android.clip.LocalRead
import com.localclip.android.core.Clip
import com.localclip.android.core.Sensitivity

/** In-memory clipboard: tests never touch the real one (plan §10.2). */
class FakeClipboard(var now: () -> Long = { System.currentTimeMillis() }) : ClipboardPort {
    var focus = true
    var clip: Clip? = null
    var sensitivity = Sensitivity.NotSensitive
    var markerValue: Long? = null
    /** Simulates a write whose marker can't be read back. */
    var hideMarkerOnWrite = false
    var reads = 0
    val writes = mutableListOf<Pair<Clip, Boolean>>()

    /** Another app copies [c]. */
    fun copy(c: Clip, s: Sensitivity = Sensitivity.NotSensitive, at: Long = now()) {
        clip = c
        sensitivity = s
        markerValue = at
    }

    override fun hasFocus() = focus
    override fun marker(): Long? = if (focus) markerValue else null

    override fun read(): LocalRead {
        reads++
        val c = clip ?: return LocalRead.Unsupported
        return LocalRead.Content(c, sensitivity)
    }

    override fun write(clip: Clip, sensitive: Boolean): Long? {
        writes += clip to sensitive
        this.clip = clip
        sensitivity = if (sensitive) Sensitivity.Sensitive else Sensitivity.NotSensitive
        markerValue = maxOf(now(), (markerValue ?: 0) + 1)
        return if (hideMarkerOnWrite) null else marker()
    }
}
