//! Search tab: instant search over every DXF/DWG on the computer (see `index`), with part
//! previews in every view (see `thumbs`). Clicking a file opens it in the viewer. The same view,
//! in `Mode::Picker`, is the file list of Nestor's "Add parts" picker (see `picker`).

use crate::index::{self, Entry, Kind, Root, Scan};
use crate::theme::*;
use crate::fileops::FileAct;
use crate::thumbs::{self, Thumb, Thumbs};
use crate::paths::data_dir;
use eframe::egui::{
    self, Align2, Color32, FontId, Key, Pos2, Rect, RichText, Sense, Stroke, Vec2,
    text::{LayoutJob, TextFormat, TextWrapping},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// Who the search is for: DXF Viewer's own Search tab, or a Nestor app's "Add parts" picker
/// (more file types, tick boxes and quantities, its own saved view settings).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Viewer,
    Picker,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum ViewMode {
    Details,
    Tiles,
    Medium,
    Large,
}
impl ViewMode {
    const ALL: [ViewMode; 4] = [ViewMode::Details, ViewMode::Tiles, ViewMode::Medium, ViewMode::Large];
    fn label(self) -> &'static str {
        match self {
            ViewMode::Details => "Details",
            ViewMode::Tiles => "Tiles",
            ViewMode::Medium => "Medium",
            ViewMode::Large => "Large",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.label().eq_ignore_ascii_case(s))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Sort {
    Best,
    Name,
    Modified,
    Size,
    Folder,
}
impl Sort {
    fn label(self) -> &'static str {
        match self {
            Sort::Best => "Best match",
            Sort::Name => "Name",
            Sort::Modified => "Date modified",
            Sort::Size => "Size",
            Sort::Folder => "Folder",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Prefs {
    view: ViewMode,
    sort: Sort,
    /// Reverse the natural order of `sort`.
    reverse: bool,
    dxf: bool,
    dwg: bool,
    /// STEP models and cutting programs (picker only).
    step: bool,
    prog: bool,
    preview_pane: bool,
    /// Show saved remnants (Documents\Nestor\Remnants). Off by default: they are leftover plate,
    /// not parts, but someone tracing a part from a remnant can turn them on.
    remnants: bool,
    /// Show files in temp folders (other apps' scratch copies). Off by default.
    temp: bool,
    /// Drive/folder chip selected (None = all locations).
    location: Option<String>,
    roots: Vec<Root>,
}
impl Default for Prefs {
    fn default() -> Self {
        Prefs { view: ViewMode::Tiles, sort: Sort::Best, reverse: false, dxf: true, dwg: true, step: true, prog: true, preview_pane: true, remnants: false, temp: false, location: None, roots: vec![] }
    }
}
impl Prefs {
    fn file(mode: Mode) -> PathBuf {
        data_dir().join(if mode == Mode::Picker { "picker.json" } else { "search.json" })
    }
    fn load(mode: Mode) -> Self {
        std::fs::read(Self::file(mode)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self, mode: Mode) {
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(Self::file(mode), b);
        }
    }
}

struct Item {
    path: String,
    lower: String,
    /// Byte offset of the file name in `lower`.
    name_at: usize,
    size: u64,
    mtime: i64,
    dwg: bool,
    kind: Kind,
    place: Place,
}

/// Folders hidden unless asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Normal,
    Remnant,
    Temp,
}

/// Where a (lower-case) path lives: a Nestor remnant, a temp/recycle folder, or anywhere else.
fn place_of(lower: &str) -> Place {
    let p = lower.replace('/', "\\");
    if p.contains("\\nestor\\remnants\\") {
        return Place::Remnant;
    }
    static TMP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let tmp = TMP.get_or_init(|| {
        let t = std::env::temp_dir().display().to_string().to_lowercase().replace('/', "\\");
        t.trim_end_matches('\\').to_string()
    });
    if p.contains("\\appdata\\local\\temp\\")
        || p.contains("\\$recycle.bin\\")
        || p.contains("\\windows\\temp\\")
        || (tmp.len() > 3 && p.starts_with(tmp.as_str()) && p[tmp.len()..].starts_with('\\'))
    {
        return Place::Temp;
    }
    Place::Normal
}

impl Item {
    fn new(e: Entry) -> Self {
        let lower = e.path.to_lowercase();
        let name_at = lower.rfind(['\\', '/']).map(|i| i + 1).unwrap_or(0);
        let kind = index::kind_of(&lower).unwrap_or(Kind::Dxf);
        let place = place_of(&lower);
        Item { path: e.path, lower, name_at, size: e.size, mtime: e.mtime, dwg: kind == Kind::Dwg, kind, place }
    }
    fn name(&self) -> &str {
        index::file_name(&self.path)
    }
    fn stem(&self) -> &str {
        let n = self.name();
        n.rsplit_once('.').map(|(s, _)| s).filter(|s| !s.is_empty()).unwrap_or(n)
    }
    /// Can be measured (and previewed as a drawing).
    fn drawing(&self) -> bool {
        matches!(self.kind, Kind::Dxf | Kind::Dwg)
    }
    fn folder(&self) -> &str {
        index::parent(&self.path)
    }
}

pub struct Search {
    mode: Mode,
    prefs: Prefs,
    saved_prefs: Prefs,
    items: Vec<Item>,
    results: Vec<u32>,
    query: String,
    dirty: bool,
    scan: Option<Arc<Scan>>,
    live_found: u64,
    scanned_at: i64,
    scan_ms: u64,
    folders: u64,
    files: u64,
    thumbs: Thumbs,
    hovered: Option<u32>,
    /// Clicked drawing (by path, so it survives rescans); shown in the preview pane.
    selected: Option<String>,
    /// Last frame's scroll offset and visible height of the results, for keyboard scrolling.
    last_scroll: f32,
    last_view_h: f32,
    focus: bool,
    scroll_top: bool,
    toast: Option<(String, Instant)>,
    /// Files of the kinds this mode shows (for the status line).
    shown: usize,
    /// Picker: ticked files and their quantities, in the order they were ticked.
    pub(crate) ticked: Vec<(String, u32)>,
    /// Picker: "Measure" was clicked for this file.
    pub(crate) measure_request: Option<String>,
}

impl Search {
    /// scan_now: refresh the index right away (skipped when the app was opened on a file, so a
    /// double-click opens the drawing without competing with a disk scan).
    pub fn new(ctx: &egui::Context, scan_now: bool) -> Self {
        Self::build(ctx, scan_now, Mode::Viewer)
    }

    /// The file list of the "Add parts" picker (shares the index and previews with DXF Viewer).
    pub fn picker(ctx: &egui::Context) -> Self {
        let mut s = Self::build(ctx, false, Mode::Picker);
        s.refresh_if_older(ctx, 120);
        s
    }

    fn build(ctx: &egui::Context, scan_now: bool, mode: Mode) -> Self {
        let mut prefs = Prefs::load(mode);
        prefs.roots = index::merge_roots(&prefs.roots);
        if let Some(l) = &prefs.location
            && !prefs.roots.iter().any(|r| r.enabled && &r.path == l)
        {
            prefs.location = None;
        }
        let saved = index::load().unwrap_or_default();
        let items: Vec<Item> = saved.entries.iter().map(|(p, s, m)| Item::new(Entry { path: p.clone(), size: *s, mtime: *m })).collect();
        let mut s = Search {
            mode,
            saved_prefs: prefs.clone(),
            prefs,
            items,
            results: vec![],
            query: String::new(),
            dirty: true,
            scan: None,
            live_found: 0,
            scanned_at: saved.scanned_at,
            scan_ms: saved.scan_ms,
            folders: saved.folders,
            files: saved.files,
            thumbs: Thumbs::new(ctx),
            hovered: None,
            selected: None,
            last_scroll: 0.0,
            last_view_h: 0.0,
            focus: true,
            scroll_top: false,
            toast: None,
            shown: 0,
            ticked: vec![],
            measure_request: None,
        };
        // The saved index shows instantly; a background rescan refreshes it.
        if scan_now {
            s.rescan(ctx);
        }
        s
    }

    pub fn focus(&mut self) {
        self.focus = true;
    }

    pub fn set_query(&mut self, q: &str) {
        self.query = q.to_string();
        self.dirty = true;
    }

    /// QA screenshots only: shows a view without saving it as the user's choice.
    pub fn set_view(&mut self, v: ViewMode) {
        self.prefs.view = v;
        self.saved_prefs.view = v;
    }

    /// QA screenshots: show the top result in the preview pane.
    pub fn qa_preview_first(&mut self) {
        self.selected = self.results.first().map(|&i| self.items[i as usize].path.clone());
    }

    /// QA screenshots (picker): tick the first `n` results, the first one twice over.
    pub fn qa_tick_first(&mut self, n: usize) {
        if self.dirty {
            self.refilter();
            self.dirty = false;
        }
        self.ticked = self.results.iter().take(n).enumerate().map(|(k, &i)| (self.items[i as usize].path.clone(), if k == 0 { 3 } else { 1 })).collect();
        self.selected = self.ticked.first().map(|t| t.0.clone());
    }

    /// Starts a background rescan unless one is running.
    pub fn rescan(&mut self, ctx: &egui::Context) {
        if self.scan.is_some() {
            return;
        }
        let roots: Vec<String> = self.prefs.roots.iter().filter(|r| r.enabled).map(|r| r.path.clone()).collect();
        if roots.is_empty() {
            return;
        }
        let ctx2 = ctx.clone();
        self.live_found = 0;
        self.scan = Some(index::start(roots, vec![data_dir()], move || ctx2.request_repaint()));
    }

    /// Rescans if the index is older than `secs`.
    pub fn refresh_if_older(&mut self, ctx: &egui::Context, secs: i64) {
        if index::now_secs() - self.scanned_at > secs {
            self.rescan(ctx);
        }
    }

    fn poll_scan(&mut self) {
        let Some(scan) = self.scan.clone() else { return };
        if scan.done.load(Ordering::Acquire) {
            self.scan = None;
            if scan.cancel.load(Ordering::Relaxed) {
                return;
            }
            let mut found = std::mem::take(&mut *scan.found.lock().unwrap());
            found.sort_by(|a, b| a.path.cmp(&b.path));
            found.dedup_by(|a, b| a.path.eq_ignore_ascii_case(&b.path));
            self.scanned_at = index::now_secs();
            self.scan_ms = scan.elapsed_ms.load(Ordering::Relaxed);
            self.folders = scan.folders.load(Ordering::Relaxed);
            self.files = scan.files.load(Ordering::Relaxed);
            let saved = index::Saved {
                scanned_at: self.scanned_at,
                scan_ms: self.scan_ms,
                folders: self.folders,
                files: self.files,
                roots: scan.roots.clone(),
                entries: found.iter().map(|e| (e.path.clone(), e.size, e.mtime)).collect(),
            };
            let keys: Vec<(String, u64, i64)> = saved.entries.clone();
            std::thread::spawn(move || {
                index::save(&saved);
                thumbs::prune(&keys);
            });
            self.items = found.into_iter().map(Item::new).collect();
            self.dirty = true;
        } else if self.items.is_empty() || self.live_found > 0 {
            // First run (no saved index yet): show files as they are found.
            let n = scan.found_count.load(Ordering::Relaxed);
            if n != self.live_found {
                self.live_found = n;
                self.items = scan.found.lock().unwrap().iter().cloned().map(Item::new).collect();
                self.dirty = true;
            }
        }
    }

    fn refilter(&mut self) {
        let terms: Vec<String> = self.query.to_lowercase().split_whitespace().map(|t| t.replace('/', "\\")).collect();
        let loc = self.prefs.location.as_ref().map(|l| l.to_lowercase());
        let mut hits: Vec<(u32, i32)> = vec![];
        let picker = self.mode == Mode::Picker;
        let (remnants, temp) = (self.prefs.remnants, self.prefs.temp);
        let place_ok = |it: &Item| match it.place {
            Place::Normal => true,
            Place::Remnant => remnants,
            Place::Temp => temp,
        };
        self.shown = self.items.iter().filter(|it| (picker || it.drawing()) && place_ok(it)).count();
        for (i, it) in self.items.iter().enumerate() {
            let want = match it.kind {
                Kind::Dxf => self.prefs.dxf,
                Kind::Dwg => self.prefs.dwg,
                Kind::Step => picker && self.prefs.step,
                Kind::Program => picker && self.prefs.prog,
            };
            if !want || !place_ok(it) {
                continue;
            }
            if let Some(l) = &loc
                && !it.lower.starts_with(l.as_str())
            {
                continue;
            }
            let name = &it.lower[it.name_at..];
            let mut score = 0;
            let mut ok = true;
            for t in &terms {
                if let Some(at) = name.find(t.as_str()) {
                    score += if at == 0 { 3 } else { 2 };
                } else if !it.lower.contains(t.as_str()) {
                    ok = false;
                    break;
                }
            }
            if ok {
                hits.push((i as u32, score));
            }
        }
        let items = &self.items;
        let by_time = |a: &u32, b: &u32| items[*b as usize].mtime.cmp(&items[*a as usize].mtime);
        let by_name = |a: &u32, b: &u32| items[*a as usize].lower[items[*a as usize].name_at..].cmp(&items[*b as usize].lower[items[*b as usize].name_at..]);
        match self.prefs.sort {
            Sort::Best if terms.is_empty() => hits.sort_by(|a, b| by_time(&a.0, &b.0)),
            Sort::Best => hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| by_time(&a.0, &b.0))),
            Sort::Name => hits.sort_by(|a, b| by_name(&a.0, &b.0)),
            Sort::Modified => hits.sort_by(|a, b| by_time(&a.0, &b.0)),
            Sort::Size => hits.sort_by(|a, b| items[b.0 as usize].size.cmp(&items[a.0 as usize].size)),
            Sort::Folder => hits.sort_by(|a, b| {
                let (x, y) = (&items[a.0 as usize], &items[b.0 as usize]);
                x.lower[..x.name_at].cmp(&y.lower[..y.name_at]).then_with(|| by_name(&a.0, &b.0))
            }),
        }
        if self.prefs.reverse {
            hits.reverse();
        }
        self.results = hits.into_iter().map(|h| h.0).collect();
        // Keep the selection only while it is still in the results.
        if let Some(s) = &self.selected
            && !self.results.iter().any(|&i| &self.items[i as usize].path == s)
        {
            self.selected = None;
        }
    }

    /// Draws the tab. Returns a file to open in the viewer.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let ctx = ui.ctx().clone();
        self.poll_scan();
        self.thumbs.begin_frame(&ctx);
        if self.dirty {
            self.refilter();
            self.dirty = false;
        }
        let mut open = None;
        self.toolbar(ui, &mut open);
        if self.mode == Mode::Viewer {
            self.status(ui);
        }
        if self.prefs.preview_pane {
            egui::Panel::right("search-preview")
                .default_size(330.0)
                .size_range(240.0..=560.0)
                .resizable(true)
                .frame(egui::Frame::new().fill(PANEL()).inner_margin(12))
                .show(ui, |ui| self.preview_pane(ui, &mut open));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(CANVAS()).inner_margin(egui::Margin { left: 10, right: 4, top: 6, bottom: 0 }))
            .show(ui, |ui| self.results_ui(ui, &mut open));
        if self.prefs != self.saved_prefs {
            self.prefs.save(self.mode);
            self.saved_prefs = self.prefs.clone();
        }
        open
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, open: &mut Option<PathBuf>) {
        egui::Panel::top("search-bar").frame(egui::Frame::new().fill(PANEL()).inner_margin(egui::Margin::symmetric(12, 10))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let te = egui::TextEdit::singleline(&mut self.query)
                    .id_salt("search-query")
                    .hint_text(if self.mode == Mode::Picker {
                        "Search parts: part number, name or folder"
                    } else {
                        "Search DXF and DWG files: part number, name or folder"
                    })
                    .desired_width((ui.available_width() - 260.0).clamp(240.0, 640.0))
                    .font(FontId::proportional(16.0))
                    .margin(Vec2::new(10.0, 7.0));
                let r = ui.add(te);
                if self.focus {
                    r.request_focus();
                    self.focus = false;
                }
                if r.changed() {
                    self.dirty = true;
                    self.scroll_top = true;
                }
                if r.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) && !self.query.is_empty() {
                    self.query.clear();
                    self.dirty = true;
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    let first = self.results.first().map(|&i| self.items[i as usize].path.clone());
                    if let Some(p) = self.selected.clone().or(first) {
                        *open = Some(PathBuf::from(p));
                    }
                }
                if !self.query.is_empty() && ui.button("Clear").clicked() {
                    self.query.clear();
                    self.dirty = true;
                    self.focus = true;
                }
                let n = self.results.len();
                let what = if self.mode == Mode::Picker { "file" } else { "drawing" };
                ui.label(RichText::new(format!("{} {what}{}", thousands(n as u64), if n == 1 { "" } else { "s" })).color(TEXT_DIM()));
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let enabled: Vec<Root> = self.prefs.roots.iter().filter(|r| r.enabled).cloned().collect();
                if chip(ui, "All locations", self.prefs.location.is_none()).clicked() {
                    self.prefs.location = None;
                    self.dirty = true;
                }
                for r in &enabled {
                    let on = self.prefs.location.as_deref() == Some(r.path.as_str());
                    if chip(ui, &r.label, on).clicked() {
                        self.prefs.location = if on { None } else { Some(r.path.clone()) };
                        self.dirty = true;
                    }
                }
                ui.add_space(8.0);
                if self.type_chips(ui) {
                    self.dirty = true;
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Sort").color(TEXT_DIM()));
                let before = (self.prefs.sort, self.prefs.reverse);
                egui::ComboBox::from_id_salt("search-sort").width(120.0).selected_text(self.prefs.sort.label()).show_ui(ui, |ui| {
                    for s in [Sort::Best, Sort::Name, Sort::Modified, Sort::Size, Sort::Folder] {
                        ui.selectable_value(&mut self.prefs.sort, s, s.label());
                    }
                });
                if chip(ui, "Reverse", self.prefs.reverse).on_hover_text("Reverse the sort order").clicked() {
                    self.prefs.reverse = !self.prefs.reverse;
                }
                if before != (self.prefs.sort, self.prefs.reverse) {
                    self.dirty = true;
                }
                ui.add_space(8.0);
                ui.label(RichText::new("View").color(TEXT_DIM()));
                for v in ViewMode::ALL {
                    if chip(ui, v.label(), self.prefs.view == v).clicked() {
                        self.prefs.view = v;
                    }
                }
                ui.add_space(8.0);
                if chip(ui, "Preview pane", self.prefs.preview_pane).clicked() {
                    self.prefs.preview_pane = !self.prefs.preview_pane;
                }
            });
        });
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("search-status").exact_size(34.0).frame(egui::Frame::new().fill(PANEL_DARK()).inner_margin(egui::Margin::symmetric(10, 4))).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                self.scan_status(ui, false);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.locations_menu(ui);
                    self.toast_label(ui);
                });
            });
        });
    }

    /// Type chips (DXF, DWG, and in the picker STEP and programs). At least one stays on.
    /// Returns true when the filter changed.
    fn type_chips(&mut self, ui: &mut egui::Ui) -> bool {
        let picker = self.mode == Mode::Picker;
        if picker {
            ui.label(RichText::new("Type").color(TEXT_DIM()));
        }
        let mut changed = false;
        let p = &mut self.prefs;
        let mut flags: Vec<(&str, &mut bool, &str)> = vec![("DXF", &mut p.dxf, "DXF drawings"), ("DWG", &mut p.dwg, "DWG drawings")];
        if picker {
            flags.push(("STEP", &mut p.step, "STEP models (.step, .stp)"));
            flags.push((".tap / .nc", &mut p.prog, "Cutting programs (.tap, .nc, .ngc, .gcode); they open on the Cut page"));
        }
        let on_count = flags.iter().filter(|f| *f.1).count();
        for (label, flag, tip) in flags {
            if chip(ui, label, *flag).on_hover_text(tip).clicked() && !(*flag && on_count == 1) {
                *flag = !*flag;
                changed = true;
            }
        }
        if self.items.iter().any(|it| it.place == Place::Remnant)
            && chip(ui, "Remnants", p.remnants)
                .on_hover_text("Saved remnants (Documents\\Nestor\\Remnants). Hidden unless you turn this on.")
                .clicked()
        {
            p.remnants = !p.remnants;
            changed = true;
        }
        changed
    }

    /// "13 drawings on C: · … · updated 2 min ago" and Rescan (or scan progress).
    pub(crate) fn scan_status(&mut self, ui: &mut egui::Ui, compact: bool) {
        let ctx = ui.ctx().clone();
        let names: Vec<&str> = self.prefs.roots.iter().filter(|r| r.enabled).map(|r| r.label.as_str()).collect();
        let what = if self.mode == Mode::Picker { "files" } else { "drawings" };
        if let Some(scan) = &self.scan {
            ui.spinner();
            ui.label(RichText::new(format!(
                "Scanning {}: {} files checked, {} found",
                names.join(", "),
                thousands(scan.files.load(Ordering::Relaxed)),
                thousands(scan.found_count.load(Ordering::Relaxed))
            )).color(TEXT_DIM()));
        } else if self.scanned_at > 0 {
            let text = if compact {
                format!("{} {what} · updated {}", thousands(self.shown as u64), ago(self.scanned_at))
            } else {
                format!(
                    "{} {what} on {} · {} files checked in {:.1} s · updated {}",
                    thousands(self.shown as u64),
                    names.join(", "),
                    thousands(self.files),
                    self.scan_ms as f64 / 1000.0,
                    ago(self.scanned_at)
                )
            };
            ui.label(RichText::new(text).color(TEXT_DIM()));
            if ui.small_button("Rescan").on_hover_text("Look for new, moved and deleted files now").clicked() {
                self.rescan(&ctx);
            }
        }
    }

    /// The Locations… menu (which drives and folders are searched).
    pub(crate) fn locations_menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut changed = false;
        ui.menu_button("Locations…", |ui| {
            ui.label(RichText::new("Search these drives and folders").strong());
            for r in &mut self.prefs.roots {
                changed |= ui.checkbox(&mut r.enabled, &r.label).changed();
            }
            ui.separator();
            if ui.button("Add a folder…").clicked()
                && let Some(dir) = pick_folder()
            {
                let path = dir.display().to_string();
                if !self.prefs.roots.iter().any(|r| r.path.eq_ignore_ascii_case(&path)) {
                    self.prefs.roots.push(Root { label: path.clone(), path, enabled: true, custom: true });
                    changed = true;
                }
            }
            ui.separator();
            if ui
                .checkbox(&mut self.prefs.temp, "Show files in temp folders")
                .on_hover_text("Scratch copies other apps leave in AppData\\Local\\Temp. Hidden by default.")
                .changed()
            {
                self.dirty = true;
            }
            let custom: Vec<String> = self.prefs.roots.iter().filter(|r| r.custom).map(|r| r.path.clone()).collect();
            for p in custom {
                if ui.button(format!("Remove {p}")).clicked() {
                    self.prefs.roots.retain(|r| r.path != p);
                    changed = true;
                }
            }
        });
        if changed {
            if let Some(s) = self.scan.take() {
                s.cancel.store(true, Ordering::Relaxed);
            }
            self.prefs.location = None;
            self.rescan(&ctx);
        }
    }

    pub(crate) fn toast_label(&mut self, ui: &mut egui::Ui) {
        if let Some((m, t)) = &self.toast
            && t.elapsed().as_secs() < 3
        {
            ui.label(RichText::new(m).color(ACCENT_TEXT()));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// Picker: quantity of a ticked file (None = not ticked).
    pub(crate) fn qty_of(&self, path: &str) -> Option<u32> {
        self.ticked.iter().find(|t| t.0 == path).map(|t| t.1)
    }

    /// Picker: ticks or unticks a file.
    pub(crate) fn toggle_tick(&mut self, path: &str) {
        if let Some(i) = self.ticked.iter().position(|t| t.0 == path) {
            self.ticked.remove(i);
        } else {
            self.ticked.push((path.to_string(), 1));
        }
    }

    /// Picker: sets a file's quantity (0 unticks it).
    pub(crate) fn set_qty(&mut self, path: &str, q: u32) {
        match self.ticked.iter().position(|t| t.0 == path) {
            Some(i) if q == 0 => {
                self.ticked.remove(i);
            }
            Some(i) => self.ticked[i].1 = q,
            None if q > 0 => self.ticked.push((path.to_string(), q)),
            None => {}
        }
    }

    fn preview_pane(&mut self, ui: &mut egui::Ui, open: &mut Option<PathBuf>) {
        // The clicked drawing stays here; with nothing clicked, the one under the pointer shows.
        let selected = self.selected.as_ref().and_then(|s| self.items.iter().position(|it| &it.path == s)).map(|i| i as u32);
        let idx = selected.or(self.hovered).filter(|i| (*i as usize) < self.items.len());
        let Some(i) = idx else {
            ui.add_space(20.0);
            ui.label(RichText::new("Preview").strong().color(ACCENT()));
            ui.add_space(6.0);
            let help = if self.mode == Mode::Picker {
                "Click files to tick them, set how many of each here, then Add. Double-click a file to add it right away. \
                 Measure opens a drawing with the measuring tools first."
            } else {
                "Click a drawing to show it here. Double-click it (or press Enter) to open it with the measuring tools. \
                 Right-click for Show in folder, Open with, Copy path and more. Up and Down arrows move through the list."
            };
            ui.label(RichText::new(help).color(TEXT_DIM()));
            return;
        };
        let it = &self.items[i as usize];
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(w), Sense::hover());
        thumb_at(ui.painter(), &mut self.thumbs, it, rect, true);
        if selected.is_none() {
            ui.painter().text(rect.left_top() + Vec2::new(8.0, 8.0), Align2::LEFT_TOP, "Hover preview · click to keep", FontId::proportional(11.0), TEXT_DIM());
        }
        ui.add_space(10.0);
        if self.mode == Mode::Picker {
            self.picker_details(ui, i);
            return;
        }
        let big = egui::Button::new(RichText::new("Open and measure").size(17.0).strong().color(ON_ACCENT()))
            .fill(ACCENT())
            .stroke(Stroke::new(1.0, ACCENT()))
            .corner_radius(8.0);
        if ui
            .add_sized([w, 44.0], big)
            .on_hover_text("Opens this drawing in the Viewer tab with the measuring tools (double-click or Enter does the same)")
            .clicked()
        {
            *open = Some(PathBuf::from(&it.path));
        }
        ui.add_space(10.0);
        ui.label(RichText::new(it.name()).strong().size(15.0));
        ui.label(RichText::new(it.folder()).color(TEXT_DIM()));
        ui.add_space(6.0);
        egui::Grid::new("preview-info").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
            ui.label(RichText::new("Modified").color(TEXT_DIM()));
            ui.label(long_date(it.mtime));
            ui.end_row();
            ui.label(RichText::new("Size").color(TEXT_DIM()));
            ui.label(human_size(it.size));
            ui.end_row();
            ui.label(RichText::new("Type").color(TEXT_DIM()));
            ui.label(if it.dwg { "DWG drawing" } else { "DXF drawing" });
            ui.end_row();
        });
        ui.add_space(10.0);
        let path = it.path.clone();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Show in folder").clicked() {
                show_in_folder(&path);
            }
            if ui.button("Copy path").clicked() {
                ui.ctx().copy_text(path.clone());
                self.toast = Some(("Path copied".into(), Instant::now()));
            }
            let mut more = None;
            ui.menu_button("More…", |ui| more = crate::fileops::menu(ui, &path, false)).response.on_hover_text("Open with, copy name / folder / file, send to…");
            if let Some(a) = more
                && let Some(m) = crate::fileops::run(ui.ctx(), a, &path)
            {
                self.toast = Some((m, Instant::now()));
            }
            for target in crate::send::targets().into_iter().filter(|t| t.accepts(&path)) {
                if ui.button(format!("Send to {}", target.name)).on_hover_text(format!("Adds a copy to {}'s inbox", target.name)).clicked() {
                    self.toast = Some((send_message(&target, &path), Instant::now()));
                }
            }
        });
    }

    /// Picker side of the preview pane: name, quantity, Measure, file actions.
    fn picker_details(&mut self, ui: &mut egui::Ui, i: u32) {
        let it = &self.items[i as usize];
        let (path, name, folder, kind, drawing) = (it.path.clone(), it.name().to_string(), it.folder().to_string(), it.kind, it.drawing());
        let (mtime, size) = (it.mtime, it.size);
        ui.label(RichText::new(&name).strong().size(15.0));
        ui.label(RichText::new(&folder).color(TEXT_DIM()));
        ui.add_space(6.0);
        let mut qty = self.qty_of(&path);
        egui::Grid::new("picker-info").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(RichText::new("Quantity").color(TEXT_DIM()));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let mut q = qty.unwrap_or(0);
                if ui.add_enabled(q > 0, egui::Button::new(" − ")).clicked() {
                    q -= 1;
                }
                let mut v = q;
                ui.add(egui::DragValue::new(&mut v).range(0..=9999).speed(0.2)).on_hover_text("How many to add (0 = not picked)");
                q = v;
                if ui.button(" + ").clicked() {
                    q += 1;
                }
                if Some(q) != qty && !(q == 0 && qty.is_none()) {
                    qty = Some(q);
                    self.set_qty(&path, q);
                }
            });
            ui.end_row();
            ui.label(RichText::new("Type").color(TEXT_DIM()));
            ui.label(match kind {
                Kind::Dxf => "DXF drawing",
                Kind::Dwg => "DWG drawing",
                Kind::Step => "STEP model",
                Kind::Program => "Cutting program (opens on Cut)",
            });
            ui.end_row();
            ui.label(RichText::new("Modified").color(TEXT_DIM()));
            ui.label(long_date(mtime));
            ui.end_row();
            ui.label(RichText::new("Size").color(TEXT_DIM()));
            ui.label(human_size(size));
            ui.end_row();
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if drawing && ui.button("Measure…").on_hover_text("Open it with the measuring tools (you can add it from there)").clicked() {
                self.measure_request = Some(path.clone());
            }
            if ui.button("Show in folder").clicked() {
                show_in_folder(&path);
            }
            let mut more = None;
            ui.menu_button("More…", |ui| more = crate::fileops::menu(ui, &path, false)).response.on_hover_text("Open with, copy path, name, folder or file");
            if let Some(a) = more
                && let Some(m) = crate::fileops::run(ui.ctx(), a, &path)
            {
                self.toast = Some((m, Instant::now()));
            }
        });
    }

    fn results_ui(&mut self, ui: &mut egui::Ui, open: &mut Option<PathBuf>) {
        let prev_hover = self.hovered;
        self.hovered = None;
        if self.results.is_empty() {
            let msg = if self.prefs.roots.iter().all(|r| !r.enabled) {
                "No locations are selected. Use Locations… at the bottom right.".to_string()
            } else if self.items.is_empty() && self.scan.is_some() {
                if self.mode == Mode::Picker { "Looking for parts…".to_string() } else { "Looking for DXF and DWG files…".to_string() }
            } else if self.query.trim().is_empty() {
                "No drawings found in the selected locations.".to_string()
            } else {
                format!("No drawings match \u{201c}{}\u{201d}.", self.query.trim())
            };
            ui.centered_and_justified(|ui| ui.label(RichText::new(msg).size(16.0).color(TEXT_DIM())));
            return;
        }

        // Layout first, so keyboard moves know the row height and columns.
        let n = self.results.len();
        let gap = 8.0;
        let (cols, cell_w, cell_h, stride) = match self.prefs.view {
            ViewMode::Details => (1, 0.0, 56.0, 58.0),
            mode => {
                let (cw, ch) = match mode {
                    ViewMode::Tiles => (330.0, 108.0),
                    ViewMode::Medium => (176.0, 222.0),
                    _ => (268.0, 316.0),
                };
                let avail = ui.available_width() - 12.0;
                let cols = ((avail + gap) / (cw + gap)).floor().max(1.0) as usize;
                let cw = ((avail + gap) / cols as f32 - gap).max(cw * 0.8);
                (cols, cw, ch, ch + gap)
            }
        };

        // Keyboard: arrows move the selection, Enter opens it, Esc clears it.
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        let pos = self.selected.as_ref().and_then(|s| self.results.iter().position(|&i| &self.items[i as usize].path == s));
        let (down, up, left, right, enter, esc) = ui.input(|i| {
            (
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowUp),
                !typing && i.key_pressed(Key::ArrowLeft),
                !typing && i.key_pressed(Key::ArrowRight),
                !typing && i.key_pressed(Key::Enter),
                !typing && i.key_pressed(Key::Escape),
            )
        });
        let moved = match pos {
            None if down || right => Some(0),
            Some(p) if down => Some((p + cols).min(n - 1)),
            Some(p) if up => Some(p.saturating_sub(cols)),
            Some(p) if right => Some((p + 1).min(n - 1)),
            Some(p) if left => Some(p.saturating_sub(1)),
            _ => None,
        };
        let mut scroll = egui::ScrollArea::vertical().id_salt(("results", self.prefs.view as u8)).auto_shrink([false; 2]);
        if let Some(p) = moved {
            self.selected = Some(self.items[self.results[p] as usize].path.clone());
            let top = (p / cols) as f32 * stride;
            if top < self.last_scroll {
                scroll = scroll.vertical_scroll_offset(top);
            } else if top + stride > self.last_scroll + self.last_view_h {
                scroll = scroll.vertical_scroll_offset(top + stride - self.last_view_h);
            }
        } else if self.scroll_top {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        self.scroll_top = false;
        if enter && let Some(s) = &self.selected {
            *open = Some(PathBuf::from(s));
        }
        if esc {
            self.selected = None;
        }

        let sel_path = self.selected.clone();
        let picker = self.mode == Mode::Picker;
        let Search { items, results, thumbs, prefs, hovered, ticked, .. } = self;
        let ticked: &Vec<(String, u32)> = ticked;
        let qty = |p: &str| ticked.iter().find(|t| t.0 == p).map(|t| t.1);
        let mut actions: Vec<(FileAct, u32)> = vec![];
        let mut pick: Option<u32> = None;
        let mut toggle: Option<u32> = None;
        let out = match prefs.view {
            ViewMode::Details => {
                header(ui, prefs);
                ui.spacing_mut().item_spacing.y = stride - cell_h;
                scroll.show_rows(ui, cell_h, n, |ui, range| {
                    for r in range {
                        let i = results[r];
                        let it = &items[i as usize];
                        let w = ui.available_width();
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, cell_h), Sense::click());
                        let p = ui.painter();
                        let is_sel = sel_path.as_deref() == Some(it.path.as_str());
                        let q = if picker { qty(&it.path) } else { None };
                        if is_sel || q.is_some() {
                            p.rect_filled(rect, 6.0, SELECT_FILL());
                            p.rect_stroke(rect, 6.0, Stroke::new(if is_sel { 1.5 } else { 1.0 }, ACCENT()), egui::StrokeKind::Inside);
                        } else if resp.hovered() {
                            p.rect_filled(rect, 8.0, SURFACE());
                        }
                        if resp.hovered() {
                            *hovered = Some(i);
                        }
                        let t = Rect::from_min_size(rect.min + Vec2::new(6.0, 4.0), Vec2::splat(48.0));
                        thumb_at(p, thumbs, it, t, false);
                        let cols = detail_cols(rect);
                        let x = t.max.x + 12.0;
                        text(p, Pos2::new(x, rect.top() + 9.0), it.stem(), 14.5, TEXT(), cols.0 - x - 8.0, 1);
                        text(p, Pos2::new(x, rect.top() + 30.0), it.folder(), 12.0, TEXT_DIM(), cols.0 - x - 8.0, 1);
                        let mid = rect.center().y;
                        p.text(Pos2::new(cols.0, mid), Align2::LEFT_CENTER, short_date(it.mtime), FontId::proportional(13.0), TEXT_SOFT());
                        p.text(Pos2::new(cols.2, mid), Align2::RIGHT_CENTER, human_size(it.size), FontId::proportional(13.0), TEXT_SOFT());
                        badge(p, Pos2::new(cols.2 + 14.0, mid - 9.0), it.kind);
                        if picker && tick_box(ui, p, Pos2::new(rect.right() - 26.0, mid), q, ("tick", i)) {
                            toggle = Some(i);
                        } else if picker && resp.clicked() {
                            toggle = Some(i);
                        }
                        item_menu(&resp, i, &it.path, &mut actions, &mut pick, !picker);
                    }
                })
            }
            mode => {
                let rows = n.div_ceil(cols);
                ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                scroll.show_rows(ui, cell_h, rows, |ui, range| {
                    for r in range {
                        ui.horizontal(|ui| {
                            for c in 0..cols {
                                let k = r * cols + c;
                                if k >= n {
                                    break;
                                }
                                let i = results[k];
                                let it = &items[i as usize];
                                let (rect, resp) = ui.allocate_exact_size(Vec2::new(cell_w, cell_h), Sense::click());
                                let p = ui.painter();
                                let hov = resp.hovered();
                                let is_sel = sel_path.as_deref() == Some(it.path.as_str());
                                let q = if picker { qty(&it.path) } else { None };
                                let fill = if is_sel || q.is_some() {
                                    SELECT_FILL()
                                } else if hov {
                                    SURFACE_HI()
                                } else {
                                    SURFACE()
                                };
                                p.rect_filled(rect, 8.0, fill);
                                if is_sel || q.is_some() {
                                    p.rect_stroke(rect, 8.0, Stroke::new(if is_sel { 2.0 } else { 1.0 }, ACCENT()), egui::StrokeKind::Inside);
                                } else if hov {
                                    p.rect_stroke(rect, 8.0, Stroke::new(1.0, ACCENT().gamma_multiply(0.6)), egui::StrokeKind::Inside);
                                }
                                if hov {
                                    *hovered = Some(i);
                                }
                                if mode == ViewMode::Tiles {
                                    let t = Rect::from_min_size(rect.min + Vec2::splat(8.0), Vec2::splat(cell_h - 16.0));
                                    thumb_at(p, thumbs, it, t, true);
                                    let x = t.max.x + 12.0;
                                    let tw = rect.max.x - x - 10.0;
                                    let h = text(p, Pos2::new(x, rect.top() + 12.0), it.stem(), 14.5, TEXT(), tw, 2);
                                    text(p, Pos2::new(x, rect.top() + 16.0 + h), it.folder(), 12.0, TEXT_DIM(), tw, 2);
                                    p.text(
                                        Pos2::new(x, rect.bottom() - 12.0),
                                        Align2::LEFT_BOTTOM,
                                        format!("{} · {}", short_date(it.mtime), human_size(it.size)),
                                        FontId::proportional(12.0),
                                        TEXT_DIM(),
                                    );
                                    badge(p, Pos2::new(rect.right() - 46.0, rect.bottom() - 30.0), it.kind);
                                } else {
                                    let side = cell_w - 16.0;
                                    let t = Rect::from_min_size(rect.min + Vec2::splat(8.0), Vec2::new(side, (cell_h - 60.0).min(side)));
                                    thumb_at(p, thumbs, it, t, true);
                                    text(p, Pos2::new(rect.left() + 10.0, t.max.y + 8.0), it.stem(), 13.5, TEXT(), cell_w - 20.0, 2);
                                    badge(p, Pos2::new(t.max.x - 40.0, t.min.y + 6.0), it.kind);
                                }
                                if picker && tick_box(ui, p, Pos2::new(rect.right() - 18.0, rect.top() + 18.0), q, ("tick", i)) {
                                    toggle = Some(i);
                                } else if picker && resp.clicked() {
                                    toggle = Some(i);
                                }
                                item_menu(&resp, i, &it.path, &mut actions, &mut pick, !picker);
                            }
                        });
                    }
                })
            }
        };
        self.last_scroll = out.state.offset.y;
        self.last_view_h = out.inner_rect.height();
        if let Some(i) = pick {
            self.selected = Some(self.items[i as usize].path.clone());
        }
        if let Some(i) = toggle {
            let path = self.items[i as usize].path.clone();
            self.toggle_tick(&path);
            self.selected = Some(path);
        }
        for (a, i) in actions {
            let path = self.items[i as usize].path.clone();
            if a == FileAct::Open {
                *open = Some(PathBuf::from(path));
            } else if let Some(m) = crate::fileops::run(ui.ctx(), a, &path) {
                self.toast = Some((m, Instant::now()));
            }
        }
        if self.hovered != prev_hover {
            ui.ctx().request_repaint();
        }
    }
}

/// Click selects (preview pane), double-click opens, right-click selects and shows the file menu.
fn item_menu(resp: &egui::Response, i: u32, path: &str, actions: &mut Vec<(FileAct, u32)>, pick: &mut Option<u32>, with_open: bool) {
    if resp.clicked() || resp.secondary_clicked() {
        *pick = Some(i);
    }
    if resp.double_clicked() {
        actions.push((FileAct::Open, i));
    }
    resp.context_menu(|ui| {
        if let Some(a) = crate::fileops::menu(ui, path, with_open) {
            actions.push((a, i));
        }
    });
}
/// Column x positions for the Details view: (date column start, size column start, size column end).
fn detail_cols(rect: Rect) -> (f32, f32, f32) {
    let end = rect.right() - 64.0;
    (end - 260.0, end - 90.0, end)
}

fn header(ui: &mut egui::Ui, prefs: &mut Prefs) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::hover());
    let cols = detail_cols(rect);
    let mut col = |ui: &mut egui::Ui, r: Rect, label: &str, sort: Sort| {
        let resp = ui.interact(r, ui.id().with(label), Sense::click());
        let on = prefs.sort == sort;
        let arrow = if on { if prefs.reverse { "  ^" } else { "  v" } } else { "" };
        let color = if on || resp.hovered() { TEXT() } else { TEXT_DIM() };
        let align = if sort == Sort::Size { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
        let pos = if sort == Sort::Size { Pos2::new(r.right(), r.center().y) } else { Pos2::new(r.left(), r.center().y) };
        ui.painter().text(pos, align, format!("{label}{arrow}"), FontId::proportional(12.5), color);
        if resp.clicked() {
            if on {
                prefs.reverse = !prefs.reverse;
            } else {
                prefs.sort = sort;
                prefs.reverse = false;
            }
        }
    };
    col(ui, Rect::from_x_y_ranges(rect.left() + 66.0..=cols.0 - 10.0, rect.y_range()), "Name", Sort::Name);
    col(ui, Rect::from_x_y_ranges(cols.0..=cols.1 - 10.0, rect.y_range()), "Date modified", Sort::Modified);
    col(ui, Rect::from_x_y_ranges(cols.1..=cols.2, rect.y_range()), "Size", Sort::Size);
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, BORDER()));
}

fn chip(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let text = RichText::new(label).size(13.0).color(if on { TEXT() } else { TEXT_SOFT() });
    let b = egui::Button::new(text)
        .fill(if on { SELECT_FILL() } else { Color32::TRANSPARENT })
        .stroke(Stroke::new(1.0, if on { ACCENT() } else { BORDER_HI() }))
        .corner_radius(12.0)
        .min_size(Vec2::new(0.0, 24.0));
    ui.add(b)
}

/// Marks everything but DXF (the norm here, so it needs no label).
fn badge(p: &egui::Painter, pos: Pos2, kind: Kind) {
    let label = match kind {
        Kind::Dxf => return,
        Kind::Dwg => "DWG",
        Kind::Step => "STEP",
        Kind::Program => "NC",
    };
    let r = Rect::from_min_size(pos, Vec2::new(36.0, 18.0));
    p.rect_filled(r, 4.0, DWG());
    p.text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(11.0), Color32::WHITE);
}

/// Picker tick box centred on `c` (with the quantity beside it when more than one). Returns
/// true when clicked.
fn tick_box(ui: &egui::Ui, p: &egui::Painter, c: Pos2, qty: Option<u32>, id: (&str, u32)) -> bool {
    let r = Rect::from_center_size(c, Vec2::splat(18.0));
    let resp = ui.interact(r.expand(4.0), ui.id().with(id), Sense::click());
    if let Some(q) = qty {
        p.rect_filled(r, 4.0, ACCENT());
        // drawn, not a glyph: host apps' fonts may not have a check mark
        let pts = [Pos2::new(r.left() + 4.5, r.center().y + 0.5), Pos2::new(r.left() + 7.8, r.bottom() - 5.0), Pos2::new(r.right() - 4.2, r.top() + 5.0)];
        p.add(egui::Shape::line(pts.to_vec(), Stroke::new(2.0, ON_ACCENT())));
        if q > 1 {
            p.text(Pos2::new(r.left() - 6.0, c.y), Align2::RIGHT_CENTER, format!("×{q}"), FontId::proportional(12.5), ACCENT_TEXT());
        }
    } else {
        p.rect_stroke(r, 4.0, Stroke::new(1.5, if resp.hovered() { ACCENT() } else { BORDER_HI() }), egui::StrokeKind::Inside);
    }
    resp.clicked()
}

fn thumb_at(p: &egui::Painter, thumbs: &mut Thumbs, it: &Item, rect: Rect, large: bool) {
    p.rect_filled(rect, 6.0, CANVAS());
    if !it.drawing() {
        kind_icon(p, rect, it.kind);
        return;
    }
    match thumbs.get(&it.path, it.size, it.mtime, large) {
        Thumb::Ready(t, mono) => {
            let side = rect.width().min(rect.height());
            let r = Rect::from_center_size(rect.center(), Vec2::splat(side));
            let tint = if mono { INK() } else { Color32::WHITE };
            p.add(egui::Shape::image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint));
        }
        Thumb::Loading => {
            let c = rect.center();
            p.circle_stroke(c, (rect.width().min(rect.height()) * 0.12).min(14.0), Stroke::new(1.5, BORDER_HI()));
        }
        Thumb::Failed(why) => {
            let s = (rect.width().min(rect.height()) * 0.5).min(70.0);
            let r = Rect::from_center_size(rect.center(), Vec2::new(s * 0.78, s));
            p.rect_stroke(r, 3.0, Stroke::new(1.5, BORDER_HI()), egui::StrokeKind::Middle);
            p.text(r.center(), Align2::CENTER_CENTER, if it.dwg { "DWG" } else { "?" }, FontId::proportional((s * 0.28).max(10.0)), TEXT_FAINT());
            if large && rect.height() > 120.0 {
                p.text(
                    Pos2::new(rect.center().x, r.bottom() + 6.0),
                    Align2::CENTER_TOP,
                    why,
                    FontId::proportional(11.0),
                    TEXT_FAINT(),
                );
            }
        }
    }
}

/// Paints `s` truncated with an ellipsis to `rows` lines of `max_w`; returns its height.
fn pick_folder() -> Option<PathBuf> {
    #[cfg(windows)]
    return rfd::FileDialog::new().pick_folder();
    #[cfg(not(windows))]
    None
}

/// Simple line picture for files without a drawing preview: a box for STEP models, a code
/// page for cutting programs.
fn kind_icon(p: &egui::Painter, rect: Rect, kind: Kind) {
    let s = rect.width().min(rect.height()) * 0.5;
    let c = rect.center();
    let st = Stroke::new((s / 30.0).clamp(1.0, 2.0), INK());
    if kind == Kind::Step {
        let (w, h) = (s * 0.5, s * 0.28);
        let top = c - Vec2::new(0.0, s * 0.42);
        let a = [top, top + Vec2::new(w, h), top + Vec2::new(0.0, 2.0 * h), top + Vec2::new(-w, h)];
        let d = Vec2::new(0.0, s * 0.5);
        p.add(egui::Shape::closed_line(a.to_vec(), st));
        for k in [1, 2, 3] {
            p.line_segment([a[k], a[k] + d], st);
        }
        p.line_segment([a[1] + d, a[2] + d], st);
        p.line_segment([a[2] + d, a[3] + d], st);
    } else {
        let r = Rect::from_center_size(c, Vec2::new(s * 0.75, s));
        p.rect_stroke(r, 3.0, st, egui::StrokeKind::Middle);
        for k in 0..4 {
            let y = r.top() + r.height() * (0.25 + 0.17 * k as f32);
            let x1 = r.left() + r.width() * if k % 2 == 0 { 0.8 } else { 0.62 };
            p.line_segment([Pos2::new(r.left() + r.width() * 0.2, y), Pos2::new(x1, y)], Stroke::new(st.width, TEXT_DIM()));
        }
    }
}

fn text(p: &egui::Painter, pos: Pos2, s: &str, size: f32, color: Color32, max_w: f32, rows: usize) -> f32 {
    if max_w < 10.0 {
        return 0.0;
    }
    let mut job = LayoutJob::single_section(s.to_owned(), TextFormat { font_id: FontId::proportional(size), color, ..Default::default() });
    job.wrap = TextWrapping { max_width: max_w, max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    let g = p.layout_job(job);
    let h = g.size().y;
    p.galley(pos, g, color);
    h
}

/// Sends a drawing to another app's inbox and describes the outcome for a toast.
pub fn send_message(target: &crate::send::Target, path: &str) -> String {
    match crate::send::send(target, std::path::Path::new(path)) {
        Ok(_) => format!("Sent {} to {}", index::file_name(path), target.name),
        Err(e) => e,
    }
}

pub fn show_in_folder(path: &str) {
    let mut cmd = std::process::Command::new("explorer");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/select,\"{path}\""));
    }
    let _ = cmd.spawn();
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn human_size(b: u64) -> String {
    match b {
        0..1024 => format!("{b} B"),
        1024..1_048_576 => format!("{:.0} KB", b as f64 / 1024.0),
        _ => format!("{:.1} MB", b as f64 / 1_048_576.0),
    }
}

fn ago(t: i64) -> String {
    let d = index::now_secs() - t;
    match d {
        i64::MIN..60 => "just now".into(),
        60..3600 => format!("{} min ago", d / 60),
        3600..86400 => format!("{} h ago", d / 3600),
        _ => format!("{} days ago", d / 86400),
    }
}

// ------------------------------------------------------------------------------------- dates

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct SysTime {
    year: u16,
    month: u16,
    dow: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}

#[cfg(windows)]
fn local_time(unix: i64) -> Option<SysTime> {
    unsafe extern "system" {
        fn FileTimeToSystemTime(ft: *const u64, st: *mut SysTime) -> i32;
        fn SystemTimeToTzSpecificLocalTime(tz: *const u8, utc: *const SysTime, local: *mut SysTime) -> i32;
    }
    if unix <= 0 {
        return None;
    }
    let ft = ((unix + 11_644_473_600) as u64) * 10_000_000;
    let mut utc = SysTime::default();
    let mut local = SysTime::default();
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return None;
        }
    }
    Some(local)
}

#[cfg(not(windows))]
fn local_time(_unix: i64) -> Option<SysTime> {
    None
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn clock(t: &SysTime) -> String {
    let h12 = match t.hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{h12}:{:02} {}", t.minute, if t.hour < 12 { "AM" } else { "PM" })
}

fn short_date(unix: i64) -> String {
    let (Some(t), Some(now)) = (local_time(unix), local_time(index::now_secs())) else { return String::new() };
    let m = MONTHS[(t.month.clamp(1, 12) - 1) as usize];
    if (t.year, t.month, t.day) == (now.year, now.month, now.day) {
        format!("Today {}", clock(&t))
    } else if t.year == now.year {
        format!("{m} {} {}", t.day, clock(&t))
    } else {
        format!("{m} {}, {}", t.day, t.year)
    }
}

fn long_date(unix: i64) -> String {
    match local_time(unix) {
        Some(t) => format!("{} {}, {} {}", MONTHS[(t.month.clamp(1, 12) - 1) as usize], t.day, t.year, clock(&t)),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remnants_and_temp_files_are_set_apart() {
        assert_eq!(place_of(r"c:\users\shelb\documents\nestor\remnants\junk.dxf"), Place::Remnant);
        assert_eq!(place_of(r"c:\users\shelb\appdata\local\temp\claude\x\tray_bent.step"), Place::Temp);
        assert_eq!(place_of(r"c:\$recycle.bin\s-1\old.dxf"), Place::Temp);
        assert_eq!(place_of(r"c:\users\shelb\downloads\visor bracket.dxf"), Place::Normal);
        assert_eq!(place_of(r"c:\users\shelb\documents\nestor\jobs\remnants plan.dxf"), Place::Normal);
    }

    #[test]
    fn number_formatting() {
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(thousands(12), "12");
        assert_eq!(human_size(2048), "2 KB");
    }
}
