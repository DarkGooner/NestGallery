package com.nestgallery.viewer.data.face

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import android.graphics.RectF
import com.nestgallery.viewer.data.rpa.RpaFs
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
class ScannedFile(
    val path: String, val lastModified: Long, val size: Long, val faces: List<NewFace>,
    /** [ContentId] of what was scanned; "" = it couldn't be scanned properly, so the result isn't reused for copies. */
    val content: String
)

/** A scanned photo as stored; [content] null = scanned by a version that didn't note it. */
class IndexedFile(val path: String, val lastModified: Long, val size: Long, val content: String?)

/** A photo whose content was scanned before (see [FaceDatabase.reuse]). */
class KnownFile(val path: String, val lastModified: Long, val size: Long, val content: String)

/** One face row as loaded into the in-memory index. */
class StoredFace(val id: Long, val path: String, val personId: Long, val quality: Float, val embedding: FloatArray, val content: String?)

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
 *
 * Photos are recognised by content ([ContentId], indexed_files.content), not by name: a copy, an extracted or a downloaded-
 * again photo takes over the faces already found in it ([reuse]). When the last copy of a photo is deleted, its rows stay
 * under the path `remembered:<content>`, with people and corrections; everything that counts or lists photos leaves
 * them out. Paths inside Ren'Py archives are stored as [RpaFs.storedPath].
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
                face_count INTEGER NOT NULL, scanned_at INTEGER NOT NULL, content TEXT)"""
        )
        createContentIndex(db)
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
        // v6: photos are recognised by content. NULL for photos scanned before; the next scan fills it in.
        if (oldVersion < 6) {
            db.execSQL("ALTER TABLE indexed_files ADD COLUMN content TEXT")
            createContentIndex(db)
        }
    }

    private fun createContentIndex(db: SQLiteDatabase) {
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_files_content ON indexed_files(content)")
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

    /** Every indexed file under [folderPath] by (stored) path; one query instead of one per photo. */
    fun loadIndexedFiles(folderPath: String): HashMap<String, IndexedFile> {
        val (eq, lo, hi) = range(folderPath)
        val out = HashMap<String, IndexedFile>()
        readableDatabase.rawQuery(
            "SELECT path, last_modified, size, content FROM indexed_files WHERE path = ? OR (path >= ? AND path < ?)", arrayOf(eq, lo, hi)
        ).use { while (it.moveToNext()) out[it.getString(0)] = IndexedFile(it.getString(0), it.getLong(1), it.getLong(2), it.getString(3)) }
        return out
    }

    // ---- the same photo again (by content) -----------------------------------------------------------------------

    /** Photos scanned by an older version, which didn't note their content. */
    fun filesWithoutContent(): List<IndexedFile> {
        val out = ArrayList<IndexedFile>()
        readableDatabase.rawQuery("SELECT path, last_modified, size FROM indexed_files WHERE content IS NULL", null)
            .use { while (it.moveToNext()) out.add(IndexedFile(it.getString(0), it.getLong(1), it.getLong(2), null)) }
        return out
    }

    /** path -> content */
    fun setContents(contents: List<Pair<String, String>>) = inTransaction { db ->
        for ((path, content) in contents) db.execSQL("UPDATE indexed_files SET content = ? WHERE path = ?", arrayOf(content, path))
    }

    /** path -> known content, for those of [paths] that are indexed. */
    fun contentsOf(paths: List<String>): Map<String, String> {
        val out = HashMap<String, String>()
        for (part in paths.chunked(500)) readableDatabase.rawQuery(
            "SELECT path, content FROM indexed_files WHERE content > '' AND path IN (${part.joinToString(",") { "?" }})", part.toTypedArray()
        ).use { while (it.moveToNext()) out[it.getString(0)] = it.getString(1) }
        return out
    }

    /** Sizes of all photos whose content is known: a photo of another size is certainly new. */
    fun knownSizes(): Set<Long> {
        val out = HashSet<Long>()
        readableDatabase.rawQuery("SELECT DISTINCT size FROM indexed_files WHERE content > ''", null).use { while (it.moveToNext()) out.add(it.getLong(0)) }
        return out
    }

    /** Only date changed: notes the new one, so the next scan doesn't look at the photo again. */
    fun updateTimes(files: List<KnownFile>) = inTransaction { db ->
        for (f in files) db.execSQL("UPDATE indexed_files SET last_modified = ?, size = ? WHERE path = ?", arrayOf<Any>(f.lastModified, f.size, f.path))
    }

    /**
     * Gives each of [files] the faces already found in the same photo elsewhere, with their people and corrections. If that
     * other photo is gone ([exists] false, or it was remembered) its rows move over, else they are copied.
     * @return for each of [files]: its faces and the path they were moved from (if any), or null if its content is new
     */
    fun reuse(files: List<KnownFile>, exists: (String) -> Boolean): List<Reused?> = inTransaction { db ->
        val now = System.currentTimeMillis()
        val copyFace = db.compileStatement(
            "INSERT INTO faces(file_path,rect_left,rect_top,rect_right,rect_bottom,landmarks,quality,person_id,embedding,created_at) " +
                "SELECT ?,rect_left,rect_top,rect_right,rect_bottom,landmarks,quality,person_id,embedding,? FROM faces WHERE id = ?"
        )
        val out = files.map { f ->
            val donors = ArrayList<String>()
            db.rawQuery("SELECT path FROM indexed_files WHERE content = ? AND path <> ?", arrayOf(f.content, f.path)).use { while (it.moveToNext()) donors.add(it.getString(0)) }
            if (donors.isEmpty()) return@map null
            val gone = donors.firstOrNull { it.startsWith(REMEMBERED) || !exists(it) }
            release(db, f.path)                                   // what was at this path before (an older version of the photo)
            if (gone != null) {
                db.execSQL("UPDATE faces SET file_path = ? WHERE file_path = ?", arrayOf(f.path, gone))
                db.execSQL("UPDATE indexed_files SET path = ?, last_modified = ?, size = ? WHERE path = ?", arrayOf<Any>(f.path, f.lastModified, f.size, gone))
            } else {
                val ids = ArrayList<Long>()
                db.rawQuery("SELECT id FROM faces WHERE file_path = ? ORDER BY id", arrayOf(donors[0])).use { while (it.moveToNext()) ids.add(it.getLong(0)) }
                for (id in ids) {
                    copyFace.bindString(1, f.path); copyFace.bindLong(2, now); copyFace.bindLong(3, id)
                    val copy = copyFace.executeInsert()
                    db.execSQL("INSERT OR IGNORE INTO face_rejections(face_id, person_id) SELECT ?, person_id FROM face_rejections WHERE face_id = ?", arrayOf(copy, id))
                }
                db.execSQL("INSERT OR REPLACE INTO indexed_files(path,last_modified,size,face_count,scanned_at,content) VALUES(?,?,?,?,?,?)",
                    arrayOf<Any>(f.path, f.lastModified, f.size, ids.size, now, f.content))
            }
            val faces = ArrayList<StoredFace>()
            db.rawQuery("SELECT id, person_id, quality, embedding FROM faces WHERE file_path = ? ORDER BY id", arrayOf(f.path)).use {
                while (it.moveToNext()) faces.add(StoredFace(it.getLong(0), f.path, it.getLong(1), it.getFloat(2), decodeEmbedding(it.getBlob(3)), f.content))
            }
            Reused(faces, gone)
        }
        copyFace.close()
        out
    }

    class Reused(val faces: List<StoredFace>, val movedFrom: String?)

    /** The photos at [paths] are gone from disk: remembers them if they were the last copy, else drops their rows. */
    fun releasePaths(paths: Collection<String>) = inTransaction { db ->
        for (p in paths) release(db, p)
        refreshPersonCounts(db)
    }

    private fun release(db: SQLiteDatabase, path: String) {
        val content = db.rawQuery("SELECT content FROM indexed_files WHERE path = ?", arrayOf(path)).use { if (it.moveToFirst()) it.getString(0) else null }
        val last = !content.isNullOrEmpty() &&
            !db.rawQuery("SELECT 1 FROM indexed_files WHERE content = ? AND path <> ? LIMIT 1", arrayOf(content, path)).use { it.moveToFirst() }
        if (last) {
            db.execSQL("UPDATE faces SET file_path = ? WHERE file_path = ?", arrayOf(REMEMBERED + content, path))
            db.execSQL("UPDATE indexed_files SET path = ? WHERE path = ?", arrayOf(REMEMBERED + content, path))
        } else drop(db, path)
    }

    private fun drop(db: SQLiteDatabase, path: String) {
        db.execSQL("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE file_path = ?)", arrayOf(path))
        db.execSQL("DELETE FROM faces WHERE file_path = ?", arrayOf(path))
        db.execSQL("DELETE FROM indexed_files WHERE path = ?", arrayOf(path))
    }

    /** (photos, faces) kept for deleted photos. */
    fun rememberedStats(): Pair<Int, Int> =
        readableDatabase.rawQuery("SELECT COUNT(*), COALESCE(SUM(face_count),0) FROM indexed_files WHERE NOT ${present("path")}", null)
            .use { if (it.moveToFirst()) it.getInt(0) to it.getInt(1) else 0 to 0 }

    /** Forgets the deleted photos too. @return thumbnails nobody needs any more */
    fun forgetRemembered(): List<String> = inTransaction { db ->
        val gone = "file_path >= '$REMEMBERED' AND file_path < '$REMEMBERED_END'"
        val thumbs = ArrayList<String>()
        db.rawQuery("SELECT thumbnail_path FROM faces WHERE thumbnail_path IS NOT NULL AND $gone", null).use { while (it.moveToNext()) thumbs.add(it.getString(0)) }
        db.execSQL("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE $gone)")
        db.execSQL("DELETE FROM faces WHERE $gone")
        db.execSQL("DELETE FROM indexed_files WHERE NOT ${present("path")}")
        refreshPersonCounts(db)
        thumbs
    }

    /** SQL: [column] is the path of a photo that exists, not of a remembered one. */
    private fun present(column: String) = "($column < '$REMEMBERED' OR $column >= '$REMEMBERED_END')"

    private fun <T> inTransaction(block: (SQLiteDatabase) -> T): T {
        val db = writableDatabase
        db.beginTransaction()
        try { return block(db).also { db.setTransactionSuccessful() } } finally { db.endTransaction() }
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
                val same = f.content.isNotEmpty() && db.rawQuery("SELECT 1 FROM indexed_files WHERE path = ? AND content = ?", arrayOf(f.path, f.content)).use { it.moveToFirst() }
                if (same) drop(db, f.path) else release(db, f.path)         // the photo it replaces is remembered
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
                    put("face_count", f.faces.size); put("scanned_at", now); put("content", f.content)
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

    /** Streams every face of an existing photo (used once to build the in-memory index). */
    fun forEachFace(block: (StoredFace) -> Unit) {
        readableDatabase.rawQuery("SELECT f.id, f.file_path, f.person_id, f.quality, f.embedding, i.content FROM faces f LEFT JOIN indexed_files i ON i.path = f.file_path " +
            "WHERE ${present("f.file_path")} ORDER BY f.id", null).use {
            while (it.moveToNext()) block(StoredFace(it.getLong(0), it.getString(1), it.getLong(2), it.getFloat(3), decodeEmbedding(it.getBlob(4)), it.getString(5)))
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
     * next clustering run rebuilds them from scratch ("Regroup people").
     */
    fun unassignUnnamedPeople() {
        val db = writableDatabase
        db.beginTransaction()
        try {
            db.execSQL("UPDATE faces SET person_id = 0 WHERE person_id > 0 AND person_id NOT IN (SELECT id FROM people WHERE named = 1)")
            db.execSQL("DELETE FROM face_rejections WHERE person_id NOT IN (SELECT id FROM people WHERE named = 1)")
            db.execSQL("DELETE FROM people WHERE named = 0")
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
                // every copy of the photo: the same correction applies to all of them
                val stored = RpaFs.storedPath(path)
                db.rawQuery(
                    "SELECT id FROM faces WHERE person_id = ? AND (file_path = ? OR file_path IN (SELECT path FROM indexed_files " +
                        "WHERE content > '' AND content = (SELECT content FROM indexed_files WHERE path = ?)))", arrayOf(personId.toString(), stored, stored)
                ).use {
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
        db.execSQL("UPDATE people SET face_count = (SELECT COUNT(DISTINCT $PHOTO) FROM faces f " +
            "LEFT JOIN indexed_files i ON i.path = f.file_path WHERE f.person_id = people.id AND ${present("f.file_path")})")
        // An unnamed person left without faces is gone; a named one is kept (the name is the user's work). Faces of deleted
        // photos count here: the person comes back with them.
        db.execSQL("DELETE FROM people WHERE named = 0 AND id NOT IN (SELECT person_id FROM faces WHERE person_id > 0)")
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

    /** Files or folders were deleted: their photos leave every list but stay remembered (see the class comment). */
    fun forgetPaths(paths: Collection<String>) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            for (path in paths) {
                val (eq, lo, hi) = range(path)
                val files = ArrayList<String>()
                db.rawQuery("SELECT path FROM indexed_files WHERE path = ? OR (path >= ? AND path < ?)", arrayOf(eq, lo, hi)).use { while (it.moveToNext()) files.add(it.getString(0)) }
                for (f in files) release(db, f)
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
        val (eq, lo, hi) = range(folderPath)
        val sql = """
            SELECT p.id, p.name, p.cover_face_id, COUNT(DISTINCT $PHOTO) AS n, fc.thumbnail_path
            FROM faces f JOIN people p ON p.id = f.person_id
            LEFT JOIN indexed_files i ON i.path = f.file_path
            LEFT JOIN faces fc ON fc.id = p.cover_face_id
            WHERE f.person_id > 0 AND (f.file_path = ? OR (f.file_path >= ? AND f.file_path < ?))
            GROUP BY p.id HAVING n >= $MIN_FACES_TO_SHOW
            ORDER BY n DESC, p.id ASC"""
        val out = ArrayList<PersonEntity>()
        readableDatabase.rawQuery(sql, arrayOf(eq, lo, hi)).use {
            while (it.moveToNext()) out.add(PersonEntity(it.getLong(0), it.getString(1), it.getLong(2), it.getInt(3), it.getString(4)))
        }
        return out
    }

    fun getPersonById(personId: Long): PersonEntity? =
        readableDatabase.rawQuery(
            "SELECT p.id, p.name, p.cover_face_id, p.face_count, f.thumbnail_path FROM people p LEFT JOIN faces f ON f.id = p.cover_face_id WHERE p.id = ?",
            arrayOf(personId.toString())
        ).use { if (it.moveToFirst()) PersonEntity(it.getLong(0), it.getString(1), it.getLong(2), it.getInt(3), it.getString(4)) else null }

    /** The person's photos, each once: of several copies an ordinary file is listed rather than one in an archive. */
    fun getImagePathsForPerson(personId: Long, folderPath: String? = null): List<String> {
        val scope = folderPath?.let { range(it) }
        val best = LinkedHashMap<String, String>()
        readableDatabase.rawQuery(
            "SELECT DISTINCT f.file_path, $PHOTO FROM faces f LEFT JOIN indexed_files i ON i.path = f.file_path WHERE f.person_id = ? AND " +
                (if (scope == null) present("f.file_path") else "(f.file_path = ? OR (f.file_path >= ? AND f.file_path < ?))") + " ORDER BY f.file_path",
            listOfNotNull(personId.toString(), scope?.first, scope?.second, scope?.third).toTypedArray()
        ).use {
            while (it.moveToNext()) {
                val path = it.getString(0); val photo = it.getString(1)
                val had = best[photo]
                if (had == null || (isInArchive(had) && !isInArchive(path))) best[photo] = path
            }
        }
        return best.values.sorted().map { RpaFs.filePath(it) }
    }

    private fun isInArchive(stored: String) = stored.contains(".rpa/", ignoreCase = true)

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
        val (eq, lo, hi) = range(folderPath)
        fun count(sql: String): Int = readableDatabase.rawQuery(sql, arrayOf(eq, lo, hi)).use { if (it.moveToFirst()) it.getInt(0) else 0 }
        return FaceDbStats(
            count("SELECT COUNT(*) FROM indexed_files WHERE path = ? OR (path >= ? AND path < ?)"),
            count("SELECT COUNT(*) FROM faces WHERE file_path = ? OR (file_path >= ? AND file_path < ?)"),
            count("SELECT COUNT(DISTINCT person_id) FROM faces WHERE person_id > 0 AND (file_path = ? OR (file_path >= ? AND file_path < ?))")
        )
    }

    // ---- managing the stored data (Settings > Face scan data) ------------------------------------

    fun totalStats(): FaceDbStats {
        fun count(sql: String): Int = readableDatabase.rawQuery(sql, null).use { if (it.moveToFirst()) it.getInt(0) else 0 }
        return FaceDbStats(
            count("SELECT COUNT(*) FROM indexed_files WHERE ${present("path")}"),
            count("SELECT COUNT(*) FROM faces WHERE ${present("file_path")}"),
            count("SELECT COUNT(*) FROM people WHERE named = 1 OR id IN (SELECT person_id FROM faces WHERE ${present("file_path")})")
        )
    }

    /** Every folder that directly holds scanned photos, with its photo / face counts; most photos first. */
    fun scannedFolders(): List<FaceDataFolder> {
        val photos = HashMap<String, Int>()
        val faces = HashMap<String, Int>()
        readableDatabase.rawQuery("SELECT path, face_count FROM indexed_files WHERE ${present("path")}", null).use {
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
     * Index-friendly "everything under this folder": path == folder OR folder/ <= path < folder0
     * ('0' is the character right after '/'). Unlike LIKE it is case-exact, can use the b-tree index, and
     * doesn't treat '_' or '%' in folder names as wildcards.
     */
    private fun range(folderPath: String): Triple<String, String, String> {
        val root = RpaFs.storedPath(folderPath).trimEnd(File.separatorChar, '/')
        return Triple(root, "$root/", "${root}0")
    }

    companion object {
        const val DB_NAME = "nest_faces.db"
        private const val DB_VERSION = 6
        private const val REMEMBERED = "remembered:"
        private const val REMEMBERED_END = "remembered;"      // the character after ':'
        /** SQL: the same for every copy of a photo (f = faces, i = its indexed_files row). */
        private const val PHOTO = "COALESCE(NULLIF(i.content, ''), f.file_path)"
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
