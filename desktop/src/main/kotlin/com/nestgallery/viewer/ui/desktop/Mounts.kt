package com.nestgallery.viewer.ui.desktop

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AccountTree
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.Eject
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.FolderOff
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.nestgallery.viewer.data.GalleryCache
import com.nestgallery.viewer.data.MediaItem
import com.nestgallery.viewer.data.MediaLibrary
import com.nestgallery.viewer.data.face.FaceScannerManager
import com.nestgallery.viewer.data.nsfw.NsfwScannerManager
import com.nestgallery.viewer.platform.FileChoosers
import com.nestgallery.viewer.platform.Mount
import com.nestgallery.viewer.platform.Toasts
import com.nestgallery.viewer.ui.AppOverflowMenu
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/** Asks for a folder and mounts it next to the others. */
suspend fun chooseFolder() {
    val near = Mount.folders.value.lastOrNull() ?: Mount.recent().firstOrNull()
    val dir = withContext(Dispatchers.IO) { FileChoosers.pickFolder("Choose a folder to mount", near?.takeIf { it.isDirectory }) } ?: return
    mountFolder(dir)
}

fun mountFolder(dir: File) {
    if (!Mount.add(dir)) { Toasts.show("\"${Mount.label(dir)}\" is already mounted", false); return }
    GalleryCache.clearAll()
    FaceScannerManager.getInstance(android.content.Context.app).onMountsChanged(removed = false)
}

/** The folder disappears from the app; its files are not touched, and its scan results wait in the database unused. */
fun unmountFolder(dir: File) {
    val c = android.content.Context.app
    NsfwScannerManager.getInstance(c).let { if (it.isScanning()) it.stopScan() }
    val name = Mount.label(dir)
    Mount.remove(dir)
    GalleryCache.clearAll()
    FaceScannerManager.getInstance(c).onMountsChanged(removed = true)
    Toasts.show("Unmounted \"$name\". Its files are untouched.", false)
}

private fun MediaItem.isIn(dir: File) = entry.file.path.startsWith(dir.path.trimEnd(File.separatorChar) + File.separatorChar)

/** The top of the Folders page: every mounted folder, with mounting and unmounting. */
@Composable
fun MountsScreen(library: MediaLibrary, onOpen: (File) -> Unit, onExploreAll: () -> Unit, onSearch: () -> Unit) {
    val scope = rememberCoroutineScope()
    val mounted by Mount.folders.collectAsState()
    val items by library.items.collectAsState()
    val revision by Mount.recentRevision.collectAsState()
    val recent = remember(mounted, revision) { Mount.recent() }
    val counts by produceState(emptyMap<File, Int>(), items, mounted) {
        val all = items
        if (all != null) value = withContext(Dispatchers.Default) { mounted.associateWith { d -> all.count { it.isIn(d) } } }
    }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Folders", Modifier.weight(1f), style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
            Button(onClick = { scope.launch { chooseFolder() } }) {
                Icon(Icons.Default.CreateNewFolder, null, Modifier.size(18.dp)); Spacer(Modifier.width(8.dp)); Text("Mount folder…")
            }
            Spacer(Modifier.width(8.dp))
            IconButton(onClick = onExploreAll) { Icon(Icons.Default.AccountTree, "Browse all media in every folder") }
            IconButton(onClick = onSearch) { Icon(Icons.Default.Search, "Search all folders") }
            AppOverflowMenu(emptyList())
        }
        LazyVerticalGrid(
            GridCells.Adaptive(300.dp), Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 24.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            items(mounted, key = { it.path }) { dir -> MountCard(dir, counts[dir], onOpen = { onOpen(dir) }) }
            if (recent.isNotEmpty()) {
                item(key = "recent", span = { GridItemSpan(maxLineSpan) }) {
                    Text("Recently unmounted", Modifier.padding(start = 4.dp, top = 16.dp), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)
                }
                items(recent, key = { "recent:" + it.path }) { dir -> RecentRow(dir) }
            }
        }
    }
}

/** Null while unknown; looked at again every few seconds, so a drive that is plugged in shows up. */
@Composable
fun isAvailable(dir: File): Boolean? = produceState<Boolean?>(null, dir) {
    while (true) { value = withContext(Dispatchers.IO) { dir.isDirectory }; delay(3000) }
}.value

@Composable
private fun MountCard(dir: File, count: Int?, onOpen: () -> Unit) {
    val there = isAvailable(dir)
    Card(
        onClick = onOpen, enabled = there != false, shape = RoundedCornerShape(16.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface, disabledContainerColor = MaterialTheme.colorScheme.surface)
    ) {
        Row(Modifier.padding(start = 16.dp, top = 14.dp, bottom = 14.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(if (there == false) Icons.Default.FolderOff else Icons.Default.Folder, null, Modifier.size(36.dp),
                tint = if (there == false) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary)
            Column(Modifier.weight(1f).padding(start = 14.dp)) {
                Text(Mount.label(dir), style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(dir.path, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(
                    if (there == false) "Not available now" else when (count) { null -> "Reading…"; 1 -> "1 photo or video"; else -> "$count photos and videos" },
                    style = MaterialTheme.typography.labelMedium, color = if (there == false) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
            IconButton(onClick = { unmountFolder(dir) }) { Icon(Icons.Default.Eject, "Unmount ${Mount.label(dir)}") }
        }
    }
}

@Composable
fun RecentRow(dir: File) {
    val there = isAvailable(dir)
    Row(Modifier.fillMaxWidth().padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).clickable(enabled = there == true) { mountFolder(dir) }.padding(vertical = 6.dp)) {
            Text(dir.name.ifEmpty { dir.path }, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(if (there == false) "Not available now · ${dir.path}" else dir.path, style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        TextButton(onClick = { mountFolder(dir) }, enabled = there == true) { Text("Mount") }
        IconButton(onClick = { Mount.forgetRecent(dir) }) { Icon(Icons.Default.Close, "Remove from this list", Modifier.size(18.dp)) }
    }
}
