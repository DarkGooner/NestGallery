package android.widget

import android.content.Context
import com.nestgallery.viewer.platform.Toasts

/** Shown by the main window (see Toasts). */
class Toast private constructor(private val text: String, private val long: Boolean) {
    fun show() = Toasts.show(text, long)
    companion object {
        const val LENGTH_SHORT = 0
        const val LENGTH_LONG = 1
        @Suppress("UNUSED_PARAMETER")
        fun makeText(context: Context, text: CharSequence?, length: Int) = Toast(text?.toString().orEmpty(), length == LENGTH_LONG)
    }
}
