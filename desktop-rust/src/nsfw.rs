//! NSFW scan: NudeNet 320n on the processor. The model runs in a helper process, so all of its memory is given back
//! when the scan ends. Results are the earlier version's database, unchanged.
use crate::base::*;
use crate::facedb::{by_folder, open_file, DataFolder};
use crate::fsx::{kind_of, stat, Kind};
use rusqlite::{params, params_from_iter, Connection};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const MODEL: &str = "nudenet-320n:v1";
const SIZE: usize = 320;
const MIN_SCORE: f32 = 0.25;
/// The model's class order.
const CLASSES: [&str; 18] = ["FEMALE_GENITALIA_COVERED", "FACE_FEMALE", "BUTTOCKS_EXPOSED", "FEMALE_BREAST_EXPOSED", "FEMALE_GENITALIA_EXPOSED", "MALE_BREAST_EXPOSED",
    "ANUS_EXPOSED", "FEET_EXPOSED", "BELLY_COVERED", "FEET_COVERED", "ARMPITS_COVERED", "ARMPITS_EXPOSED", "FACE_MALE", "BELLY_EXPOSED", "MALE_GENITALIA_EXPOSED",
    "ANUS_COVERED", "FEMALE_BREAST_COVERED", "BUTTOCKS_COVERED"];
/// The order filters list them in: faces, exposed, covered.
pub const LABELS: [&str; 18] = ["FACE_FEMALE", "FACE_MALE", "FEMALE_BREAST_EXPOSED", "FEMALE_GENITALIA_EXPOSED", "MALE_GENITALIA_EXPOSED", "BUTTOCKS_EXPOSED", "ANUS_EXPOSED",
    "MALE_BREAST_EXPOSED", "BELLY_EXPOSED", "ARMPITS_EXPOSED", "FEET_EXPOSED", "FEMALE_BREAST_COVERED", "FEMALE_GENITALIA_COVERED", "BUTTOCKS_COVERED", "ANUS_COVERED",
    "BELLY_COVERED", "ARMPITS_COVERED", "FEET_COVERED"];
pub const N: usize = LABELS.len();
pub const PRESETS: [f32; 4] = [0.30, DEFAULT_THRESHOLD, 0.60, 0.75];
pub const DEFAULT_THRESHOLD: f32 = 0.45;

pub fn group(l: &str) -> &'static str { if l.starts_with("FACE_") { "Faces" } else if l.ends_with("_EXPOSED") { "Exposed" } else { "Covered" } }
/// Labels describing the same region in mutually exclusive ways: one region keeps only the best of them.
fn nms_group(l: &str) -> &str { if l.starts_with("FACE_") { "FACE" } else if l.contains("_BREAST_") { "BREAST" } else { l.trim_end_matches("_EXPOSED").trim_end_matches("_COVERED") } }
pub fn short_name(l: &str) -> String {
    match l { "FACE_FEMALE" => "Female face".into(), "FACE_MALE" => "Male face".into(), _ => {
        let s = l.trim_end_matches("_EXPOSED").trim_end_matches("_COVERED").to_lowercase().replace('_', " ");
        s[..1].to_uppercase() + &s[1..]
    } }
}
pub fn full_name(l: &str) -> String { if l.starts_with("FACE_") { short_name(l) } else { format!("{} · {}", short_name(l), group(l).to_lowercase()) } }

// ---- the model ------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Detection { pub class: usize, pub score: f32, pub x: i32, pub y: i32, pub w: i32, pub h: i32 }

pub struct Detector { session: ort::session::Session, input: String }
impl Detector {
    pub fn load(threads: usize) -> Result<Detector, String> {
        static LIB: LazyLock<Result<(), String>> = LazyLock::new(|| {
            let lib = std::env::var("ORT_DYLIB_PATH").unwrap_or_else(|_| resource("onnxruntime.dll").to_string_lossy().into_owned());
            if !std::path::Path::new(&lib).is_file() { return Err(format!("{lib} is missing")) }
            // the C++ runtime next to it is used only when Windows looks there too; loaded once, the same file is found again
            #[cfg(windows)] {
                use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
                match unsafe { Library::load_with_flags(&lib, LOAD_WITH_ALTERED_SEARCH_PATH) } { Ok(l) => std::mem::forget(l), Err(e) => return Err(format!("{lib}: {e}")) }
            }
            ort::init_from(lib).commit().map(|_| ()).map_err(|e| e.to_string())
        });
        LIB.clone()?;
        let model = resource("assets/nudenet_320n.onnx");
        let open = || -> ort::Result<_> { ort::session::Session::builder()?.with_intra_threads(threads)?.with_inter_threads(1)?.with_memory_pattern(false)?.commit_from_file(&model) };
        let session = open().map_err(|e| e.to_string())?;
        let input = session.inputs[0].name.clone();
        if session.outputs.len() != 3 { return Err("unexpected NSFW model".into()) }
        Ok(Detector { session, input })
    }

    /// Boxes in pixels of the original `width` x `height`.
    pub fn detect(&mut self, src: &crate::img::Pic, width: usize, height: usize) -> Result<Vec<Detection>, String> {
        let k = SIZE as f32 / src.w.max(src.h) as f32;
        let (w, h) = (((src.w as f32 * k).round() as usize).clamp(1, SIZE), ((src.h as f32 * k).round() as usize).clamp(1, SIZE));
        let scaled; let p = if (w, h) == (src.w, src.h) { src } else { scaled = src.resized(w, h, None); &scaled };
        let (cw, ch) = (w.div_ceil(32) * 32, h.div_ceil(32) * 32);              // padded (black) only to a multiple of 32
        let plane = cw * ch;
        let mut data = vec![0f32; 3 * plane];
        for y in 0..h { for x in 0..w { for c in 0..3 { data[c * plane + y * cw + x] = p.px[(y * w + x) * 4 + c] as f32 / 255.0 } } }
        let run = |s: &mut ort::session::Session, name: &str| -> ort::Result<Vec<(Vec<f32>, usize, usize)>> {
            let t = ort::value::Tensor::from_array(([1usize, 3, ch, cw], data))?;
            let out = s.run(ort::inputs![name => t])?;
            let mut maps = vec![];
            for (_, v) in out.iter() { let (shape, d) = v.try_extract_tensor::<f32>()?; maps.push((d.to_vec(), shape[2] as usize, shape[3] as usize)) }
            Ok(maps)
        };
        let maps = run(&mut self.session, &self.input).map_err(|e| e.to_string())?;
        Ok(decode(&maps, ch, (w, h), (width, height)))
    }
}

/// The YOLOv8 head: class scores (sigmoid) and boxes as distances to the four sides, each an average over 16 bins.
fn decode(maps: &[(Vec<f32>, usize, usize)], input_h: usize, content: (usize, usize), orig: (usize, usize)) -> Vec<Detection> {
    struct Cand { class: usize, score: f32, b: [f32; 4] }
    let nc = CLASSES.len();
    let (fx, fy) = (orig.0 as f32 / content.0 as f32, orig.1 as f32 / content.1 as f32);
    let mut cands = vec![];
    for (m, h, w) in maps {
        let hw = h * w;
        if m.len() < (64 + nc) * hw { continue }
        let stride = input_h as f32 / *h as f32;
        for p in 0..hw {
            let (mut class, mut logit) = (0, f32::MIN);
            for c in 0..nc { let l = m[(64 + c) * hw + p]; if l > logit { class = c; logit = l } }
            let score = 1.0 / (1.0 + (-logit).exp());
            if score < MIN_SCORE { continue }
            let mut d = [0f32; 4];
            for (side, d) in d.iter_mut().enumerate() {
                let v = |b: usize| m[(side * 16 + b) * hw + p];
                let mx = (0..16).map(v).fold(f32::MIN, f32::max);
                let (mut sum, mut acc) = (0.0, 0.0);
                for b in 0..16 { let e = (v(b) - mx).exp(); sum += e; acc += e * b as f32 }
                *d = acc / sum;
            }
            let (ax, ay) = ((p % w) as f32 + 0.5, (p / w) as f32 + 0.5);
            let (ow, oh) = (orig.0 as f32, orig.1 as f32);
            let b = [((ax - d[0]) * stride * fx).clamp(0.0, ow), ((ay - d[1]) * stride * fy).clamp(0.0, oh), ((ax + d[2]) * stride * fx).clamp(0.0, ow), ((ay + d[3]) * stride * fy).clamp(0.0, oh)];
            if b[2] - b[0] >= 1.0 && b[3] - b[1] >= 1.0 { cands.push(Cand { class, score, b }) }
        }
    }
    cands.sort_by(|a, b| b.score.total_cmp(&a.score));
    let iou = |a: &[f32; 4], b: &[f32; 4]| {
        let i = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
        i / ((a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - i).max(1e-9)
    };
    let mut keep: Vec<Cand> = vec![];
    for c in cands { if !keep.iter().any(|k| nms_group(CLASSES[k.class]) == nms_group(CLASSES[c.class]) && iou(&k.b, &c.b) > 0.45) { keep.push(c) } }
    keep.into_iter().map(|c| { let (x, y) = (c.b[0].round() as i32, c.b[1].round() as i32); Detection { class: c.class, score: c.score, x, y, w: c.b[2].round() as i32 - x, h: c.b[3].round() as i32 - y } }).collect()
}

/// `NestGallery.exe --nsfw-helper N`: "id|path" lines in; "id width height ms class,score,x,y,w,h ..." out.
pub fn helper_main(workers: usize) {
    let threads = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / workers).max(1);
    std::thread::scope(|sc| for _ in 0..workers { sc.spawn(|| {
        let mut det = match Detector::load(threads) { Ok(d) => d, Err(e) => { println!("error {}", e.replace('\n', " ")); return } };
        loop {
            let mut l = String::new();
            if std::io::stdin().read_line(&mut l).unwrap_or(0) == 0 { break }              // one whole line per call, for one worker
            let l = l.trim_end_matches(['\r', '\n']);
            let Some((id, path)) = l.split_once('|') else { continue };
            let t = Instant::now();
            // black padding needs no exact size: decoded near the model's
            let r = crate::img::dimensions(path).filter(|d| d.0 > 0).and_then(|(w, h, _)| {
                let p = crate::img::decode_fit(path, SIZE, SIZE)?;
                Some((w, h, det.detect(&p, w, h).unwrap_or_default()))
            });
            let (w, h, d) = r.unwrap_or((0, 0, vec![]));
            let mut s = format!("{id} {w} {h} {}", t.elapsed().as_millis());
            for d in d { s += &format!(" {},{:.4},{},{},{},{}", d.class, d.score, d.x, d.y, d.w, d.h) }
            println!("{s}");
        }
    }); });
}

// ---- database -------------------------------------------------------------------------------------------------------------------------

static DB: LazyLock<Mutex<Connection>> = LazyLock::new(|| Mutex::new((|| -> rusqlite::Result<Connection> {
    let c = open_file("nest_nsfw.db")?;
    if c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 1 { c.execute_batch("DROP TABLE IF EXISTS nsfw_files; DROP TABLE IF EXISTS nsfw_detections; DROP TABLE IF EXISTS meta;")? }
    c.execute_batch(&format!("
        CREATE TABLE IF NOT EXISTS nsfw_files (model TEXT NOT NULL, path TEXT NOT NULL, last_modified INTEGER NOT NULL, size INTEGER NOT NULL,
            width INTEGER NOT NULL, height INTEGER NOT NULL, ms INTEGER NOT NULL, scanned_at INTEGER NOT NULL, PRIMARY KEY(model, path));
        CREATE TABLE IF NOT EXISTS nsfw_detections (model TEXT NOT NULL, path TEXT NOT NULL, label TEXT NOT NULL, score REAL NOT NULL,
            x INTEGER NOT NULL, y INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_nsfw_det_model_path ON nsfw_detections(model, path);
        DELETE FROM nsfw_detections WHERE model<>'{MODEL}'; DELETE FROM nsfw_files WHERE model<>'{MODEL}'; PRAGMA user_version=2;"))?;
    Ok(c)
})().expect("nsfw database")));
pub fn db() -> MutexGuard<'static, Connection> { lock(&DB) }

/// What filters need of one photo: (label index in LABELS, score) of every region.
pub type Hits = Box<[(u8, f32)]>;
/// path -> regions of every scanned photo under the folder that could be read.
pub fn load(folder: &str) -> HashMap<String, Hits> {
    let sc = Scope::of(folder);
    let c = db();
    let go = || -> rusqlite::Result<HashMap<String, Hits>> {
        let mut args = vec![MODEL.to_string()]; args.extend(sc.args());
        let mut m: HashMap<String, Vec<(u8, f32)>> = c.prepare(&format!("SELECT path FROM nsfw_files WHERE model=? AND width>0 AND {}", sc.sql("path")))?
            .query_map(params_from_iter(&args), |r| Ok((r.get(0)?, vec![])))?.collect::<rusqlite::Result<_>>()?;
        let mut s = c.prepare(&format!("SELECT path,label,score FROM nsfw_detections WHERE model=? AND {}", sc.sql("path")))?;
        let mut rows = s.query(params_from_iter(&args))?;
        while let Some(r) = rows.next()? {
            let l = r.get_ref(1)?.as_str()?;
            if let (Some(i), Some(v)) = (LABELS.iter().position(|x| *x == l), m.get_mut(r.get_ref(0)?.as_str()?)) { v.push((i as u8, r.get(2)?)) }
        }
        Ok(m.into_iter().map(|(k, v)| (k, v.into())).collect())
    };
    go().unwrap_or_default()
}
/// "2 Female face, 1 Belly · exposed" for the details window; None if the photo wasn't scanned.
pub fn tags(path: &str, threshold: f32) -> Option<String> {
    let c = db();
    c.query_row("SELECT 1 FROM nsfw_files WHERE model=? AND path=? AND width>0", [MODEL, path], |_| Ok(())).ok()?;
    let v: Vec<(String, i64)> = c.prepare("SELECT label,COUNT(*) FROM nsfw_detections WHERE model=? AND path=? AND score>=? GROUP BY label ORDER BY COUNT(*) DESC").ok()?
        .query_map(params![MODEL, path, threshold], |r| Ok((r.get(0)?, r.get(1)?))).ok()?.flatten().collect();
    Some(if v.is_empty() { "Nothing detected".into() } else { v.iter().map(|(l, n)| format!("{n} {}", full_name(l))).collect::<Vec<_>>().join(", ") })
}
pub fn forget(folder: &str) {
    let sc = Scope::of(folder);
    let c = db();
    for t in ["nsfw_detections", "nsfw_files"] { let _ = c.execute(&format!("DELETE FROM {t} WHERE {}", sc.sql("path")), params_from_iter(sc.args())); }
    bump();
}
pub fn folders() -> Vec<DataFolder> {
    let c = db();
    let v: rusqlite::Result<Vec<(String, i64)>> = c.prepare("SELECT path, EXISTS(SELECT 1 FROM nsfw_detections d WHERE d.model=f.model AND d.path=f.path) FROM nsfw_files f").and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
    by_folder(v.unwrap_or_default().into_iter())
}
pub fn delete_folder(folder: &str) -> rusqlite::Result<()> {
    let (lo, hi) = range(folder);
    let mut c = db();
    let t = c.transaction()?;
    let paths: Vec<String> = t.prepare("SELECT path FROM nsfw_files WHERE path>=? AND path<?")?.query_map([lo, hi], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for p in paths.iter().filter(|p| parent(p) == folder) { t.execute("DELETE FROM nsfw_detections WHERE path=?", [p])?; t.execute("DELETE FROM nsfw_files WHERE path=?", [p])?; }
    t.commit()?;
    drop(c); bump();
    Ok(())
}
pub fn clear() { let _ = db().execute_batch("BEGIN; DELETE FROM nsfw_detections; DELETE FROM nsfw_files; COMMIT;"); bump(); }

// ---- scanning --------------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Default, PartialEq)]
pub enum Status { #[default] Idle, Scanning { folder: String, done: usize, total: usize, name: String, rate: f32, eta: i64 }, Done(usize), Failed(String) }
static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
pub static REVISION: AtomicU64 = AtomicU64::new(1);
static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
fn bump() { REVISION.fetch_add(1, SeqCst); repaint(); }
pub fn status() -> Status { lock(&STATUS).clone() }
fn set(s: Status) { *lock(&STATUS) = s; repaint(); }
pub fn scanning() -> bool { RUNNING.load(SeqCst) }
pub fn paused() -> bool { PAUSED.load(SeqCst) }
pub fn pause(on: bool) { PAUSED.store(on, SeqCst); repaint(); }
pub fn stop() { CANCEL.store(true, SeqCst); PAUSED.store(false, SeqCst); }
pub fn dismiss() { if !scanning() { set(Status::Idle) } }

pub fn scan(files: Vec<String>, folder: String) {
    if RUNNING.swap(true, SeqCst) { return pause(false) }
    CANCEL.store(false, SeqCst); PAUSED.store(false, SeqCst);
    set(Status::Scanning { folder: folder.clone(), done: 0, total: 0, name: "Preparing…".into(), rate: 0.0, eta: -1 });
    spawn("nsfw-scan", move || {
        let r = run(files, &folder);
        RUNNING.store(false, SeqCst);
        let s = match r { _ if CANCEL.load(SeqCst) => Status::Idle, Ok(n) => Status::Done(n), Err(e) => Status::Failed(e) };
        let failed = matches!(s, Status::Failed(_));
        set(s.clone()); bump();
        std::thread::sleep(Duration::from_millis(if failed { 8000 } else { 2500 }));
        let mut now = lock(&STATUS);
        if *now == s { *now = Status::Idle; drop(now); repaint() }
    });
}

fn run(files: Vec<String>, folder: &str) -> Result<usize, String> {
    let known: HashMap<String, (i64, u64)> = {
        let sc = Scope::of(folder);
        let mut args = vec![MODEL.to_string()]; args.extend(sc.args());
        let c = db();
        c.prepare(&format!("SELECT path,last_modified,size FROM nsfw_files WHERE model=? AND {}", sc.sql("path"))).and_then(|mut s| s.query_map(params_from_iter(args), |r| Ok((r.get(0)?, (r.get(1)?, r.get::<_, i64>(2)? as u64))))?.collect()).unwrap_or_default()
    };
    // photos inside archives are browse-only here: scanning would unpack every one of them
    let todo: Vec<(String, i64, u64)> = files.into_iter().filter(|f| kind_of(f) == Kind::Image && ext(f) != "gif" && !crate::rpa::is_virtual(f) && !f.contains('\n'))
        .filter_map(|f| { let s = stat(&f)?; (known.get(&f) != Some(&s)).then_some((f, s.0, s.1)) }).collect();
    drop(known);
    let total = todo.len();
    if total == 0 { return Ok(0) }
    let workers = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).clamp(1, 4);
    let mut child = command(std::env::current_exe().map_err(|e| e.to_string())?).args(["--nsfw-helper", &workers.to_string()]).env("NESTGALLERY_HOME", home())
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let mut to = child.stdin.take().unwrap();
    let from = BufReader::new(child.stdout.take().unwrap());
    let in_flight = AtomicUsize::new(0);
    let begun = Instant::now();
    let (mut done, mut batch, mut last, mut error) = (0, vec![], Instant::now(), None);
    let save = |batch: &mut Vec<(usize, [i64; 3], Vec<Detection>)>| -> rusqlite::Result<()> {
        let mut c = db();
        let t = c.transaction()?;
        for (i, [w, h, ms], dets) in batch.drain(..) {
            let (path, modified, size) = &todo[i];
            t.prepare_cached("DELETE FROM nsfw_detections WHERE model=? AND path=?")?.execute([MODEL, path])?;
            t.prepare_cached("INSERT OR REPLACE INTO nsfw_files(model,path,last_modified,size,width,height,ms,scanned_at) VALUES(?,?,?,?,?,?,?,?)")?.execute(params![MODEL, path, modified, *size as i64, w, h, ms, now_ms()])?;
            for d in dets { t.prepare_cached("INSERT INTO nsfw_detections(model,path,label,score,x,y,w,h) VALUES(?,?,?,?,?,?,?,?)")?.execute(params![MODEL, path, CLASSES[d.class], d.score, d.x, d.y, d.w, d.h])?; }
        }
        t.commit()
    };
    std::thread::scope(|sc| {
        sc.spawn(|| for (i, (p, ..)) in todo.iter().enumerate() {
            while (PAUSED.load(SeqCst) || in_flight.load(SeqCst) >= workers * 2) && !CANCEL.load(SeqCst) { std::thread::sleep(Duration::from_millis(2)) }
            if CANCEL.load(SeqCst) { break }
            in_flight.fetch_add(1, SeqCst);
            if writeln!(to, "{i}|{p}").is_err() { break }
        }).thread().unpark();
        for l in from.lines().map_while(Result::ok) {
            if let Some(e) = l.strip_prefix("error ") { error = Some(e.to_string()); CANCEL.store(true, SeqCst); break }
            let mut it = l.split(' ');
            let n: Vec<i64> = it.by_ref().take(4).filter_map(|x| x.parse().ok()).collect();
            let [i, w, h, ms] = n[..] else { continue };
            let dets = it.filter_map(|d| { let f: Vec<f32> = d.split(',').filter_map(|x| x.parse().ok()).collect(); let [c, s, x, y, w, h] = f[..] else { return None }; (c < N as f32).then_some(Detection { class: c as usize, score: s, x: x as i32, y: y as i32, w: w as i32, h: h as i32 }) }).collect();
            in_flight.fetch_sub(1, SeqCst);
            done += 1;
            batch.push((i as usize, [w, h, ms], dets));
            if batch.len() >= 32 || last.elapsed() > Duration::from_secs(1) || done == total {
                if let Err(e) = save(&mut batch) { error = Some(e.to_string()); CANCEL.store(true, SeqCst); break }
                last = Instant::now();
                let rate = done as f32 / begun.elapsed().as_secs_f32().max(0.001);
                set(Status::Scanning { folder: folder.into(), done, total, name: file_name(&todo[i as usize].0).into(), rate, eta: ((total - done) as f32 / rate) as i64 });
                bump();
            }
            if done == total || (CANCEL.load(SeqCst) && in_flight.load(SeqCst) == 0) { break }
        }
        let early = done < total && error.is_none() && !CANCEL.load(SeqCst);
        if early { error = Some("The NSFW model stopped unexpectedly".into()); CANCEL.store(true, SeqCst) }
        let _ = save(&mut batch);
        let _ = child.kill();
    });
    let _ = child.wait();
    if let Some(e) = error { CANCEL.store(false, SeqCst); return Err(e) }
    Ok(done)
}

// ---- filters ------------------------------------------------------------------------------------------------------------------------------

/// The filter of one folder. A range's upper end `NO_MAX` means "or more".
#[derive(Clone)]
pub struct Filter { pub threshold: f32, pub hide_empty: bool, pub ranges: std::collections::BTreeMap<usize, (u16, u16)> }
pub const NO_MAX: u16 = u16::MAX;
impl Default for Filter { fn default() -> Self { Filter { threshold: DEFAULT_THRESHOLD, hide_empty: false, ranges: Default::default() } } }
impl Filter {
    pub fn changed(&self) -> bool { (self.threshold - DEFAULT_THRESHOLD).abs() > 0.001 }
    pub fn count(&self, ix: &Index) -> usize { self.active(ix).len() + self.hide_empty as usize + self.changed() as usize }
    /// (label, from, to) of the ranges that narrow anything.
    pub fn active(&self, ix: &Index) -> Vec<(usize, u16, u16)> {
        self.ranges.iter().filter_map(|(i, (lo, hi))| { let max = ix.max[*i]; let r = ((*lo).min(max), (*hi).min(max)); (r.0 > 0 || r.1 < max).then_some((*i, r.0, r.1)) }).collect()
    }
    pub fn range(&self, i: usize, max: u16) -> (u16, u16) { let (lo, hi) = self.ranges.get(&i).copied().unwrap_or((0, NO_MAX)); (lo.min(max), hi.min(max)) }
    pub fn set(&mut self, i: usize, lo: u16, hi: u16, max: u16) { if lo == 0 && hi >= max { self.ranges.remove(&i); } else { self.ranges.insert(i, (lo, if hi >= max { NO_MAX } else { hi })); } }
}
pub fn range_text(lo: u16, hi: u16, max: u16) -> String {
    if lo == 0 && hi >= max { "Any".into() } else if lo == hi { if lo == 0 { "None".into() } else { format!("Exactly {lo}") } }
    else if hi >= max { format!("{lo} or more") } else if lo == 0 { format!("Up to {hi}") } else { format!("{lo} – {hi}") }
}

/// Counts per label for a list of photos at one threshold.
#[derive(Default)]
pub struct Index { pub counts: Vec<Option<Box<[u16; N]>>>, pub max: [u16; N], pub with: [usize; N], pub scanned: usize, pub empty: usize }
impl Index {
    pub fn build<'a>(files: impl Iterator<Item = &'a str>, results: &HashMap<String, Hits>, threshold: f32) -> Index {
        let mut ix = Index::default();
        for f in files {
            let c = results.get(f).map(|h| { let mut c = Box::new([0u16; N]); for (l, s) in h.iter() { if *s >= threshold { c[*l as usize] += 1 } } c });
            if let Some(c) = &c {
                ix.scanned += 1;
                if c.iter().all(|x| *x == 0) { ix.empty += 1 }
                for i in 0..N { ix.max[i] = ix.max[i].max(c[i]); if c[i] > 0 { ix.with[i] += 1 } }
            }
            ix.counts.push(c);
        }
        ix
    }
    pub fn matching(&self, f: &Filter) -> Vec<u32> {
        let a = f.active(self);
        self.counts.iter().enumerate().filter(|(_, c)| c.as_ref().is_some_and(|c| a.iter().all(|(i, lo, hi)| c[*i] >= *lo && c[*i] <= *hi) && !(f.hide_empty && c.iter().all(|x| *x == 0)))).map(|x| x.0 as u32).collect()
    }
    /// result[label][n] = photos with exactly n of it that pass every OTHER filter: what each choice would leave.
    pub fn facets(&self, f: &Filter) -> Vec<Vec<usize>> {
        let a = f.active(self);
        let mut h: Vec<Vec<usize>> = self.max.iter().map(|m| vec![0; *m as usize + 1]).collect();
        for c in self.counts.iter().flatten() {
            if f.hide_empty && c.iter().all(|x| *x == 0) { continue }
            let failed: Vec<usize> = a.iter().filter(|(i, lo, hi)| c[*i] < *lo || c[*i] > *hi).map(|x| x.0).take(2).collect();
            match failed[..] { [] => for i in 0..N { h[i][c[i] as usize] += 1 }, [i] => h[i][c[i] as usize] += 1, _ => {} }
        }
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn filters() {
        let r: HashMap<String, Hits> = [("a".into(), vec![(0u8, 0.9), (0, 0.3), (3, 0.8)].into()), ("b".into(), vec![(0, 0.5), (0, 0.6)].into()), ("c".into(), vec![].into())].into();
        let ix = Index::build(["a", "b", "c", "d"].into_iter(), &r, 0.45);
        assert_eq!((ix.scanned, ix.empty, ix.max[0], ix.max[3]), (3, 1, 2, 1));
        let mut f = Filter::default();
        assert_eq!(ix.matching(&f), [0, 1, 2]);
        f.set(0, 1, 2, 2); assert_eq!(f.ranges[&0], (1, NO_MAX)); assert_eq!(ix.matching(&f), [0, 1]);
        assert_eq!(ix.facets(&f)[0], [1, 1, 1]); assert_eq!(ix.facets(&f)[3], [1, 1]);
        f.set(3, 0, 0, 1); assert_eq!(ix.matching(&f), [1]);
        assert_eq!(range_text(1, 2, 2), "1 or more"); assert_eq!(full_name("FEMALE_BREAST_EXPOSED"), "Female breast · exposed");
        assert_eq!(nms_group("FEMALE_BREAST_COVERED"), nms_group("MALE_BREAST_EXPOSED"));
    }
}
