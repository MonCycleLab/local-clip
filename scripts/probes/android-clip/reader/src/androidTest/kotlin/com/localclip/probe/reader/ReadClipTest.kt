package com.localclip.probe.reader

import android.content.ClipboardManager
import android.content.Context
import android.graphics.BitmapFactory
import android.graphics.Color
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Runs after WriteClipTest in another app (another UID, writer process not
 * running): the clip's FileProvider URI must open and decode to the probe
 * image.
 */
@RunWith(AndroidJUnit4::class)
class ReadClipTest {
    @Test
    fun readImageClipFromOtherApp() {
        ActivityScenario.launch(ReaderActivity::class.java).use { scenario ->
            // Wait for window focus (clipboard reads need it on Android 10+).
            val end = System.currentTimeMillis() + 10_000
            var focused = false
            while (!focused && System.currentTimeMillis() < end) {
                scenario.onActivity { focused = it.hasWindowFocus() }
                if (!focused) Thread.sleep(100)
            }
            assertTrue("reader never got window focus", focused)
            scenario.onActivity { act ->
                val cm = act.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                val desc = cm.primaryClipDescription
                assertNotNull("no clip description", desc)
                println("PROBE reader_description mime=${desc!!.getMimeType(0)} timestamp_set=${desc.timestamp > 0}")
                val clip = cm.primaryClip
                assertNotNull("primaryClip is null (no focus or no clip)", clip)
                val uri = clip!!.getItemAt(0).uri
                assertNotNull("clip item has no URI", uri)
                assertEquals("com.localclip.probe.writer.files", uri!!.authority)
                val bmp = act.contentResolver.openInputStream(uri)!!.use { BitmapFactory.decodeStream(it) }
                assertNotNull("could not decode the PNG", bmp)
                assertEquals(64, bmp.width)
                assertEquals(48, bmp.height)
                assertEquals(Color.RED, bmp.getPixel(5, 5))
                assertEquals(Color.BLUE, bmp.getPixel(60, 40))
                println("PROBE reader_decoded ok ${bmp.width}x${bmp.height}")
            }
        }
    }
}
