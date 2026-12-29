//! Listing folders: which files are photos and videos, sorting, and walking whole trees.
use crate::base::*;
use crate::rpa;
use std::cmp::Ordering;
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Dir, Archive, Image, Video, Other }

/// A folder or file. Kept small: a library has tens of thousands of them.
#[derive(Clone)]
pub struct Entry { pub path: Arc<str>, pub size: u64, pub modified: i64, pub kind: Kind }
impl Entry {
    pub fn name(&self) -> &str { file_name(&self.path) }
    pub fn is_folder(&self) -> bool { matches!(self.kind, Kind::Dir | Kind::Archive) }
    pub fn is_media(&self) -> bool { matches!(self.kind, Kind::Image | Kind::Video) }
    pub fn is_video(&self) -> bool { self.kind == Kind::Video }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SortBy { Name, Date, Size }
impl SortBy {
    pub const ALL: [SortBy; 3] = [SortBy::Name, SortBy::Date, SortBy::Size];
    pub fn label(self) -> &'static str { match self { SortBy::Name => "Name", SortBy::Date => "Date modified", SortBy::Size => "Size" } }
    pub fn key(self) -> &'static str { match self { SortBy::Name => "NAME", SortBy::Date => "DATE", SortBy::Size => "SIZE" } }
}

/// How the file explorer lists a folder.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListOpts { pub hide_hidden: bool, pub show_all: bool, pub sort: SortBy, pub desc: bool, pub archives: bool }

const IMAGES: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "heic"];
/// Every common container LibVLC plays.
const VIDEOS: &[&str] = &[
    "mp4", "m4v", "mov", "qt", "3gp", "3g2", "3gpp", "f4v", "mkv", "mk3d", "webm", "avi", "divx", "xvid", "wmv", "asf", "flv", "ts", "m2ts", "mts",
    "m2t", "tp", "trp", "mpg", "mpeg", "mpe", "m1v", "m2v", "mpv", "vob", "dat", "ogv", "ogm", "rm", "rmvb", "dv", "mxf", "nut", "y4m", "ivf", "amv",
    "h264", "264", "h265", "265", "hevc",
];
pub fn kind_of(name: &str) -> Kind {
    let e = ext(name);
    if IMAGES.contains(&e.as_str()) { Kind::Image } else if VIDEOS.contains(&e.as_str()) { Kind::Video } else { Kind::Other }
}

/// "day2" before "day11": runs of digits compare by value.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let num = |i: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = i.next_if(|c| c.is_ascii_digit()) { if !(s.is_empty() && c == '0') { s.push(c) } }
                    s
                };
                let (x, y) = (num(&mut a), num(&mut b));
                let o = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if o != Ordering::Equal { return o }
            }
            (Some(x), Some(y)) => {
                let o = x.to_lowercase().cmp(y.to_lowercase());
                if o != Ordering::Equal { return o }
                a.next(); b.next();
            }
        }
    }
}

fn never_list(path: &str, name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "$recycle.bin" | "system volume information" | "nestgallery-face-engine") || Path::new(path) == home()
}

#[cfg(windows)]
fn hidden(m: &std::fs::Metadata) -> bool { use std::os::windows::fs::MetadataExt; m.file_attributes() & 2 != 0 }
#[cfg(not(windows))]
fn hidden(_: &std::fs::Metadata) -> bool { false }

/// What is directly inside `dir` (a real folder, an archive opened as a folder, a folder inside one, or the top level).
fn children(dir: &str, skip_hidden_attr: bool) -> Vec<Entry> {
    if dir == mount::top() {
        return mount::folders().into_iter().map(|f| Entry { path: f.into(), size: 0, modified: 0, kind: Kind::Dir }).collect();
    }
    if let Some(l) = rpa::list(dir) { return l }
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out = vec![];
    for e in rd.flatten() {
        let Ok(name) = e.file_name().into_string() else { continue };
        let path = join(dir, &name);
        if never_list(&path, &name) { continue }
        let Ok(mut m) = e.metadata() else { continue };
        if m.file_type().is_symlink() { match std::fs::metadata(&path) { Ok(t) => m = t, Err(_) => continue } }
        if m.is_dir() {
            if skip_hidden_attr && hidden(&m) { continue }
            out.push(Entry { path: path.into(), size: 0, modified: m.modified().map(ms).unwrap_or(0), kind: Kind::Dir });
        } else {
            let mut kind = kind_of(&name);
            if kind == Kind::Other && rpa::enabled() && rpa::is_archive(&path) { kind = Kind::Archive }
            out.push(Entry { path: path.into(), size: m.len(), modified: m.modified().map(ms).unwrap_or(0), kind });
        }
    }
    out
}

/// Folders first, then by the chosen order.
pub fn list(dir: &str, o: ListOpts) -> Vec<Entry> {
    let mut v = children(dir, false);
    let top = dir == mount::top();
    v.retain(|e| (top || !o.hide_hidden || !e.name().starts_with('.')) && (e.kind != Kind::Other || o.show_all));
    v.sort_by(|a, b| {
        let by = match o.sort { SortBy::Name => Ordering::Equal, SortBy::Date => a.modified.cmp(&b.modified), SortBy::Size => if a.is_folder() { Ordering::Equal } else { a.size.cmp(&b.size) } };
        let by = by.then_with(|| natural(a.name(), b.name()));
        b.is_folder().cmp(&a.is_folder()).then(if o.desc { by.reverse() } else { by })
    });
    v
}

pub fn count_media(dir: &str) -> usize {
    if let Some(l) = rpa::list(dir) { return l.iter().filter(|e| e.is_media()).count() }
    std::fs::read_dir(dir).map(|r| r.flatten().filter(|e| kind_of(&e.file_name().to_string_lossy()) != Kind::Other).count()).unwrap_or(0)
}

/// Walks every folder under `root` and hands over the photos and videos folder by folder. `each` returns false to stop.
pub fn explore(root: &str, hide_hidden: bool, mut each: impl FnMut(Vec<Entry>) -> bool) {
    let mut queue = VecDeque::from([root.to_string()]);
    let mut seen = HashSet::new();                    // one mounted folder can be inside another: read it once
    while let Some(dir) = queue.pop_front() {
        let mut c = children(&dir, false);
        c.sort_by(|a, b| natural(a.name(), b.name()));
        let top = dir == mount::top();
        let mut media = vec![];
        for e in c {
            if hide_hidden && !top && e.name().starts_with('.') { continue }
            if e.is_folder() { if seen.insert(e.path.clone()) { queue.push_back(e.path.to_string()) } } else if e.is_media() { media.push(e) }
        }
        if !each(media) { return }
    }
}

/// The gallery's walk: like the phone's media library it leaves out hidden folders and those with a `.nomedia` file.
pub fn walk_library(roots: &[String], cancelled: impl Fn() -> bool) -> Option<Vec<Entry>> {
    let mut queue: VecDeque<Arc<str>> = roots.iter().map(|r| r.as_str().into()).collect();
    let mut seen: HashSet<Arc<str>> = queue.iter().cloned().collect();
    let mut out = vec![];
    while let Some(d) = queue.pop_front() {
        if cancelled() { return None }
        if Path::new(&*join(&d, ".nomedia")).exists() { continue }
        for e in children(&d, true) {
            if e.name().starts_with('.') { continue }
            match e.kind {
                Kind::Dir => if seen.insert(e.path.clone()) { queue.push_back(e.path) },
                Kind::Image | Kind::Video => out.push(e),
                _ => {}
            }
        }
    }
    Some(out)
}

/// Where `path` is, relative to `root` (without the file name).
pub fn relative_dir(path: &str, root: &str) -> String {
    let dir = parent(path);
    if root == mount::top() {
        let Some(m) = mount::folders().into_iter().filter(|m| is_in(dir, m)).min_by_key(|m| m.len()) else { return dir.to_string() };
        let rest = dir.strip_prefix(m.as_str()).unwrap_or("").trim_matches(SEP);
        return if rest.is_empty() { mount::label(&m) } else { format!("{}{SEP}{rest}", mount::label(&m)) };
    }
    dir.strip_prefix(root).unwrap_or(dir).trim_matches(SEP).to_string()
}

pub fn stat(path: &str) -> Option<(i64, u64)> { let m = std::fs::metadata(path).ok()?; m.is_file().then(|| (m.modified().map(ms).unwrap_or(0), m.len())) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn natural_order() {
        let mut v = vec!["day11_1_0", "day1_1_0", "Day2", "a", "day02b", "day1"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "day1", "day1_1_0", "Day2", "day02b", "day11_1_0"]);
    }
    #[test] fn scopes() {
        assert!(is_in(&format!("{SEP}a{SEP}b"), &format!("{SEP}a")));
        assert!(!is_in(&format!("{SEP}ab"), &format!("{SEP}a")));
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(ext("x.JPG"), "jpg"); assert_eq!(ext("noext"), "");
    }
}
