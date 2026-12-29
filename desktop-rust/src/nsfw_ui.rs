//! NSFW results of a folder: the scan, the filter chips, and the panel with all filters.
use crate::base::*;
use crate::fsx::Entry;
use crate::nsfw::{self, Filter, Hits, Index, Status, DEFAULT_THRESHOLD, LABELS, N, PRESETS};
use crate::ui::*;
use egui::{vec2, Rect, RichText, Sense, Ui};
use std::collections::HashMap;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;

pub struct Page { pub folder: String, name: String, sel: Option<Sel>, panel: bool, open: Option<usize>, f: Filter, data: Load<Arc<(Vec<Entry>, HashMap<String, Hits>)>>, ix: Index, key: u64, shown: Vec<u32>, shown_key: u64 }

impl Page {
    pub fn new(folder: &str, name: &str) -> Page { Page { folder: folder.into(), name: name.into(), sel: None, panel: false, open: None, f: Filter::default(), data: Default::default(), ix: Index::default(), key: 0, shown: vec![], shown_key: 0 } }
    pub fn back(&mut self) -> bool { self.sel.take().is_some() || std::mem::take(&mut self.panel) }

    pub fn show(&mut self, app: &mut App, ui: &mut Ui) {
        let f = self.folder.clone();
        let status = nsfw::status();
        // while scanning, new results are shown every few seconds
        let rev = if nsfw::scanning() { now_ms() as u64 / 4000 + (1 << 40) } else { nsfw::REVISION.load(SeqCst) };
        let k = hash((rev, crate::library::REVISION.load(SeqCst), mount::REVISION.load(SeqCst)));
        self.data.get(k, move || Arc::new((photos_under(&f), nsfw::load(&f))));
        let Some(d) = self.data.value.clone() else { bar(ui, SURFACE, |ui| title(ui, &format!("NSFW in {}", self.name), ""), |_| ()); return };
        let k = hash((Arc::as_ptr(&d) as usize, self.f.threshold.to_bits()));
        if self.key != k { self.key = k; self.ix = Index::build(d.0.iter().map(|e| &*e.path), &d.1, self.f.threshold); self.shown_key = 0 }
        let fk = hash((self.f.hide_empty, &self.f.ranges, 1));
        if self.shown_key != fk { self.shown_key = fk; self.shown = self.ix.matching(&self.f) }
        let idle = !nsfw::scanning();
        let mut sel = self.sel.take();
        if sel.is_some() { let s = &self.shown; app.select_bar(ui, &mut sel, || s.iter().map(|i| d.0[*i as usize].path.clone()).collect(), |_, _, _| ()) } else {
            bar(ui, SURFACE, |ui| { back_button(ui); title(ui, &format!("NSFW in {}", self.name), &format!("{} / {} photos scanned", thousands(self.ix.scanned), thousands(d.0.len()))) }, |ui| {
                app.menu(ui, |app, ui| {
                    if item(ui, ic::CHECK_CIRCLE, "Select", !self.shown.is_empty()) { sel = Some(Sel::new()) }
                    if item(ui, ic::FUNNEL, "Filters", self.ix.scanned > 0) { self.panel = true }
                    if item(ui, ic::X, "Forget results for this folder", idle && self.ix.scanned > 0) {
                        let f = self.folder.clone();
                        app.ask(confirm("Forget NSFW results?", format!("The results for {} and its subfolders are deleted. Scan again to rebuild them.", self.name), "Forget", true, move |_| nsfw::forget(&f)));
                    }
                });
                if icon(ui, ic::ARROW_CLOCKWISE, "Scan new and changed photos", idle) { scan(&self.folder) }
            });
        }
        self.sel = sel;
        match &status {
            Status::Idle => {}
            Status::Scanning { folder, done, total, name, rate, eta: e } => {
                let t = if nsfw::paused() { "Paused".into() } else { let mut v = vec![]; if *rate > 0.05 { v.push(format!("{rate:.1} photos/s")) } if *e >= 0 { v.push(format!("{} left", eta(*e))) } if folder != &self.folder { v.push(format!("in {}", if folder == mount::top() { "all photos" } else { file_name(folder) })) } v.push(name.clone()); v.join(" · ") };
                crate::people::status_card(ui, if nsfw::paused() { "NSFW scan paused" } else { "Scanning for NSFW…" }, &if *total > 0 { format!("{} / {}", thousands(*done), thousands(*total)) } else { String::new() }, (*total > 0).then(|| *done as f32 / *total as f32), &t, Some(nsfw::paused()), nsfw::pause, nsfw::stop, true)
            }
            Status::Done(n) => crate::people::status_card(ui, "NSFW scan complete", "", Some(1.0), if *n == 0 { "Everything was already scanned" } else { "Done" }, None, nsfw::pause, nsfw::dismiss, true),
            Status::Failed(e) => crate::people::status_card(ui, "NSFW scan failed", "", Some(0.0), e, None, nsfw::pause, nsfw::dismiss, true),
        }
        if self.ix.scanned == 0 {
            if status != Status::Idle { return }
            empty(ui, ic::SHIELD_CHECK, "No photos scanned for NSFW yet", &format!("Detects faces and exposed or covered body parts in the {} photos of this folder and its subfolders, on this PC. Then filter by how many of each a photo has.", thousands(d.0.len())));
            let r = ui.available_rect_before_wrap();
            if ui.put(Rect::from_center_size(r.center_top() + vec2(0.0, (r.height() * 0.38).max(70.0) + 120.0), vec2(260.0, 38.0)), primary(&format!("Scan photos in {}", self.name))).clicked() { scan(&self.folder) }
            return;
        }
        let mut area = ui.available_rect_before_wrap();
        if self.panel {
            let side = Rect::from_min_max(egui::pos2(area.max.x - 340.0, area.min.y), area.max);
            area.max.x -= 340.0;
            ui.painter().rect_filled(side, 0.0, SURFACE);
            ui.scope_builder(egui::UiBuilder::new().id_salt("filters").max_rect(side.shrink2(vec2(16.0, 10.0))), |ui| self.filters(ui));
        }
        ui.scope_builder(egui::UiBuilder::new().id_salt("photos").max_rect(area), |ui| {
            self.chips(ui);
            if self.shown.is_empty() { return empty(ui, ic::FUNNEL, "No photos match these filters", "Loosen a filter or clear them all.") }
            let (s, names) = (&self.shown, app.o.names);
            let open = Grid { id: egui::Id::new("nsfw"), n: s.len(), cols: columns(ui.available_width(), 160.0), names, large: false, sections: &[], entry: &|i| &d.0[s[i] as usize], corner: &none, badge: &none }.show(app, ui, &mut self.sel, |_, _| ());
            if let Some(i) = open { app.view(s.iter().map(|i| d.0[*i as usize].clone()).collect(), i) }
        });
    }

    fn chips(&mut self, ui: &mut Ui) {
        let n = self.f.count(&self.ix);
        egui::Frame::NONE.inner_margin(egui::Margin { left: 14, right: 14, top: 10, bottom: 8 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0); ui.spacing_mut().button_padding = vec2(10.0, 5.0);
            ui.horizontal_wrapped(|ui| {
                if chip(ui, &format!("{}  Filters{}", ic::SLIDERS_HORIZONTAL, if n > 0 { format!(" ({n})") } else { String::new() }), n > 0 || self.panel).clicked() { self.panel = !self.panel }
                if chip(ui, "Something detected", self.f.hide_empty).clicked() { self.f.hide_empty = !self.f.hide_empty }
                if self.f.changed() && chip(ui, &format!("≥ {:.0}%  {}", self.f.threshold * 100.0, ic::X), true).clicked() { self.f.threshold = DEFAULT_THRESHOLD }
                let a = self.f.active(&self.ix);
                for (i, lo, hi) in &a { if chip(ui, &format!("{}: {}  {}", nsfw::full_name(LABELS[*i]), nsfw::range_text(*lo, *hi, self.ix.max[*i]), ic::X), true).clicked() { self.f.ranges.remove(i); } }
                if a.is_empty() {
                    let mut v: Vec<usize> = (0..N).filter(|i| self.ix.with[*i] > 0 && nsfw::group(LABELS[*i]) == "Exposed").collect();
                    v.sort_by_key(|i| std::cmp::Reverse(self.ix.with[*i]));
                    for i in v.into_iter().take(4) { if chip(ui, &nsfw::full_name(LABELS[i]), false).clicked() { self.f.ranges.insert(i, (1, nsfw::NO_MAX)); } }
                }
                if n > 0 && ui.add(flat("Clear all")).clicked() { self.f = Filter::default() }
            });
            dim(ui, if n == 0 || (n == 1 && self.f.changed()) { format!("{} scanned photos", thousands(self.ix.scanned)) } else { format!("{} of {} photos match", thousands(self.shown.len()), thousands(self.ix.scanned)) });
        });
    }

    fn filters(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        ui.horizontal(|ui| {
            heading(ui, "Filters");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if icon(ui, ic::X, "Close", true) { self.panel = false } if ui.add_enabled(self.f.count(&self.ix) > 0, flat("Reset")).clicked() { self.f = Filter::default() } });
        });
        egui::ScrollArea::vertical().id_salt("filter-list").auto_shrink(false).show(ui, |ui| {
            ui.set_width(300.0);
            ui.checkbox(&mut self.f.hide_empty, "Hide photos with nothing detected");
            dim(ui, format!("{} {} no detections at this confidence", plural(self.ix.empty, "photo"), if self.ix.empty == 1 { "has" } else { "have" }));
            let head = |ui: &mut Ui, t: &str| { ui.add_space(8.0); ui.label(RichText::new(t).color(PRIMARY).font(bold(14.0))); };
            head(ui, "Detection confidence");
            ui.spacing_mut().button_padding = vec2(10.0, 5.0);
            ui.horizontal(|ui| for p in PRESETS { if chip(ui, &format!("{:.0}%", p * 100.0), (self.f.threshold - p).abs() < 0.001).clicked() { self.f.threshold = p } });
            dim(ui, "How sure the detector must be for a region to count. 45% is the default; lower finds more but also more mistakes. No rescan needed.");
            let facets = self.ix.facets(&self.f);
            let mut any = false;
            for g in ["Faces", "Exposed", "Covered"] {
                let v: Vec<usize> = (0..N).filter(|i| nsfw::group(LABELS[*i]) == g && self.ix.max[*i] > 0).collect();
                if v.is_empty() { continue }
                any = true;
                head(ui, g);
                for i in v {
                    let max = self.ix.max[i];
                    let (lo, hi) = self.f.range(i, max);
                    let on = lo > 0 || hi < max;
                    let (r, re) = ui.allocate_exact_size(vec2(300.0, 40.0), Sense::click());
                    if re.hovered() { ui.painter().rect_filled(r, 8.0, RAISED); }
                    line(ui, Rect::from_min_size(r.min + vec2(6.0, 3.0), vec2(190.0, 20.0)), &nsfw::short_name(LABELS[i]), reg(14.0), if on { PRIMARY } else { TEXT });
                    line(ui, Rect::from_min_size(r.min + vec2(6.0, 21.0), vec2(190.0, 18.0)), &format!("In {}", plural(self.ix.with[i], "photo")), reg(12.0), DIM);
                    line_at(ui.painter(), Rect::from_min_size(r.min + vec2(196.0, 11.0), vec2(98.0, 20.0)), &nsfw::range_text(lo, hi, max), bold(13.0), if on { PRIMARY } else { DIM }, egui::Align::Max);
                    if re.clicked() { self.open = if self.open == Some(i) { None } else { Some(i) } }
                    if self.open != Some(i) { continue }
                    let count = |a: u16, b: u16| facets[i][a as usize..=(b as usize).min(max as usize)].iter().sum::<usize>();
                    ui.horizontal_wrapped(|ui| {
                        let mut opts = vec![("Any".to_string(), 0, max), ("None".into(), 0, 0)];
                        for k in 1..=max.min(3) { opts.push((format!("{k}+"), k, max)) }
                        for (t, a, b) in opts { if chip(ui, &format!("{t}  {}", thousands(count(a, b))), (lo, hi) == (a, b)).clicked() { self.f.set(i, a, b, max) } }
                    });
                    if max > 1 { ui.horizontal(|ui| {
                        let (mut a, mut b) = (lo, hi);
                        dim(ui, "From"); ui.add(egui::DragValue::new(&mut a).range(0..=hi).speed(0.05));
                        dim(ui, "to"); ui.add(egui::DragValue::new(&mut b).range(lo..=max).speed(0.05));
                        dim(ui, format!("{} · {}", nsfw::range_text(lo, hi, max), plural(count(lo, hi), "photo")));
                        if (a, b) != (lo, hi) { self.f.set(i, a, b, max) }
                    }); }
                }
            }
            if !any { dim(ui, "Nothing detected at this confidence.") }
        });
    }
}
fn scan(folder: &str) { let f = folder.to_string(); spawn("collect", move || { let v = photos_under(&f).into_iter().map(|e| e.path.to_string()).collect(); nsfw::scan(v, f) }) }
