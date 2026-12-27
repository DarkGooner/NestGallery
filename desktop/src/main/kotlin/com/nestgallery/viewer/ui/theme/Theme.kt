package com.nestgallery.viewer.ui.theme

import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.Color

private val scheme = darkColorScheme(
    primary = Color(0xFF6FD3C7), onPrimary = Color(0xFF04211D),
    background = Color(0xFF0B0E11), onBackground = Color(0xFFE7ECEF),
    surface = Color(0xFF14181D), onSurface = Color(0xFFE7ECEF),
    surfaceVariant = Color(0xFF1B2027), onSurfaceVariant = Color(0xFF8A94A0), outline = Color(0xFF2A3038)
)

@Composable
fun NestGalleryTheme(content: @Composable () -> Unit) = MaterialTheme(colorScheme = scheme, typography = NestTypography) {
    CompositionLocalProvider(LocalContentColor provides scheme.onBackground, content = content)
}
