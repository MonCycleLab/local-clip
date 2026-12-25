package com.localclip.android.ui

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.localclip.android.AppController
import com.localclip.android.AppUi
import com.localclip.android.BuildConfig
import com.localclip.android.R
import com.localclip.android.core.Clip
import com.localclip.android.sync.Capsule
import com.localclip.android.sync.PendingChoice
import com.localclip.android.sync.SyncUi
import com.localclip.android.ui.theme.Lc
import com.localclip.android.ui.theme.LcType
import kotlinx.coroutines.delay

/** Everything the screens do; [AppController] in the app, a fake in UI tests. */
interface AppActions {
    fun syncNow()
    fun chooseRemote()
    fun chooseLocal()
    fun sendSensitive()
    fun copyAgain(clip: Clip)
    fun copyGroupCode()
    fun createGroup()
    fun joinGroup(code: String): Boolean
    fun block(deviceId: String)
    fun rename(name: String)
}

private enum class Page { Main, Group, Settings, Join }

@Composable
fun AppScreen(controller: AppController) {
    val app by controller.ui.collectAsState()
    val sync by controller.engine.ui.collectAsState()
    val actions = remember(controller) {
        object : AppActions {
            override fun syncNow() = controller.syncNow()
            override fun chooseRemote() { controller.chooseRemote() }
            override fun chooseLocal() { controller.chooseLocal() }
            override fun sendSensitive() { controller.sendSensitive() }
            override fun copyAgain(clip: Clip) { controller.copyAgain(clip) }
            override fun copyGroupCode() = controller.copyGroupCode()
            override fun createGroup() = controller.createGroup()
            override fun joinGroup(code: String) = controller.joinGroup(code)
            override fun block(deviceId: String) = controller.block(deviceId)
            override fun rename(name: String) = controller.rename(name)
        }
    }
    AppContent(app, sync, actions)
}

/** Navigation between the phone pages (native back gesture returns one level). */
@Composable
fun AppContent(app: AppUi, sync: SyncUi, actions: AppActions) {
    var page by rememberSaveable { mutableStateOf(Page.Main) }
    Box(Modifier.fillMaxSize().background(Lc.colors.bgCanvas).systemBarsPadding()) {
        if (app.groupCode == null && page != Page.Settings) {
            FirstLaunch(app, actions, onSettings = { page = Page.Settings })
            return@Box
        }
        BackHandler(enabled = page != Page.Main) { page = if (page == Page.Join) Page.Group else Page.Main }
        when (page) {
            Page.Main -> MainPage(app, sync, actions, onGroup = { page = Page.Group }, onSettings = { page = Page.Settings })
            Page.Group -> GroupPage(app, actions, onBack = { page = Page.Main }, onJoin = { page = Page.Join })
            Page.Settings -> SettingsPage(app, actions, onBack = { page = Page.Main })
            Page.Join -> JoinPage(actions, onBack = { page = Page.Group }, onJoined = { page = Page.Main })
        }
    }
}

// ---------------------------------------------------------------- main

@Composable
private fun TopBar(onGroup: (() -> Unit)?, onSettings: () -> Unit) {
    val c = Lc.colors
    Row(
        Modifier.fillMaxWidth().padding(start = 20.dp, end = 12.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        LogoSymbol(32.dp)
        Text("LocalClip", style = LcType.title, color = c.textPrimary)
        Spacer(Modifier.weight(1f))
        if (onGroup != null) {
            IconBtn(R.drawable.ic_group, c.textPrimary, onGroup, background = c.bgSubtle, label = "Group and devices", modifier = Modifier.testTag("open-group"))
        }
        IconBtn(R.drawable.ic_settings, c.textSecondary, onSettings, label = "Settings", modifier = Modifier.testTag("open-settings"))
    }
}

@Composable
private fun MainPage(app: AppUi, sync: SyncUi, actions: AppActions, onGroup: () -> Unit, onSettings: () -> Unit) {
    val context = LocalContext.current
    val now = rememberNow()
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            TopBar(onGroup, onSettings)
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 110.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                if (!app.onWifi) {
                    NotOnWifiRow { context.startActivity(Intent(Settings.ACTION_WIFI_SETTINGS)) }
                } else if (app.peers.isNotEmpty()) {
                    ConnectionPill(app.peers.map { platformOf(it.platform) })
                }
                val received = sync.received.firstOrNull()
                val sent = sync.sent.firstOrNull()
                if (received != null) {
                    ActivityCard(
                        "Last received", relativeTime(received.atMs, now), preview(received.clip),
                        Modifier.testTag("last-received"),
                        onCopy = { actions.copyAgain(received.clip) },
                    ) {
                        val platform = app.peers.firstOrNull { it.name == received.device }?.let { platformOf(it.platform) } ?: Platform.Other
                        PlatformAvatar(platform, 20.dp)
                        Spacer(Modifier.size(8.dp))
                        Text("From ${received.device}", style = LcType.captionStrong, color = Lc.colors.textSecondary)
                        Spacer(Modifier.weight(1f))
                        if (sent == null || received.atMs >= sent.atMs) OnClipboardChip()
                    }
                }
                if (sent != null) {
                    ActivityCard("Last sent", relativeTime(sent.atMs, now), preview(sent.clip), Modifier.testTag("last-sent")) {
                        LcIcon(R.drawable.ic_check, Lc.colors.textBrand, 14.dp)
                        Spacer(Modifier.size(6.dp))
                        Text("Sent to ${devices(sent.sentTo)}", style = LcType.captionStrong, color = Lc.colors.textBrand)
                    }
                }
            }
        }
        Column(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 10.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            sync.choice?.let { ConflictCard(conflictOptions(it, app, actions)) }
            CapsuleView(capsuleLook(sync.capsule, now), onClick = actions::syncNow, onSend = actions::sendSensitive)
        }
    }
}

private fun conflictOptions(c: PendingChoice, app: AppUi, actions: AppActions): List<ConflictOption> {
    val remotePlatform = app.peers.firstOrNull { it.deviceId == c.remote.from }?.let { platformOf(it.platform) } ?: Platform.Other
    return listOf(
        ConflictOption(remotePlatform, "Use from ${c.fromName}", c.remoteClip?.let(::preview) ?: "…", actions::chooseRemote),
        ConflictOption(
            Platform.Android,
            if (c.localSendable) "Send from this phone" else "Keep this phone's",
            c.localClip?.let(::preview) ?: "New content on the phone",
            actions::chooseLocal,
        ),
    )
}

/** Sent / Received stay a few seconds, then the capsule shows Synced (design note). */
@Composable
private fun capsuleLook(capsule: Capsule, now: Long): CapsuleLook {
    var settled by remember { mutableStateOf<Capsule?>(null) }
    var settledAt by remember { mutableLongStateOf(0L) }
    LaunchedEffect(capsule) {
        if (capsule is Capsule.Sent || capsule is Capsule.Received) {
            delay(SETTLE_MS)
            settledAt = System.currentTimeMillis()
            settled = capsule
        }
    }
    if (settled === capsule) return CapsuleLook.Synced("Synced", relativeTime(settledAt, now))
    return when (capsule) {
        Capsule.Idle -> CapsuleLook.Synced("Tap to sync", null)
        is Capsule.Synced -> CapsuleLook.Synced("Synced", relativeTime(capsule.atMs, now))
        Capsule.Syncing -> CapsuleLook.Syncing
        is Capsule.Sent -> CapsuleLook.Sent("Sent to ${devices(capsule.count)}")
        is Capsule.Received -> CapsuleLook.Received("Received from ${capsule.fromName}")
        Capsule.Choice -> CapsuleLook.Choose
        Capsule.SkippedSensitive -> CapsuleLook.Sensitive
        is Capsule.Unavailable -> CapsuleLook.Unavailable(
            when (capsule.reason) {
                Capsule.Reason.NoPeers -> "No devices online"
                Capsule.Reason.NotOnWifi -> "Sync unavailable"
                Capsule.Reason.SentToNone -> "Sent to 0 devices"
                Capsule.Reason.TooLarge -> "Too large to fetch"
                Capsule.Reason.CannotProvide -> "Not available right now"
            },
        )
    }
}

// ---------------------------------------------------------------- join / create

@Composable
private fun FirstLaunch(app: AppUi, actions: AppActions, onSettings: () -> Unit) {
    Column(Modifier.fillMaxSize()) {
        TopBar(onGroup = null, onSettings = onSettings)
        JoinOrCreate(
            title = "Start a group",
            note = if (app.secretLost) "The saved group can't be read. Join again or start a new group." else null,
            onCreate = actions::createGroup,
            onCode = { actions.joinGroup(it) },
        )
    }
}

@Composable
private fun JoinPage(actions: AppActions, onBack: () -> Unit, onJoined: () -> Unit) {
    Column(Modifier.fillMaxSize()) {
        NavBar("Join another group", onBack)
        JoinOrCreate(title = "Join a group", note = null, onCreate = null, onCode = { code ->
            actions.joinGroup(code).also { if (it) onJoined() }
        })
    }
}

/** Hero, New group, "or join with a code", six cells; the sixth digit joins (no button). */
@Composable
private fun JoinOrCreate(title: String, note: String?, onCreate: (() -> Unit)?, onCode: (String) -> Boolean) {
    val c = Lc.colors
    var code by rememberSaveable { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    val interaction = remember { MutableInteractionSource() }
    val focused by interaction.collectIsFocusedAsState()
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Hero()
        Text(title, style = LcType.display, color = c.textPrimary)
        if (note != null) Text(note, style = LcType.caption, color = c.statusOffline, textAlign = TextAlign.Center)
        if (onCreate != null) {
            PrimaryButton("New group", onCreate, icon = R.drawable.ic_plus, modifier = Modifier.testTag("new-group"))
            OrDivider("or join with a code")
        }
        Box(contentAlignment = Alignment.Center, modifier = Modifier.clickable(indication = null, interactionSource = null) { focus.requestFocus() }) {
            CodeCells(code, focused)
            // The real input: an invisible field over the cells.
            BasicTextField(
                value = code,
                onValueChange = { v ->
                    val digits = v.filter(Char::isDigit).take(6)
                    code = digits
                    if (digits.length == 6 && !onCode(digits)) code = ""
                },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                interactionSource = interaction,
                singleLine = true,
                modifier = Modifier.matchParentSize().alpha(0f).focusRequester(focus).testTag("code-input"),
            )
        }
        Spacer(Modifier.height(40.dp))
    }
}

// ---------------------------------------------------------------- group

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun GroupPage(app: AppUi, actions: AppActions, onBack: () -> Unit, onJoin: () -> Unit) {
    val c = Lc.colors
    val context = LocalContext.current
    var stopping by remember { mutableStateOf<AppUi.Peer?>(null) }
    var newGroup by remember { mutableStateOf(false) }
    val code = app.groupCode ?: ""
    Column(Modifier.fillMaxSize()) {
        NavBar("Group", onBack)
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            // Invite card
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(c.bgInverse).padding(start = 20.dp, end = 20.dp, top = 20.dp, bottom = 16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                SectionLabel("Group code", Modifier.alpha(0.55f), color = c.textOnInverse)
                Text(formatCode(code), style = LcType.code, color = c.textOnInverse, modifier = Modifier.testTag("group-code"))
                Text("Enter this code on another device on the same Wi‑Fi.", style = LcType.caption, color = c.textOnInverse, modifier = Modifier.alpha(0.6f))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Row(
                        Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).background(c.bgSurface).clickable(onClick = actions::copyGroupCode)
                            .padding(horizontal = 20.dp, vertical = 16.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        LcIcon(R.drawable.ic_copy, c.textPrimary, 20.dp)
                        Text("Copy code", style = LcType.headline, color = c.textPrimary)
                    }
                    IconBtn(
                        R.drawable.ic_share, c.textOnInverse, label = "Share",
                        onClick = {
                            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "LocalClip group code: ${formatCode(code)}")
                            context.startActivity(Intent.createChooser(send, null))
                        },
                        size = 52.dp, iconSize = 22.dp, radius = 12.dp, background = c.textOnInverse.copy(alpha = 0.12f),
                    )
                }
            }
            // Online devices
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(Modifier.padding(start = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    SectionLabel("Online")
                    SectionLabel("${app.peers.size + 1}", Modifier.alpha(0.6f))
                }
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.bgSurface).padding(horizontal = 8.dp, vertical = 6.dp)) {
                    DeviceRow(Platform.Android, app.deviceName, thisDevice = true, onMore = null)
                    app.peers.forEach { p -> DeviceRow(platformOf(p.platform), p.name, thisDevice = false, onMore = { stopping = p }) }
                }
            }
            Column(Modifier.fillMaxWidth()) {
                TextBtn("Start a new group", { newGroup = true }, Modifier.fillMaxWidth(), icon = R.drawable.ic_plus)
                TextBtn("Join another group", onJoin, Modifier.fillMaxWidth().testTag("join-another"), icon = R.drawable.ic_join)
            }
        }
    }
    stopping?.let { p ->
        ConfirmSheet(
            onDismiss = { stopping = null },
            avatar = platformOf(p.platform),
            title = "Stop syncing with ${p.name}?",
            body = "This device will stop syncing with ${p.name}. Other devices in the group are not affected. To remove it from everyone, start a new group.",
            confirm = "Stop syncing",
            confirmColor = c.statusOffline,
            onConfirm = { actions.block(p.deviceId); stopping = null },
        )
    }
    if (newGroup) {
        ConfirmSheet(
            onDismiss = { newGroup = false },
            avatar = null,
            title = "Start a new group?",
            body = "This phone leaves the current group and gets a new code. Other devices need the new code to join again.",
            confirm = "Start new group",
            confirmColor = c.brandPrimary,
            onConfirm = { actions.createGroup(); newGroup = false; onBack() },
        )
    }
}

@Composable
private fun DeviceRow(platform: Platform, name: String, thisDevice: Boolean, onMore: (() -> Unit)?) {
    val c = Lc.colors
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f).padding(8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            PlatformAvatar(platform, 36.dp)
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(name, style = LcType.bodyStrong, color = c.textPrimary, maxLines = 1)
                    if (thisDevice) {
                        Text(
                            "This device", style = LcType.captionStrong, color = c.textBrand,
                            modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(c.bgBrandSubtle).padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
                Text(platformLabel(platform), style = LcType.caption, color = c.textSecondary)
            }
        }
        if (onMore != null) IconBtn(R.drawable.ic_more, c.textPrimary, onMore, label = "More")
        else Spacer(Modifier.size(40.dp))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ConfirmSheet(
    onDismiss: () -> Unit,
    avatar: Platform?,
    title: String,
    body: String,
    confirm: String,
    confirmColor: Color,
    onConfirm: () -> Unit,
) {
    val c = Lc.colors
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = c.bgSurface,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
        scrimColor = c.bgInverse.copy(alpha = 0.45f),
        dragHandle = { Box(Modifier.padding(top = 10.dp)) { Grabber() } },
    ) {
        Column(
            Modifier.fillMaxWidth().navigationBarsPadding().padding(start = 20.dp, end = 20.dp, top = 16.dp, bottom = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            if (avatar != null) PlatformAvatar(avatar, 56.dp)
            Text(title, style = LcType.title, color = c.textPrimary, textAlign = TextAlign.Center)
            Text(body, style = LcType.body, color = c.textSecondary, textAlign = TextAlign.Center)
            PrimaryButton(confirm, onConfirm, color = confirmColor)
            TextBtn("Cancel", onDismiss, Modifier.fillMaxWidth(), color = c.textSecondary)
        }
    }
}

// ---------------------------------------------------------------- settings

@Composable
private fun SettingsPage(app: AppUi, actions: AppActions, onBack: () -> Unit) {
    val context = LocalContext.current
    var renaming by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        NavBar("Settings", onBack)
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            SettingsGroup("This device") {
                SettingsRow("Device name", app.deviceName, chevron = true) { renaming = true }
            }
            SettingsGroup("About") {
                SettingsRow("Version", BuildConfig.VERSION_NAME)
                RowDivider()
                SettingsRow("Source code on GitHub", chevron = true) {
                    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(SOURCE_URL)))
                }
            }
        }
    }
    if (renaming) {
        var name by rememberSaveable { mutableStateOf(app.deviceName) }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text("Device name", style = LcType.title) },
            text = { OutlinedTextField(value = name, onValueChange = { name = it.take(64) }, singleLine = true) },
            confirmButton = {
                TextButton(onClick = { actions.rename(name); renaming = false }, enabled = name.isNotBlank()) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { renaming = false }) { Text("Cancel") } },
            containerColor = Lc.colors.bgSurface,
        )
    }
}

// ---------------------------------------------------------------- helpers

private const val SETTLE_MS = 3000L
private const val SOURCE_URL = "https://github.com/MonCycleLab/local-clip"

/** Current time, ticking every 30 s so relative times stay fresh. */
@Composable
private fun rememberNow(): Long {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(30_000)
            now = System.currentTimeMillis()
        }
    }
    return now
}

internal fun relativeTime(atMs: Long, nowMs: Long): String {
    val s = (nowMs - atMs).coerceAtLeast(0) / 1000
    return when {
        s < 60 -> "Just now"
        s < 3600 -> "${s / 60} min ago"
        s < 86_400 -> "${s / 3600} h ago"
        s < 2 * 86_400 -> "Yesterday"
        else -> "${s / 86_400} d ago"
    }
}

internal fun devices(n: Int) = if (n == 1) "1 device" else "$n devices"

internal fun formatCode(code: String) = if (code.length == 6) code.substring(0, 3) + " " + code.substring(3) else code

internal fun preview(clip: Clip): String = when (clip) {
    is Clip.Text -> clip.text.replace(Regex("\\s+"), " ").trim().take(200)
    is Clip.Image -> "Image ${clip.width}×${clip.height}"
}
