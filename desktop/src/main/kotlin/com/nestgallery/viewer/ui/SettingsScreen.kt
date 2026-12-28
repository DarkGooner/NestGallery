package com.nestgallery.viewer.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.nestgallery.viewer.data.UiPrefs
import com.nestgallery.viewer.data.face.FaceScannerManager
import com.nestgallery.viewer.data.nsfw.NsfwScannerManager
import com.nestgallery.viewer.platform.AppDirs
import com.nestgallery.viewer.platform.FaceServer
import com.nestgallery.viewer.platform.Gpu
import com.nestgallery.viewer.platform.Mount
import com.nestgallery.viewer.platform.Pictures
import com.nestgallery.viewer.ui.desktop.InstallPanel
import com.nestgallery.viewer.ui.desktop.chooseFolder
import com.nestgallery.viewer.ui.desktop.unmountFolder
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private enum class DataScreen { FACES, NSFW }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val nsfw = remember { NsfwScannerManager.getInstance(context) }
    val uiPrefs = remember { UiPrefs.getInstance(context) }
    val nsfwEnabled by uiPrefs.nsfwEnabled.collectAsState()
    var data by remember { mutableStateOf<DataScreen?>(null) }
    when (data) {
        DataScreen.FACES -> { FaceDataScreen(onBack = { data = null }); return }
        DataScreen.NSFW -> { NsfwDataScreen(onBack = { data = null }); return }
        null -> {}
    }
    BackHandler { onBack() }
    Scaffold(topBar = {
        TopAppBar(title = { Text("Settings", fontWeight = FontWeight.SemiBold) },
            navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } })
    }) { padding ->
        Row(Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(20.dp)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Section("Mounted folders") {
                    val mounted by Mount.folders.collectAsState()
                    for (dir in mounted) Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(dir.path, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
                        TextButton(onClick = { unmountFolder(dir) }) { Text("Unmount") }
                    }
                    Note("NestGallery lists, scans and changes only these folders and their subfolders. Results of earlier scans are used only while their folder is mounted.")
                    OutlinedButton(onClick = { scope.launch { chooseFolder() } }) { Text("Mount folder…") }
                }
                FaceSection { data = DataScreen.FACES }
                Section("NSFW scan") {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) { Note("Finds and filters explicit photos on this PC (runs on the processor). When off, it is hidden everywhere; results of earlier scans are kept.") }
                        Spacer(Modifier.width(12.dp))
                        Switch(checked = nsfwEnabled, onCheckedChange = { on -> if (!on) nsfw.stopScan(); uiPrefs.setNsfwEnabled(on) })
                    }
                    if (nsfwEnabled) DataLink("NSFW scan data") { data = DataScreen.NSFW }
                }
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                StorageSection()
                Section("Keyboard and mouse") {
                    for ((k, v) in SHORTCUTS) Row(Modifier.padding(vertical = 2.dp)) {
                        Text(k, Modifier.width(190.dp), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
                        Text(v, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
        }
    }
}

private val SHORTCUTS = listOf(
    "← →  Page Up/Down" to "Previous / next photo", "Home / End" to "First / last photo", "Mouse wheel" to "Zoom a photo; volume in a video",
    "+  −  0" to "Zoom in, out, reset", "Double-click" to "Zoom to a point", "Space / K" to "Play or pause", "Ctrl+← →  J L" to "Back / forward 10 s",
    "↑ ↓  M" to "Volume, mute", "F / F11" to "Full screen", "I" to "Details", "Ctrl + wheel in Photos" to "More or fewer columns",
    "Right-click" to "Select a photo or folder", "Hold left button" to "Preview", "Esc / Backspace" to "Back", "Ctrl+F" to "Search", "F5" to "Refresh"
)

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Card(shape = RoundedCornerShape(16.dp), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface), modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary)
            content()
        }
    }
}

@Composable
private fun Note(text: String) = Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun DataLink(title: String, onOpen: () -> Unit) {
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).clickable(onClick = onOpen).padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleSmall)
            Note("See the scanned folders and their size; delete one folder's results or everything.")
        }
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null)
    }
}

@Composable
private fun FaceSection(onData: () -> Unit) {
    val context = LocalContext.current
    val faces = remember { FaceScannerManager.getInstance(context) }
    val label by faces.backendLabel.collectAsState()
    val install by FaceServer.install.collectAsState()
    var version by remember { mutableIntStateOf(0) }
    var confirm by remember { mutableStateOf(false) }
    val installed = remember(install, version) { FaceServer.installed }
    val card by produceState<Result<Gpu.Card?>?>(null) { value = withContext(Dispatchers.IO) { Result.success(Gpu.nvidia) } }
    Section("Face scan") {
        val found = card
        when {
            found == null -> Note("Looking for an NVIDIA graphics card…")
            found.getOrNull() == null -> Text("Sorry, face scan is only available on NVIDIA cards", style = MaterialTheme.typography.titleSmall)
            !installed -> InstallPanel(found.getOrNull()!!, install)
            else -> {
                Text(found.getOrNull()!!.name, style = MaterialTheme.typography.titleSmall)
                Note("Face engine: ${FaceServer.installDir?.path}" + (label?.let { "\nLast scan: $it" } ?: ""))
                OutlinedButton(enabled = !faces.isScanning(), onClick = { confirm = true }) { Text("Uninstall the face engine…") }
            }
        }
        DataLink("Face scan data", onData)
    }
    if (confirm) AlertDialog(
        onDismissRequest = { confirm = false },
        title = { Text("Uninstall the face engine?") },
        text = { Text("${FaceServer.installDir?.path} is deleted. People and scan results are kept.") },
        confirmButton = { Button(onClick = { confirm = false; FaceServer.uninstall(); version++ }) { Text("Uninstall") } },
        dismissButton = { TextButton(onClick = { confirm = false }) { Text("Cancel") } }
    )
}

@Composable
private fun StorageSection() {
    val scope = rememberCoroutineScope()
    var version by remember { mutableIntStateOf(0) }
    val bytes by produceState(-1L, version) { value = withContext(Dispatchers.IO) { Pictures.thumbCacheBytes() } }
    Section("App data") {
        Text(AppDirs.home.path, style = MaterialTheme.typography.titleSmall)
        Note("Settings, scan results and thumbnails are all in this folder. Thumbnails: " +
            if (bytes < 0) "…" else android.text.format.Formatter.formatShortFileSize(LocalContext.current, bytes))
        OutlinedButton(onClick = { scope.launch { withContext(Dispatchers.IO) { Pictures.clearThumbCache() }; version++ } }) { Text("Clear thumbnails") }
    }
}
