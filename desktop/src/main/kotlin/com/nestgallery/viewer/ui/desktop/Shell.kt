package com.nestgallery.viewer.ui.desktop

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Collections
import androidx.compose.material.icons.filled.Face
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.FolderOpen
import androidx.compose.material.icons.filled.Photo
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.nestgallery.viewer.data.GalleryCache
import com.nestgallery.viewer.data.face.FaceScannerManager
import com.nestgallery.viewer.data.nsfw.NsfwScannerManager
import com.nestgallery.viewer.platform.FaceServer
import com.nestgallery.viewer.platform.FileChoosers
import com.nestgallery.viewer.platform.Gpu
import com.nestgallery.viewer.platform.Mount
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/** Asks for the folder to work on; the app then sees nothing outside it. */
suspend fun chooseFolder() {
    val dir = withContext(Dispatchers.IO) { FileChoosers.pickFolder("Choose the folder NestGallery opens", Mount.root) } ?: return
    openFolder(dir)
}

fun openFolder(dir: File) {
    if (dir == Mount.root) return
    val c = android.content.Context.app
    FaceScannerManager.getInstance(c).let { if (it.isScanning()) it.stopScan() }
    NsfwScannerManager.getInstance(c).let { if (it.isScanning()) it.stopScan() }
    GalleryCache.clearAll()
    Mount.open(dir)
}

enum class RailItem(val label: String, val icon: ImageVector) {
    ALBUMS("Albums", Icons.Default.Collections), PHOTOS("Photos", Icons.Default.Photo), FOLDERS("Folders", Icons.Default.Folder),
    PEOPLE("People", Icons.Default.Face), NSFW("NSFW", Icons.Default.Shield), SETTINGS("Settings", Icons.Default.Settings)
}

@Composable
fun SideRail(selected: RailItem, showNsfw: Boolean, onSelect: (RailItem) -> Unit, onChangeFolder: () -> Unit) {
    Column(
        Modifier.width(196.dp).fillMaxHeight().background(MaterialTheme.colorScheme.surface).padding(horizontal = 10.dp, vertical = 14.dp)
    ) {
        Row(Modifier.padding(start = 6.dp, bottom = 18.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource("icon.png"), null, Modifier.size(30.dp), tint = androidx.compose.ui.graphics.Color.Unspecified)
            Text("NestGallery", Modifier.padding(start = 10.dp), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
        }
        for (item in RailItem.entries) if (item != RailItem.SETTINGS && (item != RailItem.NSFW || showNsfw)) RailRow(item, item == selected) { onSelect(item) }
        Spacer(Modifier.weight(1f))
        Column(
            Modifier.fillMaxWidth().padding(vertical = 8.dp).clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceVariant)
                .clickable(onClick = onChangeFolder).padding(12.dp)
        ) {
            Text("Opened folder", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(Mount.label(), style = MaterialTheme.typography.titleSmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text("Change…", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
        }
        RailRow(RailItem.SETTINGS, selected == RailItem.SETTINGS) { onSelect(RailItem.SETTINGS) }
    }
}

@Composable
private fun RailRow(item: RailItem, on: Boolean, onClick: () -> Unit) {
    val tint = if (on) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        Modifier.fillMaxWidth().padding(vertical = 2.dp).clip(RoundedCornerShape(12.dp))
            .background(if (on) MaterialTheme.colorScheme.primary.copy(alpha = 0.14f) else androidx.compose.ui.graphics.Color.Transparent)
            .clickable(onClick = onClick).padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(item.icon, null, Modifier.size(21.dp), tint = tint)
        Text(item.label, Modifier.padding(start = 14.dp), color = if (on) tint else MaterialTheme.colorScheme.onSurface, style = MaterialTheme.typography.titleSmall)
    }
}

/** First start (or the remembered folder is gone). */
@Composable
fun WelcomeScreen() {
    val scope = rememberCoroutineScope()
    Row(Modifier.fillMaxSize().padding(48.dp), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.widthIn(max = 460.dp)) {
            Icon(painterResource("icon.png"), null, Modifier.size(88.dp), tint = androidx.compose.ui.graphics.Color.Unspecified)
            Spacer(Modifier.height(20.dp))
            Text("Choose a folder to open", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.height(10.dp))
            Text(
                "NestGallery works only inside the folder you pick, including its subfolders. Nothing else on this PC is read or scanned. " +
                    "You can change it at any time.",
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
            Mount.missing?.let {
                Spacer(Modifier.height(10.dp))
                Text("The last folder isn't available: $it", color = MaterialTheme.colorScheme.error)
            }
            Spacer(Modifier.height(24.dp))
            Button(onClick = { scope.launch { chooseFolder() } }) {
                Icon(Icons.Default.FolderOpen, null, Modifier.size(20.dp)); Spacer(Modifier.width(10.dp)); Text("Choose folder…")
            }
        }
        val recent = remember { Mount.recent().filter { it.isDirectory } }
        if (recent.isNotEmpty()) Column(Modifier.padding(start = 64.dp).widthIn(max = 380.dp)) {
            Text("Recent", style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
            for (f in recent) Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).clickable { openFolder(f) }.padding(10.dp)) {
                Text(Mount.label(f), style = MaterialTheme.typography.titleSmall)
                Text(f.path, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** Shows [content] once face scan can run: an NVIDIA card is there and its engine has been installed. */
@Composable
fun FaceGate(onBack: () -> Unit, content: @Composable () -> Unit) {
    val card by produceState<Result<Gpu.Card?>?>(null) { value = withContext(Dispatchers.IO) { Result.success(Gpu.nvidia) } }
    val install by FaceServer.install.collectAsState()
    var ready by remember { mutableStateOf(FaceServer.installed) }
    LaunchedEffect(install) { if (install is FaceServer.Install.Done) ready = true }
    val found = card
    if (found != null && found.getOrNull() != null && ready) { content(); return }
    BackHandler { onBack() }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
            Text("People", style = MaterialTheme.typography.titleLarge)
        }
        Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
            when {
                found == null -> Text("Looking for an NVIDIA graphics card…", color = MaterialTheme.colorScheme.onSurfaceVariant)
                found.getOrNull() == null -> Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.widthIn(max = 520.dp)) {
                    Icon(Icons.Default.Face, null, Modifier.size(56.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    Spacer(Modifier.height(16.dp))
                    Text("Sorry, face scan is only available on NVIDIA cards", style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(8.dp))
                    Text("No NVIDIA graphics card with a working driver was found on this PC. Everything else in NestGallery works without one. " +
                        "If this PC has one, install its driver from nvidia.com and start NestGallery again.",
                        color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
                }
                else -> InstallPanel(found.getOrNull()!!, install)
            }
        }
    }
}

@Composable
fun InstallPanel(card: Gpu.Card, install: FaceServer.Install) {
    val scope = rememberCoroutineScope()
    fun choose() = scope.launch {
        val dir = withContext(Dispatchers.IO) { FileChoosers.pickFolder("Choose where to install the face engine", FaceServer.installDir?.parentFile) }
        if (dir != null) FaceServer.install(dir)
    }
    Column(Modifier.widthIn(max = 720.dp).fillMaxWidth()) {
        when (install) {
            is FaceServer.Install.Running -> {
                Text("Installing the face engine", style = MaterialTheme.typography.titleLarge)
                Spacer(Modifier.height(6.dp))
                Text(install.step, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.height(14.dp))
                LinearProgressIndicator(Modifier.fillMaxWidth())
                Spacer(Modifier.height(14.dp))
                InstallLog(install.log)
                Spacer(Modifier.height(12.dp))
                Text("You can keep using the rest of NestGallery meanwhile.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                TextButton(onClick = { FaceServer.cancelInstall() }) { Text("Cancel") }
            }
            is FaceServer.Install.Failed -> {
                Text("The installation didn't finish", style = MaterialTheme.typography.titleLarge)
                Spacer(Modifier.height(6.dp))
                Text(install.message, color = MaterialTheme.colorScheme.error)
                Spacer(Modifier.height(14.dp))
                InstallLog(install.log)
                Spacer(Modifier.height(14.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Button(onClick = { choose() }) { Text("Try again…") }
                    val clip = androidx.compose.ui.platform.LocalClipboardManager.current
                    OutlinedButton(onClick = { clip.setText(androidx.compose.ui.text.AnnotatedString(install.message + "\n" + install.log.joinToString("\n"))) }) { Text("Copy log") }
                    TextButton(onClick = { FaceServer.dismissInstall() }) { Text("Back") }
                }
            }
            else -> {
                Text("Set up face scan", style = MaterialTheme.typography.titleLarge)
                Spacer(Modifier.height(6.dp))
                Text("Found: ${card.name}" + (if (card.memory.isNotEmpty()) " · ${card.memory}" else "") + " · driver ${card.driver}", color = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.height(12.dp))
                Text(
                    "Face scan needs NVIDIA's CUDA libraries, a private copy of Python and a few modules: about 1.5 GB to download and 6 GB of free " +
                        "space. Choose a folder for them. Everything stays in one \"${FaceServer.FOLDER_NAME}\" folder there; nothing is installed into " +
                        "Windows, and deleting that folder removes it. Photos are analysed on this PC and never leave it.",
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
                Spacer(Modifier.height(18.dp))
                Button(onClick = { choose() }) { Text("Choose installation folder…") }
            }
        }
    }
}

@Composable
private fun InstallLog(lines: List<String>) {
    val state = rememberLazyListState()
    LaunchedEffect(lines.size, lines.lastOrNull()) { if (lines.isNotEmpty()) state.scrollToItem(lines.lastIndex) }
    Surface(color = MaterialTheme.colorScheme.surface, shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth().height(240.dp)) {
        LazyColumn(state = state, modifier = Modifier.padding(12.dp)) {
            items(lines) { Text(it, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
    }
}
