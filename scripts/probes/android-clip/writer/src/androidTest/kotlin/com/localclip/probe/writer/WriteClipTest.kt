package com.localclip.probe.writer

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import androidx.core.content.FileProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Writes the probe PNG as `cacheDir/clips/<name>.png` via FileProvider. */
@RunWith(AndroidJUnit4::class)
class WriteClipTest {
    @Test
    fun writeImageClip() {
        val instr = InstrumentationRegistry.getInstrumentation()
        val ctx = instr.targetContext
        val dir = File(ctx.cacheDir, "clips").apply { mkdirs() }
        val file = File(dir, "t0-probe.png")
        file.outputStream().use { ProbeImage.bitmap().compress(Bitmap.CompressFormat.PNG, 100, it) }
        val uri = FileProvider.getUriForFile(ctx, "com.localclip.probe.writer.files", file)
        val clip = ClipData.newUri(ctx.contentResolver, "LocalClip image", uri)
        assertEquals("image/png", clip.description.getMimeType(0))
        instr.runOnMainSync {
            val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            cm.setPrimaryClip(clip)
            val ts = cm.primaryClipDescription?.timestamp ?: 0L
            assertTrue("description timestamp missing", ts > 0)
            println("PROBE writer_set_clip ok mime=${clip.description.getMimeType(0)} bytes=${file.length()}")
        }
    }
}
