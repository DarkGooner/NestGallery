package com.nestgallery.viewer.platform

import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asComposeImageBitmap
import com.nestgallery.viewer.data.isMediaPath
import com.nestgallery.viewer.data.rpa.RpaFs
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import org.jetbrains.skia.Bitmap
import org.jetbrains.skia.Canvas
import org.jetbrains.skia.Codec
import org.jetbrains.skia.ColorAlphaType
import org.jetbrains.skia.ColorType
import org.jetbrains.skia.Data
import org.jetbrains.skia.EncodedImageFormat
import org.jetbrains.skia.FilterMipmap
import org.jetbrains.skia.FilterMode
import org.jetbrains.skia.Image
import org.jetbrains.skia.ImageInfo
import org.jetbrains.skia.MipmapMode
import org.jetbrains.skia.Rect
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** Decoding (Skia), the thumbnail cache on disk, and an in-memory cache of what was drawn recently. */
object Pictures {
    private val videoExt = setOf("jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "heif", "ico")
    fun isVideo(f: File) = f.extension.lowercase() !in videoExt && isMediaPath(f.path)

    /** The file's bytes in a format Skia reads (HEIC goes through Windows' own decoder), or null. */
    fun readSupported(f: File): ByteArray? = try {
        when {
            !f.isFile || f.length() == 0L -> null
            f.extension.lowercase() in setOf("heic", "heif") -> HeicConverter.toJpeg(f)
            else -> f.readBytes()
        }
    } catch (e: java.io.IOException) { null }

    private fun info(w: Int, h: Int) = ImageInfo(w, h, ColorType.BGRA_8888, ColorAlphaType.PREMUL)

    /**
     * Decodes [codec]'s first frame to about [w] x [h] (stored orientation), upright. JPEGs are decoded straight at a
     * reduced size (n/8) when that is enough, which costs a fraction of a full decode. Closes [codec].
     */
    fun decodeUpright(codec: Codec, w: Int, h: Int): Bitmap {
        val cw = codec.width; val ch = codec.height
        var src: Bitmap? = null
        if (codec.encodedImageFormat == EncodedImageFormat.JPEG && w * 2 <= cw) {
            for (n in intArrayOf(1, 2, 4)) {
                val sw = ceil(cw * n / 8.0).toInt(); val sh = ceil(ch * n / 8.0).toInt()
                if (sw < w || sh < h) continue
                val b = Bitmap().apply { allocPixels(info(sw, sh)) }
                try { codec.readPixels(b); src = b } catch (e: Exception) { b.close() }
                if (src != null) break
            }
        }
        val full = src ?: Bitmap().apply { allocPixels(info(cw, ch)); try { codec.readPixels(this) } catch (e: Exception) { close(); throw e } }
        val origin = codec.encodedOrigin
        codec.close()
        val upright = origin == org.jetbrains.skia.EncodedOrigin.TOP_LEFT
        if (upright && full.width == w && full.height == h) return full.also { it.setImmutable() }
        val swap = origin.swapsWidthHeight()
        val out = Bitmap().apply { allocPixels(if (swap) info(h, w) else info(w, h)); erase(0) }
        val c = Canvas(out)
        if (!upright) c.concat(origin.toMatrix(if (swap) h else w, if (swap) w else h))
        val img = Image.makeFromBitmap(full.also { it.setImmutable() })
        val sampling = if (full.width > w * 2) FilterMipmap(FilterMode.LINEAR, MipmapMode.LINEAR) else FilterMipmap(FilterMode.LINEAR, MipmapMode.NONE)
        c.drawImageRect(img, Rect.makeWH(full.width.toFloat(), full.height.toFloat()), Rect.makeWH(w.toFloat(), h.toFloat()), sampling, null, true)
        img.close(); c.close(); full.close()
        out.setImmutable()
        return out
    }

    /** Decoded so that it covers ([crop]) or fits in [boxW] x [boxH]; never enlarged. */
    private fun decodeFor(f: File, boxW: Int, boxH: Int, crop: Boolean): Bitmap? {
        val bytes = readSupported(f) ?: return null
        val codec = Codec.makeFromData(Data.makeFromBytes(bytes))
        val swap = codec.encodedOrigin.swapsWidthHeight()
        val w = if (swap) codec.height else codec.width; val h = if (swap) codec.width else codec.height
        val kx = boxW.toFloat() / w; val ky = boxH.toFloat() / h
        val k = min(1f, if (crop) max(kx, ky) else min(kx, ky))
        return decodeUpright(codec, max(1, (codec.width * k).roundToInt()), max(1, (codec.height * k).roundToInt()))
    }

    // ---- memory cache --------------------------------------------------------------------------------------------------

    private val maxBytes = Runtime.getRuntime().maxMemory() / 4
    private var bytes = 0L
    private val memory = LinkedHashMap<String, ImageBitmap>(256, 0.75f, true)

    fun cached(key: String): ImageBitmap? = synchronized(memory) { memory[key] }

    private fun remember(key: String, img: ImageBitmap) = synchronized(memory) {
        memory.put(key, img)?.let { bytes -= it.width * it.height * 4L }
        bytes += img.width * img.height * 4L
        val it = memory.entries.iterator()
        while (bytes > maxBytes && it.hasNext()) { val e = it.next(); bytes -= e.value.width * e.value.height * 4L; it.remove() }
    }

    fun clearMemory() = synchronized(memory) { memory.clear(); bytes = 0 }

    // ---- thumbnails ----------------------------------------------------------------------------------------------------

    val thumbDir = File(AppDirs.cache, "thumbs")
    /** Two sizes only, so changing the column count mostly reuses what is there. */
    fun bucket(px: Int) = if (px <= 320) 320 else 640

    @OptIn(ExperimentalCoroutinesApi::class)
    private val thumbs = Dispatchers.IO.limitedParallelism((Runtime.getRuntime().availableProcessors() - 1).coerceIn(2, 8))
    /** VLC starts a player per frame grab: two at once is plenty. */
    @OptIn(ExperimentalCoroutinesApi::class)
    private val videos = Dispatchers.IO.limitedParallelism(2)
    @OptIn(ExperimentalCoroutinesApi::class)
    private val large = Dispatchers.IO.limitedParallelism(3)
    private val broken = ConcurrentHashMap.newKeySet<String>()

    private fun stamp(f: File) = "${f.path}|${f.length()}|${f.lastModified()}"
    private fun thumbFile(stamp: String, bucket: Int): File {
        val h = MessageDigest.getInstance("SHA-1").digest(stamp.toByteArray()).joinToString("") { "%02x".format(it) }.take(24)
        return File(thumbDir, "${h.take(2)}/$h-$bucket.jpg")
    }

    /** A thumbnail whose shorter side is at least [bucket] px (photo or video), from memory, disk or the original. */
    suspend fun thumbnail(f: File, bucket: Int): ImageBitmap? {
        val key = "${f.path}:$bucket"
        cached(key)?.let { return it }
        return withContext(if (isVideo(f)) videos else thumbs) {
            currentCoroutineContext().ensureActive()                  // scrolled away while waiting for its turn
            cached(key)?.let { return@withContext it }
            if (!RpaFs.ensure(f)) return@withContext null
            val stamp = stamp(f)
            if (stamp in broken) return@withContext null
            val disk = thumbFile(stamp, bucket)
            val inApp = f.path.startsWith(AppDirs.files.path)          // face covers: already small files of ours
            val bmp = try {
                if (disk.isFile) runCatching { decodeFor(disk, 100_000, 100_000, true) }.getOrNull() ?: make(f, bucket) else make(f, bucket)
            } catch (e: kotlinx.coroutines.CancellationException) { throw e } catch (e: Throwable) { null }
            if (bmp == null) { broken.add(stamp); return@withContext null }
            if (!disk.isFile && !inApp) runCatching { save(bmp, disk) }
            bmp.asComposeImageBitmap().also { remember(key, it) }
        }
    }

    private fun make(f: File, bucket: Int): Bitmap? =
        if (isVideo(f)) VideoFrames.grab(f, bucket) else decodeFor(f, bucket, bucket, crop = true)

    private fun save(b: Bitmap, out: File) {
        // JPEG has no alpha: transparent pictures get the grid's dark background
        val flat = if (b.computeIsOpaque()) b else Bitmap().apply {
            allocPixels(info(b.width, b.height)); erase(0xFF1B2027.toInt())
            Canvas(this).drawImage(Image.makeFromBitmap(b), 0f, 0f)
            setImmutable()
        }
        val img = Image.makeFromBitmap(flat)
        val data = img.encodeToData(EncodedImageFormat.JPEG, 82) ?: return
        img.close()
        out.parentFile.mkdirs()
        val tmp = File.createTempFile("thumb", ".tmp", out.parentFile)
        tmp.writeBytes(data.bytes)
        if (!tmp.renameTo(out)) tmp.delete()
    }

    fun thumbCacheBytes(): Long = thumbDir.walkTopDown().filter { it.isFile }.sumOf { it.length() }
    fun clearThumbCache() { thumbDir.deleteRecursively(); clearMemory(); broken.clear() }

    // ---- the viewer ----------------------------------------------------------------------------------------------------

    /** The photo decoded to fit [w] x [h] (larger than the window, so zooming in stays sharp). */
    suspend fun large(f: File, w: Int, h: Int): ImageBitmap? {
        val key = "${f.path}:$w:$h"
        cached(key)?.let { return it }
        return withContext(large) {
            currentCoroutineContext().ensureActive()
            cached(key)?.let { return@withContext it }
            try {
                if (!RpaFs.ensure(f)) return@withContext null
                decodeFor(f, w, h, crop = false)?.asComposeImageBitmap()?.also { remember(key, it) }
            } catch (e: kotlinx.coroutines.CancellationException) { throw e } catch (e: Throwable) { null }
        }
    }

    /** An animated GIF / WebP, or null for a still. The caller closes it. */
    suspend fun animation(f: File): Animation? = withContext(large) {
        if (f.extension.lowercase() !in setOf("gif", "webp") || !RpaFs.ensure(f)) return@withContext null
        try {
            val c = Codec.makeFromData(Data.makeFromBytes(f.readBytes()))
            if (c.frameCount > 1) Animation(c) else { c.close(); null }
        } catch (e: Exception) { null }
    }

    class Animation(private val codec: Codec) {
        private val delays = codec.framesInfo.map { if (it.duration <= 10) 100 else it.duration }
        private val canvas = Bitmap().apply { allocPixels(info(codec.width, codec.height)); erase(0) }
        val count get() = delays.size
        fun delay(i: Int) = delays[i].toLong()
        /** Frames build on the one before, so they must be asked for in order. */
        suspend fun frame(i: Int): ImageBitmap = withContext(large) {
            val prior = if (i > 0 && codec.framesInfo[i].requiredFrame >= 0) i - 1 else -1
            if (prior < 0) codec.readPixels(canvas, i) else codec.readPixels(canvas, i, prior)
            canvas.makeClone().also { copy -> copy.setImmutable() }.asComposeImageBitmap()
        }
        fun close() { codec.close() }
    }
}

/** HEIC / HEIF through Windows Imaging (needs Microsoft's free "HEIF Image Extensions", preinstalled on most PCs). */
object HeicConverter {
    private val dir = File(AppDirs.cache, "heic")
    private val script = """
        Add-Type -AssemblyName PresentationCore
        [Console]::InputEncoding = [Text.Encoding]::UTF8
        while (${'$'}line = [Console]::In.ReadLine()) {
          ${'$'}p = ${'$'}line.Split('|')
          try {
            ${'$'}in = [IO.File]::OpenRead(${'$'}p[0])
            ${'$'}d = [Windows.Media.Imaging.BitmapDecoder]::Create(${'$'}in, 'PreservePixelFormat', 'OnLoad')
            ${'$'}e = New-Object Windows.Media.Imaging.JpegBitmapEncoder
            ${'$'}e.QualityLevel = 92
            ${'$'}e.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create(${'$'}d.Frames[0]))
            ${'$'}out = [IO.File]::Create(${'$'}p[1]); ${'$'}e.Save(${'$'}out); ${'$'}out.Close()
            [Console]::Out.WriteLine('ok')
          } catch { [Console]::Out.WriteLine('fail ' + ${'$'}_.Exception.Message.Replace("`n", ' ').Replace("`r", ' ')) }
          finally { if (${'$'}in) { ${'$'}in.Close() } }
        }
    """.trimIndent()
    private var process: Process? = null

    /** [f] as JPEG bytes (cached), or null if Windows can't decode it. */
    @Synchronized
    fun toJpeg(f: File): ByteArray? {
        if (!isWindows) return null
        dir.mkdirs()
        val key = Integer.toHexString(f.path.hashCode()) + "-" + f.length().toString(16) + "-" + f.lastModified().toString(16)
        val out = File(dir, "$key.jpg")
        if (!out.isFile || out.length() == 0L) {
            val p = process?.takeIf { it.isAlive } ?: run {
                val ps = File(dir, "convert.ps1").apply { writeText(script) }
                ProcessBuilder("powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", ps.path)
                    .apply { environment().keys.removeAll { it.equals("PSModulePath", true) } }
                    .redirectError(ProcessBuilder.Redirect.DISCARD).start().also { process = it }
            }
            val w = p.outputStream; w.write("${f.path}|${out.path}\n".toByteArray()); w.flush()
            val reply = StringBuilder()
            while (true) { val c = p.inputStream.read(); if (c < 0 || c == '\n'.code) break; reply.append(c.toChar()) }
            if (!reply.startsWith("ok")) { println("HEIC ${f.name}: $reply"); out.delete(); return null }
        }
        return out.readBytes()
    }
}
