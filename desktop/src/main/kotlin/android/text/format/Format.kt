@file:Suppress("UNUSED_PARAMETER")
package android.text.format

import android.content.Context

object Formatter {
    private fun format(bytes: Long, digits: Int): String {
        var v = bytes.toDouble(); var i = 0
        val units = listOf("B", "KB", "MB", "GB", "TB")
        while (v >= 1000 && i < units.lastIndex) { v /= 1024; i++ }
        return if (i == 0) "$bytes B" else "%.${if (v < 10) digits else (digits - 1).coerceAtLeast(0)}f %s".format(v, units[i])
    }
    fun formatFileSize(context: Context, bytes: Long) = format(bytes, 2)
    fun formatShortFileSize(context: Context, bytes: Long) = format(bytes, 1)
}

object DateFormat {
    fun getMediumDateFormat(context: Context): java.text.DateFormat = java.text.DateFormat.getDateInstance(java.text.DateFormat.MEDIUM)
    fun getTimeFormat(context: Context): java.text.DateFormat = java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT)
}
