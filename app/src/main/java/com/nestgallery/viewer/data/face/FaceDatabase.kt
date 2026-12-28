package com.nestgallery.viewer.data.face

import com.nestgallery.viewer.data.PathScope
import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import android.graphics.RectF
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder

data class PersonEntity(
    val id: Long,
    val name: String,
    val coverFaceId: Long,
    val faceCount: Int,
    val coverThumbnailPath: String?
)

data class FaceMatch(
    val filePath: String,
    /** Raw cosine similarity of the embeddings. Use [FaceMath.matchProbability] for a 0..1 display score. */
    val similarity: Float,
    val faceRect: RectF?,
    val thumbnailPath: String? = null
)

data class FaceDbStats(val totalPhotosIndexed: Int, val totalFacesFound: Int, val totalPeople: Int)

/** A face ready to be persisted. */
class NewFace(val bounds: RectF, val landmarksNorm: FloatArray, val embedding: FloatArray, val quality: Float)

/** Everything detected in one photo; [lastModified]/[size] are the values seen when it was decoded. */
class ScannedFile(val path: String, val lastModified: Long, val size: Long, val faces: List<NewFace>)

/** One face row as loaded into the in-memory index. */
class StoredFace(val id: Long, val path: String, val personId: Long, val quality: Float, val embedding: FloatArray)

class FaceLocation(val path: String, val landmarksNorm: FloatArray)

/** A folder that directly holds scanned photos (Settings > Face scan data). */
data class FaceDataFolder(val path: String, val photos: Int, val faces: Int)

/** What [FaceDatabase.deleteFolder] removed, so the in-memory index and thumbnails can follow. */
class DeletedFaces(val paths: List<String>, val faceIds: List<Long>, val thumbnails: List<String>, val people: Set<Long>)

/**
 * SQLite persistence for indexed photos, face embeddings and people.
 *
 * person_id: > 0 person, 0 not yet assigned, -1 dismissed by the user (never re-clustered).
 * Embeddings are stored as int8 + scale (516 bytes instead of 2 KB); the in-memory index uses the same format.
 */
class FaceDatabase private constructor(context: Context) :
    SQLiteOpenHelper(context.applicationContext, DB_NAME, null, DB_VERSION) {

    override fun onConfigure(db: SQLiteDatabase) {
        super.onConfigure(db)
        db.enableWriteAheadLogging()          // commits no longer block readers; far cheaper fsyncs
    }

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT)")
        db.execSQL(
            """CREATE TABLE IF NOT EXISTS indexed_files (
                path TEXT PRIMARY KEY, last_modified INTEGER NOT NULL, size INTEGER NOT NULL,
                face_count INTEGER NOT NULL, scanned_at INTEGER NOT NULL)"""
        )
        // locked = the user curated this person (merged, corrected, answered "same person?"): never regrouped.
        db.execSQL(
            """CREATE TABLE IF NOT EXISTS people (
                id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, named INTEGER NOT NULL DEFAULT 0,
                cover_face_id INTEGER DEFAULT 0, face_count INTEGER DEFAULT 0, updated_at INTEGER NOT NULL,
                locked INTEGER NOT NULL DEFAULT 0)"""
        )
        db.execSQL(
            """CREATE TABLE IF NOT EXISTS faces (
                id INTEGER PRIMARY KEY AUTOINCREMENT, file_path TEXT NOT NULL,
                rect_left REAL NOT NULL, rect_top REAL NOT NULL, rect_right REAL NOT NULL, rect_bottom REAL NOT NULL,
                landmarks BLOB, quality REAL NOT NULL DEFAULT 0, person_id INTEGER DEFAULT 0,
                embedding BLOB NOT NULL, thumbnail_path TEXT, created_at INTEGER NOT NULL)"""
        )
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_faces_file_path ON faces(file_path)")
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_faces_person_id ON faces(person_id)")
        createRejections(db)
        createNotSame(db)
        db.execSQL("INSERT OR REPLACE INTO meta(key,value) VALUES('model', '${ArcFaceEmbedder.MODEL_ID}')")
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        if (oldVersion < 3) {
            // Embeddings from the old FaceNet model live in a different vector space - they cannot be reused.
            dropAll(db)
            onCreate(db)
            return
        }
        // v4: "not this person" corrections. (A different embedding model is still caught by the check in onOpen.)
        if (oldVersion < 4) createRejections(db)
        // v5: people the user curated are locked; "same person?" answered "no" is remembered.
        if (oldVersion < 5) {
            db.execSQL("ALTER TABLE people ADD COLUMN locked INTEGER NOT NULL DEFAULT 0")
            createNotSame(db)
        }
    }

    /** face_id must never be grouped into person_id again (the user removed it from that person). */
    private fun createRejections(db: SQLiteDatabase) {
        db.execSQL("CREATE TABLE IF NOT EXISTS face_rejections (face_id INTEGER NOT NULL, person_id INTEGER NOT NULL, PRIMARY KEY(face_id, person_id))")
    }

    /** The user said persons a and b (a < b) are different people: never merged, never asked again. */
    private fun createNotSame(db: SQLiteDatabase) {
        db.execSQL("CREATE TABLE IF NOT EXISTS person_not_same (a INTEGER NOT NULL, b INTEGER NOT NULL, PRIMARY KEY(a, b))")
    }

    override fun onOpen(db: SQLiteDatabase) {
        super.onOpen(db)
        // Safety net: a different embedding model than the one that wrote the data => start clean.
        val stored = db.rawQuery("SELECT value FROM meta WHERE key='model'", null).use { if (it.moveToFirst()) it.getString(0) else null }
        if (stored != ArcFaceEmbedder.MODEL_ID && !db.isReadOnly) { dropAll(db); onCreate(db) }
    }

    private fun dropAll(db: SQLiteDatabase) {
        for (t in listOf("faces", "people", "indexed_files", "meta", "face_rejections", "person_not_same")) db.execSQL("DROP TABLE IF EXISTS $t")
    }

    // ---- scanning ------------------------------------------------------------------------------

    /** path -> (lastModified, size) for every indexed file under [folderPath]; one query instead of one per photo. */
    fun loadIndexedFiles(folderPath: String): HashMap<String, Pair<Long, Long>> {
        val scope = PathScope.of(folderPath)
        val out = HashMap<String, Pair<Long, Long>>()
        readableDatabase.rawQuery(
            "SELECT path, last_modified, size FROM indexed_files WHERE ${scope.where("path")}", scope.args
        ).use { while (it.moveToNext()) out[it.getString(0)] = Pair(it.getLong(1), it.getLong(2)) }
        return out
    }

    /**
     * Persists a whole batch of photos in ONE transaction (the old code committed - i.e. fsynced - per photo).
     * @return for each saved face, in order: its new row id, flattened across [files]
     */
    fun saveBatch(files: List<ScannedFile>): List<List<Long>> {
        val db = writableDatabase
        val ids = ArrayList<List<Long>>(files.size)
        db.beginTransaction()
        try {
            val now = System.currentTimeMillis()
            val insertFace = db.compileStatement(
                "INSERT INTO faces(file_path,rect_left,rect_top,rect_right,rect_bottom,landmarks,quality,person_id,embedding,created_at) VALUES(?,?,?,?,?,?,?,0,?,?)"
            )
            for (f in files) {
                db.execSQL("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE file_path = ?)", arrayOf(f.path))
                db.delete("faces", "file_path = ?", arrayOf(f.path))
                val faceIds = ArrayList<Long>(f.faces.size)
                for (face in f.faces) {
                    insertFace.clearBindings()
                    insertFace.bindString(1, f.path)
                    insertFace.bindDouble(2, face.bounds.left.toDouble()); insertFace.bindDouble(3, face.bounds.top.toDouble())
                    insertFace.bindDouble(4, face.bounds.right.toDouble()); insertFace.bindDouble(5, face.bounds.bottom.toDouble())
                    insertFace.bindBlob(6, floatsToBytes(face.landmarksNorm))
                    insertFace.bindDouble(7, face.quality.toDouble())
                    insertFace.bindBlob(8, encodeEmbedding(face.embedding))
                    insertFace.bindLong(9, now)
                    faceIds.add(insertFace.executeInsert())
                }
                ids.add(faceIds)
                val cv = ContentValues().apply {
                    put("path", f.path); put("last_modified", f.lastModified); put("size", f.size)
                    put("face_count", f.faces.size); put("scanned_at", now)
                }
                db.insertWithOnConflict("indexed_files", null, cv, SQLiteDatabase.CONFLICT_REPLACE)
            }
            insertFace.close()
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
        return ids
    }

    /** Streams every stored face, or those inside [scope] (used to build the in-memory index). */
    internal fun forEachFace(scope: PathScope?, block: (StoredFace) -> Unit) {
        val where = if (scope == null) "" else " WHERE ${scope.where("file_path")}"
        readableDatabase.rawQuery("SELECT id, file_path, person_id, quality, embedding FROM faces$where", scope?.args).use {
            while (it.moveToNext()) block(StoredFace(it.getLong(0), it.getString(1), it.getLong(2), it.getFloat(3), decodeEmbedding(it.getBlob(4))))
        }
    }

    // ---- people / clustering --------------------------------------------------------------------

    fun namedPersonIds(): Set<Long> {
        val out = HashSet<Long>()
        readableDatabase.rawQuery("SELECT id FROM people WHERE named = 1", null).use { while (it.moveToNext()) out.add(it.getLong(0)) }
        return out
    }

    /** People a grouping run keeps as they are: named, or curated by the user (locked). */
    fun keptPersonIds(): Set<Long> {
        val out = HashSet<Long>()
        readableDatabase.rawQuery("SELECT id FROM people WHERE named = 1 OR locked = 1", null).use { while (it.moveToNext()) out.add(it.getLong(0)) }
        return out
    }

    fun lockPeople(ids: Collection<Long>) {
        if (ids.isEmpty()) return
        writableDatabase.execSQL("UPDATE people SET locked = 1 WHERE id IN (${ids.joinToString(",")})")
    }

    fun notSamePairs(): Set<Pair<Long, Long>> {
        val out = HashSet<Pair<Long, Long>>()
        readableDatabase.rawQuery("SELECT a, b FROM person_not_same", null).use { while (it.moveToNext()) out.add(it.getLong(0) to it.getLong(1)) }
        return out
    }

    /** "Same person?" answered no: [a] and [b] stay apart and are locked (the user has looked at both). */
    fun markNotSame(a: Long, b: Long) {
        if (a == b) return
        val db = writableDatabase
        db.beginTransaction()
        try {
            db.execSQL("INSERT OR IGNORE INTO person_not_same(a, b) VALUES(?, ?)", arrayOf(minOf(a, b), maxOf(a, b)))
            db.execSQL("UPDATE people SET locked = 1 WHERE id IN (?, ?)", arrayOf(a, b))
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    fun getMeta(key: String): String? =
        readableDatabase.rawQuery("SELECT value FROM meta WHERE key = ?", arrayOf(key)).use { if (it.moveToFirst()) it.getString(0) else null }

    fun setMeta(key: String, value: String) {
        writableDatabase.execSQL("INSERT OR REPLACE INTO meta(key,value) VALUES(?,?)", arrayOf(key, value))
    }

    /**
     * Un-groups every person the user has not named - including merges and corrections on unnamed people - so the
     * next clustering run rebuilds them from scratch ("Regroup people"). With [scope], only faces inside it.
     */
    internal fun unassignUnnamedPeople(scope: PathScope? = null) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            val where = if (scope == null) "" else " AND ${scope.where("file_path")}"
            // people that also have faces outside the scope stay, without the user's corrections
            if (scope != null) db.execSQL("UPDATE people SET locked = 0 WHERE named = 0 AND id IN (SELECT person_id FROM faces WHERE person_id > 0$where)", scope.args)
            db.execSQL("UPDATE faces SET person_id = 0 WHERE person_id > 0 AND person_id NOT IN (SELECT id FROM people WHERE named = 1)$where",
                scope?.args ?: emptyArray<String>())
            if (scope == null) db.execSQL("DELETE FROM people WHERE named = 0")
            else db.execSQL("DELETE FROM people WHERE named = 0 AND id NOT IN (SELECT person_id FROM faces WHERE person_id > 0)")
            db.execSQL("DELETE FROM face_rejections WHERE person_id NOT IN (SELECT id FROM people)")
            dropDanglingPairs(db)
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    fun maxPersonId(): Long =
        readableDatabase.rawQuery("SELECT COALESCE(MAX(id),0) FROM people", null).use { if (it.moveToFirst()) it.getLong(0) else 0L }

    /** Writes the result of a clustering run in one transaction. Names the user typed are never overwritten. */
    fun applyClustering(
        changedFaces: List<Pair<Long, Long>>,        // faceId -> personId
        faceCounts: Map<Long, Int>,
        coverFaceByPerson: Map<Long, Long>
    ) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            val now = System.currentTimeMillis()
            val upd = db.compileStatement("UPDATE faces SET person_id = ? WHERE id = ?")
            for ((faceId, personId) in changedFaces) { upd.bindLong(1, personId); upd.bindLong(2, faceId); upd.executeUpdateDelete() }
            upd.close()
            val insert = db.compileStatement("INSERT OR IGNORE INTO people(id,name,named,cover_face_id,face_count,updated_at) VALUES(?,?,0,0,0,?)")
            val update = db.compileStatement("UPDATE people SET cover_face_id = ?, face_count = ?, updated_at = ? WHERE id = ?")
            for ((personId, count) in faceCounts) {
                insert.bindLong(1, personId); insert.bindString(2, "Person $personId"); insert.bindLong(3, now); insert.executeInsert()
                update.bindLong(1, coverFaceByPerson[personId] ?: 0L); update.bindLong(2, count.toLong())
                update.bindLong(3, now); update.bindLong(4, personId); update.executeUpdateDelete()
            }
            insert.close(); update.close()
            db.execSQL("DELETE FROM people WHERE named = 0 AND id NOT IN (SELECT DISTINCT person_id FROM faces WHERE person_id > 0)")
            dropDanglingPairs(db)
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    /** faceId -> person ids that face must never be grouped into again. */
    fun loadRejections(): Map<Long, Set<Long>> {
        val out = HashMap<Long, MutableSet<Long>>()
        readableDatabase.rawQuery("SELECT face_id, person_id FROM face_rejections", null).use {
            while (it.moveToNext()) out.getOrPut(it.getLong(0)) { HashSet() }.add(it.getLong(1))
        }
        return out
    }

    /**
     * "Not this person": the faces of [personId] in [paths] become ungrouped and remember the rejection, so
     * clustering never puts them back (they may still be grouped with someone else).
     * @return ids of the faces that were removed
     */
    fun removePhotosFromPerson(personId: Long, paths: Collection<String>): List<Long> {
        val db = writableDatabase
        val removed = ArrayList<Long>()
        db.beginTransaction()
        try {
            for (path in paths) {
                db.rawQuery("SELECT id FROM faces WHERE person_id = ? AND file_path = ?", arrayOf(personId.toString(), path)).use {
                    while (it.moveToNext()) removed.add(it.getLong(0))
                }
            }
            val reject = db.compileStatement("INSERT OR IGNORE INTO face_rejections(face_id, person_id) VALUES(?, ?)")
            val unassign = db.compileStatement("UPDATE faces SET person_id = 0 WHERE id = ?")
            for (id in removed) {
                reject.bindLong(1, id); reject.bindLong(2, personId); reject.executeInsert()
                unassign.bindLong(1, id); unassign.executeUpdateDelete()
            }
            reject.close(); unassign.close()
            if (removed.isNotEmpty()) db.execSQL("UPDATE people SET locked = 1 WHERE id = ?", arrayOf(personId))
            refreshPersonCounts(db)
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
        return removed
    }

    /**
     * Moves every face of [sources] into [target], which becomes locked (the user built it). If [target] has no name
     * but one of the sources does, the target takes that name. Rejections and "not the same as" answers of a source
     * carry over to the target.
     */
    fun mergePeople(target: Long, sources: Collection<Long>) {
        val others = sources.filter { it != target && it > 0 }
        if (others.isEmpty()) return
        val db = writableDatabase
        db.beginTransaction()
        try {
            db.execSQL("UPDATE people SET locked = 1 WHERE id = ?", arrayOf(target))
            val inherited = HashSet<Long>()
            db.rawQuery("SELECT a, b FROM person_not_same WHERE a IN (${others.joinToString(",")}) OR b IN (${others.joinToString(",")})", null).use {
                while (it.moveToNext()) { val a = it.getLong(0); val b = it.getLong(1); inherited.add(if (a in others) b else a) }
            }
            for (o in inherited) if (o != target && o !in others)
                db.execSQL("INSERT OR IGNORE INTO person_not_same(a, b) VALUES(?, ?)", arrayOf(minOf(o, target), maxOf(o, target)))
            val targetNamed = db.rawQuery("SELECT named FROM people WHERE id = ?", arrayOf(target.toString())).use { it.moveToFirst() && it.getInt(0) == 1 }
            if (!targetNamed) {
                val inList = others.joinToString(",")
                db.rawQuery("SELECT name FROM people WHERE named = 1 AND id IN ($inList) ORDER BY face_count DESC LIMIT 1", null).use {
                    if (it.moveToFirst()) db.execSQL("UPDATE people SET name = ?, named = 1 WHERE id = ?", arrayOf(it.getString(0), target))
                }
            }
            for (src in others) {
                db.execSQL("UPDATE faces SET person_id = ? WHERE person_id = ?", arrayOf(target, src))
                db.execSQL("UPDATE OR IGNORE face_rejections SET person_id = ? WHERE person_id = ?", arrayOf(target, src))
                db.execSQL("DELETE FROM face_rejections WHERE person_id = ?", arrayOf(src))
                db.execSQL("DELETE FROM people WHERE id = ?", arrayOf(src))
            }
            refreshPersonCounts(db)
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    private fun refreshPersonCounts(db: SQLiteDatabase) {
        db.execSQL("UPDATE people SET face_count = (SELECT COUNT(*) FROM faces WHERE faces.person_id = people.id)")
        // An unnamed person left without faces is gone; a named one is kept (the name is the user's work).
        db.execSQL("DELETE FROM people WHERE named = 0 AND face_count = 0")
        dropDanglingPairs(db)
    }

    private fun dropDanglingPairs(db: SQLiteDatabase) {
        db.execSQL("DELETE FROM person_not_same WHERE a NOT IN (SELECT id FROM people) OR b NOT IN (SELECT id FROM people)")
    }

    // ---- files moved / deleted in the app's file manager -----------------------------------------------------------

    /**
     * Files or folders were moved / renamed (old path -> new path): their faces, people and corrections stay as they
     * are, only the paths change (a folder's change applies to everything under it).
     */
    fun movePaths(moves: List<Pair<String, String>>) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            for ((from, to) in moves) {
                val (eq, lo, hi) = range(from)
                val tail = eq.length + 1   // SQL substr is 1-based: the "/rest" after the old folder
                db.execSQL("UPDATE faces SET file_path = ? WHERE file_path = ?", arrayOf(to, eq))
                db.execSQL("UPDATE faces SET file_path = ? || substr(file_path, ?) WHERE file_path >= ? AND file_path < ?", arrayOf<Any>(to, tail, lo, hi))
                db.execSQL("UPDATE OR REPLACE indexed_files SET path = ? WHERE path = ?", arrayOf(to, eq))
                db.execSQL("UPDATE OR REPLACE indexed_files SET path = ? || substr(path, ?) WHERE path >= ? AND path < ?", arrayOf<Any>(to, tail, lo, hi))
            }
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    /** Files or folders were deleted: their faces go (people left without faces are dropped unless named). */
    fun forgetPaths(paths: Collection<String>) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            for (path in paths) {
                val (eq, lo, hi) = range(path)
                val where = "file_path = ? OR (file_path >= ? AND file_path < ?)"
                db.execSQL("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE $where)", arrayOf(eq, lo, hi))
                db.execSQL("DELETE FROM faces WHERE $where", arrayOf(eq, lo, hi))
                db.execSQL("DELETE FROM indexed_files WHERE path = ? OR (path >= ? AND path < ?)", arrayOf(eq, lo, hi))
            }
            refreshPersonCounts(db)
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    fun getFaceLocation(faceId: Long): FaceLocation? =
        readableDatabase.rawQuery("SELECT file_path, landmarks FROM faces WHERE id = ?", arrayOf(faceId.toString())).use {
            if (it.moveToFirst() && !it.isNull(1)) FaceLocation(it.getString(0), bytesToFloats(it.getBlob(1))) else null
        }

    fun setThumbnail(faceId: Long, path: String) {
        writableDatabase.update("faces", ContentValues().apply { put("thumbnail_path", path) }, "id = ?", arrayOf(faceId.toString()))
    }

    fun hasThumbnail(faceId: Long): String? =
        readableDatabase.rawQuery("SELECT thumbnail_path FROM faces WHERE id = ?", arrayOf(faceId.toString())).use {
            if (it.moveToFirst()) it.getString(0) else null
        }

    /** People with at least [MIN_FACES_TO_SHOW] faces inside the folder tree (one-off strangers stay hidden). */
    fun getPeopleInFolder(folderPath: String): List<PersonEntity> {
        val scope = PathScope.of(folderPath)
        val sql = """
            SELECT p.id, p.name, p.cover_face_id, COUNT(f.id) AS n, fc.thumbnail_path
            FROM faces f JOIN people p ON p.id = f.person_id
            LEFT JOIN faces fc ON fc.id = p.cover_face_id
            WHERE f.person_id > 0 AND ${scope.where("f.file_path")}
            GROUP BY p.id HAVING n >= $MIN_FACES_TO_SHOW
            ORDER BY n DESC, p.id ASC"""
        val out = ArrayList<PersonEntity>()
        readableDatabase.rawQuery(sql, scope.args).use {
            while (it.moveToNext()) out.add(PersonEntity(it.getLong(0), it.getString(1), it.getLong(2), it.getInt(3), it.getString(4)))
        }
        return out
    }

    fun getPersonById(personId: Long): PersonEntity? =
        readableDatabase.rawQuery(
            "SELECT p.id, p.name, p.cover_face_id, p.face_count, f.thumbnail_path FROM people p LEFT JOIN faces f ON f.id = p.cover_face_id WHERE p.id = ?",
            arrayOf(personId.toString())
        ).use { if (it.moveToFirst()) PersonEntity(it.getLong(0), it.getString(1), it.getLong(2), it.getInt(3), it.getString(4)) else null }

    fun getImagePathsForPerson(personId: Long, folderPath: String? = null): List<String> {
        val out = ArrayList<String>()
        if (folderPath != null) {
            val scope = PathScope.of(folderPath)
            readableDatabase.rawQuery(
                "SELECT DISTINCT file_path FROM faces WHERE person_id = ? AND ${scope.where("file_path")} ORDER BY file_path",
                arrayOf(personId.toString(), *scope.args)
            ).use { while (it.moveToNext()) out.add(it.getString(0)) }
        } else {
            readableDatabase.rawQuery("SELECT DISTINCT file_path FROM faces WHERE person_id = ? ORDER BY file_path", arrayOf(personId.toString()))
                .use { while (it.moveToNext()) out.add(it.getString(0)) }
        }
        return out
    }

    fun renamePerson(personId: Long, newName: String) {
        writableDatabase.update(
            "people", ContentValues().apply { put("name", newName); put("named", 1); put("updated_at", System.currentTimeMillis()) },
            "id = ?", arrayOf(personId.toString())
        )
    }

    /** Removes the person and marks their faces "dismissed" (-1) so the next scan doesn't simply recreate them. */
    fun deletePerson(personId: Long) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            db.delete("people", "id = ?", arrayOf(personId.toString()))
            db.delete("face_rejections", "person_id = ?", arrayOf(personId.toString()))
            dropDanglingPairs(db)
            db.update("faces", ContentValues().apply { put("person_id", -1L) }, "person_id = ?", arrayOf(personId.toString()))
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    fun getFolderStats(folderPath: String): FaceDbStats {
        val scope = PathScope.of(folderPath)
        fun count(sql: String): Int = readableDatabase.rawQuery(sql, scope.args).use { if (it.moveToFirst()) it.getInt(0) else 0 }
        return FaceDbStats(
            count("SELECT COUNT(*) FROM indexed_files WHERE ${scope.where("path")}"),
            count("SELECT COUNT(*) FROM faces WHERE ${scope.where("file_path")}"),
            count("SELECT COUNT(DISTINCT person_id) FROM faces WHERE person_id > 0 AND ${scope.where("file_path")}")
        )
    }

    // ---- managing the stored data (Settings > Face scan data) ------------------------------------

    fun totalStats(): FaceDbStats {
        fun count(sql: String): Int = readableDatabase.rawQuery(sql, null).use { if (it.moveToFirst()) it.getInt(0) else 0 }
        return FaceDbStats(
            count("SELECT COUNT(*) FROM indexed_files"),
            count("SELECT COUNT(*) FROM faces"),
            count("SELECT COUNT(*) FROM people")
        )
    }

    /** Every folder that directly holds scanned photos, with its photo / face counts; most photos first. */
    fun scannedFolders(): List<FaceDataFolder> {
        val photos = HashMap<String, Int>()
        val faces = HashMap<String, Int>()
        readableDatabase.rawQuery("SELECT path, face_count FROM indexed_files", null).use {
            while (it.moveToNext()) {
                val dir = File(it.getString(0)).parent ?: continue
                photos.merge(dir, 1, Int::plus)
                faces.merge(dir, it.getInt(1), Int::plus)
            }
        }
        return photos.map { (dir, n) -> FaceDataFolder(dir, n, faces[dir] ?: 0) }
            .sortedWith(compareByDescending<FaceDataFolder> { it.photos }.thenBy { it.path })
    }

    /**
     * Forgets the photos directly inside [folderPath] (not its subfolders): their faces, rejections and index rows.
     * People left without faces disappear unless named. The next scan of the folder indexes it again.
     */
    fun deleteFolder(folderPath: String): DeletedFaces {
        val (root, lo, hi) = range(folderPath)
        val db = writableDatabase
        val paths = ArrayList<String>()
        val faceIds = ArrayList<Long>()
        val thumbs = ArrayList<String>()
        val people = HashSet<Long>()
        db.beginTransaction()
        try {
            db.rawQuery("SELECT path FROM indexed_files WHERE path >= ? AND path < ?", arrayOf(lo, hi)).use {
                while (it.moveToNext()) { val p = it.getString(0); if (File(p).parent == root) paths.add(p) }
            }
            for (p in paths) {
                db.rawQuery("SELECT id, person_id, thumbnail_path FROM faces WHERE file_path = ?", arrayOf(p)).use {
                    while (it.moveToNext()) {
                        faceIds.add(it.getLong(0))
                        if (it.getLong(1) > 0) people.add(it.getLong(1))
                        if (!it.isNull(2)) thumbs.add(it.getString(2))
                    }
                }
                db.execSQL("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE file_path = ?)", arrayOf(p))
                db.delete("faces", "file_path = ?", arrayOf(p))
                db.delete("indexed_files", "path = ?", arrayOf(p))
            }
            refreshPersonCounts(db)
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
        return DeletedFaces(paths, faceIds, thumbs, people)
    }

    /** Forgets every scanned photo, face and person (names and answers included). The model / algorithm tags stay. */
    fun clearAll() {
        val db = writableDatabase
        db.beginTransaction()
        try {
            for (t in listOf("faces", "people", "indexed_files", "face_rejections", "person_not_same")) db.execSQL("DELETE FROM $t")
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    /** Gives the space of deleted rows back to the file system (SQLite only reuses it otherwise). */
    fun vacuum() {
        writableDatabase.execSQL("VACUUM")
        writableDatabase.rawQuery("PRAGMA wal_checkpoint(TRUNCATE)", null).use { it.moveToFirst() }
    }

    /**
     * One real folder, and the half-open range of paths strictly inside it (see [PathScope]).
     */
    private fun range(folderPath: String): Triple<String, String, String> {
        val root = folderPath.trimEnd(File.separatorChar, '/')
        val sep = File.separatorChar
        return Triple(root, "$root$sep", "$root${sep + 1}")
    }

    companion object {
        const val DB_NAME = "nest_faces.db"
        private const val DB_VERSION = 5
        const val MIN_FACES_TO_SHOW = 2

        @Volatile private var INSTANCE: FaceDatabase? = null
        fun getInstance(context: Context): FaceDatabase =
            INSTANCE ?: synchronized(this) { INSTANCE ?: FaceDatabase(context).also { INSTANCE = it } }

        /** int8 + scale: 4-byte little-endian float scale followed by [dim] signed bytes. */
        fun encodeEmbedding(e: FloatArray): ByteArray {
            val q = QVec.of(e)
            val buf = ByteBuffer.allocate(4 + q.q.size).order(ByteOrder.LITTLE_ENDIAN)
            buf.putFloat(q.scale); buf.put(q.q)
            return buf.array()
        }

        fun decodeEmbedding(b: ByteArray): FloatArray {
            val buf = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN)
            val scale = buf.getFloat()
            return FloatArray(b.size - 4) { b[4 + it] * scale }
        }

        fun floatsToBytes(f: FloatArray): ByteArray {
            val buf = ByteBuffer.allocate(f.size * 4).order(ByteOrder.LITTLE_ENDIAN); for (x in f) buf.putFloat(x); return buf.array()
        }

        fun bytesToFloats(b: ByteArray): FloatArray {
            val buf = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN); return FloatArray(b.size / 4) { buf.getFloat() }
        }
    }
}
