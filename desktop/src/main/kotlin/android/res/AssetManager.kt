package android.content.res

import com.nestgallery.viewer.platform.AppDirs
import java.io.Closeable
import java.io.File

/** The bundled models: real files in the program folder. */
class AssetManager {
    private fun file(name: String) = File(AppDirs.assets, name)
    class Fd(val length: Long) : Closeable { override fun close() {} }
    fun openFd(name: String) = Fd(file(name).also { if (!it.isFile) throw java.io.FileNotFoundException(it.path) }.length())
    fun open(name: String): java.io.InputStream = file(name).inputStream()
    fun list(dir: String): Array<String>? = AppDirs.assets.list()
}
