package com.nestgallery.viewer.ui

import com.nestgallery.viewer.data.onRightClick
import androidx.compose.foundation.background
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items as gridItems
import androidx.compose.foundation.lazy.grid.itemsIndexed as gridItemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PhotoLibrary
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Label
import androidx.compose.material.icons.automirrored.filled.LabelOff
import androidx.compose.material.icons.filled.Face
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.PlayCircle
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.ViewAgenda
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil.compose.AsyncImage
import com.nestgallery.viewer.data.DocEntry
import com.nestgallery.viewer.data.GalleryCache
import com.nestgallery.viewer.data.exploreMediaFlow
import com.nestgallery.viewer.data.relativeDirOf
import kotlinx.coroutines.launch

import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Shield
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.platform.LocalContext
import com.nestgallery.viewer.data.FileOps
import com.nestgallery.viewer.data.rpa.RpaFs
import com.nestgallery.viewer.ui.files.FileSelectionActions
import com.nestgallery.viewer.ui.files.SelectionTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ExploreScreen(
    root: DocEntry,
    hideHidden: Boolean,
    showNames: Boolean,
    listMode: Boolean,
    onToggleViewMode: () -> Unit,
    onOpenImage: (List<DocEntry>, Int) -> Unit,
    onSearch: (DocEntry) -> Unit,
    onOpenFaces: (DocEntry, List<DocEntry>) -> Unit,
    /** Null while NSFW scan is switched off in Settings (then its button is hidden). */
    onOpenNsfw: ((DocEntry, List<DocEntry>) -> Unit)?,
    onBack: () -> Unit
) {
    val context = LocalContext.current
    // A plain (non-Compose-state-backed) cache key. GalleryCache is a
    // process-lifetime singleton, unlike `remember`, so a scan already in
    // progress or finished survives leaving for the image viewer and coming
    // straight back - without it, every trip to the viewer restarted the
    // entire recursive scan from scratch.
    var rescanTrigger by remember { mutableIntStateOf(0) }
    // the menu's "Open .rpa archives as folders" changes what the walk finds
    val archivesOn = LocalAppMenu.current?.openArchives ?: RpaFs.enabled
    val exploreKey = remember(root.file.absolutePath, hideHidden, archivesOn, rescanTrigger) {
        "explore:${root.file.absolutePath}|hidden=$hideHidden|rpa=$archivesOn|r=$rescanTrigger"
    }

    val items = remember(exploreKey) {
        mutableStateListOf<DocEntry>().apply {
            GalleryCache.getEntries(exploreKey)?.let { addAll(it) }
        }
    }
    var scanning by remember(exploreKey) { mutableStateOf(GalleryCache.getEntries(exploreKey) == null) }

    LaunchedEffect(exploreKey) {
        if (GalleryCache.getEntries(exploreKey) == null) {
            scanning = true
            exploreMediaFlow(root.file, hideHidden).collect { batch ->
                // Keep UI updates batched. Updating the Compose list once per
                // small filesystem batch is far cheaper than rebuilding and
                // caching the entire accumulated list on every emission.
                items.addAll(batch)
            }
            // Cache only the completed result. Caching a growing 50k-item list
            // on every batch creates O(n²) copying and a lot of GC pressure.
            GalleryCache.putEntries(exploreKey, items.toList())
            scanning = false
        }
    }

    val listState = rememberLazyListState()
    val gridState = rememberLazyGridState()
    val coroutineScope = rememberCoroutineScope()
    var previewEntry by remember { mutableStateOf<DocEntry?>(null) }

    // Files moved / deleted (here or elsewhere in the app): drop what is gone without walking the whole tree again.
    // New files (a copy into this tree) show up after a pull to refresh.
    val ops = remember { FileOps.getInstance(context) }
    val revision by ops.revision.collectAsState()
    var seenRevision by remember { mutableIntStateOf(revision) }
    LaunchedEffect(revision, scanning) {
        if (revision == seenRevision || scanning) return@LaunchedEffect
        seenRevision = revision
        // (files inside archives exist only once extracted: those are kept)
        val kept = withContext(Dispatchers.IO) { items.filter { it.file.exists() || RpaFs.isVirtual(it.file) } }
        if (kept.size != items.size) { items.clear(); items.addAll(kept) }
        GalleryCache.putEntries(exploreKey, items.toList())
    }

    // Selection: "Select" in the menu, or a long-press in the list (holding a grid tile still previews it)
    var selecting by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf(emptySet<String>()) }
    val inSelection = selecting || selected.isNotEmpty()
    fun toggle(entry: DocEntry) {
        val p = entry.file.absolutePath
        selected = if (p in selected) selected - p else selected + p
        if (selected.isEmpty()) selecting = false
    }
    fun endSelection() { selected = emptySet(); selecting = false }
    BackHandler(enabled = inSelection) { endSelection() }

    // Scroll position, same pattern as the regular browser: saved on dispose
    // (leaving for the viewer or navigating away), restored on return.
    val scrollKey = remember(exploreKey, listMode) { "$exploreKey|mode=$listMode" }
    val savedScroll = remember(scrollKey) { GalleryCache.getScroll(scrollKey) }
    DisposableEffect(scrollKey) {
        onDispose {
            if (listMode) {
                GalleryCache.putScroll(scrollKey, listState.firstVisibleItemIndex, listState.firstVisibleItemScrollOffset)
            } else {
                GalleryCache.putScroll(scrollKey, gridState.firstVisibleItemIndex, gridState.firstVisibleItemScrollOffset)
            }
        }
    }
    var scrollRestored by remember(scrollKey) { mutableStateOf(false) }
    LaunchedEffect(scrollKey, items.size) {
        // Once there's enough content to scroll to the saved position, jump
        // there exactly once - guarded so it doesn't keep yanking the view
        // back on every later batch that arrives while a scan is ongoing.
        val saved = savedScroll
        if (!scrollRestored && saved != null && items.size > saved.first) {
            if (listMode) listState.scrollToItem(saved.first, saved.second)
            else gridState.scrollToItem(saved.first, saved.second)
            scrollRestored = true
        }
    }

    val bar = rememberCollapsingBar()
    val topPad = bar.contentTopPadding()

    // Pull to refresh rescans in the background and swaps the list in when done, so the grid stays usable meanwhile
    // (the rescan button starts over from an empty list instead).
    var refreshing by remember(exploreKey) { mutableStateOf(false) }
    var refreshFound by remember { mutableIntStateOf(0) }
    var refreshResult by remember { mutableStateOf("Up to date") }

    Scaffold(contentWindowInsets = ScreenInsets) { padding ->
        Box(Modifier.fillMaxSize().padding(padding).nestedScroll(bar.connection)) {
        NestPullToRefresh(
            isRefreshing = refreshing,
            topInset = topPad,
            refreshingLabel = "Rescanning… $refreshFound found",
            doneLabel = refreshResult,
            onRefresh = {
                if (scanning) {
                    refreshResult = "Already scanning"
                } else if (!refreshing) {
                    coroutineScope.launch {
                        refreshing = true
                        refreshFound = 0
                        val fresh = ArrayList<DocEntry>()
                        exploreMediaFlow(root.file, hideHidden).collect { batch ->
                            fresh.addAll(batch)
                            refreshFound = fresh.size
                        }
                        val before = items.size
                        GalleryCache.putEntries(exploreKey, fresh)
                        items.clear()
                        items.addAll(fresh)
                        val delta = fresh.size - before
                        refreshResult = when {
                            delta > 0 -> "$delta new · ${fresh.size} items"
                            delta < 0 -> "${-delta} removed · ${fresh.size} items"
                            else -> "Up to date · ${fresh.size} items"
                        }
                        refreshing = false
                    }
                }
            },
            modifier = Modifier.fillMaxSize()
        ) {
            if (items.isEmpty()) {
                Box(Modifier.fillMaxSize().padding(top = topPad), contentAlignment = Alignment.Center) {
                    PullTarget()
                    if (scanning) {
                        CircularProgressIndicator()
                    } else {
                        Text("No media found", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            } else if (listMode) {
                LazyColumn(
                    state = listState,
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(top = topPad, bottom = 24.dp)
                ) {
                    itemsIndexed(items, key = { _, entry -> entry.file.absolutePath }) { index, entry ->
                        ExploreImageRow(
                            entry = entry,
                            root = root,
                            showNames = showNames,
                            selected = if (inSelection) entry.file.absolutePath in selected else null,
                            onClick = { if (inSelection) toggle(entry) else onOpenImage(items, index) },
                            onLongClick = { toggle(entry) }
                        )
                    }
                }
                FastScrollbar(
                    itemCount = items.size,
                    visibleCount = listState.layoutInfo.visibleItemsInfo.size,
                    firstVisibleIndex = listState.firstVisibleItemIndex,
                    isScrolling = listState.isScrollInProgress,
                    onDragToIndex = { index -> coroutineScope.launch { listState.scrollToItem(index) } },
                    modifier = Modifier.align(Alignment.CenterEnd)
                )
            } else {
                // Same tile, gesture handling, and hold-to-preview popup as
                // the regular browser's grid view - kept in one shared
                // component (MediaImageTile / HoldPreviewOverlay) so the two
                // screens can never drift apart in behavior.
                LazyVerticalGrid(
                    state = gridState,
                    columns = GridCells.Adaptive(minSize = 108.dp),
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(start = 4.dp, end = 4.dp, bottom = 4.dp, top = topPad)
                ) {
                    gridItemsIndexed(items, key = { _, entry -> entry.file.absolutePath }) { index, entry ->
                        val relDir = remember(entry.file.absolutePath) { relativeDirOf(entry.file, root.file) }
                        MediaImageTile(
                            entry = entry,
                            showNames = showNames,
                            subtitle = relDir,
                            selected = if (inSelection) entry.file.absolutePath in selected else null,
                            onClick = { if (inSelection) toggle(entry) else onOpenImage(items, index) },
                            onHoldStart = { previewEntry = entry },
                            onHoldEnd = { previewEntry = null }
                        )
                    }
                }
                FastScrollbar(
                    itemCount = items.size,
                    visibleCount = gridState.layoutInfo.visibleItemsInfo.size,
                    firstVisibleIndex = gridState.firstVisibleItemIndex,
                    isScrolling = gridState.isScrollInProgress,
                    onDragToIndex = { index -> coroutineScope.launch { gridState.scrollToItem(index) } },
                    modifier = Modifier.align(Alignment.CenterEnd)
                )
            }
        }

            if (scanning && items.isNotEmpty()) {
                Box(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .padding(bottom = 12.dp)
                ) {
                    Box(
                        Modifier
                            .clip(RoundedCornerShape(16.dp))
                            .background(Color.Black.copy(alpha = 0.6f))
                            .padding(horizontal = 16.dp, vertical = 8.dp)
                    ) {
                        Text("Still scanning…", color = Color.White, style = MaterialTheme.typography.bodyMedium)
                    }
                }
            }

            previewEntry?.let { entry ->
                HoldPreviewOverlay(entry = entry)
            }

            if (inSelection) {
                val files = remember(selected) { selected.map(::File) }
                SelectionTopBar(count = selected.size, onClose = { endSelection() }, insets = false, modifier = Modifier.align(Alignment.TopCenter)) {
                    FileSelectionActions(
                        files = files,
                        onDone = { endSelection() },
                        onSelectAll = { selected = items.mapTo(HashSet()) { it.file.absolutePath } }
                    )
                }
            } else NestTopBar(
                state = bar,
                title = root.name,
                subtitle = when {
                    scanning -> "Scanning… ${items.size} found"
                    refreshing -> "${items.size} items · rescanning…"
                    else -> "${items.size} items · all subfolders"
                },
                onBack = onBack,
                listMode = listMode,
                onToggleViewMode = onToggleViewMode,
                recursive = RecursiveAction(
                    active = true,
                    busy = scanning,
                    description = "Recursive view is on. Tap to rescan this folder and all subfolders",
                    onClick = {
                        GalleryCache.invalidate(exploreKey)
                        rescanTrigger++
                    }
                ),
                searchContent = { SearchPill("Search in ${root.name}") { onSearch(root) } },
                headerActions = {
                    // Both screens get a snapshot of the list: opened mid-listing they were stuck at "0 photos" (or a
                    // partial count) with nothing to scan, so they wait for the listing to finish.
                    IconButton(onClick = { onOpenFaces(root, items.toList()) }, enabled = !scanning, modifier = Modifier.size(44.dp)) {
                        Icon(Icons.Default.Face, contentDescription = "Faces in this folder")
                    }
                    if (onOpenNsfw != null) {
                        IconButton(onClick = { onOpenNsfw(root, items.toList()) }, enabled = !scanning, modifier = Modifier.size(44.dp)) {
                            Icon(Icons.Default.Shield, contentDescription = "NSFW scan and filters for this folder")
                        }
                    }
                },
                menu = listOf(
                    MenuAction("Select", Icons.Default.CheckCircle, enabled = items.isNotEmpty()) { selecting = true },
                    MenuAction("Rescan all subfolders", Icons.Default.Refresh, enabled = !scanning) {
                        GalleryCache.invalidate(exploreKey)
                        rescanTrigger++
                    }
                ),
                modifier = Modifier.align(Alignment.TopCenter).alpha(if (previewEntry == null) 1f else 0f)
            )
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ExploreImageRow(entry: DocEntry, root: DocEntry, showNames: Boolean, selected: Boolean?, onClick: () -> Unit, onLongClick: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .combinedClickable(onClick = onClick, onLongClick = onLongClick).onRightClick { onLongClick() }
            .padding(bottom = 12.dp)
    ) {
        Box(Modifier.fillMaxWidth()) {
            AsyncImage(
                model = rememberThumbModel(entry),
                contentDescription = entry.name,
                contentScale = ContentScale.FillWidth,
                modifier = Modifier.fillMaxWidth()
            )
            if (entry.isVideo) {
                Icon(
                    Icons.Filled.PlayCircle,
                    contentDescription = "Video",
                    tint = Color.White,
                    modifier = Modifier.align(Alignment.Center).size(56.dp)
                )
            }
            if (selected != null) {
                if (selected) Box(Modifier.matchParentSize().background(MaterialTheme.colorScheme.primary.copy(alpha = 0.3f)))
                SelectMark(selected, onDark = true, modifier = Modifier.align(Alignment.TopEnd).padding(10.dp))
            } else PickMark(entry, Alignment.TopEnd, 10.dp)
        }
        if (showNames) {
            val relDir = remember(entry.file.absolutePath) { relativeDirOf(entry.file, root.file) }
            Column(Modifier.padding(horizontal = 12.dp, vertical = 6.dp)) {
                Text(
                    entry.name,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                if (relDir.isNotEmpty()) {
                    Text(
                        relDir,
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.7f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    }
}
