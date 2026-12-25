package com.localclip.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.localclip.android.core.Clip
import com.localclip.android.sync.Capsule
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Cross-process check against a CLI on the host (plan §10.2), reached at
 * the emulator's host alias. Args from scripts/run_android_tests.sh:
 * `cliPeer` (host:port), `cliCode`. The CLI has "cli-preset" as its current
 * clip; the script checks afterwards that the CLI got "phone-to-cli".
 */
@RunWith(AndroidJUnit4::class)
class CliPeerTest {
    @Test
    fun pulls_from_and_sends_to_the_host_cli() {
        val args = InstrumentationRegistry.getArguments()
        val peer = args.getString("cliPeer")
        val code = args.getString("cliCode")
        assumeTrue("no host CLI given", peer != null && code != null)

        val phone = PhoneUnderTest(code!!, id = "android-test")
        try {
            assertEquals(true, NativeBridge.nativeAddTestPeer(phone.node.handle, peer!!))
            phone.sync()
            assertEquals(Capsule.Received("host-cli"), phone.capsule)
            assertEquals(Clip.Text("cli-preset"), phone.clipboard.clip)

            // Strictly after the write above: the same millisecond would read as "unchanged".
            val after = maxOf(System.currentTimeMillis(), (phone.clipboard.markerValue ?: 0) + 1)
            phone.clipboard.copy(Clip.Text("phone-to-cli"), at = after)
            phone.sync()
            assertEquals(Capsule.Sent(1), phone.capsule)
            Thread.sleep(1_000) // let the CLI print it before the node goes
        } finally {
            phone.node.close()
        }
    }
}
