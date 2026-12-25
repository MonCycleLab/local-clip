package com.localclip.android.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp

/**
 * Design-system colors (light and dark variables, same values as
 * desktop/src/lib/tokens.css). Follows the system appearance.
 */
@Immutable
data class LcColors(
    val textPrimary: Color,
    val textSecondary: Color,
    val textTertiary: Color,
    val textBrand: Color,
    val textOnBrand: Color,
    val textOnInverse: Color,
    val bgSurface: Color,
    val bgCanvas: Color,
    val bgSubtle: Color,
    val bgInverse: Color,
    val bgBrandSubtle: Color,
    val borderDefault: Color,
    val borderStrong: Color,
    val brandPrimary: Color,
    val brandDeep: Color,
    val statusPaused: Color,
    val statusPausedBg: Color,
    val statusOffline: Color,
    val statusOfflineBg: Color,
    val platformMacos: Color,
    val platformMacosBg: Color,
    val platformWindows: Color,
    val platformWindowsBg: Color,
    val platformAndroid: Color,
    val platformAndroidBg: Color,
    val platformIos: Color,
    val platformIosBg: Color,
    val contentImage: Color,
    val contentImageBg: Color,
)

val LightColors = LcColors(
    textPrimary = Color(0xFF0E1A24),
    textSecondary = Color(0xFF566270),
    textTertiary = Color(0xFF8A95A1),
    textBrand = Color(0xFF0A8F70),
    textOnBrand = Color(0xFFFFFFFF),
    textOnInverse = Color(0xFFFFFFFF),
    bgSurface = Color(0xFFFFFFFF),
    bgCanvas = Color(0xFFF4F6F8),
    bgSubtle = Color(0xFFEEF1F4),
    bgInverse = Color(0xFF0E1A24),
    bgBrandSubtle = Color(0xFFE2F7F0),
    borderDefault = Color(0xFFE3E7EB),
    borderStrong = Color(0xFFCBD2D9),
    brandPrimary = Color(0xFF12B48A),
    brandDeep = Color(0xFF0B5E73),
    statusPaused = Color(0xFFC77A0A),
    statusPausedBg = Color(0xFFFFF3DC),
    statusOffline = Color(0xFFD93B41),
    statusOfflineBg = Color(0xFFFFE8E9),
    platformMacos = Color(0xFF6E56F0),
    platformMacosBg = Color(0xFFEEEAFF),
    platformWindows = Color(0xFF1F7AE0),
    platformWindowsBg = Color(0xFFE3F0FF),
    platformAndroid = Color(0xFF2E9E4F),
    platformAndroidBg = Color(0xFFE5F6EA),
    platformIos = Color(0xFFE8632F),
    platformIosBg = Color(0xFFFFEEE6),
    contentImage = Color(0xFFC2408F),
    contentImageBg = Color(0xFFFDE7F3),
)

val DarkColors = LcColors(
    textPrimary = Color(0xFFEEF2F5),
    textSecondary = Color(0xFF9AA6B2),
    textTertiary = Color(0xFF6B7884),
    textBrand = Color(0xFF3DDBB0),
    textOnBrand = Color(0xFF04201A),
    textOnInverse = Color(0xFF0E1A24),
    bgSurface = Color(0xFF141E27),
    bgCanvas = Color(0xFF0B1218),
    bgSubtle = Color(0xFF1C2833),
    bgInverse = Color(0xFFF4F6F8),
    bgBrandSubtle = Color(0xFF0F2E29),
    borderDefault = Color(0xFF24313D),
    borderStrong = Color(0xFF33424F),
    brandPrimary = Color(0xFF2FD3A6),
    brandDeep = Color(0xFF0B5E73),
    statusPaused = Color(0xFFF2B243),
    statusPausedBg = Color(0xFF33260F),
    statusOffline = Color(0xFFFF6B70),
    statusOfflineBg = Color(0xFF3A1719),
    platformMacos = Color(0xFFA594FF),
    platformMacosBg = Color(0xFF241E45),
    platformWindows = Color(0xFF6AAEFF),
    platformWindowsBg = Color(0xFF13263D),
    platformAndroid = Color(0xFF5ED17F),
    platformAndroidBg = Color(0xFF14301D),
    platformIos = Color(0xFFFF9466),
    platformIosBg = Color(0xFF3A1E12),
    contentImage = Color(0xFFF07AC0),
    contentImageBg = Color(0xFF3A1530),
)

/** Logo gradient stops (fixed in both appearances). */
val LogoGradientStart = Color(0xFF22D1A0)
val LogoGradientEnd = Color(0xFF0B5E8A)

/**
 * Text styles of the design system. The system sans-serif stands in for
 * Inter (Android font resources can't use the bundled woff2 files) and the
 * system monospace for Geist Mono.
 */
object LcType {
    private val sans = FontFamily.Default
    val display = TextStyle(fontFamily = sans, fontWeight = FontWeight.Bold, fontSize = 28.sp, lineHeight = 34.sp, letterSpacing = (-0.02).em)
    val title = TextStyle(fontFamily = sans, fontWeight = FontWeight.SemiBold, fontSize = 20.sp, lineHeight = 26.sp, letterSpacing = (-0.01).em)
    val capsule = TextStyle(fontFamily = sans, fontWeight = FontWeight.SemiBold, fontSize = 17.sp, lineHeight = 20.sp, letterSpacing = (-0.005).em)
    val headline = TextStyle(fontFamily = sans, fontWeight = FontWeight.SemiBold, fontSize = 15.sp, lineHeight = 20.sp, letterSpacing = (-0.005).em)
    val body = TextStyle(fontFamily = sans, fontWeight = FontWeight.Normal, fontSize = 14.sp, lineHeight = 20.sp)
    val bodyStrong = TextStyle(fontFamily = sans, fontWeight = FontWeight.Medium, fontSize = 14.sp, lineHeight = 20.sp)
    val caption = TextStyle(fontFamily = sans, fontWeight = FontWeight.Normal, fontSize = 12.sp, lineHeight = 16.sp)
    val captionStrong = TextStyle(fontFamily = sans, fontWeight = FontWeight.Medium, fontSize = 12.sp, lineHeight = 16.sp)
    val section = TextStyle(fontFamily = sans, fontWeight = FontWeight.SemiBold, fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.04.em)
    val code = TextStyle(fontFamily = FontFamily.Monospace, fontWeight = FontWeight.SemiBold, fontSize = 40.sp, lineHeight = 48.sp, letterSpacing = 0.06.em)
    val codeCell = TextStyle(fontFamily = FontFamily.Monospace, fontWeight = FontWeight.SemiBold, fontSize = 24.sp, lineHeight = 30.sp)
}

val LocalLcColors = staticCompositionLocalOf { LightColors }

object Lc {
    val colors: LcColors
        @Composable get() = LocalLcColors.current
}

@Composable
fun LocalClipTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val c = if (dark) DarkColors else LightColors
    // Material components (sheets, dialogs, text fields) pick up the same palette.
    val scheme = if (dark) {
        darkColorScheme(primary = c.brandPrimary, onPrimary = c.textOnBrand, background = c.bgCanvas, surface = c.bgSurface, onSurface = c.textPrimary, onBackground = c.textPrimary, error = c.statusOffline)
    } else {
        lightColorScheme(primary = c.brandPrimary, onPrimary = c.textOnBrand, background = c.bgCanvas, surface = c.bgSurface, onSurface = c.textPrimary, onBackground = c.textPrimary, error = c.statusOffline)
    }
    CompositionLocalProvider(LocalLcColors provides c) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}
