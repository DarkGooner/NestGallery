@file:Suppress("unused", "UNUSED_PARAMETER")
package androidx.activity.compose

import android.net.Uri
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import com.nestgallery.viewer.platform.BackStack
import com.nestgallery.viewer.platform.FileChoosers

/** Esc / Backspace / Alt+Left / the mouse's back button; the handler composed last wins, like on Android. */
@Composable
fun BackHandler(enabled: Boolean = true, onBack: () -> Unit) {
    val latest by rememberUpdatedState(onBack)
    val entry = remember { BackStack.Entry { latest() } }
    entry.enabled = enabled
    DisposableEffect(Unit) { BackStack.add(entry); onDispose { BackStack.remove(entry) } }
}

class Launcher<I>(private val run: (I) -> Unit) { fun launch(input: I) = run(input) }

@Composable
fun rememberLauncherForActivityResult(contract: ActivityResultContracts.RequestPermission, onResult: (Boolean) -> Unit): Launcher<String> {
    val r by rememberUpdatedState(onResult)
    return remember { Launcher { r(true) } }
}

@Composable
fun rememberLauncherForActivityResult(contract: ActivityResultContracts.PickVisualMedia, onResult: (Uri?) -> Unit): Launcher<PickVisualMediaRequest> {
    val r by rememberUpdatedState(onResult)
    return remember { Launcher { FileChoosers.pickImage { f -> r(f?.let(Uri::fromFile)) } } }
}
