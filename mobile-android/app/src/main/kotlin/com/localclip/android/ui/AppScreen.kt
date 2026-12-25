package com.localclip.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.localclip.android.AppController
import com.localclip.android.core.Clip
import com.localclip.android.sync.Capsule

/**
 * Minimal working screen for T6 (join / create, capsule, two-way card,
 * sensitive Send, peers, recents). The designed UI is T7 (plan §9).
 */
@Composable
fun AppScreen(controller: AppController) {
    val app by controller.ui.collectAsState()
    val sync by controller.engine.ui.collectAsState()

    Column(Modifier.fillMaxSize().padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(app.deviceName, style = MaterialTheme.typography.headlineSmall)
        val code = app.groupCode
        if (code == null) {
            if (app.secretLost) Text("The saved group can't be read. Join again or create a new group.")
            var input by remember { mutableStateOf("") }
            OutlinedTextField(value = input, onValueChange = { input = it.take(6) }, label = { Text("Group code") })
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { controller.joinGroup(input) }, enabled = input.length == 6) { Text("Join") }
                OutlinedButton(onClick = { controller.createGroup() }) { Text("New group") }
            }
            return@Column
        }
        Text("Group code $code")
        OutlinedButton(onClick = { controller.syncNow() }) { Text(capsuleText(sync.capsule)) }
        sync.choice?.let { c ->
            Text("From ${c.fromName}: ${preview(c.remoteClip)}")
            Text("Phone: ${c.localClip?.let(::preview) ?: "New content on the phone"}")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { controller.chooseRemote() }) { Text("Use ${c.fromName}'s") }
                OutlinedButton(onClick = { controller.chooseLocal() }) {
                    Text(if (c.localSendable) "Send the phone's" else "Keep the phone's")
                }
            }
        }
        if (sync.sensitive != null) Button(onClick = { controller.sendSensitive() }) { Text("Send") }
        Text("Online: " + app.peers.joinToString { it.name }.ifEmpty { "none" })
        sync.received.firstOrNull()?.let { Text("Received from ${it.device}: ${preview(it.clip)}") }
        sync.sent.firstOrNull()?.let { Text("Sent to ${it.sentTo}: ${preview(it.clip)}") }
    }
}

private fun preview(clip: Clip?): String = when (clip) {
    null -> "…"
    is Clip.Text -> clip.text.take(80)
    is Clip.Image -> "Image ${clip.width}×${clip.height}"
}

private fun capsuleText(c: Capsule): String = when (c) {
    Capsule.Idle -> "Sync"
    is Capsule.Synced -> "Synced"
    Capsule.Syncing -> "Syncing…"
    is Capsule.Sent -> "Sent to ${c.count}"
    is Capsule.Received -> "Received from ${c.fromName}"
    Capsule.Choice -> "Choose one"
    Capsule.SkippedSensitive -> "Sensitive content skipped"
    is Capsule.Unavailable -> when (c.reason) {
        Capsule.Reason.NoPeers -> "No devices online"
        Capsule.Reason.NotOnWifi -> "Not on Wi‑Fi"
        Capsule.Reason.SentToNone -> "Sent to 0 devices"
        Capsule.Reason.TooLarge -> "Too large to fetch"
        Capsule.Reason.CannotProvide -> "Not available right now"
    }
}
