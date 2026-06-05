package com.localclip.android.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.PersonAddAlt1
import androidx.compose.material.icons.filled.PersonRemove
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.localclip.android.LocalClipController

@Composable
fun AppScreen(onOpenAccessibilitySettings: () -> Unit) {
    val state by LocalClipController.state.collectAsState()
    val context = LocalContext.current

    var showJoin by remember { mutableStateOf(false) }
    var showInvite by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    var kickTarget by remember { mutableStateOf<LocalClipController.PeerUi?>(null) }

    Column(Modifier.fillMaxSize().padding(20.dp)) {
        // ---- Top pane: this device ----
        Text("This device", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.outline)
        Spacer(Modifier.height(6.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(state.deviceName, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.weight(1f))
            TextButton(onClick = { renaming = true }) { Text("Rename") }
        }
        Spacer(Modifier.height(16.dp))
        Text("Group code", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.outline)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                state.groupCode,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
                fontSize = 34.sp,
                letterSpacing = 6.sp,
            )
            Spacer(Modifier.weight(1f))
            IconButton(onClick = { copyToClipboard(context, state.groupCode) }) {
                Icon(Icons.Default.ContentCopy, contentDescription = "Copy code")
            }
            TextButton(onClick = { LocalClipController.resetGroup() }) { Text("New group") }
        }
        Text(
            "Other devices enter this code to join the group.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.outline,
        )

        // ---- Accessibility onboarding ----
        if (!state.accessibilityEnabled) {
            Spacer(Modifier.height(12.dp))
            ElevatedCard {
                Column(Modifier.padding(14.dp)) {
                    Text("Enable background sync", fontWeight = FontWeight.SemiBold)
                    Text(
                        "To sync your clipboard while LocalClip isn't open, turn on its " +
                            "Accessibility service. Without it, sync only runs while this screen is open.",
                        style = MaterialTheme.typography.bodySmall,
                    )
                    Spacer(Modifier.height(8.dp))
                    Button(onClick = onOpenAccessibilitySettings) { Text("Open Accessibility settings") }
                }
            }
        }

        Spacer(Modifier.height(20.dp))
        HorizontalDivider()
        Spacer(Modifier.height(12.dp))

        // ---- Bottom pane: members ----
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Group members", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.outline)
            Spacer(Modifier.weight(1f))
            TextButton(onClick = { showInvite = true }) {
                Icon(Icons.Default.Add, contentDescription = null)
                Spacer(Modifier.height(0.dp)); Text(" Add")
            }
            Button(onClick = { showJoin = true }) {
                Icon(Icons.Default.PersonAddAlt1, contentDescription = null)
                Text(" Join")
            }
        }
        Spacer(Modifier.height(8.dp))

        if (state.peers.isEmpty()) {
            Column(
                Modifier.fillMaxWidth().padding(top = 40.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text("No other devices yet", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.outline)
                Text(
                    "Tap “Add” to share this code, or “Join” to enter another device's code.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.outline,
                    textAlign = TextAlign.Center,
                )
            }
        } else {
            LazyColumn(Modifier.weight(1f)) {
                items(state.peers, key = { it.deviceId }) { peer ->
                    ListItem(
                        leadingContent = {
                            Box(
                                Modifier
                                    .size(12.dp)
                                    .clip(CircleShape)
                                    .background(if (peer.online) Color(0xFF34C759) else Color.Gray)
                            )
                        },
                        headlineContent = { Text(peer.deviceName, fontWeight = FontWeight.Medium) },
                        supportingContent = { Text(if (peer.online) "online" else "offline") },
                        trailingContent = {
                            IconButton(onClick = { kickTarget = peer }) {
                                Icon(Icons.Default.PersonRemove, contentDescription = "Kick", tint = MaterialTheme.colorScheme.error)
                            }
                        }
                    )
                }
            }
        }

        state.lastReceived?.let { last ->
            HorizontalDivider()
            Spacer(Modifier.height(8.dp))
            Text("Last received", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.outline)
            Text(last, fontFamily = FontFamily.Monospace, maxLines = 3)
        }
    }

    // ---- Dialogs ----
    if (renaming) {
        var draft by remember { mutableStateOf(state.deviceName) }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text("Device name") },
            text = { OutlinedTextField(value = draft, onValueChange = { draft = it }, singleLine = true) },
            confirmButton = { TextButton(onClick = { LocalClipController.renameDevice(draft); renaming = false }) { Text("Save") } },
            dismissButton = { TextButton(onClick = { renaming = false }) { Text("Cancel") } },
        )
    }

    if (showInvite) {
        AlertDialog(
            onDismissRequest = { showInvite = false },
            title = { Text("Add a device") },
            text = {
                Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth()) {
                    Text("On the other device, open LocalClip → Join, and enter:", style = MaterialTheme.typography.bodySmall)
                    Spacer(Modifier.height(12.dp))
                    Text(state.groupCode, fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Bold, fontSize = 40.sp, letterSpacing = 8.sp)
                }
            },
            confirmButton = {
                TextButton(onClick = { copyToClipboard(context, state.groupCode); showInvite = false }) { Text("Copy & close") }
            },
        )
    }

    if (showJoin) {
        var code by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { showJoin = false },
            title = { Text("Join existing group") },
            text = {
                OutlinedTextField(
                    value = code,
                    onValueChange = { code = it.filter(Char::isDigit).take(6) },
                    label = { Text("6-digit code") },
                    singleLine = true,
                )
            },
            confirmButton = {
                TextButton(enabled = code.length == 6, onClick = { LocalClipController.joinGroup(code); showJoin = false }) { Text("Join") }
            },
            dismissButton = { TextButton(onClick = { showJoin = false }) { Text("Cancel") } },
        )
    }

    kickTarget?.let { peer ->
        AlertDialog(
            onDismissRequest = { kickTarget = null },
            title = { Text("Kick ${peer.deviceName}?") },
            text = { Text("It will stop syncing with this device. You can re-add it later by sharing the code.") },
            confirmButton = { TextButton(onClick = { LocalClipController.kick(peer.deviceId); kickTarget = null }) { Text("Kick") } },
            dismissButton = { TextButton(onClick = { kickTarget = null }) { Text("Cancel") } },
        )
    }
}

private fun copyToClipboard(context: Context, text: String) {
    val cm = context.getSystemService(ClipboardManager::class.java)
    cm.setPrimaryClip(ClipData.newPlainText("LocalClip", text))
}
