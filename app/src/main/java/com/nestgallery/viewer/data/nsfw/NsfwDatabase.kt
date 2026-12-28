package com.nestgallery.viewer.data.nsfw

import com.nestgallery.viewer.data.PathScope
import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import java.io.File

/** One scanned photo ready to be persisted; [lastModified]/[size] are the values seen when it was decoded. */
/** A folder that directly holds scanned photos (Settings > NSFW scan data). */
data class NsfwDataFolder(val path: String, val photos: Int, val withDetections: Int)

class NsfwScannedFile(val path: String, val lastModified: Long, val size: Long, val result: NsfwResult)

/**
 * SQLite store of NSFW detections, separate from the face database (own file, own versioning).
 *
 * Every row carries the [NsfwModel.id] that produced it, so each model variant keeps its own results: switching the
 * model in Settings and back again never throws a finished scan away.
 * nsfw_files: one row per scanned photo and model (also undecodable ones, width = 0, so they are not retried).
 * nsfw_detections: every region with score >= [YoloDecoder.MIN_SCORE]; the counting threshold is applied when loading,
 * so changing it never needs a rescan.
 */
class NsfwDatabase private constructor(context: Context) :
    SQLiteOpenHelper(context.applicationContext, DB_NAME, null, DB_VERSION) {

    override fun onConfigure(db: SQLiteDatabase) {
        super.onConfigure(db)
        db.enableWriteAheadLogging()
    }

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """CREATE TABLE IF NOT EXISTS nsfw_files (
                model TEXT NOT NULL, path TEXT NOT NULL, last_modified INTEGER NOT NULL, size INTEGER NOT NULL,
                width INTEGER NOT NULL, height INTEGER NOT NULL, ms INTEGER NOT NULL, scanned_at INTEGER NOT NULL,
                PRIMARY KEY(model, path))"""
        )
        db.execSQL(
            """CREATE TABLE IF NOT EXISTS nsfw_detections (
                model TEXT NOT NULL, path TEXT NOT NULL, label TEXT NOT NULL, score REAL NOT NULL,
                x INTEGER NOT NULL, y INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL)"""
        )
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_nsfw_det_model_path ON nsfw_detections(model, path)")
    }

    override fun onOpen(db: SQLiteDatabase) {
        super.onOpen(db)
        // results of models the app no longer ships (e.g. NudeNet 640m) are never shown again
        if (db.isReadOnly) return
        val keep = NsfwModels.ALL.joinToString(",") { "'${it.id}'" }
        db.execSQL("DELETE FROM nsfw_detections WHERE model NOT IN ($keep)")
        db.execSQL("DELETE FROM nsfw_files WHERE model NOT IN ($keep)")
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        // v1 held NudeNet + EraX results mixed under one model id: not reusable, the next scan redoes them.
        for (t in listOf("nsfw_files", "nsfw_detections", "meta")) db.execSQL("DROP TABLE IF EXISTS $t")
        onCreate(db)
    }

    /** path -> (lastModified, size) for every file under [folderPath] scanned with [model]; one query for the folder. */
    fun loadIndexedFiles(model: String, folderPath: String): HashMap<String, Pair<Long, Long>> {
        val scope = PathScope.of(folderPath)
        val out = HashMap<String, Pair<Long, Long>>()
        readableDatabase.rawQuery(
            "SELECT path, last_modified, size FROM nsfw_files WHERE model = ? AND ${scope.where("path")}",
            arrayOf(model, *scope.args)
        ).use { while (it.moveToNext()) out[it.getString(0)] = Pair(it.getLong(1), it.getLong(2)) }
        return out
    }

    /** Persists a batch of photos in one transaction, replacing older results of the same model for those paths. */
    fun saveBatch(model: String, files: List<NsfwScannedFile>) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            val now = System.currentTimeMillis()
            val det = db.compileStatement("INSERT INTO nsfw_detections(model,path,label,score,x,y,w,h) VALUES(?,?,?,?,?,?,?,?)")
            for (f in files) {
                db.delete("nsfw_detections", "model = ? AND path = ?", arrayOf(model, f.path))
                db.insertWithOnConflict("nsfw_files", null, ContentValues().apply {
                    put("model", model); put("path", f.path); put("last_modified", f.lastModified); put("size", f.size)
                    put("width", f.result.width); put("height", f.result.height); put("ms", f.result.ms); put("scanned_at", now)
                }, SQLiteDatabase.CONFLICT_REPLACE)
                for (d in f.result.detections) {
                    det.clearBindings()
                    det.bindString(1, model); det.bindString(2, f.path); det.bindString(3, d.label); det.bindDouble(4, d.score.toDouble())
                    det.bindLong(5, d.x.toLong()); det.bindLong(6, d.y.toLong()); det.bindLong(7, d.w.toLong()); det.bindLong(8, d.h.toLong())
                    det.executeInsert()
                }
            }
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    /** Every stored result of [model] (two scans joined in memory: ~100k detection rows load in well under a second). */
    fun loadAll(model: String): HashMap<String, NsfwResult> {
        val dets = HashMap<String, ArrayList<NsfwDetection>>()
        val labels = HashMap<String, String>()          // intern: 18 distinct strings for 100k rows
        readableDatabase.rawQuery("SELECT path, label, score, x, y, w, h FROM nsfw_detections WHERE model = ?", arrayOf(model)).use {
            while (it.moveToNext()) {
                val label = it.getString(1).let { l -> labels.getOrPut(l) { l } }
                dets.getOrPut(it.getString(0)) { ArrayList(4) }
                    .add(NsfwDetection(label, it.getFloat(2), it.getInt(3), it.getInt(4), it.getInt(5), it.getInt(6)))
            }
        }
        val out = HashMap<String, NsfwResult>()
        readableDatabase.rawQuery("SELECT path, width, height, ms FROM nsfw_files WHERE model = ?", arrayOf(model)).use {
            while (it.moveToNext()) {
                val path = it.getString(0)
                out[path] = NsfwResult(it.getInt(1), it.getInt(2), dets[path] ?: emptyList(), it.getLong(3))
            }
        }
        return out
    }

    /** Forgets [model]'s results under [folderPath] (the next scan redoes them). */
    fun clearFolder(model: String, folderPath: String) {
        val scope = PathScope.of(folderPath)
        val where = "model = ? AND ${scope.where("path")}"
        val db = writableDatabase
        db.beginTransaction()
        try {
            db.delete("nsfw_detections", where, arrayOf(model, *scope.args))
            db.delete("nsfw_files", where, arrayOf(model, *scope.args))
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    // ---- managing the stored data (Settings > NSFW scan data) -----------------------------------

    /** Every folder that directly holds scanned photos (any model): photos scanned, photos with any stored region. */
    fun scannedFolders(): List<NsfwDataFolder> {
        val photos = HashMap<String, HashSet<String>>()
        readableDatabase.rawQuery("SELECT path FROM nsfw_files", null).use {
            while (it.moveToNext()) { val p = it.getString(0); photos.getOrPut(File(p).parent ?: continue) { HashSet() }.add(p) }
        }
        val withHits = HashMap<String, HashSet<String>>()
        readableDatabase.rawQuery("SELECT DISTINCT path FROM nsfw_detections", null).use {
            while (it.moveToNext()) { val p = it.getString(0); withHits.getOrPut(File(p).parent ?: continue) { HashSet() }.add(p) }
        }
        return photos.map { (dir, set) -> NsfwDataFolder(dir, set.size, withHits[dir]?.size ?: 0) }
            .sortedWith(compareByDescending<NsfwDataFolder> { it.photos }.thenBy { it.path })
    }

    /** Forgets every model's results for the photos directly inside [folderPath] (not its subfolders). @return those paths */
    fun deleteFolder(folderPath: String): List<String> {
        val (root, lo, hi) = range(folderPath)
        val db = writableDatabase
        val paths = ArrayList<String>()
        db.beginTransaction()
        try {
            db.rawQuery("SELECT DISTINCT path FROM nsfw_files WHERE path >= ? AND path < ?", arrayOf(lo, hi)).use {
                while (it.moveToNext()) { val p = it.getString(0); if (File(p).parent == root) paths.add(p) }
            }
            for (p in paths) {
                db.delete("nsfw_detections", "path = ?", arrayOf(p))
                db.delete("nsfw_files", "path = ?", arrayOf(p))
            }
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
        return paths
    }

    fun clearAll() {
        val db = writableDatabase
        db.beginTransaction()
        try {
            db.execSQL("DELETE FROM nsfw_detections"); db.execSQL("DELETE FROM nsfw_files")
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    /** Gives the space of deleted rows back to the file system. */
    fun vacuum() {
        writableDatabase.execSQL("VACUUM")
        writableDatabase.rawQuery("PRAGMA wal_checkpoint(TRUNCATE)", null).use { it.moveToFirst() }
    }

    /** [folderPath] itself, and the half-open range of paths strictly inside it ('0' sorts right after '/'). */
    private fun range(folderPath: String): Triple<String, String, String> {
        val root = folderPath.trimEnd(File.separatorChar, '/')
        val sep = File.separatorChar
        return Triple(root, "$root$sep", "$root${sep + 1}")
    }

    companion object {
        const val DB_NAME = "nest_nsfw.db"
        private const val DB_VERSION = 2
        @Volatile private var INSTANCE: NsfwDatabase? = null
        fun getInstance(context: Context): NsfwDatabase =
            INSTANCE ?: synchronized(this) { INSTANCE ?: NsfwDatabase(context).also { INSTANCE = it } }
    }
}
