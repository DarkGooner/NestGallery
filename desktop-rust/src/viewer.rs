//! One photo or video at a time, over the whole window.
use crate::base::*;
use crate::fsx::{Entry, Kind};
use crate::img::{self, Animation, Exif};
use crate::ui::*;
use crate::vlc::Player;
use crate::{nsfw, rpa, tex};
use egui::{pos2, vec2, Align2, Color32, Key, Modifiers, Pos2, Rect, RichText, Sense, Ui, Vec2};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// The whole picture as large as fits `area`: its texture and where it goes. None while it is being loaded.
pub fn fitted(e: &Entry, area: Rect, ppp: f32) -> Option<(tex::Shown, Rect)> {
    let (w, h) = ((area.width() * ppp).round() as usize, (area.height() * ppp).round() as usize);
    let (path, video) = (e.path.clone(), e.is_video());
    let load = move || if video { img::thumbnail(&path, 640) } else if rpa::ensure(&path) { img::decode_fit(&path, w, h) } else { None };
    match tex::get(hash(("view", &*e.path, e.modified)), hash((w, h)), load) { tex::Got::Ready(t) => { let r = place(&t, area, ppp); Some((t, r)) } _ => None }
}
/// Pixel for pixel when the texture was made for this area.
fn place(t: &tex::Shown, area: Rect, ppp: f32) -> Rect {
    let s = vec2(t.w as f32, t.h as f32) / ppp;
    let f = fit(area, t.w as f32 / t.h as f32);
    let s = if (f.width() - s.x).abs() < 1.5 && (f.height() - s.y).abs() < 1.5 { s } else { f.size() };
    let min = ((area.center() - s / 2.0) * ppp).round() / ppp;
    Rect::from_min_size(min, s)
}

const SPEEDS: [f32; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];
const SCALES: [(&str, &str); 7] = [("FIT", "Fit"), ("FILL", "Fill"), ("STRETCH", "Stretch"), ("R16_9", "16:9"), ("R4_3", "4:3"), ("R21_9", "21:9"), ("ORIGINAL", "100%")];

struct Video { p: Arc<Player>, e: Entry, starts: u64, since: Instant, resumed: Option<(i64, Instant)>, tracks: (Vec<(i32, String)>, Vec<(i32, String)>, i32, i32), looked: Instant, scrub: Option<i64> }
/// Frames of an animated picture, made one ahead on their own thread.
struct Moving { rx: mpsc::Receiver<(img::Pic, u64)>, next: Instant, at: Option<tex::Shown> }

pub struct Viewer {
    items: Vec<Entry>, at: usize, dir: i64, zoom: f32, off: Vec2, moved: Instant, chrome: bool, video: Option<Video>, moving: Option<Moving>, tried: Option<usize>,
    rate: f32, volume: f32, muted: bool, hud: Option<(String, Instant)>, error: Option<String>, hw: bool,
}

impl Viewer {
    pub fn new(items: Vec<Entry>, at: usize) -> Viewer {
        let p = prefs("player");
        Viewer { items, at, dir: 1, zoom: 1.0, off: Vec2::ZERO, moved: Instant::now(), chrome: true, video: None, moving: None, tried: None, rate: 1.0, volume: p.float("volume", 100.0).clamp(0.0, 200.0), muted: false, hud: None, error: None, hw: p.bool("hw", false) }
    }
    pub fn playing(&self) -> bool { self.video.as_ref().is_some_and(|v| v.p.playing()) }
    fn hud(&mut self, t: impl Into<String>) { self.hud = Some((t.into(), Instant::now() + Duration::from_millis(1100))) }

    fn goto(&mut self, i: usize) {
        if i == self.at || i >= self.items.len() { return }
        self.dir = if i > self.at { 1 } else { -1 };
        self.leave();
        self.at = i;
    }
    fn leave(&mut self) {
        self.video = None; self.moving = None; self.tried = None; self.error = None;
        tex::forget(self.big_key());
        (self.zoom, self.off) = (1.0, Vec2::ZERO);
    }
    fn big_key(&self) -> u64 { hash(("zoom", &*self.items[self.at].path)) }
    fn step(&mut self, d: i64) { let n = self.at as i64 + d; if n >= 0 { self.goto(n as usize) } }

    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        let e = self.items[self.at].clone();
        let re = ui.interact(area, egui::Id::new("viewer"), Sense::click_and_drag());
        if ui.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_down()) { self.moved = Instant::now() }
        let quiet = self.moved.elapsed();
        let playing = self.playing();
        let chrome = self.chrome && (quiet < Duration::from_millis(2800) || (e.is_video() && !playing)) ;
        if chrome { repaint_in(2900) }
        if !app.busy() { self.keys(app, ui, &e) }
        if self.at >= self.items.len() || self.items[self.at].path != e.path { repaint(); return }

        if e.is_video() { self.show_video(ui, area, &e, &re) } else { self.show_photo(ui, area, &e, &re) }

        // what sits on top of the picture
        if chrome {
            shade(ui, Rect::from_min_size(area.min, vec2(area.width(), 90.0)), true);
            let top = Rect::from_min_size(area.min, vec2(area.width(), 56.0));
            ui.scope_builder(egui::UiBuilder::new().id_salt("viewer-top").max_rect(top), |ui| {
                bar(ui, Color32::TRANSPARENT, |ui| {
                    back_button(ui);
                    let sub = self.video.as_ref().and_then(|v| v.p.track()).map(|t| format!("{}×{} · {}{}", t.w, t.h, t.codec, if t.fps > 0.0 { format!(" · {:.0} fps", t.fps) } else { String::new() })).unwrap_or_default();
                    title(ui, &format!("{} / {}  ·  {}", self.at + 1, thousands(self.items.len()), e.name()), &sub);
                }, |ui| {
                    if icon(ui, ic::INFO, "Details (I)", true) { app.ask(Dialog::Details { path: e.path.to_string(), facts: Default::default() }) }
                    if icon(ui, ic::SHARE_NETWORK, "Copy the file to the clipboard (Ctrl+C)", true) { copy_files(vec![e.path.to_string()]) }
                    if icon(ui, if app.full { ic::CORNERS_IN } else { ic::CORNERS_OUT }, "Full screen (F)", true) { app.full = !app.full }
                    if !rpa::is_virtual(&e.path) && icon(ui, ic::FOLDER_OPEN, "Show its folder", true) { let d = parent(&e.path).to_string(); app.full = false; app.act(move |a| a.open_folder(&d)) }
                });
            });
            for (on, d, i, x) in [(self.at > 0, -1, ic::CARET_LEFT, area.min.x + 36.0), (self.at + 1 < self.items.len(), 1, ic::CARET_RIGHT, area.max.x - 36.0)] {
                if on && round(ui, pos2(x, area.center().y), 22.0, i, if d < 0 { "Previous" } else { "Next" }) { self.step(d) }
            }
        } else if playing || app.full { if quiet > Duration::from_secs(3) { ui.ctx().set_cursor_icon(egui::CursorIcon::None) } }
        if let Some((t, until)) = &self.hud {
            if *until > Instant::now() {
                let g = ui.painter().layout_no_wrap(t.clone(), bold(16.0), Color32::WHITE);
                let r = Rect::from_center_size(pos2(area.center().x, area.min.y + area.height() * 0.18), g.size() + vec2(36.0, 20.0));
                ui.painter().rect_filled(r, 18.0, Color32::from_black_alpha(170)); ui.painter().galley(r.min + vec2(18.0, 10.0), g, Color32::WHITE);
                repaint_in(200);
            } else { self.hud = None }
        }
    }

    fn keys(&mut self, app: &mut App, ui: &Ui, e: &Entry) {
        let k = |m: Modifiers, k: Key| ui.ctx().input_mut(|i| i.consume_key(m, k));
        let none = Modifiers::NONE;
        let v = e.is_video();
        if v { if k(Modifiers::COMMAND, Key::ArrowLeft) || k(none, Key::J) { self.seek(-10) } if k(Modifiers::COMMAND, Key::ArrowRight) || k(none, Key::L) { self.seek(10) } }
        if k(none, Key::ArrowLeft) || k(none, Key::PageUp) { self.step(-1) }
        if k(none, Key::ArrowRight) || k(none, Key::PageDown) { self.step(1) }
        if k(none, Key::Home) { self.goto(0) }
        if k(none, Key::End) { self.goto(self.items.len() - 1) }
        if k(none, Key::F) { app.full = !app.full }
        if copy_pressed(ui) { copy_files(vec![e.path.to_string()]) }
        if k(none, Key::I) { app.ask(Dialog::Details { path: e.path.to_string(), facts: Default::default() }) }
        if v {
            if k(none, Key::Space) || k(none, Key::K) { self.play_pause() }
            if k(none, Key::ArrowUp) { self.louder(5.0) }
            if k(none, Key::ArrowDown) { self.louder(-5.0) }
            if k(none, Key::M) { self.mute() }
        } else {
            let c = ui.max_rect().center();
            if k(none, Key::Plus) || k(none, Key::Equals) { self.zoom_at(1.4, c, c) }
            if k(none, Key::Minus) { self.zoom_at(1.0 / 1.4, c, c) }
            if k(none, Key::Num0) { (self.zoom, self.off) = (1.0, Vec2::ZERO) }
            if k(none, Key::Space) { self.step(1) }
        }
    }

    // ---- photos

    /// Zooms so that what is under `p` stays there.
    fn zoom_at(&mut self, f: f32, p: Pos2, c: Pos2) {
        let z = (self.zoom * f).clamp(1.0, 20.0);
        self.off = (p - c) - ((p - c) - self.off) * (z / self.zoom);
        self.zoom = z;
        if z <= 1.001 { (self.zoom, self.off) = (1.0, Vec2::ZERO) }
    }
    fn show_photo(&mut self, ui: &mut Ui, area: Rect, e: &Entry, re: &egui::Response) {
        let (ppp, c) = (ui.ctx().pixels_per_point(), area.center());
        let wheel = ui.input(|i| if re.hovered() { i.smooth_scroll_delta.y } else { 0.0 });
        let pinch = ui.input(|i| i.zoom_delta());
        let p = ui.input(|i| i.pointer.hover_pos()).unwrap_or(c);
        if wheel != 0.0 { self.zoom_at((wheel / 260.0).exp(), p, c) } else if pinch != 1.0 { self.zoom_at(pinch, p, c) }
        if re.double_clicked() { if self.zoom > 1.0 { (self.zoom, self.off) = (1.0, Vec2::ZERO) } else { self.zoom_at(2.5, p, c) } }
        else if re.clicked() { self.chrome = !self.chrome || self.moved.elapsed() > Duration::from_millis(2800); }
        if re.dragged() { self.off += re.drag_delta() }

        let shown = match self.animation(e, area, ppp) { Some(t) => { let r = place(&t, area, ppp); Some((t, r)) } None => fitted(e, area, ppp) };
        let Some((t, r)) = shown else {
            if matches!(tex::get(hash(("view", &*e.path, e.modified)), hash(((area.width() * ppp).round() as usize, (area.height() * ppp).round() as usize)), || None), tex::Got::Failed) {
                ui.painter().text(c, Align2::CENTER_CENTER, "Can't open this photo", reg(16.0), DIM);
            } else { ui.put(Rect::from_center_size(c, vec2(32.0, 32.0)), egui::Spinner::new().size(28.0)); }
            return;
        };
        if self.zoom <= 1.0 {
            ui.painter().image(t.id, r, UV, Color32::WHITE);
            // the one after this is ready when it is asked for
            if self.moved.elapsed() < Duration::from_secs(20) && let Some(n) = self.items.get((self.at as i64 + self.dir).max(0) as usize).filter(|n| n.kind == Kind::Image && n.path != e.path) { fitted(n, area, ppp); }
            return;
        }
        let half = r.size() * self.zoom / 2.0;
        let most = (half - area.size() / 2.0).max(Vec2::ZERO);
        self.off = self.off.clamp(-most, most);
        let z = Rect::from_center_size(c + self.off, half * 2.0);
        // the original's own pixels, only while zoomed in
        let path = e.path.clone();
        let big = if self.moving.is_some() { None } else { match tex::get(self.big_key(), 1, move || img::decode_fit(&path, 6000, 6000)) { tex::Got::Ready(b) if b.w > t.w => Some(b), _ => None } };
        let id = big.map(|b| b.id).unwrap_or(t.id);
        ui.painter().image(id, z, UV, Color32::WHITE);
    }
    fn animation(&mut self, e: &Entry, area: Rect, ppp: f32) -> Option<tex::Shown> {
        if !matches!(ext(&e.path).as_str(), "gif" | "webp") { return None }
        if self.tried != Some(self.at) {
            self.tried = Some(self.at);
            let (tx, rx) = mpsc::sync_channel(1);
            let (p, w, h) = (e.path.clone(), (area.width() * ppp) as usize, (area.height() * ppp) as usize);
            spawn("animation", move || if rpa::ensure(&p) && let Some(mut a) = Animation::open(&p, w, h) { while let Some(f) = a.next() { if tx.send(f).is_err() { break } repaint() } });
            self.moving = Some(Moving { rx, next: Instant::now(), at: None });
        }
        let key = hash(("moving", self.at));
        let m = self.moving.as_mut()?;
        if Instant::now() >= m.next { match m.rx.try_recv() {
            Ok((p, ms)) => { m.at = Some(tex::put(key, p)); m.next = Instant::now() + Duration::from_millis(ms) }
            Err(mpsc::TryRecvError::Disconnected) if m.at.is_none() => { self.moving = None; return None }
            _ => {}
        } }
        if m.at.is_some() { repaint_in(m.next.saturating_duration_since(Instant::now()).as_millis().max(1) as u64); m.at = tex::current(key).or(m.at.take()) }
        m.at.clone()
    }

    // ---- videos

    fn open(&mut self, e: &Entry, at: Option<i64>) {
        self.video = None; self.error = None;
        if !rpa::ensure(&e.path) { self.error = Some("Couldn't extract this file".into()); return }
        let start = at.unwrap_or_else(|| prefs("player_resume").int(&resume_key(e), 0));
        // large enough for full screen; VLC scales down while decoding
        match Player::open(&e.path, (2560, 1440), self.hw, false, false, start, &[]) {
            Ok(p) => {
                let p = Arc::new(p);
                *lock(&tex::PLAYER) = Some(Arc::downgrade(&p));
                self.video = Some(Video { p, e: e.clone(), starts: 0, since: Instant::now(), resumed: (at.is_none() && start > 0).then(|| (start, Instant::now())), tracks: Default::default(), looked: Instant::now(), scrub: None });
            }
            Err(x) => self.error = Some(x),
        }
    }
    fn seek(&mut self, sec: i64) {
        let Some(v) = &self.video else { return };
        let to = (v.p.position() + sec * 1000).clamp(0, v.p.duration());
        if v.p.ended() { return }
        v.p.seek(to);
        self.hud(format!("{}{} s", if sec < 0 { "−" } else { "+" }, sec.abs()));
    }
    fn play_pause(&mut self) { if let Some(v) = &self.video { if v.p.playing() { v.p.pause() } else { v.p.play() } } self.moved = Instant::now() }
    fn louder(&mut self, d: f32) {
        self.volume = (self.volume + d).clamp(0.0, 200.0); self.muted = false;
        prefs("player").set("volume", self.volume);
        self.set_volume(); let v = self.volume; self.hud(format!("Volume {v:.0}%"));
    }
    fn mute(&mut self) { self.muted = !self.muted; self.set_volume(); let m = self.muted; self.hud(if m { "Muted" } else { "Sound on" }) }
    fn set_volume(&self) { if let Some(v) = &self.video { v.p.set_volume(if self.muted { 0 } else { self.volume as i32 }) } }

    fn show_video(&mut self, ui: &mut Ui, area: Rect, e: &Entry, re: &egui::Response) {
        if self.tried != Some(self.at) { self.tried = Some(self.at); self.open(e, None) }
        let c = area.center();
        let prefs = prefs("player");
        let looped = prefs.bool("loop", false);
        let scale = prefs.str("scale").unwrap_or("FIT".into());
        if let Some(v) = &mut self.video {
            if v.p.failed() && v.p.seq() == 0 {
                if v.p.hardware { let at = v.p.position(); self.hw = false; self.open(e, Some(at)); self.hud("Hardware decoding failed here · switched to software") } else { self.error = Some("VLC could not decode this file.".into()) }
            } else {
                if v.starts != v.p.starts() { v.starts = v.p.starts(); v.since = Instant::now() }
                // VLC takes volume and speed only once its outputs run
                if v.since.elapsed() < Duration::from_millis(1500) { v.p.set_volume(if self.muted { 0 } else { self.volume as i32 }); if self.rate != 1.0 { v.p.set_rate(self.rate) } }
                if v.p.ended() && looped { v.p.restart() }
                if v.looked.elapsed() > Duration::from_millis(700) { v.looked = Instant::now(); let (a, al) = v.p.audio_tracks(); let (s, sl) = v.p.subtitles(); v.tracks = (al, sl, a, s) }
            }
        }
        if let Some(x) = self.error.clone() {
            ui.painter().text(c - vec2(0.0, 40.0), Align2::CENTER_CENTER, "Can't play this video", bold(18.0), TEXT);
            ui.painter().text(c - vec2(0.0, 12.0), Align2::CENTER_CENTER, format!("{x}  {} · {} decoding", ext(&e.path).to_uppercase(), if self.hw { "hardware" } else { "software" }), reg(13.0), DIM);
            if ui.put(Rect::from_center_size(c + vec2(0.0, 30.0), vec2(240.0, 36.0)), outlined(if self.hw { "Try software decoding" } else { "Try hardware decoding" })).clicked() { self.hw = !self.hw; prefs.set("hw", self.hw); self.open(e, Some(0)) }
            return;
        }
        let Some(v) = &mut self.video else { return };
        let (tr, seq) = (v.p.track(), v.p.seq());
        if seq > 0 {
            let (a, h) = tr.as_ref().map(|t| (t.aspect, t.h as f32)).unwrap_or((1.777, 720.0));
            let r = match scale.as_str() {
                "STRETCH" => area, "FILL" => { let h = area.height().max(area.width() / a); Rect::from_center_size(c, vec2(h * a, h)) }
                "ORIGINAL" => { let h = h / ui.ctx().pixels_per_point(); Rect::from_center_size(c, vec2(h * a, h)) }
                "R16_9" => fit(area, 16.0 / 9.0), "R4_3" => fit(area, 4.0 / 3.0), "R21_9" => fit(area, 21.0 / 9.0), _ => fit(area, a) };
            ui.painter().image(egui::TextureId::User(tex::VIDEO), snap(r, ui.ctx().pixels_per_point()), UV, Color32::WHITE);
        } else { if let Some((t, r)) = fitted(e, area, ui.ctx().pixels_per_point()) { ui.painter().image(t.id, r, UV, Color32::from_gray(150)); } repaint_in(100) }

        let playing = v.p.playing();
        let wheel = ui.input(|i| if re.hovered() { i.smooth_scroll_delta.y } else { 0.0 });
        let (mut act_play, mut seek, mut reopen, mut vol) = (false, 0, false, None);
        if re.double_clicked() { let id = egui::Id::new("want-full"); ui.data_mut(|d| d.insert_temp(id, true)); act_play = true } else if re.clicked() { act_play = true }
        let chrome = self.chrome && (self.moved.elapsed() < Duration::from_millis(2800) || !playing);
        let (dur, pos) = (v.p.duration(), v.scrub.unwrap_or(v.p.position()));
        if chrome {
            shade(ui, Rect::from_min_max(pos2(area.min.x, area.max.y - 130.0), area.max), false);
            let ended = v.p.ended();
            if round(ui, c, 34.0, if ended { ic::ARROW_COUNTER_CLOCKWISE } else if playing { ic::PAUSE } else { ic::PLAY }, if ended { "Play again" } else if playing { "Pause (Space)" } else { "Play (Space)" }) { act_play = true }
            if round(ui, c - vec2(92.0, 0.0), 24.0, ic::REWIND, "Back 10 seconds (J)") { seek = -10 }
            if round(ui, c + vec2(92.0, 0.0), 24.0, ic::FAST_FORWARD, "Forward 10 seconds (L)") { seek = 10 }
            // position
            let y = area.max.y - 66.0;
            let p = ui.painter().clone();
            p.text(pos2(area.min.x + 20.0, y), Align2::LEFT_CENTER, hms(pos), reg(13.0), Color32::WHITE);
            p.text(pos2(area.max.x - 20.0, y), Align2::RIGHT_CENTER, format!("-{}", hms(dur - pos)), reg(13.0), Color32::WHITE);
            let t = Rect::from_min_max(pos2(area.min.x + 80.0, y - 12.0), pos2(area.max.x - 80.0, y + 12.0));
            let s = ui.interact(t, egui::Id::new("position"), Sense::click_and_drag());
            let k = if dur > 0 { pos as f32 / dur as f32 } else { 0.0 };
            let big = s.hovered() || s.dragged();
            let l = Rect::from_center_size(t.center(), vec2(t.width(), if big { 6.0 } else { 4.0 }));
            p.rect_filled(l, 3.0, white(80));
            p.rect_filled(Rect::from_min_max(l.min, pos2(l.min.x + l.width() * k, l.max.y)), 3.0, PRIMARY);
            p.circle_filled(pos2(l.min.x + l.width() * k, y), if big { 8.0 } else { 6.0 }, PRIMARY);
            if let Some(at) = s.hover_pos().or(s.interact_pointer_pos()) && dur > 0 {
                let ms = (((at.x - t.min.x) / t.width()).clamp(0.0, 1.0) as f64 * dur as f64) as i64;
                p.text(pos2(at.x.clamp(t.min.x, t.max.x), y - 24.0), Align2::CENTER_CENTER, hms(ms), bold(13.0), Color32::WHITE);
                if s.is_pointer_button_down_on() { if v.scrub.is_none_or(|x| (x - ms).abs() > dur / 400) { if v.p.ended() { v.p.restart() } v.p.seek(ms) } v.scrub = Some(ms); self.moved = Instant::now() }
            }
            if !s.is_pointer_button_down_on() { v.scrub = None }
            // everything else in one row
            let row = Rect::from_min_max(pos2(area.min.x + 12.0, area.max.y - 48.0), area.max - vec2(12.0, 8.0));
            ui.scope_builder(egui::UiBuilder::new().id_salt("controls").max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0; ui.spacing_mut().button_padding = vec2(8.0, 5.0);
                let quiet = self.muted || self.volume == 0.0;
                if icon(ui, if quiet { ic::SPEAKER_X } else { ic::SPEAKER_HIGH }, "Mute (M)", true) { vol = Some(None) }
                ui.spacing_mut().slider_width = 100.0;
                let mut x = if self.muted { 0.0 } else { self.volume };
                if ui.add(egui::Slider::new(&mut x, 0.0..=200.0).show_value(false).trailing_fill(true)).on_hover_text(format!("Volume {x:.0}% (↑ ↓)")).changed() { vol = Some(Some(x)) }
                let btn = |i: &str, t: &str, on: bool| egui::Button::new(RichText::new(format!("{i}  {t}")).size(13.0).color(if on { PRIMARY } else { Color32::WHITE })).fill(Color32::TRANSPARENT);
                egui::menu::menu_custom_button(ui, btn(ic::GAUGE, &format!("{}×", self.rate), self.rate != 1.0), |ui| for s in SPEEDS { if ui.radio(self.rate == s, format!("{s}×")).clicked() { self.rate = s; v.p.set_rate(s); ui.close_menu() } }).response.on_hover_text("Speed");
                let now = SCALES.iter().find(|s| s.0 == scale).unwrap_or(&SCALES[0]);
                egui::menu::menu_custom_button(ui, btn(ic::FRAME_CORNERS, now.1, now.0 != "FIT"), |ui| for s in SCALES { if ui.radio(s.0 == now.0, s.1).clicked() { prefs.set("scale", s.0); ui.close_menu() } }).response.on_hover_text("Picture");
                let (al, sl, a, s) = &v.tracks;
                if al.len() > 2 { egui::menu::menu_custom_button(ui, btn(ic::MUSIC_NOTES, "Audio", false), |ui| for (id, n) in al { if ui.radio(id == a, n).clicked() { v.p.set_audio(*id); ui.close_menu() } }); }
                if sl.len() > 1 { egui::menu::menu_custom_button(ui, btn(ic::CLOSED_CAPTIONING, "Subtitles", *s > 0), |ui| for (id, n) in sl { if ui.radio(id == s, n).clicked() { v.p.set_subtitle(*id); ui.close_menu() } }); }
                if ui.add(btn(ic::REPEAT, "Loop", looped)).on_hover_text("Loop this video").clicked() { prefs.set("loop", !looped) }
                if ui.add(btn(ic::CPU, if self.hw { "Hardware" } else { "Software" }, self.hw)).on_hover_text("Hardware decoding: faster for 4K / HEVC / AV1. Falls back to software by itself if a file fails. Software = most compatible.").clicked() { self.hw = !self.hw; prefs.set("hw", self.hw); reopen = true }
            });
            if playing { repaint_in(250) }
        }
        if let Some((ms, t)) = v.resumed {
            if t.elapsed() > Duration::from_secs(6) { v.resumed = None } else {
                let r = Rect::from_center_size(pos2(c.x, area.max.y - 160.0), vec2(270.0, 44.0));
                ui.painter().rect_filled(r, 22.0, Color32::from_black_alpha(190));
                ui.painter().text(r.left_center() + vec2(20.0, 0.0), Align2::LEFT_CENTER, format!("Resumed at {}", hms(ms)), reg(14.0), Color32::WHITE);
                if ui.put(Rect::from_min_max(r.min + vec2(150.0, 5.0), r.max - vec2(8.0, 5.0)), flat("Start over")).clicked() { v.p.seek(0); v.resumed = None }
                repaint_in(500);
            }
        }
        let here = v.p.position();
        if seek != 0 { self.seek(seek) }
        if act_play { self.play_pause() }
        if wheel.abs() > 0.5 { let id = egui::Id::new("wheel"); let t = ui.data_mut(|d| { let t = d.get_temp_mut_or(id, 0f32); *t += wheel; *t }); if t.abs() > 20.0 { ui.data_mut(|d| d.insert_temp(id, 0f32)); self.louder(5.0 * t.signum()) } }
        match vol { Some(None) => self.mute(), Some(Some(x)) => { self.volume = x; self.muted = false; prefs.set("volume", x); self.set_volume() } None => {} }
        if reopen { self.open(e, Some(here)) }
    }
}
impl Drop for Viewer { fn drop(&mut self) { tex::forget(self.big_key()); } }

fn resume_key(e: &Entry) -> String { format!("{}|{}", e.path, e.size) }
/// Where playing stopped is remembered, unless it was right at the beginning or the end.
impl Drop for Video {
    fn drop(&mut self) {
        let (pos, dur) = (self.p.position(), self.p.duration());
        if dur <= 0 { return }
        let k = resume_key(&self.e);
        prefs("player_resume").edit(|m| {
            m.shift_remove(&k);
            if self.p.ended() || pos < 10_000 || pos > dur - 15_000 { return }
            while m.len() >= 500 { let f = m.keys().next().cloned().unwrap(); m.shift_remove(&f); }
            m.insert(k, pos.into());
        });
    }
}

fn round(ui: &mut Ui, c: Pos2, r: f32, i: &str, tip: &str) -> bool {
    let re = ui.interact(Rect::from_center_size(c, Vec2::splat(r * 2.0)), egui::Id::new(("round", tip.split(' ').next(), c.x as i32)), Sense::click()).on_hover_text(tip);
    ui.painter().circle_filled(c, r, Color32::from_black_alpha(if re.hovered() { 190 } else { 120 }));
    ui.painter().text(c, Align2::CENTER_CENTER, i, reg(r * 0.95), Color32::WHITE);
    re.clicked()
}
fn shade(ui: &Ui, r: Rect, top: bool) {
    let mut m = egui::Mesh::default();
    let (a, b) = (Color32::from_black_alpha(if top { 170 } else { 0 }), Color32::from_black_alpha(if top { 0 } else { 190 }));
    for (p, c) in [(r.left_top(), a), (r.right_top(), a), (r.left_bottom(), b), (r.right_bottom(), b)] { m.colored_vertex(p, c) }
    m.add_triangle(0, 1, 2); m.add_triangle(2, 1, 3);
    ui.painter().add(m);
}

/// Everything the details window lists. Blocking.
pub fn details(path: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    let mut add = |k: &str, s: String| v.push((k.into(), s));
    add("Name", file_name(path).into());
    add("Path", rpa::origin(path).map(|(a, m)| format!("{a} › {m}")).unwrap_or(path.into()));
    if !rpa::ensure(path) { return v }
    let Ok(m) = std::fs::metadata(path) else { return v };
    add("Size", format!("{} ({} bytes)", bytes(m.len()), thousands(m.len() as usize)));
    if let Ok(t) = m.modified() { add("Modified", date_time(ms(t))) }
    if crate::fsx::kind_of(path) == Kind::Video {
        if let Some(i) = crate::vlc::info(path) {
            if i.w > 0 { add("Resolution", format!("{} × {}", i.w, i.h)) }
            if i.ms > 0 { add("Duration", hms(i.ms)); add("Bitrate", format!("{:.1} Mbps", m.len() as f64 * 8.0 / i.ms as f64 / 1000.0)) }
            if !i.codec.is_empty() { add("Type", i.codec) }
        }
        return v;
    }
    if let Some((w, h, _)) = img::dimensions(path) { add("Resolution", format!("{w} × {h} ({:.1} MP)", w as f64 * h as f64 / 1e6)) }
    add("Type", ext(path).to_uppercase());
    if let Some(x) = Exif::read(path) {
        use exif::Tag as T;
        if let Some(t) = x.taken() { add("Taken", date_time(t)) }
        let cam: Vec<String> = [T::Make, T::Model].into_iter().filter_map(|t| x.text(t)).collect();
        if !cam.is_empty() { add("Camera", cam.join(" ")) }
        if let Some(f) = x.real(T::FNumber, 0) { add("Aperture", format!("f/{f:.1}")) }
        if let Some(t) = x.real(T::ExposureTime, 0).filter(|t| *t > 0.0) { add("Exposure", if t <= 0.5 { format!("1/{:.0} s", 1.0 / t) } else { format!("{t:.1} s") }) }
        if let Some(i) = x.int(T::PhotographicSensitivity) { add("ISO", i.to_string()) }
        if let Some(f) = x.real(T::FocalLength, 0) { add("Focal length", format!("{f:.1} mm")) }
        if let Some(s) = x.text(T::Software) { add("Software", s) }
        let deg = |t, r, neg: &str| Some((x.real(t, 0)? + x.real(t, 1)? / 60.0 + x.real(t, 2).unwrap_or(0.0) / 3600.0) * if x.text(r).is_some_and(|s| s.starts_with(neg)) { -1.0 } else { 1.0 });
        if let (Some(a), Some(b)) = (deg(T::GPSLatitude, T::GPSLatitudeRef, "S"), deg(T::GPSLongitude, T::GPSLongitudeRef, "W")) { add("Location", format!("{a:.6}, {b:.6}")) }
    }
    if prefs("ui").bool("nsfw_enabled", false) && let Some(t) = nsfw::tags(path, nsfw::DEFAULT_THRESHOLD) { add("NSFW tags (≥ 45%)", t) }
    v
}
