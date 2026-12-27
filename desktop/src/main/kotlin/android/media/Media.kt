@file:Suppress("unused", "UNUSED_PARAMETER")
package android.media

import com.drew.imaging.ImageMetadataReader
import com.drew.metadata.Metadata
import com.drew.metadata.exif.ExifIFD0Directory
import com.drew.metadata.exif.ExifSubIFDDirectory
import com.drew.metadata.exif.GpsDirectory
import com.nestgallery.viewer.platform.VideoInfo
import java.io.File
import java.io.InputStream

/** EXIF through metadata-extractor. */
class ExifInterface private constructor(private val md: Metadata?, private val upright: Boolean) {
    constructor(path: String) : this(read(path), false)
    /** Query photos of "Find by face": BitmapFactory already returned them upright. */
    constructor(input: InputStream) : this(null as Metadata?, true)

    private val ifd0 = md?.getFirstDirectoryOfType(ExifIFD0Directory::class.java)
    private val sub = md?.getFirstDirectoryOfType(ExifSubIFDDirectory::class.java)

    fun getAttributeInt(tag: String, def: Int): Int =
        if (tag == TAG_ORIENTATION && !upright) ifd0?.getInteger(ExifIFD0Directory.TAG_ORIENTATION) ?: def else def

    fun getAttributeDouble(tag: String, def: Double): Double = getAttribute(tag)?.toDoubleOrNull() ?: def

    fun getAttribute(tag: String): String? = when (tag) {
        TAG_DATETIME_ORIGINAL -> sub?.getString(ExifSubIFDDirectory.TAG_DATETIME_ORIGINAL)
        TAG_MAKE -> ifd0?.getString(ExifIFD0Directory.TAG_MAKE)
        TAG_MODEL -> ifd0?.getString(ExifIFD0Directory.TAG_MODEL)
        TAG_SOFTWARE -> ifd0?.getString(ExifIFD0Directory.TAG_SOFTWARE)
        TAG_F_NUMBER -> sub?.getDoubleObject(ExifSubIFDDirectory.TAG_FNUMBER)?.toString()
        TAG_EXPOSURE_TIME -> sub?.getDoubleObject(ExifSubIFDDirectory.TAG_EXPOSURE_TIME)?.toString()
        TAG_ISO_SPEED_RATINGS -> sub?.getInteger(ExifSubIFDDirectory.TAG_ISO_EQUIVALENT)?.toString()
        TAG_FOCAL_LENGTH -> sub?.getDoubleObject(ExifSubIFDDirectory.TAG_FOCAL_LENGTH)?.toString()
        else -> null
    }

    fun getLatLong(out: FloatArray): Boolean {
        val g = md?.getFirstDirectoryOfType(GpsDirectory::class.java)?.geoLocation ?: return false
        if (g.isZero) return false
        out[0] = g.latitude.toFloat(); out[1] = g.longitude.toFloat()
        return true
    }

    companion object {
        private fun read(path: String): Metadata? = runCatching { ImageMetadataReader.readMetadata(File(path)) }.getOrNull()
        const val TAG_ORIENTATION = "Orientation"; const val TAG_DATETIME_ORIGINAL = "DateTimeOriginal"
        const val TAG_MAKE = "Make"; const val TAG_MODEL = "Model"; const val TAG_SOFTWARE = "Software"
        const val TAG_F_NUMBER = "FNumber"; const val TAG_EXPOSURE_TIME = "ExposureTime"
        const val TAG_ISO_SPEED_RATINGS = "ISO"; const val TAG_FOCAL_LENGTH = "FocalLength"
        const val ORIENTATION_NORMAL = 1; const val ORIENTATION_FLIP_HORIZONTAL = 2; const val ORIENTATION_ROTATE_180 = 3
        const val ORIENTATION_FLIP_VERTICAL = 4; const val ORIENTATION_TRANSPOSE = 5; const val ORIENTATION_ROTATE_90 = 6
        const val ORIENTATION_TRANSVERSE = 7; const val ORIENTATION_ROTATE_270 = 8
    }
}

/** The app's own playback volume (VLC's), kept for the session. */
object AudioManager {
    const val STREAM_MUSIC = 3
    @Volatile private var level = 100
    val listeners = java.util.concurrent.CopyOnWriteArrayList<(Int) -> Unit>()
    fun getStreamMaxVolume(stream: Int) = 100
    fun getStreamVolume(stream: Int) = level
    fun setStreamVolume(stream: Int, value: Int, flags: Int) { level = value.coerceIn(0, 100); listeners.forEach { it(level) } }
}

class MediaMetadataRetriever {
    private var info: VideoInfo? = null
    fun setDataSource(path: String) { info = VideoInfo.read(File(path)) }
    fun release() {}
    fun extractMetadata(key: Int): String? = info?.let {
        when (key) {
            METADATA_KEY_VIDEO_WIDTH -> it.width.takeIf { w -> w > 0 }?.toString()
            METADATA_KEY_VIDEO_HEIGHT -> it.height.takeIf { h -> h > 0 }?.toString()
            METADATA_KEY_DURATION -> it.durationMs.takeIf { d -> d > 0 }?.toString()
            METADATA_KEY_BITRATE -> it.bitrate.takeIf { b -> b > 0 }?.toString()
            METADATA_KEY_MIMETYPE -> it.codec
            else -> null
        }
    }
    companion object {
        const val METADATA_KEY_DATE = 5; const val METADATA_KEY_DURATION = 9; const val METADATA_KEY_MIMETYPE = 12
        const val METADATA_KEY_VIDEO_WIDTH = 18; const val METADATA_KEY_VIDEO_HEIGHT = 19; const val METADATA_KEY_BITRATE = 20
        const val METADATA_KEY_LOCATION = 23; const val METADATA_KEY_VIDEO_ROTATION = 24
    }
}
