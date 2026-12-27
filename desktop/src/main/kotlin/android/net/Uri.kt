package android.net

import java.io.File

class Uri(val file: File?) {
    override fun toString() = file?.toURI()?.toString() ?: ""
    override fun equals(other: Any?) = other is Uri && other.file == file
    override fun hashCode() = file.hashCode()
    companion object { fun fromFile(f: File) = Uri(f) }
}
