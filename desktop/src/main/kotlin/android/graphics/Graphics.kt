@file:Suppress("unused", "UNUSED_PARAMETER")
package android.graphics

import com.nestgallery.viewer.platform.Pictures
import org.jetbrains.skia.Codec
import org.jetbrains.skia.ColorAlphaType
import org.jetbrains.skia.ColorType
import org.jetbrains.skia.Data
import org.jetbrains.skia.EncodedImageFormat
import org.jetbrains.skia.Image
import org.jetbrains.skia.ImageInfo
import org.jetbrains.skia.Matrix33
import org.jetbrains.skia.Rect
import org.jetbrains.skia.SamplingMode
import java.io.File
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** android.graphics.Bitmap over a Skia bitmap (BGRA, premultiplied: the same pixels Android hands out as ARGB ints). */
class Bitmap(val skia: org.jetbrains.skia.Bitmap) {
    enum class Config { ARGB_8888 }
    enum class CompressFormat { JPEG, PNG }

    val width get() = skia.width
    val height get() = skia.height

    fun getPixels(out: IntArray, offset: Int, stride: Int, x: Int, y: Int, w: Int, h: Int) {
        val bytes = skia.readPixels(info(w, h), w * 4, x, y) ?: error("no pixels")
        val ints = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).asIntBuffer()
        for (row in 0 until h) ints.get(out, offset + row * stride, w)
    }

    fun compress(format: CompressFormat, quality: Int, out: OutputStream): Boolean {
        val img = Image.makeFromBitmap(skia)
        val data = img.encodeToData(if (format == CompressFormat.JPEG) EncodedImageFormat.JPEG else EncodedImageFormat.PNG, quality)
        img.close()
        out.write((data ?: return false).bytes)
        return true
    }

    fun recycle() = skia.close()

    companion object {
        internal fun info(w: Int, h: Int) = ImageInfo(w, h, ColorType.BGRA_8888, ColorAlphaType.PREMUL)
        private fun blank(w: Int, h: Int) = Bitmap(org.jetbrains.skia.Bitmap().apply { allocPixels(info(w, h)); erase(0) })

        fun createBitmap(w: Int, h: Int, config: Config) = blank(w, h)
        fun createBitmap(px: IntArray, w: Int, h: Int, config: Config): Bitmap {
            val bytes = ByteBuffer.allocate(w * h * 4).order(ByteOrder.LITTLE_ENDIAN).also { it.asIntBuffer().put(px, 0, w * h) }.array()
            return Bitmap(org.jetbrains.skia.Bitmap().apply { installPixels(info(w, h), bytes, w * 4) })
        }
        fun createBitmap(src: Bitmap, x: Int, y: Int, w: Int, h: Int): Bitmap = blank(w, h).also {
            Canvas(it).drawBitmap(src, Matrix().apply { postTranslate(-x.toFloat(), -y.toFloat()) }, null)
        }
        fun createScaledBitmap(src: Bitmap, w: Int, h: Int, filter: Boolean): Bitmap = blank(w, h).also { out ->
            val img = Image.makeFromBitmap(src.skia)
            org.jetbrains.skia.Canvas(out.skia).drawImageRect(img, Rect.makeWH(src.width.toFloat(), src.height.toFloat()),
                Rect.makeWH(w.toFloat(), h.toFloat()), SamplingMode.LINEAR, null, true)
            img.close()
        }
        /** [m] is never needed: decoding already returns upright pictures (see BitmapFactory). */
        fun createBitmap(src: Bitmap, x: Int, y: Int, w: Int, h: Int, m: Matrix, filter: Boolean): Bitmap = src
    }
}

class Matrix {
    private var v = floatArrayOf(1f, 0f, 0f, 0f, 1f, 0f, 0f, 0f, 1f)
    fun setValues(values: FloatArray) { v = values.copyOf() }
    fun postTranslate(dx: Float, dy: Float) { v[2] += dx; v[5] += dy }
    fun postRotate(deg: Float) {}
    fun postScale(sx: Float, sy: Float) {}
    fun toSkia() = Matrix33(*v)
}

class Paint(flags: Int = 0) { companion object { const val FILTER_BITMAP_FLAG = 2; const val ANTI_ALIAS_FLAG = 1 } }

class Canvas(private val target: Bitmap) {
    fun drawBitmap(src: Bitmap, m: Matrix, paint: Paint?) {
        val c = org.jetbrains.skia.Canvas(target.skia)
        c.setMatrix(m.toSkia())
        val img = Image.makeFromBitmap(src.skia)
        val r = Rect.makeWH(src.width.toFloat(), src.height.toFloat())
        c.drawImageRect(img, r, r, SamplingMode.LINEAR, null, true)
        img.close(); c.close()
    }
}

data class RectF(@JvmField var left: Float, @JvmField var top: Float, @JvmField var right: Float, @JvmField var bottom: Float) {
    fun width() = right - left
    fun height() = bottom - top
}

object BitmapFactory {
    class Options {
        var inJustDecodeBounds = false
        var inSampleSize = 1
        var inPreferredConfig = Bitmap.Config.ARGB_8888
        var outWidth = -1
        var outHeight = -1
        var outMimeType: String? = null
    }

    fun decodeFile(path: String, o: Options = Options()): Bitmap? {
        val f = File(path)
        return decode(Pictures.readSupported(f) ?: return null, o)
    }

    fun decodeByteArray(bytes: ByteArray, offset: Int, length: Int, o: Options): Bitmap? = decode(bytes, o)

    /** Bounds are as stored (like Android); pixels come back upright, so ExifInterface reports no rotation to scanners. */
    private fun decode(bytes: ByteArray, o: Options): Bitmap? = try {
        val codec = Codec.makeFromData(Data.makeFromBytes(bytes))
        o.outWidth = codec.width; o.outHeight = codec.height
        o.outMimeType = "image/" + codec.encodedImageFormat.name.lowercase()
        if (o.inJustDecodeBounds) { codec.close(); null }
        else Bitmap(Pictures.decodeUpright(codec, maxOf(1, codec.width / o.inSampleSize), maxOf(1, codec.height / o.inSampleSize)))
    } catch (e: Exception) { null }
}
