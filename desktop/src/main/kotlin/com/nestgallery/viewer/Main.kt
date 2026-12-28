package com.nestgallery.viewer

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerButton
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.onPointerEvent
import androidx.compose.ui.platform.Configuration
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.WindowPlacement
import androidx.compose.ui.window.WindowState
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import com.nestgallery.viewer.data.DocEntry
import com.nestgallery.viewer.data.FileOps
import com.nestgallery.viewer.data.GalleryCache
import com.nestgallery.viewer.data.MediaLibrary
import com.nestgallery.viewer.data.NavKey
import com.nestgallery.viewer.data.UiPrefs
import com.nestgallery.viewer.data.VlcEngine
import com.nestgallery.viewer.data.face.FaceScannerManager
import com.nestgallery.viewer.data.face.ScanStatus
import com.nestgallery.viewer.data.nsfw.NsfwScannerManager
import com.nestgallery.viewer.data.rpa.RpaFs
import com.nestgallery.viewer.data.storageRootEntry
import com.nestgallery.viewer.platform.AppDirs
import com.nestgallery.viewer.platform.BackStack
import com.nestgallery.viewer.platform.FaceServer
import com.nestgallery.viewer.platform.FullScreen
import com.nestgallery.viewer.platform.JsonPrefs
import com.nestgallery.viewer.platform.KeepAwake
import com.nestgallery.viewer.platform.MainWindow
import com.nestgallery.viewer.platform.Mount
import com.nestgallery.viewer.platform.NavKeys
import com.nestgallery.viewer.platform.Toasts
import com.nestgallery.viewer.ui.AboutScreen
import com.nestgallery.viewer.ui.AppMenuState
import com.nestgallery.viewer.ui.ExploreScreen
import com.nestgallery.viewer.ui.GalleryScreen
import com.nestgallery.viewer.ui.ImageViewerScreen
import com.nestgallery.viewer.ui.LocalAppMenu
import com.nestgallery.viewer.ui.ScrollKeys
import com.nestgallery.viewer.ui.SearchScreen
import com.nestgallery.viewer.ui.SettingsScreen
import com.nestgallery.viewer.ui.desktop.FaceGate
import com.nestgallery.viewer.ui.desktop.RailItem
import com.nestgallery.viewer.ui.desktop.SideRail
import com.nestgallery.viewer.ui.desktop.WelcomeScreen
import com.nestgallery.viewer.ui.desktop.MountsScreen
import com.nestgallery.viewer.ui.face.FolderFaceScreen
import com.nestgallery.viewer.ui.face.PersonDetailScreen
import com.nestgallery.viewer.ui.files.FileOpsHost
import com.nestgallery.viewer.ui.gallery.AlbumScreen
import com.nestgallery.viewer.ui.gallery.GalleryActions
import com.nestgallery.viewer.ui.gallery.GalleryHomeScreen
import com.nestgallery.viewer.ui.gallery.GalleryTab
import com.nestgallery.viewer.ui.gallery.albumScrollKey
import com.nestgallery.viewer.ui.nsfw.FolderNsfwScreen
import com.nestgallery.viewer.ui.theme.NestGalleryTheme
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch
import java.io.File
import kotlin.system.exitProcess

/** Which screen shows; the phone's MainActivity has the same list. */
private sealed class Screen {
    data object Browser : Screen()
    data class Explore(val root: DocEntry) : Screen()
    data class Search(val root: DocEntry, val returnTo: Screen) : Screen()
    data class Viewer(val images: List<DocEntry>, val startIndex: Int, val returnTo: Screen) : Screen()
    data class FolderFaces(val root: DocEntry, val files: List<DocEntry>, val returnTo: Screen) : Screen()
    data class PersonDetail(val personId: Long, val folderPath: String?, val returnTo: Screen) : Screen()
    data class FolderNsfw(val root: DocEntry, val files: List<DocEntry>, val returnTo: Screen) : Screen()
    data class Settings(val returnTo: Screen) : Screen()
    data class About(val returnTo: Screen) : Screen()
    data object Library : Screen()
    data class Album(val albumId: String, val returnTo: Screen) : Screen()
}

/** Set by the running app so Ctrl+F and F5 reach the screen that shows. */
private object Commands { var search: () -> Unit = {}; var refresh: () -> Unit = {} }

private fun onKey(e: KeyEvent): Boolean {
    if (e.type != KeyEventType.KeyDown) return false
    val ctrl = e.isCtrlPressed
    return when (e.key) {
        Key.Escape -> if (FullScreen.on.value) { FullScreen.on.value = false; true } else BackStack.back()
        Key.Backspace, Key.Back -> BackStack.back()
        Key.F11, Key.F -> when {
            ctrl && e.key == Key.F -> { Commands.search(); true }
            else -> { FullScreen.toggle(); true }
        }
        Key.F5 -> { Commands.refresh(); true }
        Key.DirectionLeft -> if (e.isAltPressed) BackStack.back() else if (ctrl) NavKeys.send(NavKey.SEEK_BACK) else NavKeys.send(NavKey.PREVIOUS)
        Key.DirectionRight -> if (ctrl) NavKeys.send(NavKey.SEEK_FORWARD) else NavKeys.send(NavKey.NEXT)
        Key.J -> NavKeys.send(NavKey.SEEK_BACK)
        Key.L -> NavKeys.send(NavKey.SEEK_FORWARD)
        Key.PageUp -> NavKeys.send(NavKey.PREVIOUS)
        Key.PageDown -> NavKeys.send(NavKey.NEXT)
        Key.MoveHome -> NavKeys.send(NavKey.FIRST)
        Key.MoveEnd -> NavKeys.send(NavKey.LAST)
        Key.DirectionUp -> NavKeys.send(NavKey.VOLUME_UP)
        Key.DirectionDown -> NavKeys.send(NavKey.VOLUME_DOWN)
        Key.M -> NavKeys.send(NavKey.MUTE)
        Key.Spacebar, Key.K -> NavKeys.send(NavKey.PLAY_PAUSE, NavKey.NEXT)
        Key.Plus, Key.Equals, Key.NumPadAdd -> NavKeys.send(NavKey.ZOOM_IN)
        Key.Minus, Key.NumPadSubtract -> NavKeys.send(NavKey.ZOOM_OUT)
        Key.Zero, Key.NumPad0 -> NavKeys.send(NavKey.ZOOM_RESET)
        Key.I -> NavKeys.send(NavKey.INFO)
        else -> false
    }
}

@OptIn(ExperimentalComposeUiApi::class)
fun main(args: Array<String>) {
    // native libraries (SQLite, ONNX Runtime, JNA) unpack here instead of into Windows' temp folder
    val native = File(AppDirs.cache, "native")
    val lock = java.io.RandomAccessFile(File(AppDirs.home, "running.lock"), "rw").channel.tryLock()
    if (lock == null) {
        javax.swing.JOptionPane.showMessageDialog(null, "NestGallery is already running.", "NestGallery", javax.swing.JOptionPane.INFORMATION_MESSAGE)
        exitProcess(0)
    }
    native.deleteRecursively(); native.mkdirs()
    for (p in listOf("java.io.tmpdir", "jna.tmpdir", "org.sqlite.tmpdir")) System.setProperty(p, native.path)
    if (args.contentEquals(arrayOf("--self-test"))) exitProcess(SelfTest.run())
    Thread.setDefaultUncaughtExceptionHandler { t, e -> println("Uncaught in ${t.name}"); e.printStackTrace() }
    VlcEngine.warmUp(Context.app)
    RpaFs.init(Context.app)
    RpaFs.enabled = UiPrefs.getInstance(Context.app).openArchives
    Runtime.getRuntime().addShutdownHook(Thread { FaceServer.stop() })

    application {
        val win = remember { JsonPrefs.get("window") }
        // never larger than the screen without the taskbar
        val screen = remember { java.awt.GraphicsEnvironment.getLocalGraphicsEnvironment().maximumWindowBounds }
        val state = rememberWindowState(
            placement = if (win.getBoolean("max", false)) WindowPlacement.Maximized else WindowPlacement.Floating,
            size = DpSize(win.getInt("w", 1360).coerceIn(700, 6000).coerceAtMost(maxOf(screen.width, 700)).dp, win.getInt("h", 820).coerceIn(480, 4000).coerceAtMost(maxOf(screen.height, 480)).dp),
            position = androidx.compose.ui.window.WindowPosition(Alignment.Center)
        )
        val full by FullScreen.on.collectAsState()
        var before by remember { mutableStateOf(state.placement) }
        LaunchedEffect(full) {
            if (full) { before = state.placement; state.placement = WindowPlacement.Fullscreen }
            else if (state.placement == WindowPlacement.Fullscreen) state.placement = before
        }
        Window(
            onCloseRequest = { saveWindow(win, state); FaceServer.stop(); exitApplication() },
            state = state, title = "NestGallery", icon = painterResource("icon.png"), onKeyEvent = ::onKey
        ) {
            LaunchedEffect(Unit) { MainWindow.frame = window; window.minimumSize = java.awt.Dimension(700, 480) }
            NestGalleryTheme {
                Surface(
                    color = MaterialTheme.colorScheme.background,
                    modifier = Modifier.fillMaxSize().onPointerEvent(PointerEventType.Press) { if (it.button == PointerButton.Back) BackStack.back() }
                ) {
                    Box(Modifier.fillMaxSize()) {
                        val mounted by Mount.folders.collectAsState()
                        if (mounted.isEmpty()) WelcomeScreen() else NestGalleryApp()
                        ToastHost(Modifier.align(Alignment.BottomCenter))
                    }
                }
            }
        }
    }
    exitProcess(0)
}

private fun saveWindow(p: JsonPrefs, s: WindowState) {
    val e = p.edit().putBoolean("max", s.placement == WindowPlacement.Maximized)
    if (s.placement == WindowPlacement.Floating) e.putInt("w", s.size.width.value.toInt()).putInt("h", s.size.height.value.toInt())
    e.apply()
}

@Composable
private fun ToastHost(modifier: Modifier) {
    var message by remember { mutableStateOf<Toasts.Message?>(null) }
    LaunchedEffect(Unit) {
        Toasts.flow.collectLatest { message = it; delay(if (it.long) 5000 else 2500); message = null }
    }
    message?.let {
        Surface(modifier.padding(32.dp), color = Color(0xFF2B323B), shape = MaterialTheme.shapes.large, shadowElevation = 8.dp) {
            Text(it.text, Modifier.padding(horizontal = 20.dp, vertical = 12.dp), style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable
private fun NestGalleryApp() {
    val context = Context.app
    val scope = rememberCoroutineScope()
    val uiPrefs = remember { UiPrefs.getInstance(context) }
    val library = remember { MediaLibrary.getInstance(context) }
    val faces = remember { FaceScannerManager.getInstance(context) }
    val nsfw = remember { NsfwScannerManager.getInstance(context) }
    val nsfwEnabled by uiPrefs.nsfwEnabled.collectAsState()
    var pathStack by remember { mutableStateOf(listOf(storageRootEntry())) }
    var screen by remember { mutableStateOf(if (uiPrefs.galleryMode) Screen.Library else Screen.Browser as Screen) }
    var galleryTab by remember { mutableStateOf(GalleryTab.ALBUMS) }
    var galleryColumns by remember { mutableStateOf(uiPrefs.galleryColumns) }
    var galleryMode by remember { mutableStateOf(uiPrefs.galleryMode) }
    var hideHidden by remember { mutableStateOf(uiPrefs.hideHidden) }
    var listMode by remember { mutableStateOf(uiPrefs.listMode) }
    var personListMode by remember { mutableStateOf(false) }
    var showNames by remember { mutableStateOf(uiPrefs.showNames) }
    var showAllFiles by remember { mutableStateOf(uiPrefs.showAllFiles) }
    var openArchives by remember { mutableStateOf(uiPrefs.openArchives) }
    val full by FullScreen.on.collectAsState()

    val mounted by Mount.folders.collectAsState()
    LaunchedEffect(mounted) {
        library.start()
        // leave what belongs to a folder that was unmounted
        if (pathStack.size > 1 && pathStack[1].file !in mounted) pathStack = listOf(storageRootEntry())
        (screen as? Screen.Settings)?.let { s ->
            if (s.returnTo !is Screen.Library && s.returnTo !is Screen.Browser) screen = Screen.Settings(if (galleryMode) Screen.Library else Screen.Browser)
        }
    }
    LaunchedEffect(Unit) {
        val scanning = { faces.status.value.let { it !is ScanStatus.Idle && it !is ScanStatus.Completed } }
        FaceServer.busy = scanning
        combine(faces.status, nsfw.status) { _, n -> scanning() || n.activeFolder != null }.collectLatest { KeepAwake.set("scan", it, display = false) }
    }

    fun setColumns(n: Int) { galleryColumns = n; uiPrefs.galleryColumns = n }
    fun toggleListMode() { listMode = !listMode; uiPrefs.listMode = listMode }
    fun showGallery(tab: GalleryTab) { galleryTab = tab; galleryMode = true; uiPrefs.galleryMode = true; screen = Screen.Library }
    fun showExplorer() { galleryMode = false; uiPrefs.galleryMode = false; screen = Screen.Browser }
    fun openImage(images: List<DocEntry>, index: Int, from: Screen) { if (index in images.indices) screen = Screen.Viewer(images, index, from) }
    fun openFaces(root: DocEntry, files: List<DocEntry>, from: Screen) {
        GalleryCache.forgetScrolls(ScrollKeys.faces(root.file.absolutePath)); screen = Screen.FolderFaces(root, files, from)
    }
    fun openNsfw(root: DocEntry, files: List<DocEntry>, from: Screen) {
        GalleryCache.forgetScrolls(ScrollKeys.nsfw(root.file.absolutePath)); screen = Screen.FolderNsfw(root, files, from)
    }
    /** Everything in the mounted folders, once the library has been read. */
    fun withAllPhotos(open: (DocEntry, List<DocEntry>) -> Unit) {
        val photos = library.items.value?.filter { !it.entry.isVideo }?.map { it.entry }
        if (photos == null) Toasts.show("Still reading the folders, one moment…", false)
        else open(storageRootEntry().copy(name = "All photos"), photos)
    }

    Commands.refresh = { FileOps.getInstance(context).refresh(); scope.launch { library.refresh(); Toasts.show("Refreshed", false) } }
    Commands.search = {
        when (val s = screen) {
            is Screen.Browser -> screen = Screen.Search(pathStack.last(), s)
            is Screen.Explore -> screen = Screen.Search(s.root, s)
            is Screen.Library, is Screen.Album -> screen = Screen.Search(storageRootEntry(), s)
            else -> {}
        }
    }

    val appMenu = AppMenuState(
        galleryMode = galleryMode,
        onSwitchView = { if (galleryMode) showExplorer() else showGallery(galleryTab) },
        hideHidden = hideHidden, onToggleHidden = { hideHidden = !hideHidden; uiPrefs.hideHidden = hideHidden },
        showNames = showNames, onToggleNames = { showNames = !showNames; uiPrefs.showNames = showNames },
        showAllFiles = showAllFiles, onToggleAllFiles = { showAllFiles = !showAllFiles; uiPrefs.showAllFiles = showAllFiles },
        openArchives = openArchives,
        onToggleArchives = {
            openArchives = !openArchives; uiPrefs.openArchives = openArchives; RpaFs.enabled = openArchives
            GalleryCache.clearListings()
            if (!openArchives) {
                val inside = { e: DocEntry -> FileOps.insideArchive(e.file) }
                if (pathStack.any(inside)) pathStack = pathStack.takeWhile { !inside(it) }.ifEmpty { listOf(storageRootEntry()) }
                (screen as? Screen.Explore)?.let { if (inside(it.root)) screen = Screen.Browser }
            }
        },
        onOpenSettings = { if (screen !is Screen.Settings) screen = Screen.Settings(screen) },
        onOpenAbout = { if (screen !is Screen.About) screen = Screen.About(screen) }
    )

    when (val s = screen) {
        is Screen.Browser -> BackHandler(enabled = pathStack.size > 1) { pathStack = pathStack.dropLast(1) }
        is Screen.Explore -> BackHandler { screen = Screen.Browser }
        is Screen.Album -> BackHandler { screen = s.returnTo }
        is Screen.Search -> BackHandler { screen = s.returnTo }
        is Screen.FolderFaces -> BackHandler { screen = s.returnTo }
        is Screen.PersonDetail -> BackHandler { screen = s.returnTo }
        is Screen.Viewer -> BackHandler { screen = s.returnTo }
        is Screen.About -> BackHandler { screen = s.returnTo }
        else -> {}
    }

    Row(Modifier.fillMaxSize()) {
        if (screen !is Screen.Viewer && !full) {
            val at = generateSequence(screen) { s ->
                when (s) {
                    is Screen.PersonDetail -> s.returnTo; is Screen.Search -> s.returnTo; is Screen.Album -> s.returnTo
                    is Screen.About -> s.returnTo; else -> null
                }
            }.last()
            SideRail(
                selected = when (at) {
                    is Screen.Library -> if (galleryTab == GalleryTab.PHOTOS) RailItem.PHOTOS else RailItem.ALBUMS
                    is Screen.FolderFaces -> RailItem.PEOPLE
                    is Screen.FolderNsfw -> RailItem.NSFW
                    is Screen.Settings -> RailItem.SETTINGS
                    else -> RailItem.FOLDERS
                },
                showNsfw = nsfwEnabled,
                onSelect = { item ->
                    when (item) {
                        RailItem.ALBUMS -> showGallery(GalleryTab.ALBUMS)
                        RailItem.PHOTOS -> showGallery(GalleryTab.PHOTOS)
                        RailItem.FOLDERS -> { if (screen is Screen.Browser) pathStack = listOf(storageRootEntry()); showExplorer() }
                        RailItem.PEOPLE -> withAllPhotos { root, files -> openFaces(root, files, if (galleryMode) Screen.Library else Screen.Browser) }
                        RailItem.NSFW -> withAllPhotos { root, files -> openNsfw(root, files, if (galleryMode) Screen.Library else Screen.Browser) }
                        RailItem.SETTINGS -> if (screen !is Screen.Settings) screen = Screen.Settings(screen)
                    }
                },
                onFolders = { pathStack = listOf(storageRootEntry()); showExplorer() }
            )
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxHeight().background(MaterialTheme.colorScheme.background)) {
            val config = Configuration(maxWidth.value.toInt(), maxHeight.value.toInt())
            CompositionLocalProvider(LocalAppMenu provides appMenu, LocalConfiguration provides config) {
                Crossfade(screen, label = "screen") { s ->
                    when (s) {
                        is Screen.Browser -> if (pathStack.size == 1) MountsScreen(
                            library = library,
                            onOpen = { dir -> pathStack = pathStack + DocEntry(dir, Mount.label(dir), true, 0L, false) },
                            onExploreAll = { screen = Screen.Explore(storageRootEntry()) },
                            onSearch = { screen = Screen.Search(storageRootEntry(), s) }
                        ) else GalleryScreen(
                            pathStack = pathStack, hideHidden = hideHidden, showAllFiles = showAllFiles, openArchives = openArchives,
                            listMode = listMode, showNames = showNames,
                            onToggleViewMode = { toggleListMode() },
                            onOpenFolder = { pathStack = pathStack + it },
                            onBreadcrumbClick = { pathStack = pathStack.subList(0, it + 1) },
                            onGoHome = { pathStack = listOf(storageRootEntry()) },
                            onOpenImage = { images, i -> openImage(images, i, s) },
                            onExploreFolder = { screen = Screen.Explore(it) },
                            onSearch = { screen = Screen.Search(it, s) },
                            onBack = { if (pathStack.size > 1) pathStack = pathStack.dropLast(1) },
                            canGoBack = pathStack.size > 1,
                            onRenamedCurrent = { dir -> pathStack = pathStack.dropLast(1) + DocEntry(dir, dir.name, true, 0L, false) }
                        )
                        is Screen.Explore -> ExploreScreen(
                            root = s.root, hideHidden = hideHidden, showNames = showNames, listMode = listMode,
                            onToggleViewMode = { toggleListMode() },
                            onOpenImage = { images, i -> openImage(images, i, s) },
                            onSearch = { screen = Screen.Search(it, s) },
                            onOpenFaces = { root, files -> openFaces(root, files, s) },
                            onOpenNsfw = if (!nsfwEnabled) null else { root, files -> openNsfw(root, files, s) },
                            onBack = { screen = Screen.Browser }
                        )
                        is Screen.Search -> SearchScreen(
                            root = s.root, hideHidden = hideHidden, showNames = showNames, listMode = listMode,
                            onToggleViewMode = { toggleListMode() },
                            onOpenImage = { images, i -> openImage(images, i, s) },
                            onBack = { screen = s.returnTo }
                        )
                        is Screen.Viewer -> ImageViewerScreen(images = s.images, startIndex = s.startIndex, onDismiss = { screen = s.returnTo })
                        is Screen.FolderFaces -> FaceGate(onBack = { screen = s.returnTo }) {
                            FolderFaceScreen(
                                root = s.root, files = s.files, onBack = { screen = s.returnTo },
                                onOpenPerson = { id ->
                                    GalleryCache.forgetScrolls(ScrollKeys.person(id, s.root.file.absolutePath))
                                    screen = Screen.PersonDetail(id, s.root.file.absolutePath, s)
                                },
                                onOpenImage = { images, i -> openImage(images, i, s) }
                            )
                        }
                        is Screen.FolderNsfw -> FolderNsfwScreen(
                            root = s.root, files = s.files, onBack = { screen = s.returnTo },
                            onOpenImage = { images, i -> openImage(images, i, s) },
                            onOpenSettings = { screen = Screen.Settings(s) }
                        )
                        is Screen.PersonDetail -> PersonDetailScreen(
                            personId = s.personId, folderPath = s.folderPath, listMode = personListMode,
                            onToggleViewMode = { personListMode = !personListMode },
                            onBack = { screen = s.returnTo },
                            onOpenImage = { images, i -> openImage(images, i, s) }
                        )
                        is Screen.About -> AboutScreen(onBack = { screen = s.returnTo })
                        is Screen.Settings -> SettingsScreen(onBack = {
                            val back = s.returnTo
                            screen = if (back is Screen.FolderNsfw && !uiPrefs.nsfwEnabled.value) back.returnTo else back
                        })
                        is Screen.Library, is Screen.Album -> {
                            val actions = GalleryActions(
                                onOpenImage = { images, i -> openImage(images, i, s) },
                                onSearch = { screen = Screen.Search(storageRootEntry(), s) },
                                onOpenFaces = { root, files -> openFaces(root, files, s) },
                                onOpenNsfw = if (!nsfwEnabled) null else { root, files -> openNsfw(root, files, s) }
                            )
                            if (s is Screen.Album) AlbumScreen(
                                albumId = s.albumId, columns = galleryColumns, onColumnsChange = { setColumns(it) },
                                onBack = { screen = s.returnTo }, actions = actions
                            ) else GalleryHomeScreen(
                                tab = galleryTab, onTabChange = { galleryTab = it }, columns = galleryColumns, onColumnsChange = { setColumns(it) },
                                onOpenAlbum = { id -> GalleryCache.forgetScrolls(albumScrollKey(id)); screen = Screen.Album(id, s) },
                                actions = actions
                            )
                        }
                    }
                }
            }
            FileOpsHost()
        }
    }
}
