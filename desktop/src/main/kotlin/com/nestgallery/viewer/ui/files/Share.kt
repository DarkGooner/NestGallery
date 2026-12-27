package com.nestgallery.viewer.ui.files

import android.content.Context
import android.widget.Toast
import java.awt.Desktop
import java.awt.Toolkit
import java.awt.datatransfer.DataFlavor
import java.awt.datatransfer.Transferable
import java.awt.datatransfer.UnsupportedFlavorException
import java.io.File

/** "Share" on Windows: the files go to the clipboard, ready to paste into a chat, a mail or an Explorer window. */
fun shareFiles(context: Context, files: List<File>) {
    val list = files.filter { it.exists() }
    if (list.isEmpty()) return
    try {
        Toolkit.getDefaultToolkit().systemClipboard.setContents(object : Transferable {
            override fun getTransferDataFlavors() = arrayOf(DataFlavor.javaFileListFlavor)
            override fun isDataFlavorSupported(f: DataFlavor) = f == DataFlavor.javaFileListFlavor
            override fun getTransferData(f: DataFlavor): Any = if (isDataFlavorSupported(f)) list else throw UnsupportedFlavorException(f)
        }, null)
        val what = if (list.size == 1) list[0].name else "${list.size} files"
        Toast.makeText(context, "$what copied. Paste with Ctrl+V in a chat, a mail or a folder", Toast.LENGTH_LONG).show()
    } catch (e: Exception) {
        Toast.makeText(context, "The clipboard is busy, try again", Toast.LENGTH_SHORT).show()
    }
}

/** Opens a non-media file with its default program. */
suspend fun openExternally(context: Context, file: File) {
    val f = onDisk(listOf(file)).firstOrNull()
    if (f == null) { Toast.makeText(context, "Couldn't read ${file.name}", Toast.LENGTH_SHORT).show(); return }
    try { Desktop.getDesktop().open(f) } catch (e: Exception) {
        Toast.makeText(context, "No program can open ${f.name}", Toast.LENGTH_SHORT).show()
    }
}
