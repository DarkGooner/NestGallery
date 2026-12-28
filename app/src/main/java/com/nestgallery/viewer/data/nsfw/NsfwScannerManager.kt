package com.nestgallery.viewer.data.nsfw

import com.nestgallery.viewer.data.PathScope
import com.nestgallery.viewer.data.Platform
import android.content.Context
import android.content.Intent
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.max

sealed class NsfwScanStatus {
    data object Idle : NsfwScanStatus()
    data class Scanning(
        val folderPath: String,
        val scannedCount: Int,
        val totalCount: Int,
        val currentFileName: String,
        val photosPerSecond: Float = 0f,
        /** -1 = not known yet */
        val etaSeconds: Long = -1
    ) : NsfwScanStatus()
    data class Paused(val folderPath: String, val scannedCount: Int, val totalCount: Int) : NsfwScanStatus()
    data class Completed(val folderPath: String, val totalScanned: Int, val totalCount: Int) : NsfwScanStatus()
    data class Failed(val folderPath: String, val message: String) : NsfwScanStatus()

    val activeFolder: String?
        get() = when (this) { is Scanning -> folderPath; is Paused -> folderPath; else -> null }
}

/**
 * NSFW scan of a recursive folder view: every photo goes through the NudeNet variant chosen in Settings ([model],
 * [NsfwAnalyzer]); results are kept per model in SQLite ([NsfwDatabase]) and, for the current model, in memory, so
 * filtering is instant and unchanged photos are never scanned twice.
 *
 * Same structure as the face scan: decoder threads (IO) -> analysis workers (CPU) -> one writer (batched SQLite
 * transaction + in-memory map), all overlapping and bounded by channel back-pressure. [NsfwScanService] keeps it alive
 * in the background and shows the notification. Pause stops new decodes; Stop keeps what was saved.
 */
class NsfwScannerManager private constructor(private val appContext: Context) {

    val database = NsfwDatabase.getInstance(appContext)
    private val prefs = appContext.getSharedPreferences("nsfw", Context.MODE_PRIVATE)

    private val _model = MutableStateFlow(NsfwModels.byId(prefs.getString(KEY_MODEL, null)))
    /** The NudeNet variant scans use and results are shown for (Settings). */
    val model: StateFlow<NsfwModel> = _model.asStateFlow()

    private val _accelerator = MutableStateFlow(NsfwAccelerator.byName(prefs.getString(KEY_ACCEL, null)))
    /** The hardware the user picked (Settings); [backend] is what is actually in use. */
    val accelerator: StateFlow<NsfwAccelerator> = _accelerator.asStateFlow()

    private val _backend = MutableStateFlow<NsfwBackend?>(null)
    /** How the current analyzer runs (after any fallback); null until a scan or speed test loaded one. */
    val backend: StateFlow<NsfwBackend?> = _backend.asStateFlow()

    private var analyzer: NsfwAnalyzer? = null
    private var analyzerBackend: NsfwBackend? = null
    private val analyzerLock = Any()

    init {
        // A native crash while an accelerator was being set up leaves the probe marker behind: never try that one again
        // automatically (Settings can clear the list).
        prefs.getString(KEY_PROBE, null)?.let { crashed ->
            prefs.edit().remove(KEY_PROBE).putStringSet(KEY_CRASHED, crashedAccelerators() + crashed).commit()
        }
    }

    /** Results of [model] only; reloaded when the model changes. */
    private val results = ConcurrentHashMap<String, NsfwResult>()
    private val loadMutex = Mutex()
    /** Model id whose results [results] holds; null = not loaded. */
    @Volatile private var loadedModel: String? = null

    /** Bumped (at most about once a second while scanning) whenever new results are visible through [result]. */
    private val _revision = MutableStateFlow(0)
    val revision: StateFlow<Int> = _revision.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var scanJob: Job? = null
    private val paused = MutableStateFlow(false)

    private val _status = MutableStateFlow<NsfwScanStatus>(NsfwScanStatus.Idle)
    val status: StateFlow<NsfwScanStatus> = _status.asStateFlow()


    suspend fun ensureLoaded() {
        val id = _model.value.id
        if (loadedModel == id) return
        loadMutex.withLock {
            if (loadedModel == id) return
            val all = withContext(Dispatchers.IO) { database.loadAll(id) }
            results.clear()
            results.putAll(all)
            loadedModel = id
        }
        _revision.value++
    }

    /** Switches the hardware. Refused (false) while a scan runs. */
    fun setAccelerator(a: NsfwAccelerator): Boolean {
        if (isScanning()) return false
        prefs.edit().putString(KEY_ACCEL, a.name).apply()
        _accelerator.value = a
        dropAnalyzer()
        return true
    }

    /** Accelerators that crashed the app while being set up; skipped until [forgetCrashes]. */
    fun crashedAccelerators(): Set<String> = prefs.getStringSet(KEY_CRASHED, emptySet()) ?: emptySet()

    fun forgetCrashes() {
        prefs.edit().remove(KEY_CRASHED).apply()
    }

    private fun dropAnalyzer() = synchronized(analyzerLock) {
        analyzer?.close(); analyzer = null; analyzerBackend = null
        _backend.value = null
    }

    private fun analyzerFor(m: NsfwModel): Pair<NsfwAnalyzer, NsfwBackend> = synchronized(analyzerLock) {
        val current = analyzer
        if (current != null && current.model.id == m.id) return current to analyzerBackend!!
        dropAnalyzer()
        val (a, b) = openAnalyzer(m, _accelerator.value)
        analyzer = a; analyzerBackend = b
        _backend.value = b
        a to b
    }

    /**
     * Opens [m] on the first hardware of [requested]'s chain that works (AUTO: NPU, GPU, CPU; NPU / GPU: that, then
     * CPU). Each attempt also runs the model once, since some drivers only fail on the first run. A marker is
     * committed around each attempt so a native crash (which no catch can see) is remembered on the next start.
     */
    private fun openAnalyzer(m: NsfwModel, requested: NsfwAccelerator): Pair<NsfwAnalyzer, NsfwBackend> {
        val chain = when (requested) {
            NsfwAccelerator.AUTO -> if (Platform.desktop) listOf(NsfwAccelerator.CPU) else listOf(NsfwAccelerator.NPU, NsfwAccelerator.GPU, NsfwAccelerator.CPU)
            NsfwAccelerator.CPU -> listOf(NsfwAccelerator.CPU)
            else -> listOf(requested, NsfwAccelerator.CPU)
        }
        val failures = ArrayList<String>()
        for (accel in chain) {
            if (accel != NsfwAccelerator.CPU && accel.name in crashedAccelerators()) {
                failures += "${accel.title} crashed before"; continue
            }
            try {
                val analyzer = probe(m, accel)
                val workers = NsfwSessions.workers(appContext, m, accel)
                val label = accel.title + (if (accel == NsfwAccelerator.CPU) " · $workers photos at once" else " · ${analyzer.placement}") +
                    (if (failures.isNotEmpty()) " (${failures.joinToString("; ")})" else "")
                return analyzer to NsfwBackend(accel, workers, label)
            } catch (e: Throwable) {
                e.printStackTrace()
                if (accel == NsfwAccelerator.CPU) throw e
                // The raw ORT / QNN message ("Error code - ORT_FAIL - ...") means nothing in the scan card; it stays in
                // logcat (above) and in the Settings speed test's "Copy details".
                failures += "${accel.title} not available on this phone"
            }
        }
        error("no backend")                                   // unreachable: CPU either returns or throws
    }

    private fun probe(m: NsfwModel, accel: NsfwAccelerator): NsfwAnalyzer {
        val guarded = accel != NsfwAccelerator.CPU
        if (guarded) prefs.edit().putString(KEY_PROBE, accel.name).commit()
        try {
            val a = NsfwAnalyzer(appContext, m, accel)
            try {
                val bmp = syntheticPhoto()
                try { a.analyze(NsfwAnalyzer.Decoded(bmp, bmp.width, bmp.height)) } finally { bmp.recycle() }
            } catch (e: Throwable) { a.close(); throw e }
            return a
        } finally {
            if (guarded) prefs.edit().remove(KEY_PROBE).commit()
        }
    }

    /** A 640x480 noise picture: the models' cost does not depend on the content, so it times like a real photo. */
    private fun syntheticPhoto(): android.graphics.Bitmap {
        val w = 640; val h = 480
        val r = java.util.Random(7)
        val px = IntArray(w * h) { 0xFF000000.toInt() or r.nextInt(0x1000000) }
        return android.graphics.Bitmap.createBitmap(px, w, h, android.graphics.Bitmap.Config.ARGB_8888)
    }

    /**
     * One speed-test row: photos per second with the scanner's own parallelism, or why it could not run. [details]
     * holds the error and the app's recent QNN log lines when an accelerator failed (Settings can copy them).
     */
    class SpeedResult(val accelerator: NsfwAccelerator, val photosPerSecond: Double?, val setupMs: Long, val note: String, val details: String = "")

    /**
     * Times [m] on every hardware option the way a scan would use it (same number of photos at once). Each option
     * is set up and released in turn, so it doesn't hold memory afterwards. Not while scanning.
     */
    suspend fun speedTest(m: NsfwModel, onResult: (SpeedResult) -> Unit) = withContext(Dispatchers.Default) {
        if (isScanning()) return@withContext
        dropAnalyzer()
        for (accel in if (Platform.desktop) listOf(NsfwAccelerator.CPU) else listOf(NsfwAccelerator.NPU, NsfwAccelerator.GPU, NsfwAccelerator.CPU)) {
            if (accel != NsfwAccelerator.CPU && accel.name in crashedAccelerators()) {
                onResult(SpeedResult(accel, null, 0, "Skipped: it crashed the app before")); continue
            }
            val t0 = System.nanoTime()
            val analyzer = try { probe(m, accel) } catch (e: Throwable) {
                val reason = e.message?.lineSequence()?.firstOrNull()?.take(160) ?: e.javaClass.simpleName
                val dsp = if (accel == NsfwAccelerator.NPU) NsfwSessions.dspLibraryReport(appContext) + "\n" else ""
                onResult(SpeedResult(accel, null, 0, "Not available: $reason", "${e}\n$dsp${NsfwSessions.recentQnnLog()}"))
                continue
            }
            val setupMs = (System.nanoTime() - t0) / 1_000_000
            try {
                val workers = NsfwSessions.workers(appContext, m, accel)
                val perWorker = if (m.inputSize > 320 && accel == NsfwAccelerator.CPU) 2 else 6
                val bmp = syntheticPhoto()
                val photo = NsfwAnalyzer.Decoded(bmp, bmp.width, bmp.height)
                val start = System.nanoTime()
                kotlinx.coroutines.coroutineScope {
                    repeat(workers) { launch(Dispatchers.Default) { repeat(perWorker) { analyzer.analyze(photo) } } }
                }
                val seconds = (System.nanoTime() - start) / 1e9
                bmp.recycle()
                val rate = workers * perWorker / seconds
                onResult(SpeedResult(accel, rate, setupMs, if (accel == NsfwAccelerator.CPU) "$workers photos at once" else analyzer.placement))
            } catch (e: Throwable) {
                onResult(SpeedResult(accel, null, setupMs, "Failed while running: " + (e.message?.take(120) ?: e.javaClass.simpleName)))
            } finally {
                analyzer.close()
            }
        }
    }

    fun result(path: String): NsfwResult? = results[path]

    /** Per-photo counts for a recursive view's [files] (same order) at [threshold]. */
    suspend fun folderIndex(files: List<File>, threshold: Float): NsfwFolderIndex = withContext(Dispatchers.Default) {
        ensureLoaded()
        NsfwFolderIndex.build(files.map { results[it.absolutePath] }, threshold)
    }

    // ---- scanning ------------------------------------------------------------------------------

    private class Decoded(val file: File, val lastModified: Long, val size: Long, val image: NsfwAnalyzer.Decoded?, val decodeMs: Long)

    fun isScanning(): Boolean = scanJob?.isActive == true

    /** Scans the photos among [files] (videos and other files are skipped) that have no current result yet. */
    fun startScan(files: List<File>, folderPath: String) {
        if (scanJob?.isActive == true) {
            resumeScan()
            return
        }
        paused.value = false
        // Publish a non-idle status *before* the service starts, so it never observes a stale Idle and quits.
        _status.value = NsfwScanStatus.Scanning(folderPath, 0, 0, "Preparing…")
        startForegroundService()
        scanJob = scope.launch {
            var scanned = 0
            var total = 0
            try {
                ensureLoaded()
                val m = _model.value
                val indexed = withContext(Dispatchers.IO) { database.loadIndexedFiles(m.id, folderPath) }
                val todo = withContext(Dispatchers.IO) {
                    files.filter { isScannable(it) }.filter { f ->
                        val s = indexed[f.absolutePath]
                        s == null || s.first != f.lastModified() || s.second != f.length()
                    }
                }
                total = todo.size
                scanned = runPipeline(todo, folderPath, m)
            } catch (e: CancellationException) {
                _revision.value++
                _status.value = NsfwScanStatus.Idle
                throw e
            } catch (e: Throwable) {
                // e.g. a model that fails to load: report it instead of silently finishing
                e.printStackTrace()
                _revision.value++
                _status.value = NsfwScanStatus.Failed(folderPath, e.message ?: e.javaClass.simpleName)
                delay(4000)
                _status.value = NsfwScanStatus.Idle
                return@launch
            }
            _revision.value++
            _status.value = NsfwScanStatus.Completed(folderPath, scanned, total)
            delay(2500)
            _status.value = NsfwScanStatus.Idle
        }
    }

    /** @return photos processed */
    private suspend fun runPipeline(todo: List<File>, folderPath: String, model: NsfwModel): Int = coroutineScope {
        val total = todo.size
        if (total == 0) return@coroutineScope 0
        // load the model (NPU / GPU / CPU, with fallback) before the clock starts, and fail early
        _status.value = NsfwScanStatus.Scanning(folderPath, 0, total, "Loading ${model.title} (the first NPU run compiles it, up to a minute)…")
        val (analyzer, backend) = analyzerFor(model)
        val cores = Runtime.getRuntime().availableProcessors()
        // the NPU can outrun one JPEG decoder; the CPU path is limited by the model, not decoding
        val decoderCount = if (backend.accelerator == NsfwAccelerator.CPU) (cores / 4).coerceIn(1, 2) else (cores / 3).coerceIn(1, 3)
        val analysisCount = backend.workers
        val decoded = Channel<Decoded>(2)
        val out = Channel<NsfwScannedFile>(64)
        val next = AtomicInteger(0)
        val startNs = System.nanoTime()
        var scanned = 0
        var lastRevision = 0L
        _status.value = NsfwScanStatus.Scanning(folderPath, 0, total, "Starting…")

        val decoders = List(decoderCount) {
            launch(Dispatchers.IO) {
                while (isActive) {
                    if (paused.value) paused.first { !it }
                    val i = next.getAndIncrement()
                    if (i >= total) break
                    val f = todo[i]
                    val t0 = System.nanoTime()
                    val img = try { analyzer.decode(f) } catch (e: OutOfMemoryError) { null } catch (e: Exception) { null }
                    decoded.send(Decoded(f, f.lastModified(), f.length(), img, (System.nanoTime() - t0) / 1_000_000))
                }
            }
        }
        val workers = List(analysisCount) {
            launch(Dispatchers.Default) {
                for (d in decoded) {
                    val img = d.image
                    val t0 = System.nanoTime()
                    val dets = try {
                        if (img == null) emptyList() else analyzer.analyze(img)
                    } catch (e: Exception) { emptyList() } finally { img?.bitmap?.recycle() }
                    val ms = d.decodeMs + (System.nanoTime() - t0) / 1_000_000
                    val result = NsfwResult(img?.width ?: 0, img?.height ?: 0, dets, ms)
                    out.send(NsfwScannedFile(d.file.absolutePath, d.lastModified, d.size, result))
                }
            }
        }
        launch { decoders.joinAll(); decoded.close() }
        launch { workers.joinAll(); out.close() }

        val batch = ArrayList<NsfwScannedFile>()
        while (true) {
            val first = out.receiveCatching().getOrNull() ?: break
            batch.add(first)
            while (batch.size < 32) { batch.add(out.tryReceive().getOrNull() ?: break) }
            withContext(Dispatchers.IO) { database.saveBatch(model.id, batch) }
            for (f in batch) results[f.path] = f.result
            scanned += batch.size
            val now = System.nanoTime()
            if (now - lastRevision > 1_000_000_000L) { lastRevision = now; _revision.value++ }
            val seconds = max(0.001f, (now - startNs) / 1e9f)
            val rate = scanned / seconds
            val eta = if (scanned >= 8 && rate > 0f) ((total - scanned) / rate).toLong() else -1L
            _status.value = if (paused.value) NsfwScanStatus.Paused(folderPath, scanned, total)
            else NsfwScanStatus.Scanning(folderPath, scanned, total, File(batch.last().path).name, rate, eta)
            batch.clear()
        }
        scanned
    }

    /** Keeps the process alive (and the CPU awake) while the app is minimised or the screen is off. */
    private fun startForegroundService() {
        try {
            ContextCompat.startForegroundService(appContext, Intent(appContext, NsfwScanService::class.java))
        } catch (e: Exception) {
            e.printStackTrace()
        }
    }

    fun pauseScan() {
        paused.value = true
        val current = _status.value
        if (current is NsfwScanStatus.Scanning) _status.value = NsfwScanStatus.Paused(current.folderPath, current.scannedCount, current.totalCount)
    }

    fun resumeScan() {
        paused.value = false
        val current = _status.value
        if (current is NsfwScanStatus.Paused) {
            _status.value = NsfwScanStatus.Scanning(current.folderPath, current.scannedCount, current.totalCount, "Resuming…")
        }
    }

    fun stopScan() {
        scanJob?.cancel()
        scanJob = null
        paused.value = false
    }

    /** Forgets the results under [folderPath] so the next scan redoes them. */
    suspend fun clearFolder(folderPath: String) {
        if (isScanning()) return
        ensureLoaded()
        withContext(Dispatchers.IO) { database.clearFolder(_model.value.id, folderPath) }
        val inFolder = PathScope.of(folderPath)
        results.keys.removeIf { it in inFolder }
        _revision.value++
    }

    /** Bytes the NSFW database uses on disk (+ WAL). */
    fun storageBytes(): Long {
        val db = appContext.getDatabasePath(NsfwDatabase.DB_NAME)
        return listOf(db, File(db.path + "-wal"), File(db.path + "-shm")).sumOf { it.length() }
    }

    /** Windows: forgets the results of folders that are not mounted. Refused (false) while a scan runs. */
    suspend fun deleteUnmountedData(): Boolean = withContext(Dispatchers.IO) {
        val inUse = Platform.libraryScope() ?: return@withContext false
        if (isScanning()) return@withContext false
        for (f in database.scannedFolders()) if (f.path !in inUse) for (p in database.deleteFolder(f.path)) results.remove(p)
        database.vacuum()
        _revision.value++
        true
    }

    /** Forgets every model's results for the photos directly in [folderPath]. Refused (false) while a scan runs. */
    suspend fun deleteFolderData(folderPath: String): Boolean = withContext(Dispatchers.IO) {
        if (isScanning()) return@withContext false
        val gone = database.deleteFolder(folderPath)
        for (p in gone) results.remove(p)
        database.vacuum()
        _revision.value++
        true
    }

    /** Forgets every NSFW result. Refused (false) while a scan runs. */
    suspend fun deleteAllData(): Boolean = withContext(Dispatchers.IO) {
        if (isScanning()) return@withContext false
        database.clearAll()
        results.clear()
        database.vacuum()
        _revision.value++
        true
    }

    companion object {
        private const val KEY_MODEL = "model"
        private const val KEY_ACCEL = "accelerator"
        private const val KEY_PROBE = "accelerator_probe"
        private const val KEY_CRASHED = "accelerators_crashed"
        private val imageExtensions = setOf("jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "heif")

        /** Photos the scan looks at (videos and other files are skipped). */
        /** Photos inside Ren'Py archives are not scanned (that would extract every one of them). */
        fun isScannable(file: File): Boolean = file.extension.lowercase() in imageExtensions &&
            !com.nestgallery.viewer.data.rpa.RpaFs.isVirtual(file)

        @Volatile private var INSTANCE: NsfwScannerManager? = null
        fun getInstance(context: Context): NsfwScannerManager =
            INSTANCE ?: synchronized(this) { INSTANCE ?: NsfwScannerManager(context.applicationContext).also { INSTANCE = it } }
    }
}
