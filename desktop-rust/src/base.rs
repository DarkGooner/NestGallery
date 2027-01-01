//! Where things are kept, settings, the mounted folders, one-line messages and a few helpers used everywhere.
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

pub const SEP: char = std::path::MAIN_SEPARATOR;
pub const BRANCH: &str = match option_env!("GITHUB_REF_NAME") { Some(b) => b, None => "windows" };
pub const RUN: &str = match option_env!("GITHUB_RUN_NUMBER") { Some(b) => b, None => "local" };
pub const REPO_URL: &str = "https://github.com/DarkGooner/NestGallery";

/// A mutex that survives a panic of another thread (the data is still the last consistent value for our uses).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

// ---- folders -----------------------------------------------------------------------------------------------------------

/// Everything the app writes is in one folder: "NestGallery-data" next to the exe, or %LOCALAPPDATA%\NestGallery when
/// the exe's own folder can't be written to.
pub fn home() -> &'static Path {
    static H: LazyLock<PathBuf> = LazyLock::new(|| {
        if let Some(h) = std::env::var_os("NESTGALLERY_HOME") {
            let p = std::path::absolute(PathBuf::from(h)).unwrap();
            let _ = fs::create_dir_all(&p);
            return p;
        }
        let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
        let mut options = vec![exe.join("NestGallery-data")];
        if let Some(l) = std::env::var_os("LOCALAPPDATA") { options.push(PathBuf::from(l).join("NestGallery")) }
        for o in &options {
            let probe = o.join(".write-test");
            if fs::create_dir_all(o).is_ok() && fs::write(&probe, b"").is_ok() { let _ = fs::remove_file(probe); return o.clone(); }
        }
        options.pop().unwrap()
    });
    &H
}
pub fn data_dir() -> PathBuf { let d = home().join("data"); let _ = fs::create_dir_all(&d); d }
pub fn cache_dir() -> PathBuf { let d = home().join("cache"); let _ = fs::create_dir_all(&d); d }
pub fn db_path(name: &str) -> PathBuf { let d = data_dir().join("databases"); let _ = fs::create_dir_all(&d); d.join(name) }

/// The unpacked models, VLC, ONNX Runtime and face engine scripts (see `payload`); the repository's own when developing.
pub static RESOURCES: OnceLock<PathBuf> = OnceLock::new();
pub fn resource(name: &str) -> PathBuf {
    if let Some(r) = RESOURCES.get() { return r.join(name) }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    match name.split_once('/') {
        Some(("assets", f)) => repo.join("app/src/main/assets").join(f),
        Some(("nvidia-server", f)) => repo.join("tools/nvidia-server").join(f),
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).join(name),
    }
}

// ---- settings ----------------------------------------------------------------------------------------------------------

/// One small JSON file per name (the same files the earlier version wrote), replaced atomically on every change.
pub struct Prefs { file: PathBuf, map: Mutex<Map<String, Value>> }

pub fn prefs(name: &str) -> Arc<Prefs> {
    static OPEN: LazyLock<Mutex<HashMap<String, Arc<Prefs>>>> = LazyLock::new(Default::default);
    lock(&OPEN).entry(name.to_string()).or_insert_with(|| {
        let file = data_dir().join("prefs").join(format!("{name}.json"));
        let map = fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Arc::new(Prefs { file, map: Mutex::new(map) })
    }).clone()
}

impl Prefs {
    pub fn str(&self, k: &str) -> Option<String> { lock(&self.map).get(k).and_then(|v| v.as_str()).map(str::to_string) }
    pub fn bool(&self, k: &str, d: bool) -> bool { lock(&self.map).get(k).and_then(|v| v.as_bool()).unwrap_or(d) }
    pub fn int(&self, k: &str, d: i64) -> i64 { lock(&self.map).get(k).and_then(|v| v.as_i64().or(v.as_f64().map(|f| f as i64))).unwrap_or(d) }
    pub fn float(&self, k: &str, d: f32) -> f32 { lock(&self.map).get(k).and_then(|v| v.as_f64()).map(|f| f as f32).unwrap_or(d) }
    pub fn set(&self, k: &str, v: impl Into<Value>) { self.edit(|m| { m.insert(k.to_string(), v.into()); }) }
    pub fn remove(&self, k: &str) { self.edit(|m| { m.shift_remove(k); }) }
    pub fn edit(&self, f: impl FnOnce(&mut Map<String, Value>)) {
        let mut m = lock(&self.map);
        f(&mut m);
        let _ = write_atomically(&self.file, serde_json::to_string(&*m).unwrap_or_default().as_bytes());
    }
}

pub fn write_atomically(file: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(p) = file.parent() { fs::create_dir_all(p)? }
    let mut tmp = file.as_os_str().to_owned(); tmp.push(".tmp");
    File::create(&tmp)?.write_all(data)?;
    fs::rename(&tmp, file)
}

// ---- mounted folders ---------------------------------------------------------------------------------------------------

/// The folders the user mounted. The app never lists, scans or changes anything outside them.
pub mod mount {
    use super::*;
    static FOLDERS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| {
        if let Ok(v) = std::env::var("NESTGALLERY_FOLDER") {
            let split = if cfg!(windows) { ';' } else { ':' };
            return Mutex::new(v.split(split).filter(|p| Path::new(p).is_dir()).map(str::to_string).collect());
        }
        let p = prefs("mount");
        // "folder": the single folder of the first version
        let mut v = lines(p.str("folders").or_else(|| p.str("folder")));
        let mut seen = std::collections::HashSet::new();
        v.retain(|f| seen.insert(f.clone()));
        Mutex::new(v)
    });
    /// Counts every change of the list.
    pub static REVISION: AtomicU64 = AtomicU64::new(1);

    fn lines(s: Option<String>) -> Vec<String> { s.map(|s| s.split('\n').filter(|l| !l.trim().is_empty()).map(str::to_string).collect()).unwrap_or_default() }

    /// Stands for all mounted folders together. Never exists on disk.
    pub fn top() -> &'static str { static T: LazyLock<String> = LazyLock::new(|| home().join("mounted-folders").to_string_lossy().into_owned()); &T }
    pub fn folders() -> Vec<String> { lock(&FOLDERS).clone() }
    pub fn recent() -> Vec<String> { let now = folders(); lines(prefs("mount").str("recent")).into_iter().filter(|f| !now.contains(f)).collect() }
    pub fn scope_roots(folder: &str) -> Vec<String> { if folder == top() { folders() } else { vec![folder.to_string()] } }

    pub fn add(dir: &str) -> bool {
        let dir = normal(dir);
        let mut now = folders();
        if now.contains(&dir) { return false }
        now.push(dir.clone());
        let recent = recent().into_iter().filter(|r| *r != dir).collect();
        save(now, recent);
        true
    }
    pub fn remove(dir: &str) {
        let mut recent = vec![dir.to_string()];
        recent.extend(self::recent());
        recent.truncate(8);
        save(folders().into_iter().filter(|f| f != dir).collect(), recent);
    }
    pub fn forget_recent(dir: &str) { save(folders(), recent().into_iter().filter(|r| r != dir).collect()) }
    fn save(now: Vec<String>, recent: Vec<String>) {
        prefs("mount").edit(|m| { m.insert("folders".into(), now.join("\n").into()); m.insert("recent".into(), recent.join("\n").into()); });
        *lock(&FOLDERS) = now;
        REVISION.fetch_add(1, SeqCst);
    }
    /// "D:\Pics\" -> "D:\Pics", but "D:\" stays.
    fn normal(dir: &str) -> String {
        let p = std::path::absolute(dir).unwrap_or_else(|_| dir.into());
        let s = p.to_string_lossy().into_owned();
        if p.parent().is_none() { s } else { s.trim_end_matches(SEP).to_string() }
    }
    /// The folder's name; two mounted folders with the same name also show where they are.
    pub fn label(f: &str) -> String {
        let name = file_name(f);
        if name.is_empty() { return f.to_string() }
        if folders().iter().any(|o| o != f && file_name(o).eq_ignore_ascii_case(name)) { format!("{name} ({})", parent(f)) } else { name.to_string() }
    }
    pub fn is_mounted(f: &str) -> bool { lock(&FOLDERS).iter().any(|m| m == f) }
}

/// "Everything under these folders" for the databases: path == folder OR folder\ <= path < folder]  (']' is the
/// character right after '\'). Case-exact, can use the index, and '_' / '%' in names are not wildcards.
#[derive(Clone)]
pub struct Scope { roots: Vec<String> }
impl Scope {
    pub fn of(folder: &str) -> Scope { Scope { roots: mount::scope_roots(folder).iter().map(|r| r.trim_end_matches(['/', SEP]).to_string()).collect() } }
    pub fn library() -> Scope { Scope::of(mount::top()) }
    pub fn sql(&self, col: &str) -> String {
        if self.roots.is_empty() { return "(0)".into() }
        format!("({})", vec![format!("{col} = ? OR ({col} >= ? AND {col} < ?)"); self.roots.len()].join(" OR "))
    }
    pub fn args(&self) -> Vec<String> { self.roots.iter().flat_map(|r| { let (lo, hi) = range(r); [r.clone(), lo, hi] }).collect() }
    pub fn contains(&self, path: &str) -> bool { self.roots.iter().any(|r| is_in(path, r)) }
}
/// The half-open range of paths strictly inside `root`.
pub fn range(root: &str) -> (String, String) {
    let root = root.trim_end_matches(['/', SEP]);
    (format!("{root}{SEP}"), format!("{root}{}", (SEP as u8 + 1) as char))
}
/// `path` is `root` or inside it.
pub fn is_in(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches(['/', SEP]);
    path.strip_prefix(root).is_some_and(|r| r.is_empty() || r.starts_with(SEP))
}

// ---- names -------------------------------------------------------------------------------------------------------------

pub fn file_name(p: &str) -> &str { p.trim_end_matches(SEP).rsplit(['/', SEP]).next().map(|n| if n.ends_with(':') { "" } else { n }).unwrap_or("") }
pub fn parent(p: &str) -> &str {
    match Path::new(p).parent() { Some(x) => x.to_str().unwrap_or(""), None => "" }
}
pub fn ext(p: &str) -> String { let n = file_name(p); n.rfind('.').map(|i| n[i + 1..].to_ascii_lowercase()).unwrap_or_default() }
pub fn join(dir: &str, name: &str) -> String { if dir.ends_with(SEP) { format!("{dir}{name}") } else { format!("{dir}{SEP}{name}") } }
pub fn plural(n: usize, one: &str) -> String { plural2(n, one, &format!("{one}s")) }
pub fn plural2(n: usize, one: &str, many: &str) -> String { format!("{} {}", thousands(n), if n == 1 { one } else { many }) }
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { o.push(',') } o.push(c) }
    o
}
pub fn bytes(n: u64) -> String {
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1000.0 && u < 4 { v /= 1024.0; u += 1 }
    let unit = ["B", "KB", "MB", "GB", "TB"][u];
    if u == 0 { format!("{n} B") } else if v < 10.0 { format!("{v:.2} {unit}") } else { format!("{v:.1} {unit}") }
}
pub fn hms(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
pub fn eta(sec: i64) -> String {
    if sec >= 3600 { format!("{}h {}m", sec / 3600, sec % 3600 / 60) } else if sec >= 60 { format!("{} min", sec / 60) } else { format!("{sec}s") }
}
pub fn now_ms() -> i64 { ms(SystemTime::now()) }
pub fn ms(t: SystemTime) -> i64 { t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

// ---- the window --------------------------------------------------------------------------------------------------------

pub static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Something changed that may be on screen. The window only draws when asked to.
pub fn repaint() { if let Some(c) = CTX.get() { c.request_repaint() } }

pub static TOAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);
pub fn toast(text: impl Into<String>) {
    let t = text.into();
    let long = if t.len() > 60 { 5000 } else { 2800 };
    if CTX.get().is_none() { println!("{t}") }
    *lock(&TOAST) = Some((t, Instant::now() + Duration::from_millis(long)));
    repaint();
}

/// Runs `f` on its own thread; the thread's stack and buffers are gone when it is done.
pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(f);
}

/// A value computed off the UI thread, recomputed when `key` changes; the old value stays until the new one is there.
pub struct Load<T> { key: Option<u64>, slot: Arc<Mutex<Option<T>>>, pub value: Option<T> }
impl<T> Default for Load<T> { fn default() -> Self { Load { key: None, slot: Default::default(), value: None } } }
impl<T: Send + 'static> Load<T> {
    pub fn get(&mut self, key: u64, f: impl FnOnce() -> T + Send + 'static) -> Option<&T> {
        if self.key != Some(key) {
            self.key = Some(key);
            let slot = Arc::new(Mutex::new(None));
            self.slot = slot.clone();
            spawn("load", move || { let v = f(); *lock(&slot) = Some(v); repaint(); });
        }
        if let Some(v) = lock(&self.slot).take() { self.value = Some(v) }
        self.value.as_ref()
    }
}
pub fn hash(v: impl std::hash::Hash) -> u64 { use std::hash::Hasher; let mut h = std::hash::DefaultHasher::new(); v.hash(&mut h); h.finish() }

/// A child process without a console window of its own.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c
}

/// No sleep while a scan runs; no screen saver either while a video plays. Called from the UI thread only.
pub fn keep_awake(system: bool, display: bool) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let f = system as u64 | (display as u64) << 1;
    if LAST.swap(f, SeqCst) == f { return }
    #[cfg(windows)] unsafe {
        use windows::Win32::System::Power::*;
        let mut s = ES_CONTINUOUS;
        if system || display { s |= ES_SYSTEM_REQUIRED }
        if display { s |= ES_DISPLAY_REQUIRED }
        SetThreadExecutionState(s);
    }
}

/// Copies files (any number) to the Windows clipboard, ready to paste into a chat, a web page, a mail or an Explorer window.
pub fn share(files: &[String]) {
    let list: Vec<String> = files.iter().filter(|f| crate::rpa::ensure_tree(f)).cloned().collect();
    if list.is_empty() { return toast("Couldn't read the selected files") }
    #[cfg(windows)] if let Err(e) = clipboard_files(&list) { return toast(format!("The clipboard is busy, try again ({e})")) }
    let what = if list.len() == 1 { file_name(&list[0]).to_string() } else { plural(list.len(), "file") };
    let missing = files.len() - list.len();
    toast(format!("{what} copied. Paste with Ctrl+V in another app{}", if missing > 0 { format!(". {} couldn't be read", plural(missing, "file")) } else { String::new() }));
}

/// Empties the clipboard first: FileList alone leaves older text or pictures in it, and programs would paste those instead.
#[cfg(windows)]
fn clipboard_files(list: &[String]) -> Result<(), String> {
    use clipboard_win::{formats::FileList, raw, Clipboard, Setter};
    let _open = Clipboard::new_attempts(10).map_err(|e| e.to_string())?;
    raw::empty().map_err(|e| e.to_string())?;
    FileList.write_clipboard(list).map_err(|e| e.to_string())?;
    // "a copy, not a move" for Explorer and programs that ask
    if let Some(f) = raw::register_format("Preferred DropEffect") { let _ = raw::set_without_clear(f.get(), &1u32.to_le_bytes()); }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use clipboard_win::{formats, get_clipboard, is_format_avail, set_clipboard};
    #[test] fn several_files_replace_what_was_on_the_clipboard() {
        set_clipboard(formats::Unicode, "older text").unwrap();
        let v = vec![r"C:\a b\1.jpg".to_string(), r"C:\ünï\2.png".to_string(), r"D:\3.webp".to_string()];
        super::clipboard_files(&v).unwrap();
        assert_eq!(get_clipboard::<Vec<String>, _>(formats::FileList).unwrap(), v);
        assert!(!is_format_avail(formats::CF_UNICODETEXT));
    }
}

/// Opens a file (or web address) with its default program.
pub fn open_externally(target: &str) {
    #[cfg(windows)] unsafe {
        use windows::{core::*, Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}};
        let r = ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
        if r.0 as usize <= 32 { toast(format!("No program can open {}", file_name(target))) }
    }
    #[cfg(not(windows))] { let _ = command("xdg-open").arg(target).spawn(); }
}
