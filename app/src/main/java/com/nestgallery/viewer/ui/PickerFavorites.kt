package com.nestgallery.viewer.ui

import android.content.Context
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/**
 * Android's own photo picker (what Chrome / Firefox / most apps open for "choose a photo") can't list other apps, but
 * it shows the system "Favourites" album. Marking a person's photos as favourites there (MediaStore's IS_FAVORITE,
 * no copies) makes them one tap away in any photo picker: Collections -> Favourites. Android asks the user to confirm
 * each change (one dialog per batch).
 */
object PickerFavorites {
    private const val MAX_PER_REQUEST = 3000

    /** MediaStore content URIs of [files] (photos and videos MediaStore knows about; others are skipped). */
    fun mediaUris(context: Context, files: List<File>): List<Uri> {
        val byPath = files.map { it.absolutePath }.distinct()
        val out = ArrayList<Uri>(byPath.size)
        val table = MediaStore.Files.getContentUri("external")
        for (chunk in byPath.chunked(400)) {
            val where = "${MediaStore.MediaColumns.DATA} IN (${chunk.joinToString(",") { "?" }})"
            context.contentResolver.query(
                table,
                arrayOf(MediaStore.MediaColumns._ID, MediaStore.Files.FileColumns.MEDIA_TYPE),
                where, chunk.toTypedArray(), null
            )?.use { c ->
                while (c.moveToNext()) {
                    val id = c.getLong(0)
                    when (c.getInt(1)) {
                        MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE ->
                            out.add(Uri.withAppendedPath(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id.toString()))
                        MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO ->
                            out.add(Uri.withAppendedPath(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, id.toString()))
                    }
                }
            }
        }
        return out
    }

    val supported: Boolean get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R
}

/**
 * Returns `set(files, favourite)`: asks Android (its confirmation dialog) to add [files] to, or remove them from, the
 * Favourites album that photo pickers show. Large sets go in batches of a few thousand, one dialog each.
 */
@Composable
fun rememberPickerFavorites(): (List<File>, Boolean) -> Unit {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var pending by remember { mutableStateOf<List<List<Uri>>>(emptyList()) }
    var adding by remember { mutableStateOf(true) }
    var done by remember { mutableStateOf(0) }

    lateinit var next: () -> Unit
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.StartIntentSenderForResult()) { result ->
        if (result.resultCode == android.app.Activity.RESULT_OK) {
            done += pending.firstOrNull()?.size ?: 0
            pending = pending.drop(1)
            if (pending.isNotEmpty()) next()
            else Toast.makeText(
                context,
                if (adding) "$done added to Favourites. In a photo picker: Collections > Favourites"
                else "$done removed from Favourites",
                Toast.LENGTH_LONG
            ).show()
        } else {
            pending = emptyList()
        }
    }
    next = {
        val batch = pending.firstOrNull()
        if (batch != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val pi = MediaStore.createFavoriteRequest(context.contentResolver, batch, adding)
            launcher.launch(IntentSenderRequest.Builder(pi.intentSender).build())
        }
    }

    return remember {
        { files, favourite ->
            if (!PickerFavorites.supported) {
                Toast.makeText(context, "Needs Android 11 or newer", Toast.LENGTH_SHORT).show()
            } else scope.launch {
                val uris = withContext(Dispatchers.IO) { PickerFavorites.mediaUris(context, files) }
                if (uris.isEmpty()) {
                    Toast.makeText(context, "These photos aren't in Android's media library (hidden or .nomedia folder)", Toast.LENGTH_LONG).show()
                    return@launch
                }
                adding = favourite
                done = 0
                pending = uris.chunked(3000)
                next()
            }
        }
    }
}
