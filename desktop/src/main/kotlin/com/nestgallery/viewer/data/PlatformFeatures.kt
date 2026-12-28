package com.nestgallery.viewer.data

import android.graphics.Bitmap
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.isCtrlPressed
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerInput
import com.nestgallery.viewer.data.face.FaceAligner
import com.nestgallery.viewer.data.face.QueryFace
import com.nestgallery.viewer.data.face.RemoteFaceAnalyzer
import com.nestgallery.viewer.platform.AppDirs
import com.nestgallery.viewer.platform.FaceServer
import com.nestgallery.viewer.platform.FullScreen
import com.nestgallery.viewer.platform.Mount
import com.nestgallery.viewer.platform.NavKeys
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/** Windows version of the phone's PlatformFeatures.kt. */
object Platform {
    const val desktop = true
    val columnSteps = listOf(3, 4, 5, 6, 8, 10, 12, 16)
    const val defaultColumns = 8
    val rootLabel: String get() = "All folders"

    /** The top level: not a real folder, it lists what is mounted. */
    fun isMountsRoot(dir: File) = dir.path == Mount.TOP.path
    fun mountedFolders(): List<File> = Mount.folders.value
    fun isMounted(dir: File) = dir in Mount.folders.value
    fun mountLabel(dir: File): String = Mount.label(dir)
    fun unmount(dir: File) = com.nestgallery.viewer.ui.desktop.unmountFolder(dir)
    fun scopeRoots(folderPath: String): List<String> =
        if (folderPath == Mount.TOP.path) Mount.folders.value.map { it.path } else listOf(folderPath)
    internal fun libraryScope(): PathScope? = PathScope(Mount.folders.value.map { it.path })
    const val illegalNameChars = "\\/:*?\"<>|"

    suspend fun startFaceServer(): String = FaceServer.start()

    private val systemFolders = setOf("\$recycle.bin", "system volume information", FaceServer.FOLDER_NAME.lowercase())
    fun neverList(file: File) = file.name.lowercase() in systemFolders || file.path == AppDirs.home.path

    fun toggleFullscreen() = FullScreen.toggle()
}

enum class NavKey { PREVIOUS, NEXT, FIRST, LAST, PLAY_PAUSE, SEEK_BACK, SEEK_FORWARD, VOLUME_UP, VOLUME_DOWN, MUTE, ZOOM_IN, ZOOM_OUT, ZOOM_RESET, INFO, DELETE }

@Composable
fun OnNavKey(enabled: Boolean = true, handler: (NavKey) -> Boolean) {
    val latest by rememberUpdatedState(handler)
    val entry = remember { NavKeys.Entry(enabled) { latest(it) } }
    entry.enabled = enabled
    DisposableEffect(Unit) { NavKeys.add(entry); onDispose { NavKeys.remove(entry) } }
}

// Initial pass: with Ctrl held the grid underneath must not scroll as well.
fun Modifier.onMouseWheel(ctrlOnly: Boolean = false, onWheel: (Float, Offset) -> Unit): Modifier = pointerInput(ctrlOnly) {
    awaitPointerEventScope {
        while (true) {
            val e = awaitPointerEvent(PointerEventPass.Initial)
            if (e.type != PointerEventType.Scroll || (ctrlOnly && !e.keyboardModifiers.isCtrlPressed)) continue
            val c = e.changes.firstOrNull() ?: continue
            if (c.scrollDelta.y != 0f) { onWheel(-c.scrollDelta.y, c.position); c.consume() }
        }
    }
}

fun Modifier.onRightClick(onClick: () -> Unit): Modifier = this.then(Modifier.pointerInput(onClick) {
    awaitPointerEventScope {
        while (true) {
            val e = awaitPointerEvent()
            if (e.type == PointerEventType.Press && e.buttons.isSecondaryPressed) { e.changes.forEach { it.consume() }; onClick() }
        }
    }
})

/** "Find by face": the local NVIDIA engine finds and embeds the faces; the crops shown are cut here. */
internal suspend fun analyzeQueryRemotely(bitmap: Bitmap): List<QueryFace>? = withContext(Dispatchers.IO) {
    val jpeg = java.io.ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.JPEG, 95, it) }.toByteArray()
    RemoteFaceAnalyzer(FaceServer.start()).analyze(jpeg).take(12).map { f ->
        val lm = FloatArray(10) { f.landmarksNorm[it] * if (it % 2 == 0) bitmap.width else bitmap.height }
        QueryFace(alignedCrop(bitmap, lm), f.embedding)
    }
}

private fun alignedCrop(src: Bitmap, landmarks: FloatArray): Bitmap = FaceAligner.align(src, landmarks)
