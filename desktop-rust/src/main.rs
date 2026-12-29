#![windows_subsystem = "windows"]
mod base; mod cluster; mod facedb; mod faces; mod fsx; mod img; mod library; mod nsfw; mod nsfw_ui; mod ops; mod payload; mod people; mod raster; mod rpa; mod screens; mod selftest; mod settings; mod tex; mod ui; mod viewer; mod vlc; mod win;

fn message(text: &str) {
    #[cfg(windows)] unsafe {
        use windows::{core::*, Win32::UI::WindowsAndMessaging::*};
        MessageBoxW(None, &HSTRING::from(text), w!("NestGallery"), MB_OK | MB_ICONINFORMATION);
    }
    #[cfg(not(windows))] eprintln!("{text}");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(|s| s.as_str()).unwrap_or("");
    if arg(0) == "--pack" { payload::pack(arg(1).as_ref(), arg(2).as_ref(), arg(3).as_ref()).expect("pack"); return }
    let helper = matches!(arg(0), "--video-helper" | "--nsfw-helper");
    if helper {
        let _ = payload::unpack(&|_| ());
        if arg(0) == "--video-helper" { vlc::helper_main() } else { nsfw::helper_main(arg(1).parse().unwrap_or(1)) }
        return;
    }
    // one window per data folder: two would write the same databases
    let running = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(base::home().join("running.lock"));
    if let Ok(f) = &running && f.try_lock().is_err() { return message("NestGallery is already running.") }
    if let Err(e) = win::unpack() { return message(&format!("NestGallery could not unpack its files into {}:\n{e}", base::home().display())) }
    if arg(0) == "--self-test" { std::process::exit(selftest::run()) }
    if let Err(e) = win::run() { message(&format!("NestGallery could not open its window: {e}")) }
}
