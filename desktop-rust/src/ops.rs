//! New folder, rename, copy, move, delete, extract, and the app's own clipboard. Never overwrites: a taken name gets
//! " (1)". Copies keep the modification time. Face data follows moved and deleted photos.
use crate::base::*;
use crate::rpa;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::Mutex;

#[derive(Clone, Default)]
pub struct Progress { pub title: &'static str, pub done: usize, pub total: usize, pub name: String }
static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
/// Bumped after every change on disk: listings are read again.
pub static REVISION: AtomicU64 = AtomicU64::new(1);
static CLIP: Mutex<Option<(Vec<String>, bool)>> = Mutex::new(None);

const READ_ONLY: &str = "Files inside an archive can't be changed";

pub fn progress() -> Option<Progress> { lock(&PROGRESS).clone() }
pub fn cancel() { CANCEL.store(true, SeqCst) }
fn cancelled() -> bool { CANCEL.load(SeqCst) }
pub fn disk_changed() { REVISION.fetch_add(1, SeqCst); repaint() }
fn changed() { disk_changed(); crate::library::reload_in(300) }
fn items(n: usize) -> String { plural(n, "item") }

pub fn clip() -> Option<(Vec<String>, bool)> { lock(&CLIP).clone() }
pub fn clear_clip() { *lock(&CLIP) = None }
pub fn set_clip(files: Vec<String>, cut: bool) {
    if files.is_empty() { return }
    toast(format!("{} {}. Open a folder and choose Paste here", items(files.len()), if cut { "cut" } else { "copied" }));
    *lock(&CLIP) = Some((files, cut));
}

/// Why this can't be a file or folder name.
pub fn name_error(name: &str) -> Option<String> {
    let n = name.trim();
    let stem = n.split('.').next().unwrap_or("").to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit());
    if n.is_empty() { Some("Enter a name".into()) } else if n == "." || n == ".." { Some("That name isn't allowed".into()) }
    else if n.chars().any(|c| "\\/:*?\"<>|".contains(c) || c < ' ') { Some("A name can't contain \\ / : * ? \" < > |".into()) }
    else if n.ends_with('.') || reserved { Some("Windows doesn't allow that name".into()) } else if n.len() > 255 { Some("That name is too long".into()) } else { None }
}
pub fn create_folder(parent: &str, name: &str) -> Result<String, String> {
    if let Some(e) = name_error(name) { return Err(e) }
    if rpa::inside_archive(parent) { return Err(READ_ONLY.into()) }
    let d = join(parent, name.trim());
    if Path::new(&d).exists() { return Err(format!("\"{}\" already exists", name.trim())) }
    fs::create_dir(&d).map_err(|_| format!("Couldn't create \"{}\"", name.trim()))?;
    changed();
    Ok(d)
}
pub fn rename(file: &str, name: &str) -> Result<String, String> {
    if let Some(e) = name_error(name) { return Err(e) }
    if rpa::is_virtual(file) { return Err(READ_ONLY.into()) }
    let to = join(parent(file), name.trim());
    if to == file { return Ok(to) }
    if Path::new(&to).exists() && !to.eq_ignore_ascii_case(file) { return Err(format!("\"{}\" already exists", name.trim())) }
    fs::rename(file, &to).map_err(|_| format!("Couldn't rename \"{}\"", file_name(file)))?;
    moved(vec![(file.into(), to.clone())]);
    Ok(to)
}
fn moved(m: Vec<(String, String)>) {
    if !m.is_empty() { crate::library::drop_paths(&m.iter().map(|x| x.0.clone()).collect::<Vec<_>>()); crate::faces::paths_moved(&m) }
    changed();
}

fn run(title: &'static str, f: impl FnOnce() -> String + Send + 'static) {
    if BUSY.swap(true, SeqCst) { return toast("Another file operation is still running") }
    CANCEL.store(false, SeqCst);
    *lock(&PROGRESS) = Some(Progress { title, ..Default::default() });
    spawn("files", move || { let m = f(); *lock(&PROGRESS) = None; BUSY.store(false, SeqCst); toast(m) });
}
fn step(title: &'static str, done: usize, total: usize, name: &str) { *lock(&PROGRESS) = Some(Progress { title, done, total, name: name.into() }); repaint() }

pub fn copy(files: Vec<String>, dest: String) { run("Copying", move || transfer(files, &dest, false)) }
pub fn move_to(files: Vec<String>, dest: String) { run("Moving", move || transfer(files, &dest, true)) }
pub fn delete(files: Vec<String>) { run("Deleting", move || remove(files)) }
/// Into a new folder named after each archive, inside `dest` or next to the archive.
pub fn extract(archives: Vec<String>, dest: Option<String>) { run("Extracting", move || unpack(archives, dest)) }
pub fn paste(dest: String) { if let Some((f, cut)) = clip() { if cut { clear_clip(); move_to(f, dest) } else { copy(f, dest) } } }

/// "name.ext", or "name (1).ext" ... if it is taken.
pub fn free_name(dir: &str, name: &str) -> String {
    let dot = name.rfind('.').filter(|i| *i > 0).unwrap_or(name.len());
    let mut p = join(dir, name);
    let mut i = 1;
    while Path::new(&p).exists() { p = join(dir, &format!("{} ({i}){}", &name[..dot], &name[dot..])); i += 1 }
    p
}
/// (path, is folder) of everything at and under `p`, parents first.
fn tree(p: &Path) -> Vec<(PathBuf, bool)> {
    let mut v = vec![(p.to_path_buf(), p.is_dir())];
    let mut i = 0;
    while i < v.len() {
        // links to folders are not followed, so nothing outside `p` is touched
        if v[i].1 && !(i > 0 && v[i].0.is_symlink()) { for e in fs::read_dir(&v[i].0).into_iter().flatten().flatten() { let q = e.path(); let d = q.is_dir(); v.push((q, d)) } }
        i += 1;
    }
    v
}
fn files_in(p: &str) -> usize { tree(Path::new(p)).iter().filter(|x| !x.1).count() }
fn copy_file(from: &Path, to: &Path) -> bool {
    let go = || -> std::io::Result<()> { fs::copy(from, to)?; if let Ok(t) = fs::metadata(from)?.modified() { let _ = fs::File::options().write(true).open(to)?.set_modified(t); } Ok(()) };
    go().is_ok() || { let _ = fs::remove_file(to); false }
}
fn erase(p: &str) -> bool { let q = Path::new(p); if q.is_dir() && !q.is_symlink() { fs::remove_dir_all(q).is_ok() } else { fs::remove_file(q).is_ok() } }
fn unique(files: Vec<String>) -> Vec<String> { let mut s = std::collections::HashSet::new(); files.into_iter().filter(|f| Path::new(f).exists() && s.insert(f.clone())).collect() }

fn transfer(files: Vec<String>, dest: &str, mv: bool) -> String {
    let verb = if mv { "Moving" } else { "Copying" };
    if rpa::inside_archive(dest) { return "Can't add files to an archive".into() }
    if mv && files.iter().any(|f| rpa::is_virtual(f)) { return format!("{READ_ONLY}: copy the files instead") }
    for f in files.iter().filter(|f| rpa::is_virtual(f)) { step("Extracting", 0, 0, file_name(f)); rpa::ensure_tree(f); }
    let src = unique(files);
    let Ok(canon) = fs::canonicalize(dest) else { return format!("Couldn't open {}", file_name(dest)) };
    if let Some(f) = src.iter().find(|f| Path::new(f).is_dir() && fs::canonicalize(f).is_ok_and(|c| canon.starts_with(c))) { return format!("Can't put \"{}\" inside itself", file_name(f)) }
    let total: usize = src.iter().map(|f| files_in(f)).sum();
    let (mut done, mut failed, mut skipped, mut moves) = (0, 0, 0, vec![]);
    for f in &src {
        if cancelled() { break }
        if mv && fs::canonicalize(parent(f)).is_ok_and(|p| p == canon) { skipped += 1; done += files_in(f); continue }
        let to = free_name(dest, file_name(f));
        step(verb, done, total, file_name(f));
        let n = files_in(f);
        if mv && fs::rename(f, &to).is_ok() { moves.push((f.clone(), to)); done += n; continue }        // same drive: instant
        let mut ok = true;
        for (p, dir) in tree(Path::new(f)) {
            if cancelled() { ok = false; break }
            let t = Path::new(&to).join(p.strip_prefix(f).unwrap_or(Path::new("")));
            let t = if p == Path::new(f) { PathBuf::from(&to) } else { t };
            if dir { ok &= fs::create_dir_all(&t).is_ok(); continue }
            step(verb, done, total, &p.file_name().unwrap_or_default().to_string_lossy());
            if !copy_file(&p, &t) { ok = false; failed += 1 }
            done += 1;
        }
        if mv && ok { if erase(f) { moves.push((f.clone(), to)) } else { failed += 1 } }                  // to another drive
    }
    moved(moves);
    let (what, n, name) = (if mv { "Moved" } else { "Copied" }, src.len() - skipped, if file_name(dest).is_empty() { dest } else { file_name(dest) });
    if cancelled() { format!("{verb} cancelled") } else if failed > 0 { format!("{what} to {name}, {} failed", plural(failed, "file")) }
    else if n == 0 { format!("Already in {name}") } else { format!("{what} {} to {name}", items(n)) }
}

fn remove(files: Vec<String>) -> String {
    if files.iter().any(|f| rpa::is_virtual(f)) { return READ_ONLY.into() }
    if files.iter().any(|f| mount::is_mounted(f)) { return "Unmount this folder instead; a mounted folder can't be deleted here".into() }
    let src = unique(files);
    let (mut gone, mut failed) = (vec![], 0);
    for (i, f) in src.iter().enumerate() {
        if cancelled() { break }
        step("Deleting", i, src.len(), file_name(f));
        if erase(f) { gone.push(f.clone()) } else { failed += 1 }
    }
    let n = gone.len();
    if n > 0 { crate::library::drop_paths(&gone); crate::faces::paths_deleted(gone) }
    changed();
    if cancelled() { format!("Deleted {}, then cancelled", items(n)) } else if failed > 0 { format!("Deleted {}, couldn't delete {failed}", items(n)) } else { format!("Deleted {}", items(n)) }
}

fn unpack(archives: Vec<String>, dest: Option<String>) -> String {
    if dest.as_ref().is_some_and(|d| rpa::inside_archive(d)) { return "Can't extract into an archive".into() }
    step("Extracting", 0, 0, "Reading archive index…");
    let open: Vec<_> = unique(archives).into_iter().map(|a| { let i = rpa::read_index(&a).ok(); (a, i) }).collect();
    let bad = open.iter().filter(|o| o.1.is_none()).count();
    let total: usize = open.iter().map(|o| o.1.as_ref().map(|i| i.len()).unwrap_or(0)).sum();
    let (mut done, mut failed, mut out) = (0, 0, vec![]);
    for (a, i) in &open {
        let Some(i) = i else { continue };
        let name = file_name(a);
        let to = free_name(dest.as_deref().unwrap_or(parent(a)), name.rsplit_once('.').map(|x| x.0).filter(|s| !s.is_empty()).unwrap_or("archive files"));
        if fs::create_dir_all(&to).is_err() { failed += i.len(); continue }
        for (path, m) in i {
            if cancelled() { break }
            step("Extracting", done, total, path.rsplit('/').next().unwrap_or(path));
            let f = Path::new(&to).join(path);                                                            // cleaned of ".." when read
            let ok = f.parent().is_some_and(|p| fs::create_dir_all(p).is_ok()) && rpa::extract(a, m, &f).is_ok();
            if !ok { let _ = fs::remove_file(&f); failed += 1 }
            done += 1;
        }
        out.push(to);
    }
    changed();
    let wher = dest.as_deref().map(|d| if file_name(d).is_empty() { d } else { file_name(d) }).unwrap_or("the archive's folder");
    let n = done - failed.min(done);
    if cancelled() { format!("Extracting cancelled after {}", plural(n, "file")) }
    else if out.is_empty() { if bad > 0 { "Not a Ren'Py archive (or an unsupported version)".into() } else { "Nothing extracted".into() } }
    else if failed + bad > 0 { format!("Extracted {} to {wher}; {} failed", plural(n, "file"), failed + bad) }
    else { format!("Extracted {} to {}", plural(n, "file"), if out.len() == 1 { format!("{} in {wher}", file_name(&out[0])) } else { format!("{} folders in {wher}", out.len()) }) }
}

/// Bytes and files of a selection. Blocking.
pub fn size_of(files: &[String]) -> (u64, usize) {
    files.iter().fold((0, 0), |(b, n), f| {
        if let Some((x, y)) = rpa::is_virtual(f).then(|| rpa::size_of(f)).flatten() { return (b + x, n + y) }
        tree(Path::new(f)).iter().filter(|x| !x.1).fold((b, n), |(b, n), (p, _)| (b + fs::metadata(p).map(|m| m.len()).unwrap_or(0), n + 1))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn names() {
        assert!(name_error("a").is_none()); assert!(name_error("CON.txt").is_some()); assert!(name_error("a?").is_some()); assert!(name_error("x.").is_some()); assert!(name_error("lpt1").is_some()); assert!(name_error("common").is_none());
    }
    #[test] fn copies_and_moves() {
        let d = std::env::temp_dir().join(format!("ops-{}", std::process::id())); let s = |p: &str| d.join(p).to_string_lossy().into_owned();
        fs::create_dir_all(d.join("a/sub")).unwrap(); fs::create_dir_all(d.join("b")).unwrap();
        fs::write(d.join("a/x.txt"), "1").unwrap(); fs::write(d.join("a/sub/y.txt"), "2").unwrap(); fs::write(d.join("b/x.txt"), "old").unwrap();
        assert_eq!(transfer(vec![s("a/x.txt"), s("a/sub")], &s("b"), false), "Copied 2 items to b");
        assert_eq!(fs::read_to_string(d.join("b/x.txt")).unwrap(), "old"); assert_eq!(fs::read_to_string(d.join("b/x (1).txt")).unwrap(), "1");
        assert!(d.join("b/sub/y.txt").is_file() && d.join("a/sub/y.txt").is_file());
        assert_eq!(transfer(vec![s("a")], &s("a/sub"), true), "Can't put \"a\" inside itself");
        assert_eq!(size_of(&[s("a")]), (2, 2));
        fs::remove_dir_all(d).unwrap();
    }
}
