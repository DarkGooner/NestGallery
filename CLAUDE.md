# CLAUDE.md

NestGallery: offline Android gallery (Kotlin + Jetpack Compose, LibVLC video) with on-device face recognition
and people grouping. `project.md` is the file-by-file architecture guide; read its face section before touching
`data/face/`. `tools/face-eval/README.md` has the measured results that justify every face threshold.

## Build & test (Windows 11 since 2026-10-08; was WSL before)

- JDK 21 (`JAVA_HOME` = Eclipse Adoptium 21; CI uses 17), Android SDK at `%LOCALAPPDATA%\Android\Sdk` (platform 36,
  build-tools 34 auto-installed), `local.properties` points there. AGP 8.7.3, Kotlin 2.2.0, minSdk 26, targetSdk 34.
- The committed wrapper says Gradle 9.3.0; CI and these builds use **Gradle 8.9**, already in the wrapper cache:
  `& "$HOME\.gradle\wrapper\dists\gradle-8.9-bin\90cnw93cvbtalezasaz0blq0a\gradle-8.9\bin\gradle.bat" <task> --console=plain`
- `:app:compileDebugKotlin` is the fast check, `:app:testDebugUnitTest` the JVM tests (CI runs them too),
  `:app:assembleRelease` the signed APK (keystore is committed on purpose).
- The unit tests run the real `face_knn.onnx` and recogniser asset through desktop ONNX Runtime 1.22 (Java).
  **Known local issue:** since mid-session 2026-10-08, ORT Java on this PC fails with `UnsatisfiedLinkError: DLL
  initialization routine failed` (even a 2-line program, both JDK 21s; JDK bundles msvcp140 14.36, preloading
  System32's 14.50 didn't help). The two `OnnxKnnTest` tests fail for that reason only; the asset itself was checked
  with Python onnxruntime 1.22. Unresolved.
- `FACE_EVAL_FIXTURE=<file.bin>` also runs `PeopleClustererTest.realEmbeddingsFixture` on real embeddings exported with
  `tools/face-eval/export_fixture.py` (skipped when unset; ~1.5 min for 21k faces, brute-force kNN).
- No device/emulator is available: nothing in the face pipeline has been verified on a phone except by the user.
  Say so when reporting.

## Face pipeline (data/face)

decode -> SCRFD-500M detect (5 landmarks) -> similarity-align to 112x112 -> AdaFace IR-101 WebFace12M int8
(`adaface_ir101_int8.onnx`, percentile-calibrated Conv/Gemm-only QDQ; class still named `ArcFaceEmbedder`)
-> int8 `FaceStore` + SQLite (`FaceDatabase`, schema v5) -> `PeopleClusterer`.

- `PeopleClusterer`: constrained **average-linkage** agglomerative clustering over a kNN graph (`OnnxKnn` = Gemm+TopK
  ONNX model; `BruteForceNeighborFinder` is the Kotlin fallback/test path). `linkThreshold 0.42`, then a margin-tested
  attach step (`attachThreshold 0.33`, `attachMargin 0.06`). **Every run regroups all people not in
  `keptPersonIds()`** (named or `people.locked`), and regrouped people get their old ids back by overlap.
  Constraints: same-photo faces never one person, named people never merged, `face_rejections` ("Not this person")
  and `person_not_same` ("Different") respected. Bump `CLUSTER_ALGO` in `FaceScannerManager` when the algorithm changes.
- "Same person?" card (People tab): `PeopleClusterer.suggestMerges`, pairs with average linkage in
  [`askThreshold` 0.36, 0.42). Same -> merge (locks target), Different -> `person_not_same` + lock both.
- Changing the recogniser: change `ArcFaceEmbedder.ASSET` + `MODEL_ID` (DB wipes embeddings on mismatch) and
  re-measure `FaceMath.MATCH_*` bands and the cluster thresholds with tools/face-eval - they are model-specific.
- All user corrections (rename/merge/remove/hide/answers) must go through `FaceScannerManager` so SQLite and the
  in-memory `FaceStore` stay in sync (writing only the DB caused deleted people to reappear before).

## Status (2026-10-08)

- Fixed in code, not yet tried on a phone: the "same character split into several people" report
  (`Screenshot_20261008-114812_com.nestgallery.viewer.png`, Person 88 / 90). On DigiFace-72 (400 CGI characters x 72
  renders): old setup split 80% of characters (2.94 people each); now 50% automatically and ~19% after answering
  "Same person?" questions, at ~0.994-0.999 precision. Cover thumbnails no longer show black wedges (`FaceThumbnails`
  zooms in until the rotated crop fits the photo).
- Cost to watch on the phone: AdaFace is ~2.5x ResNet-50 compute per face, and every scan that finds new faces
  now regroups all uncurated faces (a full kNN pass). Speed work (caching kNN lists in the DB, so a scan only searches
  new x all) is the planned follow-up; the user said accuracy first, speed later.
- Scan speed (2026-10-09, user's SM7550, 80 library photos, one thread): decode 35 ms/photo, SCRFD 53 ms/photo,
  AdaFace 193 ms/face (batching faces doesn't help). Decoding was the pipeline's bottleneck: 2 decoders / 4 workers
  20.5 photos/s -> now 4 / 5 (scaled by core count), ~20-30% faster. Larger gains need the GPU (QNN only runs float
  models; the user declined a fp16 recogniser copy) or a smaller detector input (accuracy cost). This ORT QNN
  build has no XNNPACK.
- Scan hardware (2026-10-12, Settings "Face scan hardware": CPU / GPU / CPU + GPU, default CPU): one CPU worker per
  core (was 5 of 8; user saw 5-7 -> 8-9 photos/s on 9,750 photos). GPU = QNN GPU, float only: `scrfd_500m_640.onnx`
  (fixed shape) and `adaface_ir101_gpu.onnx`, a float graph whose weights are external-data byte ranges of the int8
  asset (+0.8 MB; `tools/face-eval/make_gpu_models.py`; ORT folds the weight DQs with `session.disable_quant_qdq=1`).
  LFW 600 faces: cos(int8, float) 0.984, TAR@1e-3 0.930 int8 / 0.931 float / 0.930 mixed, so mixed-hardware DBs share
  MODEL_ID. Strict sessions (no CPU fallback inside a model), crash marker in prefs `face`. **Not tried on a phone.**
  The 45 identity MaxPools were stripped from the int8 asset (bit-identical, ~5% x86).
- User's phone run (2026-10-12): GPU-only crashed the app (cause unknown, no log); CPU + GPU 12-15 photos/s but the
  whole phone got laggy.
- **NVIDIA PC endpoint (branch `NVIDIA`):** Settings option "NVIDIA PC" (endpoint + Test connection; the token was
  removed 2026-10-13 at the user's request, local network only). API 2 (2026-10-13): the phone sends each photo
  (`RemoteFaceAnalyzer`: JPEG/PNG/WebP <= 400 KB as is, else decoded like FaceImageLoader and re-encoded JPEG q90,
  ~130 KB) to `tools/nvidia-server/server.py`, which runs FaceAnalyzer's steps (Pillow decode, SCRFD 640 on 2 CUDA
  sessions, align, AdaFace in **float16** (`make_fp16.py`, cos >= 0.99997 to float32 on 360 faces) with one session
  per padded batch size 8/16/32/64: ORT CUDA re-tunes convs (~200-600 ms) whenever one session sees a new batch size).
  24 photos in flight; PC failure -> that photo on the phone, PC retried after 15 s. Measured on the user's Moto
  (USB, 300 synthetic 2.9 MB photos: 4000x3000 JPEG / 1920x1080 PNG / 1080x2400 JPEG): old API 26 photos/s, new 70
  (same 13 people, 441 vs 444 faces). Now the phone CPU is the limit (~6 of 8 cores; decode at reduced size 46-117 ms
  per photo, re-encode ~20 ms); the PC alone does ~105 photos/s (Python; 4060 laptop). 300 light JPEGs (~110 KB,
  sent as is): 85 photos/s. Wi-Fi not measured: the Wi-Fi available here isolates clients. The
  server prints "scan: N photos ... = X photos/s" after each scan. Test folders on the phone: Pictures/NestBench
  (300 x 2.9 MB) and Pictures/NestLight (user 14).
  `setup.ps1` needed `UV_HTTP_TIMEOUT` (cuBLAS wheel timed out) and cuDNN needs `nvidia/cuda_nvrtc/bin` on the DLL
  path (server adds it). App has INTERNET + cleartext (only for that endpoint).
- Settings > "Face scan data" / "NSFW scan data" (`ui/ScanDataScreen.kt`, 2026-10-13): totals + DB size, scanned
  folders (photos directly in each folder) with delete per folder or everything (then VACUUM); refused while a scan
  runs. Tried on the user's Moto Edge 50 Pro with 60 DigiFace test photos in `Pictures/NestTest` (user 14).
- Device testing from this PC: the app lives in Moto's Secure Folder (user 14). `am start --user 14` is refused; reopen
  it from Recents. Test media can be put into user 14 via MediaStore from adb: `content insert --user 14 --uri
  content://media/external/images/media --bind _display_name:s:x.jpg --bind relative_path:s:Pictures/NestTest/ ...`
  then `content write --user 14 --uri .../media/<id> < file` (direct `adb push` to /storage/emulated/14 is denied).
- Not done: real Daz3D / Blender / Honey Select test images (DigiFace is the stand-in), learned clustering, anime.

## NSFW scan (data/nsfw, ui/nsfw; branch `NSFW`)

Own screen (`FolderNsfwScreen`, opened from the recursive view's shield icon, built like `FolderFaceScreen`): NudeNet
320n @ 320 (640m dropped 2026-10-09: ~2 photos/s vs ~40) -> `YoloDecoder` -> `nest_nsfw.db` (rows keyed by model id) +
in-memory map -> photo grid with a filter chip bar + filter sheet (label rows with faceted counts, AND; hide-empty;
confidence presets). EraX was removed on 2026-10-09 at
the user's request. Mirrors the face scan (manager + foreground service), not Room/WorkManager. NMS is within
`NsfwLabels.nmsGroup`; the counting threshold (default 0.45) is applied at load time, every box >= 0.25 is stored.
**Models are Git LFS** (`nudenet_*.onnx`; `git lfs install --local` done here
2026-10-09); CI pulls them with an actions/cache. `tools/nsfw-eval/README.md` has the checks. Not verified on a phone;
no explicit-image accuracy measured. Eval venv: `%USERPROFILE%\nsfw-export-venv` (torch CPU + ultralytics).
**Hardware (2026-10-09):** ORT is now `onnxruntime-android-qnn:1.22.0` (+ Qualcomm `qnn-runtime` 2.33), app arm64-only.
NSFW models can run on the Snapdragon NPU (QNN HTP, fp32 model at fp16, static 640/320 square, compiled graph cached)
or GPU (QNN, experimental), with CPU fallback and a native-crash marker; Settings has a speed test. User's phone:
Snapdragon 7 Gen 3, 12 GB. **Untested on any device**: the x64 `onnxruntime-qnn` 1.22 wheel (HTP simulator) segfaults
on import on this PC (same native-DLL problem as ORT Java), so not even partitioning was checked offline. If the NPU
rejects fp16, next step is a QDQ (int8 / a16w8) export for the HTP. First device run (SM7550): QNN loaded only after
declaring `libcdsprpc.so` / `libOpenCL.so` as `uses-native-library`; HTP rejected the YOLO box-decoding ops, GPU the
DFL Softmax, so the bundled models are now cut before decoding (`split_head.py`, Kotlin `YoloHeadDecoder`). Speed
test "Copy details" gives the QNN log lines. Second run: GPU worked (640m 2.10 photos/s vs CPU 1.27), HTP rejected every
float op even at fp16 (error 3110), so the NPU now loads QDQ copies (`nudenet_*_qdq.onnx`, A16W8, `quantize_qnn.py`;
identical counts to float on 45 held-out photos). Then the DSP could not load the skel's libc++.so.1 /
libc++abi.so.1 (no qnn-runtime / QAIRT ships them; /vendor/dsp/cdsp is closed to apps and even to adb on this Motorola):
NPU unusable there without root. The Secure Folder was not a bottleneck (that comparison mixed 320n and 640m).

## Gallery view (ui/gallery, data/MediaLibrary.kt; added 2026-10-09)

The app opens in the gallery view by default, on the Albums tab; three-dot menu "Gallery view" / "File explorer
view" switches the whole UI (remembered in `UiPrefs`). Gallery view = MediaStore-backed Albums (one per folder) +
Photos timeline tabs, selection with share / permanent delete, pinch for columns. It shows what MediaStore indexes
(no `.nomedia` folders, no WMV etc.; rows whose file is gone are dropped and rescanned); the explorer still shows
all. Grid thumbnails use `ui/gallery/Thumbnail.kt` (MediaStore thumbnails, own LRU), not Coil: Coil's per-image
setup was ~2.5 ms of main thread per cell and made flings drop frames. Judge smoothness on `:app:assembleBenchmark`
(release speed, debug-signed: installs over a debug build keeping data), not a debug build. On the user's phone
(12 fast swipes) janky frames went 1.4-1.9% -> 1.0-1.5%, 99th percentile 25-32 -> 19-25 ms.

**Video (2026-10-10):** one process-wide LibVLC (`VlcEngine`); every player / hold preview is just a MediaPlayer on
it. Hold preview (`HoldPreviewOverlay`) = card sized to the video's aspect, poster frame until VLC's first frame,
`:no-audio :no-spu :input-repeat`. Not tried on a phone yet.
2026-10-11: the first video output loads VLC's text renderer, whose fontconfig reads every system font (~20 s on
the SM7550) until its cache is saved; `mediaPlayer.stop()` on the main thread waited for that = ANR. Players are now
stopped/released on a background thread (`VlcEngine.releaseLater`) and `VlcEngine.warmUp` (MainActivity) triggers
the font load at startup (~350 ms with a saved cache; per-media `:vout=dummy` is ignored, so it logs harmless
"video output creation failed"). Hold preview drops its poster on the first drawn frame (`onFirstFrame`), not on
`Event.Vout`, and uses FILL scale (no black flash). The app lives in a secondary user ("Vault Profile", user 14):
`adb install -r -t --user 14`.

**File management + global menu (2026-10-14):** every screen's three-dot menu is `AppOverflowMenu` (`ui/AppMenu.kt`):
screen entries, then the same app-wide entries everywhere (view switch, hidden items, filenames, Settings; provided by
`MainActivity` via `LocalAppMenu`). `data/FileOps.kt` does new folder / rename / copy / move / delete / Cut-Copy-Paste
(never overwrites, progress dialog, MediaStore rescan, `revision` for reloads) and keeps the face index on moved /
deleted photos (`FaceScannerManager.onPathsMoved` / `onPathsDeleted`). Shared selection actions + folder picker in
`ui/files/FileDialogs.kt`, used by the explorer, recursive view, gallery, person photos, face search results, and
"Move / Copy their photos" for selected people. Explorer sort / hidden / filenames / list mode are now persisted.
Built and unit-tested in a Linux cloud container (Android SDK installed there; ORT Java works on Linux, so
`OnnxKnnTest` passed there). **Not tried on a phone.**

**Ren'Py archives + non-media files (2026-10-14):** with the menu toggle "Open .rpa archives as folders" (off by
default) `.rpa` files list as read-only folders; selected .rpa files offer Extract here / Extract to… (`data/rpa/`, Kotlin
port of what Rentool's rpatool reads: RPA-2.0/3.0/3.2; members extracted to `<cache>/rpa/` on first use). Global
three-dot menu has check-box toggles "Show hidden items", "Show non-media files", "Open .rpa archives" (explorer lists every file; others
open in another app via FileProvider), "Show filenames". Unit-tested on generated archives; **not tried on a phone or
on a real game's archive.**

**Pull to refresh** (`ui/NestPullToRefresh.kt`): folder view, recursive view (background rescan, swaps the list
when done), gallery Albums / Photos (`MediaLibrary.refresh`: requery, drop missing files, media-scan album folders).

**NSFW scan is off by default** (Settings switch, `UiPrefs.nsfwEnabled`): while off it is hidden everywhere
(explorer shield button, gallery menus, Settings hardware section, info-sheet tags); switching off stops a running
scan; saved results are kept.

**Pick for other apps / share / About (2026-12-20, branch NVIDIA):** `MainActivity` answers ACTION_GET_CONTENT /
ACTION_PICK (image/*, video/*), so NestGallery shows in other apps' choosers (not in Android's own photo picker). `ui/PickMode.kt`: every screen works as usual (people from the face scan included); tapping a photo in any grid selects it (check mark; a single pick keeps only the latest, a multiple pick toggles) and the bottom bar's Done returns it. Was: a single pick returned the
tapped photo at once, a multiple pick uses the viewer's Select + Done; files go back as FileProvider URIs. The viewer
(photos and videos) has a share button. Three-dot menu -> About: "NestGallery (<branch>) <run>" from BuildConfig
(`GITHUB_REF_NAME` / `GITHUB_RUN_NUMBER` in CI, git branch + "local" otherwise), repo link. versionCode stays 1 on
purpose (local and CI builds install over each other). Not tried on a phone; the app lives in a secondary user there,
so it may only appear in pickers opened inside that user.

Android's own photo picker (Chrome, Firefox, most apps) never lists other apps and often has no "Browse"; so a
person's menu and every selection overflow have "Add to / Remove from Favourites (photo picker)" (`ui/PickerFavorites.kt`,
`MediaStore.createFavoriteRequest`, system confirm dialog, no copies): picker -> Collections -> Favourites.

## Windows app in Rust (branch `windows`, `desktop-rust/`; 2026-12-29) - this is what CI builds

Rewrite of the Kotlin desktop app below for low memory (the user saw 600-800 MB with the JVM). Same data folder, preference
files and databases, so it takes over where the Kotlin app stopped. Shares nothing with `app/` but the model files and
`tools/nvidia-server`: port changes by hand. Face DB is still schema v5 (content recognition of `NVIDIA` is not ported).

- No GPU driver is loaded: egui makes triangles, `raster.rs` draws them on the CPU into the window (`win.rs`, winit +
  softbuffer), only when something changed (`base::repaint()`). Pictures are cached at exactly their size on screen
  (`tex.rs`, budget = 2.5 windows of pixels). Don't add eframe / glow / wgpu.
- What needs a lot of memory for a moment runs in a child process of the same exe that ends afterwards: `--video-helper`
  (video thumbnails, durations), `--nsfw-helper N`. The face engine is the Python `server.py` as before.
- SQLite is the only source of truth; the int8 embeddings are loaded for grouping / search / questions and then dropped.
- Modules: `base` (prefs, mounts, helpers), `fsx`, `rpa`, `library`, `ops` (files), `img`, `vlc`, `facedb` / `cluster` / `faces`,
  `nsfw`, then the UI: `ui` (App, side bar, menus, dialogs, photo grid), `screens`, `people`, `nsfw_ui`, `viewer`, `settings`.
- One exe: `--pack <dir> <exe> <out>` appends models, VLC, onnxruntime.dll and scripts; `payload.rs` unpacks them once per
  version to `NestGallery-data/app/<version>` and removes other versions.
- `cargo test`, `cargo run` in `desktop-rust` (Linux needs libvlc5, libxkbcommon-x11-0 and `ORT_DYLIB_PATH`); Windows code:
  `cargo check --target x86_64-pc-windows-gnu` with mingw. Test variables as below. The dev profile builds much faster than release.

## Windows app, Kotlin version (`desktop/`; added 2026-12-27; no longer built by CI)

`NestGallery.exe`: the phone app's own sources, compiled by a separate Gradle build (`desktop/`, Compose Desktop, JDK 21,
no Android SDK) against small stand-ins for `android.*` / `androidx.*` / `coil.*` / `org.videolan.libvlc`
(`desktop/src/main/kotlin`). Files of `app/` that are Android-only are left out in `desktop/build.gradle.kts` and have a
desktop twin with the same name. Differences in shared code go through `Platform` (`data/PlatformFeatures.kt`), so a
change in `app/` reaches both; compile both after editing shared code.

- Works only inside the folders the user mounts (`Mount.folders`, any number, 2026-12-28; mount / unmount on the Folders
  page `MountsScreen`, also Settings and a mounted folder's menu); nothing else is listed or scanned. The top level is a virtual folder
  (`Mount.TOP`, never on disk): `storageRootEntry()` points at it and `Platform.scopeRoots` / `PathScope` expand it to
  the mounted folders in every SQL and in-memory scope. Face data of an unmounted folder stays in the database but is not used:
  `FaceStore` holds only `Platform.libraryScope()`, `FaceScannerManager.onMountsChanged` reloads it, refreshes covers
  and regroups when the mounted scanned folders differ from meta `grouped_scope`. "Face scan data" lists what unmounted
  folders hold, with a delete button.
- Face scan needs an NVIDIA card (`Gpu`, nvidia-smi), else "Sorry, face scan is only available on NVIDIA cards". The user picks an
  install folder; `FaceServer` runs `tools/nvidia-server/setup.ps1` there and starts `server.py` on 127.0.0.1 as a child
  process (`--exit-with-stdin`: it ends with the app). No CPU fallback.
- Portable: `desktop/packaging/launcher` (Go) + the app zip = one exe. It unpacks to `NestGallery-data` beside itself
  (settings, databases, thumbnails too; `%LOCALAPPDATA%\NestGallery` if that is not writable).
- Build: `.github/workflows/windows.yml` on every push to `windows` (tests, exe, `--self-test` on Windows, screenshot).
  Run it by hand with `face_engine` ticked to also install and run the face engine on the runner's CPU. Java 21 ships an old msvcp140.dll that
  breaks ONNX Runtime ("DLL initialization routine failed"); the workflow replaces it with the current one. That is
  probably also the cause of the local ORT Java failure noted under Build & test.
- Local: `gradle -p desktop run` (Gradle 8.14.3; VLC in `desktop/vlc` or installed). Test variables: `NESTGALLERY_HOME`,
  `NESTGALLERY_FOLDER`, `NESTGALLERY_TEST_GPU`, `NESTGALLERY_TEST_PYTHON`.

## Eval tooling (tools/face-eval)

See its README. Data in `$FACE_EVAL_DATA` = `%USERPROFILE%\face-eval-data`; venvs `%USERPROFILE%\face-eval-venv`
(CPU, onnxruntime 1.30) and `%USERPROFILE%\face-eval-gpu` (onnxruntime-gpu 1.22 + CUDA 12 / cuDNN 9.10 pip libs,
torch CPU for the AdaFace export). Embedding caches in `tools/face-eval/emb` (gitignored, several GB).

## Environment gotchas (Windows)

- PowerShell piping into native programs adds a BOM (breaks `json.load(sys.stdin)`); write a small .py instead.
- GitHub downloads: `curl.exe --ssl-no-revoke -C - --retry 5` (TLS revocation check fails; big downloads get reset).
- RTX 4060, driver 566 = CUDA 12.7: current onnxruntime-gpu wheels need CUDA 13 (error 801) and cuDNN 9.27 fails;
  use onnxruntime-gpu 1.22 + nvidia-cudnn-cu12 9.10. ORT silently falls back to CPU otherwise.
- onnxruntime's `quant_pre_process` failed to delete temp files inside `app/src/main/assets` (file in use);
  `quant.py` now works in a temp dir.
- `Select-String ... | Select -First N` on a running Gradle build closes the pipe and kills the build.
- 16 GB RAM: percentile calibration and big embedding jobs together made the shell unresponsive for minutes.
- Commit only when the user asks.
