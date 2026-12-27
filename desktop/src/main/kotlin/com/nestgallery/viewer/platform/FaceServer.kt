package com.nestgallery.viewer.platform

import com.nestgallery.viewer.data.face.RemoteFaceAnalyzer
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.net.ServerSocket
import java.util.concurrent.TimeUnit

/** The graphics card, asked from NVIDIA's own tool (it comes with every NVIDIA driver). */
object Gpu {
    class Card(val name: String, val driver: String, val memory: String)

    /** Null = no NVIDIA card with a working driver. */
    val nvidia: Card? by lazy {
        System.getenv("NESTGALLERY_TEST_GPU")?.let { return@lazy Card(it, "test", "") }
        val exe = listOf(File(System.getenv("SystemRoot") ?: "C:\\Windows", "System32\\nvidia-smi.exe").path, "nvidia-smi")
        exe.firstNotNullOfOrNull { cmd ->
            runCatching {
                val p = ProcessBuilder(cmd, "--query-gpu=name,driver_version,memory.total", "--format=csv,noheader").redirectErrorStream(true).start()
                p.outputStream.close()
                if (!p.waitFor(15, TimeUnit.SECONDS)) { p.destroyForcibly(); return@runCatching null }
                val line = p.inputStream.bufferedReader().readLine()?.split(",")?.map { it.trim() }
                if (p.exitValue() == 0 && line != null && line.size >= 3) Card(line[0], line[1], line[2]) else null
            }.getOrNull()
        }
    }
}

/**
 * Face scan's engine: tools/nvidia-server (Python, ONNX Runtime CUDA), installed once into a folder the user chooses
 * and run as a child process that only this PC can reach. It keeps nothing on disk; results go to the app's database.
 */
object FaceServer {
    private val prefs = JsonPrefs.get("face_server")
    private val scripts = listOf("server.py", "make_fp16.py", "setup.ps1")
    private val models = listOf("adaface_ir101_gpu.onnx", "adaface_ir101_int8.onnx", "scrfd_500m_640.onnx")
    private const val DONE = "installed.txt"
    const val FOLDER_NAME = "NestGallery-face-engine"

    val installDir: File? get() = prefs.getString("dir", null)?.let(::File)
    private fun python(dir: File) = if (isWindows) File(dir, ".venv/Scripts/python.exe") else File(System.getenv("NESTGALLERY_TEST_PYTHON") ?: "/usr/bin/python3")
    val installed: Boolean get() = installDir?.let { File(it, DONE).isFile && python(it).isFile } == true

    sealed class Install {
        data object None : Install()
        class Running(val step: String, val log: List<String>) : Install()
        class Failed(val message: String, val log: List<String>) : Install()
        data object Done : Install()
    }
    val install = MutableStateFlow<Install>(Install.None)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile private var setup: Process? = null
    @Volatile private var cancelled = false

    /** Installs into [parent]/NestGallery-face-engine: private Python, CUDA / cuDNN libraries, models. Nothing system-wide. */
    fun install(parent: File) {
        if (install.value is Install.Running) return
        cancelled = false
        val log = ArrayDeque<String>()
        var step = "Copying the face models…"
        fun publish() { install.value = Install.Running(step, log.toList().takeLast(200)) }
        publish()
        scope.launch {
            val dir = if (parent.name == FOLDER_NAME) parent else File(parent, FOLDER_NAME)
            try {
                stop()
                check(dir.isDirectory || dir.mkdirs()) { "Can't create ${dir.path}" }
                check(dir.usableSpace > 6L * 1024 * 1024 * 1024 || python(dir).isFile) { "Not enough space in ${dir.path}: the face engine needs about 6 GB free." }
                File(dir, DONE).delete()
                copyScripts(dir)
                val modelDir = File(dir, "models").apply { mkdirs() }
                for (m in models) File(AppDirs.assets, m).let { src ->
                    val dst = File(modelDir, m)
                    if (dst.length() != src.length()) src.copyTo(dst, overwrite = true)
                }
                step = "Starting setup…"; publish()
                val cmd = if (isWindows) listOf("powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", File(dir, "setup.ps1").path)
                else listOf("sh", "-c", System.getenv("NESTGALLERY_TEST_SETUP") ?: "echo '[1/4] test'; sleep 1")
                val p = ProcessBuilder(cmd).directory(dir).redirectErrorStream(true)
                    // set when the app was started from PowerShell 7, whose modules Windows' own PowerShell can't use
                    .apply { environment().keys.removeAll { it.equals("PSModulePath", true) } }
                    .start().also { setup = it }
                p.outputStream.close()
                // \r too: download progress bars redraw their line
                val line = StringBuilder()
                val input = p.inputStream.bufferedReader()
                var last = 0L
                while (true) {
                    val c = input.read()
                    if (c >= 0 && c != '\n'.code && c != '\r'.code) { line.append(c.toChar()); continue }
                    val text = line.toString().replace(Regex("\u001B\\[[0-9;?]*[A-Za-z]"), "").trim(); line.clear()
                    if (text.isNotEmpty()) {
                        log.addLast(text); if (log.size > 400) log.removeFirst()
                        if (Regex("^\\[\\d/\\d]").containsMatchIn(text) || text.startsWith("Building") || text.startsWith("Checking")) step = text
                        val now = System.currentTimeMillis()
                        if (now - last > 100) { last = now; publish() }
                    }
                    if (c < 0) break
                }
                val code = p.waitFor()
                setup = null
                if (cancelled) { install.value = Install.None; return@launch }
                check(code == 0) { log.lastOrNull { l -> !l.startsWith("+") && !l.startsWith("At ") && listOf("fail", "error", " : ", "could not").any { l.contains(it, true) } } ?: "Setup stopped with code $code" }
                File(dir, DONE).writeText("NestGallery face engine. Delete this folder to uninstall it.\n")
                prefs.edit().putString("dir", dir.path).apply()
                install.value = Install.Done
            } catch (e: Exception) {
                setup = null
                install.value = if (cancelled) Install.None else Install.Failed(e.message ?: e.javaClass.simpleName, log.toList().takeLast(200))
            }
        }
    }

    fun cancelInstall() { cancelled = true; setup?.let { p -> p.descendants().forEach { it.destroyForcibly() }; p.destroyForcibly() } }
    fun dismissInstall() { if (install.value !is Install.Running) install.value = Install.None }

    /** The scripts follow the app version; the big libraries stay. */
    private fun copyScripts(dir: File) {
        for (s in scripts) File(AppDirs.serverScripts, s).copyTo(File(dir, s), overwrite = true)
    }

    // ---- running it ----------------------------------------------------------------------------------------------------

    private val mutex = Mutex()
    @Volatile private var process: Process? = null
    @Volatile private var endpoint = ""
    @Volatile private var lastUse = 0L
    private val output = ArrayDeque<String>()
    /** Keeps the engine from being stopped as idle (a scan is running). */
    @Volatile var busy: () -> Boolean = { false }

    /** Starts the engine if it isn't running and returns its address. Throws with a readable reason. */
    suspend fun start(): String = mutex.withLock {
        lastUse = System.currentTimeMillis()
        process?.let { if (it.isAlive) return endpoint }
        val dir = installDir?.takeIf { installed } ?: error("The face engine is not installed")
        withContext(Dispatchers.IO) {
            copyScripts(dir)
            val port = ServerSocket(0, 1, java.net.InetAddress.getByName("127.0.0.1")).use { it.localPort }
            val cmd = arrayListOf(python(dir).path, "-B", "-u", File(dir, "server.py").path, "--port", "$port", "--exit-with-stdin")
            if (System.getenv("NESTGALLERY_TEST_GPU") != null) cmd += "--allow-cpu"
            synchronized(output) { output.clear() }
            // its stdin stays open while the app lives: if the app is closed or crashes, the engine ends by itself
            val p = ProcessBuilder(cmd).directory(dir).redirectErrorStream(true).start()
            process = p
            Thread({
                runCatching {
                    p.inputStream.bufferedReader().forEachLine { l ->
                        synchronized(output) { output.addLast(l); if (output.size > 100) output.removeFirst() }
                    }
                }
            }, "face-engine-log").apply { isDaemon = true }.start()
            endpoint = "http://127.0.0.1:$port"
            val until = System.currentTimeMillis() + 180_000               // first start: CUDA kernels are compiled
            while (true) {
                if (!p.isAlive) error("The face engine stopped: " + synchronized(output) { output.takeLast(4).joinToString(" ") }.take(300))
                if (RemoteFaceAnalyzer.check(endpoint).ok) break
                if (System.currentTimeMillis() > until) { stop(); error("The face engine did not start within 3 minutes") }
                delay(300)
            }
        }
        scope.launch {
            // gives the graphics memory back after a few idle minutes
            val mine = process
            while (process === mine && mine?.isAlive == true) {
                delay(20_000)
                if (busy()) lastUse = System.currentTimeMillis()
                if (System.currentTimeMillis() - lastUse > 5 * 60_000) { mutex.withLock { if (process === mine) stop() }; break }
            }
        }
        endpoint
    }

    fun stop() { process?.let { p -> p.descendants().forEach { it.destroyForcibly() }; p.destroyForcibly() }; process = null }

    fun uninstall() {
        stop()
        installDir?.let { d -> if (d.name == FOLDER_NAME && File(d, "server.py").isFile) d.deleteRecursively() }
        prefs.edit().remove("dir").apply()
        install.value = Install.None
    }
}
