package com.localclip.android.ui

import com.localclip.android.core.Clip
import org.junit.Assert.assertEquals
import org.junit.Test

class FormatTest {
    @Test
    fun relativeTimes() {
        val now = 10_000_000_000L
        assertEquals("Just now", relativeTime(now - 59_000, now))
        assertEquals("Just now", relativeTime(now + 5_000, now))
        assertEquals("2 min ago", relativeTime(now - 120_000, now))
        assertEquals("1 h ago", relativeTime(now - 3_600_000, now))
        assertEquals("Yesterday", relativeTime(now - 90_000_000, now))
        assertEquals("3 d ago", relativeTime(now - 3 * 86_400_000L, now))
    }

    @Test
    fun codeDevicesAndPreview() {
        assertEquals("427 315", formatCode("427315"))
        assertEquals("1 device", devices(1))
        assertEquals("0 devices", devices(0))
        assertEquals("a b", preview(Clip.Text("  a\n\n b ")))
    }
}
