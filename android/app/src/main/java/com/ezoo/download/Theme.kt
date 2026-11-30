package com.ezoo.download

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.LayoutDirection
import android.content.Context
import android.content.SharedPreferences
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.compositeOver

/**
 * The look of the first sketches (Cairo, violet to blue), light or dark,
 * with the main color the user picks (the settings: Appearance).
 */
object Ui {
    /** 0: like the phone, 1: light, 2: dark. */
    var mode by mutableIntStateOf(0)
        private set
    /** The phone is in its dark look (MainActivity tells). */
    var systemDark by mutableStateOf(false)
    var accent by mutableIntStateOf(0)
        private set
    private var prefs: SharedPreferences? = null

    val dark: Boolean get() = mode == 2 || (mode == 0 && systemDark)

    /** The main colors: (from, to) of each. */
    val ACCENTS = listOf(
        0xFF6D4AFF to 0xFF3B82F6, // violet (the first one)
        0xFF2563EB to 0xFF06B6D4, // blue
        0xFF059669 to 0xFF22C55E, // green
        0xFFEA580C to 0xFFF59E0B, // orange
        0xFFDB2777 to 0xFFA855F7, // pink
    )

    fun init(ctx: Context) {
        val p = ctx.getSharedPreferences("app", Context.MODE_PRIVATE)
        prefs = p
        mode = p.getInt("themeMode", 0).coerceIn(0, 2)
        accent = p.getInt("accent", 0).coerceIn(0, ACCENTS.size - 1)
    }

    fun pickMode(m: Int) {
        mode = m
        prefs?.edit()?.putInt("themeMode", m)?.apply()
    }

    fun pickAccent(a: Int) {
        accent = a
        prefs?.edit()?.putInt("accent", a)?.apply()
    }

    private fun c(light: Long, dark: Long) = Color(if (this.dark) dark else light)

    val Violet: Color get() = Color(ACCENTS[accent].first)
    val Blue: Color get() = Color(ACCENTS[accent].second)
    val Ink: Color get() = c(0xFF151826, 0xFFE9EBF8)
    val Muted: Color get() = c(0xFF7B80A3, 0xFF9095B8)
    val Label: Color get() = c(0xFF555B80, 0xFFB3B8D6)
    val Page: Color get() = c(0xFFF6F7FB, 0xFF0E1020)
    val Card: Color get() = c(0xFFFFFFFF, 0xFF1A1D33)
    val Line: Color get() = c(0xFFE6E8F2, 0xFF2A2E48)
    val Soft: Color get() = c(0xFFF0F1F8, 0xFF24283F)
    val Chip: Color get() = c(0xFFECEEFA, 0xFF262A44)
    val Track: Color get() = c(0xFFE7E9F5, 0xFF2A2E48)
    val Field: Color get() = c(0xFFFAFBFF, 0xFF161929)
    val FieldLine: Color get() = c(0xFFDFE2F0, 0xFF30344F)
    val Red: Color get() = c(0xFFD03A3A, 0xFFFF6B6B)
    val Green: Color get() = c(0xFF1F9D55, 0xFF34D399)
    val ShieldBg: Color get() = c(0xFFE8F8EE, 0xFF123326)
    val Handle: Color get() = c(0xFFD5D8EA, 0xFF3A3F5C)
    val Disabled: Color get() = c(0xFFB9B3E8, 0xFF3F3A6B)
    val Gradient: Brush get() = Brush.linearGradient(listOf(Violet, Blue))
    val Bar: Brush get() = Brush.horizontalGradient(listOf(Violet, Blue))

    /** A kind's soft color, softer in the dark look. */
    fun tint(light: Color): Color = if (dark) light.copy(alpha = 0.16f).compositeOver(Card) else light

    val Cairo = FontFamily(
        Font(R.font.cairo_400, FontWeight.Normal),
        Font(R.font.cairo_700, FontWeight.Bold),
        Font(R.font.cairo_800, FontWeight.ExtraBold),
    )
}

@Composable
fun EzooTheme(content: @Composable () -> Unit) {
    val base = Typography()
    fun TextStyle.cairo() = copy(fontFamily = Ui.Cairo)
    val type = Typography(
        displayLarge = base.displayLarge.cairo(), displayMedium = base.displayMedium.cairo(),
        displaySmall = base.displaySmall.cairo(), headlineLarge = base.headlineLarge.cairo(),
        headlineMedium = base.headlineMedium.cairo(), headlineSmall = base.headlineSmall.cairo(),
        titleLarge = base.titleLarge.cairo(), titleMedium = base.titleMedium.cairo(),
        titleSmall = base.titleSmall.cairo(), bodyLarge = base.bodyLarge.cairo(),
        bodyMedium = base.bodyMedium.cairo(), bodySmall = base.bodySmall.cairo(),
        labelLarge = base.labelLarge.cairo(), labelMedium = base.labelMedium.cairo(),
        labelSmall = base.labelSmall.cairo(),
    )
    MaterialTheme(
        colorScheme = if (Ui.dark) darkColorScheme(
            primary = Ui.Violet, background = Ui.Page, surface = Ui.Card, onSurface = Ui.Ink, onBackground = Ui.Ink,
            surfaceContainerHigh = Ui.Card, surfaceContainer = Ui.Card, surfaceContainerLow = Ui.Card,
            surfaceContainerHighest = Ui.Soft, onSurfaceVariant = Ui.Label, outline = Ui.FieldLine,
        ) else lightColorScheme(
            primary = Ui.Violet, background = Ui.Page, surface = Color.White,
            onSurface = Ui.Ink, surfaceContainerHigh = Color.White, surfaceContainer = Color.White,
        ),
        typography = type,
    ) {
        // right to left in Arabic, whatever the phone's language
        CompositionLocalProvider(LocalLayoutDirection provides if (L.rtl) LayoutDirection.Rtl else LayoutDirection.Ltr, content = content)
    }
}
