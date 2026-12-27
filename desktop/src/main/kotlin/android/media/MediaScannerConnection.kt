@file:Suppress("UNUSED_PARAMETER")
package android.media
/** Files changed by the app itself: the gallery's index is brought up to date. */
object MediaScannerConnection {
    fun scanFile(c: android.content.Context, paths: Array<String>, types: Array<String>?, cb: Any?) =
        com.nestgallery.viewer.data.MediaLibrary.getInstance(c).reload(debounceMs = 400)
}
