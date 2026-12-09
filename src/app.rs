use crate::dxf::{self, Drawing, Prim};
use crate::geom::*;
use crate::measure::{self, Geo, Measurement, Val, Viz};
use crate::theme::*;
use crate::update::{Updater, data_dir};
use crate::{assoc, search::Search};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Key, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2,
    epaint::{Mesh, TextShape, Vertex},
};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------------------------- settings

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Unit {
    Mm,
    In,
}
impl Unit {
    fn mm(self) -> f64 {
        match self {
            Unit::Mm => 1.0,
            Unit::In => 25.4,
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::In => "in",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Settings {
    display: Unit,
    decimals_mm: usize,
    decimals_in: usize,
    show_text: bool,
    /// How to read files that do not declare units ($INSUNITS = 0).
    unitless_as: Unit,
    recent: Vec<PathBuf>,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { display: Unit::Mm, decimals_mm: 3, decimals_in: 4, show_text: true, unitless_as: Unit::Mm, recent: vec![] }
    }
}
impl Settings {
    fn path() -> PathBuf {
        data_dir().join("settings.json")
    }
    fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(Self::path(), b);
        }
    }
}

// ------------------------------------------------------------------------------------- loading

enum LoadErr {
    Msg(String),
    NeedDwgConverter,
}

struct Loaded {
    path: PathBuf,
    result: Result<Drawing, LoadErr>,
    ms: f64,
}

struct Loading {
    path: PathBuf,
    rx: mpsc::Receiver<Loaded>,
}

fn load_file(path: &Path) -> Result<Drawing, LoadErr> {
    let bytes = std::fs::read(path).map_err(|e| LoadErr::Msg(format!("Cannot read the file: {e}")))?;
    let bytes = if bytes.starts_with(b"AC10") || bytes.starts_with(b"AC1.") {
        crate::dwg::convert(path).map_err(|e| match e {
            crate::dwg::DwgError::NoConverter => LoadErr::NeedDwgConverter,
            crate::dwg::DwgError::Failed(m) => LoadErr::Msg(m),
        })?
    } else {
        bytes
    };
    dxf::parse(&bytes).map_err(LoadErr::Msg)
}

struct Doc {
    path: PathBuf,
    d: Drawing,
    ms: f64,
    id: u64,
}

// ------------------------------------------------------------------------------------- view

#[derive(Clone, Copy)]
struct View {
    center: V2,
    /// Screen points per drawing unit.
    scale: f64,
}

/// World → screen mapping for one frame (f64 until the very end).
#[derive(Clone, Copy)]
struct Xf {
    cx: f64,
    cy: f64,
    center: V2,
    scale: f64,
}
impl Xf {
    fn new(v: View, rect: Rect) -> Self {
        Xf { cx: rect.center().x as f64, cy: rect.center().y as f64, center: v.center, scale: v.scale }
    }
    fn s(&self, w: V2) -> (f64, f64) {
        (self.cx + (w.x - self.center.x) * self.scale, self.cy - (w.y - self.center.y) * self.scale)
    }
    fn p(&self, w: V2) -> Pos2 {
        let (x, y) = self.s(w);
        Pos2::new(x as f32, y as f32)
    }
    fn w(&self, p: Pos2) -> V2 {
        v2(self.center.x + (p.x as f64 - self.cx) / self.scale, self.center.y - (p.y as f64 - self.cy) / self.scale)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SnapKind {
    End,
    Mid,
    Center,
    Node,
}
impl SnapKind {
    fn name(self) -> &'static str {
        match self {
            SnapKind::End => "Endpoint",
            SnapKind::Mid => "Midpoint",
            SnapKind::Center => "Center",
            SnapKind::Node => "Point",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Hit {
    Snap { p: V2, kind: SnapKind, ent: usize },
    Edge { ent: usize },
}

#[derive(Clone)]
struct Pick {
    geo: Geo,
    label: String,
    ent: Option<usize>,
    snap: Option<SnapKind>,
    /// For a snap point: the entity it was found on (so an arc's midpoint can still show its radius).
    on: Option<usize>,
}

// ------------------------------------------------------------------------------------- app

/// One open drawing's own state. The active drawing's state lives in `App`'s fields; the other
/// tabs keep theirs here until they are switched to.
#[derive(Default)]
struct DocState {
    doc: Option<Doc>,
    view: View,
    pending_fit: bool,
    sel: Vec<Pick>,
    result: Option<Measurement>,
}

impl Default for View {
    fn default() -> Self {
        View { center: V2::default(), scale: 1.0 }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Search,
    Viewer,
}

pub struct App {
    tab: Tab,
    /// Open drawings, in tab order; 	abs[cur] is None because its state is in the fields below.
    tabs: Vec<Option<DocState>>,
    cur: usize,
    /// Files waiting to load (opened while another was loading).
    queued: Vec<PathBuf>,
    /// Files handed over by later launches (see instance).
    incoming: Option<mpsc::Receiver<Vec<PathBuf>>>,
    search: Search,
    assoc: assoc::Status,
    assoc_checked: Instant,
    picker_open: Arc<std::sync::atomic::AtomicBool>,
    doc: Option<Doc>,
    loading: Option<Loading>,
    error: Option<(String, bool)>,
    view: View,
    pending_fit: bool,
    canvas: Rect,
    hover: Option<Hit>,
    sel: Vec<Pick>,
    result: Option<Measurement>,
    settings: Settings,
    saved_settings: Settings,
    updater: Updater,
    mesh_cache: Option<(u64, Arc<Mesh>)>,
    layers_version: u64,
    cursor: Option<V2>,
    toast: Option<(String, Instant)>,
    show_help: bool,
    logo: Option<egui::TextureHandle>,
    next_doc_id: u64,
    title: String,
    pub qa: Option<Qa>,
}

/// Scripted screenshot mode for automated visual checks (`--qa-shot out.png --qa-pick x,y …`).
#[derive(Default)]
pub struct Qa {
    pub out: PathBuf,
    /// World coordinates to click, in order.
    pub picks: Vec<V2>,
    /// World coordinate to hover after the picks.
    pub hover: Option<V2>,
    /// Extra zoom factor about the drawing center after fitting.
    pub zoom: f64,
    /// Seconds to wait before the screenshot (e.g. to let the update check finish).
    pub wait: f64,
    pub show_updates: bool,
    /// Start in the Search tab with this query (preview pane shows the first result).
    pub search: Option<String>,
    pub view: Option<String>,
    frames: u32,
    requested: bool,
    started: Option<Instant>,
}

impl Qa {
    pub fn new(out: PathBuf, picks: Vec<V2>, hover: Option<V2>, zoom: f64) -> Self {
        Qa { out, picks, hover, zoom, ..Default::default() }
    }
}

fn save_png(path: &Path, image: &egui::ColorImage) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), image.size[0] as u32, image.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
    enc.write_header().and_then(|mut w| w.write_image_data(&bytes)).map_err(|e| e.to_string())
}

const LOGO_RGBA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon64.rgba"));

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Vec<PathBuf>, incoming: Option<mpsc::Receiver<Vec<PathBuf>>>) -> Self {
        let ctx = &cc.egui_ctx;
        let _ = crate::instance::CTX.set(ctx.clone());
        crate::theme::install(ctx);
        let logo = ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_unmultiplied([64, 64], LOGO_RGBA),
            egui::TextureOptions::LINEAR,
        );
        let settings = Settings::load();
        let mut app = App {
            tab: if open.is_empty() { Tab::Search } else { Tab::Viewer },
            tabs: vec![],
            cur: 0,
            queued: vec![],
            incoming,
            search: Search::new(ctx, open.is_empty()),
            assoc: assoc::status(".dxf"),
            assoc_checked: Instant::now(),
            picker_open: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            doc: None,
            loading: None,
            error: None,
            view: View { center: V2::default(), scale: 1.0 },
            pending_fit: false,
            canvas: Rect::NOTHING,
            hover: None,
            sel: vec![],
            result: None,
            saved_settings: settings.clone(),
            settings,
            updater: Updater::new(),
            mesh_cache: None,
            layers_version: 0,
            cursor: None,
            toast: None,
            show_help: false,
            logo: Some(logo),
            next_doc_id: 1,
            title: String::new(),
            qa: None,
        };
        for p in open {
            app.open(p, ctx);
        }
        app
    }

    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        // Full path, so Show in folder / Copy path work for files opened from a relative path.
        let path = std::path::absolute(&path).unwrap_or(path);
        self.tab = Tab::Viewer;
        // Already open: just show its tab.
        if let Some(i) = self.tab_index_of(&path) {
            self.switch_tab(i);
            return;
        }
        if self.loading.as_ref().is_some_and(|l| same_file(&l.path, &path)) || self.queued.iter().any(|q| same_file(q, &path)) {
            return;
        }
        if self.loading.is_some() {
            self.queued.push(path);
            return;
        }
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let t = Instant::now();
            let result = load_file(&p);
            let _ = tx.send(Loaded { path: p, result, ms: t.elapsed().as_secs_f64() * 1000.0 });
            ctx2.request_repaint();
        });
        self.loading = Some(Loading { path, rx });
        self.error = None;
        self.tab = Tab::Viewer;
    }

    /// Registers DXF Viewer for .dxf/.dwg (for this exe) and shows Windows' "Always open with"
    /// picker for .dxf. Windows only lets the user make the final choice.
    fn make_default(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.picker_open.swap(true, Ordering::AcqRel) {
            return;
        }
        assoc::register();
        let sample = match &self.doc {
            Some(d) if d.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf")) => d.path.clone(),
            _ => {
                let p = data_dir().join("Example.dxf");
                let _ = std::fs::create_dir_all(data_dir());
                let _ = std::fs::write(&p, include_bytes!("../examples/sample-plate.dxf"));
                p
            }
        };
        let (flag, ctx) = (self.picker_open.clone(), ctx.clone());
        std::thread::spawn(move || {
            assoc::open_with_picker(&sample);
            flag.store(false, Ordering::Release);
            ctx.request_repaint();
        });
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        let mut dlg = rfd::FileDialog::new()
            .add_filter("CAD drawings (*.dxf, *.dwg)", &["dxf", "dwg"])
            .add_filter("DXF (*.dxf)", &["dxf"])
            .add_filter("DWG (*.dwg)", &["dwg"]);
        if let Some(dir) = self.doc.as_ref().and_then(|d| d.path.parent()).or_else(|| self.settings.recent.first().and_then(|p| p.parent())) {
            dlg = dlg.set_directory(dir);
        }
        if let Some(p) = dlg.pick_file() {
            self.open(p, ctx);
        }
    }

    fn poll_loading(&mut self, ctx: &egui::Context) {
        let Some(l) = &self.loading else { return };
        match l.rx.try_recv() {
            Ok(done) => {
                self.loading = None;
                match done.result {
                    Ok(d) => {
                        self.settings.recent.retain(|p| p != &done.path);
                        self.settings.recent.insert(0, done.path.clone());
                        self.settings.recent.truncate(10);
                        if let Some(code) = Some(d.insunits).filter(|c| *c == 1 || *c == 4) {
                            self.settings.display = if code == 1 { Unit::In } else { Unit::Mm };
                        }
                        let doc = Doc { path: done.path, d, ms: done.ms, id: self.next_doc_id };
                        self.next_doc_id += 1;
                        self.add_tab(doc);
                    }
                    Err(LoadErr::Msg(m)) => self.error = Some((format!("{}\n\n{m}", done.path.display()), false)),
                    Err(LoadErr::NeedDwgConverter) => self.error = Some((done.path.display().to_string(), true)),
                }
                if !self.queued.is_empty() {
                    let next = self.queued.remove(0);
                    self.open(next, ctx);
                }
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(60)),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.loading = None;
                self.error = Some(("The loader stopped unexpectedly.".into(), false));
            }
        }
    }

    // ------------------------------------------------------------------ drawing tabs

    fn stash(&mut self) -> DocState {
        self.hover = None;
        self.mesh_cache = None;
        self.cursor = None;
        DocState {
            doc: self.doc.take(),
            view: self.view,
            pending_fit: std::mem::take(&mut self.pending_fit),
            sel: std::mem::take(&mut self.sel),
            result: self.result.take(),
        }
    }

    fn unstash(&mut self, s: DocState) {
        self.doc = s.doc;
        self.view = s.view;
        self.pending_fit = s.pending_fit;
        self.sel = s.sel;
        self.result = s.result;
        self.hover = None;
        self.mesh_cache = None;
        self.cursor = None;
    }

    /// Path of each open drawing, in tab order.
    fn tab_paths(&self) -> Vec<Option<PathBuf>> {
        (0..self.tabs.len())
            .map(|i| {
                let doc = if i == self.cur { self.doc.as_ref() } else { self.tabs[i].as_ref().and_then(|s| s.doc.as_ref()) };
                doc.map(|d| d.path.clone())
            })
            .collect()
    }

    fn tab_index_of(&self, path: &Path) -> Option<usize> {
        self.tab_paths().iter().position(|p| p.as_deref().is_some_and(|p| same_file(p, path)))
    }

    /// Shows the drawing in tab `i`.
    fn switch_tab(&mut self, i: usize) {
        self.tab = Tab::Viewer;
        if i >= self.tabs.len() || i == self.cur {
            return;
        }
        let s = self.stash();
        self.tabs[self.cur] = Some(s);
        let next = self.tabs[i].take().unwrap_or_default();
        self.cur = i;
        self.unstash(next);
    }

    /// A freshly loaded drawing gets its own tab (or refreshes its existing one).
    fn add_tab(&mut self, doc: Doc) {
        if let Some(i) = self.tab_index_of(&doc.path) {
            self.switch_tab(i);
        } else {
            if !self.tabs.is_empty() {
                let s = self.stash();
                self.tabs[self.cur] = Some(s);
            }
            self.tabs.push(None);
            self.cur = self.tabs.len() - 1;
        }
        self.unstash(DocState { doc: Some(doc), view: View::default(), pending_fit: true, sel: vec![], result: None });
        self.tab = Tab::Viewer;
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        if i == self.cur {
            drop(self.stash());
            if self.tabs.is_empty() {
                self.cur = 0;
                self.tab = Tab::Search;
                return;
            }
            self.cur = i.min(self.tabs.len() - 1);
            let next = self.tabs[self.cur].take().unwrap_or_default();
            self.unstash(next);
        } else if i < self.cur {
            self.cur -= 1;
        }
    }

    /// The strip of open drawings under the top bar (Viewer side only).
    fn doc_tabs(&mut self, ui: &mut egui::Ui) {
        let paths = self.tab_paths();
        let loading = self.loading.as_ref().map(|l| l.path.clone());
        if paths.is_empty() && loading.is_none() {
            return;
        }
        let mut switch = None;
        let mut close = None;
        let mut close_all = false;
        egui::Panel::top("doc-tabs")
            .exact_size(36.0)
            .frame(egui::Frame::new().fill(PANEL_DARK).inner_margin(egui::Margin { left: 8, right: 8, top: 5, bottom: 0 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let menu_w = 150.0;
                    egui::ScrollArea::horizontal()
                        .id_salt("doc-tab-scroll")
                        .max_width((ui.available_width() - menu_w).max(100.0))
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for (i, p) in paths.iter().enumerate() {
                                    let name = p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                    let active = i == self.cur;
                                    let (resp, x) = doc_tab(ui, i, &name, active, true);
                                    let full = p.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                                    if x || resp.middle_clicked() {
                                        close = Some(i);
                                    } else if resp.clicked() {
                                        switch = Some(i);
                                    }
                                    resp.on_hover_text(format!("{full}\nMiddle-click or × to close"));
                                }
                                if let Some(l) = &loading {
                                    let name = l.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                    doc_tab(ui, usize::MAX, &format!("Opening {name}…"), false, false);
                                }
                            });
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button(format!("All drawings ({})", paths.len()), |ui| {
                            ui.set_min_width(260.0);
                            for (i, p) in paths.iter().enumerate() {
                                let name = p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                ui.horizontal(|ui| {
                                    if ui.small_button("×").on_hover_text("Close").clicked() {
                                        close = Some(i);
                                    }
                                    let label = if i == self.cur { RichText::new(&name).color(ACCENT) } else { RichText::new(&name) };
                                    if ui.button(label).clicked() {
                                        switch = Some(i);
                                        ui.close();
                                    }
                                });
                            }
                            ui.separator();
                            if ui.button("Close all drawings").clicked() {
                                close_all = true;
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text("Every open drawing (Ctrl+Tab switches, Ctrl+W closes)");
                    });
                });
            });
        if close_all {
            while !self.tabs.is_empty() {
                self.close_tab(self.tabs.len() - 1);
            }
        } else if let Some(i) = close {
            self.close_tab(i);
        } else if let Some(i) = switch {
            self.switch_tab(i);
        }
    }

    // ------------------------------------------------------------------ units

    fn mm_per_unit(&self) -> f64 {
        self.doc
            .as_ref()
            .and_then(|d| dxf::insunits_mm(d.d.insunits))
            .unwrap_or(self.settings.unitless_as.mm())
    }
    fn decimals(&self) -> usize {
        match self.settings.display {
            Unit::Mm => self.settings.decimals_mm,
            Unit::In => self.settings.decimals_in,
        }
    }
    fn conv(&self, v: f64) -> f64 {
        v * self.mm_per_unit() / self.settings.display.mm()
    }
    fn fmt_num(&self, v: f64) -> String {
        let s = format!("{:.*}", self.decimals(), self.conv(v));
        if s.starts_with('-') && s.trim_start_matches(['-', '0', '.']).is_empty() { s[1..].to_string() } else { s }
    }
    fn fmt_len(&self, v: f64) -> String {
        format!("{} {}", self.fmt_num(v), self.settings.display.suffix())
    }
    fn fmt_val(&self, v: &Val) -> String {
        match v {
            Val::Len(x) => self.fmt_len(*x),
            Val::Ang(a) => format!("{:.3}°", a.to_degrees()),
            Val::Coord(p) => format!("X {}, Y {}", self.fmt_num(p.x), self.fmt_num(p.y)),
            Val::Text(t) => t.clone(),
        }
    }

    fn describe(&self, i: usize) -> String {
        let Some(doc) = &self.doc else { return String::new() };
        let e = &doc.d.entities[i];
        let layer = &doc.d.layers[e.layer as usize].name;
        let what = match &e.prim {
            Prim::Line { a, b } => format!("{} · {}", e.kind, self.fmt_len(a.dist(*b))),
            Prim::Arc { r, a0, a1, .. } if Prim::is_full(*a0, *a1) => format!("Circle · Ø{}", self.fmt_len(2.0 * r)),
            Prim::Arc { r, .. } => format!("Arc · R{}", self.fmt_len(*r)),
            Prim::Point { .. } => "Point".into(),
            _ => e.kind.to_string(),
        };
        format!("{what}  (layer {layer})")
    }

    // ------------------------------------------------------------------ picking

    fn layer_visible(&self, doc: &Doc, layer: u16) -> bool {
        doc.d.layers[layer as usize].visible
    }

    fn snaps(prim: &Prim) -> Vec<(V2, SnapKind)> {
        match prim {
            Prim::Line { a, b } => vec![(*a, SnapKind::End), (*b, SnapKind::End), (a.lerp(*b, 0.5), SnapKind::Mid)],
            Prim::Arc { c, r, a0, a1 } => {
                let mut v = vec![(*c, SnapKind::Center)];
                if !Prim::is_full(*a0, *a1) {
                    v.push((*c + V2::polar(*a0) * *r, SnapKind::End));
                    v.push((*c + V2::polar(*a1) * *r, SnapKind::End));
                    v.push((*c + V2::polar((a0 + a1) * 0.5) * *r, SnapKind::Mid));
                }
                v
            }
            Prim::Ellipse { c, u, v, t0, t1 } => {
                let mut s = vec![(*c, SnapKind::Center)];
                if !Prim::is_full(*t0, *t1) {
                    s.push((Prim::ellipse_at(*c, *u, *v, *t0), SnapKind::End));
                    s.push((Prim::ellipse_at(*c, *u, *v, *t1), SnapKind::End));
                }
                s
            }
            Prim::Poly { pts, closed } => {
                let mut s = Vec::new();
                if !closed && let (Some(a), Some(b)) = (pts.first(), pts.last()) {
                    s.push((*a, SnapKind::End));
                    s.push((*b, SnapKind::End));
                }
                s
            }
            Prim::Point { p } => vec![(*p, SnapKind::Node)],
            Prim::Text(_) => vec![],
        }
    }

    fn edge_dist(prim: &Prim, w: V2) -> f64 {
        match prim {
            Prim::Line { a, b } => dist_point_segment(w, *a, *b),
            Prim::Arc { c, r, a0, a1 } => {
                if angle_in((w - *c).angle(), *a0, *a1) {
                    (w.dist(*c) - r).abs()
                } else {
                    w.dist(*c + V2::polar(*a0) * *r).min(w.dist(*c + V2::polar(*a1) * *r))
                }
            }
            Prim::Ellipse { c, u, v, t0, t1 } => {
                let n = 180;
                let pts: Vec<V2> = (0..=n).map(|i| Prim::ellipse_at(*c, *u, *v, t0 + (t1 - t0) * i as f64 / n as f64)).collect();
                pts.windows(2).map(|s| dist_point_segment(w, s[0], s[1])).fold(f64::INFINITY, f64::min)
            }
            Prim::Poly { pts, closed } => {
                let mut d = pts.windows(2).map(|s| dist_point_segment(w, s[0], s[1])).fold(f64::INFINITY, f64::min);
                if *closed && pts.len() > 2 {
                    d = d.min(dist_point_segment(w, pts[pts.len() - 1], pts[0]));
                }
                if pts.len() == 1 {
                    d = w.dist(pts[0]);
                }
                d
            }
            Prim::Point { p } => w.dist(*p),
            Prim::Text(_) => f64::INFINITY,
        }
    }

    fn pick(&self, rect: Rect, pos: Pos2) -> Option<Hit> {
        let doc = self.doc.as_ref()?;
        let xf = Xf::new(self.view, rect);
        let w = xf.w(pos);
        let snap_tol = 10.0 / self.view.scale;
        let edge_tol = 7.0 / self.view.scale;
        let mut best_snap: Option<(f64, V2, SnapKind, usize)> = None;
        let mut best_edge: Option<(f64, usize)> = None;
        for (i, e) in doc.d.entities.iter().enumerate() {
            if matches!(e.prim, Prim::Text(_)) || !self.layer_visible(doc, e.layer) {
                continue;
            }
            if w.x < e.min.x - snap_tol || w.x > e.max.x + snap_tol || w.y < e.min.y - snap_tol || w.y > e.max.y + snap_tol {
                continue;
            }
            for (p, kind) in Self::snaps(&e.prim) {
                let d = p.dist(w);
                if d <= snap_tol && best_snap.is_none_or(|b| d < b.0) {
                    best_snap = Some((d, p, kind, i));
                }
            }
            let d = Self::edge_dist(&e.prim, w);
            if d <= edge_tol && best_edge.is_none_or(|b| d < b.0) {
                best_edge = Some((d, i));
            }
        }
        if let Some((_, p, kind, ent)) = best_snap {
            return Some(Hit::Snap { p, kind, ent });
        }
        best_edge.map(|(_, ent)| Hit::Edge { ent })
    }

    fn pick_from_hit(&self, hit: &Hit) -> Option<Pick> {
        let doc = self.doc.as_ref()?;
        Some(match hit {
            Hit::Snap { p, kind, ent } => Pick {
                geo: Geo::Point(*p),
                label: format!("{} of {}", kind.name(), doc.d.entities[*ent].kind.to_lowercase()),
                ent: None,
                snap: Some(*kind),
                on: Some(*ent),
            },
            Hit::Edge { ent } => Pick {
                geo: Geo::from_prim(&doc.d.entities[*ent].prim)?,
                label: self.describe(*ent),
                ent: Some(*ent),
                snap: None,
                on: None,
            },
        })
    }

    fn click(&mut self) {
        let Some(pick) = self.hover.clone().and_then(|h| self.pick_from_hit(&h)) else {
            self.sel.clear();
            self.recompute();
            return;
        };
        if let Some(i) = self.sel.iter().position(|p| p.geo == pick.geo) {
            self.sel.remove(i);
        } else {
            if self.sel.len() >= 2 {
                self.sel.clear();
            }
            self.sel.push(pick);
        }
        self.recompute();
    }

    fn recompute(&mut self) {
        let geos: Vec<Geo> = self.sel.iter().map(|p| p.geo.clone()).collect();
        self.result = measure::measure(&geos);
        // One snap point on an arc or circle (fillets are small, so clicks usually land on their
        // midpoint or ends): show that curve's radius as well as the point.
        if let Some(i) = self.snapped_curve()
            && let (Some(doc), [p]) = (&self.doc, self.sel.as_slice())
            && let Geo::Point(pt) = p.geo
            && let Some(curve) = Geo::from_prim(&doc.d.entities[i].prim)
            && let Some(mut m) = measure::measure(&[curve])
        {
            m.title = format!("{} · {}", m.title, p.label);
            m.rows.push(measure::Row { label: "Picked point".into(), val: Val::Coord(pt), primary: false });
            m.viz.push(Viz::Dot(pt));
            m.note = Some("Click another item to measure from this point.".into());
            self.result = Some(m);
        }
    }

    /// The arc or circle under a single picked snap point, if any.
    fn snapped_curve(&self) -> Option<usize> {
        let doc = self.doc.as_ref()?;
        match self.sel.as_slice() {
            [p] if p.snap.is_some() => p.on.filter(|&i| matches!(doc.d.entities.get(i).map(|e| &e.prim), Some(Prim::Arc { .. }))),
            _ => None,
        }
    }

    fn fit(&mut self, rect: Rect) {
        let Some(doc) = &self.doc else { return };
        if !doc.d.has_extents() || rect.width() < 10.0 {
            return;
        }
        let size = doc.d.max - doc.d.min;
        let sx = rect.width() as f64 / size.x.max(1e-12);
        let sy = rect.height() as f64 / size.y.max(1e-12);
        let mut s = sx.min(sy) * 0.92;
        if !s.is_finite() || s <= 0.0 || (size.x <= 0.0 && size.y <= 0.0) {
            s = 10.0;
        }
        self.view = View { center: doc.d.min.lerp(doc.d.max, 0.5), scale: s };
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn copy(&mut self, ctx: &egui::Context, text: String) {
        ctx.copy_text(text.clone());
        self.toast(format!("Copied {text}"));
    }

    // ------------------------------------------------------------------ rendering

    fn scene_mesh(&mut self, rect: Rect, ppp: f32) -> Arc<Mesh> {
        let Some(doc) = &self.doc else { return Arc::new(Mesh::default()) };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (doc.id, self.layers_version, self.view.center.x.to_bits(), self.view.center.y.to_bits(), self.view.scale.to_bits()).hash(&mut h);
        (rect.min.x.to_bits(), rect.min.y.to_bits(), rect.max.x.to_bits(), rect.max.y.to_bits(), ppp.to_bits()).hash(&mut h);
        let key = h.finish();
        if let Some((k, m)) = &self.mesh_cache
            && *k == key
        {
            return m.clone();
        }
        let xf = Xf::new(self.view, rect);
        let clip = rect.expand(4.0);
        let (wlo, whi) = {
            let a = xf.w(clip.left_bottom());
            let b = xf.w(clip.right_top());
            (a.min(b), a.max(b))
        };
        let feather = 1.0 / ppp;
        let mut mesh = Mesh::default();
        for e in &doc.d.entities {
            if !doc.d.layers[e.layer as usize].visible || matches!(e.prim, Prim::Text(_)) {
                continue;
            }
            if e.max.x < wlo.x || e.min.x > whi.x || e.max.y < wlo.y || e.min.y > whi.y {
                continue;
            }
            let [r, g, b] = e.color;
            draw_prim(&mut mesh, &e.prim, &xf, 1.0, Color32::from_rgb(r, g, b), feather, clip);
        }
        let mesh = Arc::new(mesh);
        self.mesh_cache = Some((key, mesh.clone()));
        mesh
    }

    fn draw_text(&self, painter: &egui::Painter, rect: Rect) {
        let Some(doc) = &self.doc else { return };
        let xf = Xf::new(self.view, rect);
        let (wlo, whi) = {
            let a = xf.w(rect.left_bottom());
            let b = xf.w(rect.right_top());
            (a.min(b), a.max(b))
        };
        let mut budget = 3000;
        for e in &doc.d.entities {
            let Prim::Text(t) = &e.prim else { continue };
            if !doc.d.layers[e.layer as usize].visible || e.max.x < wlo.x || e.min.x > whi.x || e.max.y < wlo.y || e.min.y > whi.y {
                continue;
            }
            let hpx = (t.h * self.view.scale) as f32;
            if !(3.5..=4000.0).contains(&hpx) {
                continue;
            }
            budget -= 1;
            if budget == 0 {
                break;
            }
            let [r, g, b] = e.color;
            let color = Color32::from_rgb(r, g, b);
            let galley = painter.layout_no_wrap(t.text.clone(), FontId::proportional(hpx / 0.72), color);
            let size = galley.size();
            let o = Vec2::new(t.hx * size.x, (1.0 - t.vy) * size.y);
            let ang = -(t.rot as f32);
            let (s, c) = ang.sin_cos();
            let ro = Vec2::new(o.x * c - o.y * s, o.x * s + o.y * c);
            let pos = xf.p(t.p) - ro;
            painter.add(TextShape::new(pos, galley, color).with_angle(ang));
        }
    }

    fn draw_overlay(&self, painter: &egui::Painter, rect: Rect, ppp: f32) {
        let Some(doc) = &self.doc else { return };
        let xf = Xf::new(self.view, rect);
        let clip = rect.expand(4.0);
        let feather = 1.0 / ppp;
        let mut mesh = Mesh::default();
        for p in &self.sel {
            if let Some(i) = p.ent {
                draw_prim(&mut mesh, &doc.d.entities[i].prim, &xf, 3.0, SELECT, feather, clip);
            }
        }
        if let Some(i) = self.snapped_curve() {
            draw_prim(&mut mesh, &doc.d.entities[i].prim, &xf, 2.5, SELECT.gamma_multiply(0.8), feather, clip);
        }
        if let Some(Hit::Edge { ent }) = &self.hover
            && !self.sel.iter().any(|p| p.ent == Some(*ent))
        {
            draw_prim(&mut mesh, &doc.d.entities[*ent].prim, &xf, 3.0, HOVER, feather, clip);
        }
        painter.add(Shape::mesh(mesh));

        // Measurement graphics.
        if let Some(m) = &self.result {
            for v in &m.viz {
                match v {
                    Viz::Guide { a, b } => {
                        painter.extend(Shape::dashed_line(&[xf.p(*a), xf.p(*b)], Stroke::new(1.0, GUIDE), 5.0, 4.0));
                    }
                    Viz::Dot(p) => {
                        let s = xf.p(*p);
                        painter.circle_filled(s, 3.5, DIM);
                        painter.line_segment([s - Vec2::X * 7.0, s + Vec2::X * 7.0], Stroke::new(1.0, DIM));
                        painter.line_segment([s - Vec2::Y * 7.0, s + Vec2::Y * 7.0], Stroke::new(1.0, DIM));
                    }
                    Viz::Dim { a, b, offset } => self.draw_dim(painter, xf.p(*a), xf.p(*b), *offset, a.dist(*b), "", true),
                    Viz::Radius { c, p } => self.draw_dim(painter, xf.p(*c), xf.p(*p), 0.0, c.dist(*p), "R ", false),
                    Viz::Diameter { a, b } => self.draw_dim(painter, xf.p(*a), xf.p(*b), 0.0, a.dist(*b), "Ø ", true),
                }
            }
        }
        for p in &self.sel {
            if let (Geo::Point(w), Some(kind)) = (&p.geo, p.snap) {
                snap_marker(painter, xf.p(*w), kind, SELECT, true);
            }
        }
        if let Some(Hit::Snap { p, kind, .. }) = &self.hover {
            snap_marker(painter, xf.p(*p), *kind, HOVER, false);
        }
    }

    /// Dimension line with a label (prefix + value). oth_arrows: false puts a single arrow at .
    #[allow(clippy::too_many_arguments)]
    fn draw_dim(&self, painter: &egui::Painter, a: Pos2, b: Pos2, offset: f32, value: f64, prefix: &str, both_arrows: bool) {
        let d = b - a;
        let len = d.length();
        let label = format!("{prefix}{}", self.fmt_len(value));
        let (dir, n) = if len > 1e-3 { (d / len, (d / len).rot90()) } else { (Vec2::X, Vec2::Y) };
        let (pa, pb) = (a + n * offset, b + n * offset);
        let stroke = Stroke::new(1.5, DIM);
        if offset.abs() > 0.5 {
            let ext = n * offset.signum() * 5.0;
            painter.line_segment([a, pa + ext], Stroke::new(1.0, DIM.gamma_multiply(0.7)));
            painter.line_segment([b, pb + ext], Stroke::new(1.0, DIM.gamma_multiply(0.7)));
        }
        if len > 1e-3 {
            painter.line_segment([pa, pb], stroke);
            if len > 22.0 {
                for (tip, back) in [(pa, dir), (pb, -dir)].into_iter().skip(if both_arrows { 0 } else { 1 }) {
                    painter.add(Shape::convex_polygon(
                        vec![tip, tip + back * 10.0 + n * 3.5, tip + back * 10.0 - n * 3.5],
                        DIM,
                        Stroke::NONE,
                    ));
                }
            }
        }
        let galley = painter.layout_no_wrap(label, FontId::proportional(13.5), Color32::WHITE);
        let mid = pa + (pb - pa) * 0.5;
        // Keep the label off the line for short dimensions.
        let at = if len < galley.size().x + 30.0 { mid + n * (galley.size().y * 0.5 + 10.0) * if offset < 0.0 { -1.0 } else { 1.0 } } else { mid };
        let r = Rect::from_center_size(at, galley.size() + Vec2::new(10.0, 5.0));
        painter.rect_filled(r, 4.0, LABEL_BG);
        painter.rect_stroke(r, 4.0, Stroke::new(1.0, DIM.gamma_multiply(0.6)), egui::StrokeKind::Inside);
        painter.galley(r.min + Vec2::new(5.0, 2.5), galley, Color32::WHITE);
    }

    // ------------------------------------------------------------------ panels

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .exact_size(40.0)
            .frame(egui::Frame::new().fill(PANEL_DARK).inner_margin(6))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    // The window title bar already shows the icon and app name.
                    let viewer_name = match self.tabs.len() {
                        0 | 1 => "Viewer".to_string(),
                        n => format!("Viewer ({n})"),
                    };
                    for (tab, label, tip) in [
                        (Tab::Search, "Search".to_string(), "Find drawings on this computer (Ctrl+F)"),
                        (Tab::Viewer, viewer_name, "View and measure the open drawing"),
                    ] {
                        let on = self.tab == tab;
                        let mut label = label;
                        if label.chars().count() > 28 {
                            label = format!("{}…", label.chars().take(27).collect::<String>());
                        }
                        let b = egui::Button::new(RichText::new(label).size(14.5).family(semibold()).color(if on { TEXT } else { TEXT_DIM }))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(64.0, 30.0));
                        let resp = ui.add(b);
                        if on {
                            let r = resp.rect;
                            ui.painter().hline(r.x_range().shrink(10.0), r.bottom() + 1.0, Stroke::new(2.0, ACCENT));
                        }
                        if resp.on_hover_text(tip).clicked() {
                            self.tab = tab;
                            if tab == Tab::Search {
                                self.search.focus();
                                self.search.refresh_if_older(ui.ctx(), 300);
                            }
                        }
                    }
                    ui.add_space(10.0);
                    if ui.button("Open…").on_hover_text("Open a DXF or DWG (Ctrl+O)").clicked() {
                        self.open_dialog(ui.ctx());
                    }
                    if self.tab == Tab::Search {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Help").clicked() {
                                self.show_help = !self.show_help;
                            }
                            self.updater.chip(ui);
                            self.default_chip(ui);
                        });
                        return;
                    }
                    let doc_path = self.doc.as_ref().map(|d| d.path.display().to_string());
                    let mut file_act = None;
                    ui.add_enabled_ui(doc_path.is_some(), |ui| {
                        ui.menu_button("File", |ui| {
                            if let Some(p) = &doc_path {
                                file_act = crate::fileops::menu(ui, p, false);
                            }
                        })
                        .response
                        .on_hover_text("Show in folder, open with another program, copy the path, name or file (Ctrl+Shift+C copies the path)");
                    });
                    if let (Some(a), Some(p)) = (file_act, &doc_path)
                        && let Some(m) = crate::fileops::run(ui.ctx(), a, p)
                    {
                        self.toast(m);
                    }
                    let mut open_recent = None;
                    ui.add_enabled_ui(!self.settings.recent.is_empty(), |ui| {
                        ui.menu_button("Recent", |ui| {
                            for p in &self.settings.recent {
                                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                                    open_recent = Some(p.clone());
                                }
                            }
                        });
                    });
                    if let Some(p) = open_recent {
                        self.open(p, ui.ctx());
                    }
                    if ui.button("Fit").on_hover_text("Zoom to the whole drawing (F)").clicked() {
                        self.pending_fit = true;
                    }
                    if ui.add_enabled(!self.sel.is_empty(), egui::Button::new("Clear")).on_hover_text("Clear the measurement (Esc)").clicked() {
                        self.sel.clear();
                        self.recompute();
                    }
                    if let Some(path) = self.doc.as_ref().map(|d| d.path.display().to_string()) {
                        for target in crate::send::targets().into_iter().filter(|t| t.accepts(&path)) {
                            if ui.button(format!("Send to {}", target.name)).on_hover_text(format!("Add this drawing to {}'s inbox", target.name)).clicked() {
                                let msg = crate::search::send_message(&target, &path);
                                self.toast(msg);
                            }
                        }
                    }
                    ui.separator();
                    ui.label("Units");
                    egui::ComboBox::from_id_salt("display-units")
                        .width(56.0)
                        .selected_text(self.settings.display.suffix())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.settings.display, Unit::Mm, "mm");
                            ui.selectable_value(&mut self.settings.display, Unit::In, "in");
                        });
                    let dec = match self.settings.display {
                        Unit::Mm => &mut self.settings.decimals_mm,
                        Unit::In => &mut self.settings.decimals_in,
                    };
                    ui.add(egui::DragValue::new(dec).range(0..=6).prefix("0.").suffix(" dp"))
                        .on_hover_text("Decimal places");
                    ui.checkbox(&mut self.settings.show_text, "Text");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Help").clicked() {
                            self.show_help = !self.show_help;
                        }
                        self.updater.chip(ui);
                        self.default_chip(ui);
                    });
                });
            });
    }

    /// "Make default" button while .dxf files open with another app.
    fn default_chip(&mut self, ui: &mut egui::Ui) {
        if self.assoc.ours {
            return;
        }
        let busy = self.picker_open.load(std::sync::atomic::Ordering::Acquire);
        let tip = if self.assoc.current.is_empty() {
            "No app is set to open .dxf files. Click, choose DXF Viewer, then Always.".to_string()
        } else {
            format!(".dxf files currently open with {}. Click, choose DXF Viewer, then Always.", self.assoc.current)
        };
        let b = egui::Button::new(RichText::new("Make default for .dxf").color(WARN)).stroke(Stroke::new(1.0, WARN.gamma_multiply(0.6)));
        if ui.add_enabled(!busy, b).on_hover_text(tip).clicked() {
            self.make_default(ui.ctx());
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status")
            .exact_size(30.0)
            .frame(egui::Frame::new().fill(PANEL_DARK).inner_margin(4))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if let Some(w) = self.cursor {
                        ui.monospace(format!("X {:>12}  Y {:>12} {}", self.fmt_num(w.x), self.fmt_num(w.y), self.settings.display.suffix()));
                        ui.separator();
                    }
                    let hover = match &self.hover {
                        Some(Hit::Snap { kind, ent, .. }) => {
                            format!("{} · {}", kind.name(), self.doc.as_ref().map(|d| d.d.entities[*ent].kind).unwrap_or(""))
                        }
                        Some(Hit::Edge { ent }) => self.describe(*ent),
                        None => String::new(),
                    };
                    ui.label(RichText::new(hover).color(HOVER));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some((msg, t)) = &self.toast
                            && t.elapsed() < Duration::from_secs(3)
                        {
                            ui.label(RichText::new(msg).color(ACCENT));
                        } else {
                            ui.label(
                                RichText::new("Click points/edges to measure · drag to pan · wheel to zoom · F fit · Esc clear")
                                    .color(TEXT_DIM),
                            );
                        }
                    });
                });
            });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::right("side")
            .default_size(320.0)
            .size_range(250.0..=560.0)
            .resizable(true)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(10))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                    self.measure_section(ui);
                    ui.add_space(8.0);
                    ui.separator();
                    self.drawing_section(ui);
                    ui.add_space(4.0);
                    self.layers_section(ui);
                });
            });
    }

    fn measure_section(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("MEASURE").strong().color(ACCENT));
        ui.add_space(4.0);
        if self.sel.is_empty() {
            ui.label("Click a point, line, circle or arc to inspect it. Click a second item to measure between the two.");
            ui.label(
                RichText::new("Snap markers appear near endpoints, midpoints and centers. Two parallel lines give their perpendicular distance; two circles give center and edge distances.")
                    .color(TEXT_DIM)
                    .small(),
            );
            return;
        }
        let mut remove = None;
        for (i, p) in self.sel.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}", i + 1)).color(SELECT).strong());
                ui.label(&p.label);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").on_hover_text("Remove from selection").clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            self.sel.remove(i);
            self.recompute();
        }
        if self.sel.len() == 1 {
            ui.label(RichText::new("Click another item to measure between them.").color(TEXT_DIM).small());
        }
        let Some(m) = self.result.clone() else { return };
        ui.add_space(6.0);
        egui::Frame::new().fill(PANEL_DARK).corner_radius(6.0).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(&m.title).strong());
            ui.add_space(2.0);
            let mut copy = None;
            egui::Grid::new("results").num_columns(2).spacing([10.0, 4.0]).striped(false).show(ui, |ui| {
                for row in &m.rows {
                    let value = self.fmt_val(&row.val);
                    if row.primary {
                        ui.label(RichText::new(&row.label).color(TEXT));
                        let r = ui.add(egui::Label::new(RichText::new(&value).size(17.0).strong().color(ACCENT)).sense(Sense::click()));
                        if r.on_hover_text("Click to copy").on_hover_cursor(CursorIcon::Copy).clicked() {
                            copy = Some(value);
                        }
                    } else {
                        ui.label(RichText::new(&row.label).color(TEXT_DIM));
                        let r = ui.add(egui::Label::new(RichText::new(&value).monospace()).sense(Sense::click()));
                        if r.on_hover_text("Click to copy").on_hover_cursor(CursorIcon::Copy).clicked() {
                            copy = Some(value);
                        }
                    }
                    ui.end_row();
                }
            });
            if let Some(note) = &m.note {
                ui.add_space(2.0);
                ui.label(RichText::new(note).small().color(TEXT_DIM));
            }
            if let Some(c) = copy {
                let c = c.split_whitespace().take(if c.starts_with('X') { 4 } else { 1 }).collect::<Vec<_>>().join(" ");
                self.copy(ui.ctx(), c);
            }
        });
    }

    fn drawing_section(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = &self.doc else {
            ui.label(RichText::new("No drawing open").color(TEXT_DIM));
            return;
        };
        let name = doc.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let path = doc.path.display().to_string();
        let resp = ui
            .add(egui::Label::new(RichText::new(name).strong()).sense(Sense::click()))
            .on_hover_text(format!("{path}\nRight-click for Show in folder, Copy path and more"));
        let mut file_act = None;
        resp.context_menu(|ui| file_act = crate::fileops::menu(ui, &path, false));
        ui.add(egui::Label::new(RichText::new(crate::index::parent(&path)).small().color(TEXT_DIM)).truncate());
        if let Some(a) = file_act
            && let Some(m) = crate::fileops::run(ui.ctx(), a, &path)
        {
            self.toast(m);
        }
        let Some(doc) = &self.doc else { return };
        let code = doc.d.insunits;
        let declared = dxf::insunits_mm(code).is_some();
        let mut unitless_as = self.settings.unitless_as;
        egui::Grid::new("drawing-info").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
            ui.label(RichText::new("File units").color(TEXT_DIM));
            if declared {
                ui.label(dxf::insunits_name(code));
            } else {
                ui.horizontal(|ui| {
                    ui.label("none · treat as");
                    egui::ComboBox::from_id_salt("unitless")
                        .width(48.0)
                        .selected_text(unitless_as.suffix())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut unitless_as, Unit::Mm, "mm");
                            ui.selectable_value(&mut unitless_as, Unit::In, "in");
                        });
                });
            }
            ui.end_row();
            if doc.d.has_extents() {
                let s = doc.d.max - doc.d.min;
                ui.label(RichText::new("Overall size").color(TEXT_DIM));
                ui.label(format!("{} × {} {}", self.fmt_num(s.x), self.fmt_num(s.y), self.settings.display.suffix()));
                ui.end_row();
            }
            ui.label(RichText::new("Entities").color(TEXT_DIM));
            ui.label(format!("{}", doc.d.entities.len()));
            ui.end_row();
            if !doc.d.version.is_empty() {
                ui.label(RichText::new("Format").color(TEXT_DIM));
                ui.label(acad_version(&doc.d.version));
                ui.end_row();
            }
            ui.label(RichText::new("Load time").color(TEXT_DIM));
            ui.label(format!("{:.0} ms", doc.ms));
            ui.end_row();
        });
        if !declared && !doc.d.entities.is_empty() && doc.d.metric == Some(false) && unitless_as == Unit::Mm {
            ui.label(RichText::new("The file is marked imperial; units may be inches.").small().color(WARN));
        }
        if !doc.d.skipped.is_empty() {
            ui.collapsing(RichText::new("Not drawn").color(TEXT_DIM), |ui| {
                for (k, n) in &doc.d.skipped {
                    ui.label(RichText::new(format!("{k} × {n}")).small());
                }
            });
        }
        if unitless_as != self.settings.unitless_as {
            self.settings.unitless_as = unitless_as;
        }
    }

    fn layers_section(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = &mut self.doc else { return };
        let mut changed = false;
        let used = doc.d.layers.iter().filter(|l| l.count > 0).count();
        egui::CollapsingHeader::new(format!("Layers ({used})")).default_open(used <= 12).show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("All").clicked() {
                    doc.d.layers.iter_mut().for_each(|l| l.visible = true);
                    changed = true;
                }
                if ui.small_button("None").clicked() {
                    doc.d.layers.iter_mut().for_each(|l| l.visible = false);
                    changed = true;
                }
            });
            for l in doc.d.layers.iter_mut().filter(|l| l.count > 0) {
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut l.visible, "").changed();
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    let [cr, cg, cb] = l.color;
                    ui.painter().rect_filled(r, 2.0, Color32::from_rgb(cr, cg, cb));
                    ui.label(&l.name);
                    ui.label(RichText::new(format!("{}", l.count)).small().color(TEXT_DIM));
                });
            }
        });
        if changed {
            self.layers_version += 1;
            self.hover = None;
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = response.rect;
        self.canvas = rect;
        painter.rect_filled(rect, 0.0, CANVAS);
        let ctx = ui.ctx().clone();
        let dropping = ctx.input(|i| !i.raw.hovered_files.is_empty());

        if self.doc.is_none() {
            self.cursor = None;
            self.hover = None;
            if let Some(l) = &self.loading {
                loading_text(&painter, rect, &l.path);
            } else {
                if let Some(logo) = &self.logo {
                    let r = Rect::from_center_size(rect.center() - Vec2::Y * 70.0, Vec2::splat(96.0));
                    painter.image(logo.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                painter.text(rect.center(), Align2::CENTER_CENTER, "Open a DXF or DWG drawing", FontId::new(20.0, semibold()), TEXT);
                painter.text(
                    rect.center() + Vec2::Y * 26.0,
                    Align2::CENTER_CENTER,
                    "Ctrl+O, the button below, or drop a file onto this window",
                    FontId::proportional(14.0),
                    TEXT_DIM,
                );
                let b = ui.put(Rect::from_center_size(rect.center() + Vec2::Y * 70.0, Vec2::new(150.0, 34.0)), egui::Button::new(RichText::new("Open drawing…").size(15.0)));
                if b.clicked() {
                    self.open_dialog(&ctx);
                }
            }
            if dropping {
                drop_overlay(&painter, rect);
            }
            return;
        }
        if self.pending_fit {
            self.fit(rect);
            self.pending_fit = false;
        }

        // Navigation: wheel/pinch zooms about the cursor; any-button drag pans.
        if let Some(pos) = response.hover_pos() {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = (scroll as f64 * 0.0018).exp() * zoom as f64;
            if (f - 1.0).abs() > 1e-6 {
                let xf = Xf::new(self.view, rect);
                let w = xf.w(pos);
                self.view.scale = (self.view.scale * f).clamp(1e-9, 1e12);
                self.view.center = v2(
                    w.x - (pos.x as f64 - xf.cx) / self.view.scale,
                    w.y + (pos.y as f64 - xf.cy) / self.view.scale,
                );
            }
        }
        if response.dragged() {
            let d = response.drag_delta();
            self.view.center.x -= d.x as f64 / self.view.scale;
            self.view.center.y += d.y as f64 / self.view.scale;
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else if response.hovered() {
            ctx.set_cursor_icon(CursorIcon::Crosshair);
        }

        let mut pointer = response.hover_pos();
        let mut qa_hover = None;
        let mut qa_picks = Vec::new();
        if let Some(qa) = &mut self.qa {
            qa.frames += 1;
            if qa.frames == 2 && qa.zoom > 0.0 && qa.zoom != 1.0 {
                self.view.scale *= qa.zoom;
            }
            if qa.frames == 3 {
                qa_picks = std::mem::take(&mut qa.picks);
            }
            if qa.frames >= 3 {
                qa_hover = qa.hover;
            }
            ctx.request_repaint();
        }
        for w in qa_picks {
            let p = Xf::new(self.view, rect).p(w);
            self.hover = self.pick(rect, p);
            self.click();
        }
        let qa_hover = qa_hover.map(|w| Xf::new(self.view, rect).p(w));
        if pointer.is_none() {
            pointer = qa_hover;
        }
        let xf = Xf::new(self.view, rect);
        self.cursor = pointer.map(|p| xf.w(p));
        self.hover = if response.dragged() || self.loading.is_some() { None } else { pointer.and_then(|p| self.pick(rect, p)) };
        if response.double_clicked() && self.hover.is_none() || response.double_clicked_by(egui::PointerButton::Middle) {
            self.pending_fit = true;
        } else if response.clicked() {
            self.click();
        }

        let ppp = ctx.pixels_per_point();
        let mesh = self.scene_mesh(rect, ppp);
        painter.add(Shape::mesh(mesh));
        if self.settings.show_text {
            self.draw_text(&painter, rect);
        }
        self.draw_overlay(&painter, rect, ppp);
        if let Some(l) = &self.loading {
            loading_text(&painter, rect, &l.path);
        }
        if dropping {
            drop_overlay(&painter, rect);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some((msg, need_dwg)) = self.error.clone() {
            let mut open = true;
            egui::Window::new(if need_dwg { "DWG converter needed" } else { "Couldn't open the drawing" })
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.set_max_width(460.0);
                    if need_dwg {
                        ui.label(RichText::new(&msg).small().color(TEXT_DIM));
                        ui.add_space(4.0);
                        ui.label("DWG is Autodesk's closed format. DXF Viewer opens DWG files by converting them with the free ODA File Converter, which isn't installed yet.");
                        ui.add_space(4.0);
                        ui.label("Install it once (default options), then open the DWG again. Converted files are cached, so they reopen instantly.");
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button(RichText::new("Get ODA File Converter (free)").strong()).clicked() {
                                let _ = std::process::Command::new("explorer").arg(crate::dwg::ODA_URL).spawn();
                            }
                            if ui.button("Close").clicked() {
                                self.error = None;
                            }
                        });
                    } else {
                        ui.label(&msg);
                        if ui.button("Close").clicked() {
                            self.error = None;
                        }
                    }
                });
            if !open {
                self.error = None;
            }
        }
        if self.show_help {
            let mut open = true;
            egui::Window::new("DXF Viewer help").collapsible(false).default_width(440.0).open(&mut open).show(ctx, |ui| {
                ui.label(RichText::new("Measuring").strong());
                ui.label("• Hover to highlight. Near an endpoint, midpoint or center a snap marker appears; click it to pick that point.");
                ui.label("• Click anywhere else on a line, circle, arc or curve to pick the whole item.");
                ui.label("• One item: length / diameter / radius / angle. Two items: the distances between them.");
                ui.label("• Two parallel lines → perpendicular distance. Two circles → center-to-center and edge-to-edge.");
                ui.label("• Click a value in the panel to copy it. A third click starts a new measurement.");
                ui.add_space(6.0);
                ui.label(RichText::new("Navigation").strong());
                ui.label("Wheel: zoom at cursor · Drag (any button): pan · F / double-click empty space: fit · Esc: clear · Ctrl+O: open · Ctrl+F: search this computer · Ctrl+Tab: next drawing · Ctrl+W: close drawing · Ctrl+C: copy main value · Ctrl+Shift+C: copy file path · File menu or right-click a file: show in folder, open with, copy");
                ui.add_space(6.0);
                ui.label(RichText::new("DWG").strong());
                ui.label(match crate::dwg::converter_name() {
                    Some(n) => format!("Converter found: {n}."),
                    None => "No DWG converter installed. DWG files need the free ODA File Converter.".into(),
                });
                ui.add_space(6.0);
                ui.label(RichText::new("Default app").strong());
                ui.label(if self.assoc.ours {
                    "DXF Viewer opens .dxf files when you double-click them.".to_string()
                } else if self.assoc.current.is_empty() {
                    "No app is set to open .dxf files yet.".to_string()
                } else {
                    format!(".dxf files currently open with {}.", self.assoc.current)
                });
                ui.horizontal(|ui| {
                    if ui.button("Make default for .dxf…").on_hover_text("Choose DXF Viewer, then Always").clicked() {
                        self.make_default(ctx);
                    }
                    if ui.button("Windows Default Apps…").on_hover_text("Set .dxf and .dwg in Windows Settings").clicked() {
                        assoc::register();
                        assoc::open_default_apps();
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Updates…").clicked() {
                        self.updater.show = true;
                    }
                });
                ui.label(RichText::new(format!("Version {} · settings in {}", crate::update::VERSION, data_dir().display())).small().color(TEXT_DIM));
            });
            self.show_help &= open;
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            self.tab = Tab::Search;
            self.search.focus();
            self.search.refresh_if_older(ctx, 300);
            return;
        }
        if self.tab == Tab::Viewer && !self.tabs.is_empty() {
            let (close, next, prev) = ctx.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::COMMAND, Key::W),
                    i.consume_key(egui::Modifiers::COMMAND, Key::Tab),
                    i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Tab),
                )
            });
            let n = self.tabs.len();
            if close {
                self.close_tab(self.cur);
                return;
            } else if next {
                self.switch_tab((self.cur + 1) % n);
            } else if prev {
                self.switch_tab((self.cur + n - 1) % n);
            }
        }
        if ctx.memory(|m| m.focused().is_some()) || self.tab == Tab::Search {
            if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::O)) {
                self.open_dialog(ctx);
            }
            return;
        }
        let (open, fit, esc, copy, text) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(Key::O),
                !i.modifiers.command && (i.key_pressed(Key::F) || i.key_pressed(Key::Home)),
                i.key_pressed(Key::Escape),
                i.modifiers.command && i.key_pressed(Key::C) || i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                !i.modifiers.command && i.key_pressed(Key::T),
            )
        });
        if open {
            self.open_dialog(ctx);
        }
        if fit {
            self.pending_fit = true;
        }
        if esc {
            self.sel.clear();
            self.recompute();
        }
        if text {
            self.settings.show_text = !self.settings.show_text;
        }
        let copy_path = ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::C));
        if copy_path && let Some(p) = self.doc.as_ref().map(|d| d.path.display().to_string()) {
            ctx.copy_text(p);
            self.toast("Path copied");
        } else if copy && let Some(row) = self.result.as_ref().and_then(|m| m.rows.iter().find(|r| r.primary)) {
            let v = self.fmt_val(&row.val);
            let v = v.split_whitespace().next().unwrap_or("").to_string();
            self.copy(ctx, v);
        }
    }

    fn install_update(&mut self, ctx: &egui::Context, installer: PathBuf) {
        // Reopen every tab after the update, the current one last so it is shown.
        let mut paths: Vec<PathBuf> = self.tab_paths().into_iter().enumerate().filter(|(i, _)| *i != self.cur).filter_map(|(_, p)| p).collect();
        paths.extend(self.doc.as_ref().map(|d| d.path.clone()));
        if !paths.is_empty() {
            let _ = std::fs::create_dir_all(data_dir());
            let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
            let _ = std::fs::write(data_dir().join("restore.txt"), list.join("\n"));
        } else {
            let _ = std::fs::remove_file(data_dir().join("restore.txt"));
        }
        let mut cmd = std::process::Command::new(installer);
        cmd.arg("/S");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0000_0008 | 0x0000_0200); // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        }
        match cmd.spawn() {
            Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.updater.set_error(format!("Installer could not start: {e}")),
        }
    }
}

/// Reads the drawings to reopen after an update (and forgets them).
pub fn take_restore() -> Vec<PathBuf> {
    let p = data_dir().join("restore.txt");
    let Ok(s) = std::fs::read_to_string(&p) else { return vec![] };
    let _ = std::fs::remove_file(&p);
    s.lines().map(|l| PathBuf::from(l.trim())).filter(|p| p.is_file()).collect()
}

/// One tab in the drawing strip. Returns its response and whether its × was clicked.
fn doc_tab(ui: &mut egui::Ui, i: usize, name: &str, active: bool, closable: bool) -> (egui::Response, bool) {
    let short: String = if name.chars().count() > 30 { format!("{}…", name.chars().take(29).collect::<String>()) } else { name.to_string() };
    let galley = ui.painter().layout_no_wrap(short, FontId::proportional(13.0), if active { TEXT } else { TEXT_DIM });
    let w = galley.size().x + if closable { 44.0 } else { 24.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 31.0), Sense::click());
    let x_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(18.0));
    let x_resp = closable.then(|| ui.interact(x_rect, ui.id().with(("doc-tab-x", i)), Sense::click()));
    let p = ui.painter();
    let fill = if active { CANVAS } else if resp.hovered() { SURFACE } else { Color32::TRANSPARENT };
    p.rect_filled(rect, egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, fill);
    if active {
        p.hline(rect.x_range().shrink(8.0), rect.top() + 1.0, Stroke::new(2.0, ACCENT));
    }
    p.galley(Pos2::new(rect.left() + 12.0, rect.center().y - galley.size().y * 0.5), galley, TEXT);
    let mut x_clicked = false;
    if let Some(x) = x_resp {
        if active || resp.hovered() || x.hovered() {
            if x.hovered() {
                p.circle_filled(x_rect.center(), 9.0, SURFACE_HI);
            }
            let (c, s) = (x_rect.center(), 3.5);
            let st = Stroke::new(1.4, if x.hovered() { TEXT } else { TEXT_DIM });
            p.line_segment([c + Vec2::new(-s, -s), c + Vec2::new(s, s)], st);
            p.line_segment([c + Vec2::new(-s, s), c + Vec2::new(s, -s)], st);
        }
        x_clicked = x.clicked();
    }
    (resp, x_clicked)
}

fn acad_version(v: &str) -> String {
    let name = match v {
        "AC1009" => "R12",
        "AC1012" => "R13",
        "AC1014" => "R14",
        "AC1015" => "2000",
        "AC1018" => "2004",
        "AC1021" => "2007",
        "AC1024" => "2010",
        "AC1027" => "2013",
        "AC1032" => "2018+",
        _ => return v.to_string(),
    };
    format!("AutoCAD {name} DXF")
}

fn loading_text(painter: &egui::Painter, rect: Rect, path: &Path) {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let r = Rect::from_center_size(rect.center(), Vec2::new(360.0, 44.0));
    painter.rect_filled(r, 8.0, LABEL_BG);
    painter.text(r.center(), Align2::CENTER_CENTER, format!("Loading {name}…"), FontId::proportional(15.0), Color32::WHITE);
}

fn drop_overlay(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect.shrink(8.0), 10.0, ACCENT.gamma_multiply(0.12));
    painter.rect_stroke(rect.shrink(8.0), 10.0, Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
    painter.text(rect.center(), Align2::CENTER_CENTER, "Drop to open", FontId::proportional(22.0), Color32::WHITE);
}

fn snap_marker(painter: &egui::Painter, p: Pos2, kind: SnapKind, color: Color32, filled: bool) {
    let s = Stroke::new(2.0, color);
    let r = 6.0;
    match kind {
        SnapKind::End => {
            let rr = Rect::from_center_size(p, Vec2::splat(2.0 * r));
            if filled {
                painter.rect_filled(rr, 0.0, color.gamma_multiply(0.5));
            }
            painter.rect_stroke(rr, 0.0, s, egui::StrokeKind::Middle);
        }
        SnapKind::Mid => {
            let pts = vec![p + Vec2::new(0.0, -r - 1.0), p + Vec2::new(r + 1.0, r), p + Vec2::new(-r - 1.0, r)];
            painter.add(Shape::convex_polygon(pts, if filled { color.gamma_multiply(0.5) } else { Color32::TRANSPARENT }, s));
        }
        SnapKind::Center => {
            if filled {
                painter.circle_filled(p, r, color.gamma_multiply(0.5));
            }
            painter.circle_stroke(p, r, s);
            painter.line_segment([p - Vec2::X * (r + 4.0), p + Vec2::X * (r + 4.0)], Stroke::new(1.0, color));
            painter.line_segment([p - Vec2::Y * (r + 4.0), p + Vec2::Y * (r + 4.0)], Stroke::new(1.0, color));
        }
        SnapKind::Node => {
            painter.line_segment([p + Vec2::new(-r, -r), p + Vec2::new(r, r)], s);
            painter.line_segment([p + Vec2::new(-r, r), p + Vec2::new(r, -r)], s);
        }
    }
}

// ------------------------------------------------------------------------------------- tessellation

/// Liang–Barsky clip of a screen-space segment (f64) to `r`.
fn clip_seg(a: (f64, f64), b: (f64, f64), r: Rect) -> Option<((f64, f64), (f64, f64))> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [
        (-dx, a.0 - r.min.x as f64),
        (dx, r.max.x as f64 - a.0),
        (-dy, a.1 - r.min.y as f64),
        (dy, r.max.y as f64 - a.1),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(((a.0 + dx * t0, a.1 + dy * t0), (a.0 + dx * t1, a.1 + dy * t1)))
}

/// Anti-aliased line segment as a feathered quad strip.
fn seg(mesh: &mut Mesh, a: (f64, f64), b: (f64, f64), width: f32, color: Color32, feather: f32, clip: Rect) {
    let Some((a, b)) = clip_seg(a, b, clip) else { return };
    let (a, b) = (Pos2::new(a.0 as f32, a.1 as f32), Pos2::new(b.0 as f32, b.1 as f32));
    let d = b - a;
    let len = d.length();
    let dir = if len > 1e-6 { d / len } else { Vec2::X };
    let n = dir.rot90();
    let (a, b) = (a - dir * (feather * 0.5), b + dir * (feather * 0.5));
    let hw_out = (width + feather) * 0.5;
    let hw_in = (width - feather) * 0.5;
    let uv = egui::epaint::WHITE_UV;
    let t = Color32::TRANSPARENT;
    let i = mesh.vertices.len() as u32;
    let v = |pos: Pos2, color: Color32| Vertex { pos, uv, color };
    if hw_in <= 0.0 {
        let c = if width < feather { color.gamma_multiply(width / feather) } else { color };
        mesh.vertices.extend([
            v(a - n * hw_out, t),
            v(a, c),
            v(a + n * hw_out, t),
            v(b - n * hw_out, t),
            v(b, c),
            v(b + n * hw_out, t),
        ]);
        mesh.indices.extend([i, i + 1, i + 4, i, i + 4, i + 3, i + 1, i + 2, i + 5, i + 1, i + 5, i + 4]);
    } else {
        mesh.vertices.extend([
            v(a - n * hw_out, t),
            v(a - n * hw_in, color),
            v(a + n * hw_in, color),
            v(a + n * hw_out, t),
            v(b - n * hw_out, t),
            v(b - n * hw_in, color),
            v(b + n * hw_in, color),
            v(b + n * hw_out, t),
        ]);
        for k in 0..3 {
            mesh.indices.extend([i + k, i + k + 1, i + k + 5, i + k, i + k + 5, i + k + 4]);
        }
    }
}

fn draw_prim(mesh: &mut Mesh, prim: &Prim, xf: &Xf, width: f32, color: Color32, feather: f32, clip: Rect) {
    match prim {
        Prim::Line { a, b } => seg(mesh, xf.s(*a), xf.s(*b), width, color, feather, clip),
        Prim::Arc { c, r, a0, a1 } => {
            let rs = r * xf.scale;
            if rs < 0.35 {
                let p = xf.s(*c);
                seg(mesh, (p.0 - 0.5, p.1), (p.0 + 0.5, p.1), width, color, feather, clip);
                return;
            }
            let step = 2.0 * (1.0 - (0.25 / rs).min(1.0)).acos();
            let n = ((a1 - a0) / step.max(1e-6)).ceil().clamp(3.0, 8192.0) as usize;
            let mut prev = xf.s(*c + V2::polar(*a0) * *r);
            for i in 1..=n {
                let p = xf.s(*c + V2::polar(a0 + (a1 - a0) * i as f64 / n as f64) * *r);
                seg(mesh, prev, p, width, color, feather, clip);
                prev = p;
            }
        }
        Prim::Ellipse { c, u, v, t0, t1 } => {
            let rs = u.len().max(v.len()) * xf.scale;
            let step = 2.0 * (1.0 - (0.25 / rs.max(0.35)).min(1.0)).acos();
            let n = ((t1 - t0) / step.max(1e-6)).ceil().clamp(3.0, 8192.0) as usize;
            let mut prev = xf.s(Prim::ellipse_at(*c, *u, *v, *t0));
            for i in 1..=n {
                let p = xf.s(Prim::ellipse_at(*c, *u, *v, t0 + (t1 - t0) * i as f64 / n as f64));
                seg(mesh, prev, p, width, color, feather, clip);
                prev = p;
            }
        }
        Prim::Poly { pts, closed } => {
            for w in pts.windows(2) {
                seg(mesh, xf.s(w[0]), xf.s(w[1]), width, color, feather, clip);
            }
            if *closed && pts.len() > 2 {
                seg(mesh, xf.s(pts[pts.len() - 1]), xf.s(pts[0]), width, color, feather, clip);
            }
        }
        Prim::Point { p } => {
            let s = xf.s(*p);
            let r = 2.0;
            seg(mesh, (s.0 - r, s.1), (s.0 + r, s.1), width, color, feather, clip);
            seg(mesh, (s.0, s.1 - r), (s.0, s.1 + r), width, color, feather, clip);
        }
        Prim::Text(_) => {}
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.updater.tick(&ctx);
        self.poll_loading(&ctx);
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped {
            self.open(p, &ctx);
        }
        // Files opened while this window was already running (double-click, Open with…).
        let handed: Vec<Vec<PathBuf>> = self.incoming.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for files in handed {
            for p in files {
                self.open(p, &ctx);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.shortcuts(&ctx);
        if let Some(qa) = &mut self.qa {
            let started = *qa.started.get_or_insert_with(Instant::now);
            if qa.show_updates {
                self.updater.show = true;
            }
            if let Some(q) = qa.search.take() {
                self.tab = Tab::Search;
                self.search.set_query(&q);
                if let Some(v) = qa.view.take().and_then(|v| crate::search::ViewMode::parse(&v)) {
                    self.search.set_view(v);
                }
            }
            if self.tab == Tab::Search {
                self.search.qa_preview_first();
            }
            if self.doc.is_none() && self.loading.is_none() {
                qa.frames += 1; // no canvas frames without a drawing
            }
            let waited = started.elapsed().as_secs_f64() >= qa.wait;
            let shot = ctx.input(|i| {
                i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None })
            });
            if let Some(image) = shot {
                if let Err(e) = save_png(&qa.out, &image) {
                    eprintln!("QA screenshot failed: {e}");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if qa.frames >= 8 && waited && !qa.requested {
                qa.requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            ctx.request_repaint();
        }

        let title = match &self.doc {
            Some(d) => format!("{} — DXF Viewer", d.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
            None => "DXF Viewer".into(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        if self.assoc_checked.elapsed() > Duration::from_secs(2) {
            self.assoc = assoc::status(".dxf");
            self.assoc_checked = Instant::now();
        }
        if !self.assoc.ours {
            ctx.request_repaint_after(Duration::from_secs(2));
        }

        self.top_bar(ui);
        if self.tab == Tab::Search {
            if let Some(p) = self.search.ui(ui) {
                self.open(p, &ctx);
            }
        } else {
            self.doc_tabs(ui);
            self.status_bar(ui);
            self.side_panel(ui);
            egui::CentralPanel::default().frame(egui::Frame::new().fill(CANVAS)).show(ui, |ui| self.canvas(ui));
        }
        self.dialogs(&ctx);
        if let Some(installer) = self.updater.window(&ctx) {
            self.install_update(&ctx, installer);
        }
        if let Some((_, t)) = &self.toast
            && t.elapsed() < Duration::from_secs(3)
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if self.settings != self.saved_settings {
            self.settings.save();
            self.saved_settings = self.settings.clone();
        }
    }
}
