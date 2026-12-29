//! Pictures on screen: loaded off the UI thread at exactly the size they are shown, kept within a small budget.
use crate::base::*;
use crate::img::Pic;
use crate::raster::Tex;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, LazyLock, Mutex};

/// What drawing needs of a texture.
pub struct View<'a> { pub w: usize, pub h: usize, pub px: &'a [u32], pub opaque: bool }
pub type Loader = Box<dyn FnOnce() -> Option<Pic> + Send>;

/// `size`: what the picture was made for; another wanted size replaces it, shown stretched until the new one is there.
struct Slot { tex: Option<Arc<Tex>>, id: u64, size: u64, used: u64, asked: Option<u64>, failed: bool }
#[derive(Default)]
struct Cache { slots: HashMap<u64, Slot>, queue: Vec<(u64, u64, Loader, u64)>, ids: HashMap<u64, u64>, bytes: usize, workers: usize }
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
static MORE: Condvar = Condvar::new();
static FRAME: AtomicU64 = AtomicU64::new(1);
static NEXT: AtomicU64 = AtomicU64::new(16);
/// About three windows full of pixels: what is on screen, and a page either way.
pub static BUDGET: AtomicUsize = AtomicUsize::new(24 << 20);
/// The playing video's texture: read straight from the player's frame.
pub const VIDEO: u64 = 1;
pub static PLAYER: Mutex<Option<std::sync::Weak<crate::vlc::Player>>> = Mutex::new(None);

#[derive(Clone)]
pub struct Shown { pub id: egui::TextureId, pub w: usize, pub h: usize }

pub enum Got { Ready(Shown), Wait, Failed }

/// The picture for `key` in `size`; asks for it to be loaded when it isn't there.
pub fn get(key: u64, size: u64, load: impl FnOnce() -> Option<Pic> + Send + 'static) -> Got {
    let frame = FRAME.load(SeqCst);
    let mut c = lock(&CACHE);
    let s = c.slots.entry(key).or_insert_with(|| Slot { tex: None, id: NEXT.fetch_add(1, SeqCst), size: 0, used: frame, asked: None, failed: false });
    s.used = frame;
    if s.failed && s.size == size { return Got::Failed }
    let shown = s.tex.as_ref().map(|t| Shown { id: egui::TextureId::User(s.id), w: t.w, h: t.h });
    if s.size != size && s.asked != Some(size) {
        s.asked = Some(size);
        c.queue.push((key, size, Box::new(load), frame));
        let most = std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(2).clamp(2, 6);
        if c.workers < most && c.workers < c.queue.len() { c.workers += 1; spawn("pictures", work) }
        MORE.notify_one();
    }
    match shown { Some(s) => Got::Ready(s), None => Got::Wait }
}

/// Loads the newest frame's wishes first, in the order they were drawn; what has scrolled away meanwhile isn't loaded at all.
fn work() {
    let mut c = lock(&CACHE);
    loop {
        let newest = c.queue.last().map(|q| q.3).unwrap_or(0);
        let at = c.queue.partition_point(|q| q.3 < newest);
        let Some((key, size, load, _)) = (at < c.queue.len()).then(|| c.queue.remove(at)) else {
            let (g, t) = MORE.wait_timeout(c, std::time::Duration::from_secs(3)).unwrap_or_else(|e| e.into_inner());
            c = g;
            if t.timed_out() && c.queue.is_empty() { c.workers -= 1; return }
            continue;
        };
        let now = FRAME.load(SeqCst);
        match c.slots.get_mut(&key) {
            Some(s) if s.asked != Some(size) => continue,                     // wanted in another size by now
            Some(s) if s.used + 3 < now => { s.asked = None; if s.tex.is_none() { c.slots.remove(&key); } continue }
            None => continue,
            _ => {}
        }
        drop(c);
        let t = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load)).ok().flatten().filter(|p| p.w > 0 && p.h > 0).map(|p| Arc::new(Tex::new(p)));
        c = lock(&CACHE);
        let Cache { slots, ids, bytes, .. } = &mut *c;
        if let Some(s) = slots.get_mut(&key) && s.asked == Some(size) {
            s.asked = None; s.size = size; s.failed = t.is_none();
            if let Some(old) = &s.tex { *bytes -= old.bytes() }
            if let Some(t) = &t { *bytes += t.bytes(); ids.insert(s.id, key); }
            s.tex = t;
        }
        drop(c);
        repaint();
        c = lock(&CACHE);
    }
}

/// Once per drawn frame: drops what hasn't been shown for longest when over budget.
pub fn next_frame() {
    let now = FRAME.fetch_add(1, SeqCst);
    let mut c = lock(&CACHE);
    let budget = BUDGET.load(SeqCst);
    if c.bytes > budget || c.slots.len() > 4000 {
        let mut old: Vec<(u64, u64)> = c.slots.iter().filter(|(_, s)| s.used + 1 < now).map(|(k, s)| (s.used, *k)).collect();
        old.sort_unstable();
        for (_, k) in old { if c.bytes <= budget * 3 / 4 && c.slots.len() < 2000 { break } drop_slot(&mut c, k) }
    }
}
fn drop_slot(c: &mut Cache, key: u64) { if let Some(s) = c.slots.remove(&key) { c.ids.remove(&s.id); if let Some(t) = s.tex { c.bytes -= t.bytes() } } }
/// Forgets one picture at once (a big one that was left).
pub fn forget(key: u64) { drop_slot(&mut lock(&CACHE), key) }
/// A hidden or minimised window needs no pictures.
pub fn clear() { let mut c = lock(&CACHE); c.slots.clear(); c.ids.clear(); c.queue.clear(); c.bytes = 0 }
pub fn bytes_used() -> usize { lock(&CACHE).bytes }

/// Shows a picture that is already in memory (an animation's frame).
pub fn put(key: u64, p: Pic) -> Shown {
    let t = Arc::new(Tex::new(p));
    let mut c = lock(&CACHE);
    let used = FRAME.load(SeqCst);
    let Cache { slots, ids, bytes, .. } = &mut *c;
    let s = slots.entry(key).or_insert_with(|| Slot { tex: None, id: NEXT.fetch_add(1, SeqCst), size: 1, used, asked: None, failed: false });
    if let Some(o) = &s.tex { *bytes -= o.bytes() }
    *bytes += t.bytes(); s.used = used; s.size = 1; s.failed = false;
    ids.insert(s.id, key);
    let r = Shown { id: egui::TextureId::User(s.id), w: t.w, h: t.h };
    s.tex = Some(t);
    r
}
pub fn current(key: u64) -> Option<Shown> {
    let mut c = lock(&CACHE);
    let s = c.slots.get_mut(&key)?;
    s.used = FRAME.load(SeqCst);
    s.tex.as_ref().map(|t| Shown { id: egui::TextureId::User(s.id), w: t.w, h: t.h })
}

/// Runs `f` with the named textures; the video's frame stays locked meanwhile.
pub fn with<R>(ids: &HashSet<u64>, f: impl FnOnce(&HashMap<u64, View>) -> R) -> R {
    let held: Vec<(u64, Arc<Tex>)> = { let c = lock(&CACHE); ids.iter().filter_map(|i| Some((*i, c.slots.get(c.ids.get(i)?)?.tex.clone()?))).collect() };
    let mut m: HashMap<u64, View> = held.iter().map(|(i, t)| (*i, View { w: t.w, h: t.h, px: &t.px, opaque: t.opaque })).collect();
    let player = if ids.contains(&VIDEO) { lock(&PLAYER).as_ref().and_then(|p| p.upgrade()) } else { None };
    let frame = player.as_ref().map(|p| p.frame());
    if let Some(f) = &frame && f.w > 0 { m.insert(VIDEO, View { w: f.w, h: f.h, px: &f.px, opaque: true }); }
    f(&m)
}
