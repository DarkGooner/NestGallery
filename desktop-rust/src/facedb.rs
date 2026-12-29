//! SQLite store of scanned photos, face embeddings and people: the same file and format as the earlier version.
//!
//! person_id: > 0 person, 0 not yet assigned, -1 dismissed by the user (never grouped again).
//! Every read is limited to the mounted folders; rows of unmounted folders stay in the file, unused.
use crate::base::*;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};

pub const DIM: usize = 512;
/// The recogniser that wrote the embeddings; another one's data can't be compared and is wiped.
pub const MODEL_ID: &str = "scrfd500m+adaface_ir101_webface12m_int8:v1";
/// One-off strangers stay hidden.
pub const MIN_FACES: i64 = 2;
type R<T> = rusqlite::Result<T>;

#[derive(Clone)]
pub struct Person { pub id: i64, pub name: String, pub cover: i64, pub count: i64 }
pub struct NewFace { pub rect: [f32; 4], pub landmarks: [f32; 10], pub quality: f32, pub emb: Vec<f32> }
pub struct Scanned { pub path: String, pub modified: i64, pub size: u64, pub faces: Vec<NewFace> }
#[derive(Clone, Copy, Default)]
pub struct Stats { pub photos: i64, pub faces: i64, pub people: i64 }
#[derive(Clone)]
pub struct DataFolder { pub path: String, pub photos: i64, pub hits: i64 }

static DB: LazyLock<Mutex<Connection>> = LazyLock::new(|| Mutex::new(open().expect("face database")));
pub fn db() -> MutexGuard<'static, Connection> { lock(&DB) }

/// Opens a database file: WAL (commits don't block readers), a small page cache.
pub fn open_file(name: &str) -> R<Connection> {
    let c = Connection::open(db_path(name))?;
    c.busy_timeout(std::time::Duration::from_secs(10))?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-1024; PRAGMA temp_store=FILE;")?;
    Ok(c)
}

fn open() -> R<Connection> {
    let c = open_file("nest_faces.db")?;
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v > 0 && v < 3 { drop_all(&c)? }
    if v == 3 || v == 4 {
        let has: bool = c.prepare("SELECT 1 FROM pragma_table_info('people') WHERE name='locked'")?.exists([])?;
        if !has { c.execute("ALTER TABLE people ADD COLUMN locked INTEGER NOT NULL DEFAULT 0", [])?; }
    }
    create(&c)?;
    let model: Option<String> = c.query_row("SELECT value FROM meta WHERE key='model'", [], |r| r.get(0)).optional()?;
    if model.as_deref() != Some(MODEL_ID) {
        if model.is_some() { drop_all(&c)?; create(&c)?; }
        c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES('model', ?)", [MODEL_ID])?;
    }
    c.execute_batch("PRAGMA user_version=5")?;
    Ok(c)
}

fn create(c: &Connection) -> R<()> {
    c.execute_batch("
        CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);
        CREATE TABLE IF NOT EXISTS indexed_files (path TEXT PRIMARY KEY, last_modified INTEGER NOT NULL, size INTEGER NOT NULL,
            face_count INTEGER NOT NULL, scanned_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS people (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, named INTEGER NOT NULL DEFAULT 0,
            cover_face_id INTEGER DEFAULT 0, face_count INTEGER DEFAULT 0, updated_at INTEGER NOT NULL, locked INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS faces (id INTEGER PRIMARY KEY AUTOINCREMENT, file_path TEXT NOT NULL,
            rect_left REAL NOT NULL, rect_top REAL NOT NULL, rect_right REAL NOT NULL, rect_bottom REAL NOT NULL,
            landmarks BLOB, quality REAL NOT NULL DEFAULT 0, person_id INTEGER DEFAULT 0,
            embedding BLOB NOT NULL, thumbnail_path TEXT, created_at INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_faces_file_path ON faces(file_path);
        CREATE INDEX IF NOT EXISTS idx_faces_person_id ON faces(person_id);
        CREATE TABLE IF NOT EXISTS face_rejections (face_id INTEGER NOT NULL, person_id INTEGER NOT NULL, PRIMARY KEY(face_id, person_id));
        CREATE TABLE IF NOT EXISTS person_not_same (a INTEGER NOT NULL, b INTEGER NOT NULL, PRIMARY KEY(a, b));")
}
fn drop_all(c: &Connection) -> R<()> {
    for t in ["faces", "people", "indexed_files", "meta", "face_rejections", "person_not_same"] { c.execute(&format!("DROP TABLE IF EXISTS {t}"), [])?; }
    Ok(())
}

// ---- embeddings --------------------------------------------------------------------------------------------------------

/// int8 with one scale factor: value ~ q[i] * scale.
pub fn quantize(v: &[f32]) -> (Vec<i8>, f32) {
    let m = v.iter().fold(0f32, |m, x| m.max(x.abs()));
    let scale = if m <= 0.0 { 1.0 } else { m / 127.0 };
    let inv = 1.0 / scale;
    (v.iter().map(|x| (x * inv).round().clamp(-127.0, 127.0) as i8).collect(), scale)
}
fn encode(v: &[f32]) -> Vec<u8> {
    let (q, s) = quantize(v);
    let mut b = s.to_le_bytes().to_vec();
    b.extend(q.iter().map(|x| *x as u8));
    b
}
fn floats(b: &[u8]) -> Vec<f32> { b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() }

// ---- scanning ----------------------------------------------------------------------------------------------------------

pub fn meta(key: &str) -> Option<String> { db().query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0)).optional().ok().flatten() }
pub fn set_meta(key: &str, v: &str) { let _ = db().execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?,?)", [key, v]); }

/// path -> (modified, size) of every photo scanned under the folder.
pub fn indexed(scope: &Scope) -> R<HashMap<String, (i64, u64)>> {
    let c = db();
    let mut s = c.prepare(&format!("SELECT path,last_modified,size FROM indexed_files WHERE {}", scope.sql("path")))?;
    s.query_map(params_from_iter(scope.args()), |r| Ok((r.get(0)?, (r.get(1)?, r.get::<_, i64>(2)? as u64))))?.collect()
}

/// Saves a batch in one transaction, replacing what was known about those photos.
pub fn save(files: &[Scanned]) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    let now = now_ms();
    for f in files {
        t.execute("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE file_path=?)", [&f.path])?;
        t.execute("DELETE FROM faces WHERE file_path=?", [&f.path])?;
        for x in &f.faces {
            let lm: Vec<u8> = x.landmarks.iter().flat_map(|v| v.to_le_bytes()).collect();
            t.prepare_cached("INSERT INTO faces(file_path,rect_left,rect_top,rect_right,rect_bottom,landmarks,quality,person_id,embedding,created_at) VALUES(?,?,?,?,?,?,?,0,?,?)")?
                .execute(params![f.path, x.rect[0], x.rect[1], x.rect[2], x.rect[3], lm, x.quality, encode(&x.emb), now])?;
        }
        t.prepare_cached("INSERT OR REPLACE INTO indexed_files(path,last_modified,size,face_count,scanned_at) VALUES(?,?,?,?,?)")?
            .execute(params![f.path, f.modified, f.size as i64, f.faces.len() as i64, now])?;
    }
    t.commit()
}

// ---- the index in memory -----------------------------------------------------------------------------------------------

/// Every face of the mounted folders, read when something needs all of them (grouping, search) and dropped after:
/// 10,000 faces take 5 MB and load in a few hundredths of a second.
#[derive(Default)]
pub struct Store {
    pub ids: Vec<i64>, pub file: Vec<u32>, pub person: Vec<i64>, pub quality: Vec<f32>, pub scale: Vec<f32>, pub q: Vec<i8>, pub paths: Vec<String>,
}
impl Store {
    pub fn load(scope: &Scope) -> R<Store> {
        let c = db();
        let mut s = Store::default();
        let mut q = c.prepare(&format!("SELECT id,file_path,person_id,quality,embedding FROM faces WHERE {} ORDER BY id", scope.sql("file_path")))?;
        let mut rows = q.query(params_from_iter(scope.args()))?;
        let mut index: HashMap<String, u32> = HashMap::new();
        while let Some(r) = rows.next()? {
            let b = r.get_ref(4)?.as_blob()?;
            if b.len() != 4 + DIM { continue }
            let path = r.get_ref(1)?.as_str()?;
            let fi = match index.get(path) { Some(i) => *i, None => { let i = s.paths.len() as u32; s.paths.push(path.into()); index.insert(path.into(), i); i } };
            s.ids.push(r.get(0)?); s.file.push(fi); s.person.push(r.get(2)?); s.quality.push(r.get(3)?);
            s.scale.push(f32::from_le_bytes(b[..4].try_into().unwrap()));
            s.q.extend(b[4..].iter().map(|x| *x as i8));
        }
        Ok(s)
    }
    pub fn len(&self) -> usize { self.ids.len() }
    pub fn row(&self, r: usize) -> &[i8] { &self.q[r * DIM..(r + 1) * DIM] }
    pub fn add_to(&self, r: usize, acc: &mut [f32]) { let s = self.scale[r]; for (a, q) in acc.iter_mut().zip(self.row(r)) { *a += *q as f32 * s } }
    pub fn vec(&self, r: usize) -> Vec<f32> { let mut v = vec![0.0; DIM]; self.add_to(r, &mut v); v }
}

// ---- people ------------------------------------------------------------------------------------------------------------

fn ids(sql: &str) -> HashSet<i64> {
    let c = db();
    let r = c.prepare(sql).and_then(|mut s| s.query_map([], |r| r.get(0))?.collect());
    r.unwrap_or_default()
}
pub fn named() -> HashSet<i64> { ids("SELECT id FROM people WHERE named=1") }
/// People grouping leaves as they are: named, or corrected by the user.
pub fn kept() -> HashSet<i64> { ids("SELECT id FROM people WHERE named=1 OR locked=1") }
pub fn max_person() -> i64 { db().query_row("SELECT MAX(COALESCE((SELECT MAX(id) FROM people),0), COALESCE((SELECT MAX(person_id) FROM faces),0))", [], |r| r.get(0)).unwrap_or(0) }

fn pairs(sql: &str) -> Vec<(i64, i64)> {
    let c = db();
    let r = c.prepare(sql).and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
    r.unwrap_or_default()
}
/// Pairs (smaller id first) the user said are different people.
pub fn not_same() -> HashSet<(i64, i64)> { pairs("SELECT a,b FROM person_not_same").into_iter().collect() }
/// face id -> people it must never be grouped into again.
pub fn rejections() -> HashMap<i64, HashSet<i64>> {
    let mut m: HashMap<i64, HashSet<i64>> = HashMap::new();
    for (f, p) in pairs("SELECT face_id,person_id FROM face_rejections") { m.entry(f).or_default().insert(p); }
    m
}

pub fn mark_not_same(a: i64, b: i64) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    t.execute("INSERT OR IGNORE INTO person_not_same(a,b) VALUES(?,?)", [a.min(b), a.max(b)])?;
    t.execute("UPDATE people SET locked=1 WHERE id IN (?,?)", [a, b])?;
    t.commit()
}

/// "Regroup people": everyone without a name is ungrouped, corrections on them included. With a scope, only its faces.
pub fn unassign_unnamed(scope: Option<&Scope>) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    let wh = scope.map(|s| format!(" AND {}", s.sql("file_path"))).unwrap_or_default();
    let args = scope.map(|s| s.args()).unwrap_or_default();
    if scope.is_some() { t.execute(&format!("UPDATE people SET locked=0 WHERE named=0 AND id IN (SELECT person_id FROM faces WHERE person_id>0{wh})"), params_from_iter(&args))?; }
    t.execute(&format!("UPDATE faces SET person_id=0 WHERE person_id>0 AND person_id NOT IN (SELECT id FROM people WHERE named=1){wh}"), params_from_iter(&args))?;
    if scope.is_none() { t.execute("DELETE FROM people WHERE named=0", [])?; }
    else { t.execute("DELETE FROM people WHERE named=0 AND id NOT IN (SELECT person_id FROM faces WHERE person_id>0)", [])?; }
    t.execute("DELETE FROM face_rejections WHERE person_id NOT IN (SELECT id FROM people)", [])?;
    drop_dangling(&t)?;
    t.commit()
}

/// Writes a grouping run. Names the user typed are never touched.
pub fn apply(changed: &[(i64, i64)], people: &BTreeMap<i64, (i64, i64)>) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    let now = now_ms();
    for (face, person) in changed { t.prepare_cached("UPDATE faces SET person_id=? WHERE id=?")?.execute([person, face])?; }
    for (p, (count, cover)) in people {
        t.prepare_cached("INSERT OR IGNORE INTO people(id,name,named,cover_face_id,face_count,updated_at) VALUES(?,?,0,0,0,?)")?.execute(params![p, format!("Person {p}"), now])?;
        t.prepare_cached("UPDATE people SET cover_face_id=?, face_count=?, updated_at=? WHERE id=?")?.execute([*cover, *count, now, *p])?;
    }
    t.execute("DELETE FROM people WHERE named=0 AND id NOT IN (SELECT DISTINCT person_id FROM faces WHERE person_id>0)", [])?;
    drop_dangling(&t)?;
    t.commit()
}

/// "Not this person": the faces in those photos leave the person for good.
pub fn remove_photos(person: i64, paths: &[String]) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    for p in paths {
        t.execute("INSERT OR IGNORE INTO face_rejections(face_id,person_id) SELECT id,person_id FROM faces WHERE person_id=? AND file_path=?", params![person, p])?;
        t.execute("UPDATE faces SET person_id=0 WHERE person_id=? AND file_path=?", params![person, p])?;
    }
    t.execute("UPDATE people SET locked=1 WHERE id=?", [person])?;
    refresh_counts(&t)?;
    t.commit()
}

/// Every face of `sources` moves into `target`, which keeps its name or takes the biggest named source's.
pub fn merge(target: i64, sources: &[i64]) -> R<()> {
    let others: Vec<i64> = sources.iter().copied().filter(|s| *s != target && *s > 0).collect();
    if others.is_empty() { return Ok(()) }
    let list = others.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
    let mut c = db();
    let t = c.transaction()?;
    t.execute("UPDATE people SET locked=1 WHERE id=?", [target])?;
    let known: Vec<(i64, i64)> = t.prepare(&format!("SELECT a,b FROM person_not_same WHERE a IN ({list}) OR b IN ({list})"))?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<R<_>>()?;
    for (a, b) in known {
        let o = if others.contains(&a) { b } else { a };
        if o != target && !others.contains(&o) { t.execute("INSERT OR IGNORE INTO person_not_same(a,b) VALUES(?,?)", [o.min(target), o.max(target)])?; }
    }
    if t.query_row("SELECT named FROM people WHERE id=?", [target], |r| r.get::<_, i64>(0)).optional()? != Some(1) {
        let name: Option<String> = t.query_row(&format!("SELECT name FROM people WHERE named=1 AND id IN ({list}) ORDER BY face_count DESC LIMIT 1"), [], |r| r.get(0)).optional()?;
        if let Some(n) = name { t.execute("UPDATE people SET name=?, named=1 WHERE id=?", params![n, target])?; }
    }
    for s in &others {
        t.execute("UPDATE faces SET person_id=? WHERE person_id=?", [target, *s])?;
        t.execute("UPDATE OR IGNORE face_rejections SET person_id=? WHERE person_id=?", [target, *s])?;
        t.execute("DELETE FROM face_rejections WHERE person_id=?", [s])?;
        t.execute("DELETE FROM people WHERE id=?", [s])?;
    }
    refresh_counts(&t)?;
    t.commit()
}

fn refresh_counts(c: &Connection) -> R<()> {
    c.execute("UPDATE people SET face_count=(SELECT COUNT(*) FROM faces WHERE faces.person_id=people.id)", [])?;
    c.execute("DELETE FROM people WHERE named=0 AND face_count=0", [])?;       // a name is the user's work: kept
    drop_dangling(c)
}
fn drop_dangling(c: &Connection) -> R<()> {
    c.execute("DELETE FROM person_not_same WHERE a NOT IN (SELECT id FROM people) OR b NOT IN (SELECT id FROM people)", []).map(|_| ())
}

pub fn rename(id: i64, name: &str) -> R<()> { db().execute("UPDATE people SET name=?, named=1, updated_at=? WHERE id=?", params![name, now_ms(), id]).map(|_| ()) }

/// Hides a person: their faces are dismissed, so the next scan doesn't bring them back.
pub fn dismiss(id: i64) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    t.execute("DELETE FROM people WHERE id=?", [id])?;
    t.execute("DELETE FROM face_rejections WHERE person_id=?", [id])?;
    drop_dangling(&t)?;
    t.execute("UPDATE faces SET person_id=-1 WHERE person_id=?", [id])?;
    t.commit()
}

pub fn people_in(scope: &Scope) -> R<Vec<Person>> {
    let c = db();
    let sql = format!("SELECT p.id,p.name,p.cover_face_id,COUNT(f.id) AS n FROM faces f JOIN people p ON p.id=f.person_id
        WHERE f.person_id>0 AND {} GROUP BY p.id HAVING n>={MIN_FACES} ORDER BY n DESC, p.id ASC", scope.sql("f.file_path"));
    c.prepare(&sql)?.query_map(params_from_iter(scope.args()), |r| Ok(Person { id: r.get(0)?, name: r.get(1)?, cover: r.get(2)?, count: r.get(3)? }))?.collect()
}
pub fn person(id: i64) -> Option<Person> {
    db().query_row("SELECT id,name,cover_face_id,face_count FROM people WHERE id=?", [id], |r| Ok(Person { id: r.get(0)?, name: r.get(1)?, cover: r.get(2)?, count: r.get(3)? })).ok()
}
pub fn photos_of(id: i64, scope: &Scope) -> R<Vec<String>> {
    let c = db();
    let mut args = vec![id.to_string()]; args.extend(scope.args());
    c.prepare(&format!("SELECT DISTINCT file_path FROM faces WHERE person_id=CAST(? AS INTEGER) AND {} ORDER BY file_path", scope.sql("file_path")))?
        .query_map(params_from_iter(args), |r| r.get(0))?.collect()
}
pub fn stats(scope: Option<&Scope>) -> Stats {
    let c = db();
    let n = |sql: &str, col: &str| -> i64 {
        let (wh, args) = scope.map(|s| (s.sql(col), s.args())).unwrap_or(("1".into(), vec![]));
        c.query_row(&format!("{sql} {wh}"), params_from_iter(args), |r| r.get(0)).unwrap_or(0)
    };
    Stats { photos: n("SELECT COUNT(*) FROM indexed_files WHERE", "path"), faces: n("SELECT COUNT(*) FROM faces WHERE", "file_path"),
        people: if scope.is_some() { n("SELECT COUNT(DISTINCT person_id) FROM faces WHERE person_id>0 AND", "file_path") } else { c.query_row("SELECT COUNT(*) FROM people", [], |r| r.get(0)).unwrap_or(0) } }
}

// ---- covers ------------------------------------------------------------------------------------------------------------

pub fn face_location(face: i64) -> Option<(String, Vec<f32>)> {
    db().query_row("SELECT file_path,landmarks FROM faces WHERE id=?", [face], |r| Ok((r.get(0)?, floats(r.get_ref(1)?.as_blob()?)))).ok().filter(|x: &(String, Vec<f32>)| x.1.len() == 10)
}
/// Gives people whose cover photo is gone or not in use their best remaining face as cover.
pub fn fix_covers(scope: &Scope) -> R<()> {
    let c = db();
    let wh = scope.sql("file_path");
    let bad: Vec<i64> = c.prepare(&format!("SELECT id FROM people p WHERE EXISTS (SELECT 1 FROM faces WHERE person_id=p.id AND {wh})
        AND NOT EXISTS (SELECT 1 FROM faces WHERE id=p.cover_face_id AND person_id=p.id AND {wh})"))?
        .query_map(params_from_iter(scope.args().into_iter().chain(scope.args())), |r| r.get(0))?.collect::<R<_>>()?;
    for p in bad {
        let mut args = scope.args(); args.push(p.to_string());
        let best: i64 = c.query_row(&format!("SELECT id FROM faces WHERE {wh} AND person_id=CAST(? AS INTEGER) ORDER BY quality DESC LIMIT 1"), params_from_iter(args), |r| r.get(0))?;
        c.execute("UPDATE people SET cover_face_id=? WHERE id=?", [best, p])?;
    }
    Ok(())
}

// ---- files moved or deleted in the app -----------------------------------------------------------------------------------

/// Moved or renamed files and folders: their faces, people and corrections follow.
pub fn move_paths(moves: &[(String, String)]) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    for (from, to) in moves {
        let (lo, hi) = range(from);
        let tail = from.chars().count() as i64 + 1;
        for (table, col, or) in [("faces", "file_path", ""), ("indexed_files", "path", "OR REPLACE")] {
            t.execute(&format!("UPDATE {or} {table} SET {col}=? WHERE {col}=?"), [to, from])?;
            t.execute(&format!("UPDATE {or} {table} SET {col}=? || substr({col},?) WHERE {col}>=? AND {col}<?"), params![to, tail, lo, hi])?;
        }
    }
    t.commit()
}
pub fn forget(paths: &[String]) -> R<()> {
    let mut c = db();
    let t = c.transaction()?;
    for p in paths {
        let (lo, hi) = range(p);
        let wh = "file_path=? OR (file_path>=? AND file_path<?)";
        t.execute(&format!("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE {wh})"), [p, &lo, &hi])?;
        t.execute(&format!("DELETE FROM faces WHERE {wh}"), [p, &lo, &hi])?;
        t.execute("DELETE FROM indexed_files WHERE path=? OR (path>=? AND path<?)", [p, &lo, &hi])?;
    }
    refresh_counts(&t)?;
    t.commit()
}

// ---- Settings > Face scan data ------------------------------------------------------------------------------------------

/// Groups (path, hits) rows by the folder directly holding each path; most photos first.
pub fn by_folder(rows: impl Iterator<Item = (String, i64)>) -> Vec<DataFolder> {
    let mut m: HashMap<String, (i64, i64)> = HashMap::new();
    for (p, n) in rows { let e = m.entry(parent(&p).to_string()).or_default(); e.0 += 1; e.1 += n; }
    let mut v: Vec<_> = m.into_iter().map(|(path, (photos, hits))| DataFolder { path, photos, hits }).collect();
    v.sort_by(|a, b| b.photos.cmp(&a.photos).then_with(|| a.path.cmp(&b.path)));
    v
}
pub fn folders() -> Vec<DataFolder> {
    let c = db();
    let rows: R<Vec<(String, i64)>> = c.prepare("SELECT path,face_count FROM indexed_files").and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
    by_folder(rows.unwrap_or_default().into_iter())
}
/// Forgets the photos directly inside `folder` (not its subfolders). Returns their face ids.
pub fn delete_folder(folder: &str) -> R<Vec<i64>> {
    let (lo, hi) = range(folder);
    let mut c = db();
    let t = c.transaction()?;
    let paths: Vec<String> = t.prepare("SELECT path FROM indexed_files WHERE path>=? AND path<?")?.query_map([lo, hi], |r| r.get(0))?.collect::<R<_>>()?;
    let mut faces = vec![];
    for p in paths.iter().filter(|p| parent(p) == folder) {
        for f in t.prepare_cached("SELECT id FROM faces WHERE file_path=?")?.query_map([p], |r| r.get(0))? { faces.push(f?) }
        t.execute("DELETE FROM face_rejections WHERE face_id IN (SELECT id FROM faces WHERE file_path=?)", [p])?;
        t.execute("DELETE FROM faces WHERE file_path=?", [p])?;
        t.execute("DELETE FROM indexed_files WHERE path=?", [p])?;
    }
    refresh_counts(&t)?;
    t.commit()?;
    Ok(faces)
}
pub fn clear() -> R<()> { db().execute_batch("BEGIN; DELETE FROM faces; DELETE FROM people; DELETE FROM indexed_files; DELETE FROM face_rejections; DELETE FROM person_not_same; COMMIT;") }
pub fn vacuum(c: &Connection) { let _ = c.execute_batch("VACUUM"); let _ = c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())); }
pub fn file_bytes(name: &str) -> u64 { ["", "-wal", "-shm"].iter().map(|s| std::fs::metadata(format!("{}{s}", db_path(name).display())).map(|m| m.len()).unwrap_or(0)).sum() }
