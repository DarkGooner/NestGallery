package com.nestgallery.viewer.data

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import com.nestgallery.viewer.data.face.QueryFace

/**
 * Where the phone app and the Windows app (desktop/) differ. The Windows build compiles the same sources with its own
 * version of this file (desktop/src/main/kotlin/.../data/PlatformFeatures.kt); on the phone every hook does nothing.
 */
object Platform {
    const val desktop = false

    /** Photos per row the gallery timeline steps through, and what a fresh install starts with. */
    val columnSteps = listOf(2, 3, 4, 5, 7)
    const val defaultColumns = 4

    /** What the storage root is called in breadcrumbs. */
    val rootLabel: String get() = "Storage"

    /** Characters a file name can't contain here. */
    const val illegalNameChars = "/"

    /** Windows: starts the local NVIDIA face server and returns its address. The phone uses the address in Settings. */
    @Suppress("RedundantSuspendModifier")
    suspend fun startFaceServer(): String = error("Windows only")

    /** Folders no screen lists (Windows: system folders and the app's own data). */
    @Suppress("UNUSED_PARAMETER")
    fun neverList(file: java.io.File) = false

    fun toggleFullscreen() {}
}

/** What the keyboard asks of a viewer / player (Windows only). */
enum class NavKey { PREVIOUS, NEXT, FIRST, LAST, PLAY_PAUSE, SEEK_BACK, SEEK_FORWARD, VOLUME_UP, VOLUME_DOWN, MUTE, ZOOM_IN, ZOOM_OUT, ZOOM_RESET, INFO, DELETE }

/** Calls [handler] for keyboard keys while composed and [enabled]; return true if the key was used. The last one composed is asked first. */
@Suppress("UNUSED_PARAMETER")
@Composable
fun OnNavKey(enabled: Boolean = true, handler: (NavKey) -> Boolean) {}

/** Mouse wheel over this element: [onWheel] gets the notches (up = positive) and the pointer position. */
@Suppress("UNUSED_PARAMETER")
fun Modifier.onMouseWheel(ctrlOnly: Boolean = false, onWheel: (Float, Offset) -> Unit): Modifier = this

/** Right mouse button. */
@Suppress("UNUSED_PARAMETER")
fun Modifier.onRightClick(onClick: () -> Unit): Modifier = this

/** A person query photo analysed off the device; null = analyse it here. */
@Suppress("UNUSED_PARAMETER", "RedundantSuspendModifier")
internal suspend fun analyzeQueryRemotely(bitmap: android.graphics.Bitmap): List<QueryFace>? = null
