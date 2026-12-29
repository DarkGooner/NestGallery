//! Videos through LibVLC 3 (LGPL, the bundled VLC folder). VLC is only in memory while a video plays; still frames
//! for thumbnails come from a helper process that ends when idle.
use crate::base::*;
use crate::img::Pic;
use libloading::{Library, Symbol};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

type P = *mut c_void;
macro_rules! api { ($($name:ident($($a:ty),*) $(-> $r:ty)?;)*) => {
    #[allow(non_snake_case)] struct Api { $($name: unsafe extern "C" fn($($a),*) $(-> $r)?,)* }
    impl Api { unsafe fn load(l: &'static Library) -> Result<Api, libloading::Error> { unsafe { Ok(Api { $($name: { let s: Symbol<unsafe extern "C" fn($($a),*) $(-> $r)?> = l.get(concat!("libvlc_", stringify!($name)).as_bytes())?; *s },)* }) } } }
} }
type LockCb = unsafe extern "C" fn(P, *mut P) -> P;
type UnlockCb = unsafe extern "C" fn(P, P, *const P);
type DisplayCb = unsafe extern "C" fn(P, P);
type SetupCb = unsafe extern "C" fn(*mut P, *mut c_char, *mut u32, *mut u32, *mut u32, *mut u32) -> u32;
type CleanupCb = unsafe extern "C" fn(P);
type EventCb = unsafe extern "C" fn(*const c_int, P);
api! {
    new(c_int, *const *const c_char) -> P;
    release(P);
    media_new_path(P, *const c_char) -> P;
    media_add_option(P, *const c_char);
    media_release(P);
    media_get_duration(P) -> i64;
    media_parse_with_options(P, c_int, c_int) -> c_int;
    media_get_parsed_status(P) -> c_int;
    media_tracks_get(P, *mut *mut *mut u8) -> u32;
    media_tracks_release(*mut *mut u8, u32);
    media_player_new(P) -> P;
    media_player_release(P);
    media_player_set_media(P, P);
    media_player_play(P) -> c_int;
    media_player_set_pause(P, c_int);
    media_player_stop(P);
    media_player_is_playing(P) -> c_int;
    media_player_get_time(P) -> i64;
    media_player_set_time(P, i64);
    media_player_get_length(P) -> i64;
    media_player_set_rate(P, f32) -> c_int;
    audio_set_volume(P, c_int) -> c_int;
    audio_get_track_description(P) -> *mut TrackDesc;
    audio_get_track(P) -> c_int;
    audio_set_track(P, c_int) -> c_int;
    video_get_spu_description(P) -> *mut TrackDesc;
    video_get_spu(P) -> c_int;
    video_set_spu(P, c_int) -> c_int;
    track_description_list_release(*mut TrackDesc);
    media_player_event_manager(P) -> P;
    event_attach(P, c_int, EventCb, P) -> c_int;
    video_set_callbacks(P, LockCb, Option<UnlockCb>, DisplayCb, P);
    video_set_format_callbacks(P, SetupCb, Option<CleanupCb>);
}
#[repr(C)] struct TrackDesc { id: c_int, name: *const c_char, next: *mut TrackDesc }

fn api() -> Result<&'static Api, String> {
    static A: LazyLock<Result<Api, String>> = LazyLock::new(|| unsafe {
        #[cfg(windows)] let l = {
            use libloading::os::windows::*;
            // its own folder first, so libvlccore.dll next to it is found
            Library::load_with_flags(resource("vlc").join("libvlc.dll"), LOAD_WITH_ALTERED_SEARCH_PATH).map(|l| self::Library::from(l))
        };
        #[cfg(not(windows))] let l = Library::new("libvlc.so.5");
        let l = l.map_err(|e| format!("VLC could not be loaded: {e}"))?;
        Api::load(Box::leak(Box::new(l))).map_err(|e| e.to_string())
    });
    A.as_ref().map_err(|e| e.clone())
}

/// VLC itself; released when the last player is gone.
struct Vlc { a: &'static Api, p: P }
unsafe impl Send for Vlc {} unsafe impl Sync for Vlc {}
impl Drop for Vlc { fn drop(&mut self) { unsafe { (self.a.release)(self.p) } } }
fn vlc() -> Result<Arc<Vlc>, String> {
    static V: Mutex<std::sync::Weak<Vlc>> = Mutex::new(std::sync::Weak::new());
    let mut v = lock(&V);
    if let Some(x) = v.upgrade() { return Ok(x) }
    let a = api()?;
    let args: Vec<CString> = ["--quiet", "--no-video-title-show", "--no-snapshot-preview", "--audio-time-stretch", "--sub-autodetect-file", "--no-lua"].iter().map(|s| CString::new(*s).unwrap()).collect();
    let ptrs: Vec<_> = args.iter().map(|s| s.as_ptr()).collect();
    let mut p = unsafe { (a.new)(ptrs.len() as c_int, ptrs.as_ptr()) };
    if p.is_null() { p = unsafe { (a.new)(0, std::ptr::null()) } }
    if p.is_null() { return Err("VLC could not start".into()) }
    let x = Arc::new(Vlc { a, p });
    *v = Arc::downgrade(&x);
    Ok(x)
}
pub fn check() -> Result<(), String> { vlc().map(|_| ()) }

struct Media { v: Arc<Vlc>, p: P }
unsafe impl Send for Media {} unsafe impl Sync for Media {}
impl Drop for Media { fn drop(&mut self) { unsafe { (self.v.a.media_release)(self.p) } } }
#[derive(Clone, Debug, Default)]
pub struct Track { pub kind: i32, pub codec: String, pub w: u32, pub h: u32, pub aspect: f32, pub fps: f64 }
impl Media {
    fn open(v: Arc<Vlc>, path: &str) -> Result<Media, String> {
        let c = CString::new(path).map_err(|e| e.to_string())?;
        let p = unsafe { (v.a.media_new_path)(v.p, c.as_ptr()) };
        if p.is_null() { Err("VLC could not open this file.".into()) } else { Ok(Media { v, p }) }
    }
    fn option(&self, o: &str) { let c = CString::new(o).unwrap(); unsafe { (self.v.a.media_add_option)(self.p, c.as_ptr()) } }
    /// Reads the headers; the length in ms, or 0.
    fn parse(&self, ms: i32) -> i64 {
        unsafe {
            (self.v.a.media_parse_with_options)(self.p, 0, ms);
            let until = Instant::now() + Duration::from_millis(ms as u64);
            while (self.v.a.media_get_parsed_status)(self.p) == 0 && Instant::now() < until { std::thread::sleep(Duration::from_millis(4)) }
            (self.v.a.media_get_duration)(self.p).max(0)
        }
    }
    /// libvlc_media_track_t: codec, original_fourcc, id, type, profile, level, union*, bitrate, language*, description*
    fn tracks(&self) -> Vec<Track> {
        unsafe {
            let mut list: *mut *mut u8 = std::ptr::null_mut();
            let n = (self.v.a.media_tracks_get)(self.p, &mut list);
            let mut out = vec![];
            for i in 0..n as usize {
                let t = *list.add(i);
                let int = |o: usize| (t.add(o) as *const i32).read_unaligned();
                let mut k = Track { kind: int(12), codec: int(0).to_le_bytes().iter().map(|b| *b as char).collect::<String>().trim().to_uppercase(), aspect: 16.0 / 9.0, ..Default::default() };
                if k.kind == 1 {
                    let v = (t.add(24) as *const *const u32).read_unaligned();
                    if !v.is_null() {
                        let g = |i: usize| v.add(i).read_unaligned();
                        (k.h, k.w) = (g(0), g(1));
                        let sar = if g(2) > 0 && g(3) > 0 { g(2) as f32 / g(3) as f32 } else { 1.0 };
                        if k.w > 0 && k.h > 0 { k.aspect = k.w as f32 * sar / k.h as f32 }
                        if g(4) > 0 && g(5) > 0 { k.fps = g(4) as f64 / g(5) as f64 }
                        if g(6) >= 4 { k.aspect = 1.0 / k.aspect; std::mem::swap(&mut k.w, &mut k.h) }              // stored sideways
                    }
                }
                out.push(k);
            }
            if n > 0 { (self.v.a.media_tracks_release)(list, n) }
            out
        }
    }
}

// ---- playing ---------------------------------------------------------------------------------------------------------------------

/// The newest picture, BGRX. One buffer: VLC writes the next picture into it only while nobody draws from it.
#[derive(Default)]
pub struct Frame { pub w: usize, pub h: usize, pub px: Vec<u32>, pub seq: u64 }

struct Shared {
    frame: Mutex<Frame>, back: Mutex<Vec<u32>>, max: (u32, u32), track: Mutex<Option<Track>>, media: Mutex<Option<Arc<Media>>>,
    size: Mutex<(usize, usize)>, ended: AtomicBool, failed: AtomicBool, playing_event: AtomicU64, got: Condvar,
}
pub struct Player { v: Arc<Vlc>, p: usize, s: Arc<Shared>, path: String, pub hardware: bool, muted: bool, repeat: bool, ops: std::sync::mpsc::Sender<Op> }
enum Op { Restart, Stop }

unsafe extern "C" fn on_setup(op: *mut P, chroma: *mut c_char, w: *mut u32, h: *mut u32, pitch: *mut u32, lines: *mut u32) -> u32 {
    unsafe {
        let s = &*(*op as *const Shared);
        let t = lock(&s.media).as_ref().and_then(|m| m.tracks().into_iter().find(|t| t.kind == 1 && t.w > 0));
        // VLC reports the decoder's padded height (1088 for 1080p); the track knows the visible size
        let (vw, vh) = t.as_ref().map(|t| (t.w, t.h)).unwrap_or((*w, *h));
        let k = (s.max.0 as f32 / vw as f32).min(s.max.1 as f32 / vh as f32).min(1.0);
        let (nw, nh) = (((vw as f32 * k).round() as u32).max(2), ((vh as f32 * k).round() as u32).max(2));
        std::ptr::copy_nonoverlapping(b"RV32".as_ptr() as *const c_char, chroma, 4);
        (*w, *h, *pitch, *lines) = (nw, nh, nw * 4, nh);
        *lock(&s.size) = (nw as usize, nh as usize);
        *lock(&s.back) = vec![0; nw as usize * nh as usize + 64];
        *lock(&s.track) = Some(t.unwrap_or(Track { kind: 1, w: vw, h: vh, aspect: vw as f32 / vh as f32, ..Default::default() }));
        1
    }
}
unsafe extern "C" fn on_lock(op: P, planes: *mut P) -> P {
    unsafe { let s = &*(op as *const Shared); let mut b = lock(&s.back); let at = b.as_ptr().align_offset(32); *planes = b.as_mut_ptr().add(at) as P; std::ptr::null_mut() }
}
unsafe extern "C" fn on_display(op: P, _: P) {
    let s = unsafe { &*(op as *const Shared) };
    let (w, h) = *lock(&s.size);
    let b = lock(&s.back);
    if b.len() < w * h + 64 { return }
    let at = b.as_ptr().align_offset(32);                                  // VLC wants 32-byte alignment
    let mut f = lock(&s.frame);
    f.w = w; f.h = h; f.seq += 1;
    f.px.clear(); f.px.extend_from_slice(&b[at..at + w * h]);                     // the back buffer keeps its place: VLC holds the address
    drop(f); drop(b);
    s.got.notify_all();
    repaint();
}
unsafe extern "C" fn on_event(e: *const c_int, op: P) {
    let s = unsafe { &*(op as *const Shared) };
    match unsafe { *e } { 260 => { s.ended.store(false, SeqCst); s.playing_event.fetch_add(1, SeqCst); } 265 => s.ended.store(true, SeqCst), 266 => s.failed.store(true, SeqCst), _ => {} }
    s.got.notify_all();
    repaint();
}

impl Player {
    pub fn open(path: &str, max: (u32, u32), hardware: bool, muted: bool, repeat: bool, start_ms: i64, extra: &[&str]) -> Result<Player, String> {
        let v = vlc()?;
        let s = Arc::new(Shared { frame: Default::default(), back: Default::default(), max, track: Default::default(), media: Default::default(), size: Default::default(), ended: false.into(), failed: false.into(), playing_event: 0.into(), got: Condvar::new() });
        let a = v.a;
        let p = unsafe {
            let p = (a.media_player_new)(v.p);
            if p.is_null() { return Err("VLC could not start a player".into()) }
            let op = Arc::as_ptr(&s) as P;
            (a.video_set_callbacks)(p, on_lock, None, on_display, op);
            (a.video_set_format_callbacks)(p, on_setup, None);
            let em = (a.media_player_event_manager)(p);
            for t in [260, 261, 265, 266] { (a.event_attach)(em, t, on_event, op); }
            p as usize
        };
        // VLC's stop() waits for its threads, so it never runs on the UI thread
        let (ops, rx) = std::sync::mpsc::channel::<Op>();
        let (v2, s2) = (v.clone(), s.clone());
        spawn("vlc-player", move || {
            for op in rx {
                unsafe { (a.media_player_stop)(p as P) }
                match op { Op::Restart => unsafe { (a.media_player_play)(p as P); }, Op::Stop => break }
            }
            unsafe { (a.media_player_release)(p as P) }
            drop(s2); drop(v2);                                             // callbacks can no longer come
        });
        let me = Player { v, p, s, path: path.into(), hardware, muted, repeat, ops };
        me.start(start_ms, extra)?;
        Ok(me)
    }
    fn start(&self, start_ms: i64, extra: &[&str]) -> Result<(), String> {
        let m = Media::open(self.v.clone(), &self.path)?;
        m.option(if self.hardware { ":avcodec-hw=any" } else { ":avcodec-hw=none" });
        m.option(":file-caching=300");
        if self.muted { m.option(":no-audio"); m.option(":no-spu") }
        if self.repeat { m.option(":input-repeat=65535") }
        if start_ms > 0 { m.option(&format!(":start-time={:.3}", start_ms as f64 / 1000.0)) }
        for o in extra { m.option(o) }
        unsafe { (self.v.a.media_player_set_media)(self.p as P, m.p); }
        *lock(&self.s.media) = Some(Arc::new(m));
        if unsafe { (self.v.a.media_player_play)(self.p as P) } != 0 { return Err("VLC could not open this file.".into()) }
        Ok(())
    }
    fn p(&self) -> P { self.p as P }
    pub fn frame(&self) -> std::sync::MutexGuard<'_, Frame> { lock(&self.s.frame) }
    pub fn seq(&self) -> u64 { self.frame().seq }
    pub fn track(&self) -> Option<Track> { lock(&self.s.track).clone() }
    pub fn ended(&self) -> bool { self.s.ended.load(SeqCst) }
    pub fn failed(&self) -> bool { self.s.failed.load(SeqCst) }
    /// Counts how often playing (re)started: volume and speed have to be set again then.
    pub fn starts(&self) -> u64 { self.s.playing_event.load(SeqCst) }
    pub fn playing(&self) -> bool { unsafe { (self.v.a.media_player_is_playing)(self.p()) == 1 } }
    pub fn position(&self) -> i64 { unsafe { (self.v.a.media_player_get_time)(self.p()).max(0) } }
    pub fn duration(&self) -> i64 { unsafe { (self.v.a.media_player_get_length)(self.p()).max(0) } }
    pub fn play(&self) { if self.ended() { self.restart() } else { unsafe { (self.v.a.media_player_play)(self.p()); } } }
    pub fn pause(&self) { unsafe { (self.v.a.media_player_set_pause)(self.p(), 1) } }
    pub fn restart(&self) { self.s.ended.store(false, SeqCst); let _ = self.ops.send(Op::Restart); }
    pub fn seek(&self, ms: i64) { let d = self.duration(); if d > 0 { unsafe { (self.v.a.media_player_set_time)(self.p(), ms.clamp(0, d)) } } }
    pub fn set_rate(&self, r: f32) { unsafe { (self.v.a.media_player_set_rate)(self.p(), r); } }
    pub fn set_volume(&self, percent: i32) { if !self.muted { unsafe { (self.v.a.audio_set_volume)(self.p(), percent); } } }
    fn describe(&self, head: *mut TrackDesc) -> Vec<(i32, String)> {
        let mut out = vec![];
        let mut p = head;
        unsafe {
            while !p.is_null() { let t = &*p; out.push((t.id, if t.name.is_null() { format!("Track {}", t.id) } else { CStr::from_ptr(t.name).to_string_lossy().into_owned() })); p = t.next }
            if !head.is_null() { (self.v.a.track_description_list_release)(head) }
        }
        out
    }
    pub fn audio_tracks(&self) -> (i32, Vec<(i32, String)>) { unsafe { ((self.v.a.audio_get_track)(self.p()), self.describe((self.v.a.audio_get_track_description)(self.p()))) } }
    pub fn subtitles(&self) -> (i32, Vec<(i32, String)>) { unsafe { ((self.v.a.video_get_spu)(self.p()), self.describe((self.v.a.video_get_spu_description)(self.p()))) } }
    pub fn set_audio(&self, id: i32) { unsafe { (self.v.a.audio_set_track)(self.p(), id); } }
    pub fn set_subtitle(&self, id: i32) { unsafe { (self.v.a.video_set_spu)(self.p(), id); } }
}
impl Drop for Player { fn drop(&mut self) { let _ = self.ops.send(Op::Stop); } }

#[derive(Clone, Default)]
pub struct Info { pub w: u32, pub h: u32, pub ms: i64, pub codec: String }
/// What the details window shows. Blocking.
pub fn info(path: &str) -> Option<Info> {
    let m = Media::open(vlc().ok()?, path).ok()?;
    let ms = m.parse(5000);
    let t = m.tracks().into_iter().find(|t| t.kind == 1).unwrap_or_default();
    Some(Info { w: t.w, h: t.h, ms, codec: t.codec })
}

// ---- still frames, in the helper process -------------------------------------------------------------------------------------------

/// A frame from about a tenth into the video (at most 5 s in), its shorter side about `px`, and the video's length.
fn grab_here(path: &str, px: usize) -> Option<(Pic, i64)> {
    let ms = Media::open(vlc().ok()?, path).ok()?.parse(3000);
    let start = if ms > 3000 { (ms / 10).min(5000) } else { 0 };
    let side = px as u32 * 3;
    let pl = Player::open(path, (side, side), false, true, false, start, &[":avcodec-threads=2", ":file-caching=100", ":no-sub-autodetect-file"]).ok()?;
    let mut f = pl.frame();
    let until = Instant::now() + Duration::from_secs(8);
    while f.seq == 0 && !pl.ended() && !pl.failed() && Instant::now() < until { f = pl.s.got.wait_timeout(f, Duration::from_millis(100)).map(|x| x.0).unwrap_or_else(|e| e.into_inner().0) }
    if f.seq == 0 { return None }
    let mut p = Pic { w: f.w, h: f.h, px: Vec::with_capacity(f.w * f.h * 4) };
    for v in &f.px { let [b, g, r, _] = v.to_le_bytes(); p.px.extend_from_slice(&[r, g, b, 255]) }
    let aspect = pl.track().map(|t| t.aspect).unwrap_or(f.w as f32 / f.h as f32) as f64;
    drop(f);
    let (ih, iw) = (p.h as f64, p.h as f64 * aspect);
    let k = (px as f64 / ih.min(iw)).min(1.0);
    Some((p.resized((iw * k).round() as usize, (ih * k).round() as usize, None), ms))
}

/// `NestGallery.exe --video-helper`: "px|path" lines in, "ms w h" + the raw picture out.
pub fn helper_main() {
    let mut out = std::io::stdout().lock();
    for l in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Some((px, path)) = l.split_once('|') else { continue };
        let ok = if px == "0" {
            info(path).map(|i| writeln!(out, "{} 0 0", i.ms))
        } else { grab_here(path, px.parse().unwrap_or(320)).map(|(p, ms)| writeln!(out, "{ms} {} {}", p.w, p.h).and_then(|_| out.write_all(&p.px))) };
        if ok.unwrap_or_else(|| writeln!(out, "-1 0 0")).and_then(|_| out.flush()).is_err() { break }
    }
}

struct Helper { child: std::process::Child, out: BufReader<std::process::ChildStdout>, used: Instant }
impl Drop for Helper { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
static HELPER: Mutex<Option<Helper>> = Mutex::new(None);

fn ask(px: usize, path: &str) -> Option<(Option<Pic>, i64)> {
    if path.contains('\n') { return None }
    let mut slot = lock(&HELPER);
    if slot.is_none() {
        let mut child = command(std::env::current_exe().ok()?).arg("--video-helper").env("NESTGALLERY_HOME", home())
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().ok()?;
        let out = BufReader::new(child.stdout.take()?);
        *slot = Some(Helper { child, out, used: Instant::now() });
        spawn("video-helper-idle", || loop {
            std::thread::sleep(Duration::from_secs(5));
            let mut s = lock(&HELPER);
            if s.as_ref().is_none_or(|h| h.used.elapsed() > Duration::from_secs(8)) { *s = None; break }
        });
    }
    let h = slot.as_mut()?;
    let r = (|| -> std::io::Result<_> {
        writeln!(h.child.stdin.as_mut().unwrap(), "{px}|{path}")?;
        let mut l = String::new();
        if h.out.read_line(&mut l)? == 0 { return Err(std::io::ErrorKind::UnexpectedEof.into()) }
        let n: Vec<i64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let (ms, w, hh) = (*n.first().unwrap_or(&-1), *n.get(1).unwrap_or(&0) as usize, *n.get(2).unwrap_or(&0) as usize);
        let mut p = vec![0; w * hh * 4];
        h.out.read_exact(&mut p)?;
        Ok(((w > 0).then_some(Pic { w, h: hh, px: p }), ms))
    })();
    h.used = Instant::now();
    if r.is_err() { *slot = None }                                          // a file that crashes VLC only takes the helper with it
    r.ok().filter(|r| r.1 >= 0)
}
pub fn grab(path: &str, px: usize) -> Option<Pic> {
    let (p, ms) = ask(px, path)?;
    if ms > 0 { crate::library::learned_duration(path, ms) }
    p
}
pub fn duration(path: &str) -> i64 { ask(0, path).map(|x| x.1).unwrap_or(0) }
