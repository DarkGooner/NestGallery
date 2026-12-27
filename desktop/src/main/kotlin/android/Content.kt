@file:Suppress("unused", "UNUSED_PARAMETER")
package android.content

import android.content.res.AssetManager
import android.net.Uri
import com.nestgallery.viewer.platform.AppDirs
import com.nestgallery.viewer.platform.JsonPrefs
import java.io.File

// Stand-ins for the few Android classes the shared (phone) sources use; see desktop/build.gradle.kts.

/** The one "context" of the desktop app: its data folders and settings files. */
open class Context {
    val applicationContext: Context get() = this
    val resources = Resources
    val applicationInfo = ApplicationInfo
    val packageName = "com.nestgallery.viewer"
    val filesDir: File get() = AppDirs.files
    val cacheDir: File get() = AppDirs.cache
    val assets = AssetManager()
    val contentResolver = ContentResolver()
    fun getDatabasePath(name: String) = File(AppDirs.files, "databases/$name")
    fun getSharedPreferences(name: String, mode: Int): SharedPreferences = JsonPrefs.get(name)
    fun getSystemService(name: String): Any = when (name) {
        AUDIO_SERVICE -> android.media.AudioManager
        else -> error("no service $name")
    }
    companion object {
        const val MODE_PRIVATE = 0
        const val AUDIO_SERVICE = "audio"
        val app = Context()
    }
}
open class ContextWrapper : Context() { val baseContext: Context get() = app }

object ApplicationInfo { const val nativeLibraryDir = "" }
object Resources { val configuration = android.content.res.Configuration }

class ContentResolver {
    fun openInputStream(uri: Uri): java.io.InputStream? = uri.file?.inputStream()
}

class Intent(context: Context, cls: Class<*>)

interface SharedPreferences {
    val all: Map<String, Any?>
    fun contains(key: String): Boolean
    fun getBoolean(key: String, def: Boolean): Boolean
    fun getInt(key: String, def: Int): Int
    fun getLong(key: String, def: Long): Long
    fun getFloat(key: String, def: Float): Float
    fun getString(key: String, def: String?): String?
    fun getStringSet(key: String, def: Set<String>?): Set<String>?
    fun edit(): Editor
    interface Editor {
        fun putBoolean(key: String, v: Boolean): Editor
        fun putInt(key: String, v: Int): Editor
        fun putLong(key: String, v: Long): Editor
        fun putFloat(key: String, v: Float): Editor
        fun putString(key: String, v: String?): Editor
        fun putStringSet(key: String, v: Set<String>?): Editor
        fun remove(key: String): Editor
        fun clear(): Editor
        fun apply()
        fun commit(): Boolean
    }
}

class ContentValues {
    val map = LinkedHashMap<String, Any?>()
    fun put(key: String, value: Any?) { map[key] = value }
}

interface ComponentCallbacks2 {
    companion object { const val TRIM_MEMORY_MODERATE = 60 }
}
