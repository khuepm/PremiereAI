package ai.premiere.app.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Obsidian Flow tokens (ui/stitch_video/obsidian_flow/DESIGN.md, crates/app/src/theme.rs).
 * No-Line rule: sections are separated by tonal surface shifts, never 1px borders.
 */
object Obsidian {
    val Surface = Color(0xFF0E0E0E)
    val SurfaceLowest = Color(0xFF000000)
    val SurfaceLow = Color(0xFF131313)
    val SurfaceContainer = Color(0xFF1A1A1A)
    val SurfaceHigh = Color(0xFF20201F)
    val SurfaceHighest = Color(0xFF262626)
    val SurfaceBright = Color(0xFF2C2C2C)
    val OnSurface = Color(0xFFF4F4F4)
    val OnSurfaceVariant = Color(0xFFADAAAA)
    val OutlineVariant = Color(0xFF484847)
    val Primary = Color(0xFFB6A0FF)
    val PrimaryDim = Color(0xFF7E51FF)
    val OnPrimary = Color(0xFF340090)
    val Secondary = Color(0xFF00E3FD)
    val SecondaryContainer = Color(0xFF006875)
    val Tertiary = Color(0xFFFF96BB)
    val Error = Color(0xFFFF6E84)

    /** Primary CTA gradient (135 degrees, primary -> primary-dim). */
    val PrimaryGradient = Brush.linearGradient(listOf(Primary, PrimaryDim))

    /** Progress gradient (primary -> secondary). */
    val ProgressGradient = Brush.horizontalGradient(listOf(Primary, Secondary))

    /** Glass material for AI surfaces: surface-variant at 60%. */
    val Glass = SurfaceHighest.copy(alpha = 0.6f)

    /** Ghost border, only where a border is unavoidable. */
    val GhostBorder = OutlineVariant.copy(alpha = 0.15f)

    val RadiusMd = 12.dp
    val RadiusLg = 16.dp
    val RadiusXl = 24.dp
}

// Manrope / Inter are not bundled yet: the platform sans-serif stands in.
private val Headline = FontFamily.SansSerif
private val Body = FontFamily.SansSerif

private val typography = Typography(
    headlineMedium = TextStyle(fontFamily = Headline, fontWeight = FontWeight.Bold, fontSize = 26.sp),
    headlineSmall = TextStyle(fontFamily = Headline, fontWeight = FontWeight.Bold, fontSize = 22.sp),
    titleLarge = TextStyle(fontFamily = Headline, fontWeight = FontWeight.SemiBold, fontSize = 20.sp),
    titleMedium = TextStyle(fontFamily = Headline, fontWeight = FontWeight.SemiBold, fontSize = 16.sp),
    bodyLarge = TextStyle(fontFamily = Body, fontSize = 16.sp),
    bodyMedium = TextStyle(fontFamily = Body, fontSize = 14.sp),
    bodySmall = TextStyle(fontFamily = Body, fontSize = 12.sp),
    labelLarge = TextStyle(fontFamily = Body, fontWeight = FontWeight.SemiBold, fontSize = 14.sp),
    labelSmall = TextStyle(fontFamily = Body, fontWeight = FontWeight.SemiBold, fontSize = 11.sp, letterSpacing = 1.5.sp),
)

@Composable
fun PremiereTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Obsidian.Primary,
            onPrimary = Obsidian.OnPrimary,
            secondary = Obsidian.Secondary,
            tertiary = Obsidian.Tertiary,
            background = Obsidian.Surface,
            onBackground = Obsidian.OnSurface,
            surface = Obsidian.Surface,
            onSurface = Obsidian.OnSurface,
            surfaceVariant = Obsidian.SurfaceHighest,
            onSurfaceVariant = Obsidian.OnSurfaceVariant,
            surfaceContainer = Obsidian.SurfaceContainer,
            surfaceContainerHigh = Obsidian.SurfaceHigh,
            surfaceContainerHighest = Obsidian.SurfaceHighest,
            surfaceContainerLow = Obsidian.SurfaceLow,
            outline = Obsidian.OutlineVariant,
            outlineVariant = Obsidian.OutlineVariant,
            error = Obsidian.Error,
        ),
        typography = typography,
        content = content,
    )
}
