//! The app's frame: side bar, screens on a stack, dialogs, menus, and the widgets all screens share.
use crate::base::*;
use crate::fsx::{self, Entry, Kind, ListOpts, SortBy};
use crate::{faces, library, nsfw, ops, rpa, tex};
use egui::{vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Key, Modifiers, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
pub use egui_phosphor::regular as ic;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::time::Instant;

pub const BG_ARGB: u32 = 0xFF0B0E11;
pub const BG: Color32 = Color32::from_rgb(0x0B, 0x0E, 0x11);
pub const SURFACE: Color32 = Color32::from_rgb(0x14, 0x18, 0x1D);
pub const RAISED: Color32 = Color32::from_rgb(0x1B, 0x20, 0x27);
pub const CONTAINER: Color32 = Color32::from_rgb(0x24, 0x2A, 0x32);
pub const OUTLINE: Color32 = Color32::from_rgb(0x3A, 0x42, 0x4C);
pub const PRIMARY: Color32 = Color32::from_rgb(0x6F, 0xD3, 0xC7);
pub const ON_PRIMARY: Color32 = Color32::from_rgb(0x04, 0x21, 0x1D);
pub const PICKED: Color32 = Color32::from_rgb(0x1E, 0x3B, 0x39);
pub const TEXT: Color32 = Color32::from_rgb(0xE7, 0xEC, 0xEF);
pub const DIM: Color32 = Color32::from_rgb(0x8A, 0x94, 0xA0);
pub const ERROR: Color32 = Color32::from_rgb(0xFF, 0xB4, 0xAB);

pub fn reg(s: f32) -> FontId { FontId::new(s, FontFamily::Proportional) }
pub fn bold(s: f32) -> FontId { FontId::new(s, FontFamily::Name("bold".into())) }

/// Windows' own fonts, read from their files as needed (not copied into memory); the built-in ones elsewhere.
fn fonts() -> egui::FontDefinitions {
    let mut f = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    let dir = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut add = |name: &str, files: &[&str]| -> bool {
        for file in files {
            let p = if cfg!(windows) { dir.join(file) } else { file.into() };
            let Ok(h) = std::fs::File::open(p) else { continue };
            let Ok(m) = (unsafe { memmap2::Mmap::map(&h) }) else { continue };
            let bytes: &'static [u8] = Box::leak(Box::new(m));
            f.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(bytes)));
            return true;
        }
        false
    };
    let (text, strong, other): (&[&str], &[&str], &[(&str, &[&str])]) = if cfg!(windows) {
        (&["segoeui.ttf"], &["seguisb.ttf", "segoeuib.ttf"], &[("zh", &["msyh.ttc", "simsun.ttc"]), ("ja", &["YuGothR.ttc", "msgothic.ttc", "meiryo.ttc"]), ("ko", &["malgun.ttf"]), ("more", &["seguisym.ttf"])])
    } else { (&["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"], &["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"], &[]) };
    let (t, s) = (add("text", text), add("strong", strong));
    let more: Vec<String> = other.iter().filter(|(n, files)| add(n, files)).map(|x| x.0.to_string()).collect();
    let prop = f.families.get_mut(&FontFamily::Proportional).unwrap();
    if t { prop.insert(0, "text".into()) }
    prop.extend(more);
    let mut b = prop.clone();
    if s { b.insert(0, "strong".into()) }
    f.families.insert(FontFamily::Name("bold".into()), b);
    f
}

pub fn style(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.options_mut(|o| { o.input_options.max_click_duration = 1e9; o.zoom_with_keyboard = false });
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        use egui::TextStyle::*;
        s.text_styles = [(Small, reg(12.0)), (Body, reg(14.0)), (Button, reg(14.0)), (Heading, bold(20.0)), (Monospace, FontId::new(12.0, FontFamily::Monospace))].into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(14.0, 7.0);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.scroll = egui::style::ScrollStyle { bar_width: 10.0, floating: true, floating_width: 6.0, floating_allocated_width: 0.0, handle_min_length: 36.0, ..egui::style::ScrollStyle::floating() };
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.5;
        s.animation_time = 0.1;
        let v = &mut s.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG; v.window_fill = RAISED; v.extreme_bg_color = BG;
        v.window_stroke = Stroke::new(1.0_f32, OUTLINE);
        v.window_corner_radius = CornerRadius::same(16); v.menu_corner_radius = CornerRadius::same(8);
        v.window_shadow = egui::Shadow::NONE; v.popup_shadow = egui::Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(120) };
        v.selection.bg_fill = Color32::from_rgb(0x2A, 0x5A, 0x55); v.selection.stroke = Stroke::new(1.0_f32, PRIMARY);
        v.hyperlink_color = PRIMARY;
        let r = CornerRadius::same(8);
        for (w, bg, line) in [(&mut v.widgets.noninteractive, SURFACE, OUTLINE), (&mut v.widgets.inactive, CONTAINER, Color32::TRANSPARENT), (&mut v.widgets.hovered, OUTLINE, Color32::TRANSPARENT), (&mut v.widgets.active, OUTLINE, Color32::TRANSPARENT), (&mut v.widgets.open, CONTAINER, Color32::TRANSPARENT)] {
            w.corner_radius = r; w.bg_fill = bg; w.weak_bg_fill = bg; w.bg_stroke = Stroke::new(1.0_f32, line); w.fg_stroke = Stroke::new(1.0_f32, TEXT); w.expansion = 0.0;
        }
        v.widgets.inactive.bg_fill = OUTLINE;                                     // check boxes and radio buttons
    });
}

// ---- the app ---------------------------------------------------------------------------------------------------------------------------

pub type Act = Box<dyn FnOnce(&mut App)>;
pub type Sel = HashSet<Arc<str>>;

/// Settings of the three-dot menu, in the "ui" preferences.
#[derive(Clone)]
pub struct Opts { pub hide_hidden: bool, pub show_all: bool, pub archives: bool, pub names: bool, pub large: bool, pub columns: usize, pub sort: SortBy, pub desc: bool, pub nsfw: bool }

pub enum Screen {
    Gallery(crate::screens::Gallery), Album(crate::screens::Album), Folder(crate::screens::Folder), Explore(crate::screens::Explore), Search(crate::screens::Search),
    People(crate::people::People), Person(crate::people::PersonPage), Nsfw(crate::nsfw_ui::Page), Settings(crate::settings::Settings), Data(crate::settings::Data), About, Viewer(Box<crate::viewer::Viewer>),
}
#[derive(PartialEq, Clone, Copy)]
pub enum Rail { Albums, Photos, Folders, People, Nsfw, Settings }

pub struct App {
    stack: Vec<Screen>, acts: Vec<Act>, dialog: Option<Dialog>, pub o: Opts,
    pub full: bool, pub back_wanted: bool, pub quit: bool, pub preview: Option<Preview>, counts: Load<Vec<(String, bool, usize)>>, mounts_seen: u64,
}
pub struct Preview { pub e: Entry, video: Option<Arc<crate::vlc::Player>> }

pub fn collection() -> &'static str { mount::top() }

impl App {
    pub fn new() -> App {
        let p = prefs("ui");
        let sort = SortBy::ALL.into_iter().find(|s| p.str("sort_by").as_deref() == Some(s.key())).unwrap_or(SortBy::Name);
        let o = Opts { hide_hidden: p.bool("hide_hidden", true), show_all: p.bool("show_all_files", false), archives: p.bool("open_archives", false), names: p.bool("show_names", true), large: p.bool("list_mode", false),
            columns: p.int("gallery_columns", 8).clamp(2, 24) as usize, sort, desc: p.bool("sort_desc", false), nsfw: p.bool("nsfw_enabled", false) };
        rpa::set_enabled(o.archives);
        library::start();
        let mut a = App { stack: vec![], acts: vec![], dialog: None, o, full: false, back_wanted: false, quit: false, preview: None, counts: Load::default(), mounts_seen: mount::REVISION.load(SeqCst) };
        a.stack = vec![if p.bool("gallery_mode", true) { Screen::Gallery(Default::default()) } else { Screen::Folder(crate::screens::Folder::new(mount::top())) }];
        a
    }
    pub fn act(&mut self, f: impl FnOnce(&mut App) + 'static) { self.acts.push(Box::new(f)) }
    pub fn push(&mut self, s: Screen) { self.act(move |a| a.stack.push(s)) }
    pub fn ask(&mut self, d: Dialog) { self.act(move |a| a.dialog = Some(d)) }
    pub fn replace_top(&mut self, s: Screen) { self.stack.pop(); self.stack.push(s) }
    pub fn set_stack(&mut self, v: Vec<Screen>) { self.stack = v }
    pub fn go(&mut self, r: Rail) {
        self.act(move |a| {
            let gallery = |photos| Screen::Gallery(crate::screens::Gallery::new(photos));
            let folders = || Screen::Folder(crate::screens::Folder::new(mount::top()));
            let base = if matches!(a.stack.first(), Some(Screen::Folder(_))) { folders() } else { gallery(matches!(a.stack.first(), Some(Screen::Gallery(g)) if g.photos)) };
            match r {
                Rail::Albums | Rail::Photos => { a.stack = vec![gallery(r == Rail::Photos)]; prefs("ui").set("gallery_mode", true) }
                Rail::Folders => { a.stack = vec![folders()]; prefs("ui").set("gallery_mode", false) }
                Rail::People => a.stack = vec![base, Screen::People(crate::people::People::new(collection(), "All photos"))],
                Rail::Nsfw => a.stack = vec![base, Screen::Nsfw(crate::nsfw_ui::Page::new(collection(), "All photos"))],
                Rail::Settings => if a.rail() != Rail::Settings { a.stack.push(Screen::Settings(Default::default())) },
            }
        });
    }
    fn rail(&self) -> Rail {
        for s in self.stack.iter().rev() { match s { Screen::People(_) => return Rail::People, Screen::Nsfw(_) => return Rail::Nsfw, Screen::Settings(_) | Screen::Data(_) => return Rail::Settings, _ => {} } }
        match self.stack.first() { Some(Screen::Gallery(g)) => if g.photos { Rail::Photos } else { Rail::Albums }, _ => Rail::Folders }
    }
    pub fn list_opts(&self) -> ListOpts { ListOpts { hide_hidden: self.o.hide_hidden, show_all: self.o.show_all, sort: self.o.sort, desc: self.o.desc, archives: self.o.archives } }
    pub fn view(&mut self, items: Vec<Entry>, at: usize) { let v = crate::viewer::Viewer::new(items, at); self.act(move |a| { a.preview = None; a.stack.push(Screen::Viewer(Box::new(v))) }) }
    pub fn refresh(&self) { library::refresh(); ops::disk_changed(); toast("Refreshed") }
    pub fn closing(&mut self) { self.stack.clear(); self.preview = None; nsfw::stop(); faces::stop(); faces::cancel_install(); faces::stop_engine() }
    pub fn busy(&self) -> bool { self.dialog.is_some() || ops::progress().is_some() }

    fn back(&mut self) {
        if self.dialog.is_some() { self.dialog = None; return }
        let top = match self.stack.last_mut() {
            Some(Screen::Gallery(s)) => s.sel.take().is_some(), Some(Screen::Album(s)) => s.sel.take().is_some(), Some(Screen::Folder(s)) => s.sel.take().is_some(), Some(Screen::Explore(s)) => s.sel.take().is_some(),
            Some(Screen::Search(s)) => s.sel.take().is_some(), Some(Screen::People(s)) => s.back(), Some(Screen::Person(s)) => s.sel.take().is_some(), Some(Screen::Nsfw(s)) => s.back(), _ => false,
        };
        if top { return }
        if self.full { self.full = false; return }
        if self.stack.len() > 1 { self.stack.pop(); }
    }

    pub fn frame(&mut self, ctx: &egui::Context) {
        let r = mount::REVISION.load(SeqCst);
        if r != self.mounts_seen {
            self.mounts_seen = r;
            // leave what belongs to a folder that was unmounted
            let ok = |p: &str| p == mount::top() || rpa::is_virtual(p) || mount::folders().iter().any(|m| is_in(p, m));
            let keep = self.stack.iter().position(|s| !match s { Screen::Folder(f) => ok(&f.path), Screen::Explore(e) => ok(&e.root), Screen::Search(e) => ok(&e.root), Screen::Album(a) => a.path == crate::screens::VIDEOS || ok(&a.path), Screen::Viewer(_) | Screen::Person(_) => false, Screen::People(p) => ok(&p.folder), Screen::Nsfw(p) => ok(&p.folder), _ => true });
            let settings = matches!(self.stack.last(), Some(Screen::Settings(_)));
            if let Some(k) = keep { self.stack.truncate(k.max(1)); if settings { self.stack.push(Screen::Settings(Default::default())) } }
        }
        let video = self.preview.as_ref().is_some_and(|p| p.video.is_some()) || matches!(self.stack.last(), Some(Screen::Viewer(v)) if v.playing());
        let working = faces::scanning() || faces::installing() || !matches!(nsfw::status(), nsfw::Status::Idle);
        keep_awake(working || video, video);
        self.keys(ctx);

        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(BG)).show(ctx, |ui| {
            if mount::folders().is_empty() { crate::screens::welcome(self, ui); return }
            let mut area = ui.max_rect();
            if !self.full && !matches!(self.stack.last(), Some(Screen::Viewer(_))) {
                let side = Rect::from_min_size(area.min, vec2(200.0, area.height()));
                self.side_bar(ui, side);
                area.min.x += 200.0;
            }
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area).id_salt(("screen", self.stack.len())).layout(egui::Layout::top_down(egui::Align::Min)));
            ui.set_clip_rect(area);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let at = self.stack.len();
            if let Some(mut s) = self.stack.pop() {
                match &mut s {
                    Screen::Gallery(x) => x.show(self, &mut ui), Screen::Album(x) => x.show(self, &mut ui), Screen::Folder(x) => x.show(self, &mut ui), Screen::Explore(x) => x.show(self, &mut ui), Screen::Search(x) => x.show(self, &mut ui),
                    Screen::People(x) => x.show(self, &mut ui), Screen::Person(x) => x.show(self, &mut ui), Screen::Nsfw(x) => x.show(self, &mut ui), Screen::Settings(x) => x.show(self, &mut ui), Screen::Data(x) => x.show(self, &mut ui),
                    Screen::About => crate::settings::about(self, &mut ui), Screen::Viewer(x) => x.show(self, &mut ui),
                }
                self.stack.insert(at - 1, s);
            }
        });
        self.show_preview(ctx);
        self.show_dialog(ctx);
        self.show_progress(ctx);
        show_toast(ctx);
        for a in std::mem::take(&mut self.acts) { a(self); repaint() }
        if std::mem::take(&mut self.back_wanted) | BACK.swap(false, SeqCst) { self.back(); repaint() }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let typing = ctx.wants_keyboard_input();
        let press = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if press(Modifiers::NONE, Key::Escape) { if ctx.memory(|m| m.any_popup_open()) { ctx.memory_mut(|m| m.close_popup()) } else { self.back_wanted = true } }
        if self.busy() { return }
        if press(Modifiers::NONE, Key::F11) { self.full = !self.full }
        if press(Modifiers::NONE, Key::F5) { self.refresh() }
        if press(Modifiers::COMMAND, Key::F) { self.search() }
        if !typing && press(Modifiers::NONE, Key::Backspace) { self.back_wanted = true }
    }
    pub fn search(&mut self) {
        let root = match self.stack.last() { Some(Screen::Folder(f)) => f.path.clone(), Some(Screen::Explore(e)) => e.root.clone(), Some(Screen::Gallery(_) | Screen::Album(_)) => mount::top().into(), _ => return };
        self.push(Screen::Search(crate::screens::Search::new(&root)));
    }

    // ---- side bar

    fn side_bar(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0.0, SURFACE);
        let p = ui.painter().clone();
        p.text(r.min + vec2(20.0, 32.0), Align2::LEFT_CENTER, ic::FOLDER_SIMPLE_STAR, reg(24.0), PRIMARY);
        p.text(r.min + vec2(54.0, 32.0), Align2::LEFT_CENTER, "NestGallery", bold(16.0), TEXT);
        let now = self.rail();
        let item = |ui: &mut Ui, y: f32, which: Rail, icon: &str, name: &str| {
            let b = Rect::from_min_size(egui::pos2(r.min.x + 10.0, y), vec2(180.0, 42.0));
            let re = ui.interact(b, egui::Id::new(("rail", name)), Sense::click());
            let on = now == which;
            if on || re.hovered() { p.rect_filled(b, 12.0, if on { PICKED } else { RAISED }); }
            let c = if on { PRIMARY } else { DIM };
            p.text(b.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, icon, reg(20.0), c);
            p.text(b.left_center() + vec2(46.0, 0.0), Align2::LEFT_CENTER, name, if on { bold(14.0) } else { reg(14.0) }, if on { PRIMARY } else { TEXT });
            re.clicked()
        };
        let mut y = r.min.y + 68.0;
        let mut go = None;
        for (w, i, n) in [(Rail::Albums, ic::IMAGES, "Albums"), (Rail::Photos, ic::IMAGE, "Photos"), (Rail::Folders, ic::FOLDER, "Folders"), (Rail::People, ic::SMILEY, "People"), (Rail::Nsfw, ic::SHIELD_CHECK, "NSFW")] {
            if w == Rail::Nsfw && !self.o.nsfw { continue }
            if item(ui, y, w, i, n) { go = Some(w) }
            y += 46.0;
        }
        if item(ui, r.max.y - 54.0, Rail::Settings, ic::GEAR_SIX, "Settings") { go = Some(Rail::Settings) }
        // what is mounted, always in sight
        let f = mount::folders();
        let b = Rect::from_min_size(egui::pos2(r.min.x + 10.0, r.max.y - 136.0), vec2(180.0, 72.0));
        if b.min.y > y {
            let re = ui.interact(b, egui::Id::new("rail-mounts"), Sense::click()).on_hover_text(f.join("\n"));
            p.rect_filled(b, 12.0, if re.hovered() { CONTAINER } else { RAISED });
            p.text(b.min + vec2(12.0, 10.0), Align2::LEFT_TOP, if f.len() == 1 { "Mounted folder" } else { "Mounted folders" }, reg(11.0), DIM);
            line(ui, Rect::from_min_max(b.min + vec2(12.0, 25.0), b.max - vec2(10.0, 26.0)), &if f.len() == 1 { mount::label(&f[0]) } else { f.len().to_string() }, bold(14.0), TEXT);
            p.text(b.min + vec2(12.0, 49.0), Align2::LEFT_TOP, "Manage…", reg(12.0), PRIMARY);
            if re.clicked() { go = Some(Rail::Folders) }
        }
        if let Some(g) = go { self.go(g) }
        // a running scan can be seen from every page
        let s = match (faces::status(), nsfw::status()) {
            (faces::Status::Scanning { done, total, .. }, _) if total > 0 => Some((Rail::People, format!("Scanning faces {}%", done * 100 / total))),
            (faces::Status::Scanning { .. } | faces::Status::Grouping(_), _) => Some((Rail::People, "Grouping people…".into())),
            (_, nsfw::Status::Scanning { done, total, .. }) => Some((Rail::Nsfw, format!("NSFW scan {}%", done * 100 / total.max(1)))), _ => None };
        if let Some((w, t)) = s.filter(|s| s.0 != now) && b.min.y > y + 24.0 {
            let l = Rect::from_min_size(egui::pos2(r.min.x + 10.0, b.min.y - 28.0), vec2(180.0, 22.0));
            if ui.interact(l, egui::Id::new("rail-scan"), Sense::click()).clicked() { self.go(w) }
            p.text(l.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, t, reg(12.0), PRIMARY);
        }
    }

    // ---- menus

    /// The three-dot menu: the screen's own entries, then the ones that are the same everywhere.
    pub fn menu(&mut self, ui: &mut Ui, own: impl FnOnce(&mut App, &mut Ui)) {
        egui::menu::menu_custom_button(ui, plain(ic::DOTS_THREE_VERTICAL, 20.0), |ui| {
            ui.set_min_width(250.0);
            own(self, ui);
            if ui.min_rect().height() > 4.0 { ui.separator(); }
            let gallery = matches!(self.stack.first(), Some(Screen::Gallery(_))) || (self.stack.is_empty() && prefs("ui").bool("gallery_mode", true));
            if item(ui, if gallery { ic::FOLDER_OPEN } else { ic::IMAGES }, if gallery { "File explorer view" } else { "Gallery view" }, true) { self.go(if gallery { Rail::Folders } else { Rail::Albums }) }
            let flip = |ui: &mut Ui, icon, text, v: &mut bool, key: &str, saved: fn(bool) -> bool| { if check(ui, icon, text, saved(*v)) { *v = !*v; prefs("ui").set(key, *v); ops::disk_changed(); true } else { false } };
            flip(ui, ic::EYE, "Show hidden items", &mut self.o.hide_hidden, "hide_hidden", |v| !v);
            flip(ui, ic::FILE, "Show non-media files", &mut self.o.show_all, "show_all_files", |v| v);
            if flip(ui, ic::FILE_ARCHIVE, "Open .rpa archives as folders", &mut self.o.archives, "open_archives", |v| v) {
                rpa::set_enabled(self.o.archives);
                if !self.o.archives { self.act(|a| { let n = a.stack.iter().position(|s| matches!(s, Screen::Folder(f) if rpa::inside_archive(&f.path)) || matches!(s, Screen::Explore(f) if rpa::inside_archive(&f.root))); if let Some(n) = n { a.stack.truncate(n.max(1)) } }) }
            }
            flip(ui, ic::TAG, "Show filenames", &mut self.o.names, "show_names", |v| v);
            if item(ui, ic::GEAR_SIX, "Settings", true) { self.go(Rail::Settings) }
            if item(ui, ic::INFO, "About", true) { self.push(Screen::About) }
        }).response.on_hover_text("More options");
    }

    /// "N selected" with everything that can be done to files. `all` lists what "Select all" picks.
    pub fn select_bar(&mut self, ui: &mut Ui, sel: &mut Option<Sel>, all: impl FnOnce() -> Vec<Arc<str>>, more: impl FnOnce(&mut App, &mut Ui, &mut Option<Sel>)) {
        let Some(s) = sel.as_ref() else { return };
        let mut files: Vec<String> = s.iter().map(|p| p.to_string()).collect();
        files.sort_by(|a, b| fsx::natural(a, b));
        let any = !files.is_empty();
        let write = any && !files.iter().any(|f| rpa::is_virtual(f));
        let (mut close, mut done) = (false, false);
        bar(ui, CONTAINER, |ui| {
            close = icon(ui, ic::X, "Cancel selection", true);
            ui.label(RichText::new(if any { format!("{} selected", thousands(files.len())) } else { "Select items".into() }).font(bold(18.0)));
        }, |ui| {
            egui::menu::menu_custom_button(ui, plain(ic::DOTS_THREE_VERTICAL, 20.0), |ui| {
                ui.set_min_width(220.0);
                if item(ui, ic::SELECTION_ALL, "Select all", true) { *sel = Some(all().into_iter().collect()) }
                more(self, ui, sel);
                if any && files.iter().all(|f| rpa::is_archive_name(f)) {
                    let f = files.clone();
                    if item(ui, ic::FILE_ARCHIVE, "Extract here", true) { ops::extract(f.clone(), None); done = true }
                    if item(ui, ic::FILE_ARCHIVE, "Extract to…", true) {
                        let t = if f.len() == 1 { file_name(&f[0]).to_string() } else { format!("{} archives", f.len()) };
                        self.pick_folder(&format!("Extract {t} to…"), "Extract here", parent(&files[0]), move |_, d| ops::extract(f, Some(d)));
                    }
                }
                if item(ui, ic::PENCIL_SIMPLE, "Rename", write && files.len() == 1) { self.rename_file(&files[0]); done = true }
                if item(ui, ic::SCISSORS, "Cut", write) { ops::set_clip(files.clone(), true); done = true }
                if item(ui, ic::COPY, "Copy", any) { ops::set_clip(files.clone(), false); copy_files(files.clone()); done = true }
                if item(ui, ic::INFO, "Properties", any) { self.ask(Dialog::Properties(files.clone(), Default::default())) }
            });
            if icon(ui, ic::TRASH, "Delete", write) { self.ask_delete(files.clone()); done = true }
            for (i, tip, on, mv) in [(ic::COPY, "Copy to folder", any, false), (ic::FOLDER_SIMPLE_PLUS, "Move to folder", write, true)] {
                if icon(ui, i, tip, on) { let f = files.clone(); self.transfer(f, mv, "items"); done = true }
            }
            let b = ui.add_enabled(any, primary("Copy")).on_hover_text("Copy to the clipboard (Ctrl+C), to paste into another app");
            if b.clicked() || (any && !self.busy() && copy_pressed(ui)) { copy_files(files.clone()) }
        });
        if close || done { *sel = None }
    }
    pub fn transfer(&mut self, files: Vec<String>, mv: bool, what: &str) {
        let n = if what == "items" { plural(files.len(), "item") } else { what.to_string() };
        let near = files.first().map(|f| parent(f).to_string()).unwrap_or_default();
        self.pick_folder(&format!("{} {n} to…", if mv { "Move" } else { "Copy" }), if mv { "Move here" } else { "Copy here" }, &near, move |_, d| if mv { ops::move_to(files, d) } else { ops::copy(files, d) });
    }
    pub fn rename_file(&mut self, file: &str) {
        let f = file.to_string();
        self.ask(Dialog::Input { title: "Rename".into(), label: "Name", button: "Rename", text: file_name(file).into(), error: None, fresh: true, act: Some(Box::new(move |_, t| ops::rename(&f, t).map(|_| ()))) });
    }
    pub fn ask_delete(&mut self, files: Vec<String>) {
        let n = files.len();
        let folders = files.iter().any(|f| std::path::Path::new(f).is_dir());
        self.ask(confirm(if n == 1 { format!("Delete \"{}\"?", file_name(&files[0])) } else { format!("Delete {} items?", thousands(n)) },
            format!("{}{} will be permanently deleted from this PC. This can't be undone.", if folders { "Folders are deleted with everything in them. " } else { "" }, if n == 1 { "It" } else { "They" }), "Delete", true, move |_| ops::delete(files)));
    }
    pub fn pick_folder(&mut self, title: &str, button: &'static str, near: &str, f: impl FnOnce(&mut App, String) + 'static) {
        let start = if !rpa::inside_archive(near) && mount::folders().iter().any(|m| is_in(near, m)) { near.to_string() } else { mount::top().into() };
        self.ask(Dialog::Folder { title: title.into(), button, at: start, list: Default::default(), act: Some(Box::new(f)) });
    }

    // ---- dialogs

    fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut close = false;
        let mut own_dialog = None;
        let wide = match &d { Dialog::Folder { .. } => 520.0, Dialog::Details { .. } | Dialog::Properties(..) => 460.0, _ => 400.0 };
        let m = egui::Modal::new(egui::Id::new("dialog")).backdrop_color(Color32::from_black_alpha(150)).frame(egui::Frame::new().fill(RAISED).corner_radius(18).inner_margin(22)).show(ctx, |ui| {
            ui.set_width(wide);
            ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            match &mut d {
                Dialog::Confirm { title, text, button, danger, act } => {
                    heading(ui, title);
                    ui.label(RichText::new(text.as_str()).color(DIM));
                    buttons(ui, |ui| {
                        let b = if *danger { ui.add(egui::Button::new(RichText::new(*button).color(ERROR)).fill(CONTAINER)) } else { ui.add(primary(button)) };
                        if b.clicked() || enter { if let Some(a) = act.take() { self.acts.push(a) } close = true }
                        if ui.add(flat("Cancel")).clicked() { close = true }
                    });
                }
                Dialog::Input { title, label, button, text, error, fresh, act } => {
                    heading(ui, title);
                    let mut e = egui::TextEdit::singleline(text).hint_text(*label).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(12, 10)).show(ui);
                    if std::mem::take(fresh) {
                        e.response.request_focus();
                        // the name without its ending is selected: typing replaces only that
                        let n = text.rfind('.').filter(|i| *i > 0).map(|i| text[..i].chars().count()).unwrap_or(text.chars().count());
                        e.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                        e.state.store(ui.ctx(), e.response.id);
                    }
                    if e.response.changed() { *error = None }
                    if let Some(x) = error { ui.label(RichText::new(x.as_str()).color(ERROR).size(12.0)); }
                    buttons(ui, |ui| {
                        if (ui.add_enabled(!text.trim().is_empty(), primary(button)).clicked() || enter) && !text.trim().is_empty() {
                            if let Some(a) = act.take() { let r = a(self, text.trim()); match r { Ok(()) => close = true, Err(x) => { toast(x); close = true } } }
                        }
                        if ui.add(flat("Cancel")).clicked() { close = true }
                    });
                }
                Dialog::Sort { by, desc } => {
                    heading(ui, "Sort by");
                    for s in SortBy::ALL { ui.radio_value(by, s, s.label()); }
                    ui.checkbox(desc, match by { SortBy::Name => "Descending (Z to A)", SortBy::Date => "Newest first", SortBy::Size => "Largest first" });
                    ui.label(RichText::new("Folders always come first.").color(DIM).size(12.0));
                    buttons(ui, |ui| {
                        if ui.add(primary("Apply")).clicked() || enter { self.o.sort = *by; self.o.desc = *desc; let p = prefs("ui"); p.set("sort_by", by.key()); p.set("sort_desc", *desc); close = true }
                        if ui.add(flat("Cancel")).clicked() { close = true }
                    });
                }
                Dialog::Details { path, facts } => {
                    let p = path.clone();
                    let f = facts.get(1, move || crate::viewer::details(&p));
                    heading(ui, "Details");
                    egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() - 220.0).show(ui, |ui| {
                        ui.set_width(wide);
                        for (k, v) in f.cloned().unwrap_or_else(|| vec![("Name".into(), file_name(path).into()), ("Path".into(), path.clone())]) { fact(ui, &k, &v) }
                    });
                    buttons(ui, |ui| if ui.add(flat("Close")).clicked() || enter { close = true });
                }
                Dialog::Properties(files, size) => {
                    let one = (files.len() == 1).then(|| files[0].clone());
                    heading(ui, one.as_deref().map(file_name).unwrap_or(&plural(files.len(), "item")));
                    fact(ui, "Location", parent(&files[0]));
                    let dirs = files.iter().any(|f| std::path::Path::new(f).is_dir());
                    if let Some(f) = &one { fact(ui, "Type", &if dirs { "Folder".into() } else if ext(f).is_empty() { "File".into() } else { ext(f).to_uppercase() }) }
                    let list = files.clone();
                    let s = size.get(1, move || ops::size_of(&list)).map(|(b, n)| format!("{}{}", bytes(*b), if dirs { format!(" · {}", plural(*n, "file")) } else { String::new() }));
                    fact(ui, "Size", s.as_deref().unwrap_or("Counting…"));
                    if let Some(f) = &one && let Ok(m) = std::fs::metadata(f).and_then(|m| m.modified()) { fact(ui, "Modified", &date_time(ms(m))) }
                    buttons(ui, |ui| if ui.add(flat("Close")).clicked() || enter { close = true });
                }
                Dialog::Folder { title, button, at, list, act } => {
                    let top = at == mount::top();
                    ui.horizontal(|ui| {
                        if icon(ui, ic::ARROW_LEFT, "Up", !top) { *at = if mount::is_mounted(at) { mount::top().into() } else { parent(at).to_string() } }
                        ui.vertical(|ui| { ui.spacing_mut().item_spacing.y = 2.0; ui.label(RichText::new(title.as_str()).font(bold(17.0))); ui.add(egui::Label::new(RichText::new(if top { "Mounted folders".into() } else { at.clone() }).color(DIM).size(12.0)).truncate()); });
                    });
                    let (dir, o) = (at.clone(), ListOpts { archives: false, show_all: false, sort: SortBy::Name, desc: false, hide_hidden: self.o.hide_hidden });
                    let l = list.get(hash((&dir, ops::REVISION.load(SeqCst))), move || fsx::list(&dir, o).into_iter().filter(|e| e.kind == Kind::Dir).collect::<Vec<_>>());
                    egui::Frame::new().fill(SURFACE).corner_radius(10).inner_margin(6).show(ui, |ui| egui::ScrollArea::vertical().id_salt(&*at).auto_shrink(false).max_height(320.0).show(ui, |ui| {
                        let mut to = None;
                        for e in l.map(|v| v.as_slice()).unwrap_or_default() {
                            let name = if top { mount::label(&e.path) } else { e.name().to_string() };
                            if item(ui, ic::FOLDER, &name, true) { to = Some(e.path.to_string()) }
                        }
                        if l.is_some_and(|l| l.is_empty()) { ui.label(RichText::new("No folders here").color(DIM)); }
                        if let Some(t) = to { *at = t }
                    }));
                    buttons(ui, |ui| {
                        if ui.add_enabled(!top, primary(button)).clicked() { if let Some(a) = act.take() { a(self, at.clone()) } close = true }
                        if ui.add(flat("Cancel")).clicked() { close = true }
                        if ui.add_enabled(!top, flat("New folder…")).clicked() { own_dialog = Some(at.clone()) }
                    });
                }
            }
        });
        if m.backdrop_response.clicked() { close = true }
        if let Some(parent) = own_dialog {
            // the folder chosen from is opened again afterwards, inside the new folder
            let mut back = Some(d);
            self.ask(Dialog::Input { title: "New folder".into(), label: "Name", button: "Create", text: String::new(), error: None, fresh: true, act: Some(Box::new(move |a, t| {
                let r = ops::create_folder(&parent, t);
                if let (Some(mut b), Ok(n)) = (back.take(), &r) { if let Dialog::Folder { at, .. } = &mut b { *at = n.clone() } a.ask(b) }
                r.map(|_| ())
            })) });
        } else if !close { self.dialog = Some(d) }
    }

    fn show_progress(&mut self, ctx: &egui::Context) {
        let Some(p) = ops::progress() else { return };
        egui::Modal::new(egui::Id::new("progress")).backdrop_color(Color32::from_black_alpha(150)).frame(egui::Frame::new().fill(RAISED).corner_radius(18).inner_margin(22)).show(ctx, |ui| {
            ui.set_width(400.0); ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
            heading(ui, &format!("{}…", p.title));
            progress(ui, (p.total > 0).then(|| p.done as f32 / p.total as f32));
            ui.add(egui::Label::new(RichText::new(if p.total > 0 { format!("{} / {}  {}", p.done, p.total, p.name) } else { p.name.clone() }).color(DIM).size(12.0)).truncate());
            buttons(ui, |ui| if ui.add(flat("Cancel")).clicked() { ops::cancel() });
        });
    }

    /// Cut / copied files wait here for "Paste here".
    pub fn paste_bar(&mut self, ui: &mut Ui, dir: &str) {
        let Some((f, cut)) = ops::clip() else { return };
        let a = ui.max_rect();
        let r = Rect::from_center_size(egui::pos2(a.center().x, a.max.y - 40.0), vec2(420.0_f32.min(a.width() - 20.0), 52.0));
        egui::Area::new("paste".into()).fixed_pos(r.min).show(ui.ctx(), |ui| {
            ui.painter().rect(r, 14.0, CONTAINER, Stroke::new(1.0_f32, OUTLINE), StrokeKind::Inside);
            ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(8.0)).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
                if ui.add_enabled(!rpa::inside_archive(dir) && dir != mount::top(), primary("Paste here")).clicked() { ops::paste(dir.into()) }
                if ui.add(flat("Cancel")).clicked() { ops::clear_clip() }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.add_space(8.0); ui.label(format!("{} {}", plural(f.len(), "item"), if cut { "to move" } else { "to copy" })) });
            });
        });
    }

    // ---- holding a photo shows it large until the button is released

    fn show_preview(&mut self, ctx: &egui::Context) {
        if self.preview.is_none() { return }
        if !ctx.input(|i| i.pointer.primary_down()) || self.busy() { self.preview = None; repaint(); return }
        let p = self.preview.as_mut().unwrap();
        let s = ctx.screen_rect();
        let l = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("preview")));
        l.rect_filled(s, 0.0, Color32::from_black_alpha(190));
        let area = s.shrink2(vec2(s.width() * 0.08, s.height() * 0.07));
        let ppp = ctx.pixels_per_point();
        if p.e.is_video() {
            if p.video.is_none() {
                let v = rpa::ensure(&p.e.path).then(|| crate::vlc::Player::open(&p.e.path, ((area.width() * ppp) as u32, (area.height() * ppp) as u32), false, true, true, 0, &[]).ok()).flatten().map(Arc::new);
                if let Some(v) = &v { *lock(&tex::PLAYER) = Some(Arc::downgrade(v)) }
                p.video = v;
            }
            if let Some(v) = &p.video && v.seq() > 0 {
                let a = v.track().map(|t| t.aspect).unwrap_or(1.777);
                l.image(egui::TextureId::User(tex::VIDEO), fit(area, a), UV, Color32::WHITE);
                return;
            }
        }
        if let Some((t, r)) = crate::viewer::fitted(&p.e, area, ppp) { l.image(t.id, r, UV, Color32::WHITE); }
    }
    /// Number of photos and videos per mounted folder and whether it is there; looked at again every few seconds.
    pub fn mount_state(&mut self) -> BTreeMap<String, (bool, Option<usize>)> {
        let items = library::items();
        let k = hash((library::REVISION.load(SeqCst), mount::REVISION.load(SeqCst), now_ms() / 3000));
        let known = items.is_some();
        repaint_in(3000);
        self.counts.get(k, move || mount::folders().into_iter().chain(mount::recent()).map(|f| { let n = items.as_ref().map(|v| v.iter().filter(|i| is_in(&i.e.path, &f)).count()).unwrap_or(0); let there = std::path::Path::new(&f).is_dir(); (f, there, n) }).collect())
            .map(|v| v.iter().map(|(f, t, n)| (f.clone(), (*t, known.then_some(*n)))).collect()).unwrap_or_default()
    }
}

pub fn repaint_in(ms: u64) { if let Some(c) = CTX.get() { c.request_repaint_after(std::time::Duration::from_millis(ms)) } }

fn show_toast(ctx: &egui::Context) {
    let mut t = lock(&TOAST);
    let Some((text, until)) = t.as_ref() else { return };
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() { *t = None; return }
    ctx.request_repaint_after(left);
    let s = ctx.screen_rect();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("toast")));
    let g = p.layout(text.clone(), reg(14.0), TEXT, (s.width() * 0.7).min(640.0));
    let r = Rect::from_center_size(egui::pos2(s.center().x, s.max.y - if ops::clip().is_some() { 104.0 } else { 44.0 } - g.size().y / 2.0), g.size() + vec2(40.0, 24.0));
    p.rect(r, 14.0, CONTAINER, Stroke::new(1.0_f32, OUTLINE), StrokeKind::Inside);
    p.galley(r.min + vec2(20.0, 12.0), g, TEXT);
}

pub enum Dialog {
    Confirm { title: String, text: String, button: &'static str, danger: bool, act: Option<Act> },
    Input { title: String, label: &'static str, button: &'static str, text: String, error: Option<String>, fresh: bool, act: Option<Box<dyn FnOnce(&mut App, &str) -> Result<(), String>>> },
    Sort { by: SortBy, desc: bool },
    Details { path: String, facts: Load<Vec<(String, String)>> },
    Properties(Vec<String>, Load<(u64, usize)>),
    Folder { title: String, button: &'static str, at: String, list: Load<Vec<Entry>>, act: Option<Box<dyn FnOnce(&mut App, String)>> },
}
pub fn confirm(title: impl Into<String>, text: impl Into<String>, button: &'static str, danger: bool, f: impl FnOnce(&mut App) + 'static) -> Dialog {
    Dialog::Confirm { title: title.into(), text: text.into(), button, danger, act: Some(Box::new(f)) }
}

// ---- widgets ------------------------------------------------------------------------------------------------------------------------------

/// White at this strength (egui's own from_white_alpha is much brighter for small values).
pub const fn white(a: u8) -> Color32 { Color32::from_rgba_premultiplied(a, a, a, a) }
pub const UV: Rect = Rect { min: egui::pos2(0.0, 0.0), max: egui::pos2(1.0, 1.0) };

pub fn plain(icon: &str, size: f32) -> egui::Button<'static> { egui::Button::new(RichText::new(icon).size(size)).fill(Color32::TRANSPARENT).min_size(vec2(36.0, 36.0)).corner_radius(18) }
pub fn icon(ui: &mut Ui, i: &str, tip: &str, on: bool) -> bool {
    let pad = std::mem::replace(&mut ui.spacing_mut().button_padding, vec2(8.0, 4.0));
    let r = ui.add_enabled(on, plain(i, 20.0)).on_hover_text(tip);
    ui.spacing_mut().button_padding = pad;
    r.clicked()
}
static BACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn back_button(ui: &mut Ui) { if icon(ui, ic::ARROW_LEFT, "Back (Esc)", true) { BACK.store(true, SeqCst) } }
/// Ctrl+C outside a text field (egui reports it as its own event, not as a key).
pub fn copy_pressed(ui: &Ui) -> bool {
    !ui.ctx().wants_keyboard_input() && ui.input_mut(|i| { let n = i.events.len(); i.events.retain(|e| !matches!(e, egui::Event::Copy)); i.events.len() < n })
}
pub fn copy_files(files: Vec<String>) { spawn("share", move || share(&files)) }
pub fn primary(t: &str) -> egui::Button<'static> { egui::Button::new(RichText::new(t).color(ON_PRIMARY).font(bold(14.0))).fill(PRIMARY).corner_radius(18) }
pub fn outlined(t: &str) -> egui::Button<'static> { egui::Button::new(RichText::new(t).color(PRIMARY)).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0_f32, OUTLINE)).corner_radius(18) }
pub fn flat(t: &str) -> egui::Button<'static> { egui::Button::new(RichText::new(t).color(PRIMARY)).fill(Color32::TRANSPARENT).corner_radius(18) }
pub fn chip(ui: &mut Ui, t: &str, on: bool) -> Response {
    ui.add(egui::Button::new(RichText::new(t).size(13.0).color(if on { PRIMARY } else { TEXT })).fill(if on { PICKED } else { Color32::TRANSPARENT }).stroke(Stroke::new(1.0_f32, if on { PICKED } else { OUTLINE })).corner_radius(8))
}
pub fn heading(ui: &mut Ui, t: &str) { ui.label(RichText::new(t).font(bold(18.0))); }
pub fn dim(ui: &mut Ui, t: impl Into<String>) { ui.label(RichText::new(t).color(DIM).size(12.5)); }
pub fn fact(ui: &mut Ui, k: &str, v: &str) {
    ui.scope(|ui| { ui.spacing_mut().item_spacing.y = 1.0; ui.label(RichText::new(k).color(DIM).size(12.0)); ui.add(egui::Label::new(v).selectable(true).wrap()); });
}
pub fn buttons(ui: &mut Ui, f: impl FnOnce(&mut Ui)) { ui.add_space(4.0); ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), egui::Layout::right_to_left(egui::Align::Center), f); }

fn row(ui: &mut Ui, on: bool, draw: impl FnOnce(&egui::Painter, Rect, Color32)) -> bool {
    let (r, re) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), if on { Sense::click() } else { Sense::hover() });
    if on && re.hovered() { ui.painter().rect_filled(r, 6.0, OUTLINE); }
    draw(ui.painter(), r, if on { TEXT } else { DIM.gamma_multiply(0.6) });
    if re.clicked() { ui.close_menu(); true } else { false }
}
/// A menu or list row; true when clicked.
pub fn item(ui: &mut Ui, i: &str, t: &str, on: bool) -> bool {
    let r = ui.available_rect_before_wrap();
    let c = row(ui, on, |p, r, c| { p.text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, i, reg(18.0), if on { DIM } else { c }); });
    line(ui, Rect::from_min_size(r.min + vec2(40.0, 8.0), vec2(r.width().max(200.0) - 48.0, 20.0)), t, reg(14.0), if on { TEXT } else { DIM.gamma_multiply(0.6) });
    c
}
fn check(ui: &mut Ui, i: &str, t: &str, v: bool) -> bool {
    row(ui, true, |p, r, c| {
        p.text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, i, reg(18.0), DIM);
        p.text(r.left_center() + vec2(40.0, 0.0), Align2::LEFT_CENTER, t, reg(14.0), c);
        p.text(r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, if v { ic::CHECK_SQUARE } else { ic::SQUARE }, reg(18.0), if v { PRIMARY } else { DIM });
    })
}
pub fn switch(ui: &mut Ui, v: bool) -> bool {
    let (r, re) = ui.allocate_exact_size(vec2(44.0, 26.0), Sense::click());
    ui.painter().rect_filled(r, 13.0, if v { PRIMARY } else { OUTLINE });
    ui.painter().circle_filled(egui::pos2(if v { r.max.x - 13.0 } else { r.min.x + 13.0 }, r.center().y), 9.0, if v { ON_PRIMARY } else { DIM });
    re.clicked()
}
pub fn progress(ui: &mut Ui, v: Option<f32>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
    ui.painter().rect_filled(r, 2.5, OUTLINE);
    let (a, b) = match v { Some(v) => (0.0, v.clamp(0.0, 1.0)), None => { repaint_in(60); let t = (ui.input(|i| i.time) * 0.6) as f32 % 1.3; ((t - 0.3).max(0.0), t.min(1.0)) } };
    ui.painter().rect_filled(Rect::from_min_max(r.lerp_inside(vec2(a, 0.0)), r.lerp_inside(vec2(b, 1.0))), 2.5, PRIMARY);
}

/// One line of text, cut with "…" to fit, from the rectangle's top left.
pub fn line(ui: &Ui, r: Rect, t: &str, f: FontId, c: Color32) { line_at(ui.painter(), r, t, f, c, egui::Align::Min) }
pub fn line_at(p: &egui::Painter, r: Rect, t: &str, f: FontId, c: Color32, a: egui::Align) {
    let mut j = egui::text::LayoutJob::simple_singleline(t.into(), f, c);
    j.wrap = egui::text::TextWrapping::truncate_at_width(r.width().max(1.0));
    let g = p.layout_job(j);
    let x = match a { egui::Align::Min => r.min.x, egui::Align::Center => r.center().x - g.size().x / 2.0, egui::Align::Max => r.max.x - g.size().x };
    p.galley(egui::pos2(x, r.min.y), g, c);
}

/// The 56 px bar at the top of a screen.
pub fn bar(ui: &mut Ui, bg: Color32, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    let r = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 56.0));
    ui.painter().rect_filled(r, 0.0, bg);
    let end = ui.scope_builder(egui::UiBuilder::new().id_salt("bar-right").max_rect(r.shrink2(vec2(10.0, 4.0))).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| { ui.spacing_mut().item_spacing.x = 6.0; right(ui); ui.min_rect().min.x }).inner;
    let mut l = r.shrink2(vec2(10.0, 4.0)); l.max.x = end - 8.0;
    ui.scope_builder(egui::UiBuilder::new().id_salt("bar-left").max_rect(l).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| { ui.set_clip_rect(l.expand2(vec2(4.0, 4.0))); ui.spacing_mut().item_spacing.x = 8.0; left(ui) });
    ui.expand_to_include_rect(r);
    ui.advance_cursor_after_rect(r);
}
/// Title and what is under it, one line each.
pub fn title(ui: &mut Ui, t: &str, sub: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let r = r.shrink2(vec2(4.0, 0.0));
    if sub.is_empty() { line(ui, r.translate(vec2(0.0, 9.0)), t, bold(20.0), TEXT) } else { line(ui, r.translate(vec2(0.0, 1.0)), t, bold(17.0), TEXT); line(ui, r.translate(vec2(0.0, 25.0)), sub, reg(12.0), DIM) }
}
pub fn empty(ui: &mut Ui, i: &str, head: &str, text: &str) {
    let r = ui.available_rect_before_wrap();
    let p = ui.painter();
    let c = egui::pos2(r.center().x, r.min.y + (r.height() * 0.38).max(70.0));
    p.text(c - vec2(0.0, 34.0), Align2::CENTER_CENTER, i, reg(48.0), DIM);
    p.text(c + vec2(0.0, 14.0), Align2::CENTER_CENTER, head, bold(17.0), TEXT);
    let g = p.layout(text.into(), reg(14.0), DIM, (r.width() - 40.0).min(480.0));
    p.galley(egui::pos2(c.x - g.size().x / 2.0, c.y + 34.0), g, DIM);
}
pub fn fit(area: Rect, aspect: f32) -> Rect {
    let h = area.height().min(area.width() / aspect);
    Rect::from_center_size(area.center(), vec2(h * aspect, h))
}
/// The part of a w x h picture that fills `r`.
pub fn cover_uv(w: usize, h: usize, r: Rect) -> Rect {
    let (a, b) = (w as f32 / h as f32, r.width() / r.height());
    let s = if a > b { vec2(b / a, 1.0) } else { vec2(1.0, a / b) };
    if (a / b - 1.0).abs() < 0.03 { UV } else { Rect::from_center_size(egui::pos2(0.5, 0.5), s) }
}
pub fn snap(r: Rect, ppp: f32) -> Rect { Rect::from_min_max((r.min * ppp).round() / ppp, (r.max * ppp).round() / ppp) }

pub fn local(ms: i64) -> Option<chrono::DateTime<chrono::Local>> { use chrono::TimeZone; chrono::Local.timestamp_millis_opt(ms).single() }
pub fn date_time(ms: i64) -> String { local(ms).map(|d| d.format("%-d %b %Y, %H:%M").to_string()).unwrap_or_default() }

/// A file's thumbnail filling `r`. False while it is being made.
pub fn thumb(p: &egui::Painter, r: Rect, e: &Entry, radius: f32) -> bool {
    let ppp = p.ctx().pixels_per_point();
    let r = snap(r, ppp);
    let (w, h) = ((r.width() * ppp).round() as usize, (r.height() * ppp).round() as usize);
    let path = e.path.clone();
    match tex::get(hash((&*e.path, e.modified, e.size)), hash((w, h)), move || crate::img::thumbnail(&path, w.max(h)).map(|p| p.cover(w, h))) {
        tex::Got::Ready(t) => {
            let uv = cover_uv(t.w, t.h, r);
            if radius > 0.0 { p.add(egui::epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(t.id, uv)); } else { p.image(t.id, r, uv, Color32::WHITE); }
            true
        }
        tex::Got::Wait => { p.rect_filled(r, radius, RAISED); false }
        tex::Got::Failed => { p.rect_filled(r, radius, RAISED); p.text(r.center(), Align2::CENTER_CENTER, if e.is_video() { ic::FILM_STRIP } else { ic::IMAGE_BROKEN }, reg((r.width() * 0.25).clamp(14.0, 40.0)), DIM); true }
    }
}
/// A person's round cover.
pub fn face(p: &egui::Painter, r: Rect, id: i64) {
    let ppp = p.ctx().pixels_per_point();
    let r = snap(r, ppp);
    let w = (r.width() * ppp).round() as usize;
    match tex::get(hash(("face", id)), w as u64, move || faces::cover(id).map(|c| c.cover(w, w).round())) {
        tex::Got::Ready(t) => { p.image(t.id, r, UV, Color32::WHITE); }
        _ => { p.circle_filled(r.center(), r.width() / 2.0, CONTAINER); p.text(r.center(), Align2::CENTER_CENTER, ic::USER, reg(r.width() * 0.4), DIM); }
    }
}

// ---- the photo grid all screens use ----------------------------------------------------------------------------------------------------------

pub struct Grid<'a> {
    pub id: egui::Id, pub n: usize, pub cols: usize, pub names: bool, /** one photo per row, whole */ pub large: bool,
    /// (title, first index) of each part; empty = no titles
    pub sections: &'a [(String, usize)],
    pub entry: &'a dyn Fn(usize) -> &'a Entry, /** drawn in the corner: a video's length */ pub corner: &'a dyn Fn(usize) -> String, /** top left */ pub badge: &'a dyn Fn(usize) -> String,
}
pub fn columns(width: f32, cell: f32) -> usize { (width / cell).round().max(1.0) as usize }
pub fn none(_: usize) -> String { String::new() }

impl Grid<'_> {
    /// Returns the photo or folder that was opened.
    pub fn show(self, app: &mut App, ui: &mut Ui, sel: &mut Option<Sel>, header: impl FnOnce(&mut App, &mut Ui)) -> Option<usize> {
        let mut opened = None;
        let view = ui.available_rect_before_wrap();
        let out = egui::ScrollArea::vertical().id_salt(self.id).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            header(app, ui);
            let (w, ppp) = (ui.available_width(), ui.ctx().pixels_per_point());
            let gap = 2.0;
            let cols = if self.large { 1 } else { self.cols.max(1) };
            let cell = (w - gap * (cols - 1) as f32) / cols as f32;
            let label = if self.names && !self.large { 24.0 } else { 0.0 };
            let ch = if self.large { view.height() * 0.85 } else { cell } + label;
            let head = if self.sections.is_empty() { 0.0 } else { 40.0 };
            let one = [(String::new(), 0)];
            let sections = if self.sections.is_empty() { &one[..] } else { self.sections };
            let ends: Vec<usize> = sections.iter().skip(1).map(|s| s.1).chain([self.n]).collect();
            let height: f32 = sections.iter().zip(&ends).map(|(s, e)| head + (e - s.1).div_ceil(cols) as f32 * (ch + gap)).sum();
            let (area, _) = ui.allocate_exact_size(vec2(w, height + 16.0), Sense::hover());
            let clip = ui.clip_rect();
            let mut y = area.min.y;
            let mut first = None;
            for ((name, from), to) in sections.iter().zip(&ends) {
                let rows = (to - from).div_ceil(cols);
                let bottom = y + head + rows as f32 * (ch + gap);
                if bottom >= clip.min.y && y <= clip.max.y {
                    first.get_or_insert(name.clone());
                    if head > 0.0 {
                        let h = Rect::from_min_size(egui::pos2(area.min.x, y), vec2(w, head));
                        ui.painter().text(h.left_center() + vec2(12.0, 2.0), Align2::LEFT_CENTER, name, bold(14.0), TEXT);
                        if let Some(s) = sel {
                            let all = (*from..*to).all(|i| s.contains(&(self.entry)(i).path));
                            let c = Rect::from_center_size(h.right_center() - vec2(24.0, 0.0), vec2(32.0, 32.0));
                            if ui.interact(c, self.id.with(("day", from)), Sense::click()).clicked() { for i in *from..*to { let p = (self.entry)(i).path.clone(); if all { s.remove(&p); } else { s.insert(p); } } }
                            mark(ui.painter(), c.center(), all);
                        }
                    }
                    let top = y + head;
                    let r0 = (((clip.min.y - top) / (ch + gap)).floor().max(0.0)) as usize;
                    let r1 = ((((clip.max.y - top) / (ch + gap)).ceil().max(0.0)) as usize).min(rows);
                    for i in from + r0 * cols..(from + r1 * cols).min(*to) {
                        let (row, col) = ((i - from) / cols, (i - from) % cols);
                        let c = snap(Rect::from_min_size(egui::pos2(area.min.x + col as f32 * (cell + gap), top + row as f32 * (ch + gap)), vec2(cell, ch)), ppp);
                        if self.cell(app, ui, c, label, i, sel) { opened = Some(i) }
                    }
                }
                y = bottom;
            }
            first
        });
        // while the scroll bar is dragged: which day is this?
        let (pos, down) = ui.input(|i| (i.pointer.press_origin(), i.pointer.primary_down()));
        if down && pos.is_some_and(|p| p.x > view.max.x - 14.0 && view.contains(p)) && let Some(n) = out.inner.filter(|n| !n.is_empty()) {
            let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("day")));
            let y = ui.input(|i| i.pointer.latest_pos()).map(|p| p.y).unwrap_or(view.center().y).clamp(view.min.y + 24.0, view.max.y - 24.0);
            let g = p.layout_no_wrap(n, bold(14.0), TEXT);
            let r = Rect::from_min_size(egui::pos2(view.max.x - 40.0 - g.size().x - 28.0, y - 18.0), g.size() + vec2(28.0, 18.0));
            p.rect_filled(r, 18.0, CONTAINER); p.galley(r.min + vec2(14.0, 9.0), g, TEXT);
        }
        opened
    }

    fn cell(&self, app: &mut App, ui: &mut Ui, c: Rect, label: f32, i: usize, sel: &mut Option<Sel>) -> bool {
        let e = (self.entry)(i);
        let re = ui.interact(c, self.id.with(i), Sense::click());
        let picked = sel.as_ref().is_some_and(|s| s.contains(&e.path));
        let mut r = c; r.max.y -= label;
        let p = ui.painter().with_clip_rect(c.intersect(ui.clip_rect()));
        if e.is_folder() || e.kind == Kind::Other {
            let f = r.shrink(4.0);
            p.rect_filled(f, 12.0, if picked { PICKED } else if re.hovered() { CONTAINER } else { SURFACE });
            p.text(f.center(), Align2::CENTER_CENTER, file_icon(e), reg((f.width() * 0.34).clamp(20.0, 64.0)), if e.is_folder() { PRIMARY } else { DIM });
        } else if self.large {
            let ppp = ui.ctx().pixels_per_point();
            if let Some((t, r)) = crate::viewer::fitted(e, r, ppp) { p.image(t.id, r, UV, Color32::WHITE); } else { p.rect_filled(r, 0.0, SURFACE); }
        } else {
            if picked { p.rect_filled(r, 0.0, PICKED); }
            thumb(&p, if picked { r.shrink((r.width() * 0.07).round()) } else { r }, e, if picked { 10.0 } else { 0.0 });
            if re.hovered() && sel.is_none() { p.rect_filled(r, 0.0, white(14)); }
        }
        if e.is_video() {
            let d = (self.corner)(i);
            let g = p.layout_no_wrap(if d.is_empty() { ic::PLAY.into() } else { format!("{d} {}", ic::PLAY) }, reg(12.0), Color32::WHITE);
            let b = Rect::from_min_size(r.max - g.size() - vec2(14.0, 9.0), g.size() + vec2(10.0, 4.0));
            p.rect_filled(b, 6.0, Color32::from_black_alpha(150)); p.galley(b.min + vec2(5.0, 2.0), g, Color32::WHITE);
        }
        let b = (self.badge)(i);
        if !b.is_empty() { let g = p.layout_no_wrap(b, bold(12.0), ON_PRIMARY); let b = Rect::from_min_size(r.max - vec2(g.size().x + 16.0, g.size().y + 9.0), g.size() + vec2(10.0, 4.0)); p.rect_filled(b, 6.0, PRIMARY); p.galley(b.min + vec2(5.0, 2.0), g, ON_PRIMARY); }
        if label > 0.0 { line_at(&p, Rect::from_min_max(egui::pos2(c.min.x + 6.0, r.max.y + 3.0), c.max - vec2(6.0, 0.0)), if e.path.starts_with(mount::top()) { "" } else { e.name() }, reg(12.0), if picked { PRIMARY } else { TEXT }, egui::Align::Center) }
        if sel.is_some() { mark(&p, r.min + vec2(18.0, 18.0), picked) }
        pick(app, ui, &re, e, sel)
    }
}

/// What a click, right-click or a long press on a file does. True = open it.
pub fn pick(app: &mut App, ui: &Ui, re: &Response, e: &Entry, sel: &mut Option<Sel>) -> bool {
    if re.is_pointer_button_down_on() && e.is_media() && app.preview.is_none() && !app.busy() {
        let (since, moved, now) = ui.input(|i| (i.pointer.press_start_time(), i.pointer.press_origin().zip(i.pointer.latest_pos()).map(|(a, b)| a.distance(b)).unwrap_or(0.0), i.time));
        if let Some(t) = since && ui.input(|i| i.pointer.primary_down()) && moved < 8.0 {
            if now - t > 0.38 { app.preview = Some(Preview { e: e.clone(), video: None }); repaint() } else { repaint_in(100) }
        }
    }
    let flip = |s: &mut Sel| { if !s.remove(&e.path) { s.insert(e.path.clone()); } };
    if re.secondary_clicked() || (re.clicked() && ui.input(|i| i.modifiers.command)) { flip(sel.get_or_insert_default()); if sel.as_ref().is_some_and(|s| s.is_empty()) { *sel = None } return false }
    if !re.clicked() || app.preview.is_some() { return false }          // releasing a held photo isn't a click
    match sel { Some(s) => { flip(s); if s.is_empty() { *sel = None } false } None => true }
}
pub fn mark(p: &egui::Painter, c: egui::Pos2, on: bool) {
    p.circle(c, 9.0, if on { PRIMARY } else { Color32::from_black_alpha(90) }, Stroke::new(1.5_f32, if on { PRIMARY } else { white(200) }));
    if on { p.text(c, Align2::CENTER_CENTER, ic::CHECK, bold(12.0), ON_PRIMARY); }
}
pub fn file_icon(e: &Entry) -> &'static str {
    match e.kind { Kind::Dir => ic::FOLDER, Kind::Archive => ic::FILE_ARCHIVE, Kind::Image => ic::IMAGE, Kind::Video => ic::FILM_STRIP, Kind::Other => match ext(&e.path).as_str() {
        "mp3" | "ogg" | "opus" | "wav" | "flac" | "m4a" | "aac" => ic::FILE_AUDIO, "txt" | "rpy" | "py" | "json" | "xml" | "md" | "log" | "ini" | "cfg" => ic::FILE_TEXT, "zip" | "rar" | "7z" | "tar" | "gz" | "rpi" | "rpa" => ic::FILE_ARCHIVE, _ => ic::FILE } }
}

/// Asks Windows for a folder; `f` runs with it later, on the UI thread's next frame.
pub fn choose_dir(title: &'static str, near: Option<String>, f: impl FnOnce(String) + Send + 'static) {
    spawn("choose-folder", move || {
        let mut d = rfd::FileDialog::new().set_title(title);
        if let Some(n) = near.filter(|n| std::path::Path::new(n).is_dir()) { d = d.set_directory(n) }
        if let Some(p) = d.pick_folder() { f(p.to_string_lossy().into_owned()); repaint() }
    });
}
pub fn mount_dialog() { choose_dir("Choose a folder to mount", mount::folders().pop().or_else(|| mount::recent().first().cloned()), |d| mount_folder(&d)) }
pub fn mount_folder(d: &str) { if mount::add(d) { faces::mounts_changed(false) } else { toast(format!("\"{}\" is already mounted", mount::label(d))) } }
pub fn unmount(d: &str) {
    nsfw::stop();
    let n = mount::label(d);
    mount::remove(d);
    faces::mounts_changed(true);
    toast(format!("Unmounted \"{n}\". Its files are untouched."));
}
/// Every photo under a folder, for a scan. Blocking.
pub fn photos_under(folder: &str) -> Vec<Entry> {
    if folder == mount::top() && let Some(v) = library::items() { return v.iter().filter(|i| i.e.kind == Kind::Image).map(|i| i.e.clone()).collect() }
    let mut v = vec![];
    fsx::explore(folder, false, |m| { v.extend(m.into_iter().filter(|e| e.kind == Kind::Image)); true });
    v
}
