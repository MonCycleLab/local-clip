package com.localclip.android.ui

import androidx.annotation.DrawableRes
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.localclip.android.R
import com.localclip.android.ui.theme.Lc
import com.localclip.android.ui.theme.LcType
import com.localclip.android.ui.theme.LogoGradientEnd
import com.localclip.android.ui.theme.LogoGradientStart

// Building blocks of the phone screens, after the design system components
// (Logo, PlatformAvatar, IconButton, ActivityCard, SyncStatusCapsule,
// ConflictCard, PermissionBanner, NavBar, SettingsRow, Button, CodeInput).

@Composable
fun LcIcon(@DrawableRes id: Int, tint: Color, size: Dp, modifier: Modifier = Modifier) =
    Icon(painterResource(id), contentDescription = null, tint = tint, modifier = modifier.size(size))

/** Logo symbol: gradient tile with the glyph inset as in the design (10.83 % / 11.67 % / 12.5 %). */
@Composable
fun LogoSymbol(size: Dp) {
    val radius = size * (7.467f / 32f)
    Box(
        Modifier.size(size).clip(RoundedCornerShape(radius))
            .background(Brush.linearGradient(listOf(LogoGradientStart, LogoGradientEnd), start = Offset(0f, 0f), end = Offset.Infinite)),
    ) {
        Image(
            painterResource(R.drawable.ic_logo_glyph), contentDescription = null,
            modifier = Modifier.padding(start = size * 0.1167f, top = size * 0.1083f).size(size * 0.7667f),
        )
    }
}

/** Empty-state hero: two brand rings around the 88 dp logo. */
@Composable
fun Hero() {
    val c = Lc.colors
    Box(Modifier.size(184.dp), contentAlignment = Alignment.Center) {
        Box(Modifier.size(184.dp).clip(CircleShape).background(c.bgBrandSubtle.copy(alpha = 0.4f)))
        Box(Modifier.size(140.dp).clip(CircleShape).background(c.bgBrandSubtle))
        LogoSymbol(88.dp)
    }
}

enum class Platform { MacOS, Windows, IOS, Android, Other }

fun platformOf(s: String): Platform = when (s.lowercase()) {
    "macos", "mac" -> Platform.MacOS
    "windows", "win" -> Platform.Windows
    "ios" -> Platform.IOS
    "android" -> Platform.Android
    else -> Platform.Other
}

fun platformLabel(p: Platform) = when (p) {
    Platform.MacOS -> "macOS"
    Platform.Windows -> "Windows"
    Platform.IOS -> "iOS"
    Platform.Android -> "Android"
    Platform.Other -> "Device"
}

/** Avatar: tile [size] with radius size/3, icon size·5/9 (36 → 20, 24 → 13.3, 20 → 11.1). */
@Composable
fun PlatformAvatar(platform: Platform, size: Dp, modifier: Modifier = Modifier) {
    val c = Lc.colors
    val (icon, fg, bg) = when (platform) {
        Platform.MacOS -> Triple(R.drawable.ic_platform_macos, c.platformMacos, c.platformMacosBg)
        Platform.Windows, Platform.Other -> Triple(R.drawable.ic_platform_windows, c.platformWindows, c.platformWindowsBg)
        Platform.IOS -> Triple(R.drawable.ic_platform_ios, c.platformIos, c.platformIosBg)
        Platform.Android -> Triple(R.drawable.ic_platform_android, c.platformAndroid, c.platformAndroidBg)
    }
    Box(modifier.size(size).clip(RoundedCornerShape(size / 3)).background(bg), contentAlignment = Alignment.Center) {
        LcIcon(icon, fg, size * (5f / 9f))
    }
}

@Composable
fun IconBtn(
    @DrawableRes icon: Int,
    tint: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    iconSize: Dp = 22.5.dp,
    radius: Dp = 10.dp,
    background: Color = Color.Transparent,
    label: String? = null,
) {
    Box(
        modifier.size(size).clip(RoundedCornerShape(radius)).background(background).clickable(onClickLabel = label, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { LcIcon(icon, tint, iconSize) }
}

fun Modifier.cardElevation(shape: Shape) =
    shadow(6.dp, shape, ambientColor = Color(0x1F0D1A24), spotColor = Color(0x1F0D1A24))

fun Modifier.popoverElevation(shape: Shape) =
    shadow(18.dp, shape, ambientColor = Color(0x2E08121A), spotColor = Color(0x2E08121A))

@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier, color: Color = Lc.colors.textTertiary) =
    Text(text.uppercase(), style = LcType.section, color = color, modifier = modifier)

// ---- activity cards ----

@Composable
fun ActivityCard(
    title: String,
    time: String,
    preview: String,
    modifier: Modifier = Modifier,
    onCopy: (() -> Unit)? = null,
    meta: @Composable RowScope.() -> Unit,
) {
    val c = Lc.colors
    val shape = RoundedCornerShape(16.dp)
    Column(
        modifier.fillMaxWidth().cardElevation(shape).clip(shape).background(c.bgSurface).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            SectionLabel(title)
            Spacer(Modifier.weight(1f))
            Text(time, style = LcType.caption, color = c.textTertiary)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(preview, style = LcType.body, color = c.textPrimary, maxLines = 3, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            if (onCopy != null) {
                IconBtn(R.drawable.ic_copy, c.textSecondary, onCopy, size = 32.dp, iconSize = 18.dp, radius = 8.dp, background = c.bgSubtle, label = "Copy")
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, content = meta)
    }
}

@Composable
fun OnClipboardChip() {
    val c = Lc.colors
    Row(
        Modifier.clip(CircleShape).background(c.bgBrandSubtle).padding(horizontal = 8.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        LcIcon(R.drawable.ic_clipboard_check, c.textBrand, 12.dp)
        Text("On clipboard", style = LcType.captionStrong, color = c.textBrand)
    }
}

// ---- connection status ----

@Composable
fun ConnectionPill(platforms: List<Platform>) {
    val c = Lc.colors
    Row(
        Modifier.clip(CircleShape).background(c.bgSurface).padding(start = 6.dp, end = 14.dp, top = 6.dp, bottom = 6.dp).testTag("connection"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy((-6).dp)) {
            platforms.take(4).forEach { p ->
                PlatformAvatar(p, 24.dp, Modifier.border(2.dp, c.bgSurface, RoundedCornerShape(8.dp)))
            }
        }
        val n = platforms.size
        Text("$n ${if (n == 1) "device" else "devices"} connected", style = LcType.bodyStrong, color = c.textPrimary)
        Box(Modifier.size(8.dp).clip(CircleShape).background(c.brandPrimary))
    }
}

@Composable
fun NotOnWifiRow(onSettings: () -> Unit) {
    val c = Lc.colors
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            LcIcon(R.drawable.ic_wifi_off, c.statusOffline, 18.dp)
            Text("Not on Wi‑Fi", style = LcType.headline, color = c.statusOffline)
        }
        TextBtn("Wi‑Fi settings", onSettings, compact = true)
    }
}

// ---- buttons ----

@Composable
fun PrimaryButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, @DrawableRes icon: Int? = null, color: Color = Lc.colors.brandPrimary, enabled: Boolean = true) {
    val c = Lc.colors
    Row(
        modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(color).alpha(if (enabled) 1f else 0.5f)
            .clickable(enabled = enabled, onClick = onClick).padding(horizontal = 20.dp, vertical = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) LcIcon(icon, c.textOnBrand, 20.dp)
        Text(text, style = LcType.headline, color = c.textOnBrand)
    }
}

/** Ghost button; [compact] is size M (12 × 8, Body Strong), otherwise size L. */
@Composable
fun TextBtn(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, @DrawableRes icon: Int? = null, color: Color = Lc.colors.textBrand, compact: Boolean = false) {
    Row(
        modifier.clip(RoundedCornerShape(if (compact) 8.dp else 12.dp)).clickable(onClick = onClick)
            .padding(horizontal = if (compact) 12.dp else 20.dp, vertical = if (compact) 8.dp else 16.dp),
        horizontalArrangement = Arrangement.spacedBy(if (compact) 6.dp else 8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) LcIcon(icon, color, if (compact) 16.dp else 20.dp)
        Text(text, style = if (compact) LcType.bodyStrong else LcType.headline, color = color)
    }
}

// ---- banners ----

@Composable
fun PermissionBanner(text: String, action: String, onAction: () -> Unit) {
    val c = Lc.colors
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.statusOfflineBg).padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        LcIcon(R.drawable.ic_wifi_off, c.statusOffline, 20.dp)
        Text(text, style = LcType.bodyStrong, color = c.textPrimary, modifier = Modifier.weight(1f))
        TextBtn(action, onAction, compact = true)
    }
}

// ---- secondary pages ----

@Composable
fun NavBar(title: String, onBack: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().height(52.dp).padding(start = 8.dp, end = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        IconBtn(R.drawable.ic_arrow_left, Lc.colors.textPrimary, onBack, iconSize = 22.dp, label = "Back")
        Text(title, style = LcType.title, color = Lc.colors.textPrimary)
    }
}

@Composable
fun SettingsGroup(label: String, note: String? = null, rows: @Composable () -> Unit) {
    val c = Lc.colors
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        SectionLabel(label, Modifier.padding(start = 16.dp))
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.bgSurface)) { rows() }
        if (note != null) Text(note, style = LcType.caption, color = c.textTertiary, modifier = Modifier.padding(horizontal = 16.dp))
    }
}

@Composable
fun SettingsRow(label: String, value: String? = null, chevron: Boolean = false, onClick: (() -> Unit)? = null) {
    val c = Lc.colors
    Row(
        Modifier.fillMaxWidth().height(52.dp).let { if (onClick != null) it.clickable(onClick = onClick) else it }
            .padding(start = 16.dp, end = if (chevron) 12.dp else 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(label, style = LcType.body, color = c.textPrimary)
        Spacer(Modifier.weight(1f))
        if (value != null) Text(value, style = LcType.body, color = c.textSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (chevron) LcIcon(R.drawable.ic_chevron_right, c.textTertiary, 18.dp)
    }
}

@Composable
fun RowDivider() = Box(Modifier.padding(start = 16.dp).fillMaxWidth().height(1.dp).background(Lc.colors.borderDefault))

// ---- capsule ----

/** What the capsule shows; [CapsuleView] draws it (SyncStatusCapsule in the design). */
sealed class CapsuleLook {
    data class Synced(val title: String, val trailing: String?) : CapsuleLook()
    data object Syncing : CapsuleLook()
    data class Sent(val title: String) : CapsuleLook()
    data class Received(val title: String) : CapsuleLook()
    data object Choose : CapsuleLook()
    data object Sensitive : CapsuleLook()
    data class Unavailable(val title: String) : CapsuleLook()
}

@Composable
fun CapsuleView(look: CapsuleLook, onClick: () -> Unit, onSend: () -> Unit, modifier: Modifier = Modifier) {
    val c = Lc.colors
    val shape = CircleShape
    val gradient = Brush.linearGradient(listOf(LogoGradientStart, LogoGradientEnd), start = Offset(0f, 0f), end = Offset.Infinite)
    val base = modifier.fillMaxWidth().height(64.dp)
    val bg: Modifier = when (look) {
        is CapsuleLook.Synced, CapsuleLook.Syncing ->
            Modifier.shadow(14.dp, shape, ambientColor = Color(0x470A5E66), spotColor = Color(0x470A5E66)).clip(shape).background(gradient)
        is CapsuleLook.Sent, is CapsuleLook.Received -> Modifier.clip(shape).background(c.bgBrandSubtle)
        CapsuleLook.Choose -> Modifier.shadow(14.dp, shape, ambientColor = Color(0x470A5E66), spotColor = Color(0x470A5E66)).clip(shape).background(c.bgSurface)
        CapsuleLook.Sensitive -> Modifier.clip(shape).background(c.statusPausedBg)
        is CapsuleLook.Unavailable -> Modifier.clip(shape).background(c.bgSubtle)
    }
    Row(
        base.then(bg).clickable(onClickLabel = "Sync again", onClick = onClick)
            .padding(start = 10.dp, end = if (look == CapsuleLook.Sensitive) 12.dp else 22.dp)
            .testTag("capsule"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val white = Color.White
        when (look) {
            is CapsuleLook.Synced -> {
                Lead(Color.Transparent) { LcIcon(R.drawable.ic_logo_mono, white, 30.dp) }
                CapsuleTitle(look.title, white)
                Spacer(Modifier.weight(1f))
                if (look.trailing != null) Text(look.trailing, style = LcType.captionStrong, color = white, modifier = Modifier.alpha(0.75f))
            }
            CapsuleLook.Syncing -> {
                val t = rememberInfiniteTransition(label = "spin")
                val angle by t.animateFloat(0f, 360f, infiniteRepeatable(tween(900, easing = LinearEasing), RepeatMode.Restart), label = "angle")
                Lead(Color.Transparent) { LcIcon(R.drawable.ic_spinner, white, 26.dp, Modifier.rotate(angle)) }
                CapsuleTitle("Syncing…", white)
                Spacer(Modifier.weight(1f))
            }
            is CapsuleLook.Sent -> {
                Lead(c.brandPrimary) { LcIcon(R.drawable.ic_check, white, 22.dp) }
                CapsuleTitle(look.title, c.textBrand)
                Spacer(Modifier.weight(1f))
            }
            is CapsuleLook.Received -> {
                Lead(c.brandDeep) { LcIcon(R.drawable.ic_clipboard_check, white, 22.dp) }
                CapsuleTitle(look.title, c.textBrand, Modifier.weight(1f))
            }
            CapsuleLook.Choose -> {
                Lead(c.bgBrandSubtle) { LcIcon(R.drawable.ic_arrow_up_down, c.brandPrimary, 22.dp) }
                CapsuleTitle("Choose one to keep", c.textPrimary)
                Spacer(Modifier.weight(1f))
            }
            CapsuleLook.Sensitive -> {
                Lead(c.bgSurface) { LcIcon(R.drawable.ic_lock, c.statusPaused, 22.dp) }
                CapsuleTitle("Sensitive copy skipped", c.textPrimary, Modifier.weight(1f))
                Text(
                    "Send", style = LcType.captionStrong, color = c.textBrand,
                    modifier = Modifier.clip(CircleShape).background(c.bgSurface).clickable(onClick = onSend)
                        .padding(horizontal = 16.dp, vertical = 8.dp).testTag("send-sensitive"),
                )
            }
            is CapsuleLook.Unavailable -> {
                Lead(c.bgSurface) { LcIcon(R.drawable.ic_logo_mono, c.textTertiary, 30.dp) }
                CapsuleTitle(look.title, c.textTertiary, Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun Lead(bg: Color, content: @Composable () -> Unit) =
    Box(Modifier.size(44.dp).clip(CircleShape).background(bg), contentAlignment = Alignment.Center) { content() }

@Composable
private fun CapsuleTitle(text: String, color: Color, modifier: Modifier = Modifier) =
    Text(text, style = LcType.capsule, color = color, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = modifier)

// ---- conflict card ----

@Composable
fun ConflictCard(options: List<ConflictOption>) {
    val c = Lc.colors
    val shape = RoundedCornerShape(16.dp)
    Column(Modifier.fillMaxWidth().popoverElevation(shape).clip(shape).background(c.bgSurface).padding(6.dp).testTag("conflict")) {
        options.forEachIndexed { i, o ->
            if (i > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(c.borderDefault))
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(onClick = o.onClick).padding(12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                PlatformAvatar(o.platform, 36.dp)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(o.title, style = LcType.bodyStrong, color = c.textPrimary, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(o.preview, style = LcType.caption, color = c.textSecondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                LcIcon(R.drawable.ic_chevron_right, c.textTertiary, 18.dp)
            }
        }
    }
}

data class ConflictOption(val platform: Platform, val title: String, val preview: String, val onClick: () -> Unit)

// ---- code input ----

/** Six cells; the focused cell has the brand border. Text entry is handled by the caller's field. */
@Composable
fun CodeCells(code: String, focused: Boolean) {
    val c = Lc.colors
    Row(horizontalArrangement = Arrangement.spacedBy(8.8.dp)) {
        for (i in 0 until 6) {
            val active = focused && i == code.length.coerceAtMost(5)
            Box(
                Modifier.width(48.4.dp).height(57.2.dp).clip(RoundedCornerShape(8.8.dp)).background(c.bgSubtle)
                    .border(if (active) 2.2.dp else 1.1.dp, if (active) c.brandPrimary else c.borderDefault, RoundedCornerShape(8.8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                val ch = code.getOrNull(i)
                if (ch != null) Text(ch.toString(), style = LcType.codeCell, color = c.textPrimary, textAlign = TextAlign.Center)
                else if (active) Box(Modifier.width(2.2.dp).height(24.2.dp).background(c.brandPrimary))
            }
        }
    }
}

@Composable
fun OrDivider(text: String) {
    val c = Lc.colors
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.weight(1f).height(1.dp).background(c.borderDefault))
        Text(text, style = LcType.caption, color = c.textTertiary)
        Box(Modifier.weight(1f).height(1.dp).background(c.borderDefault))
    }
}

@Composable
fun Grabber() = Box(Modifier.width(36.dp).height(5.dp).clip(RoundedCornerShape(3.dp)).background(Lc.colors.borderStrong))
