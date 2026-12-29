//! Face scan: the engine (tools/nvidia-server, run as a child process only this PC can reach), scanning, grouping into
//! people and every correction. SQLite is the only copy of the data; all faces are in memory only while grouping or searching.
use crate::base::*;
use crate::cluster::{self, Rules};
use crate::facedb::{self as fdb, NewFace, Person, Scanned, Stats, Store, DIM};
use crate::fsx::stat;
use crate::img::{self, Pic};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const MATCH_STRONG: f32 = 0.45;
pub const MATCH_LIKELY: f32 = 0.39;
pub const MATCH_POSSIBLE: f32 = 0.31;
pub fn percent(sim: f32) -> i32 { (100.0 / (1.0 + (-36.0 * (sim - 0.39)).exp())).round() as i32 }

// ---- graphics card ---------------------------------------------------------------------------------------------------------------

#[derive(Clone)]
pub struct Card { pub name: String, pub driver: String, pub memory: String }
/// Asked from NVIDIA's own tool, which comes with every driver. None = no card with a working driver. Blocking.
pub fn nvidia() -> Option<Card> {
    static C: LazyLock<Option<Card>> = LazyLock::new(|| {
        if let Ok(n) = std::env::var("NESTGALLERY_TEST_GPU") { return Some(Card { name: n, driver: "test".into(), memory: String::new() }) }
        let sys = PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32").join("nvidia-smi.exe");
        [sys, "nvidia-smi".into()].iter().find_map(|exe| {
            let o = command(exe).args(["--query-gpu=name,driver_version,memory.total", "--format=csv,noheader"]).stdin(Stdio::null()).output().ok()?;
            let t = String::from_utf8_lossy(&o.stdout).into_owned();
            let v: Vec<&str> = t.lines().next()?.split(',').map(str::trim).collect();
            (o.status.success() && v.len() >= 3).then(|| Card { name: v[0].into(), driver: v[1].into(), memory: v[2].into() })
        })
    });
    C.clone()
}

// ---- installing the engine ------------------------------------------------------------------------------------------------------------

pub const FOLDER: &str = "NestGallery-face-engine";
const SCRIPTS: [&str; 3] = ["server.py", "make_fp16.py", "setup.ps1"];
const MODELS: [&str; 3] = ["adaface_ir101_gpu.onnx", "adaface_ir101_int8.onnx", "scrfd_500m_640.onnx"];

#[derive(Clone, Default)]
pub enum Install { #[default] None, Running { step: String, log: Vec<String> }, Failed { message: String, log: Vec<String> } }
static INSTALL: Mutex<Install> = Mutex::new(Install::None);
static SETUP: Mutex<Option<u32>> = Mutex::new(None);
static CANCELLED: AtomicBool = AtomicBool::new(false);
pub fn install_state() -> Install { lock(&INSTALL).clone() }
pub fn installing() -> bool { matches!(*lock(&INSTALL), Install::Running { .. }) }
pub fn dismiss_install() { if !installing() { *lock(&INSTALL) = Install::None } }
pub fn install_dir() -> Option<PathBuf> { prefs("face_server").str("dir").map(PathBuf::from) }
fn python(dir: &Path) -> PathBuf { if cfg!(windows) { dir.join(".venv/Scripts/python.exe") } else { std::env::var("NESTGALLERY_TEST_PYTHON").unwrap_or("/usr/bin/python3".into()).into() } }
pub fn installed() -> bool { install_dir().is_some_and(|d| d.join("installed.txt").is_file() && python(&d).is_file()) }

fn kill_tree(pid: u32) {
    #[cfg(windows)] let _ = command("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).output();
    #[cfg(not(windows))] unsafe { libc::kill(pid as i32, libc::SIGKILL); }
}
pub fn cancel_install() { CANCELLED.store(true, SeqCst); if let Some(p) = *lock(&SETUP) { kill_tree(p) } }

fn copy_scripts(dir: &Path) -> Result<(), String> {
    for s in SCRIPTS { std::fs::copy(resource(&format!("nvidia-server/{s}")), dir.join(s)).map_err(|e| format!("{s}: {e}"))?; }
    Ok(())
}
#[cfg(windows)]
fn free_space(d: &Path) -> u64 {
    use windows::{core::HSTRING, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};
    let mut n = 0u64;
    unsafe { if GetDiskFreeSpaceExW(&HSTRING::from(d.as_os_str()), Some(&mut n), None, None).is_err() { return u64::MAX } }
    n
}
#[cfg(not(windows))]
fn free_space(_: &Path) -> u64 { u64::MAX }

/// Installs into <chosen folder>/NestGallery-face-engine: private Python, CUDA libraries, models. Nothing system-wide.
pub fn install(parent: PathBuf) {
    {
        let mut i = lock(&INSTALL);
        if matches!(*i, Install::Running { .. }) { return }
        *i = Install::Running { step: "Copying the face models…".into(), log: vec![] };
    }
    CANCELLED.store(false, SeqCst);
    spawn("face-setup", move || {
        let log = Mutex::new(VecDeque::new());
        let r = do_install(&parent, &log);
        *lock(&SETUP) = None;
        *lock(&INSTALL) = match r { Err(m) if !CANCELLED.load(SeqCst) => Install::Failed { message: m, log: log.into_inner().unwrap().into() }, _ => Install::None };
        repaint();
    });
}
fn do_install(parent: &Path, log: &Mutex<VecDeque<String>>) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let dir = if parent.file_name().is_some_and(|n| n == FOLDER) { parent.to_path_buf() } else { parent.join(FOLDER) };
    stop_engine();
    std::fs::create_dir_all(dir.join("models")).map_err(|x| format!("Can't create {}: {x}", dir.display()))?;
    if free_space(&dir) < 6 << 30 && !python(&dir).is_file() { return Err(format!("Not enough space in {}: the face engine needs about 6 GB free.", dir.display())) }
    let _ = std::fs::remove_file(dir.join("installed.txt"));
    copy_scripts(&dir)?;
    for m in MODELS {
        let (src, dst) = (resource(&format!("assets/{m}")), dir.join("models").join(m));
        if std::fs::metadata(&dst).map(|x| x.len()).ok() != std::fs::metadata(&src).map(|x| x.len()).ok() { std::fs::copy(&src, &dst).map_err(|x| format!("{m}: {x}"))?; }
    }
    let mut step = "Starting setup…".to_string();
    let publish = |step: &str| { *lock(&INSTALL) = Install::Running { step: step.into(), log: lock(log).iter().cloned().collect() }; repaint() };
    publish(&step);
    let mut c = if cfg!(windows) { let mut c = command("powershell.exe"); c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(dir.join("setup.ps1")); c }
        else { let mut c = command("sh"); c.arg("-c").arg(std::env::var("NESTGALLERY_TEST_SETUP").unwrap_or("echo '[1/4] test'; sleep 1".into())); c };
    // set when the app was started from PowerShell 7, whose modules Windows' own PowerShell can't use
    c.env_remove("PSModulePath").current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut p = c.spawn().map_err(e)?;
    *lock(&SETUP) = Some(p.id());
    if CANCELLED.load(SeqCst) { kill_tree(p.id()) }
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    for s in [Box::new(p.stdout.take().unwrap()) as Box<dyn Read + Send>, Box::new(p.stderr.take().unwrap())] {
        let tx = tx.clone();
        spawn("face-setup-log", move || {
            let mut line = vec![];
            for b in BufReader::new(s).bytes().map_while(Result::ok) {
                if b != b'\n' && b != b'\r' { line.push(b); continue }               // \r too: progress bars redraw their line
                let _ = tx.send(clean(&String::from_utf8_lossy(&line))); line.clear();
            }
            let _ = tx.send(clean(&String::from_utf8_lossy(&line)));
        });
    }
    drop(tx);
    let mut last = Instant::now();
    for l in rx.iter().filter(|l| !l.is_empty()) {
        let b = l.as_bytes();
        if (b.len() > 4 && b[0] == b'[' && b[1].is_ascii_digit() && b[2] == b'/') || l.starts_with("Building") || l.starts_with("Checking") { step = l.clone() }
        { let mut g = lock(log); g.push_back(l); if g.len() > 200 { g.pop_front(); } }
        if last.elapsed() > Duration::from_millis(100) { last = Instant::now(); publish(&step) }
    }
    let st = p.wait().map_err(e)?;
    if CANCELLED.load(SeqCst) { return Ok(()) }
    if !st.success() {
        let g = lock(log);
        return Err(g.iter().rev().find(|l| { let x = l.to_lowercase(); !l.starts_with('+') && !l.starts_with("At ") && ["fail", "error", " : ", "could not"].iter().any(|w| x.contains(w)) }).cloned().unwrap_or(format!("Setup stopped with code {}", st.code().unwrap_or(-1))));
    }
    std::fs::write(dir.join("installed.txt"), "NestGallery face engine. Delete this folder to uninstall it.\n").map_err(e)?;
    prefs("face_server").set("dir", dir.to_string_lossy().into_owned());
    Ok(())
}
/// Without terminal colour codes.
fn clean(s: &str) -> String {
    let mut o = String::new(); let mut c = s.chars();
    while let Some(x) = c.next() { if x == '\u{1b}' { if c.next() == Some('[') { for y in c.by_ref() { if y.is_ascii_alphabetic() { break } } } } else { o.push(x) } }
    o.trim().to_string()
}
pub fn uninstall() {
    stop_engine();
    if let Some(d) = install_dir() && d.file_name().is_some_and(|n| n == FOLDER) && d.join("server.py").is_file() { let _ = std::fs::remove_dir_all(d); }
    prefs("face_server").remove("dir");
}

// ---- running the engine -------------------------------------------------------------------------------------------------------------------

struct Engine { child: Child, port: u16, health: String, used: Instant }
static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);
pub fn stop_engine() { if let Some(mut e) = lock(&ENGINE).take() { kill_tree(e.child.id()); let _ = e.child.wait(); } }

/// Starts the engine unless it runs; its port and what it runs on. It ends after five idle minutes.
fn engine() -> Result<(u16, String), String> {
    let mut slot = lock(&ENGINE);
    if let Some(e) = slot.as_mut() { if matches!(e.child.try_wait(), Ok(None)) { e.used = Instant::now(); return Ok((e.port, e.health.clone())) } *slot = None }
    let dir = install_dir().filter(|_| installed()).ok_or("The face engine is not installed")?;
    copy_scripts(&dir)?;
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    let mut c = command(python(&dir));
    c.args(["-B", "-u"]).arg(dir.join("server.py")).args(["--port", &port.to_string(), "--exit-with-stdin"]).current_dir(&dir);
    if std::env::var_os("NESTGALLERY_TEST_GPU").is_some() { c.arg("--allow-cpu"); }
    // its input stays open while the app lives: if the app is closed or crashes, the engine ends by itself
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let tail: Arc<Mutex<VecDeque<String>>> = Default::default();
    for s in [Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>, Box::new(child.stderr.take().unwrap())] {
        let t = tail.clone();
        spawn("face-engine-log", move || for l in BufReader::new(s).lines().map_while(Result::ok) { let mut t = lock(&t); t.push_back(l); if t.len() > 6 { t.pop_front(); } });
    }
    let until = Instant::now() + Duration::from_secs(180);                          // first start: CUDA kernels are compiled
    let health = loop {
        if let Ok(Some(_)) = child.try_wait() {
            std::thread::sleep(Duration::from_millis(100));
            return Err(format!("The face engine stopped: {}", lock(&tail).iter().cloned().collect::<Vec<_>>().join(" ").chars().take(300).collect::<String>()));
        }
        if CANCEL.load(SeqCst) { kill_tree(child.id()); let _ = child.wait(); return Err("Cancelled".into()) }
        if let Ok(h) = check(port) { break h }
        if Instant::now() > until { kill_tree(child.id()); let _ = child.wait(); return Err("The face engine did not start within 3 minutes".into()) }
        std::thread::sleep(Duration::from_millis(300));
    };
    *slot = Some(Engine { child, port, health: health.clone(), used: Instant::now() });
    drop(slot);
    spawn("face-engine-idle", move || loop {
        std::thread::sleep(Duration::from_secs(20));
        let mut s = lock(&ENGINE);
        match s.as_mut() { Some(e) if e.port == port => { if scanning() { e.used = Instant::now() } if e.used.elapsed() < Duration::from_secs(300) { continue } } _ => break }
        drop(s); stop_engine(); break
    });
    Ok((port, health))
}

/// One kept-open connection to the engine.
struct Http { port: u16, s: Option<BufReader<TcpStream>> }
impl Http {
    /// Sends `len` bytes of `body` straight from where they are (a photo is never held in this program's memory).
    fn send(&mut self, head: &str, body: &mut dyn Read, len: u64) -> std::io::Result<(u16, Vec<u8>)> {
        if self.s.is_none() {
            let s = TcpStream::connect(("127.0.0.1", self.port))?;
            s.set_nodelay(true)?; s.set_read_timeout(Some(Duration::from_secs(60)))?;
            self.s = Some(BufReader::new(s));
        }
        let r = self.go(head, body, len);
        if r.is_err() { self.s = None }
        r
    }
    fn go(&mut self, head: &str, body: &mut dyn Read, len: u64) -> std::io::Result<(u16, Vec<u8>)> {
        let s = self.s.as_mut().unwrap();
        let bad = |m: &str| std::io::Error::other(m.to_string());
        write!(s.get_mut(), "{head} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {len}\r\nX-Max-Faces: 40\r\n\r\n")?;
        if std::io::copy(&mut body.take(len), s.get_mut())? != len { return Err(bad("the photo changed while it was read")) }
        let mut l = String::new();
        s.read_line(&mut l)?;
        let code = l.split(' ').nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| bad("no answer"))?;
        let (mut n, mut close) = (0usize, false);
        loop {
            l.clear();
            if s.read_line(&mut l)? <= 2 { break }
            let x = l.to_ascii_lowercase();
            if let Some(v) = x.strip_prefix("content-length:") { n = v.trim().parse().map_err(|_| bad("bad answer"))? }
            if x.starts_with("connection:") && x.contains("close") { close = true }
        }
        if n > 64 << 20 { return Err(bad("bad answer")) }
        let mut b = vec![0; n];
        s.read_exact(&mut b)?;
        if close { self.s = None }
        Ok((code, b))
    }
}

fn check(port: u16) -> Result<String, String> {
    let (code, b) = Http { port, s: None }.send("GET /v1/health", &mut std::io::empty(), 0).map_err(|e| e.to_string())?;
    let j: serde_json::Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
    if code != 200 || j["app"] != "nestgallery-face" || j["model_id"] != "adaface_ir101_gpu_from_int8:v1" { return Err("not the face engine".into()) }
    let p = j["provider"].as_str().unwrap_or("?");
    Ok(if p == "CUDAExecutionProvider" { "NVIDIA GPU (CUDA)".into() } else { format!("{p}, not the NVIDIA GPU") })
}

fn parse(code: u16, b: &[u8]) -> Result<Vec<NewFace>, String> {
    if code == 422 { return Ok(vec![]) }                                             // not a picture it can read: no faces
    if code != 200 { return Err(format!("The face engine answered {code}: {}", String::from_utf8_lossy(&b[..b.len().min(120)]))) }
    const F: usize = 4 + 10 + 2 + DIM;
    let n = b.get(..4).map(|x| i32::from_le_bytes(x.try_into().unwrap())).unwrap_or(-1);
    if n < 0 || b.len() != 4 + n as usize * F * 4 { return Err("The face engine sent an incomplete answer".into()) }
    Ok(b[4..].chunks_exact(F * 4).map(|c| {
        let v: Vec<f32> = c.chunks_exact(4).map(|x| f32::from_le_bytes(x.try_into().unwrap())).collect();
        NewFace { rect: v[..4].try_into().unwrap(), landmarks: v[4..14].try_into().unwrap(), quality: v[14], emb: v[16..].to_vec() }
    }).collect())
}
fn analyze(h: &mut Http, path: &str) -> Result<Vec<NewFace>, String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    let (code, b) = if matches!(ext(path).as_str(), "jpg" | "jpeg" | "png" | "webp") && len <= 38 << 20 {
        let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        h.send("POST /v1/analyze", &mut f, len)
    } else {
        let Some(j) = img::decode_fit(path, 1600, 1600).and_then(|p| p.jpeg(90, [0, 0, 0])) else { return Ok(vec![]) };
        h.send("POST /v1/analyze", &mut &j[..], j.len() as u64)
    }.map_err(|e| e.to_string())?;
    parse(code, &b)
}

// ---- scanning ------------------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Default, PartialEq)]
pub enum Status { #[default] Idle, Scanning { done: usize, total: usize, faces: usize, name: String, rate: f32 }, Grouping(usize), Done { photos: usize, faces: usize } }
static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
/// Changes whenever people, names or photos may have changed.
pub static REVISION: AtomicU64 = AtomicU64::new(1);
static CANCEL: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// One change of the face data at a time (scan, regrouping, corrections).
static WORK: Mutex<()> = Mutex::new(());
static LABEL: Mutex<Option<String>> = Mutex::new(None);
pub fn status() -> Status { lock(&STATUS).clone() }
fn set(s: Status) { *lock(&STATUS) = s; repaint() }
pub fn label() -> Option<String> { lock(&LABEL).clone() }
pub fn scanning() -> bool { RUNNING.load(SeqCst) }
pub fn paused() -> bool { PAUSED.load(SeqCst) }
pub fn pause(on: bool) { PAUSED.store(on, SeqCst); repaint() }
pub fn stop() { CANCEL.store(true, SeqCst); PAUSED.store(false, SeqCst) }
pub fn changed() { REVISION.fetch_add(1, SeqCst); repaint() }

const ALGO: &str = "avg-linkage-v2";

/// Runs `f` as the one scan / regrouping at a time.
fn job(f: impl FnOnce() -> Status + Send + 'static) {
    if RUNNING.swap(true, SeqCst) { return pause(false) }
    CANCEL.store(false, SeqCst); PAUSED.store(false, SeqCst);
    spawn("face-scan", move || {
        let s = { let _w = lock(&WORK); f() };
        RUNNING.store(false, SeqCst);
        changed();
        set(s.clone());
        if s != Status::Idle { std::thread::sleep(Duration::from_millis(2500)); let mut n = lock(&STATUS); if *n == s { *n = Status::Idle; drop(n); repaint() } }
    });
}

/// Scans the photos of `files` that are new or changed, then groups everyone.
pub fn scan(files: Vec<String>, folder: String) {
    set(Status::Scanning { done: 0, total: 0, faces: 0, name: "Preparing…".into(), rate: 0.0 });
    job(move || {
        let r = run_scan(files, &folder);
        let (n, faces) = match r { Ok(x) => x, Err(e) => { *lock(&LABEL) = Some(format!("The scan could not run: {e}")); if !CANCEL.load(SeqCst) { toast(e) } (0, 0) } };
        // stopped by the user: what was saved is still grouped, unless an unmount regroups right after
        let stopped = CANCEL.swap(false, SeqCst);
        if MOUNTS.load(SeqCst) { fdb::set_meta("grouped_scope", "?") } else if n > 0 || !grouping_current() { group(false) }
        if stopped || n == 0 { if !stopped && label().is_none_or(|l| !l.starts_with("The scan")) { toast("Everything was already scanned") } Status::Idle } else { Status::Done { photos: n, faces } }
    });
}

fn run_scan(files: Vec<String>, folder: &str) -> Result<(usize, usize), String> {
    let known = fdb::indexed(&Scope::of(folder)).map_err(|e| e.to_string())?;
    // photos inside archives are browse-only here: scanning would unpack every one of them
    let todo: Vec<(String, i64, u64)> = files.into_iter().filter(|f| matches!(ext(f).as_str(), "jpg" | "jpeg" | "png" | "webp" | "heic" | "heif" | "bmp") && !crate::rpa::is_virtual(f))
        .filter_map(|f| { let s = stat(&f)?; (known.get(&f) != Some(&s)).then_some((f, s.0, s.1)) }).collect();
    drop(known);
    let total = todo.len();
    if total == 0 { *lock(&LABEL) = None; return Ok((0, 0)) }
    set(Status::Scanning { done: 0, total, faces: 0, name: "Starting the face engine…".into(), rate: 0.0 });
    let (port, health) = engine()?;
    *lock(&LABEL) = Some(health);
    let next = AtomicUsize::new(0);
    let (failed, error) = (AtomicUsize::new(0), Mutex::new(String::new()));
    let (tx, rx) = std::sync::mpsc::sync_channel::<Scanned>(64);
    let begun = Instant::now();
    let (mut done, mut faces) = (0, 0);
    let mut saved = Ok(());
    std::thread::scope(|sc| {
        // many photos on their way at once keep the graphics card busy; each worker only waits, so it needs little stack
        for _ in 0..24usize.min(total) {
            let tx = tx.clone();
            let (next, todo, failed, error) = (&next, &todo, &failed, &error);
            let _ = std::thread::Builder::new().stack_size(512 << 10).spawn_scoped(sc, move || {
                let mut h = Http { port, s: None };
                loop {
                    while PAUSED.load(SeqCst) && !CANCEL.load(SeqCst) { std::thread::sleep(Duration::from_millis(100)) }
                    let i = next.fetch_add(1, SeqCst);
                    if i >= todo.len() || CANCEL.load(SeqCst) { break }
                    let (path, modified, size) = &todo[i];
                    let r = analyze(&mut h, path).or_else(|_| { std::thread::sleep(Duration::from_millis(200)); analyze(&mut h, path) });
                    match r {
                        Ok(f) => if tx.send(Scanned { path: path.clone(), modified: *modified, size: *size, faces: f }).is_err() { break },
                        Err(e) => {                                                          // left for the next scan
                            *lock(error) = e;
                            if failed.fetch_add(1, SeqCst) > 50 && lock(&ENGINE).as_mut().is_none_or(|e| !matches!(e.child.try_wait(), Ok(None))) { break }
                        }
                    }
                }
            });
        }
        drop(tx);
        while let Ok(first) = rx.recv() {
            let mut batch = vec![first];
            while batch.len() < 32 { match rx.try_recv() { Ok(x) => batch.push(x), Err(_) => break } }
            if let Err(e) = fdb::save(&batch) { saved = Err(e.to_string()); CANCEL.store(true, SeqCst); break }
            done += batch.len(); faces += batch.iter().map(|b| b.faces.len()).sum::<usize>();
            set(Status::Scanning { done, total, faces, name: file_name(&batch.last().unwrap().path).into(), rate: done as f32 / begun.elapsed().as_secs_f32().max(0.001) });
        }
        drop(rx);
    });
    saved?;
    let n = failed.load(SeqCst);
    if n > 0 { *lock(&LABEL) = Some(format!("{n} photos could not be analysed and will be tried again by the next scan ({})", lock(&error).chars().take(120).collect::<String>())) }
    Ok((done, faces))
}

/// The mounted folders that hold scanned faces: people are regrouped when this changes.
fn grouped_scope() -> String {
    let mut v: Vec<String> = mount::folders().into_iter().filter(|f| fdb::stats(Some(&Scope::of(f))).faces > 0).collect();
    v.sort();
    v.join("\n")
}
fn grouping_current() -> bool { fdb::meta("cluster_algo").as_deref() == Some(ALGO) && fdb::meta("grouped_scope").unwrap_or_default() == grouped_scope() }

fn group(rebuild: bool) {
    set(Status::Grouping(0));
    let go = || -> rusqlite::Result<()> {
        let sc = Scope::library();
        fdb::set_meta("grouped_scope", "?");                                             // until it is done: an interrupted run is repeated
        let current = fdb::meta("cluster_algo").as_deref() == Some(ALGO);
        if rebuild || !current { fdb::unassign_unnamed(current.then_some(&sc))?; fdb::set_meta("cluster_algo", ALGO) }
        let store = Store::load(&sc)?;
        let rules = Rules { named: fdb::named(), kept: fdb::kept(), not_same: fdb::not_same(), rejected: fdb::rejections() };
        // ids only ever grow, so a remembered correction can never point at a different, later person
        let first = fdb::max_person().max(fdb::meta("max_person_id").and_then(|v| v.parse().ok()).unwrap_or(0)) + 1;
        let last = AtomicUsize::new(0);
        let Some(g) = cluster::group(&store, &rules, first, &CANCEL, &|p| if p > last.fetch_max(p, SeqCst) { set(Status::Grouping(p)) }) else { return Ok(()) };
        drop(store);
        fdb::apply(&g.changed, &g.people)?;
        fdb::set_meta("max_person_id", &(g.next_id - 1).to_string());
        fdb::fix_covers(&sc)?;
        fdb::set_meta("grouped_scope", &grouped_scope());
        Ok(())
    };
    if let Err(e) = go() { toast(format!("Grouping failed: {e}")) }
}
/// Everyone without a name is grouped from scratch.
pub fn regroup() { if !scanning() { set(Status::Grouping(0)); job(|| { group(true); Status::Idle }) } }

static MOUNTS: AtomicBool = AtomicBool::new(false);
/// Folders were mounted or unmounted: only faces of mounted folders are used, so people are regrouped if that changed anything.
pub fn mounts_changed(removed: bool) {
    if removed && scanning() { MOUNTS.store(true, SeqCst); stop() }
    changed();
    spawn("face-mounts", || {
        while scanning() { std::thread::sleep(Duration::from_millis(50)) }
        MOUNTS.store(false, SeqCst);
        if fdb::stats(None).faces == 0 { return }
        if fdb::stats(Some(&Scope::library())).faces > 0 && !grouping_current() { job(|| { group(false); Status::Idle }) }
        else { let _ = fdb::fix_covers(&Scope::library()); changed() }
    });
}

// ---- corrections ---------------------------------------------------------------------------------------------------------------------------------

/// A correction, off the UI thread and never at the same time as a grouping run.
fn correct(f: impl FnOnce() -> rusqlite::Result<()> + Send + 'static) {
    spawn("face-edit", move || {
        let _w = lock(&WORK);
        if let Err(e) = f().and_then(|_| fdb::fix_covers(&Scope::library())) { toast(format!("That didn't work: {e}")) }
        changed();
    });
}
pub fn rename(id: i64, name: String) { if let Err(e) = fdb::rename(id, &name) { toast(format!("Couldn't rename: {e}")) } changed() }
pub fn merge(target: i64, sources: Vec<i64>) { correct(move || fdb::merge(target, &sources)) }
pub fn not_this_person(id: i64, photos: Vec<String>) { correct(move || fdb::remove_photos(id, &photos)) }
pub fn dismiss_person(id: i64) { correct(move || fdb::dismiss(id)) }
/// The answer to "Same person?": merged into the named one, else the bigger one; or remembered as different.
pub fn answer(a: Person, b: Person, same: bool) {
    if !same { return correct(move || fdb::mark_not_same(a.id, b.id)) }
    let named = |p: &Person| !p.name.starts_with("Person ");
    let t = if named(&a) != named(&b) { if named(&a) { a.id } else { b.id } } else if a.count >= b.count { a.id } else { b.id };
    merge(t, vec![a.id, b.id]);
}
pub fn questions(folder: &str) -> Vec<(Person, Person)> {
    let sc = Scope::of(folder);
    let vis: HashMap<i64, Person> = fdb::people_in(&sc).unwrap_or_default().into_iter().map(|p| (p.id, p)).collect();
    if vis.len() < 2 { return vec![] }
    let ids: HashSet<i64> = vis.keys().copied().collect();
    let Ok(s) = Store::load(&Scope::library()) else { return vec![] };
    cluster::suggest_merges(&s, &ids, &fdb::named(), &fdb::not_same()).into_iter().map(|(a, b, _)| (vis[&a].clone(), vis[&b].clone())).collect()
}
pub fn stats(folder: &str) -> Stats { fdb::stats(Some(&Scope::of(folder))) }

pub fn paths_moved(m: &[(String, String)]) { let _w = lock(&WORK); if let Err(e) = fdb::move_paths(m) { toast(format!("Face data could not follow the files: {e}")) } drop(_w); changed() }
pub fn paths_deleted(p: Vec<String>) { correct(move || fdb::forget(&p)) }

// ---- covers -------------------------------------------------------------------------------------------------------------------------------------------

fn thumb_dir() -> PathBuf { data_dir().join("face_thumbs") }
/// A person's cover: a 128 px crop kept as a file, made when first shown.
pub fn cover(face: i64) -> Option<Pic> {
    let f = thumb_dir().join(format!("f{face}.jpg"));
    if let Some(p) = f.to_str().filter(|_| f.is_file()).and_then(|f| img::decode_cover(f, 128)) { return Some(p) }
    let (path, lm) = fdb::face_location(face)?;
    let c = img::face_crop(&img::decode_cover(&path, 800)?, &lm, 128);
    let _ = std::fs::create_dir_all(thumb_dir());
    let _ = std::fs::write(&f, c.jpeg(85, [0, 0, 0])?);
    Some(c)
}
pub fn data_bytes() -> (u64, u64) { (fdb::file_bytes("nest_faces.db"), img::dir_bytes(&thumb_dir())) }
pub fn delete_data(folder: Option<String>) -> Result<(), String> {
    if scanning() { return Err("Wait until the scan is finished".into()) }
    let _w = lock(&WORK);
    match &folder {
        Some(f) => for id in fdb::delete_folder(f).map_err(|e| e.to_string())? { let _ = std::fs::remove_file(thumb_dir().join(format!("f{id}.jpg"))); },
        None => { fdb::clear().map_err(|e| e.to_string())?; let _ = std::fs::remove_dir_all(thumb_dir()); }
    }
    let _ = fdb::fix_covers(&Scope::library());
    fdb::vacuum(&fdb::db());
    changed();
    Ok(())
}

// ---- find by face ----------------------------------------------------------------------------------------------------------------------------------------

/// The faces in a photo, as (crop, embedding), the engine's best first. Blocking.
pub fn faces_in(path: &str) -> Result<Vec<(Pic, Vec<f32>)>, String> {
    if !crate::rpa::ensure(path) { return Err("Couldn't open this photo".into()) }
    CANCEL.store(CANCEL.load(SeqCst) && scanning(), SeqCst);
    let (port, _) = engine()?;
    let found = analyze(&mut Http { port, s: None }, path)?;
    if found.is_empty() { return Ok(vec![]) }
    let p = img::decode_fit(path, 1600, 1600).ok_or("Couldn't open this photo")?;
    Ok(found.into_iter().take(12).map(|f| (img::face_crop(&p, &f.landmarks, 112), f.emb)).collect())
}
#[derive(Clone, Default)]
pub struct Found { pub photos: Vec<(String, f32)>, pub people: Vec<(Person, f32)> }
pub fn find(face: &[f32], folder: &str, min: f32) -> Found {
    let sc = Scope::of(folder);
    let Ok(s) = Store::load(&sc) else { return Found::default() };
    let vis: HashMap<i64, Person> = fdb::people_in(&sc).unwrap_or_default().into_iter().map(|p| (p.id, p)).collect();
    let people = cluster::likely_people(&s, face, &vis.keys().copied().collect(), MATCH_POSSIBLE).into_iter().take(6).map(|(p, x)| (vis[&p].clone(), x)).collect();
    Found { photos: cluster::search(&s, face, min, 300), people }
}
