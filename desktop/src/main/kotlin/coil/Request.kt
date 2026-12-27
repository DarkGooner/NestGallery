@file:Suppress("unused", "UNUSED_PARAMETER")
package coil.request

import android.content.Context

class ImageRequest(val data: Any?, val width: Int, val height: Int, val still: Boolean) {
    class Builder(context: Context) {
        private var data: Any? = null; private var w = 0; private var h = 0; private var still = false
        fun data(d: Any?) = apply { data = d }
        fun size(px: Int) = apply { w = px; h = px }
        fun size(width: Int, height: Int) = apply { w = width; h = height }
        fun crossfade(on: Boolean) = this
        fun decoderFactory(f: Any) = apply { still = true }
        fun build() = ImageRequest(data, w, h, still)
    }
}
