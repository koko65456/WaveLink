package com.wavelink.app.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val Charcoal950 = Color(0xFF0B0B10)
val Charcoal900 = Color(0xFF12121A)
val Charcoal800 = Color(0xFF1A1A26)
val Charcoal700 = Color(0xFF242434)
val WavePurple400 = Color(0xFFA78BFA)
val WavePurple500 = Color(0xFF8B5CF6)
val WavePurple600 = Color(0xFF7C3AED)
val EmeraldStatus = Color(0xFF10B981)
val AmberStatus = Color(0xFFF59E0B)
val RoseError = Color(0xFFF43F5E)

private val DarkScheme = darkColorScheme(
    primary = WavePurple500,
    onPrimary = Color.White,
    primaryContainer = Color(0xFF2E1065),
    onPrimaryContainer = WavePurple400,
    secondary = WavePurple400,
    background = Charcoal950,
    onBackground = Color(0xFFF4F4F5),
    surface = Charcoal900,
    onSurface = Color(0xFFF4F4F5),
    surfaceVariant = Charcoal800,
    onSurfaceVariant = Color(0xFFA1A1AA),
    outline = Charcoal700,
    error = RoseError
)

private val LightScheme = lightColorScheme(
    primary = WavePurple600,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFEDE9FE),
    onPrimaryContainer = Color(0xFF4C1D95),
    secondary = WavePurple500,
    background = Color(0xFFFAFAFC),
    onBackground = Color(0xFF18181B),
    surface = Color.White,
    onSurface = Color(0xFF18181B),
    surfaceVariant = Color(0xFFF4F4F8),
    onSurfaceVariant = Color(0xFF52525B),
    outline = Color(0xFFE4E4E7),
    error = RoseError
)

@Composable
fun WaveLinkTheme(
    darkTheme: Boolean = true,
    content: @Composable () -> Unit
) {
    MaterialTheme(
        colorScheme = if (darkTheme) DarkScheme else LightScheme,
        content = content
    )
}
