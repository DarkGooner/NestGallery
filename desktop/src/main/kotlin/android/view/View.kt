@file:Suppress("unused", "PropertyName", "UNUSED_PARAMETER")
package android.view

import android.app.Activity
import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.nestgallery.viewer.platform.VideoFrame

open class View(val context: Context) {
    var keepScreenOn = false
        set(v) { if (field != v) { field = v; com.nestgallery.viewer.platform.KeepAwake.set(this, v) } }
    val isInEditMode = false
    val parent: Any? = null
}

/** What VLC's frames are shown on: AndroidView draws [frame] as [scale] says. */
class TextureView(context: Context) : View(context) {
    var frame by mutableStateOf<VideoFrame?>(null)
    var scale by mutableStateOf(com.nestgallery.viewer.data.VideoScale.FIT)
}

class Window { var attributes = WindowManager.LayoutParams() }
object WindowManager { class LayoutParams { var screenBrightness = -1f; companion object { const val BRIGHTNESS_OVERRIDE_NONE = -1f } } }
