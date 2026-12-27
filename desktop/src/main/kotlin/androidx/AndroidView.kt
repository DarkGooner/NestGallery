package androidx.compose.ui.viewinterop

import android.content.Context
import android.view.TextureView
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import org.jetbrains.skia.Rect
import org.jetbrains.skia.SamplingMode

/** Only for TextureView: draws VLC's current frame. */
@Composable
fun AndroidView(factory: (Context) -> TextureView, modifier: Modifier = Modifier, update: (TextureView) -> Unit = {}) {
    val view = remember { factory(Context.app) }
    SideEffect { update(view) }
    androidx.compose.runtime.DisposableEffect(Unit) { onDispose { view.keepScreenOn = false } }
    Box(modifier) {
        Box(Modifier.fillMaxSize().clipToBounds().drawBehind {
            val f = view.frame ?: return@drawBehind
            val (w, h) = view.scale.fit(size.width, size.height, f.aspect, f.image.height.toFloat())
            val x = (size.width - w) / 2; val y = (size.height - h) / 2
            drawIntoCanvas {
                it.nativeCanvas.drawImageRect(f.image, Rect.makeWH(f.image.width.toFloat(), f.image.height.toFloat()),
                    Rect.makeXYWH(x, y, w, h), SamplingMode.LINEAR, null, true)
            }
        })
    }
}
