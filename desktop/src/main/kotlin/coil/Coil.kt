@file:Suppress("unused", "UNUSED_PARAMETER")
package coil

import android.content.Context
import coil.request.ImageRequest
import com.nestgallery.viewer.platform.Pictures
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import java.io.File

/** Prefetching, as the viewer uses it. */
object ImageLoader {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    fun enqueue(r: ImageRequest) {
        val (w, h) = coil.compose.largeSize(r.width, r.height)
        scope.launch { Pictures.large(r.data as File, w, h) }
    }
}
val Context.imageLoader get() = ImageLoader
