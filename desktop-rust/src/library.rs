//! The gallery's photos and videos: everything under the mounted folders, newest first, kept up to date while the app
//! runs. Dates taken and video lengths are read once and remembered in media.db.
use crate::base::*;
use crate::fsx::{self, Entry};
use crate::img::Exif;
use notify::Watcher;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// `day` counts days since 1970 in local time.
#[derive(Clone)]
pub struct Item { pub e: Entry, pub date: i64, pub ms: u32, pub day: i32 }
pub type Items = Arc<Vec<Item>>;

static ITEMS: Mutex<Option<Items>> = Mutex::new(None);
pub static REVISION: AtomicU64 = AtomicU64::new(1);
/// When the next walk is due (None: nothing to do).
static DUE: Mutex<Option<Instant>> = Mutex::new(None);
static AGAIN: AtomicBool = AtomicBool::new(false);

pub fn items() -> Option<Items> { lock(&ITEMS).clone() }
fn publish(v: Vec<Item>) { *lock(&ITEMS) = Some(Arc::new(v)); REVISION.fetch_add(1, SeqCst); repaint() }
pub fn reload_in(ms: u64) { let at = Instant::now() + Duration::from_millis(ms); *lock(&DUE) = Some(at); AGAIN.store(true, SeqCst) }
/// Reads everything again now.
pub fn refresh() { reload_in(0) }

fn day_of(ms: i64) -> i32 { use chrono::{Datelike, TimeZone}; chrono::Local.timestamp_millis_opt(ms).single().map(|d| d.date_naive().num_days_from_ce() - 719_163).unwrap_or(0) }

pub fn start() {
    spawn("library", || {
        let mut known = Details::open();
        let mut watch = Watch::default();
        let mut seen = 0;
        refresh();
        loop {
            let r = mount::REVISION.load(SeqCst);
            if r != seen {
                seen = r;
                let f = mount::folders();
                // an unmounted folder's photos go at once
                let left: Option<Vec<Item>> = items().map(|v| v.iter().filter(|i| f.iter().any(|m| is_in(&i.e.path, m))).cloned().collect());
                if let Some(l) = left { publish(l) }
                refresh();
            }
            watch.follow();
            let due = lock(&DUE).is_some_and(|d| d <= Instant::now());
            if !due { std::thread::sleep(Duration::from_millis(150)); continue }
            *lock(&DUE) = None;
            AGAIN.store(false, SeqCst);
            let stop = || AGAIN.load(SeqCst) && lock(&DUE).is_some_and(|d| d <= Instant::now()) || mount::REVISION.load(SeqCst) != seen;
            let Some(files) = fsx::walk_library(&mount::folders(), &stop) else { refresh(); continue };
            publish(known.build(&files));
            if known.read(&files, &stop) { publish(known.build(&files)) }
        }
    });
}

/// These files are gone (moved or deleted in the app): shown at once, checked by a walk a little later.
pub fn drop_paths(paths: &[String]) {
    if let Some(v) = items() { publish(v.iter().filter(|i| !paths.iter().any(|p| is_in(&i.e.path, p))).cloned().collect()) }
    reload_in(1500);
}

static LEARNED: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Default::default);
/// A video's length found while making its thumbnail.
pub fn learned_duration(path: &str, ms: i64) { let mut l = lock(&LEARNED); if l.len() < 20_000 { l.insert(path.into(), ms); } }

/// path hash -> (stamp hash, taken, length): the paths themselves are only in the database.
struct Details { db: rusqlite::Connection, rows: HashMap<u64, (u64, i64, u32)> }
impl Details {
    fn stamp(e: &Entry) -> String { format!("{}:{}", e.size, e.modified) }
    fn open() -> Details {
        let db = crate::facedb::open_file("media.db").expect("media database");
        let _ = db.execute_batch("CREATE TABLE IF NOT EXISTS media(path TEXT PRIMARY KEY, stamp TEXT NOT NULL, taken INTEGER NOT NULL, duration INTEGER NOT NULL); PRAGMA user_version=1;");
        let rows = db.prepare("SELECT path,stamp,taken,duration FROM media").and_then(|mut s| s.query_map([], |r| Ok((hash(r.get_ref(0)?.as_str()?), (hash(r.get_ref(1)?.as_str()?), r.get(2)?, r.get::<_, i64>(3)?.clamp(0, u32::MAX as i64) as u32))))?.collect()).unwrap_or_default();
        Details { db, rows }
    }
    fn get(&self, e: &Entry) -> Option<(i64, u32)> { self.rows.get(&hash(&*e.path)).filter(|r| r.0 == hash(Self::stamp(e).as_str())).map(|r| (r.1, r.2)) }
    fn build(&self, files: &[Entry]) -> Vec<Item> {
        let mut v: Vec<Item> = files.iter().map(|e| {
            let k = self.get(e);
            let date = k.map(|k| k.0).filter(|t| *t > 0).unwrap_or(e.modified);
            Item { e: e.clone(), date, ms: k.map(|k| k.1).unwrap_or(0), day: day_of(date) }
        }).collect();
        v.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.e.path.cmp(&b.e.path)));
        v
    }
    /// Reads what isn't known yet; true if anything was added.
    fn read(&mut self, files: &[Entry], stop: &dyn Fn() -> bool) -> bool {
        let photo = |e: &&Entry| matches!(ext(&e.path).as_str(), "jpg" | "jpeg" | "heic" | "heif");
        let todo: Vec<&Entry> = files.iter().filter(|e| (e.is_video() || photo(e)) && self.get(e).is_none()).collect();
        let (videos, photos): (Vec<&Entry>, Vec<&Entry>) = todo.into_iter().partition(|e| e.is_video());
        let mut any = false;
        let mut shown = Instant::now();
        for chunk in photos.chunks(400) {
            if stop() { return any }
            let found: Vec<(i64, i64)> = std::thread::scope(|sc| {
                let t: Vec<_> = chunk.chunks(100).map(|c| sc.spawn(move || c.iter().map(|e| (Exif::read(&e.path).and_then(|x| x.taken()).unwrap_or(0), 0)).collect::<Vec<_>>())).collect();
                t.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
            });
            if found.len() == chunk.len() { self.put(chunk, &found); any = true }
        }
        if any && !videos.is_empty() { publish(self.build(files)) }
        for v in videos {
            if stop() { return any }
            let ms = lock(&LEARNED).remove(&*v.path).unwrap_or_else(|| crate::vlc::duration(&v.path));
            self.put(&[v], &[(0, ms)]); any = true;
            if shown.elapsed() > Duration::from_secs(10) { shown = Instant::now(); publish(self.build(files)) }
        }
        any
    }
    fn put(&mut self, e: &[&Entry], d: &[(i64, i64)]) {
        let Ok(t) = self.db.transaction() else { return };
        for (e, (taken, ms)) in e.iter().zip(d) {
            let s = Self::stamp(e);
            let _ = t.prepare_cached("INSERT OR REPLACE INTO media(path,stamp,taken,duration) VALUES(?,?,?,?)").and_then(|mut q| q.execute(rusqlite::params![&*e.path, s, taken, ms]));
            self.rows.insert(hash(&*e.path), (hash(s.as_str()), *taken, *ms as u32));
        }
        let _ = t.commit();
    }
}

/// Windows tells when anything changes in a mounted folder, also after its drive went away and came back.
#[derive(Default)]
struct Watch { on: HashMap<String, notify::RecommendedWatcher>, tried: Option<Instant>, away: HashSet<String> }
impl Watch {
    fn follow(&mut self) {
        if self.tried.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) { return }
        self.tried = Some(Instant::now());
        let now = mount::folders();
        self.on.retain(|f, _| now.contains(f));
        self.away.retain(|f| now.contains(f));
        for f in now {
            let there = std::path::Path::new(&f).is_dir();
            if !there { if self.away.insert(f.clone()) { self.on.remove(&f); refresh() } continue }
            if self.away.remove(&f) { refresh() }
            if self.on.contains_key(&f) { continue }
            let ours = home().to_path_buf();
            let w = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
                let Ok(e) = e else { return reload_in(1500) };
                if e.kind.is_access() || (!e.paths.is_empty() && e.paths.iter().all(|p| p.starts_with(&ours))) { return }
                reload_in(1500);
                crate::ops::disk_changed();
            }).and_then(|mut w| { w.watch(std::path::Path::new(&f), notify::RecursiveMode::Recursive)?; Ok(w) });
            if let Ok(w) = w { self.on.insert(f, w); }
        }
    }
}

/// A folder's photos, as positions in the list.
pub struct Album { pub path: String, pub name: String, pub items: Vec<u32> }
/// Folders as albums, the one with the newest photo first.
pub fn albums(items: &[Item]) -> Vec<Album> {
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut v: Vec<Album> = vec![];
    for (i, it) in items.iter().enumerate() {
        let d = parent(&it.e.path);
        let k = *at.entry(d).or_insert_with(|| { v.push(Album { path: d.into(), name: if file_name(d).is_empty() { d.into() } else { file_name(d).into() }, items: vec![] }); v.len() - 1 });
        v[k].items.push(i as u32);
    }
    v
}
