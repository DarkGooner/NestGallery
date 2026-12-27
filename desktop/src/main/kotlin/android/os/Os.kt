package android.os

import com.nestgallery.viewer.platform.Mount
import java.io.File

object Build {
    object VERSION { const val SDK_INT = 26; const val RELEASE = "" }
    object VERSION_CODES { const val P = 28; const val Q = 29; const val R = 30; const val S = 31 }
}

/** "Shared storage" is the folder the user opened. */
object Environment { fun getExternalStorageDirectory(): File = Mount.root ?: File(System.getProperty("user.home")) }

object SystemClock { fun uptimeMillis() = System.nanoTime() / 1_000_000; fun elapsedRealtime() = uptimeMillis() }
