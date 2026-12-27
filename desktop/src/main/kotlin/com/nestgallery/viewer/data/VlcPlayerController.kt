package com.nestgallery.viewer.data

import android.content.Context
import android.graphics.Bitmap
import android.media.AudioManager
import android.view.TextureView
import com.nestgallery.viewer.platform.LibVlc
import com.nestgallery.viewer.platform.VideoFrame
import com.nestgallery.viewer.platform.VideoSink
import com.nestgallery.viewer.platform.Vlc
import com.sun.jna.Native
import com.sun.jna.Pointer
import org.jetbrains.skia.Canvas
import org.jetbrains.skia.ColorAlphaType
import org.jetbrains.skia.ColorType
import org.jetbrains.skia.ImageInfo
import org.jetbrains.skia.Rect
import org.jetbrains.skia.SamplingMode
import org.videolan.libvlc.MediaPlayer
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicReference
import javax.swing.SwingUtilities
import kotlin.math.max
import kotlin.math.min

data class VlcTrack(val id: Int, val name: String)

/** How the picture is fitted to the window. */
enum class VideoScale(val label: String, private val ratio: Float? = null) {
    FIT("Fit"), FILL("Fill"), STRETCH("Stretch"), R16_9("16:9", 16f / 9f), R4_3("4:3", 4f / 3f), R21_9("21:9", 21f / 9f), ORIGINAL("100%");

    fun next(): VideoScale = entries[(ordinal + 1) % entries.size]

    /** The size the picture is drawn at in a [boxW] x [boxH] area. */
    fun fit(boxW: Float, boxH: Float, videoAspect: Float, videoH: Float): Pair<Float, Float> {
        val a = ratio ?: videoAspect
        val h = when (this) {
            STRETCH -> return boxW to boxH
            FILL -> max(boxH, boxW / a)
            ORIGINAL -> videoH
            else -> min(boxH, boxW / a)
        }
        return h * a to h
    }
}

object VlcEngine {
    private val releaser = Executors.newSingleThreadExecutor { r -> Thread(r, "vlc-release").apply { isDaemon = true } }
    /** VLC's stop() waits for its threads: never on the UI thread. */
    internal fun later(block: () -> Unit) = releaser.execute { runCatching(block) }

    /** Loads VLC (its plugin list) before the first video is opened. */
    @Suppress("UNUSED_PARAMETER")
    fun warmUp(context: Context) = Thread({ runCatching { Vlc.instance } }, "vlc-warmup").apply { isDaemon = true }.start()
}

/** The phone's VlcPlayerController on LibVLC's C API; pictures arrive in memory and are drawn by the TextureView stand-in. */
class VlcPlayerController(
    @Suppress("UNUSED_PARAMETER") context: Context,
    private val file: File,
    private val muted: Boolean = false,
    private val repeat: Boolean = false,
    hardwareDecoding: Boolean = false,
    private val onAttachError: (() -> Unit)? = null,
    private val onDecoderFallback: (() -> Unit)? = null,
    private val onFirstFrame: ((aspect: Float?) -> Unit)? = null,
    private val onEvent: ((MediaPlayer.Event) -> Unit)? = null
) {
    private val vlc: LibVlc? = Vlc.lib
    private val player: Pointer? = Vlc.instance?.let { vlc?.libvlc_media_player_new(it) }
    private var media: Pointer? = null
    private var view: TextureView? = null
    private var released = false
    private var firstFrame = true
    private var ended = false
    private var scale = VideoScale.FIT
    var usingHardware = hardwareDecoding
        private set

    private inline fun <T> with(default: T, block: LibVlc.(Pointer) -> T): T =
        if (released || player == null || vlc == null) default else vlc.block(player)

    // The newest picture waiting for the UI thread; one that is still waiting when the next arrives is dropped.
    private val waiting = AtomicReference<VideoFrame?>(null)
    private val sink = player?.let { p ->
        VideoSink(p, { media }, 2560, 1440) { f ->
            val old = waiting.getAndSet(f)
            if (old != null) old.image.close() else SwingUtilities.invokeLater(::showWaiting)
        }
    }

    private fun showWaiting() {
        val f = waiting.getAndSet(null) ?: return
        val v = view
        if (released || v == null) { f.image.close(); return }
        val before = v.frame
        v.frame = f
        before?.image?.close()
        if (firstFrame) { firstFrame = false; onFirstFrame?.invoke(f.aspect); onEvent?.invoke(MediaPlayer.Event(MediaPlayer.Event.Vout)) }
    }

    private val events = LibVlc.EventCallback { e, _ ->
        val type = e.getInt(0)
        SwingUtilities.invokeLater { if (!released) handle(type) }
    }
    private val volume: (Int) -> Unit = { v -> with(Unit) { libvlc_audio_set_volume(it, v) } }

    init {
        player?.let { p ->
            val em = vlc!!.libvlc_media_player_event_manager(p)
            for (t in EVENTS) vlc.libvlc_event_attach(em, t, events, null)
        }
        if (!muted) AudioManager.listeners.add(volume)
    }

    private fun handle(type: Int) {
        when (type) {
            MediaPlayer.Event.Playing -> { ended = false; if (!muted) volume(AudioManager.getStreamVolume(0)) }
            MediaPlayer.Event.EndReached -> { ended = true; if (repeat) { restart(); return } }
            MediaPlayer.Event.EncounteredError -> if (usingHardware) {
                usingHardware = false
                val at = positionMs
                VlcEngine.later { with(Unit) { libvlc_media_player_stop(it) }; SwingUtilities.invokeLater { if (!released) open(at, true) } }
                onDecoderFallback?.invoke()
                return
            }
        }
        onEvent?.invoke(MediaPlayer.Event(type))
    }

    fun attach(view: TextureView, startMs: Long = 0L, autoPlay: Boolean = true) {
        if (released) return
        this.view = view
        view.scale = scale
        if (player == null || !open(startMs, autoPlay)) SwingUtilities.invokeLater { if (!released) onAttachError?.invoke() }
    }

    private fun open(startMs: Long, autoPlay: Boolean): Boolean = with(false) { p ->
        val m = Vlc.media(file) ?: return@with false
        val options = buildList {
            add(if (usingHardware) ":avcodec-hw=any" else ":avcodec-hw=none")
            add(":file-caching=300")
            if (muted) { add(":no-audio"); add(":no-spu") }
            if (repeat) add(":input-repeat=65535")
            if (startMs > 0) add(":start-time=${startMs / 1000.0}")
        }
        options.forEach { libvlc_media_add_option(m, it) }
        media?.let { libvlc_media_release(it) }
        media = m
        libvlc_media_player_set_media(p, m)
        if (autoPlay) libvlc_media_player_play(p) == 0 else true
    }

    /** After the end VLC only starts again from a stopped player. */
    private fun restart() {
        ended = false
        VlcEngine.later { with(Unit) { libvlc_media_player_stop(it); libvlc_media_player_play(it) } }
    }

    fun play() { if (ended) restart() else with(Unit) { libvlc_media_player_play(it) } }
    fun pause() = with(Unit) { libvlc_media_player_set_pause(it, 1) }
    fun togglePlayPause() { if (isPlaying) pause() else play() }

    @Suppress("UNUSED_PARAMETER")
    fun seekTo(positionMs: Long, fast: Boolean = false) {
        val length = durationMs
        if (length > 0) with(Unit) { libvlc_media_player_set_time(it, positionMs.coerceIn(0L, length)) }
    }

    val positionMs: Long get() = with(0L) { libvlc_media_player_get_time(it) }.coerceAtLeast(0L)
    val durationMs: Long get() = with(0L) { libvlc_media_player_get_length(it) }.coerceAtLeast(0L)
    val isPlaying: Boolean get() = with(false) { libvlc_media_player_is_playing(it) == 1 }
    var rate: Float
        get() = with(1f) { libvlc_media_player_get_rate(it) }
        set(value) { with(Unit) { libvlc_media_player_set_rate(it, value) } }

    fun setScale(scale: VideoScale) { this.scale = scale; view?.scale = scale }

    /** libvlc_track_description_t: id, name, next. */
    private fun describe(head: Pointer?): List<VlcTrack> {
        val out = ArrayList<VlcTrack>()
        var p = head
        while (p != null) {
            out += VlcTrack(p.getInt(0), p.getPointer(8)?.getString(0, "UTF-8") ?: "Track ${p.getInt(0)}")
            p = p.getPointer(8L + Native.POINTER_SIZE)
        }
        if (head != null) vlc!!.libvlc_track_description_list_release(head)
        return out
    }

    fun audioTracks(): List<VlcTrack> = with(emptyList()) { describe(libvlc_audio_get_track_description(it)) }
    val audioTrack: Int get() = with(-1) { libvlc_audio_get_track(it) }
    fun selectAudioTrack(id: Int) { with(0) { libvlc_audio_set_track(it, id) } }
    fun subtitleTracks(): List<VlcTrack> = with(emptyList()) { describe(libvlc_video_get_spu_description(it)) }
    val subtitleTrack: Int get() = with(-1) { libvlc_video_get_spu(it) }
    fun selectSubtitleTrack(id: Int) { with(0) { libvlc_video_set_spu(it, id) } }

    private fun videoTrack() = with(null) { _ -> media?.let { m -> Vlc.tracks(m).firstOrNull { it.type == 1 && it.width > 0 && it.height > 0 } } }

    fun videoInfo(): String? {
        val t = videoTrack() ?: return null
        val parts = arrayListOf("${t.width}×${t.height}")
        if (t.codec.isNotBlank()) parts += t.codec.uppercase()
        if (t.fps > 0) parts += if (t.fps % 1.0 == 0.0) "${t.fps.toInt()} fps" else "%.2f fps".format(t.fps)
        return parts.joinToString(" · ")
    }

    fun videoAspect(): Float? = videoTrack()?.aspect

    /** The picture on screen, scaled to [targetWidth]. */
    fun captureFrame(targetWidth: Int = 360): Bitmap? {
        val f = view?.frame ?: return null
        val h = (targetWidth / f.aspect).toInt().coerceAtLeast(1)
        val out = org.jetbrains.skia.Bitmap().apply { allocPixels(ImageInfo(targetWidth, h, ColorType.BGRA_8888, ColorAlphaType.PREMUL)) }
        Canvas(out).drawImageRect(f.image, Rect.makeWH(f.image.width.toFloat(), f.image.height.toFloat()),
            Rect.makeWH(targetWidth.toFloat(), h.toFloat()), SamplingMode.LINEAR, null, true)
        out.setImmutable()
        return Bitmap(out)
    }

    fun setTextureView(view: TextureView?) { if (!released && view != null) { this.view = view; view.scale = scale } }

    fun release() {
        if (released) return
        released = true
        AudioManager.listeners.remove(volume)
        view = null
        waiting.getAndSet(null)?.image?.close()
        val p = player ?: return
        val m = media
        VlcEngine.later {
            vlc!!.libvlc_media_player_stop(p)
            vlc.libvlc_media_player_release(p)
            m?.let { vlc.libvlc_media_release(it) }
            // VLC may call these until the player is gone
            java.lang.ref.Reference.reachabilityFence(events); java.lang.ref.Reference.reachabilityFence(sink)
        }
    }

    private companion object {
        val EVENTS = with(MediaPlayer.Event) { intArrayOf(Opening, Buffering, Playing, Paused, Stopped, EndReached, EncounteredError, ESAdded, ESDeleted, ESSelected) }
    }
}
