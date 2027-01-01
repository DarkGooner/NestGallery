//! People: scanning faces, the people found, one person's photos, and finding photos by a face.
use crate::base::*;
use crate::facedb::{self as fdb, Person, Stats};
use crate::faces::{self, Found, Install, Status};
use crate::fsx::{stat, Entry, Kind};
use crate::ui::*;
use crate::{library, ops, tex};
use egui::{vec2, Align2, Color32, Rect, RichText, Sense, Ui};
use std::collections::HashSet;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex};

type Faces = Result<Vec<Arc<Vec<f32>>>, String>;
#[derive(Default)]
struct Query { path: Option<Entry>, faces: Arc<Mutex<Option<Faces>>>, found: Option<Faces>, at: usize, hits: Load<(Found, Vec<Entry>)>, min: f32 }

pub struct People {
    pub folder: String, name: String, find: bool, picked: Option<HashSet<i64>>, people: Load<(Vec<Person>, Stats)>, questions: Load<Vec<(Person, Person)>>,
    skipped: HashSet<(i64, i64)>, answered: usize, q: Query, sel: Option<Sel>, card: Load<Option<faces::Card>>, picker: Option<(bool, u64)>,
}
fn entries(paths: Vec<String>) -> Vec<Entry> { paths.into_iter().filter_map(|p| { let (modified, size) = stat(&p)?; let kind = crate::fsx::kind_of(&p); Some(Entry { path: p.into(), size, modified, kind }) }).collect() }

impl People {
    pub fn new(folder: &str, name: &str) -> People {
        People { folder: folder.into(), name: name.into(), find: false, picked: None, people: Default::default(), questions: Default::default(), skipped: HashSet::new(), answered: 0, q: Query { min: faces::MATCH_LIKELY, ..Default::default() }, sel: None, card: Default::default(), picker: None }
    }
    pub fn back(&mut self) -> bool { self.picked.take().is_some() || self.sel.take().is_some() || self.picker.take().is_some() || std::mem::take(&mut self.find) }

    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let card = self.card.get(1, faces::nvidia).cloned();
        if !(matches!(card, Some(Some(_))) && faces::installed() && !faces::installing()) {
            bar(ui, SURFACE, |ui| { back_button(ui); title(ui, "People", "") }, |_| ());
            match card {
                None => empty(ui, ic::SMILEY, "Looking for an NVIDIA graphics card…", ""),
                Some(None) => empty(ui, ic::SMILEY_SAD, "Sorry, face scan is only available on NVIDIA cards", "No NVIDIA graphics card with a working driver was found on this PC. Everything else in NestGallery works without one. If this PC has one, install its driver from nvidia.com and start NestGallery again."),
                Some(Some(c)) => install_panel(ui, &c),
            }
            return;
        }
        let f = self.folder.clone();
        self.people.get(hash((faces::REVISION.load(SeqCst), mount::REVISION.load(SeqCst))), move || (fdb::people_in(&Scope::of(&f)).unwrap_or_default(), faces::stats(&f)));
        let (people, st) = self.people.value.clone().unwrap_or_default();
        let status = faces::status();
        let idle = !faces::scanning();
        if let Some(mut p) = self.picked.take() { let keep = self.pick_bar(app, ui, &people, &mut p); if keep { self.picked = Some(p) } }
        else if self.sel.is_some() { let v: Vec<Arc<str>> = self.q.hits.value.as_ref().map(|h| h.1.iter().map(|e| e.path.clone()).collect()).unwrap_or_default(); app.select_bar(ui, &mut self.sel, || v, |_, _, _| ()) }
        else {
            let sub = if self.people.value.is_none() { String::new() } else if st.photos == 0 { "Not scanned yet".into() } else { format!("{} scanned · {}", plural(st.photos as usize, "photo"), plural(st.faces as usize, "face")) };
            bar(ui, SURFACE, |ui| { back_button(ui); title(ui, &format!("Faces in {}", self.name), &sub) }, |ui| {
                app.menu(ui, |app, ui| {
                    if item(ui, ic::ARROW_CLOCKWISE, if people.is_empty() { "Scan faces" } else { "Scan new photos" }, idle) { scan(&self.folder) }
                    if self.find { if item(ui, ic::CHECK_CIRCLE, "Select photos", self.q.hits.value.as_ref().is_some_and(|h| !h.1.is_empty())) { self.sel = Some(Sel::new()) } }
                    else if item(ui, ic::CHECK_CIRCLE, "Select people", !people.is_empty()) { self.picked = Some(HashSet::new()) }
                    if item(ui, ic::USERS_THREE, "Regroup people", idle) { app.ask(confirm("Regroup people?", "Every person you have not named is grouped again from scratch. Named people and your corrections are kept. Photos are not rescanned.", "Regroup", false, |_| faces::regroup())) }
                });
                if icon(ui, ic::ARROW_CLOCKWISE, "Scan new photos", idle) { scan(&self.folder) }
                if ui.add(egui::Button::new(RichText::new("Find by face").color(if self.find { PRIMARY } else { TEXT })).fill(if self.find { PICKED } else { Color32::TRANSPARENT }).corner_radius(18)).clicked() { self.find = true }
                if ui.add(egui::Button::new(RichText::new(format!("People ({})", people.len())).color(if self.find { TEXT } else { PRIMARY })).fill(if self.find { Color32::TRANSPARENT } else { PICKED }).corner_radius(18)).clicked() { self.find = false }
            });
        }
        scan_card(ui, &status);
        if self.find { return self.show_find(app, ui) }
        if self.people.value.is_none() { return }
        if people.is_empty() {
            if status == Status::Idle {
                let seen = st.photos > 0;
                empty(ui, ic::SMILEY, if seen { "No people found yet" } else { "No faces scanned in this folder yet" }, if seen { "A person appears here once the same face is found in at least 2 photos. Scan again after adding photos." } else { "Scan the photos to group people automatically. They are analysed on this PC and never leave it." });
                let r = ui.available_rect_before_wrap();
                let b = Rect::from_center_size(r.center_top() + vec2(0.0, (r.height() * 0.38).max(70.0) + 110.0), vec2(260.0, 38.0));
                if ui.put(b, primary(&if seen { "Scan again".to_string() } else { format!("Scan faces in {}", self.name) })).clicked() { scan(&self.folder) }
            }
            return;
        }
        // "Same person?", best guess first
        let f = self.folder.clone();
        if idle { self.questions.get(hash(faces::REVISION.load(SeqCst)), move || faces::questions(&f)); }
        let ask: Vec<(Person, Person)> = self.questions.value.iter().flatten().filter(|(a, b)| !self.skipped.contains(&(a.id, b.id)) && people.iter().any(|p| p.id == a.id) && people.iter().any(|p| p.id == b.id)).cloned().collect();
        let mut open = None;
        egui::ScrollArea::vertical().id_salt("people").auto_shrink(false).show(ui, |ui| {
            if idle && self.picked.is_none() && let Some((a, b)) = ask.first() { if let Some(id) = self.question(ui, a, b, ask.len()) { open = Some(id) } }
            card_people(ui, &people, |ui, p, c| {
                let re = ui.interact(c, egui::Id::new(("person", p.id)), Sense::click());
                let on = self.picked.as_ref().is_some_and(|s| s.contains(&p.id));
                if on || re.hovered() { ui.painter().rect_filled(c, 16.0, if on { PICKED } else { SURFACE }); }
                let d = c.width() - 36.0;
                let r = Rect::from_min_size(c.min + vec2(18.0, 12.0), vec2(d, d));
                face(ui.painter(), r, p.cover);
                line_at(ui.painter(), Rect::from_min_size(egui::pos2(c.min.x + 6.0, r.max.y + 8.0), vec2(c.width() - 12.0, 20.0)), &p.name, bold(14.0), TEXT, egui::Align::Center);
                line_at(ui.painter(), Rect::from_min_size(egui::pos2(c.min.x + 6.0, r.max.y + 27.0), vec2(c.width() - 12.0, 18.0)), &plural(p.count as usize, "photo"), reg(12.0), DIM, egui::Align::Center);
                if self.picked.is_some() { mark(ui.painter(), c.min + vec2(20.0, 20.0), on) } else if re.hovered() || ui.rect_contains_pointer(c) {
                    let e = Rect::from_center_size(egui::pos2(c.max.x - 20.0, c.min.y + 20.0), vec2(30.0, 30.0));
                    let b = ui.interact(e, egui::Id::new(("name", p.id)), Sense::click()).on_hover_text("Rename");
                    ui.painter().circle_filled(e.center(), 15.0, if b.hovered() { OUTLINE } else { CONTAINER });
                    ui.painter().text(e.center(), Align2::CENTER_CENTER, ic::PENCIL_SIMPLE, reg(16.0), TEXT);
                    if b.clicked() { name_person(app, p); return }
                }
                if re.secondary_clicked() || (re.clicked() && (self.picked.is_some() || ui.input(|i| i.modifiers.command))) { let s = self.picked.get_or_insert_default(); if !s.remove(&p.id) { s.insert(p.id); } if s.is_empty() { self.picked = None } }
                else if re.clicked() { open = Some(p.id) }
            });
        });
        if let Some(id) = open { app.push(Screen::Person(PersonPage::new(id, &self.folder))) }
    }

    fn question(&mut self, ui: &mut Ui, a: &Person, b: &Person, left: usize) -> Option<i64> {
        let mut open = None;
        egui::Frame::new().fill(SURFACE).corner_radius(16).outer_margin(egui::Margin { left: 14, right: 14, top: 14, bottom: 0 }).inner_margin(16).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for (i, p) in [a, b].into_iter().enumerate() {
                    if i == 1 { ui.label(RichText::new("?").font(bold(22.0))); }
                    let (r, re) = ui.allocate_exact_size(vec2(92.0, 120.0), Sense::click());
                    face(ui.painter(), Rect::from_min_size(r.min + vec2(6.0, 0.0), vec2(80.0, 80.0)), p.cover);
                    line_at(ui.painter(), Rect::from_min_size(r.min + vec2(0.0, 84.0), vec2(92.0, 18.0)), &p.name, bold(13.0), TEXT, egui::Align::Center);
                    line_at(ui.painter(), Rect::from_min_size(r.min + vec2(0.0, 102.0), vec2(92.0, 18.0)), &plural(p.count as usize, "photo"), reg(11.5), DIM, egui::Align::Center);
                    if re.on_hover_text("Show their photos").clicked() { open = Some(p.id) }
                }
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    ui.add_space(12.0);
                    ui.label(RichText::new("Same person?").font(bold(17.0)));
                    if left + self.answered > 1 { dim(ui, format!("{} / {}", self.answered + 1, self.answered + left)) }
                    ui.horizontal(|ui| {
                        for (t, kind) in [("Same person", 0), ("Different", 1), ("Skip", 2)] {
                            if !ui.add(match kind { 0 => primary(t), 1 => outlined(t), _ => flat(t) }).clicked() { continue }
                            self.skipped.insert((a.id, b.id)); self.answered += 1;
                            if kind < 2 { faces::answer(a.clone(), b.clone(), kind == 0) }
                        }
                    });
                });
            });
        });
        open
    }

    /// The bar while people are selected. False ends the selection.
    fn pick_bar(&mut self, app: &mut App, ui: &mut Ui, people: &[Person], p: &mut HashSet<i64>) -> bool {
        let chosen: Vec<Person> = people.iter().filter(|x| p.contains(&x.id)).cloned().collect();
        let keep = std::cell::Cell::new(true);
        let any = !chosen.is_empty();
        let mut transfer = None;
        bar(ui, CONTAINER, |ui| {
            if icon(ui, ic::X, "Cancel selection", true) { keep.set(false) }
            ui.label(RichText::new(if any { format!("{} selected", chosen.len()) } else { "Select people".into() }).font(bold(18.0)));
        }, |ui| {
            egui::menu::menu_custom_button(ui, plain(ic::DOTS_THREE_VERTICAL, 20.0), |ui| {
                ui.set_min_width(230.0);
                if item(ui, ic::SELECTION_ALL, "Select all", true) { *p = people.iter().map(|x| x.id).collect() }
                if item(ui, ic::FOLDER_SIMPLE_PLUS, "Move their photos to…", any) { transfer = Some(true) }
                if item(ui, ic::COPY, "Copy their photos to…", any) { transfer = Some(false) }
                if item(ui, ic::PENCIL_SIMPLE, "Rename person", chosen.len() == 1) { name_person(app, &chosen[0]) }
            });
            if icon(ui, ic::COPY, "Copy their photos to a folder", any) { transfer = Some(false) }
            if icon(ui, ic::FOLDER_SIMPLE_PLUS, "Move their photos to a folder", any) { transfer = Some(true) }
            if ui.add_enabled(any, outlined("Copy")).on_hover_text("Copy their photos to the clipboard (Ctrl+C), to paste into another app").clicked() || (any && !app.busy() && copy_pressed(ui)) {
                let (sc, ids): (_, Vec<i64>) = (Scope::of(&self.folder), chosen.iter().map(|x| x.id).collect());
                spawn("share", move || {
                    let mut f: Vec<String> = ids.iter().flat_map(|id| fdb::photos_of(*id, &sc).unwrap_or_default()).collect();
                    f.sort(); f.dedup(); share(&f)
                });
            }
            if ui.add_enabled(chosen.len() > 1, primary("Merge")).clicked() {
                let t = chosen.iter().find(|x| !x.name.starts_with("Person ")).or(chosen.iter().max_by_key(|x| x.count)).unwrap().clone();
                let ids: Vec<i64> = chosen.iter().map(|x| x.id).collect();
                app.ask(confirm(format!("Merge {} people?", chosen.len()), format!("Their photos will be combined under \"{}\". Use this when the same person was split into several groups.", t.name), "Merge", false, move |_| faces::merge(t.id, ids)));
                keep.set(false);
            }
        });
        if let Some(mv) = transfer {
            let sc = Scope::of(&self.folder);
            let mut seen = HashSet::new();
            let files: Vec<String> = chosen.iter().flat_map(|x| fdb::photos_of(x.id, &sc).unwrap_or_default()).filter(|f| seen.insert(f.clone())).collect();
            if files.is_empty() { toast(format!("No photos to {}", if mv { "move" } else { "copy" })) } else {
                let who = if chosen.len() == 1 { chosen[0].name.clone() } else { format!("{} people", chosen.len()) };
                let what = format!("{} of {who}", plural(files.len(), "photo"));
                app.transfer(files, mv, &what);
            }
            keep.set(false);
        }
        keep.get()
    }

    // ---- find by face

    fn look_for(&mut self, e: Entry) {
        self.picker = None;
        let slot: Arc<Mutex<Option<Faces>>> = Default::default();
        self.q = Query { path: Some(e.clone()), faces: slot.clone(), min: self.q.min, ..Default::default() };
        spawn("query-face", move || {
            let r = faces::faces_in(&e.path).map(|v| v.into_iter().enumerate().map(|(i, (pic, emb))| { tex::put(hash(("query", &*e.path, i)), pic); Arc::new(emb) }).collect());
            *lock(&slot) = Some(r); repaint();
        });
    }
    fn show_find(&mut self, app: &mut App, ui: &mut Ui) {
        if let Some((_, _)) = self.picker { return self.show_picker(app, ui) }
        if self.q.found.is_none() && let Some(r) = lock(&self.q.faces).take() { if let Err(e) = &r { toast(e.clone()) } self.q.found = Some(r) }
        let emb: Vec<Arc<Vec<f32>>> = self.q.found.as_ref().and_then(|f| f.as_ref().ok()).cloned().unwrap_or_default();
        if let Some(e) = emb.get(self.q.at).cloned() {
            let (f, min) = (self.folder.clone(), self.q.min);
            self.q.hits.get(hash((self.q.at, (min * 100.0) as i32, faces::REVISION.load(SeqCst))), move || { let r = faces::find(&e, &f, min); let v = entries(r.photos.iter().map(|p| p.0.clone()).collect()); (r, v) });
        }
        let mut choose = false; let mut person = None;
        let (busy, hits) = (self.q.path.is_some() && self.q.found.is_none(), self.q.hits.value.clone());
        egui::Frame::new().fill(SURFACE).corner_radius(16).outer_margin(14).inner_margin(16).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(12.0, 10.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
                match &self.q.path { Some(e) => { thumb(ui.painter(), r, e, 12.0); } None => { ui.painter().rect_filled(r, 12.0, CONTAINER); ui.painter().text(r.center(), Align2::CENTER_CENTER, ic::USER_FOCUS, reg(34.0), DIM); } }
                ui.vertical(|ui| {
                    ui.add_space(10.0);
                    ui.label(RichText::new(if self.q.path.is_some() { format!("Searching in {}", self.name) } else { "Select a face to find".into() }).font(bold(16.0)));
                    let n = hits.as_ref().map(|h| h.1.len()).unwrap_or(0);
                    dim(ui, if busy { "Looking for faces…".into() } else if self.q.found.is_some() && emb.is_empty() { "No face found in this photo".into() } else if self.q.path.is_some() { format!("Found {}", plural(n, "photo")) } else { "Search photos inside this folder tree".into() });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if ui.add(primary(if self.q.path.is_some() { "Change" } else { "Pick photo" })).clicked() { choose = true });
            });
            if emb.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    dim(ui, "Faces in photo:");
                    for i in 0..emb.len() {
                        let (r, re) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::click());
                        if let Some(p) = &self.q.path && let Some(t) = tex::current(hash(("query", &*p.path, i))) { ui.painter().image(t.id, r, UV, Color32::WHITE); }
                        if i == self.q.at { ui.painter().rect_stroke(r, 4.0, egui::Stroke::new(3.0_f32, PRIMARY), egui::StrokeKind::Inside); }
                        if re.clicked() { self.q.at = i }
                    }
                });
            }
            if let Some((f, _)) = &hits && !f.people.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    dim(ui, "Looks like");
                    for (p, sim) in &f.people {
                        let (r, re) = ui.allocate_exact_size(vec2(170.0, 48.0), Sense::click());
                        ui.painter().rect_filled(r, 24.0, if re.hovered() { OUTLINE } else { CONTAINER });
                        face(ui.painter(), Rect::from_min_size(r.min + vec2(4.0, 4.0), vec2(40.0, 40.0)), p.cover);
                        line(ui, Rect::from_min_size(r.min + vec2(52.0, 7.0), vec2(108.0, 18.0)), &p.name, bold(13.0), TEXT);
                        line(ui, Rect::from_min_size(r.min + vec2(52.0, 25.0), vec2(108.0, 18.0)), &format!("{}%", faces::percent(*sim)), reg(12.0), PRIMARY);
                        if re.clicked() { person = Some(p.id) }
                    }
                });
            }
            ui.horizontal(|ui| {
                dim(ui, "Sensitivity:");
                for (t, v) in [("Strict", faces::MATCH_STRONG), ("Balanced", faces::MATCH_LIKELY), ("Broad", faces::MATCH_POSSIBLE)] { if chip(ui, t, self.q.min == v).clicked() { self.q.min = v } }
            });
        });
        if choose { self.picker = Some((false, 0)) }
        if let Some(p) = person { app.push(Screen::Person(PersonPage::new(p, &self.folder))) }
        if self.q.path.is_none() { return empty(ui, ic::USER_FOCUS, "Pick any photo above", "The photos with a matching face within this folder are listed here.") }
        if busy { ui.centered_and_justified(|ui| ui.spinner()); return }
        let Some((f, v)) = hits else { return };
        if v.is_empty() { return empty(ui, ic::MAGNIFYING_GLASS, &format!("No matches found in {}", self.name), "Try setting sensitivity to \"Broad\", or scan new photos first.") }
        let sim: std::collections::HashMap<&str, f32> = f.photos.iter().map(|p| (p.0.as_str(), p.1)).collect();
        let cols = columns(ui.available_width(), 170.0);
        if let Some(i) = (Grid { id: egui::Id::new("matches"), n: v.len(), cols, names: false, large: false, sections: &[], entry: &|i| &v[i], corner: &none, badge: &|i| sim.get(&*v[i].path).map(|s| format!("{}%", faces::percent(*s))).unwrap_or_default() }).show(app, ui, &mut self.sel, |_, _| ()) { app.view(v.clone(), i) }
    }
    /// Any photo of the library can be the question.
    fn show_picker(&mut self, app: &mut App, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        line(ui, r.shrink2(vec2(16.0, 12.0)), "Click a photo with the face to look for", bold(15.0), TEXT);
        if ui.put(Rect::from_min_max(r.right_top() - vec2(110.0, -4.0), r.max - vec2(12.0, 4.0)), flat("Cancel")).clicked() { self.picker = None; return }
        let Some(items) = library::items() else { return };
        let ix: Vec<u32> = items.iter().enumerate().filter(|(_, i)| i.e.kind == Kind::Image && ext(&i.e.path) != "gif").map(|x| x.0 as u32).collect();
        let mut no = None;
        if let Some(i) = (Grid { id: egui::Id::new("picker"), n: ix.len(), cols: columns(ui.available_width(), 150.0), names: false, large: false, sections: &[], entry: &|i| &items[ix[i] as usize].e, corner: &none, badge: &none }).show(app, ui, &mut no, |_, _| ()) { self.look_for(items[ix[i] as usize].e.clone()) }
    }
}
fn card_people(ui: &mut Ui, people: &[Person], mut draw: impl FnMut(&mut Ui, &Person, Rect)) { crate::screens::card_rows(ui, people.len(), 150.0, |w| w + 40.0, &mut |ui, i, c| draw(ui, &people[i], c)) }
fn name_person(app: &mut App, p: &Person) {
    let id = p.id;
    let named = !p.name.starts_with("Person ");
    app.ask(Dialog::Input { title: if named { "Rename person" } else { "Name this person" }.into(), label: "Name", button: "Save", text: p.name.clone(), error: None, fresh: true, act: Some(Box::new(move |_, t| { faces::rename(id, t.into()); Ok(()) })) });
}

fn scan_card(ui: &mut Ui, s: &Status) {
    let (head, count, v, text) = match s {
        Status::Idle => return,
        Status::Scanning { done, total, faces: f, name, rate } => {
            let left = if *rate > 0.05 { format!("{rate:.1} photos/s · {} left · ", eta(((total - done) as f32 / rate) as i64)) } else { String::new() };
            (if faces::paused() { "Paused" } else { "Scanning faces…" }, if *total > 0 { format!("{} / {} ({} faces)", thousands(*done), thousands(*total), thousands(*f)) } else { String::new() }, (*total > 0).then(|| *done as f32 / *total as f32), format!("{left}{name}"))
        }
        Status::Grouping(p) => ("Grouping people…", format!("{}%", p / 10), Some(*p as f32 / 1000.0), "Matching faces to people. This can take a minute for large libraries.".into()),
        Status::Done { photos, faces } => ("Scan complete", String::new(), Some(1.0), format!("{} · {}", plural(*photos, "photo"), plural(*faces, "face"))),
    };
    status_card(ui, head, &count, v, &text, matches!(s, Status::Scanning { .. }).then(faces::paused), faces::pause, faces::stop, faces::scanning());
}
/// `paused`: None when there is nothing to pause.
pub fn status_card(ui: &mut Ui, head: &str, count: &str, v: Option<f32>, text: &str, paused: Option<bool>, pause: fn(bool), stop: fn(), running: bool) {
    egui::Frame::new().fill(SURFACE).corner_radius(16).outer_margin(egui::Margin { left: 14, right: 14, top: 14, bottom: 0 }).inner_margin(14).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(head).font(bold(14.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if running && icon(ui, ic::X, "Stop", true) { stop() }
                if let Some(p) = paused && icon(ui, if p { ic::PLAY } else { ic::PAUSE }, if p { "Resume" } else { "Pause" }, true) { pause(!p) }
                ui.label(RichText::new(count).color(PRIMARY).size(13.0));
            });
        });
        progress(ui, v);
        ui.add(egui::Label::new(RichText::new(text).color(DIM).size(12.5)).truncate());
    });
}

/// Setting up the face engine: what it needs, how far it is, or why it stopped.
pub fn install_panel(ui: &mut Ui, c: &faces::Card) {
    let r = ui.available_rect_before_wrap();
    let choose = || choose_dir("Choose where to install the face engine", faces::install_dir().and_then(|d| d.parent().map(|p| p.to_string_lossy().into_owned())), |d| faces::install(d.into()));
    let log = |ui: &mut Ui, l: &[String]| { egui::Frame::new().fill(SURFACE).corner_radius(12).inner_margin(12).show(ui, |ui| egui::ScrollArea::vertical().id_salt("log").auto_shrink(false).max_height(220.0).stick_to_bottom(true).show(ui, |ui| for x in l { ui.label(RichText::new(x).monospace().color(DIM)); })); };
    ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_center_size(r.center(), vec2((r.width() - 60.0).min(720.0), (r.height() - 20.0).min(430.0)))), |ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 12.0);
        match faces::install_state() {
            Install::Running { step, log: l } => {
                heading(ui, "Installing the face engine"); ui.label(RichText::new(step).color(DIM)); progress(ui, None); log(ui, &l);
                dim(ui, "You can keep using the rest of NestGallery meanwhile.");
                if ui.add(flat("Cancel")).clicked() { faces::cancel_install() }
            }
            Install::Failed { message, log: l } => {
                heading(ui, "The installation didn't finish"); ui.label(RichText::new(&message).color(ERROR)); log(ui, &l);
                ui.horizontal(|ui| {
                    if ui.add(primary("Try again…")).clicked() { choose() }
                    if ui.add(outlined("Copy log")).clicked() { ui.ctx().copy_text(format!("{message}\n{}", l.join("\n"))) }
                    if ui.add(flat("Back")).clicked() { faces::dismiss_install() }
                });
            }
            Install::None => {
                heading(ui, "Set up face scan");
                ui.label(RichText::new(format!("Found: {}{} · driver {}", c.name, if c.memory.is_empty() { String::new() } else { format!(" · {}", c.memory) }, c.driver)).color(PRIMARY));
                ui.label(RichText::new(format!("Face scan needs NVIDIA's CUDA libraries, a private copy of Python and a few modules: about 1.5 GB to download and 6 GB of free space. Choose a folder for them. Everything stays in one \"{}\" folder there; nothing is installed into Windows, and deleting that folder removes it. Photos are analysed on this PC and never leave it.", faces::FOLDER)).color(DIM));
                if ui.add(primary("Choose installation folder…")).clicked() { choose() }
            }
        }
    });
}

// ---- one person -----------------------------------------------------------------------------------------------------------------------------------

pub struct PersonPage { id: i64, folder: String, pub sel: Option<Sel>, data: Load<(Option<Person>, Vec<Entry>)> }
impl PersonPage {
    pub fn new(id: i64, folder: &str) -> PersonPage { PersonPage { id, folder: folder.into(), sel: None, data: Default::default() } }
    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let (id, f) = (self.id, self.folder.clone());
        self.data.get(hash((faces::REVISION.load(SeqCst), ops::REVISION.load(SeqCst))), move || (fdb::person(id), entries(fdb::photos_of(id, &Scope::of(&f)).unwrap_or_default())));
        let Some((Some(p), v)) = &self.data.value else {
            bar(ui, SURFACE, |ui| back_button(ui), |_| ());
            if self.data.value.is_some() { empty(ui, ic::USER, "No photos found for this person", "") }
            return;
        };
        let mut sel = self.sel.take();
        if sel.is_some() {
            app.select_bar(ui, &mut sel, || v.iter().map(|e| e.path.clone()).collect(), |app, ui, sel| {
                let n = sel.as_ref().map(|s| s.len()).unwrap_or(0);
                if item(ui, ic::USER_MINUS, "Not this person", n > 0) {
                    let list: Vec<String> = sel.take().unwrap().iter().map(|p| p.to_string()).collect();
                    app.ask(confirm(format!("Not {}?", p.name), format!("{} {} removed from this person and won't be grouped with them again. Your photos are not deleted.", plural(n, "photo"), if n == 1 { "is" } else { "are" }), "Remove", false, move |_| faces::not_this_person(id, list)));
                }
            });
        } else {
            bar(ui, SURFACE, |ui| { back_button(ui); title(ui, &p.name, "") }, |ui| {
                app.menu(ui, |app, ui| {
                    if item(ui, ic::CHECK_CIRCLE, "Select photos", !v.is_empty()) { sel = Some(Sel::new()) }
                    for (t, i, mv) in [("Move all photos to…", ic::FOLDER_SIMPLE_PLUS, true), ("Copy all photos to…", ic::COPY, false)] { if item(ui, i, t, !v.is_empty()) { app.transfer(v.iter().map(|e| e.path.to_string()).collect(), mv, &format!("{} of {}", plural(v.len(), "photo"), p.name)) } }
                    if item(ui, ic::PENCIL_SIMPLE, "Rename person", true) { name_person(app, p) }
                    if item(ui, ic::TRASH, "Remove person", true) { app.ask(confirm("Remove person", "This person is hidden and their faces won't be grouped again. Your actual photos will not be deleted.", "Remove", true, move |a| { faces::dismiss_person(id); a.back_wanted = true })) }
                });
                if ui.add_enabled(!v.is_empty(), flat("Select")).clicked() { sel = Some(Sel::new()) }
            });
        }
        let (cover, name, n) = (p.cover, p.name.clone(), v.len());
        let mut rename = false;
        let open = Grid { id: egui::Id::new(("person", id)), n, cols: columns(ui.available_width(), 170.0), names: false, large: false, sections: &[], entry: &|i| &v[i], corner: &none, badge: &none }.show(app, ui, &mut sel, |_, ui| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
            face(ui.painter(), Rect::from_min_size(r.min + vec2(18.0, 14.0), vec2(76.0, 76.0)), cover);
            line(ui, Rect::from_min_size(r.min + vec2(112.0, 28.0), vec2(r.width() - 130.0, 28.0)), &name, bold(20.0), TEXT);
            line(ui, Rect::from_min_size(r.min + vec2(112.0, 56.0), vec2(200.0, 20.0)), &plural(n, "photo"), reg(13.0), DIM);
            if ui.interact(r, egui::Id::new("rename"), Sense::click()).on_hover_text("Click to rename").clicked() { rename = true }
        });
        if rename { name_person(app, p) }
        if let Some(i) = open { app.view(v.clone(), i) }
        self.sel = sel;
    }
}
fn scan(folder: &str) { let f = folder.to_string(); spawn("collect", move || { let v = photos_under(&f).into_iter().map(|e| e.path.to_string()).collect(); faces::scan(v, f) }) }
