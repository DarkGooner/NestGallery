//! Ren'Py archives (.rpa: RPA-2.0, 3.0, 3.2) as read-only folders. A member gets a path under the app's cache,
//! `<cache>/rpa/<id>/<path inside>`; its file is only written when something needs its bytes (`ensure`).
use crate::base::*;
use crate::fsx::{kind_of, Entry, Kind};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, LazyLock, Mutex};

#[derive(Clone, Debug)]
pub struct Member { pub offset: u64, pub length: u64, pub prefix: Box<[u8]> }
pub type Index = BTreeMap<String, Member>;

static ENABLED: AtomicBool = AtomicBool::new(false);
/// "Open .rpa archives as folders" (off by default). Extracting works either way.
pub fn enabled() -> bool { ENABLED.load(SeqCst) }
pub fn set_enabled(on: bool) { ENABLED.store(on, SeqCst) }

struct Opened { archive: String, dir: String, modified: i64, members: Index }

fn root() -> &'static str { static R: LazyLock<String> = LazyLock::new(|| cache_dir().join("rpa").to_string_lossy().into_owned()); &R }
pub fn is_archive_name(p: &str) -> bool { ext(p) == "rpa" }
pub fn is_archive(p: &str) -> bool { is_archive_name(p) && File::open(p).ok().and_then(|mut f| header(&mut f)).is_some() }
/// A path inside an archive.
pub fn is_virtual(p: &str) -> bool { p.len() > root().len() && is_in(p, root()) }
/// Nothing can be added to this folder.
pub fn inside_archive(dir: &str) -> bool { is_virtual(dir) || (is_archive_name(dir) && Path::new(dir).is_file()) }

fn header(f: &mut File) -> Option<(u64, u64)> {
    let mut b = [0u8; 256];
    f.seek(SeekFrom::Start(0)).ok()?;
    let mut n = 0;
    while n < b.len() { match f.read(&mut b[n..]) { Ok(0) | Err(_) => break, Ok(k) => n += k } }
    let line = String::from_utf8_lossy(b[..n].split(|c| *c == b'\n').next()?).into_owned();
    let p: Vec<&str> = line.split_whitespace().collect();
    if p.len() < 2 { return None }
    let offset = u64::from_str_radix(p[1], 16).ok()?;
    let key = |f: &[&str]| f.iter().try_fold(0u64, |k, x| Some(k ^ u64::from_str_radix(x, 16).ok()?));
    match p[0] {
        "RPA-2.0" => Some((offset, 0)),
        "RPA-3.0" => Some((offset, key(&p[2..])?)),
        "RPA-3.2" => Some((offset, key(p.get(3..)?)?)),
        _ => None,
    }
}

/// Every member by its path ('/' separated, cleaned of "..").
pub fn read_index(archive: &str) -> Result<Index, String> {
    let mut f = File::open(archive).map_err(|e| e.to_string())?;
    let (offset, key) = header(&mut f).ok_or("Not a Ren'Py archive (or an unsupported version)")?;
    if offset == 0 || offset >= f.metadata().map_err(|e| e.to_string())?.len() { return Err("Archive index offset out of range".into()) }
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut raw = vec![];
    flate2::read::ZlibDecoder::new(std::io::BufReader::new(f)).read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let V::Dict(d) = Pickle::load(&raw)? else { return Err("Archive index is not a dictionary".into()) };
    let mut out = Index::new();
    for (k, v) in d.borrow().iter() {
        let name = match k { V::Str(s) => s.to_string(), V::Bytes(b) => String::from_utf8_lossy(b).into_owned(), _ => continue };
        let Some(V::Int(_)) = v.first().and_then(|t| t.first()) else { continue };
        let t = v.first().unwrap();
        let (Some(V::Int(o)), Some(V::Int(l))) = (t.at(0), t.at(1)) else { continue };
        let prefix = match t.at(2) { Some(V::Bytes(b)) => b.to_vec(), Some(V::Str(s)) => s.chars().map(|c| c as u8).collect(), _ => vec![] };
        let clean = name.split(['/', '\\']).filter(|p| !p.is_empty() && *p != "." && *p != "..").collect::<Vec<_>>().join("/");
        if !clean.is_empty() { out.insert(clean, Member { offset: o as u64 ^ key, length: l as u64 ^ key, prefix: prefix.into() }); }
    }
    Ok(out)
}

pub fn extract(archive: &str, m: &Member, to: &Path) -> std::io::Result<()> {
    let bad = || std::io::Error::other("member out of range");
    let mut f = File::open(archive)?;
    let left = m.length.checked_sub(m.prefix.len() as u64).ok_or_else(bad)?;
    if m.offset.checked_add(left).ok_or_else(bad)? > f.metadata()?.len() { return Err(bad()) }
    f.seek(SeekFrom::Start(m.offset))?;
    let mut out = File::create(to)?;
    out.write_all(&m.prefix)?;
    if std::io::copy(&mut f.take(left), &mut out)? != left { return Err(bad()) }
    if let Ok(t) = fs::metadata(archive).and_then(|m| m.modified()) { let _ = out.set_modified(t); }
    Ok(())
}

fn open(archive: &str) -> Option<Arc<Opened>> {
    static OPEN: LazyLock<Mutex<Vec<(String, Arc<Opened>)>>> = LazyLock::new(Default::default);
    let (modified, len) = crate::fsx::stat(archive)?;
    let id = sha1_smol::Sha1::from(format!("{archive}|{len}|{modified}")).digest().to_string()[..16].to_string();
    let mut open = lock(&OPEN);
    if let Some(i) = open.iter().position(|(k, _)| *k == id) { let e = open.remove(i); open.push(e.clone()); return Some(e.1) }
    let o = Arc::new(Opened { archive: archive.into(), dir: join(root(), &id), modified, members: read_index(archive).ok()? });
    let _ = fs::create_dir_all(root());
    let _ = fs::write(join(root(), &format!("{id}.src")), archive);
    if open.len() >= 4 { open.remove(0); }            // big games have tens of thousands of members
    open.push((id, o.clone()));
    Some(o)
}

/// The archive and the path inside it, for an archive (while they open as folders) or a path inside one.
fn resolve(p: &str) -> Option<(Option<Arc<Opened>>, String)> {
    if is_virtual(p) {
        let rest = p[root().len() + 1..].replace(SEP, "/");
        let (id, rel) = rest.split_once('/').unwrap_or((&rest, ""));
        let o = fs::read_to_string(join(root(), &format!("{id}.src"))).ok().and_then(|a| open(&a)).filter(|o| file_name(&o.dir) == id);
        return Some((o, rel.trim_end_matches('/').to_string()));
    }
    if enabled() && is_archive_name(p) && Path::new(p).is_file() { return Some((open(p), String::new())) }
    None
}

/// The archive a path inside one belongs to, and that path.
pub fn origin(p: &str) -> Option<(String, String)> { let (o, rel) = resolve(p)?; Some((o?.archive.clone(), rel)) }

pub fn list(dir: &str) -> Option<Vec<Entry>> {
    let (o, rel) = resolve(dir)?;
    let Some(o) = o else { return Some(vec![]) };
    let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
    let base = if rel.is_empty() { o.dir.clone() } else { join(&o.dir, &rel.replace('/', &SEP.to_string())) };
    let mut out: Vec<Entry> = vec![];
    let mut last_dir = "";
    for (path, m) in o.members.range(prefix.clone()..).take_while(|(p, _)| p.starts_with(&prefix)) {
        let rest = &path[prefix.len()..];
        match rest.split_once('/') {
            Some((d, _)) => if d != last_dir { last_dir = d; out.push(Entry { path: join(&base, d).into(), size: 0, modified: o.modified, kind: Kind::Dir }) },
            None => out.push(Entry { path: join(&base, rest).into(), size: m.length, modified: o.modified, kind: kind_of(rest) }),
        }
    }
    Some(out)
}

/// Makes sure the file is on disk (extracting an archive member). False if it can't be had.
pub fn ensure(p: &str) -> bool {
    if !is_virtual(p) { return Path::new(p).exists() }
    static WRITING: Mutex<()> = Mutex::new(());
    let Some((Some(o), rel)) = resolve(p) else { return false };
    let Some(m) = o.members.get(&rel) else { return Path::new(p).is_dir() };
    let there = || fs::metadata(p).map(|f| f.len() == m.length).unwrap_or(false);
    if there() { return true }
    let _one = lock(&WRITING);
    if there() { return true }
    let part = format!("{p}.part");
    if fs::create_dir_all(parent(p)).is_err() { return false }
    extract(&o.archive, m, Path::new(&part)).and_then(|_| fs::rename(&part, p)).is_ok()
}

/// Extracts everything under a folder inside an archive, so it can be copied like a real one.
pub fn ensure_tree(dir: &str) -> bool {
    let Some((Some(o), rel)) = resolve(dir) else { return Path::new(dir).exists() };
    if o.members.contains_key(&rel) { return ensure(dir) }
    let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
    o.members.keys().filter(|k| k.starts_with(&prefix)).fold(true, |ok, k| ensure(&join(&o.dir, &k.replace('/', &SEP.to_string()))) && ok)
}

pub fn size_of(p: &str) -> Option<(u64, usize)> {
    let (o, rel) = resolve(p)?;
    let o = o?;
    if let Some(m) = o.members.get(&rel) { return Some((m.length, 1)) }
    let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
    Some(o.members.iter().filter(|(k, _)| k.starts_with(&prefix)).fold((0, 0), |(s, n), (_, m)| (s + m.length, n + 1)))
}

// ---- pickle ------------------------------------------------------------------------------------------------------------

/// The subset of Python's pickle (protocols 0-5) archive indexes use. Other objects become `Opaque`.
#[derive(Clone)]
enum V { None, Int(i64), Str(Rc<str>), Bytes(Rc<[u8]>), List(Rc<RefCell<Vec<V>>>), Dict(Rc<RefCell<Vec<(V, V)>>>), Global(Rc<str>), Opaque }
impl V {
    fn at(&self, i: usize) -> Option<V> { if let V::List(l) = self { l.borrow().get(i).cloned() } else { None } }
    fn first(&self) -> Option<V> { self.at(0) }
    fn list(v: Vec<V>) -> V { V::List(Rc::new(RefCell::new(v))) }
    fn bytes(b: &[u8]) -> V { V::Bytes(b.into()) }
}

struct Pickle<'a> { d: &'a [u8], pos: usize, stack: Vec<V>, marks: Vec<usize>, memo: HashMap<usize, V> }
impl<'a> Pickle<'a> {
    fn load(d: &'a [u8]) -> Result<V, String> { Pickle { d, pos: 0, stack: vec![], marks: vec![], memo: HashMap::new() }.run() }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.pos.checked_add(n).and_then(|e| self.d.get(self.pos..e)).ok_or("Archive index is truncated")?;
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<usize, String> { Ok(self.take(1)?[0] as usize) }
    fn le(&mut self, n: usize) -> Result<usize, String> { Ok(self.take(n)?.iter().rev().fold(0usize, |v, b| v << 8 | *b as usize)) }
    fn line(&mut self) -> Result<String, String> {
        let n = self.d[self.pos.min(self.d.len())..].iter().position(|b| *b == b'\n').ok_or("Unterminated pickle line")?;
        let s = self.take(n)?.iter().map(|b| *b as char).collect();
        self.pos += 1;
        Ok(s)
    }
    fn pop(&mut self) -> Result<V, String> { self.stack.pop().ok_or_else(|| "Archive index is damaged".into()) }
    fn top(&mut self) -> Result<V, String> { self.stack.last().cloned().ok_or_else(|| "Archive index is damaged".into()) }
    fn mark(&mut self) -> Result<Vec<V>, String> {
        let at = self.marks.pop().ok_or("Archive index is damaged")?;
        if at > self.stack.len() { return Err("Archive index is damaged".into()) }
        Ok(self.stack.split_off(at))
    }
    fn long(&mut self, n: usize) -> Result<V, String> {
        let b = self.take(n)?;
        let neg = b.last().is_some_and(|x| x & 0x80 != 0);
        let mut v = [if neg { 0xff } else { 0u8 }; 8];
        for (i, x) in b.iter().take(8).enumerate() { v[i] = *x }
        Ok(V::Int(i64::from_le_bytes(v)))
    }
    fn text(&mut self, n: usize) -> Result<V, String> { Ok(V::Str(String::from_utf8_lossy(self.take(n)?).into())) }
    fn pairs(items: Vec<V>) -> Vec<(V, V)> { let mut o = vec![]; let mut i = items.into_iter(); while let (Some(a), Some(b)) = (i.next(), i.next()) { o.push((a, b)) } o }
    fn int(s: &str) -> Result<V, String> { s.trim_end_matches('L').parse().map(V::Int).map_err(|_| "bad number in archive index".into()) }

    fn run(mut self) -> Result<V, String> {
        loop {
            let op = self.u8()? as u8;
            let v = match op {
                0x80 => { self.u8()?; continue }
                0x95 => { self.take(8)?; continue }
                b'.' => return self.pop(),
                b'(' => { self.marks.push(self.stack.len()); continue }
                b'}' => V::Dict(Default::default()),
                b']' | b')' => V::list(vec![]),
                b'N' => V::None,
                0x88 => V::Int(1), 0x89 => V::Int(0),
                b'J' => V::Int(self.le(4)? as u32 as i32 as i64),
                b'K' => V::Int(self.u8()? as i64),
                b'M' => V::Int(self.le(2)? as i64),
                b'I' | b'L' => { let l = self.line()?; Self::int(&l)? }
                0x8a => { let n = self.u8()?; self.long(n)? }
                0x8b => { let n = self.le(4)?; self.long(n)? }
                b'X' => { let n = self.le(4)?; self.text(n)? }
                0x8c => { let n = self.u8()?; self.text(n)? }
                0x8d => { let n = self.le(8)?; self.text(n)? }
                b'V' => { let l = self.line()?; V::Str(raw_unicode(&l).into()) }
                b'T' | b'B' => { let n = self.le(4)?; V::bytes(self.take(n)?) }
                b'U' | b'C' => { let n = self.u8()?; V::bytes(self.take(n)?) }
                0x8e | 0x96 => { let n = self.le(8)?; V::bytes(self.take(n)?) }
                b'S' => { let l = self.line()?; V::bytes(&py_string(&l)) }
                b't' | b'l' => V::list(self.mark()?),
                0x85 => { let a = self.pop()?; V::list(vec![a]) }
                0x86 => { let b = self.pop()?; let a = self.pop()?; V::list(vec![a, b]) }
                0x87 => { let c = self.pop()?; let b = self.pop()?; let a = self.pop()?; V::list(vec![a, b, c]) }
                b'd' => { let m = self.mark()?; V::Dict(Rc::new(RefCell::new(Self::pairs(m)))) }
                b'a' | b'e' => {
                    let items = if op == b'a' { vec![self.pop()?] } else { self.mark()? };
                    let V::List(l) = self.top()? else { return Err("APPEND to a non-list".into()) };
                    l.borrow_mut().extend(items); continue
                }
                b's' | b'u' => {
                    let items = if op == b's' { let v = self.pop()?; let k = self.pop()?; vec![k, v] } else { self.mark()? };
                    let V::Dict(d) = self.top()? else { return Err("SETITEM on a non-dict".into()) };
                    d.borrow_mut().extend(Self::pairs(items)); continue
                }
                0x94 => { let v = self.top()?; self.memo.insert(self.memo.len(), v); continue }
                b'q' | b'r' | b'p' => {
                    let k = match op { b'q' => self.u8()?, b'r' => self.le(4)?, _ => self.line()?.parse().map_err(|_| "bad memo")? };
                    let v = self.top()?; self.memo.insert(k, v); continue
                }
                b'h' | b'j' | b'g' => {
                    let k = match op { b'h' => self.u8()?, b'j' => self.le(4)?, _ => self.line()?.parse().map_err(|_| "bad memo")? };
                    self.memo.get(&k).cloned().unwrap_or(V::None)
                }
                b'0' | b'b' => { self.pop()?; continue }
                b'2' => self.top()?,
                b'c' => { let m = self.line()?; let n = self.line()?; V::Global(format!("{m}.{n}").into()) }
                0x93 => { let n = self.pop()?; let m = self.pop()?; if let (V::Str(m), V::Str(n)) = (m, n) { V::Global(format!("{m}.{n}").into()) } else { V::Opaque } }
                b'R' => {
                    let args = self.pop()?; let f = self.pop()?;
                    match (&f, args.first()) {
                        (V::Global(g), Some(V::Str(s))) if &**g == "_codecs.encode" => V::bytes(&s.chars().map(|c| c as u8).collect::<Vec<_>>()),
                        (V::Global(g), Some(V::Bytes(b))) if g.ends_with(".bytes") => V::Bytes(b),
                        (V::Global(g), None) if g.ends_with(".bytes") => V::bytes(&[]),
                        _ => V::Opaque,
                    }
                }
                0x81 => { self.pop()?; self.pop()?; V::Opaque }
                _ => return Err(format!("Unsupported pickle opcode 0x{op:02x}")),
            };
            self.stack.push(v);
        }
    }
}

fn raw_unicode(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let (mut o, mut i) = (String::new(), 0);
    while i < c.len() {
        let n = match (c[i], c.get(i + 1)) { ('\\', Some('u')) => 4, ('\\', Some('U')) => 8, _ => 0 };
        if n > 0 && i + 2 + n <= c.len() {
            let h: String = c[i + 2..i + 2 + n].iter().collect();
            o.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}')); i += 2 + n;
        } else { o.push(c[i]); i += 1 }
    }
    o
}

/// Protocol 0 STRING: a quoted Python 2 literal with backslash escapes.
fn py_string(s: &str) -> Vec<u8> {
    let b: Vec<u8> = s.trim().chars().map(|c| c as u8).collect();
    let b = if b.len() >= 2 && (b[0] == b'\'' || b[0] == b'"') { &b[1..b.len() - 1] } else { &b[..] };
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        if b[i] != b'\\' || i + 1 >= b.len() { o.push(b[i]); i += 1; continue }
        match b[i + 1] {
            b'n' => { o.push(b'\n'); i += 2 } b'r' => { o.push(b'\r'); i += 2 } b't' => { o.push(b'\t'); i += 2 }
            b'x' if i + 4 <= b.len() => { o.push(std::str::from_utf8(&b[i + 2..i + 4]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0)); i += 4 }
            b'0'..=b'7' => { let mut j = i + 1; let mut v = 0u32; while j < b.len() && j < i + 4 && (b'0'..=b'7').contains(&b[j]) { v = v * 8 + (b[j] - b'0') as u32; j += 1 } o.push(v as u8); i = j }
            e => { o.push(e); i += 2 }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The archives the phone app's tests use (written by tools/rpa-fixtures, checked with rpatool).
    #[test] fn fixtures() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/src/test/resources/rpa");
        let mut n = 0;
        for f in fs::read_dir(dir).unwrap().flatten() {
            let p = f.path().to_string_lossy().into_owned();
            if !is_archive_name(&p) || !is_archive(&p) { continue }
            let idx = read_index(&p).unwrap_or_else(|e| panic!("{p}: {e}"));
            assert!(!idx.is_empty(), "{p}");
            for (name, m) in &idx {
                let out = std::env::temp_dir().join(format!("rpa-test-{}", std::process::id()));
                extract(&p, m, &out).unwrap_or_else(|e| panic!("{p} {name}: {e}"));
                assert_eq!(fs::metadata(&out).unwrap().len(), m.length);
                let _ = fs::remove_file(out);
            }
            n += 1;
        }
        assert!(n >= 3, "{n} archives");
    }
}
