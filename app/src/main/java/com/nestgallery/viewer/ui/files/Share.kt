package com.nestgallery.viewer.ui.files

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.core.content.FileProvider
import java.io.File

/** The system share sheet for [files] (folders are skipped), as read-only content:// URIs from the app's FileProvider. */
fun shareFiles(context: Context, files: List<File>) {
    val shareable = files.filter { it.isFile }
    if (shareable.isEmpty()) { Toast.makeText(context, "Folders can't be shared", Toast.LENGTH_SHORT).show(); return }
    val authority = context.packageName + ".files"
    val uris = try {
        ArrayList(shareable.map { FileProvider.getUriForFile(context, authority, it) })
    } catch (e: IllegalArgumentException) {
        Toast.makeText(context, "These files can't be shared", Toast.LENGTH_SHORT).show(); return
    }
    val types = shareable.map { MimeTypeMap.getSingleton().getMimeTypeFromExtension(it.extension.lowercase()) ?: "*/*" }.distinct()
    val type = types.singleOrNull() ?: types.map { it.substringBefore('/') }.distinct().singleOrNull()?.let { "$it/*" } ?: "*/*"
    val send = if (uris.size == 1) Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, uris[0])
    else Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
    send.type = type
    send.clipData = ClipData.newRawUri(null, uris[0]).apply { uris.drop(1).forEach { addItem(ClipData.Item(it)) } }
    send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    try {
        context.startActivity(Intent.createChooser(send, null))
    } catch (e: Exception) {
        Toast.makeText(context, "No app to share with", Toast.LENGTH_SHORT).show()
    }
}

/** Opens a non-media file (text, audio, a script ...) in another app, through the app's FileProvider. */
suspend fun openExternally(context: Context, file: File) {
    val f = onDisk(listOf(file)).firstOrNull()
    if (f == null) { Toast.makeText(context, "Couldn't read ${file.name}", Toast.LENGTH_SHORT).show(); return }
    val uri = try {
        FileProvider.getUriForFile(context, context.packageName + ".files", f)
    } catch (e: IllegalArgumentException) {
        Toast.makeText(context, "This file can't be opened", Toast.LENGTH_SHORT).show(); return
    }
    val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(f.extension.lowercase()) ?: "*/*"
    val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    try {
        context.startActivity(Intent.createChooser(view, f.name))
    } catch (e: Exception) {
        Toast.makeText(context, "No app can open ${f.name}", Toast.LENGTH_SHORT).show()
    }
}
