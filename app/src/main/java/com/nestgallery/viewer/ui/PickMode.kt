package com.nestgallery.viewer.ui

import android.app.Activity
import android.content.ClipData
import android.content.Intent
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.Composable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.mutableStateListOf
import androidx.core.content.FileProvider
import com.nestgallery.viewer.data.DocEntry
import java.io.File

/**
 * Another app asked for a photo / video (ACTION_GET_CONTENT or ACTION_PICK, e.g. from Android's photo picker "From
 * your apps" or a chat app's attach button). The whole app works as usual (gallery, explorer, folders, people found by
 * the face scan ...), but tapping a photo in any grid selects it instead of opening it ([tap]): a single pick keeps only
 * the latest one, a multiple pick toggles. [picked] holds the choice until Done in the bottom bar.
 */
class PickRequest(private val mimeTypes: List<String>, val multiple: Boolean) {
    val picked = mutableStateListOf<File>()

    /** What the caller asked for, for the hint bar: "photos", "videos" or "photos and videos". */
    val what: String = when {
        mimeTypes.isNotEmpty() && mimeTypes.all { it.startsWith("image/") } -> "photos"
        mimeTypes.isNotEmpty() && mimeTypes.all { it.startsWith("video/") } -> "videos"
        else -> "photos and videos"
    }

    fun accepts(entry: DocEntry): Boolean {
        if (mimeTypes.isEmpty()) return true
        val ext = entry.file.extension.lowercase()
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
            ?: if (entry.isVideo) "video/x-unknown" else "image/x-unknown"
        return mimeTypes.any { want ->
            want == "*/*" || want == mime ||
                (want.endsWith("/*") && mime.substringBefore('/') == want.substringBefore('/'))
        }
    }

    fun toggle(file: File) { if (!picked.remove(file)) picked.add(file) }

    /** A tap on a photo while picking: single pick = this one replaces the previous, multiple = toggle. */
    fun tap(entry: DocEntry, context: android.content.Context) {
        if (!accepts(entry)) {
            Toast.makeText(context, "The other app asked for $what only", Toast.LENGTH_SHORT).show(); return
        }
        if (multiple) toggle(entry.file)
        else if (entry.file in picked) picked.clear()
        else { picked.clear(); picked.add(entry.file) }
    }

    companion object {
        /** The pick request in [intent], or null when the app was just opened. */
        fun from(intent: Intent?): PickRequest? {
            if (intent == null) return null
            if (intent.action != Intent.ACTION_GET_CONTENT && intent.action != Intent.ACTION_PICK) return null
            val types = buildList {
                intent.getStringArrayExtra(Intent.EXTRA_MIME_TYPES)?.let { addAll(it) }
                // ACTION_PICK on MediaStore's images / videos: the type is "vnd.android.cursor.dir/image"
                intent.type?.let { add(it) }
            }.mapNotNull { t ->
                when {
                    t.startsWith("vnd.android.cursor.dir/image") -> "image/*"
                    t.startsWith("vnd.android.cursor.dir/video") -> "video/*"
                    t.startsWith("image/") || t.startsWith("video/") || t == "*/*" -> t
                    else -> null
                }
            }.distinct().let { list -> if ("*/*" in list) emptyList() else list }
            val dataType = intent.data?.toString().orEmpty()
            val fromUri = when {
                types.isNotEmpty() -> types
                "images" in dataType -> listOf("image/*")
                "video" in dataType -> listOf("video/*")
                else -> emptyList()
            }
            return PickRequest(fromUri, intent.getBooleanExtra(Intent.EXTRA_ALLOW_MULTIPLE, false))
        }
    }
}

val LocalPick = compositionLocalOf<PickRequest?> { null }

/** Hands [files] to the app that asked (read-only content:// URIs from the app's FileProvider) and closes. */
fun Activity.returnPicked(files: List<File>) {
    val authority = packageName + ".files"
    val uris = try {
        files.filter { it.isFile }.map { FileProvider.getUriForFile(this, authority, it) }
    } catch (e: IllegalArgumentException) {
        Toast.makeText(this, "This file can't be shared", Toast.LENGTH_SHORT).show(); return
    }
    if (uris.isEmpty()) return
    val result = Intent().apply {
        data = uris[0]
        clipData = ClipData.newRawUri(null, uris[0]).apply { uris.drop(1).forEach { addItem(ClipData.Item(it)) } }
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    setResult(Activity.RESULT_OK, result)
    finish()
}

/** The activity behind a Compose [android.content.Context] (it can be wrapped, e.g. by the theme). */
fun android.content.Context.hostActivity(): Activity? {
    var c: android.content.Context? = this
    while (c is android.content.ContextWrapper) { if (c is Activity) return c; c = c.baseContext }
    return null
}

/** On a photo tile while picking for another app: the selection ring / check (and tint when chosen); nothing otherwise. */
@Composable
fun BoxScope.PickMark(entry: DocEntry, alignment: Alignment = Alignment.TopStart, padding: Dp = 4.dp) {
    val pick = LocalPick.current ?: return
    if (!pick.accepts(entry)) return
    val on = entry.file in pick.picked
    if (on) Box(Modifier.matchParentSize().background(MaterialTheme.colorScheme.primary.copy(alpha = 0.3f)))
    SelectMark(on, onDark = true, modifier = Modifier.align(alignment).padding(padding))
}
