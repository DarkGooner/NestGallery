//! Albums, Photos, one album, the file explorer with the mounted folders on top, everything below a folder, search.
use crate::base::*;
use crate::fsx::{self, Entry, Kind};
use crate::library::{self, Items};
use crate::ui::*;
use crate::{ops, rpa};
use egui::{vec2, Align2, Color32, Rect, RichText, Sense, Ui};
use std::collections::HashMap;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex, Weak};

pub const VIDEOS: &str = "videos";

// ---- Albums / Photos ------------------------------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct Gallery { pub photos: bool, pub sel: Option<Sel>, t: Timeline, albums: Vec<library::Album>, videos: Vec<u32>, seen: u64 }

/// Photos by day (by month when zoomed far out).
#[derive(Default)]
struct Timeline { items: Items, pick: Option<Vec<u32>>, sections: Vec<(String, usize)>, key: u64 }
impl Timeline {
    fn update(&mut self, items: &Items, album: Option<&str>, columns: usize) {
        let today = chrono::Local::now().date_naive();
        let k = hash((library::REVISION.load(SeqCst), columns > 14, today, Arc::as_ptr(items) as usize));
        if self.key == k { return }
        self.key = k;
        self.items = items.clone();
        self.pick = album.map(|a| items.iter().enumerate().filter(|(_, i)| if a == VIDEOS { i.e.is_video() } else { parent(&i.e.path) == a }).map(|x| x.0 as u32).collect());
        self.sections.clear();
        use chrono::Datelike;
        let mut last = i32::MIN;
        for i in 0..self.len() {
            let day = self.at(i).day;
            let Some(d) = chrono::NaiveDate::from_num_days_from_ce_opt(day + 719_163) else { continue };
            let k = if columns > 14 { d.year() * 12 + d.month0() as i32 } else { day };
            if k == last { continue }
            last = k;
            let ago = (today - d).num_days();
            let name = if columns > 14 { d.format("%B %Y").to_string() } else { match ago { 0 => "Today".into(), 1 => "Yesterday".into(), 2..=6 => d.format("%A").to_string(), _ if d.year() == today.year() => d.format("%a, %-d %b").to_string(), _ => d.format("%a, %-d %b %Y").to_string() } };
            self.sections.push((name, i));
        }
    }
    fn len(&self) -> usize { self.pick.as_ref().map(|p| p.len()).unwrap_or(self.items.len()) }
    fn at(&self, i: usize) -> &library::Item { &self.items[self.pick.as_ref().map(|p| p[i] as usize).unwrap_or(i)] }
    fn show(&self, app: &mut App, ui: &mut Ui, id: &str, sel: &mut Option<Sel>) {
        let wheel = ui.input_mut(|i| if i.modifiers.command { let z = i.zoom_delta(); std::mem::take(&mut i.smooth_scroll_delta); z } else { 1.0 });
        zoom(app, ui, wheel);
        let open = Grid { id: egui::Id::new(id), n: self.len(), cols: app.o.columns, names: false, large: false, sections: &self.sections, entry: &|i| &self.at(i).e, corner: &|i| { let m = self.at(i).ms; if m > 0 { hms(m as i64) } else { String::new() } }, badge: &none }.show(app, ui, sel, |_, _| ());
        if let Some(i) = open { app.view((0..self.len()).map(|i| self.at(i).e.clone()).collect(), i) }
    }
    fn all(&self) -> Vec<Arc<str>> { (0..self.len()).map(|i| self.at(i).e.path.clone()).collect() }
}
/// Ctrl + wheel: more or fewer columns, one step per notch.
fn zoom(app: &mut App, ui: &Ui, z: f32) {
    if z == 1.0 { return }
    let id = egui::Id::new("zoom");
    let t = ui.data_mut(|d| { let v = d.get_temp_mut_or(id, 1.0f32); *v *= z; *v });
    let step = if t > 1.12 { -1 } else if t < 0.89 { 1 } else { return };
    ui.data_mut(|d| d.insert_temp(id, 1.0f32));
    let n = (app.o.columns as i64 + step).clamp(2, 24);
    app.o.columns = n as usize;
    prefs("ui").set("gallery_columns", n);
}
fn open_people(app: &mut App, folder: &str, name: &str) { app.push(Screen::People(crate::people::People::new(folder, name))) }
fn open_nsfw(app: &mut App, folder: &str, name: &str) { app.push(Screen::Nsfw(crate::nsfw_ui::Page::new(folder, name))) }

impl Gallery {
    pub fn new(photos: bool) -> Gallery { Gallery { photos, ..Default::default() } }
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let items = library::items();
        if let Some(i) = &items { self.t.update(i, None, app.o.columns) }
        let mut sel = self.sel.take();
        if sel.is_some() { app.select_bar(ui, &mut sel, || self.t.all(), |_, _, _| ()) } else {
            bar(ui, SURFACE, |ui| title(ui, if self.photos { "Photos" } else { "Albums" }, ""), |ui| {
                app.menu(ui, |app, ui| {
                    if self.photos && item(ui, ic::CHECK_CIRCLE, "Select", self.t.len() > 0) { sel = Some(Sel::new()) }
                    if item(ui, ic::SMILEY, "People", true) { app.go(Rail::People) }
                    if app.o.nsfw && item(ui, ic::SHIELD_CHECK, "NSFW scan", true) { app.go(Rail::Nsfw) }
                });
                if icon(ui, ic::MAGNIFYING_GLASS, "Search (Ctrl+F)", true) { app.search() }
            });
        }
        self.sel = sel;
        let Some(items) = items else { ui.centered_and_justified(|ui| ui.spinner()); return };
        if items.is_empty() { return empty(ui, ic::IMAGES, "No photos or videos yet", "Photos and videos in the mounted folders and their subfolders show up here.") }
        if self.photos { return self.t.show(app, ui, "photos", &mut self.sel) }
        let k = hash((library::REVISION.load(SeqCst), Arc::as_ptr(&items) as usize));
        if self.seen != k { self.seen = k; self.albums = library::albums(&items); self.videos = items.iter().enumerate().filter(|x| x.1.e.is_video()).map(|x| x.0 as u32).collect() }
        let videos = library::Album { path: VIDEOS.into(), name: "Videos".into(), items: std::mem::take(&mut self.videos) };
        let list: Vec<&library::Album> = (!videos.items.is_empty()).then_some(&videos).into_iter().chain(&self.albums).collect();
        cards(ui, "albums", list.len(), 190.0, 56.0, |ui, i, c| {
            let a = list[i];
            let re = ui.interact(c, egui::Id::new(("album", &a.path)), Sense::click()).on_hover_text(if a.path == VIDEOS { "All videos" } else { &a.path });
            let pic = Rect::from_min_size(c.min, vec2(c.width(), c.width()));
            thumb(ui.painter(), pic, &items[a.items[0] as usize].e, 14.0);
            if re.hovered() { ui.painter().rect_filled(pic, 14.0, Color32::from_white_alpha(14)); }
            if a.path == VIDEOS { ui.painter().text(pic.min + vec2(12.0, 12.0), Align2::LEFT_TOP, ic::PLAY_CIRCLE, reg(24.0), Color32::WHITE); }
            line(ui, Rect::from_min_size(pic.left_bottom() + vec2(4.0, 7.0), vec2(c.width() - 8.0, 20.0)), &a.name, bold(14.0), TEXT);
            line(ui, Rect::from_min_size(pic.left_bottom() + vec2(4.0, 27.0), vec2(c.width() - 8.0, 18.0)), &plural(a.items.len(), "item"), reg(12.0), DIM);
            if re.clicked() { app.push(Screen::Album(Album { path: a.path.clone(), name: a.name.clone(), sel: None, t: Default::default() })) }
        });
        self.videos = videos.items;
    }
}

/// Evenly spaced cards of about `w` points, only the visible ones drawn. Square plus `extra` below.
pub fn cards(ui: &mut Ui, id: &str, n: usize, w: f32, extra: f32, mut draw: impl FnMut(&mut Ui, usize, Rect)) {
    egui::ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| card_rows(ui, n, w, |cw| cw + extra, &mut draw));
}
pub fn card_rows(ui: &mut Ui, n: usize, w: f32, height: impl Fn(f32) -> f32, draw: &mut dyn FnMut(&mut Ui, usize, Rect)) {
    let (pad, gap) = (14.0, 14.0);
    let full = ui.available_width() - 2.0 * pad;
    let cols = columns(full + gap, w + gap);
    let cw = ((full + gap) / cols as f32 - gap).floor();
    let ch = height(cw);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), pad * 2.0 + n.div_ceil(cols) as f32 * (ch + gap)), Sense::hover());
    let clip = ui.clip_rect();
    for i in 0..n {
        let c = Rect::from_min_size(area.min + vec2(pad + (i % cols) as f32 * (cw + gap), pad + (i / cols) as f32 * (ch + gap)), vec2(cw, ch));
        if c.max.y >= clip.min.y && c.min.y <= clip.max.y { draw(ui, i, c) }
    }
}

pub struct Album { pub path: String, name: String, pub sel: Option<Sel>, t: Timeline }
impl Album {
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        if let Some(i) = library::items() { self.t.update(&i, Some(&self.path), app.o.columns) }
        let mut sel = self.sel.take();
        if sel.is_some() { app.select_bar(ui, &mut sel, || self.t.all(), |_, _, _| ()) } else {
            bar(ui, SURFACE, |ui| { back_button(ui); title(ui, &self.name, &plural(self.t.len(), "item")) }, |ui| {
                app.menu(ui, |app, ui| {
                    if item(ui, ic::CHECK_CIRCLE, "Select", self.t.len() > 0) { sel = Some(Sel::new()) }
                    if self.path != VIDEOS {
                        if item(ui, ic::SMILEY, "People", true) { open_people(app, &self.path, &self.name) }
                        if app.o.nsfw && item(ui, ic::SHIELD_CHECK, "NSFW scan", true) { open_nsfw(app, &self.path, &self.name) }
                        if item(ui, ic::FOLDER_OPEN, "Show in Folders", true) { app.push(Screen::Folder(Folder::new(&self.path))) }
                    }
                });
            });
        }
        if self.t.len() == 0 { empty(ui, ic::IMAGES, "This album is empty", ""); } else { let id = format!("album {}", self.path); self.t.show(app, ui, &id, &mut sel) }
        self.sel = sel;
    }
}

// ---- file explorer ----------------------------------------------------------------------------------------------------------------------------

pub fn welcome(app: &mut App, ui: &mut Ui) {
    let r = ui.max_rect();
    ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_center_size(r.center(), vec2(560.0_f32.min(r.width() - 40.0), 420.0_f32.min(r.height())))), |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
        ui.label(RichText::new(ic::FOLDER_SIMPLE_STAR).size(56.0).color(PRIMARY));
        ui.label(RichText::new("Welcome to NestGallery").font(bold(28.0)));
        ui.label(RichText::new("Choose a folder with photos and videos. NestGallery lists, scans and changes only the folders you mount, including their subfolders. You can mount more at any time.").color(DIM));
        ui.add_space(8.0);
        if ui.add(primary(&format!("{}  Choose folder…", ic::FOLDER_OPEN))).clicked() { mount_dialog() }
        recent(app, ui);
    });
}
fn recent(app: &mut App, ui: &mut Ui) {
    let v = mount::recent();
    if v.is_empty() { return }
    let st = app.mount_state();
    ui.add_space(12.0);
    ui.label(RichText::new("Recently unmounted").color(PRIMARY).font(bold(14.0)));
    for f in v {
        let there = st.get(&f).map(|s| s.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2((ui.available_width() - 130.0).max(100.0), 40.0), Sense::hover());
            line(ui, r, if file_name(&f).is_empty() { &f } else { file_name(&f) }, bold(14.0), TEXT);
            line(ui, r.translate(vec2(0.0, 20.0)), &if there == Some(false) { format!("Not available now · {f}") } else { f.clone() }, reg(12.0), DIM);
            if ui.add_enabled(there == Some(true), flat("Mount")).clicked() { mount_folder(&f) }
            if icon(ui, ic::X, "Remove from this list", true) { mount::forget_recent(&f) }
        });
    }
}

pub struct Folder { pub path: String, pub sel: Option<Sel>, list: Load<Vec<Entry>>, counts: Load<HashMap<Arc<str>, usize>> }
impl Folder {
    pub fn new(p: &str) -> Folder { Folder { path: p.into(), sel: None, list: Default::default(), counts: Default::default() } }
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        if self.path == mount::top() { return self.mounts(app, ui) }
        let path = self.path.clone();
        let o = app.list_opts();
        let key = hash((&path, o, ops::REVISION.load(SeqCst)));
        let p = path.clone();
        self.list.get(key, move || fsx::list(&p, o));
        let list = self.list.value.as_deref();
        let v: &[Entry] = list.unwrap_or_default();
        let name = if mount::is_mounted(&path) { mount::label(&path) } else { rpa::origin(&path).filter(|o| o.1.is_empty()).map(|o| file_name(&o.0).to_string()).unwrap_or(file_name(&path).into()) };
        let archive = rpa::inside_archive(&path);
        let nf = v.iter().take_while(|e| e.is_folder()).count();
        let mut sel = self.sel.take();
        if sel.is_some() { app.select_bar(ui, &mut sel, || v.iter().map(|e| e.path.clone()).collect(), |_, _, _| ()) } else {
            bar(ui, SURFACE, |ui| {
                back_button(ui);
                title(ui, &name, &if list.is_none() { String::new() } else { format!("{} · {}", plural(nf, "folder"), plural(v.len() - nf, "item")) })
            }, |ui| {
                app.menu(ui, |app, ui| {
                    if !archive && item(ui, ic::FOLDER_PLUS, "New folder", true) {
                        let p = path.clone();
                        app.ask(Dialog::Input { title: "New folder".into(), label: "Name", button: "Create", text: String::new(), error: None, fresh: true, act: Some(Box::new(move |_, t| ops::create_folder(&p, t).map(|_| ()))) });
                    }
                    if item(ui, ic::CHECK_CIRCLE, "Select", !v.is_empty()) { sel = Some(Sel::new()) }
                    if ops::clip().is_some() && !archive && item(ui, ic::CLIPBOARD, "Paste here", true) { ops::paste(path.clone()) }
                    if item(ui, ic::SORT_ASCENDING, &format!("Sort by: {}", app.o.sort.label().to_lowercase()), true) { let (by, desc) = (app.o.sort, app.o.desc); app.ask(Dialog::Sort { by, desc }) }
                    if item(ui, ic::INFO, "Folder properties", true) { app.ask(Dialog::Properties(vec![rpa::origin(&path).filter(|o| o.1.is_empty()).map(|o| o.0).unwrap_or(path.clone())], Default::default())) }
                    if mount::is_mounted(&path) { if item(ui, ic::EJECT, "Unmount this folder", true) { unmount(&path) } } else if !archive {
                        if item(ui, ic::PENCIL_SIMPLE, "Rename this folder", true) {
                            let p = path.clone();
                            app.ask(Dialog::Input { title: "Rename folder".into(), label: "Name", button: "Rename", text: file_name(&path).into(), error: None, fresh: true, act: Some(Box::new(move |a, t| {
                                let n = ops::rename(&p, t)?;
                                a.act(move |a| a.replace_top(Screen::Folder(Folder::new(&n))));
                                Ok(())
                            })) });
                        }
                        if item(ui, ic::TRASH, "Delete this folder", true) { app.ask_delete(vec![path.clone()]); }
                    }
                });
                if icon(ui, ic::SMILEY, "Faces in this folder", !archive) { open_people(app, &path, &name) }
                if app.o.nsfw && icon(ui, ic::SHIELD_CHECK, "NSFW scan and filters for this folder", !archive) { open_nsfw(app, &path, &name) }
                look_button(app, ui);
                if icon(ui, ic::TREE_STRUCTURE, "Browse all media in this folder recursively", true) { app.push(Screen::Explore(Explore::new(&path, &name))) }
                if icon(ui, ic::MAGNIFYING_GLASS, "Search (Ctrl+F)", true) { app.search() }
            });
        }
        self.crumbs(app, ui, &name);
        let gone = list.is_some() && !archive && !std::path::Path::new(&path).is_dir();
        let mut open = None;
        if list.is_none() { ui.centered_and_justified(|ui| ui.spinner()); } else if v.is_empty() { empty(ui, ic::FOLDER, if gone { "This folder is not available now" } else { "Nothing here" }, "") } else if app.o.large {
            let dirs: Vec<Arc<str>> = v[..nf].iter().map(|e| e.path.clone()).collect();
            self.counts.get(key, move || dirs.into_iter().map(|d| { let n = fsx::count_media(&d); (d, n) }).collect());
            open = rows(app, ui, &path, v, &mut sel, self.counts.value.as_ref());
        } else {
            let cols = columns(ui.available_width(), 160.0);
            open = Grid { id: egui::Id::new(&path), n: v.len(), cols, names: app.o.names || nf > 0, large: false, sections: &[], entry: &|i| &v[i], corner: &none, badge: &none }.show(app, ui, &mut sel, |_, _| ());
        }
        if let Some(i) = open {
            let e = &v[i];
            if e.is_folder() { app.push(Screen::Folder(Folder::new(&e.path))) }
            else if e.is_media() { let m: Vec<Entry> = v.iter().filter(|e| e.is_media()).cloned().collect(); let at = m.iter().position(|x| x.path == e.path).unwrap_or(0); app.view(m, at) }
            else { let p = e.path.clone(); spawn("open", move || if rpa::ensure(&p) { open_externally(&p) }) }
        }
        self.sel = sel;
        app.paste_bar(ui, &path);
    }

    /// Where we are, each part a link.
    fn crumbs(&self, app: &mut App, ui: &mut Ui, name: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let Some(m) = mount::folders().into_iter().filter(|m| is_in(&self.path, m)).max_by_key(|m| m.len()) else { return line(ui, r.shrink2(vec2(16.0, 6.0)), name, reg(12.5), DIM) };
        let mut parts = vec![(mount::label(&m), m.clone())];
        let mut at = m.clone();
        for p in self.path[m.len()..].split(SEP).filter(|p| !p.is_empty()) { at = join(&at, p); parts.push((p.into(), at.clone())) }
        ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0; ui.spacing_mut().button_padding = vec2(4.0, 2.0);
            if ui.add(egui::Button::new(RichText::new(ic::HOUSE).color(DIM)).fill(Color32::TRANSPARENT)).on_hover_text("Mounted folders").clicked() { app.go(Rail::Folders) }
            let n = parts.len();
            for (i, (t, p)) in parts.into_iter().enumerate() {
                ui.label(RichText::new(ic::CARET_RIGHT).size(11.0).color(DIM));
                if ui.add(egui::Button::new(RichText::new(t).size(12.5).color(if i + 1 == n { TEXT } else { DIM })).fill(Color32::TRANSPARENT)).clicked() && i + 1 < n { app.act(move |a| a.open_folder(&p)) }
            }
        });
    }

    /// The top: every mounted folder, with mounting and unmounting.
    fn mounts(&mut self, app: &mut App, ui: &mut Ui) {
        bar(ui, SURFACE, |ui| title(ui, "Folders", ""), |ui| {
            app.menu(ui, |_, _| ());
            if icon(ui, ic::MAGNIFYING_GLASS, "Search all folders", true) { app.search() }
            if icon(ui, ic::TREE_STRUCTURE, "Browse all media in every folder", true) { app.push(Screen::Explore(Explore::new(mount::top(), "Mounted folders"))) }
            if ui.add(primary(&format!("{}  Mount folder…", ic::FOLDER_PLUS))).clicked() { mount_dialog() }
        });
        let st = app.mount_state();
        let f = mount::folders();
        egui::ScrollArea::vertical().id_salt("mounts").auto_shrink(false).show(ui, |ui| {
            card_rows(ui, f.len(), 320.0, |_| 92.0, &mut |ui, i, c| {
                let (d, s) = (&f[i], st.get(&f[i]));
                let away = s.is_some_and(|s| !s.0);
                let re = ui.interact(c, egui::Id::new(("mount", d)), if away { Sense::hover() } else { Sense::click() }).on_hover_text(d);
                ui.painter().rect_filled(c, 16.0, if re.hovered() && !away { CONTAINER } else { SURFACE });
                ui.painter().text(c.left_center() + vec2(34.0, 0.0), Align2::CENTER_CENTER, if away { ic::FOLDER_DASHED } else { ic::FOLDER }, reg(36.0), if away { DIM } else { PRIMARY });
                let t = Rect::from_min_max(c.min + vec2(66.0, 16.0), c.max - vec2(52.0, 0.0));
                line(ui, t, &mount::label(d), bold(16.0), TEXT);
                line(ui, t.translate(vec2(0.0, 23.0)), d, reg(12.0), DIM);
                let n = match s { Some((false, _)) => "Not available now".into(), Some((_, Some(1))) => "1 photo or video".into(), Some((_, Some(n))) => format!("{} photos and videos", thousands(*n)), _ => "Reading…".into() };
                line(ui, t.translate(vec2(0.0, 41.0)), &n, reg(12.0), if away { ERROR } else { DIM });
                let e = Rect::from_center_size(c.right_center() - vec2(28.0, 0.0), vec2(38.0, 38.0));
                let b = ui.interact(e, egui::Id::new(("eject", d)), Sense::click()).on_hover_text(format!("Unmount {}", mount::label(d)));
                if b.hovered() { ui.painter().circle_filled(e.center(), 19.0, OUTLINE); }
                ui.painter().text(e.center(), Align2::CENTER_CENTER, ic::EJECT, reg(20.0), TEXT);
                if b.clicked() { unmount(d) } else if re.clicked() && !b.hovered() { app.push(Screen::Folder(Folder::new(d))) }
            });
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(18, 0)).show(ui, |ui| recent(app, ui));
        });
    }
}
fn look_button(app: &mut App, ui: &mut Ui) {
    if icon(ui, if app.o.large { ic::GRID_FOUR } else { ic::LIST }, if app.o.large { "Grid view" } else { "List view" }, true) { app.o.large = !app.o.large; prefs("ui").set("list_mode", app.o.large) }
}

/// The explorer's list view: name, size and date per line.
fn rows(app: &mut App, ui: &mut Ui, id: &str, v: &[Entry], sel: &mut Option<Sel>, counts: Option<&HashMap<Arc<str>, usize>>) -> Option<usize> {
    let mut open = None;
    egui::ScrollArea::vertical().id_salt(("rows", id)).auto_shrink(false).show_rows(ui, 52.0, v.len(), |ui, range| for i in range {
        let e = &v[i];
        let (r, re) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
        let on = sel.as_ref().is_some_and(|s| s.contains(&e.path));
        if on || re.hovered() { ui.painter().rect_filled(r.shrink2(vec2(6.0, 1.0)), 8.0, if on { PICKED } else { SURFACE }); }
        let t = Rect::from_min_size(r.min + vec2(16.0, 4.0), vec2(44.0, 44.0));
        if e.is_media() { thumb(ui.painter(), t, e, 6.0); } else { ui.painter().text(t.center(), Align2::CENTER_CENTER, file_icon(e), reg(28.0), if e.is_folder() { PRIMARY } else { DIM }); }
        line(ui, Rect::from_min_max(r.min + vec2(74.0, 8.0), r.max - vec2(60.0, 0.0)), e.name(), reg(14.0), TEXT);
        let s = if e.is_folder() { match counts.and_then(|c| c.get(&e.path)) { Some(n) if *n > 0 => format!("{}{}", plural(*n, "item"), if e.kind == Kind::Archive { " · archive" } else { "" }), _ if e.kind == Kind::Archive => "Ren'Py archive".into(), _ => date_time(e.modified) } } else { format!("{} · {}", bytes(e.size), date_time(e.modified)) };
        line(ui, Rect::from_min_max(r.min + vec2(74.0, 28.0), r.max - vec2(60.0, 0.0)), &s, reg(12.0), DIM);
        if sel.is_some() { mark(ui.painter(), r.right_center() - vec2(28.0, 0.0), on) }
        if pick(app, ui, &re, e, sel) { open = Some(i) }
    });
    open
}

impl App {
    /// Shows a folder with its parents below it, so Back goes up.
    pub fn open_folder(&mut self, p: &str) {
        let mut v = vec![Screen::Folder(Folder::new(mount::top()))];
        if let Some(m) = mount::folders().into_iter().filter(|m| is_in(p, m)).max_by_key(|m| m.len()) {
            let mut at = m.clone();
            v.push(Screen::Folder(Folder::new(&at)));
            for x in p[m.len()..].split(SEP).filter(|x| !x.is_empty()) { at = join(&at, x); v.push(Screen::Folder(Folder::new(&at))) }
        }
        self.set_stack(v);
    }
}

// ---- everything below a folder --------------------------------------------------------------------------------------------------------------------

#[derive(Default)]
struct Found { fresh: Vec<Entry>, done: bool }
/// A walk in the background; it stops when nobody holds it any more.
#[derive(Default)]
struct Walk { shared: Arc<Mutex<Found>>, items: Vec<Entry>, done: bool, key: u64, fresh: bool }
impl Walk {
    fn update(&mut self, root: &str, hide: bool) {
        let k = hash((root, hide, rpa::enabled(), ops::REVISION.load(SeqCst)));
        if self.key != k {
            // the old list stays until the new one is complete
            let first = self.key == 0;
            self.key = k;
            self.shared = Default::default();
            self.done = false;
            let (w, root): (Weak<Mutex<Found>>, String) = (Arc::downgrade(&self.shared), root.into());
            spawn("explore", move || {
                let mut all = vec![];
                fsx::explore(&root, hide, |m| { let Some(s) = w.upgrade() else { return false }; if first { if !m.is_empty() { lock(&s).fresh.extend(m); repaint_in(80) } } else { all.extend(m) } true });
                if let Some(s) = w.upgrade() { let mut s = lock(&s); if !first { s.fresh = all } s.done = true; repaint() }
            });
            self.fresh = first;
        }
        let mut s = lock(&self.shared);
        if s.done && !self.done { self.done = true; if !self.fresh { self.items.clear() } }
        if self.fresh || s.done { self.items.append(&mut s.fresh) }
    }
}
pub struct Explore { pub root: String, name: String, pub sel: Option<Sel>, w: Walk }
impl Explore {
    pub fn new(root: &str, name: &str) -> Explore { Explore { root: root.into(), name: name.into(), sel: None, w: Default::default() } }
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        self.w.update(&self.root, app.o.hide_hidden);
        let v = &self.w.items;
        let mut sel = self.sel.take();
        if sel.is_some() { app.select_bar(ui, &mut sel, || v.iter().map(|e| e.path.clone()).collect(), |_, _, _| ()) } else {
            let archive = rpa::inside_archive(&self.root);
            bar(ui, SURFACE, |ui| { back_button(ui); title(ui, &self.name, &if self.w.done { format!("{} · all subfolders", plural(v.len(), "item")) } else { format!("Scanning… {} found", thousands(v.len())) }) }, |ui| {
                app.menu(ui, |_, ui| {
                    if item(ui, ic::CHECK_CIRCLE, "Select", !v.is_empty()) { sel = Some(Sel::new()) }
                    if item(ui, ic::ARROW_CLOCKWISE, "Rescan all subfolders", self.w.done) { ops::disk_changed() }
                });
                if app.o.nsfw && icon(ui, ic::SHIELD_CHECK, "NSFW scan and filters for this folder", !archive) { open_nsfw(app, &self.root, &self.name) }
                if icon(ui, ic::SMILEY, "Faces in this folder", !archive) { open_people(app, &self.root, &self.name) }
                look_button(app, ui);
                if icon(ui, ic::MAGNIFYING_GLASS, "Search (Ctrl+F)", true) { app.search() }
            });
        }
        if v.is_empty() { if self.w.done { empty(ui, ic::IMAGES, "No media found", "") } else { ui.centered_and_justified(|ui| ui.spinner()); } } else { media(app, ui, &format!("explore {}", self.root), v, &mut sel) }
        self.sel = sel;
    }
}
/// A plain grid (or large list) of photos and videos that open in the viewer.
pub fn media(app: &mut App, ui: &mut Ui, id: &str, v: &[Entry], sel: &mut Option<Sel>) {
    let cols = columns(ui.available_width(), 160.0);
    let (names, large) = (app.o.names, app.o.large);
    if let Some(i) = (Grid { id: egui::Id::new((id, large)), n: v.len(), cols, names, large, sections: &[], entry: &|i| &v[i], corner: &none, badge: &none }).show(app, ui, sel, |_, _| ()) { app.view(v.to_vec(), i) }
}

// ---- search ------------------------------------------------------------------------------------------------------------------------------------------------

pub struct Search { pub root: String, name: String, text: String, deep: bool, pub sel: Option<Sel>, w: Walk, here: Load<Vec<Entry>>, hits: Vec<Entry>, key: u64, fresh: bool }
impl Search {
    pub fn new(root: &str) -> Search {
        let name = if root == mount::top() { "all folders".into() } else if mount::is_mounted(root) { mount::label(root) } else { file_name(root).to_string() };
        Search { root: root.into(), name, text: String::new(), deep: true, sel: None, w: Default::default(), here: Default::default(), hits: vec![], key: 0, fresh: true }
    }
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let all: &[Entry] = if self.deep { self.w.update(&self.root, app.o.hide_hidden); &self.w.items } else {
            let (p, o) = (self.root.clone(), app.list_opts());
            self.here.get(hash((&p, o, ops::REVISION.load(SeqCst))), move || fsx::list(&p, o).into_iter().filter(|e| e.is_media()).collect()).map(|v| v.as_slice()).unwrap_or_default()
        };
        let q = self.text.trim().to_lowercase();
        let k = hash((&q, all.len(), self.deep, self.w.key, self.w.done));
        if self.key != k {
            self.key = k;
            let words: Vec<&str> = q.split_whitespace().collect();
            self.hits = if q.is_empty() { vec![] } else { all.iter().filter(|e| { let n = e.name().to_lowercase(); words.iter().all(|w| n.contains(w)) }).cloned().collect() };
        }
        let mut sel = self.sel.take();
        if sel.is_some() { app.select_bar(ui, &mut sel, || self.hits.iter().map(|e| e.path.clone()).collect(), |_, _, _| ()) } else {
            let (deep, some, mut clear, mut flip) = (self.deep, !self.text.is_empty(), false, false);
            bar(ui, SURFACE, |ui| {
                back_button(ui);
                let hint = if deep { format!("Search {} + subfolders", self.name) } else { format!("Search {}", self.name) };
                let e = ui.add(egui::TextEdit::singleline(&mut self.text).hint_text(hint).desired_width(ui.available_width() - 8.0).margin(egui::Margin::symmetric(14, 9)));
                if std::mem::take(&mut self.fresh) { e.request_focus() }
            }, |ui| {
                look_button(app, ui);
                let tip = if deep { format!("Searching {} and all subfolders. Click to search only this folder", self.name) } else { format!("Searching only {}. Click to include subfolders", self.name) };
                if ui.add(plain(ic::TREE_STRUCTURE, 20.0).fill(if deep { PICKED } else { Color32::TRANSPARENT })).on_hover_text(tip).clicked() { flip = true }
                if icon(ui, ic::X, "Clear", some) { clear = true }
            });
            if clear { self.text.clear(); self.fresh = true }
            if flip { self.deep = !self.deep }
        }
        if q.is_empty() { empty(ui, ic::MAGNIFYING_GLASS, &format!("Type to search {}{}", self.name, if self.deep { " and its subfolders" } else { "" }), "") }
        else if self.hits.is_empty() { if self.deep && !self.w.done { empty(ui, ic::MAGNIFYING_GLASS, "Still scanning…", "") } else { empty(ui, ic::MAGNIFYING_GLASS, &format!("No matches for \"{}\"", self.text.trim()), "") } }
        else {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            line(ui, r.shrink2(vec2(16.0, 6.0)), &format!("{}{}", plural2(self.hits.len(), "match", "matches"), if self.deep && !self.w.done { " · still scanning…" } else { "" }), reg(12.5), DIM);
            media(app, ui, &format!("search {}", self.root), &self.hits, &mut sel);
        }
        self.sel = sel;
    }
}
