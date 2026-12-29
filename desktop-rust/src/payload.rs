//! The models, VLC, ONNX Runtime and the face engine's scripts are packed behind the program in the same .exe and unpacked
//! once per version into NestGallery-data. Layout: exe | zlib stream per file ... | index (JSON) | index length u64 | "NESTPAK1".
use crate::base::*;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

const MAGIC: &[u8; 8] = b"NESTPAK1";

/// Appends every file under `dir` to a copy of `exe`. Used by the build: `NestGallery --pack <dir> <exe> <out>`.
pub fn pack(dir: &Path, exe: &Path, out: &Path) -> io::Result<()> {
    let mut o = io::BufWriter::new(File::create(out)?);
    let mut at = io::copy(&mut File::open(exe)?, &mut o)?;
    let (mut queue, mut index) = (vec![dir.to_path_buf()], vec![]);
    let mut h = sha1_smol::Sha1::new();
    while let Some(d) = queue.pop() {
        let mut l: Vec<PathBuf> = fs::read_dir(d)?.map(|e| e.map(|e| e.path())).collect::<io::Result<_>>()?;
        l.sort();
        for p in l {
            if p.is_dir() { queue.push(p); continue }
            let data = fs::read(&p)?;
            let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::best());
            z.write_all(&data)?;
            let z = z.finish()?;
            h.update(&data);
            let name = p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
            h.update(name.as_bytes());
            index.push(serde_json::json!({ "name": name, "at": at, "packed": z.len(), "size": data.len() }));
            o.write_all(&z)?;
            at += z.len() as u64;
        }
    }
    let j = serde_json::json!({ "version": &h.digest().to_string()[..12], "files": index }).to_string();
    o.write_all(j.as_bytes())?; o.write_all(&(j.len() as u64).to_le_bytes())?; o.write_all(MAGIC)?;
    o.flush()
}

fn read_index(f: &mut File) -> io::Result<Option<serde_json::Value>> {
    let n = f.seek(SeekFrom::End(0))?;
    if n < 16 { return Ok(None) }
    f.seek(SeekFrom::End(-16))?;
    let mut b = [0; 16];
    f.read_exact(&mut b)?;
    if &b[8..] != MAGIC { return Ok(None) }
    let len = u64::from_le_bytes(b[..8].try_into().unwrap());
    if len > n - 16 || len > 16 << 20 { return Err(io::Error::other("the program file is damaged")) }
    f.seek(SeekFrom::End(-16 - len as i64))?;
    let mut j = vec![0; len as usize];
    f.read_exact(&mut j)?;
    Ok(Some(serde_json::from_slice(&j)?))
}

/// Unpacks what isn't there yet and points `resource()` at it. `step` gets 0..=1.
pub fn unpack(step: &dyn Fn(f32)) -> io::Result<()> {
    if let Some(d) = std::env::var_os("NESTGALLERY_RESOURCES") { let _ = RESOURCES.set(d.into()); return Ok(()) }
    let exe = std::env::current_exe()?;
    let mut f = File::open(&exe)?;
    let Some(ix) = read_index(&mut f)? else { return Ok(()) };                 // a plain build: the repository's own files
    let app = home().join("app");
    let to = app.join(ix["version"].as_str().unwrap_or("1"));
    if !to.join("complete").is_file() {
        let tmp = app.join(".unpacking");
        let _ = fs::remove_dir_all(&tmp);
        let empty = vec![];
        let files = ix["files"].as_array().unwrap_or(&empty);
        let total: u64 = files.iter().filter_map(|x| x["packed"].as_u64()).sum::<u64>().max(1);
        let mut done = 0;
        for x in files {
            let name = Path::new(x["name"].as_str().unwrap_or_default());
            if !name.components().all(|c| matches!(c, Component::Normal(_))) { return Err(io::Error::other("bad file name")) }
            let p = tmp.join(name);
            fs::create_dir_all(p.parent().unwrap())?;
            f.seek(SeekFrom::Start(x["at"].as_u64().unwrap_or(0)))?;
            let packed = x["packed"].as_u64().unwrap_or(0);
            let n = io::copy(&mut flate2::read::ZlibDecoder::new(io::BufReader::new((&mut f).take(packed))), &mut File::create(&p)?)?;
            if Some(n) != x["size"].as_u64() { return Err(io::Error::other(format!("{} is damaged", name.display()))) }
            done += packed;
            step(done as f32 / total as f32);
        }
        fs::write(tmp.join("complete"), "")?;
        let _ = fs::remove_dir_all(&to);
        fs::rename(&tmp, &to)?;
    }
    // earlier versions, the Java one included
    for e in fs::read_dir(&app)?.flatten() { if e.path() != to { let _ = fs::remove_dir_all(e.path()); } }
    let _ = RESOURCES.set(to);
    Ok(())
}
