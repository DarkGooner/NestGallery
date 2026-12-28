package com.nestgallery.viewer.platform

import android.content.SharedPreferences
import androidx.compose.runtime.mutableStateListOf
import com.nestgallery.viewer.data.NavKey
import com.sun.jna.Library
import com.sun.jna.Native
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONArray
import org.json.JSONObject
import java.awt.FileDialog
import java.awt.Frame
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

val isWindows = System.getProperty("os.name").startsWith("Windows")

/**
 * Everything the app writes lives in one folder, so the program stays portable. The launcher (packaging/launcher)
 * passes it as NESTGALLERY_HOME: "NestGallery-data" next to NestGallery.exe, or %LOCALAPPDATA%\NestGallery when the
 * exe's own folder can't be written to.
 */
object AppDirs {
    val home: File = File(System.getenv("NESTGALLERY_HOME") ?: "NestGallery-data").absoluteFile.apply { mkdirs() }
    val files = File(home, "data").apply { mkdirs() }
    val cache = File(home, "cache").apply { mkdirs() }
    private val resources: File? = System.getProperty("compose.application.resources.dir")?.let(::File)?.takeIf { it.isDirectory }
    /** The bundled models; from the repository when run with Gradle. */
    val assets: File = resources?.resolve("assets")?.takeIf { it.isDirectory } ?: File("../app/src/main/assets").absoluteFile
    val serverScripts: File = resources?.resolve("nvidia-server")?.takeIf { it.isDirectory } ?: File("../tools/nvidia-server").absoluteFile
    val vlc: File? = resources?.resolve("vlc")?.takeIf { it.isDirectory } ?: File("vlc").absoluteFile.takeIf { it.isDirectory }
}

/** SharedPreferences as one small JSON file per name, replaced atomically on every change. */
class JsonPrefs private constructor(name: String) : SharedPreferences {
    private val file = File(AppDirs.files, "prefs/$name.json").apply { parentFile.mkdirs() }
    private val map = LinkedHashMap<String, Any?>()
    init { runCatching { if (file.isFile) JSONObject(file.readText()).let { j -> j.keySet().forEach { map[it] = j.get(it) } } } }

    override val all: Map<String, Any?> get() = synchronized(map) { LinkedHashMap(map) }
    private fun raw(k: String) = synchronized(map) { map[k] }
    override fun contains(key: String) = synchronized(map) { key in map }
    override fun getBoolean(key: String, def: Boolean) = raw(key) as? Boolean ?: def
    override fun getInt(key: String, def: Int) = (raw(key) as? Number)?.toInt() ?: def
    override fun getLong(key: String, def: Long) = (raw(key) as? Number)?.toLong() ?: def
    override fun getFloat(key: String, def: Float) = (raw(key) as? Number)?.toFloat() ?: def
    override fun getString(key: String, def: String?) = raw(key) as? String ?: def
    override fun getStringSet(key: String, def: Set<String>?) = (raw(key) as? JSONArray)?.map { it.toString() }?.toSet() ?: def

    override fun edit() = object : SharedPreferences.Editor {
        private val ops = ArrayList<() -> Unit>()
        private fun put(k: String, v: Any?) = apply { ops += { if (v == null) map.remove(k) else map[k] = v } }
        override fun putBoolean(key: String, v: Boolean) = put(key, v)
        override fun putInt(key: String, v: Int) = put(key, v)
        override fun putLong(key: String, v: Long) = put(key, v)
        override fun putFloat(key: String, v: Float) = put(key, v.toDouble())
        override fun putString(key: String, v: String?) = put(key, v)
        override fun putStringSet(key: String, v: Set<String>?) = put(key, v?.let { JSONArray(it) })
        override fun remove(key: String) = put(key, null)
        override fun clear() = apply { ops += { map.clear() } }
        override fun apply() { commit() }
        override fun commit(): Boolean = synchronized(map) {
            ops.forEach { it() }
            runCatching { writeAtomically(file, JSONObject(map as Map<*, *>).toString()) }.isSuccess
        }
    }

    companion object {
        private val open = HashMap<String, JsonPrefs>()
        fun get(name: String): JsonPrefs = synchronized(open) { open.getOrPut(name) { JsonPrefs(name) } }
    }
}

fun writeAtomically(file: File, text: String) {
    file.parentFile.mkdirs()
    val tmp = File(file.path + ".tmp")
    tmp.writeText(text)
    Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING)
}

/** The folders the user mounted. The app never lists, scans or changes anything outside them. */
object Mount {
    private val prefs = JsonPrefs.get("mount")
    /** Stands for all mounted folders together. Never exists on disk. */
    val TOP = File(AppDirs.home, "mounted-folders").absoluteFile
    /** In the order they were mounted; one may be missing for now (a drive that is not plugged in). */
    val folders = MutableStateFlow(load())

    private fun load(): List<File> {
        System.getenv("NESTGALLERY_FOLDER")?.let { v -> return v.split(File.pathSeparatorChar).map(::File).filter { it.isDirectory } }
        // "folder": the single folder of the first version
        return (lines("folders") ?: listOfNotNull(prefs.getString("folder", null))).map(::File).distinct()
    }
    private fun lines(key: String) = prefs.getString(key, null)?.split('\n')?.filter { it.isNotBlank() }

    /** Unmounted ones, latest first. */
    /** Counts changes of [recent]. */
    val recentRevision = MutableStateFlow(0)
    fun recent(): List<File> = lines("recent")?.map(::File).orEmpty().filter { it !in folders.value }

    fun add(dir: File): Boolean {
        val f = dir.absoluteFile.normalize()
        if (f in folders.value) return false
        save(folders.value + f, recent() - f)
        return true
    }

    fun remove(dir: File) = save(folders.value - dir, (listOf(dir) + recent()).distinct().take(8))

    fun forgetRecent(dir: File) = save(folders.value, recent() - dir)

    private fun save(now: List<File>, recent: List<File>) {
        prefs.edit().putString("folders", now.joinToString("\n") { it.path }).putString("recent", recent.joinToString("\n") { it.path }).apply()
        folders.value = now
        recentRevision.value++
    }

    /** The folder's name; two mounted folders with the same name also show where they are. */
    fun label(f: File): String {
        val name = f.name.ifEmpty { return f.path }
        return if (folders.value.any { it != f && it.name.equals(name, ignoreCase = true) }) "$name (${f.parent})" else name
    }
}

/** One-line messages at the bottom of the window. */
object Toasts {
    class Message(val text: String, val long: Boolean)
    val flow = MutableSharedFlow<Message>(extraBufferCapacity = 16)
    fun show(text: String, long: Boolean) { flow.tryEmit(Message(text, long)) }
}

object BackStack {
    class Entry(val onBack: () -> Unit) { var enabled = true }
    private val entries = ArrayList<Entry>()
    fun add(e: Entry) { entries.add(e) }
    fun remove(e: Entry) { entries.remove(e) }
    fun back(): Boolean { (entries.lastOrNull { it.enabled } ?: return false).onBack(); return true }
}

object NavKeys {
    class Entry(var enabled: Boolean, var handler: (NavKey) -> Boolean)
    private val entries = ArrayList<Entry>()
    fun add(e: Entry) { entries.add(e) }
    fun remove(e: Entry) { entries.remove(e) }
    /** Offers [keys] in order (e.g. Left: "previous photo" in the viewer, or "seek back" with Ctrl in a video). */
    fun send(vararg keys: NavKey): Boolean =
        keys.any { k -> entries.toList().asReversed().any { it.enabled && it.handler(k) } }
}

/** Full screen, toggled from the video player, F11 or the viewer. */
object FullScreen { val on = MutableStateFlow(false); fun toggle() { on.value = !on.value } }

object MainWindow { @Volatile var frame: Frame? = null }

object FileChoosers {
    private val images = setOf("jpg", "jpeg", "png", "webp", "bmp", "gif", "heic", "heif")

    /** Windows' own open dialog. */
    fun pickImage(onPicked: (File?) -> Unit) {
        val d = FileDialog(MainWindow.frame, "Choose a photo", FileDialog.LOAD)
        if (isWindows) d.file = images.joinToString(";") { "*.$it" } else d.setFilenameFilter { _, n -> n.substringAfterLast('.').lowercase() in images }
        d.isVisible = true
        onPicked(d.files.firstOrNull())
    }

    /** Windows' folder dialog (the Explorer-style one), or Swing's elsewhere. Runs off the UI thread; null = cancelled. */
    fun pickFolder(title: String, start: File?): File? {
        if (isWindows) runCatching { return WinFolderDialog.pick(title, start) }.onFailure { it.printStackTrace() }
        var out: File? = null
        javax.swing.SwingUtilities.invokeAndWait {
            val c = javax.swing.JFileChooser(start).apply { fileSelectionMode = javax.swing.JFileChooser.DIRECTORIES_ONLY; dialogTitle = title }
            if (c.showOpenDialog(MainWindow.frame) == javax.swing.JFileChooser.APPROVE_OPTION) out = c.selectedFile
        }
        return out
    }
}

/** No screen saver / sleep while a video plays or a scan runs. */
object KeepAwake {
    private interface Kernel32 : Library { fun SetThreadExecutionState(flags: Int): Int }
    private val k32 by lazy { if (isWindows) Native.load("kernel32", Kernel32::class.java) else null }
    private val holders = HashMap<Any, Boolean>()       // holder -> keeps the display on too
    private val thread = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "keep-awake").apply { isDaemon = true } }

    fun set(holder: Any, on: Boolean, display: Boolean = true) {
        val (any, screen) = synchronized(holders) {
            if (on) holders[holder] = display else holders.remove(holder)
            holders.isNotEmpty() to holders.values.any { it }
        }
        // ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED; the state belongs to the calling thread, so one thread
        thread.execute { runCatching { k32?.SetThreadExecutionState(0x80000000.toInt() or (if (any) 1 else 0) or (if (screen) 2 else 0)) } }
    }
}
