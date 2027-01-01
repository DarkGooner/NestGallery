//! Settings, the pages about stored scan data, and About.
use crate::base::*;
use crate::facedb::{self as fdb, DataFolder};
use crate::ui::*;
use crate::{faces, img, nsfw};
use egui::{vec2, Rect, RichText, Sense, Ui};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

const KEYS: [(&str, &str); 17] = [("← →  Page Up/Down", "Previous / next photo"), ("Home / End", "First / last photo"), ("Mouse wheel", "Zoom a photo; volume in a video"), ("+  −  0", "Zoom in, out, reset"), ("Double-click", "Zoom to a point"),
    ("Space / K", "Play or pause"), ("Ctrl+← →  J L", "Back / forward 10 s"), ("↑ ↓  M", "Volume, mute"), ("F / F11", "Full screen"), ("I", "Details"), ("Ctrl + wheel in Photos", "More or fewer columns"),
    ("Right-click / Ctrl+click", "Select a photo or folder"), ("Ctrl+C", "Copy the selected files, to paste into another app"), ("Hold left button", "Preview"), ("Esc / Backspace", "Back"), ("Ctrl+F", "Search"), ("F5", "Refresh")];

static VERSION: AtomicU64 = AtomicU64::new(1);
fn changed() { VERSION.fetch_add(1, SeqCst); repaint() }

#[derive(Default)]
pub struct Settings { card: Load<Option<faces::Card>>, thumbs: Load<u64> }
fn section(ui: &mut Ui, t: &str, f: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(SURFACE).corner_radius(16).inner_margin(18).show(ui, |ui| { ui.set_width(ui.available_width()); ui.spacing_mut().item_spacing = vec2(8.0, 9.0); ui.label(RichText::new(t).color(PRIMARY).font(bold(15.0))); f(ui) });
    ui.add_space(14.0);
}
fn data_link(app: &mut App, ui: &mut Ui, t: &str, face: bool) {
    let (r, re) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    if re.hovered() { ui.painter().rect_filled(r.expand2(vec2(8.0, 0.0)), 8.0, RAISED); }
    line(ui, r.translate(vec2(0.0, 7.0)), t, reg(14.0), TEXT);
    line(ui, Rect::from_min_max(r.min + vec2(0.0, 28.0), r.max - vec2(30.0, 0.0)), "Scanned folders and their size; delete one folder's results or everything.", reg(12.5), DIM);
    ui.painter().text(r.right_center(), egui::Align2::RIGHT_CENTER, ic::CARET_RIGHT, reg(18.0), DIM);
    if re.clicked() { app.push(Screen::Data(Data { face, info: Default::default() })) }
}

impl Settings {
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        bar(ui, SURFACE, |ui| { back_button(ui); title(ui, "Settings", "") }, |ui| app.menu(ui, |_, _| ()));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let r = ui.available_rect_before_wrap().shrink2(vec2(16.0, 0.0));
            let two = r.width() > 780.0;
            let w = if two { (r.width() - 16.0) / 2.0 } else { r.width() };
            let col = |i: f32, y: f32| Rect::from_min_size(egui::pos2(r.min.x + i * (w + 16.0), y), vec2(w, 100.0));
            let y = r.min.y + 16.0;
            let a = ui.scope_builder(egui::UiBuilder::new().id_salt("a").max_rect(col(0.0, y)), |ui| { self.mounts(ui); self.faces(app, ui); self.nsfw(app, ui); }).response.rect;
            let b = if two { col(1.0, y) } else { col(0.0, a.max.y) };
            ui.scope_builder(egui::UiBuilder::new().id_salt("b").max_rect(b), |ui| {
                self.data(ui);
                section(ui, "Keyboard and mouse", |ui| { egui::Grid::new("keys").num_columns(2).spacing(vec2(24.0, 7.0)).show(ui, |ui| for (k, t) in KEYS { ui.label(RichText::new(k).font(bold(13.0))); ui.label(RichText::new(t).size(13.0).color(DIM)); ui.end_row() }); });
            });
        });
    }
    fn mounts(&self, ui: &mut Ui) {
        section(ui, "Mounted folders", |ui| {
            for f in mount::folders() { ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 100.0, 38.0), Sense::hover());
                line(ui, r, &mount::label(&f), bold(14.0), TEXT); line(ui, r.translate(vec2(0.0, 20.0)), &f, reg(12.0), DIM);
                if ui.add(flat("Unmount")).clicked() { unmount(&f) }
            }); }
            dim(ui, "NestGallery lists, scans and changes only these folders and their subfolders. Results of earlier scans are used only while their folder is mounted.");
            if ui.add(outlined("Mount folder…")).clicked() { mount_dialog() }
        });
    }
    fn faces(&mut self, app: &mut App, ui: &mut Ui) {
        let c = self.card.get(1, faces::nvidia).cloned();
        section(ui, "Face scan", |ui| {
            match c {
                None => dim(ui, "Looking for an NVIDIA graphics card…"),
                Some(None) => { ui.label("Sorry, face scan is only available on NVIDIA cards"); }
                Some(Some(c)) => {
                    ui.label(format!("{}{}", c.name, if c.memory.is_empty() { String::new() } else { format!(" · {}", c.memory) }));
                    if faces::installed() {
                        dim(ui, format!("Face engine: {}{}", faces::install_dir().unwrap().display(), faces::label().map(|l| format!("\nLast scan: {l}")).unwrap_or_default()));
                        if ui.add_enabled(!faces::scanning(), outlined("Uninstall the face engine…")).clicked() {
                            app.ask(confirm("Uninstall the face engine?", format!("{} is deleted. People and scan results are kept.", faces::install_dir().unwrap().display()), "Uninstall", true, |_| spawn("uninstall", || { faces::uninstall(); changed() })));
                        }
                    } else { dim(ui, "The face engine is not installed yet."); if ui.add(outlined("Set up…")).clicked() { app.go(Rail::People) } }
                }
            }
            data_link(app, ui, "Face scan data", true);
        });
    }
    fn nsfw(&self, app: &mut App, ui: &mut Ui) {
        section(ui, "NSFW scan", |ui| {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(ui.available_width() - 60.0, 40.0), egui::Layout::top_down(egui::Align::Min), |ui| dim(ui, "Finds and filters explicit photos on this PC (runs on the processor). When off, it is hidden everywhere; results of earlier scans are kept."));
                if switch(ui, app.o.nsfw) { app.o.nsfw = !app.o.nsfw; prefs("ui").set("nsfw_enabled", app.o.nsfw); if !app.o.nsfw { nsfw::stop() } }
            });
            if app.o.nsfw { data_link(app, ui, "NSFW scan data", false) }
        });
    }
    fn data(&mut self, ui: &mut Ui) {
        section(ui, "App data", |ui| {
            ui.add(egui::Label::new(home().to_string_lossy()).selectable(true).wrap());
            let t = self.thumbs.get(VERSION.load(SeqCst), || img::dir_bytes(&img::thumb_dir()));
            dim(ui, format!("Settings, scan results and thumbnails are all in this folder. Thumbnails: {}", t.map(|t| bytes(*t)).unwrap_or("…".into())));
            if ui.add(outlined("Clear thumbnails")).clicked() { spawn("clear", || { let _ = std::fs::remove_dir_all(img::thumb_dir()); changed(); toast("Thumbnails cleared") }) }
        });
    }
}

#[derive(Clone, Default)]
struct Info { summary: String, storage: String, folders: Vec<DataFolder>, away: Vec<DataFolder> }
pub struct Data { face: bool, info: Load<Info> }
impl Data {
    fn read(face: bool) -> Info {
        let all = if face { fdb::folders() } else { nsfw::folders() };
        let lib = Scope::library();
        let (folders, away): (Vec<_>, Vec<_>) = all.iter().cloned().partition(|f| lib.contains(&f.path));
        let photos: i64 = all.iter().map(|f| f.photos).sum();
        if face {
            let s = fdb::stats(None);
            let (db, th) = faces::data_bytes();
            Info { summary: if s.photos == 0 && s.people == 0 { "Nothing stored".into() } else { format!("{} · {} · {}", plural(s.photos as usize, "photo"), plural(s.faces as usize, "face"), plural2(s.people as usize, "person", "people")) }, storage: format!("Database {} · thumbnails {}", bytes(db), bytes(th)), folders, away }
        } else {
            let hits: i64 = all.iter().map(|f| f.hits).sum();
            Info { summary: if photos == 0 { "Nothing stored".into() } else { format!("{} scanned · {} with something detected", plural(photos as usize, "photo"), thousands(hits as usize)) }, storage: format!("Database {}", bytes(fdb::file_bytes("nest_nsfw.db"))), folders, away }
        }
    }
    fn what(&self, f: &DataFolder) -> String { if self.face { format!("{} · {}", plural(f.photos as usize, "photo"), plural(f.hits as usize, "face")) } else { format!("{} · {} with something detected", plural(f.photos as usize, "photo"), thousands(f.hits as usize)) } }
    fn delete(face: bool, folders: Option<Vec<String>>) {
        spawn("delete-data", move || {
            let r = match folders {
                None if face => faces::delete_data(None),
                None => { nsfw::clear(); fdb::vacuum(&nsfw::db()); Ok(()) }
                Some(v) => v.into_iter().try_for_each(|f| if face { faces::delete_data(Some(f)) } else { nsfw::delete_folder(&f).map_err(|e| e.to_string()) }),
            };
            if let Err(e) = r { toast(e) } else { toast("Deleted") }
            changed();
        });
    }
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let face = self.face;
        bar(ui, SURFACE, |ui| { back_button(ui); title(ui, if face { "Face scan data" } else { "NSFW scan data" }, "") }, |_| ());
        let busy = if face { faces::scanning() } else { nsfw::scanning() };
        let Some(d) = self.info.get(hash((VERSION.load(SeqCst), faces::REVISION.load(SeqCst), busy)), move || Data::read(face)).cloned() else { return };
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| egui::Frame::NONE.inner_margin(16).show(ui, |ui| {
            ui.set_max_width(860.0);
            section(ui, &d.summary, |ui| {
                dim(ui, &d.storage);
                if busy { ui.label(RichText::new(if face { "A face scan is running. Stop it to delete data." } else { "An NSFW scan is running. Stop it to delete data." }).color(ERROR)); }
                dim(ui, if face { "Deleting a folder forgets the faces found in its photos (the photos are not touched). People left without faces disappear unless you named them. Scanning the folder again indexes it again." } else { "Deleting a folder forgets the NSFW results of its photos (the photos are not touched). Scanning the folder again redoes them." });
                if ui.add_enabled(!busy && d.summary != "Nothing stored", outlined("Delete all")).clicked() {
                    app.ask(confirm("Delete all?", if face { "Every scanned face and person is forgotten, including the names you gave and your \"Same person?\" answers. The photos are not touched. This cannot be undone." } else { "Every NSFW result is forgotten. The photos are not touched. This cannot be undone." }, "Delete all", true, move |_| Data::delete(face, None)));
                }
            });
            if !d.away.is_empty() {
                let sum = DataFolder { path: String::new(), photos: d.away.iter().map(|f| f.photos).sum(), hits: d.away.iter().map(|f| f.hits).sum() };
                if self.row(ui, "Unmounted folders", &format!("{}, not used. Mount the folder again to get the results back without a new scan.", self.what(&sum)), !busy) {
                    let v = d.away.iter().map(|f| f.path.clone()).collect();
                    app.ask(confirm("Delete the data of unmounted folders?", "Their scan results are forgotten; mounting them again needs a new scan. The photos are not touched.", "Delete", true, move |_| Data::delete(face, Some(v))));
                }
            }
            if d.folders.is_empty() && d.away.is_empty() { dim(ui, "Nothing scanned yet.") }
            for f in &d.folders {
                if self.row(ui, &f.path, &self.what(f), !busy) {
                    let p = f.path.clone();
                    app.ask(confirm("Delete this folder's data?", format!("Forget {} of \"{}\"?", self.what(f), file_name(&f.path)), "Delete", true, move |_| Data::delete(face, Some(vec![p]))));
                }
            }
        }));
    }
    fn row(&self, ui: &mut Ui, t: &str, s: &str, on: bool) -> bool {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 48.0, 48.0), Sense::hover());
            line(ui, r.translate(vec2(4.0, 5.0)), t, reg(14.0), TEXT); line(ui, r.translate(vec2(4.0, 26.0)), s, reg(12.0), DIM);
            icon(ui, ic::TRASH, "Delete this data", on)
        }).inner
    }
}

pub fn build_label() -> String { format!("NestGallery ({BRANCH}) {RUN}") }
pub fn about(_: &mut App, ui: &mut Ui) {
    bar(ui, SURFACE, |ui| { back_button(ui); title(ui, "About", "") }, |_| ());
    egui::Frame::NONE.inner_margin(20).show(ui, |ui| {
        ui.set_max_width(640.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.label(RichText::new(build_label()).font(bold(24.0)));
        dim(ui, "Offline gallery with face recognition on this PC");
        ui.add_space(8.0);
        section(ui, "This build", |ui| { egui::Grid::new("about").num_columns(2).spacing(vec2(30.0, 7.0)).show(ui, |ui| for (k, v) in [("Version", env!("CARGO_PKG_VERSION").to_string()), ("Branch", BRANCH.into()), ("Build", if RUN == "local" { "Local build".into() } else { format!("Workflow run #{RUN}") }), ("Memory for pictures", bytes(crate::tex::bytes_used() as u64))] { ui.label(RichText::new(k).color(DIM)); ui.label(v); ui.end_row() }); });
        section(ui, "Source code", |ui| {
            ui.label(REPO_URL.trim_start_matches("https://"));
            ui.horizontal(|ui| { if ui.add(primary("Open on GitHub")).clicked() { open_externally(REPO_URL) } if ui.add(outlined("Copy")).clicked() { ui.ctx().copy_text(format!("{}\n{REPO_URL}", build_label())); toast("Copied") } });
        });
        dim(ui, "Video: LibVLC (LGPL). Icons: Phosphor.");
    });
}
