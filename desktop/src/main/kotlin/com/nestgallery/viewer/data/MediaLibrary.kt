package com.nestgallery.viewer.data

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import android.net.Uri
import com.drew.imaging.ImageMetadataReader
import com.drew.metadata.exif.ExifSubIFDDirectory
import com.nestgallery.viewer.platform.Mount
import com.nestgallery.viewer.platform.VideoInfo
import com.nestgallery.viewer.platform.Vlc
import com.nestgallery.viewer.platform.isWindows
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.file.FileSystems
import java.nio.file.StandardWatchEventKinds
import java.nio.file.WatchEvent
import java.time.Instant
import java.time.ZoneId
import java.util.TimeZone
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

class MediaItem(
    val id: Long, val uri: Uri, val entry: DocEntry, val dateMs: Long, val epochDay: Long,
    val albumId: String, val albumName: String, val durationMs: Long
)

class Album(val id: String, val name: String, val items: List<MediaItem>) {
    val cover: MediaItem get() = items.first()
}

/**
 * The gallery view's photos and videos: everything under the mounted folders (what MediaStore is on the phone). They
 * are walked at start and whenever Windows reports a change in one. EXIF dates and video lengths are read once in
 * the background and kept in a small database. Folders holding a `.nomedia` file and hidden ones are left out, as on
 * the phone; the file explorer still lists them.
 */
class MediaLibrary private constructor(private val context: Context) {
    private val _items = MutableStateFlow<List<MediaItem>?>(null)
    val items: StateFlow<List<MediaItem>?> = _items.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var loadJob: Job? = null
    private var roots: List<File> = emptyList()
    private val watches = HashMap<File, Job>()
    private val ids = ConcurrentHashMap<String, Long>()
    private val nextId = AtomicLong(1)
    private val index by lazy { Index(context) }

    /** Reads the mounted folders; called again whenever they change. */
    @Synchronized
    fun start() {
        val now = Mount.folders.value
        if (now == roots) return
        (roots - now.toSet()).forEach { watches.remove(it)?.cancel() }
        for (dir in now - roots.toSet()) watches[dir] = scope.launch { follow(dir) }
        roots = now
        // an unmounted folder's photos go at once, a new one's appear when it has been read
        val left = now.map { it.path.trimEnd(File.separatorChar) + File.separatorChar }
        _items.value = _items.value?.filter { i -> left.any { i.entry.file.path.startsWith(it) } }
        reload()
    }

    @Synchronized
    fun reload(debounceMs: Long = 0) {
        val dirs = roots
        loadJob?.cancel()
        loadJob = scope.launch {
            if (debounceMs > 0) delay(debounceMs)
            val files = walk(dirs)
            _items.value = build(files)
            if (readDetails(files)) _items.value = build(files)
        }
    }

    class RefreshResult(val added: Int, val removed: Int, val total: Int)

    suspend fun refresh(): RefreshResult = withContext(Dispatchers.IO) {
        val before = _items.value.orEmpty().mapTo(HashSet()) { it.id }
        GalleryCache.clearAll()
        val now = build(walk(roots))
        _items.value = now
        reload()                                                     // dates and lengths of what is new
        val after = now.mapTo(HashSet()) { it.id }
        RefreshResult(after.count { it !in before }, before.count { it !in after }, now.size)
    }

    /** One mounted folder can be inside another: every folder is read once. */
    private suspend fun walk(dirs: List<File>): List<DocEntry> {
        val out = ArrayList<DocEntry>()
        val seen = HashSet(dirs)
        val queue = ArrayDeque(dirs)
        while (queue.isNotEmpty()) {
            currentCoroutineContext().ensureActive()
            val d = queue.removeFirst()
            if (File(d, ".nomedia").exists()) continue
            for (e in listFolderFast(d, hideHidden = true, sort = SortBy.DATE)) {
                if (e.isArchive) continue
                if (e.isDirectory) { if (!isHiddenOnWindows(e.file) && seen.add(e.file)) queue.addLast(e.file) } else out += e
            }
        }
        return out
    }

    private fun isHiddenOnWindows(f: File) = isWindows && f.isHidden

    private fun build(files: List<DocEntry>): List<MediaItem> {
        val zone = ZoneId.systemDefault()
        return files.map { e ->
            val known = index.get(e)
            val date = known?.taken?.takeIf { it > 0 } ?: e.modified
            val parent = e.file.parentFile
            MediaItem(
                id = ids.getOrPut(e.file.path) { nextId.getAndIncrement() }, uri = Uri.fromFile(e.file), entry = e, dateMs = date,
                epochDay = Instant.ofEpochMilli(date).atZone(zone).toLocalDate().toEpochDay(),
                albumId = parent.path, albumName = parent.name.ifEmpty { parent.path }, durationMs = known?.duration ?: 0L
            )
        }.sortedWith(compareByDescending<MediaItem> { it.dateMs }.thenBy { it.entry.file.path })
    }

    /** Reads what isn't in the index yet; true if anything was added. */
    private suspend fun readDetails(files: List<DocEntry>): Boolean {
        val todo = files.filter { index.get(it) == null && (it.isVideo || it.file.extension.lowercase() in EXIF_TYPES) }
        if (todo.isEmpty()) return false
        val photos = Semaphore(4); val videos = Semaphore(2)
        for (chunk in todo.chunked(400)) {
            val found = ConcurrentHashMap<DocEntry, Details>()
            coroutineScope {
                for (e in chunk) launch {
                    (if (e.isVideo) videos else photos).withPermit {
                        found[e] = if (e.isVideo) Details(0, duration(e.file)) else Details(taken(e.file), 0)
                    }
                }
            }
            index.put(found)
        }
        return true
    }

    private fun duration(f: File): Long = runCatching {
        if (Vlc.lib == null) 0L else VideoInfo.read(f)?.durationMs ?: 0L
    }.getOrDefault(0L)

    private fun taken(f: File): Long = runCatching {
        ImageMetadataReader.readMetadata(f).getFirstDirectoryOfType(ExifSubIFDDirectory::class.java)
            ?.getDateOriginal(TimeZone.getDefault())?.time ?: 0L
    }.getOrDefault(0L)

    /** Follows one mounted folder for as long as it is mounted, also when its drive goes away and comes back. */
    private suspend fun follow(dir: File) {
        if (!isWindows) return
        while (true) {
            while (!dir.isDirectory) delay(3000)
            try { watch(dir) }
            catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (e: Exception) { println("Not watching ${dir.path}: $e"); if (dir.isDirectory) return }
            delay(3000)
            reload()
            while (!dir.isDirectory) delay(3000)
            reload()
        }
    }

    /** Windows reports changes in the whole tree through one handle on the folder. Returns when the folder is gone. */
    private suspend fun watch(dir: File) {
        FileSystems.getDefault().newWatchService().use { ws ->
            val kinds = arrayOf<WatchEvent.Kind<*>>(StandardWatchEventKinds.ENTRY_CREATE, StandardWatchEventKinds.ENTRY_DELETE, StandardWatchEventKinds.ENTRY_MODIFY)
            dir.toPath().register(ws, kinds, com.sun.nio.file.ExtendedWatchEventModifier.FILE_TREE)
            while (currentCoroutineContext().isActive) {
                val key = ws.poll()
                if (key == null) { delay(1000); continue }
                val ours = key.pollEvents().all { e ->
                    val p = e.context() as? java.nio.file.Path ?: return@all false       // overflow: look again
                    dir.toPath().resolve(p).startsWith(com.nestgallery.viewer.platform.AppDirs.home.toPath())
                }
                if (!key.reset()) return
                if (!ours) reload(debounceMs = 1500)
            }
        }
    }

    suspend fun delete(items: Collection<MediaItem>): Int = withContext(Dispatchers.IO) {
        val gone = items.filter { !it.entry.file.exists() || it.entry.file.delete() }
        GalleryCache.clearAll()
        val goneIds = gone.mapTo(HashSet()) { it.id }
        _items.value = _items.value?.filter { it.id !in goneIds }
        gone.size
    }

    fun dropPaths(paths: Collection<String>) {
        if (paths.isEmpty()) return
        val exact = paths.toHashSet()
        val prefixes = paths.map { it.trimEnd(File.separatorChar) + File.separator }
        _items.value = _items.value?.filter { i -> val p = i.entry.file.path; p !in exact && prefixes.none { p.startsWith(it) } }
        if (_items.value != null) reload(debounceMs = 1500)
    }

    fun forgetMissing(item: MediaItem) { _items.value = _items.value?.filter { it.id != item.id } }

    private class Details(val taken: Long, val duration: Long)

    /** path -> date taken / length, valid while size and modification time stay the same. */
    private class Index(context: Context) : SQLiteOpenHelper(context, "media.db", null, 1) {
        private class Row(val stamp: String, val d: Details)
        private val rows = ConcurrentHashMap<String, Row>()
        private fun stamp(e: DocEntry) = "${e.size}:${e.modified}"

        init {
            readableDatabase.rawQuery("SELECT path, stamp, taken, duration FROM media", null).use { c ->
                while (c.moveToNext()) rows[c.getString(0)!!] = Row(c.getString(1)!!, Details(c.getLong(2), c.getLong(3)))
            }
        }

        fun get(e: DocEntry): Details? = rows[e.file.path]?.takeIf { it.stamp == stamp(e) }?.d

        fun put(found: Map<DocEntry, Details>) {
            val db = writableDatabase
            db.beginTransaction()
            try {
                for ((e, d) in found) {
                    db.insertWithOnConflict("media", null, ContentValues().apply {
                        put("path", e.file.path); put("stamp", stamp(e)); put("taken", d.taken); put("duration", d.duration)
                    }, SQLiteDatabase.CONFLICT_REPLACE)
                    rows[e.file.path] = Row(stamp(e), d)
                }
                db.setTransactionSuccessful()
            } finally { db.endTransaction() }
        }

        override fun onConfigure(db: SQLiteDatabase) { db.enableWriteAheadLogging() }
        override fun onCreate(db: SQLiteDatabase) =
            db.execSQL("CREATE TABLE media(path TEXT PRIMARY KEY, stamp TEXT NOT NULL, taken INTEGER NOT NULL, duration INTEGER NOT NULL)")
        override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {}
    }

    companion object {
        private val EXIF_TYPES = setOf("jpg", "jpeg", "heic", "heif")
        private var instance: MediaLibrary? = null
        @Synchronized
        fun getInstance(context: Context): MediaLibrary = instance ?: MediaLibrary(context).also { instance = it }

        /** Folders as albums, the one with the newest photo first. */
        fun albums(items: List<MediaItem>): List<Album> {
            val groups = LinkedHashMap<String, ArrayList<MediaItem>>()
            for (item in items) groups.getOrPut(item.albumId) { ArrayList() }.add(item)
            return groups.map { (id, list) -> Album(id, list.first().albumName, list) }.sortedByDescending { it.cover.dateMs }
        }

        const val VIDEOS_ALBUM = "::videos"
    }
}
