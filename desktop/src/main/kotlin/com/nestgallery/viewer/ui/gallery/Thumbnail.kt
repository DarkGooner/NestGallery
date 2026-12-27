package com.nestgallery.viewer.ui.gallery

import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import com.nestgallery.viewer.data.MediaItem
import com.nestgallery.viewer.data.MediaLibrary
import com.nestgallery.viewer.platform.Pictures
import kotlin.math.max
import kotlin.math.roundToInt

/** A grid thumbnail, center-cropped; one state, one coroutine when it isn't cached. */
@Composable
fun Thumbnail(item: MediaItem, sizePx: Int, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val file = item.entry.file
    val bucket = Pictures.bucket(sizePx)
    var image by remember(item.id, bucket) {
        mutableStateOf(Pictures.cached("${file.path}:$bucket") ?: Pictures.cached("${file.path}:320"))
    }
    LaunchedEffect(item.id, bucket) {
        val img = Pictures.thumbnail(file, bucket)
        if (img != null) image = img else if (!file.exists()) MediaLibrary.getInstance(context).forgetMissing(item)
    }
    Box(modifier.drawWithCache {
        val img = image
        val src = img?.let {
            val scale = max(size.width / it.width, size.height / it.height)
            val w = (size.width / scale).roundToInt().coerceIn(1, it.width)
            val h = (size.height / scale).roundToInt().coerceIn(1, it.height)
            IntOffset((it.width - w) / 2, (it.height - h) / 2) to IntSize(w, h)
        }
        val dst = IntSize(size.width.roundToInt(), size.height.roundToInt())
        onDrawBehind { if (img != null && src != null) drawImage(img, src.first, src.second, dstSize = dst, filterQuality = FilterQuality.Medium) }
    })
}
