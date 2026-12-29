package com.nestgallery.viewer.data.face

import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.write
import kotlin.math.abs
import kotlin.math.roundToInt

/** A vector quantised to int8 with one scale factor (value ~= q[i] * scale). */
class QVec(val q: ByteArray, val scale: Float) {
    companion object {
        fun of(v: FloatArray): QVec {
            var m = 0f
            for (x in v) { val a = abs(x); if (a > m) m = a }
            val scale = if (m <= 0f) 1f else m / 127f
            val q = ByteArray(v.size)
            val inv = 1f / scale
            for (i in v.indices) q[i] = (v[i] * inv).roundToInt().coerceIn(-127, 127).toByte()
            return QVec(q, scale)
        }
    }
}

/**
 * Row-major int8 matrix stored in fixed-size chunks (so we never need one huge contiguous
 * allocation - 50k faces would be 25 MB here vs 100 MB as float32).
 * Cosine between two unit vectors is recovered as  intDot * scaleA * scaleB  (error < 0.002).
 * NOT thread-safe by itself; [FaceStore] guards it.
 */
class Int8Matrix(val dim: Int, private val rowsPerChunk: Int = 2048) {
    private val chunks = ArrayList<ByteArray>()
    private var scales = FloatArray(256)
    var rows = 0
        private set

    fun addRow(v: FloatArray): Int {
        val row = rows
        if (row / rowsPerChunk >= chunks.size) chunks.add(ByteArray(rowsPerChunk * dim))
        if (row >= scales.size) scales = scales.copyOf(scales.size * 2)
        rows++
        setRow(row, v)
        return row
    }

    fun setRow(row: Int, v: FloatArray) {
        val qv = QVec.of(v)
        System.arraycopy(qv.q, 0, chunks[row / rowsPerChunk], (row % rowsPerChunk) * dim, dim)
        scales[row] = qv.scale
    }

    fun clearRow(row: Int) {
        java.util.Arrays.fill(chunks[row / rowsPerChunk], (row % rowsPerChunk) * dim, (row % rowsPerChunk + 1) * dim, 0.toByte())
        scales[row] = 1f
    }

    fun rowAsQVec(row: Int): QVec {
        val out = ByteArray(dim)
        System.arraycopy(chunks[row / rowsPerChunk], (row % rowsPerChunk) * dim, out, 0, dim)
        return QVec(out, scales[row])
    }

    fun getRow(row: Int, out: FloatArray = FloatArray(dim)): FloatArray {
        val chunk = chunks[row / rowsPerChunk]
        val off = (row % rowsPerChunk) * dim
        val s = scales[row]
        for (i in 0 until dim) out[i] = chunk[off + i] * s
        return out
    }

    fun dot(row: Int, q: QVec): Float =
        rawDot(chunks[row / rowsPerChunk], (row % rowsPerChunk) * dim, q.q) * scales[row] * q.scale

    fun dotRows(a: Int, b: Int): Float {
        val ca = chunks[a / rowsPerChunk]; val oa = (a % rowsPerChunk) * dim
        val cb = chunks[b / rowsPerChunk]; val ob = (b % rowsPerChunk) * dim
        var s0 = 0; var s1 = 0; var s2 = 0; var s3 = 0
        var i = 0
        while (i < dim) {
            s0 += ca[oa + i] * cb[ob + i]
            s1 += ca[oa + i + 1] * cb[ob + i + 1]
            s2 += ca[oa + i + 2] * cb[ob + i + 2]
            s3 += ca[oa + i + 3] * cb[ob + i + 3]
            i += 4
        }
        return (s0 + s1 + s2 + s3) * scales[a] * scales[b]
    }

    private fun rawDot(chunk: ByteArray, off: Int, q: ByteArray): Int {
        var s0 = 0; var s1 = 0; var s2 = 0; var s3 = 0
        var i = 0
        while (i < dim) {
            s0 += chunk[off + i] * q[i]
            s1 += chunk[off + i + 1] * q[i + 1]
            s2 += chunk[off + i + 2] * q[i + 2]
            s3 += chunk[off + i + 3] * q[i + 3]
            i += 4
        }
        return s0 + s1 + s2 + s3
    }
}

class FaceHit(val row: Int, val similarity: Float)

/** Nearest faces within a similarity floor, strongest first (at most `cap`). */
class Neighbors(val rows: IntArray, val sims: FloatArray, val count: Int)

/**
 * In-memory index of every face embedding plus the metadata the clusterer and search need.
 * Built once from SQLite (streamed), then kept in sync as the scanner adds faces. All public methods are
 * thread-safe (many readers / one writer).
 *
 * Search is an exact brute-force scan: ~1 int8 dot-product (512 MACs) per face. For 50k faces that is
 * ~25M MACs, a few tens of ms - which is why no approximate (HNSW/IVF) index is needed at this scale.
 */
class FaceStore(val dim: Int = FaceMath.EMBED_DIM) {
    private val lock = ReentrantReadWriteLock()
    private val matrix = Int8Matrix(dim)

    private var faceIds = LongArray(1024)
    private var fileIdx = IntArray(1024)
    private var personIds = LongArray(1024)
    private var qualities = FloatArray(1024)
    private var alive = BooleanArray(1024)

    private val paths = ArrayList<String>()
    private val pathIndex = HashMap<String, Int>()
    private val fileRows = ArrayList<MutableList<Int>>()
    /** What each file contains ([ContentId]); null = unknown. Files with the same content are copies of one photo. */
    private val fileContent = ArrayList<String?>()

    val size: Int get() = lock.read { matrix.rows }
    val liveCount: Int get() = lock.read { (0 until matrix.rows).count { alive[it] } }

    /** @return row index */
    fun add(faceId: Long, path: String, personId: Long, quality: Float, embedding: FloatArray, content: String? = null): Int = lock.write {
        val row = matrix.addRow(embedding)
        if (row >= faceIds.size) {
            val n = faceIds.size * 2
            faceIds = faceIds.copyOf(n); fileIdx = fileIdx.copyOf(n); personIds = personIds.copyOf(n)
            qualities = qualities.copyOf(n); alive = alive.copyOf(n)
        }
        val fi = pathIndex.getOrPut(path) {
            paths.add(path); fileRows.add(ArrayList()); fileContent.add(null); paths.size - 1
        }
        faceIds[row] = faceId; fileIdx[row] = fi; personIds[row] = personId
        qualities[row] = quality; alive[row] = true
        fileRows[fi].add(row)
        fileContent[fi] = content?.ifEmpty { null }
        row
    }

    fun setContent(path: String, content: String) = lock.write { pathIndex[path]?.let { fileContent[it] = content.ifEmpty { null } } }

    /** The same for every copy of a photo. */
    fun photoKey(row: Int): String = lock.read { fileContent[fileIdx[row]] ?: paths[fileIdx[row]] }

    /** Number of different photos among [rows] (copies of one photo count once). */
    fun countPhotos(rows: IntArray): Int = lock.read { rows.mapTo(HashSet()) { fileContent[fileIdx[it]] ?: paths[fileIdx[it]] }.size }

    /**
     * Faces of further copies of a photo -> the same face in the copy that stands for all of them (one whose faces have
     * a person, and an ordinary file rather than one in an archive, if there is a choice). Grouping looks at one copy only:
     * otherwise copies would fill each other's neighbour lists and a stranger in one photo would look like two photos.
     */
    fun copies(): Map<Int, Int> = lock.read {
        val byContent = HashMap<String, MutableList<Int>>()
        for (fi in paths.indices) if (fileRows[fi].isNotEmpty()) fileContent[fi]?.let { byContent.getOrPut(it) { ArrayList(1) }.add(fi) }
        val out = HashMap<Int, Int>()
        for (files in byContent.values) {
            if (files.size < 2) continue
            val main = files.maxWith(compareBy<Int> { fi -> fileRows[fi].count { personIds[it] != 0L } }
                .thenBy { !paths[it].contains(".rpa/", ignoreCase = true) }.thenByDescending { it })
            for (fi in files) if (fi != main && fileRows[fi].size == fileRows[main].size)
                for ((j, r) in fileRows[fi].withIndex()) out[r] = fileRows[main][j]
        }
        out
    }

    /** Tombstones every face of a file (used when a changed photo is re-scanned). */
    fun removeFile(path: String) = lock.write {
        val fi = pathIndex[path] ?: return@write
        for (r in fileRows[fi]) { alive[r] = false; matrix.clearRow(r) }
        fileRows[fi].clear()
    }

    /** Tombstones every face (all face data was deleted). */
    fun clear() = lock.write {
        for (r in 0 until matrix.rows) if (alive[r]) { alive[r] = false; matrix.clearRow(r) }
        for (rows in fileRows) rows.clear()
    }

    /** Moved / renamed files: every path [rename] maps to a new one takes it (the faces themselves are unchanged). */
    fun renamePaths(rename: (String) -> String?) = lock.write {
        for (i in paths.indices) {
            val to = rename(paths[i]) ?: continue
            pathIndex.remove(paths[i])
            // a stale entry under the new name (a file that was there before) loses its index entry to the moved one
            paths[i] = to
            pathIndex[to] = i
        }
    }

    /** Tombstones the faces of every file whose path matches [gone] (deleted files and folders). */
    fun removeFilesWhere(gone: (String) -> Boolean): Set<Long> = lock.write {
        val persons = HashSet<Long>()
        for (fi in paths.indices) {
            if (!gone(paths[fi])) continue
            for (r in fileRows[fi]) { if (alive[r] && personIds[r] > 0) persons.add(personIds[r]); alive[r] = false; matrix.clearRow(r) }
            fileRows[fi].clear()
        }
        persons
    }

    fun maxPersonId(): Long = lock.read { var m = 0L; for (r in 0 until matrix.rows) if (alive[r] && personIds[r] > m) m = personIds[r]; m }
    /** Sets person_id back to 0 for every live face whose person is not in [keep] (dismissed faces stay dismissed). */
    fun unassignExcept(keep: Set<Long>) = lock.write {
        for (r in 0 until matrix.rows) if (alive[r] && personIds[r] > 0 && personIds[r] !in keep) personIds[r] = 0
    }

    /** Writes the (dequantised) embeddings of [rows] back to back into [out], starting at its current position. */
    fun copyEmbeddings(rows: IntArray, from: Int, to: Int, out: java.nio.FloatBuffer) = lock.read {
        val tmp = FloatArray(dim)
        for (i in from until to) { matrix.getRow(rows[i], tmp); out.put(tmp) }
    }

    fun isAlive(row: Int) = lock.read { alive[row] }
    fun faceId(row: Int): Long = lock.read { faceIds[row] }
    fun fileIndex(row: Int): Int = lock.read { fileIdx[row] }
    fun pathOf(row: Int): String = lock.read { paths[fileIdx[row]] }
    fun personOf(row: Int): Long = lock.read { personIds[row] }
    fun qualityOf(row: Int): Float = lock.read { qualities[row] }
    fun setPerson(row: Int, personId: Long) = lock.write { personIds[row] = personId }
    fun embedding(row: Int): FloatArray = lock.read { matrix.getRow(row) }
    fun qvec(row: Int): QVec = lock.read { matrix.rowAsQVec(row) }
    fun dotRows(a: Int, b: Int): Float = lock.read { matrix.dotRows(a, b) }
    fun dot(row: Int, q: QVec): Float = lock.read { matrix.dot(row, q) }

    /** Rows (alive) with the given person id. */
    fun rowsOfPerson(personId: Long): IntArray = lock.read {
        val out = ArrayList<Int>()
        for (r in 0 until matrix.rows) if (alive[r] && personIds[r] == personId) out.add(r)
        out.toIntArray()
    }

    /**
     * Exact cosine search. [folderPath] restricts results to photos inside that folder tree
     * (null = everything). Results are sorted by similarity, best first.
     */
    fun search(query: FloatArray, minSimilarity: Float, folderPath: String? = null, maxHits: Int = Int.MAX_VALUE): List<FaceHit> =
        lock.read {
            val q = QVec.of(query)
            val inScope = scopeMask(folderPath)
            val hits = ArrayList<FaceHit>()
            for (r in 0 until matrix.rows) {
                if (!alive[r]) continue
                if (inScope != null && !inScope[fileIdx[r]]) continue
                val s = matrix.dot(r, q)
                if (s >= minSimilarity) hits.add(FaceHit(r, s))
            }
            hits.sortByDescending { it.similarity }
            if (hits.size > maxHits) hits.subList(maxHits, hits.size).clear()
            hits
        }

    /**
     * The (at most [cap]) most similar live faces with similarity >= [minSim], strongest first. Faces the user
     * dismissed (person_id < 0) are ignored. With a [pool] the row range is split over [parts] workers; each
     * takes the read lock itself, so the caller must NOT hold the store lock while calling this.
     */
    fun neighbors(query: QVec, minSim: Float, cap: Int, pool: ExecutorService? = null, parts: Int = 1): Neighbors {
        val total = size
        if (pool == null || parts <= 1 || total < 4096) return scanRange(query, minSim, cap, 0, total)
        val step = (total + parts - 1) / parts
        val futures = ArrayList<Future<Neighbors>>(parts)
        var from = 0
        while (from < total) {
            val a = from; val b = minOf(total, from + step)
            futures.add(pool.submit<Neighbors> { scanRange(query, minSim, cap, a, b) })
            from = b
        }
        val rows = IntArray(cap); val sims = FloatArray(cap); var n = 0
        for (f in futures) {
            val part = f.get()
            for (i in 0 until part.count) n = insertSorted(rows, sims, n, cap, part.rows[i], part.sims[i])
        }
        return Neighbors(rows, sims, n)
    }

    private fun scanRange(q: QVec, minSim: Float, cap: Int, from: Int, to: Int): Neighbors = lock.read {
        val rows = IntArray(cap); val sims = FloatArray(cap); var n = 0
        val end = minOf(to, matrix.rows)
        for (r in from until end) {
            if (!alive[r] || personIds[r] < 0) continue
            val s = matrix.dot(r, q)
            if (s >= minSim && (n < cap || s > sims[n - 1])) n = insertSorted(rows, sims, n, cap, r, s)
        }
        Neighbors(rows, sims, n)
    }

    private fun insertSorted(rows: IntArray, sims: FloatArray, n: Int, cap: Int, row: Int, sim: Float): Int {
        if (n == cap && sim <= sims[n - 1]) return n
        var k = if (n < cap) n else n - 1
        while (k > 0 && sims[k - 1] < sim) { rows[k] = rows[k - 1]; sims[k] = sims[k - 1]; k-- }
        rows[k] = row; sims[k] = sim
        return if (n < cap) n + 1 else n
    }

    /** Distinct person ids having at least one face inside [folderPath]. */
    fun personsInFolder(folderPath: String): Set<Long> = lock.read {
        val inScope = scopeMask(folderPath)!!
        val out = HashSet<Long>()
        for (r in 0 until matrix.rows) if (alive[r] && personIds[r] > 0 && inScope[fileIdx[r]]) out.add(personIds[r])
        out
    }

    /** Person id -> (sum of member embeddings, member count), for "which person is this face?" lookups. */
    fun personSums(): Map<Long, Pair<FloatArray, Int>> = lock.read {
        val out = HashMap<Long, Pair<FloatArray, Int>>()
        val tmp = FloatArray(dim)
        for (r in 0 until matrix.rows) {
            if (!alive[r] || personIds[r] <= 0) continue
            matrix.getRow(r, tmp)
            val cur = out[personIds[r]]
            val sum = cur?.first ?: FloatArray(dim)
            for (i in 0 until dim) sum[i] += tmp[i]
            out[personIds[r]] = sum to ((cur?.second ?: 0) + 1)
        }
        out
    }

    private fun scopeMask(folderPath: String?): BooleanArray? {
        if (folderPath == null) return null
        val root = folderPath.trimEnd(File.separatorChar, '/')
        val prefix = root + File.separatorChar
        return BooleanArray(paths.size) { i -> paths[i] == root || paths[i].startsWith(prefix) }
    }
}

/**
 * Exact k-nearest-neighbour search with the int8 dot product, split over [threads] workers. Used by the JVM tests and
 * as the fallback when the ONNX Runtime kernel (`OnnxKnn`) is unavailable; ~4x slower than it on Android.
 */
class BruteForceNeighborFinder(private val threads: Int = Runtime.getRuntime().availableProcessors().coerceIn(1, 8)) : NeighborFinder {
    override fun find(store: FaceStore, queries: IntArray, base: IntArray, k: Int, onProgress: ((Int, Int) -> Unit)?): KnnResult {
        val rows = IntArray(queries.size * k) { -1 }
        val sims = FloatArray(queries.size * k)
        val done = java.util.concurrent.atomic.AtomicInteger()
        val pool = Executors.newFixedThreadPool(threads)
        try {
            val step = 64
            val futures = (queries.indices step step).map { from ->
                pool.submit {
                    for (i in from until minOf(queries.size, from + step)) {
                        val q = store.qvec(queries[i])
                        val r = IntArray(k); val s = FloatArray(k); var n = 0
                        for (b in base) {
                            if (b == queries[i]) continue
                            val sim = store.dot(b, q)
                            if (n == k && sim <= s[n - 1]) continue
                            var j = if (n < k) n++ else k - 1
                            while (j > 0 && s[j - 1] < sim) { r[j] = r[j - 1]; s[j] = s[j - 1]; j-- }
                            r[j] = b; s[j] = sim
                        }
                        System.arraycopy(r, 0, rows, i * k, n); System.arraycopy(s, 0, sims, i * k, n)
                    }
                    onProgress?.invoke(done.addAndGet(minOf(step, queries.size - from)), queries.size)
                }
            }
            futures.forEach { it.get() }
        } finally {
            pool.shutdown()
        }
        return KnnResult(k, rows, sims)
    }
}
