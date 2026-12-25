package com.localclip.android

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.localclip.android.core.Clip
import com.localclip.android.core.ClipVersion
import com.localclip.android.core.RemoteCandidate
import com.localclip.android.sync.Capsule
import com.localclip.android.sync.PendingChoice
import com.localclip.android.sync.PendingSensitive
import com.localclip.android.sync.RecentItem
import com.localclip.android.sync.SyncUi
import com.localclip.android.ui.AppActions
import com.localclip.android.ui.AppContent
import com.localclip.android.ui.theme.LocalClipTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * T7 on the emulator: the designed screens driven by fixed state and a
 * recording [AppActions]; no node, no clipboard.
 */
@RunWith(AndroidJUnit4::class)
class AppScreenTest {
    @get:Rule val rule = createComposeRule()

    private val calls = mutableListOf<String>()
    private val actions = object : AppActions {
        override fun syncNow() { calls += "sync" }
        override fun chooseRemote() { calls += "remote" }
        override fun chooseLocal() { calls += "local" }
        override fun sendSensitive() { calls += "sendSensitive" }
        override fun copyAgain(clip: Clip) { calls += "copy" }
        override fun copyGroupCode() { calls += "copyCode" }
        override fun createGroup() { calls += "create" }
        override fun joinGroup(code: String): Boolean { calls += "join:$code"; return true }
        override fun block(deviceId: String) { calls += "block:$deviceId" }
        override fun rename(name: String) { calls += "rename:$name" }
    }

    private val peers = listOf(
        AppUi.Peer("mac-1", "MacBook Pro", "macos"),
        AppUi.Peer("win-1", "Studio PC", "windows"),
    )
    private val grouped = AppUi(deviceName = "Pixel", groupCode = "427315", peers = peers)

    private var app by mutableStateOf(AppUi())
    private var sync by mutableStateOf(SyncUi())

    private fun show(a: AppUi, s: SyncUi = SyncUi()) {
        app = a
        sync = s
        rule.setContent { LocalClipTheme(dark = false) { AppContent(app, sync, actions) } }
    }

    @Test
    fun firstLaunchJoinsOnTheSixthDigit() {
        show(AppUi(deviceName = "Pixel"))
        rule.onNodeWithText("Start a group").assertIsDisplayed()
        rule.onNodeWithTag("code-input").performTextInput("427315")
        assertEquals(listOf("join:427315"), calls)
    }

    @Test
    fun firstLaunchNewGroup() {
        show(AppUi(deviceName = "Pixel"))
        rule.onNodeWithTag("new-group").performClick()
        assertEquals(listOf("create"), calls)
    }

    @Test
    fun lostSecretSaysSo() {
        show(AppUi(deviceName = "Pixel", secretLost = true))
        rule.onNodeWithText("The saved group can't be read. Join again or start a new group.").assertIsDisplayed()
    }

    @Test
    fun mainShowsConnectionCardsAndCapsule() {
        val now = System.currentTimeMillis()
        show(
            grouped,
            SyncUi(
                capsule = Capsule.Synced(now),
                received = listOf(RecentItem(Clip.Text("Meeting moved to 3:30"), "Studio PC", now)),
                sent = listOf(RecentItem(Clip.Text("Ship on Friday"), "", now - 120_000, sentTo = 2)),
            ),
        )
        rule.onNodeWithText("2 devices connected").assertIsDisplayed()
        rule.onNodeWithText("Meeting moved to 3:30").assertIsDisplayed()
        rule.onNodeWithText("From Studio PC").assertIsDisplayed()
        rule.onNodeWithText("On clipboard").assertIsDisplayed()
        rule.onNodeWithText("Sent to 2 devices").assertIsDisplayed()
        rule.onNodeWithText("2 min ago").assertIsDisplayed()
        rule.onNodeWithText("Synced").assertIsDisplayed()
        rule.onNodeWithTag("capsule").performClick()
        rule.onNode(clickLabel("Copy")).performClick()
        assertEquals(listOf("sync", "copy"), calls)
    }

    @Test
    fun receivedSettlesToSynced() {
        show(grouped, SyncUi(capsule = Capsule.Received("Studio PC")))
        rule.onNodeWithText("Received from Studio PC").assertIsDisplayed()
        rule.mainClock.advanceTimeBy(3_500)
        rule.onNodeWithText("Synced").assertIsDisplayed()
    }

    @Test
    fun capsuleTexts() {
        val cases = listOf(
            Capsule.Syncing to "Syncing…",
            Capsule.Sent(1) to "Sent to 1 device",
            Capsule.Idle to "Tap to sync",
            Capsule.Unavailable(Capsule.Reason.NoPeers) to "No devices online",
            Capsule.Unavailable(Capsule.Reason.NotOnWifi) to "Sync unavailable",
            Capsule.Unavailable(Capsule.Reason.SentToNone) to "Sent to 0 devices",
            Capsule.Unavailable(Capsule.Reason.TooLarge) to "Too large to fetch",
            Capsule.Unavailable(Capsule.Reason.CannotProvide) to "Not available right now",
        )
        show(grouped, SyncUi(capsule = cases.first().first))
        for ((capsule, text) in cases) {
            sync = SyncUi(capsule = capsule)
            rule.onNodeWithText(text).assertIsDisplayed()
        }
    }

    @Test
    fun notOnWifiReplacesTheConnectionPill() {
        show(grouped.copy(onWifi = false), SyncUi(capsule = Capsule.Unavailable(Capsule.Reason.NotOnWifi)))
        rule.onNodeWithText("Not on Wi‑Fi").assertIsDisplayed()
        rule.onNodeWithText("Wi‑Fi settings").assertIsDisplayed()
        rule.onNodeWithTag("connection").assertDoesNotExist()
    }

    @Test
    fun conflictCardChoosesEitherSide() {
        val rc = RemoteCandidate("mac-1", ClipVersion("mac-1", sourceSeq = 7), "h")
        val choice = PendingChoice(rc, "MacBook Pro", Clip.Text("from the mac"), null, localSendable = false, marker = 1)
        show(grouped, SyncUi(capsule = Capsule.Choice, choice = choice))
        rule.onNodeWithText("Choose one to keep").assertIsDisplayed()
        rule.onNodeWithText("Use from MacBook Pro").assertIsDisplayed()
        rule.onNodeWithText("Keep this phone's").assertIsDisplayed()
        rule.onNodeWithText("New content on the phone").assertIsDisplayed()
        rule.onNodeWithText("Use from MacBook Pro").performClick()
        rule.onNodeWithText("Keep this phone's").performClick()
        assertEquals(listOf("remote", "local"), calls)
    }

    @Test
    fun sensitiveSkippedOffersSend() {
        show(grouped, SyncUi(capsule = Capsule.SkippedSensitive, sensitive = PendingSensitive(Clip.Text("secret"), 1)))
        rule.onNodeWithText("Sensitive copy skipped").assertIsDisplayed()
        rule.onNodeWithText("secret").assertDoesNotExist()
        rule.onNodeWithTag("send-sensitive").performClick()
        assertEquals(listOf("sendSensitive"), calls)
    }

    @Test
    fun groupPageCopiesCodeAndStopsSyncingWithADevice() {
        show(grouped)
        rule.onNodeWithTag("open-group").performClick()
        rule.onNodeWithText("427 315").assertIsDisplayed()
        rule.onNodeWithText("This device").assertIsDisplayed()
        rule.onNodeWithText("Copy code").performClick()
        rule.onNodeWithText("Studio PC").assertIsDisplayed()
        rule.onAllNodes(clickLabel("More"))[1].performClick()
        rule.onNodeWithText("Stop syncing with Studio PC?").assertIsDisplayed()
        rule.onNodeWithText("Stop syncing").performClick()
        assertEquals(listOf("copyCode", "block:win-1"), calls)
    }

    @Test
    fun groupPageStartsANewGroupAfterConfirming() {
        show(grouped)
        rule.onNodeWithTag("open-group").performClick()
        rule.onNodeWithText("Start a new group").performClick()
        rule.onNodeWithText("Start a new group?").assertIsDisplayed()
        rule.onNodeWithText("Start new group").performClick()
        assertEquals(listOf("create"), calls)
    }

    @Test
    fun joinAnotherGroup() {
        show(grouped)
        rule.onNodeWithTag("open-group").performClick()
        rule.onNodeWithTag("join-another").performClick()
        rule.onNodeWithTag("code-input").performTextInput("123456")
        assertEquals(listOf("join:123456"), calls)
    }

    @Test
    fun settingsShowsNameAndVersion() {
        show(grouped)
        rule.onNodeWithTag("open-settings").performClick()
        rule.onNodeWithText("Pixel").assertIsDisplayed()
        rule.onNodeWithText(BuildConfig.VERSION_NAME).assertIsDisplayed()
        rule.onNodeWithText("Source code on GitHub").assertIsDisplayed()
        rule.onNodeWithText("Device name").performClick()
        rule.onNodeWithText("Save").performClick()
        assertEquals(listOf("rename:Pixel"), calls)
    }

    private fun clickLabel(label: String) =
        SemanticsMatcher("click label $label") { it.config.getOrNull(SemanticsActions.OnClick)?.label == label }
}
