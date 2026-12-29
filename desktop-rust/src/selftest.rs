//! `NestGallery.exe --self-test`: loads every native part and writes what happened to self-test.txt in the data folder.
use crate::base::*;
use crate::{faces, img, nsfw};

pub fn run() -> i32 {
    let (mut out, mut failed) = (String::new(), 0);
    let mut check = |name: &str, r: Result<String, String>| { let (a, b) = match r { Ok(s) => ("OK    ", s), Err(s) => { failed += 1; ("FAIL  ", s) } }; out += &format!("{a}{name}: {b}\n") };
    let dir = cache_dir().join("self-test");
    let _ = std::fs::create_dir_all(&dir);
    check("resources", std::fs::read_dir(resource("assets")).map(|r| format!("{} files", r.count())).map_err(|e| e.to_string()));
    prefs("test").set("a", 5);
    check("settings", if prefs("test").int("a", 0) == 5 { Ok("written".into()) } else { Err("not kept".into()) });
    let p = img::Pic { w: 1600, h: 1200, px: (0..1600 * 1200u32).flat_map(|i| [(i * 37) as u8, (i >> 8) as u8, i as u8, 255]).collect() };
    let f = dir.join("a.jpg");
    let _ = std::fs::write(&f, p.jpeg(90, [0; 3]).unwrap());
    check("picture", img::thumbnail(&f.to_string_lossy(), 320).map(|t| format!("{}x{}", t.w, t.h)).ok_or("no thumbnail".into()));
    check("face database", crate::facedb::db().query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).map(|v| v.to_string()).map_err(|e| e.to_string()));
    check("nsfw model", nsfw::Detector::load(2).and_then(|mut d| d.detect(&p, p.w, p.h)).map(|v| format!("ran, {} detections", v.len())));
    check("vlc", crate::vlc::check().map(|_| "loaded".into()));
    if let Ok(v) = std::env::var("NESTGALLERY_TEST_VIDEO") { check("video frame", crate::vlc::grab(&v, 320).map(|p| format!("{}x{}, {} ms", p.w, p.h, crate::vlc::duration(&v))).ok_or("no frame".into())) }
    if let Ok(d) = std::env::var("NESTGALLERY_TEST_INSTALL") {
        let _ = std::fs::create_dir_all(&d);
        faces::install(d.into());
        while faces::installing() { std::thread::sleep(std::time::Duration::from_millis(500)) }
        check("face engine install", match faces::install_state() { faces::Install::Failed { message, log } => Err(format!("{message}\n{}", log[log.len().saturating_sub(25)..].join("\n"))), _ => faces::install_dir().map(|d| d.display().to_string()).ok_or("not installed".into()) });
        check("face engine", faces::faces_in(&std::env::var("NESTGALLERY_TEST_FACE").unwrap_or_default()).and_then(|f| if f.len() == 1 { Ok("1 face".into()) } else { Err(format!("{} faces", f.len())) }));
        faces::stop_engine();
    }
    out += &format!("INFO  nvidia: {}\n", faces::nvidia().map(|c| format!("{}, driver {}", c.name, c.driver)).unwrap_or("none".into()));
    out += &if failed == 0 { "ALL OK\n".to_string() } else { format!("{failed} FAILED\n") };
    print!("{out}");
    let _ = std::fs::write(home().join("self-test.txt"), &out);
    (failed > 0) as i32
}
