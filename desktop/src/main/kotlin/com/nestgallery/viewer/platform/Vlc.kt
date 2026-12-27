@file:Suppress("FunctionName")
package com.nestgallery.viewer.platform

import com.sun.jna.Callback
import com.sun.jna.Library
import com.sun.jna.Memory
import com.sun.jna.Native
import com.sun.jna.NativeLibrary
import com.sun.jna.Pointer
import com.sun.jna.ptr.PointerByReference
import org.jetbrains.skia.Bitmap
import org.jetbrains.skia.Canvas
import org.jetbrains.skia.ColorAlphaType
import org.jetbrains.skia.ColorType
import org.jetbrains.skia.Image
import org.jetbrains.skia.ImageInfo
import org.jetbrains.skia.Pixmap
import org.jetbrains.skia.Rect
import org.jetbrains.skia.SamplingMode
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** The parts of LibVLC 3's C API the app uses (LGPL; loaded from the bundled VLC folder). */
interface LibVlc : Library {
    fun libvlc_new(argc: Int, argv: Array<String>): Pointer?
    fun libvlc_media_new_path(vlc: Pointer, path: ByteArray): Pointer?
    fun libvlc_media_add_option(media: Pointer, option: String)
    fun libvlc_media_release(media: Pointer)
    fun libvlc_media_get_duration(media: Pointer): Long
    fun libvlc_media_parse_with_options(media: Pointer, flags: Int, timeoutMs: Int): Int
    fun libvlc_media_get_parsed_status(media: Pointer): Int
    fun libvlc_media_tracks_get(media: Pointer, out: PointerByReference): Int
    fun libvlc_media_tracks_release(tracks: Pointer, count: Int)
    fun libvlc_media_player_new(vlc: Pointer): Pointer?
    fun libvlc_media_player_release(p: Pointer)
    fun libvlc_media_player_set_media(p: Pointer, media: Pointer)
    fun libvlc_media_player_get_media(p: Pointer): Pointer?
    fun libvlc_media_player_play(p: Pointer): Int
    fun libvlc_media_player_set_pause(p: Pointer, pause: Int)
    fun libvlc_media_player_stop(p: Pointer)
    fun libvlc_media_player_is_playing(p: Pointer): Int
    fun libvlc_media_player_get_state(p: Pointer): Int
    fun libvlc_media_player_get_time(p: Pointer): Long
    fun libvlc_media_player_set_time(p: Pointer, t: Long)
    fun libvlc_media_player_get_length(p: Pointer): Long
    fun libvlc_media_player_get_rate(p: Pointer): Float
    fun libvlc_media_player_set_rate(p: Pointer, r: Float): Int
    fun libvlc_audio_set_volume(p: Pointer, v: Int): Int
    fun libvlc_audio_get_track_description(p: Pointer): Pointer?
    fun libvlc_audio_get_track(p: Pointer): Int
    fun libvlc_audio_set_track(p: Pointer, id: Int): Int
    fun libvlc_video_get_spu_description(p: Pointer): Pointer?
    fun libvlc_video_get_spu(p: Pointer): Int
    fun libvlc_video_set_spu(p: Pointer, id: Int): Int
    fun libvlc_track_description_list_release(p: Pointer)
    fun libvlc_media_player_event_manager(p: Pointer): Pointer
    fun libvlc_event_attach(em: Pointer, type: Int, cb: EventCallback, data: Pointer?): Int
    fun libvlc_event_detach(em: Pointer, type: Int, cb: EventCallback, data: Pointer?)
    fun libvlc_video_set_callbacks(p: Pointer, lock: LockCallback, unlock: UnlockCallback?, display: DisplayCallback, opaque: Pointer?)
    fun libvlc_video_set_format_callbacks(p: Pointer, setup: SetupCallback, cleanup: CleanupCallback?)

    fun interface EventCallback : Callback { fun callback(event: Pointer, data: Pointer?) }
    fun interface LockCallback : Callback { fun callback(opaque: Pointer?, planes: Pointer): Pointer? }
    fun interface UnlockCallback : Callback { fun callback(opaque: Pointer?, picture: Pointer?, planes: Pointer) }
    fun interface DisplayCallback : Callback { fun callback(opaque: Pointer?, picture: Pointer?) }
    fun interface SetupCallback : Callback {
        fun callback(opaque: PointerByReference, chroma: Pointer, width: Pointer, height: Pointer, pitches: Pointer, lines: Pointer): Int
    }
    fun interface CleanupCallback : Callback { fun callback(opaque: Pointer?) }
}

/** One decoded picture. [aspect] is the display aspect (pixel aspect applied). */
class VideoFrame(val image: Image, val aspect: Float)

object Vlc {
    /** Null when LibVLC can't be loaded; then videos show an error instead of playing. */
    val lib: LibVlc? by lazy {
        try {
            AppDirs.vlc?.let { dir ->
                NativeLibrary.addSearchPath("libvlc", dir.path)
            }
            if (isWindows) Native.load("libvlc", LibVlc::class.java) else Native.load("vlc", LibVlc::class.java)
        } catch (e: Throwable) { println("VLC not available: $e"); null }
    }
    val instance: Pointer? by lazy {
        lib?.run {
            val args = arrayOf("--quiet", "--no-video-title-show", "--no-snapshot-preview", "--audio-time-stretch", "--sub-autodetect-file", "--no-lua")
            libvlc_new(args.size, args) ?: libvlc_new(0, emptyArray())
        }
    }

    fun media(file: File): Pointer? = instance?.let { lib!!.libvlc_media_new_path(it, (file.absolutePath + "\u0000").toByteArray()) }

    class Track(p: Pointer) {
        val type = p.getInt(12)                                       // 0 audio, 1 video, 2 subtitles
        val codec: String = listOf(0, 8, 16, 24).map { ((p.getInt(0) shr it) and 0xFF).toChar() }.joinToString("").trim()
        val bitrate = p.getInt(32)
        private val v: Pointer? = if (type == 1) p.getPointer(24) else null
        val height = v?.getInt(0) ?: 0
        val width = v?.getInt(4) ?: 0
        val sar = v?.let { val n = it.getInt(8); val d = it.getInt(12); if (n > 0 && d > 0) n.toFloat() / d else 1f } ?: 1f
        val fps = v?.let { val n = it.getInt(16); val d = it.getInt(20); if (n > 0 && d > 0) n.toDouble() / d else 0.0 } ?: 0.0
        /** Orientations 4..7 are transposed. */
        val sideways = (v?.getInt(24) ?: 0) >= 4
        val aspect get() = (if (width > 0 && height > 0) width * sar / height else 16f / 9f).let { if (sideways) 1f / it else it }
    }

    fun tracks(media: Pointer): List<Track> {
        val out = PointerByReference()
        val n = lib!!.libvlc_media_tracks_get(media, out)
        if (n <= 0) return emptyList()
        return try { (0 until n).map { Track(out.value.getPointer(it.toLong() * Native.POINTER_SIZE)) } }
        finally { lib!!.libvlc_media_tracks_release(out.value, n) }
    }
}

/**
 * Receives a player's pictures in memory (VLC converts them to BGRA) and hands each to [onFrame] on VLC's video thread.
 * Pictures are scaled down to at most [maxW] x [maxH] by VLC itself.
 */
class VideoSink(player: Pointer, private val media: () -> Pointer?, private val maxW: Int, private val maxH: Int, private val onFrame: (VideoFrame) -> Unit) {
    private var buffer: Memory? = null
    private var w = 0
    private var h = 0
    private var aspect = 16f / 9f

    // Kept in fields: JNA callbacks must not be garbage collected while VLC can still call them.
    private val setup = LibVlc.SetupCallback { _, chroma, pw, ph, pitches, lines ->
        val t = media()?.let { m -> Vlc.tracks(m).firstOrNull { it.type == 1 && it.width > 0 } }
        // VLC reports the decoder's padded height (1088 for 1080p); the track knows the visible size
        var vw = t?.let { if (it.sideways) it.height else it.width } ?: pw.getInt(0)
        var vh = t?.let { if (it.sideways) it.width else it.height } ?: ph.getInt(0)
        aspect = t?.aspect ?: (vw.toFloat() / vh)
        val k = min(1f, min(maxW.toFloat() / vw, maxH.toFloat() / vh))
        vw = max(2, (vw * k).roundToInt()); vh = max(2, (vh * k).roundToInt())
        w = vw; h = vh
        buffer = Memory(w * 4L * h + 64)
        chroma.write(0, "RV32".toByteArray(), 0, 4)
        pw.setInt(0, w); ph.setInt(0, h); pitches.setInt(0, w * 4); lines.setInt(0, h)
        1
    }
    private val lock = LibVlc.LockCallback { _, planes -> planes.setPointer(0, buffer!!.align(32)); null }
    private val display = LibVlc.DisplayCallback { _, _ ->
        val b = buffer ?: return@DisplayCallback
        // OPAQUE: VLC leaves the fourth byte undefined. The pixels are copied once, natively.
        val pix = Pixmap.make(ImageInfo(w, h, ColorType.BGRA_8888, ColorAlphaType.OPAQUE), Pointer.nativeValue(b.align(32)), w * 4)
        val img = Image.makeFromPixmap(pix)
        pix.close()
        onFrame(VideoFrame(img, aspect))
    }

    init {
        Vlc.lib!!.libvlc_video_set_callbacks(player, lock, null, display, null)
        Vlc.lib!!.libvlc_video_set_format_callbacks(player, setup, null)
    }
}

/** Still frames for video thumbnails. */
object VideoFrames {
    /** Durations learnt while making thumbnails (path -> ms), for the badge on video tiles. */
    val durations = java.util.concurrent.ConcurrentHashMap<String, Long>()

    /** A frame from about a tenth into the video (at most 5 s in), its shorter side about [px]. Blocking. */
    fun grab(file: File, px: Int): Bitmap? {
        val vlc = Vlc.lib ?: return null
        val media = Vlc.media(file) ?: return null
        val player = vlc.libvlc_media_player_new(Vlc.instance!!) ?: return null
        val got = CountDownLatch(1)
        var frame: VideoFrame? = null
        try {
            for (o in listOf(":no-audio", ":no-spu", ":avcodec-hw=none", ":avcodec-threads=2", ":file-caching=100", ":no-sub-autodetect-file")) vlc.libvlc_media_add_option(media, o)
            val length = VideoInfo.parse(media, 3000).also { if (it > 0) durations[file.path] = it }
            if (length > 3000) vlc.libvlc_media_add_option(media, ":start-time=${min(length / 10, 5000L) / 1000.0}")
            val sink = VideoSink(player, { media }, px * 3, px * 3) { f -> if (frame == null) { frame = f; got.countDown() } else f.image.close() }
            val em = vlc.libvlc_media_player_event_manager(player)
            val ended = LibVlc.EventCallback { _, _ -> got.countDown() }
            for (t in intArrayOf(265, 266)) vlc.libvlc_event_attach(em, t, ended, null)
            vlc.libvlc_media_player_set_media(player, media)
            vlc.libvlc_media_player_play(player)
            got.await(8, TimeUnit.SECONDS)
            vlc.libvlc_media_player_stop(player)
            java.lang.ref.Reference.reachabilityFence(sink); java.lang.ref.Reference.reachabilityFence(ended)
            val f = frame ?: return null
            val iw = f.image.width.toFloat(); val ih = f.image.height.toFloat()
            val shortSide = min(1f, px / min(ih * f.aspect, ih))
            val w = max(1, (ih * f.aspect * shortSide).roundToInt()); val h = max(1, (ih * shortSide).roundToInt())
            return Bitmap().apply {
                allocPixels(ImageInfo(w, h, ColorType.BGRA_8888, ColorAlphaType.PREMUL)); erase(0xFF000000.toInt())
                Canvas(this).drawImageRect(f.image, Rect.makeWH(iw, ih), Rect.makeWH(w.toFloat(), h.toFloat()), SamplingMode.LINEAR, null, true)
                setImmutable()
                f.image.close()
            }
        } finally {
            vlc.libvlc_media_player_release(player)
            vlc.libvlc_media_release(media)
        }
    }
}

/** What the details sheet shows about a video. */
class VideoInfo(val width: Int, val height: Int, val durationMs: Long, val bitrate: Long, val codec: String?) {
    companion object {
        /** Parses [media] (blocking) and returns its duration, or 0. */
        fun parse(media: Pointer, timeoutMs: Int): Long {
            val vlc = Vlc.lib!!
            vlc.libvlc_media_parse_with_options(media, 0, timeoutMs)
            val until = System.currentTimeMillis() + timeoutMs
            while (vlc.libvlc_media_get_parsed_status(media) == 0 && System.currentTimeMillis() < until) Thread.sleep(4)
            return max(0L, vlc.libvlc_media_get_duration(media))
        }

        fun read(file: File): VideoInfo? {
            val vlc = Vlc.lib ?: return null
            val media = Vlc.media(file) ?: return null
            return try {
                val ms = parse(media, 5000)
                val v = Vlc.tracks(media).firstOrNull { it.type == 1 }
                VideoInfo(v?.let { if (it.sideways) it.height else it.width } ?: 0, v?.let { if (it.sideways) it.width else it.height } ?: 0, ms,
                    if (ms > 0) file.length() * 8000 / ms else 0L, v?.codec?.uppercase())
            } finally { vlc.libvlc_media_release(media) }
        }
    }
}
