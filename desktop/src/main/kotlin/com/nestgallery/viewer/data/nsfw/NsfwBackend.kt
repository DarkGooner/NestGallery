@file:Suppress("UNUSED_PARAMETER")
package com.nestgallery.viewer.data.nsfw

import ai.onnxruntime.OrtSession
import android.content.Context
import com.nestgallery.viewer.data.face.Ort
import java.io.File

/** On Windows the NSFW model runs on the CPU, several photos at once (the NPU / GPU options are Snapdragon's). */
enum class NsfwAccelerator(val title: String, val description: String) {
    AUTO("Auto", ""), NPU("NPU", ""), GPU("GPU", ""), CPU("CPU", "Several photos at once, one core each.");
    companion object { fun byName(name: String?) = CPU }
}

class NsfwBackend(val accelerator: NsfwAccelerator, val workers: Int, val label: String)

internal object NsfwSessions {
    fun options(context: Context, model: NsfwModel, accel: NsfwAccelerator, contextFile: File?, strict: Boolean = false): OrtSession.SessionOptions = Ort.options()
    fun dspLibraryReport(context: Context) = ""
    fun contextFile(context: Context, model: NsfwModel) = File(context.cacheDir, "unused")
    fun hasQnnPartition(file: File) = false
    fun recentQnnLog(maxLines: Int = 25) = ""
    fun workers(context: Context, model: NsfwModel, accel: NsfwAccelerator) = (Runtime.getRuntime().availableProcessors() - 2).coerceIn(1, 10)
}
