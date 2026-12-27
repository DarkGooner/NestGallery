package androidx.compose.ui.platform

import android.content.Context
import android.view.View
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.compositionLocalOf

val LocalContext = staticCompositionLocalOf { Context.app }
val LocalView = staticCompositionLocalOf { View(Context.app) }
class Configuration(val screenWidthDp: Int, val screenHeightDp: Int)
/** The size of the content area (without the side rail), kept up to date by the main window. */
val LocalConfiguration = compositionLocalOf { Configuration(1200, 760) }
