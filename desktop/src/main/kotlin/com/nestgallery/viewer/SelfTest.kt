package com.nestgallery.viewer

import ai.onnxruntime.OrtEnvironment
import android.content.Context
import android.graphics.Bitmap
import com.nestgallery.viewer.data.nsfw.NsfwAccelerator
import com.nestgallery.viewer.data.nsfw.NsfwAnalyzer
import com.nestgallery.viewer.data.nsfw.NsfwModels
import com.nestgallery.viewer.platform.AppDirs
import com.nestgallery.viewer.data.face.RemoteFaceAnalyzer
import com.nestgallery.viewer.platform.FaceServer
import com.nestgallery.viewer.platform.Gpu
import com.nestgallery.viewer.platform.JsonPrefs
import com.nestgallery.viewer.platform.Pictures
import com.nestgallery.viewer.platform.VideoFrames
import com.nestgallery.viewer.platform.Vlc
import kotlinx.coroutines.runBlocking
import java.io.File

/** `NestGallery.exe --self-test`: loads every native part and writes what happened to self-test.txt in the data folder. CI runs it. */
object SelfTest {
    fun run(): Int {
        val out = StringBuilder(); var failed = 0
        fun check(name: String, block: () -> String) {
            val r = runCatching(block)
            if (r.isFailure) failed++
            out.append(if (r.isSuccess) "OK    " else "FAIL  ").append(name).append(": ").append(r.getOrElse { it.toString() }).append('\n')
        }
        val dir = File(AppDirs.cache, "self-test").apply { mkdirs() }
        check("assets") { AppDirs.assets.path + " " + AppDirs.assets.list()!!.size }
        check("settings") { JsonPrefs.get("test").edit().putInt("a", 5).commit(); check(JsonPrefs.get("test").getInt("a", 0) == 5); "written" }
        check("picture") {
            val px = IntArray(1600 * 1200) { 0xFF000000.toInt() or (it * 37 and 0xFFFFFF) }
            val f = File(dir, "a.jpg")
            f.outputStream().use { Bitmap.createBitmap(px, 1600, 1200, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it) }
            val t = runBlocking { Pictures.thumbnail(f, 320) }!!
            "${t.width}x${t.height}"
        }
        check("database") { com.nestgallery.viewer.data.face.FaceDatabase.getInstance(Context.app).let { it.readableDatabase.version.toString() } }
        check("onnxruntime") { OrtEnvironment.getEnvironment().version }
        check("nsfw model") {
            NsfwAnalyzer(Context.app, NsfwModels.N320, NsfwAccelerator.CPU).let {
                val b = Bitmap.createBitmap(IntArray(640 * 480) { 0xFF808080.toInt() }, 640, 480, Bitmap.Config.ARGB_8888)
                "ran, ${it.analyze(NsfwAnalyzer.Decoded(b, 640, 480)).size} detections"
            }
        }
        check("face grouping model") { com.nestgallery.viewer.data.face.OnnxKnn(Context.app).toString().substringAfterLast('.') }
        check("vlc") { checkNotNull(Vlc.instance) { "not loaded" }; "loaded" }
        System.getenv("NESTGALLERY_TEST_VIDEO")?.let { v -> check("video frame") { VideoFrames.grab(File(v), 320)!!.let { "${it.width}x${it.height}, ${VideoFrames.durations.values.first()} ms" } } }
        // the whole face path: install the engine (1.5 GB), start it, find the faces in one photo
        System.getenv("NESTGALLERY_TEST_INSTALL")?.let { d ->
            check("face engine install") {
                FaceServer.install(File(d).apply { mkdirs() })
                while (FaceServer.install.value is FaceServer.Install.Running) Thread.sleep(500)
                (FaceServer.install.value as? FaceServer.Install.Failed)?.let { error(it.message + "\n" + it.log.takeLast(25).joinToString("\n")) }
                FaceServer.installDir!!.path
            }
            check("face engine") {
                val faces = runBlocking { RemoteFaceAnalyzer(FaceServer.start()).analyze(File(System.getenv("NESTGALLERY_TEST_FACE")).readBytes()) }
                check(faces.size == 1 && faces[0].embedding.size == 512) { "${faces.size} faces" }
                "1 face"
            }
            FaceServer.stop()
        }
        out.append("INFO  nvidia: ").append(Gpu.nvidia?.let { "${it.name}, driver ${it.driver}" } ?: "none").append('\n')
        out.append(if (failed == 0) "ALL OK\n" else "$failed FAILED\n")
        print(out)
        File(AppDirs.home, "self-test.txt").writeText(out.toString())
        return if (failed == 0) 0 else 1
    }
}
