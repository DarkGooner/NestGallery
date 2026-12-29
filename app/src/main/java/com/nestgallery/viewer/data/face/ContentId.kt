package com.nestgallery.viewer.data.face

import java.io.File
import java.security.MessageDigest

/**
 * What a photo *is*, whatever its name, folder or date: a hash of all its bytes. Equal ids = the same file, also when one
 * copy was extracted, downloaded again or sits inside a Ren'Py archive. The whole file is read (visual novels are full
 * of near-identical pictures), which costs far less than decoding it.
 */
object ContentId {
    fun of(bytes: ByteArray): String = hex(MessageDigest.getInstance("SHA-256").digest(bytes))

    /** Null if [file] can't be read. */
    fun of(file: File): String? = try {
        val md = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(256 * 1024)
        file.inputStream().use { s -> while (true) { val n = s.read(buf); if (n < 0) break; md.update(buf, 0, n) } }
        hex(md.digest())
    } catch (e: Exception) { null }

    /** 128 bits are plenty for telling files apart. */
    private fun hex(digest: ByteArray): String {
        val out = StringBuilder(32)
        for (i in 0 until 16) { val b = digest[i].toInt() and 0xFF; out.append(DIGITS[b shr 4]).append(DIGITS[b and 15]) }
        return out.toString()
    }
    private const val DIGITS = "0123456789abcdef"
}
