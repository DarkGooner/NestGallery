package coil.compose

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import coil.request.ImageRequest
import com.nestgallery.viewer.platform.Pictures
import kotlinx.coroutines.delay
import java.io.File
import kotlin.math.max

class SuccessState(val painter: Painter)

/** Viewer pictures are decoded at up to twice the window (at least 2560 px), so zooming in stays sharp. */
fun largeSize(w: Int, h: Int): Pair<Int, Int> = max(2560, w * 2) to max(1440, h * 2)

/**
 * Coil's AsyncImage as the shared screens use it. Small boxes get a cached thumbnail; a large box (the viewer, the hold
 * preview) shows that thumbnail at once, then the photo itself, and plays GIF / WebP animations.
 */
@Composable
fun AsyncImage(
    model: Any?,
    contentDescription: String?,
    modifier: Modifier = Modifier,
    contentScale: ContentScale = ContentScale.Fit,
    alignment: Alignment = Alignment.Center,
    filterQuality: FilterQuality = FilterQuality.Medium,
    onSuccess: ((SuccessState) -> Unit)? = null
) {
    val request = model as? ImageRequest
    val file = (request?.data ?: model) as? File ?: return Box(modifier)
    val fixed = request?.width ?: 0
    var box by remember { mutableStateOf(IntSize.Zero) }
    val px = if (fixed > 0) fixed else max(box.width, box.height)
    val big = px > 700
    val bucket = Pictures.bucket(px)
    val done by rememberUpdatedState(onSuccess)
    var image by remember(file) {
        mutableStateOf(if (px == 0) null else Pictures.cached("${file.path}:$bucket"))
    }
    if (px > 0) LaunchedEffect(file, bucket, big) {
        fun show(img: ImageBitmap) { image = img; done?.invoke(SuccessState(BitmapPainter(img))) }
        val video = Pictures.isVideo(file)
        if (!big || video) { Pictures.thumbnail(file, bucket)?.let(::show); return@LaunchedEffect }
        val (w, h) = largeSize(box.width, box.height)
        if (Pictures.cached("${file.path}:$w:$h") == null) {
            (Pictures.cached("${file.path}:640") ?: Pictures.cached("${file.path}:320"))?.let(::show)
        }
        Pictures.large(file, w, h)?.let(::show)
        if (request?.still != true) Pictures.animation(file)?.let { a ->
            try {
                while (true) for (i in 0 until a.count) {
                    val t = System.nanoTime()
                    image = a.frame(i)
                    delay((a.delay(i) - (System.nanoTime() - t) / 1_000_000).coerceAtLeast(1))
                }
            } finally { a.close() }
        }
    }
    Box(modifier.onSizeChanged { box = it }) {
        image?.let {
            Image(it, contentDescription, Modifier.fillMaxSize(), alignment, contentScale, filterQuality = filterQuality)
        }
    }
}
