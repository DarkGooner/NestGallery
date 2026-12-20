package com.nestgallery.viewer

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import coil.Coil
import coil.ImageLoader
import coil.decode.GifDecoder
import coil.decode.ImageDecoderDecoder
import coil.decode.VideoFrameDecoder
import android.graphics.Bitmap
import java.io.File
import com.nestgallery.viewer.data.DocEntry
import com.nestgallery.viewer.data.GalleryCache
import com.nestgallery.viewer.ui.ScrollKeys
import com.nestgallery.viewer.data.storageRootEntry
import com.nestgallery.viewer.ui.ExploreScreen
import com.nestgallery.viewer.ui.GalleryScreen
import com.nestgallery.viewer.ui.ImageViewerScreen
import com.nestgallery.viewer.ui.SearchScreen
import com.nestgallery.viewer.ui.SettingsScreen
import com.nestgallery.viewer.ui.nsfw.FolderNsfwScreen
import com.nestgallery.viewer.ui.face.FolderFaceScreen
import com.nestgallery.viewer.ui.face.PersonDetailScreen
import com.nestgallery.viewer.ui.theme.NestGalleryTheme
import com.nestgallery.viewer.ui.AppMenuState
import com.nestgallery.viewer.ui.LocalAppMenu
import com.nestgallery.viewer.ui.files.FileOpsHost
import com.nestgallery.viewer.ui.hostActivity
import com.nestgallery.viewer.ui.returnPicked
import com.nestgallery.viewer.data.UiPrefs
import com.nestgallery.viewer.ui.gallery.AlbumScreen
import com.nestgallery.viewer.ui.gallery.GalleryActions
import com.nestgallery.viewer.ui.gallery.GalleryHomeScreen
import com.nestgallery.viewer.ui.gallery.GalleryTab
import com.nestgallery.viewer.ui.gallery.albumScrollKey
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.background
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.rememberScrollState

private sealed class Screen {
    data object NeedsPermission : Screen()
    data object Browser : Screen()
    data class Explore(val root: DocEntry) : Screen()
    data class Search(val root: DocEntry, val returnTo: Screen) : Screen()
    data class Viewer(val images: List<DocEntry>, val startIndex: Int, val returnTo: Screen) : Screen()
    data class FolderFaces(val root: DocEntry, val files: List<DocEntry>, val returnTo: Screen) : Screen()
    data class PersonDetail(val personId: Long, val folderPath: String? = null, val returnTo: Screen) : Screen()
    data class FolderNsfw(val root: DocEntry, val files: List<DocEntry>, val returnTo: Screen) : Screen()
    data class Settings(val returnTo: Screen) : Screen()
    data class About(val returnTo: Screen) : Screen()
    /** The gallery view: Photos / Albums tabs (the tab itself is kept outside, so switching it doesn't crossfade). */
    data object Library : Screen()
    data class Album(val albumId: String, val returnTo: Screen) : Screen()
}

private fun hasStorageAccess(): Boolean {
    return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        Environment.isExternalStorageManager()
    } else {
        true // checked via runtime permission instead, see hasLegacyReadPermission
    }
}

private fun hasLegacyReadPermission(context: android.content.Context): Boolean {
    return ContextCompat.checkSelfPermission(
        context,
        Manifest.permission.READ_EXTERNAL_STORAGE
    ) == PackageManager.PERMISSION_GRANTED
}

private fun hasAccess(context: android.content.Context): Boolean {
    return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        hasStorageAccess()
    } else {
        hasLegacyReadPermission(context)
    }
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        // GIF/video-frame decoding is used only for lightweight gallery
        // background previews. Actual video playback and timeline preview
        // seeking are handled by LibVLC.
        Coil.setImageLoader(
            ImageLoader.Builder(applicationContext)
                .components {
                    // Android 9+: AnimatedImageDrawable decodes frames off the main thread at the sampled size;
                    // GifDecoder (android.graphics.Movie) keeps full-size frames and draws them on the main thread
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) add(ImageDecoderDecoder.Factory())
                    else add(GifDecoder.Factory())
                    add(VideoFrameDecoder.Factory())
                    // the gallery view's grid thumbnails: MediaStore's cached ones instead of decoding originals
                    add(com.nestgallery.viewer.data.MediaThumbKeyer())
                    add(com.nestgallery.viewer.data.MediaThumbFetcher.Factory())
                    // photos / videos inside Ren'Py archives: extracted to the cache the first time they are drawn
                    add(com.nestgallery.viewer.data.rpa.RpaFetcher.Factory())
                }
                .build()
        )

        // builds VLC's font cache in the background so the first video preview doesn't wait ~20 s for it
        com.nestgallery.viewer.data.VlcEngine.warmUp(applicationContext)
        com.nestgallery.viewer.data.rpa.RpaFs.init(applicationContext)
        com.nestgallery.viewer.data.rpa.RpaFs.enabled = UiPrefs.getInstance(applicationContext).openArchives

        // opened by another app to pick photos / videos (ACTION_GET_CONTENT / ACTION_PICK), see PickMode.kt
        val pick = com.nestgallery.viewer.ui.PickRequest.from(intent)

        setContent {
            NestGalleryTheme {
                CompositionLocalProvider(com.nestgallery.viewer.ui.LocalPick provides pick) {
                    NestGalleryApp()
                }
            }
        }
    }

    // Coil trims its own memory cache; these are the app's own caches.
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        com.nestgallery.viewer.ui.gallery.ThumbnailCache.trim(level)
        com.nestgallery.viewer.data.GalleryCache.trim(level)
    }
}

@Composable
private fun NestGalleryApp() {
    val context = LocalContext.current

    val uiPrefs = remember { UiPrefs.getInstance(context) }
    val nsfwEnabled by uiPrefs.nsfwEnabled.collectAsState()
    var granted by remember { mutableStateOf(hasAccess(context)) }
    var pathStack by remember {
        mutableStateOf(if (granted) listOf(storageRootEntry()) else emptyList())
    }
    fun home(): Screen = if (uiPrefs.galleryMode) Screen.Library else Screen.Browser
    var screen by remember {
        mutableStateOf(if (granted) home() else Screen.NeedsPermission)
    }
    var galleryTab by remember { mutableStateOf(GalleryTab.ALBUMS) }
    var galleryColumns by remember { mutableStateOf(uiPrefs.galleryColumns) }
    fun setGalleryColumns(n: Int) { galleryColumns = n; uiPrefs.galleryColumns = n }
    fun switchToGallery() { uiPrefs.galleryMode = true; screen = Screen.Library }
    fun switchToExplorer() { uiPrefs.galleryMode = false; screen = Screen.Browser }
    var hideHidden by remember { mutableStateOf(uiPrefs.hideHidden) }
    var listMode by remember { mutableStateOf(uiPrefs.listMode) }
    var personListMode by remember { mutableStateOf(false) } // a person's photos: grid by default, own toggle
    var showNames by remember { mutableStateOf(uiPrefs.showNames) }
    var showAllFiles by remember { mutableStateOf(uiPrefs.showAllFiles) }
    var openArchives by remember { mutableStateOf(uiPrefs.openArchives) }
    fun toggleListMode() { listMode = !listMode; uiPrefs.listMode = listMode }
    var galleryMode by remember { mutableStateOf(uiPrefs.galleryMode) }

    // The app-wide entries of every screen's three-dot menu (AppOverflowMenu): identical everywhere.
    val appMenu = AppMenuState(
        galleryMode = galleryMode,
        onSwitchView = { if (galleryMode) switchToExplorer() else switchToGallery(); galleryMode = uiPrefs.galleryMode },
        hideHidden = hideHidden,
        onToggleHidden = { hideHidden = !hideHidden; uiPrefs.hideHidden = hideHidden },
        showNames = showNames,
        onToggleNames = { showNames = !showNames; uiPrefs.showNames = showNames },
        showAllFiles = showAllFiles,
        onToggleAllFiles = { showAllFiles = !showAllFiles; uiPrefs.showAllFiles = showAllFiles },
        openArchives = openArchives,
        onToggleArchives = {
            openArchives = !openArchives
            uiPrefs.openArchives = openArchives
            com.nestgallery.viewer.data.rpa.RpaFs.enabled = openArchives
            GalleryCache.clearListings()            // listings made with the other setting
            if (!openArchives) {
                // switched off while browsing inside an archive: back to the folder that holds it
                val inside = { e: DocEntry -> com.nestgallery.viewer.data.FileOps.insideArchive(e.file) }
                if (pathStack.any(inside)) pathStack = pathStack.takeWhile { !inside(it) }.ifEmpty { listOf(storageRootEntry()) }
                (screen as? Screen.Explore)?.let { if (inside(it.root)) screen = Screen.Browser }
            }
        },
        onOpenSettings = { if (screen !is Screen.Settings) screen = Screen.Settings(returnTo = screen) },
        onOpenAbout = { if (screen !is Screen.About) screen = Screen.About(returnTo = screen) }
    )

    // Picking for another app: a single pick returns the tapped photo at once; several are chosen in the viewer.
    val pick = com.nestgallery.viewer.ui.LocalPick.current
    fun openImage(images: List<DocEntry>, index: Int, from: Screen) {
        val entry = images.getOrNull(index) ?: return
        if (pick != null && !pick.multiple && pick.accepts(entry)) {
            context.hostActivity()?.returnPicked(listOf(entry.file))
            return
        }
        screen = Screen.Viewer(images, index, returnTo = from)
    }

    fun onAccessGranted() {
        granted = true
        pathStack = listOf(storageRootEntry())
        screen = home()
    }

    val allFilesLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) {
        if (hasAccess(context)) onAccessGranted()
    }

    val legacyPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { isGranted ->
        if (isGranted) onAccessGranted()
    }

    fun requestAccess() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val intent = Intent(
                Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                Uri.parse("package:${context.packageName}")
            )
            allFilesLauncher.launch(intent)
        } else {
            legacyPermissionLauncher.launch(Manifest.permission.READ_EXTERNAL_STORAGE)
        }
    }

    if (screen is Screen.Browser) {
        BackHandler(enabled = pathStack.size > 1) {
            pathStack = pathStack.dropLast(1)
        }
    }
    if (screen is Screen.Explore) {
        BackHandler {
            screen = Screen.Browser
        }
    }
    val albumScreen = screen as? Screen.Album
    if (albumScreen != null) {
        BackHandler {
            screen = albumScreen.returnTo
        }
    }
    val searchScreen = screen as? Screen.Search
    if (searchScreen != null) {
        BackHandler {
            screen = searchScreen.returnTo
        }
    }
    val folderFacesScreen = screen as? Screen.FolderFaces
    if (folderFacesScreen != null) {
        BackHandler {
            screen = folderFacesScreen.returnTo
        }
    }
    val personDetailScreen = screen as? Screen.PersonDetail
    if (personDetailScreen != null) {
        BackHandler {
            screen = personDetailScreen.returnTo
        }
    }
    // Without this, system Back in the photo viewer fell through to the activity and closed the app.
    val viewerScreen = screen as? Screen.Viewer
    if (viewerScreen != null) {
        BackHandler {
            screen = viewerScreen.returnTo
        }
    }

    // picking for another app: a bar under every screen but the viewer (which has its own) says what to do
    val pickBar = pick != null && screen !is Screen.Viewer && screen !is Screen.NeedsPermission
    Column(Modifier.fillMaxSize()) {
    Box(Modifier.weight(1f).then(if (pickBar) Modifier.consumeWindowInsets(WindowInsets.navigationBars) else Modifier)) {
    CompositionLocalProvider(LocalAppMenu provides appMenu) {
    Crossfade(targetState = screen, label = "screen") { s ->
        when (s) {
            is Screen.NeedsPermission -> PermissionPrompt(onGrant = { requestAccess() })
            is Screen.Browser -> {
                if (pathStack.isEmpty()) return@Crossfade
                GalleryScreen(
                    pathStack = pathStack,
                    hideHidden = hideHidden,
                    showAllFiles = showAllFiles,
                    openArchives = openArchives,
                    listMode = listMode,
                    showNames = showNames,
                    onToggleViewMode = { toggleListMode() },
                    onOpenFolder = { folder -> pathStack = pathStack + folder },
                    onBreadcrumbClick = { index -> pathStack = pathStack.subList(0, index + 1) },
                    onGoHome = { pathStack = listOf(storageRootEntry()) },
                    onOpenImage = { images, index -> openImage(images, index, s) },
                    onExploreFolder = { folder -> screen = Screen.Explore(folder) },
                    onSearch = { folder -> screen = Screen.Search(root = folder, returnTo = s) },
                    onBack = { if (pathStack.size > 1) pathStack = pathStack.dropLast(1) },
                    canGoBack = pathStack.size > 1,
                    onRenamedCurrent = { dir -> pathStack = pathStack.dropLast(1) + DocEntry(dir, dir.name, true, 0L, false) }
                )
            }
            is Screen.Explore -> {
                ExploreScreen(
                    root = s.root,
                    hideHidden = hideHidden,
                    showNames = showNames,
                    listMode = listMode,
                    onToggleViewMode = { toggleListMode() },
                    onOpenImage = { images, index -> openImage(images, index, s) },
                    onSearch = { folder -> screen = Screen.Search(root = folder, returnTo = s) },
                    // opened afresh: start at the top (returns from a person / the viewer keep their position)
                    onOpenFaces = { root, files ->
                        GalleryCache.forgetScrolls(ScrollKeys.faces(root.file.absolutePath))
                        screen = Screen.FolderFaces(root = root, files = files, returnTo = s)
                    },
                    onOpenNsfw = if (!nsfwEnabled) null else { root, files ->
                        GalleryCache.forgetScrolls(ScrollKeys.nsfw(root.file.absolutePath))
                        screen = Screen.FolderNsfw(root = root, files = files, returnTo = s)
                    },
                    onBack = { screen = Screen.Browser }
                )
            }
            is Screen.Search -> {
                SearchScreen(
                    root = s.root,
                    hideHidden = hideHidden,
                    showNames = showNames,
                    listMode = listMode,
                    onToggleViewMode = { toggleListMode() },
                    onOpenImage = { images, index -> openImage(images, index, s) },
                    onBack = { screen = s.returnTo }
                )
            }
            is Screen.Viewer -> {
                ImageViewerScreen(
                    images = s.images,
                    startIndex = s.startIndex,
                    onDismiss = { screen = s.returnTo }
                )
            }
            is Screen.FolderFaces -> {
                FolderFaceScreen(
                    root = s.root,
                    files = s.files,
                    onBack = { screen = s.returnTo },
                    onOpenPerson = { personId ->
                        GalleryCache.forgetScrolls(ScrollKeys.person(personId, s.root.file.absolutePath))
                        screen = Screen.PersonDetail(
                            personId = personId,
                            folderPath = s.root.file.absolutePath,
                            returnTo = s
                        )
                    },
                    onOpenImage = { images, index ->
                        openImage(images, index, s)
                    }
                )
            }
            is Screen.FolderNsfw -> {
                FolderNsfwScreen(
                    root = s.root,
                    files = s.files,
                    onBack = { screen = s.returnTo },
                    onOpenImage = { images, index -> openImage(images, index, s) },
                    onOpenSettings = { screen = Screen.Settings(returnTo = s) }
                )
            }
            is Screen.About -> {
                BackHandler { screen = s.returnTo }
                com.nestgallery.viewer.ui.AboutScreen(onBack = { screen = s.returnTo })
            }
            is Screen.Settings -> SettingsScreen(onBack = {
                // NSFW scan was switched off from its own screen's Settings: don't go back into it
                val back = s.returnTo
                screen = if (back is Screen.FolderNsfw && !uiPrefs.nsfwEnabled.value) back.returnTo else back
            })
            is Screen.Library, is Screen.Album -> {
                val actions = GalleryActions(
                    onOpenImage = { images, index -> openImage(images, index, s) },
                    onSearch = { screen = Screen.Search(root = storageRootEntry(), returnTo = s) },
                    onOpenFaces = { root, files ->
                        GalleryCache.forgetScrolls(ScrollKeys.faces(root.file.absolutePath))
                        screen = Screen.FolderFaces(root = root, files = files, returnTo = s)
                    },
                    onOpenNsfw = if (!nsfwEnabled) null else { root, files ->
                        GalleryCache.forgetScrolls(ScrollKeys.nsfw(root.file.absolutePath))
                        screen = Screen.FolderNsfw(root = root, files = files, returnTo = s)
                    }
                )
                if (s is Screen.Album) {
                    AlbumScreen(
                        albumId = s.albumId,
                        columns = galleryColumns,
                        onColumnsChange = { setGalleryColumns(it) },
                        onBack = { screen = s.returnTo },
                        actions = actions
                    )
                } else {
                    GalleryHomeScreen(
                        tab = galleryTab,
                        onTabChange = { galleryTab = it },
                        columns = galleryColumns,
                        onColumnsChange = { setGalleryColumns(it) },
                        onOpenAlbum = { id ->
                            GalleryCache.forgetScrolls(albumScrollKey(id))
                            screen = Screen.Album(id, returnTo = s)
                        },
                        actions = actions
                    )
                }
            }
            is Screen.PersonDetail -> {
                PersonDetailScreen(
                    personId = s.personId,
                    folderPath = s.folderPath,
                    listMode = personListMode,
                    onToggleViewMode = { personListMode = !personListMode },
                    onBack = { screen = s.returnTo },
                    onOpenImage = { images, index ->
                        openImage(images, index, s)
                    }
                )
            }
        }
    }
    }
    // copy / move / delete progress and results, over whichever screen is showing
    FileOpsHost()
    }
    if (pickBar) com.nestgallery.viewer.ui.PickHintBar(pick!!)
    }
}

@Composable
private fun PermissionPrompt(onGrant: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            .safeDrawingPadding()
            .padding(32.dp),
        contentAlignment = Alignment.Center
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.verticalScroll(rememberScrollState())) {
            Text(
                "NestGallery needs storage access",
                style = MaterialTheme.typography.titleMedium,
                textAlign = TextAlign.Center
            )
            Spacer(Modifier.height(8.dp))
            Text(
                "This lets it browse your whole device like a file explorer, " +
                    "instead of picking one folder at a time.",
                style = MaterialTheme.typography.bodyMedium,
                textAlign = TextAlign.Center,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
            Spacer(Modifier.height(20.dp))
            Button(onClick = onGrant) {
                Text("Grant access")
            }
        }
    }
}
