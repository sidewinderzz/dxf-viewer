use crate::theme::*;
use crate::update::{Updater, data_dir};
use crate::viewer::{self, Doc, DocState, LoadErr, MeasureSettings, Measurer, Unit, load_file};
use crate::{assoc, search::Search};
use eframe::egui::{self, Align2, Color32, FontId, Key, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------------------------- settings

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Settings {
    /// Units, decimals, text and unitless files (same keys as before the measuring view moved
    /// into the library, so old settings files keep working).
    #[serde(flatten)]
    m: MeasureSettings,
    recent: Vec<PathBuf>,
    /// Colour theme id ("navy" is DXF Viewer's own look).
    theme: String,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { m: MeasureSettings::default(), recent: vec![], theme: "navy".into() }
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

struct Loaded {
    path: PathBuf,
    result: Result<crate::dxf::Drawing, LoadErr>,
    ms: f64,
}

struct Loading {
    path: PathBuf,
    rx: mpsc::Receiver<Loaded>,
}

fn same_file(a: &Path, b: &Path) -> bool {
    a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
}

// ------------------------------------------------------------------------------------- app

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Search,
    Viewer,
}

pub struct App {
    tab: Tab,
    /// Open drawings, in tab order; tabs[cur] is None because its state is in `v`.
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
    /// The measuring view showing the active drawing (shared with Nestor Control's picker).
    v: Measurer,
    loading: Option<Loading>,
    error: Option<(String, bool)>,
    settings: Settings,
    saved_settings: Settings,
    updater: Updater,
    show_help: bool,
    logo: Option<egui::TextureHandle>,
    title: String,
    /// The Nestor picker, only for scripted screenshots.
    qa_picker: Option<crate::picker::Picker>,
    pub qa: Option<Qa>,
}

/// Scripted screenshot mode for automated visual checks (`--qa-shot out.png --qa-pick x,y …`).
#[derive(Default)]
pub struct Qa {
    pub out: PathBuf,
    /// World coordinates to click, in order.
    pub picks: Vec<crate::geom::V2>,
    /// World coordinate to hover after the picks.
    pub hover: Option<crate::geom::V2>,
    /// Extra zoom factor about the drawing center after fitting.
    pub zoom: f64,
    /// Seconds to wait before the screenshot (e.g. to let the update check finish).
    pub wait: f64,
    pub show_updates: bool,
    /// Start in the Search tab with this query (preview pane shows the first result).
    pub search: Option<String>,
    pub view: Option<String>,
    /// Theme id to show (`--qa-theme cupertino`).
    pub theme: Option<String>,
    /// Show the Nestor "Add parts" picker over the window (`--qa-picker query`).
    pub picker: Option<String>,
    frames: u32,
    requested: bool,
    started: Option<Instant>,
}

impl Qa {
    pub fn new(out: PathBuf, picks: Vec<crate::geom::V2>, hover: Option<crate::geom::V2>, zoom: f64) -> Self {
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
        let settings = Settings::load();
        crate::theme::use_theme(ctx, &settings.theme);
        let logo = ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_unmultiplied([64, 64], LOGO_RGBA),
            egui::TextureOptions::LINEAR,
        );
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
            v: Measurer::new(settings.m.clone()),
            loading: None,
            error: None,
            saved_settings: settings.clone(),
            settings,
            updater: Updater::new(),
            show_help: false,
            logo: Some(logo),
            title: String::new(),
            qa_picker: None,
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

    fn make_default(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        if self.picker_open.swap(true, Ordering::AcqRel) {
            return;
        }
        assoc::register();
        let sample = match &self.v.doc {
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
        if let Some(dir) = self.v.doc.as_ref().and_then(|d| d.path.parent()).or_else(|| self.settings.recent.first().and_then(|p| p.parent())) {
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
                            self.v.settings.display = if code == 1 { Unit::In } else { Unit::Mm };
                        }
                        self.add_tab(Doc::new(done.path, d, done.ms));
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

    /// Shows the drawing in tab `i`.
    fn switch_tab(&mut self, i: usize) {
        self.tab = Tab::Viewer;
        if i >= self.tabs.len() || i == self.cur {
            return;
        }
        let s = self.v.stash();
        self.tabs[self.cur] = Some(s);
        let next = self.tabs[i].take().unwrap_or_default();
        self.cur = i;
        self.v.unstash(next);
    }

    /// A freshly loaded drawing gets its own tab (or refreshes its existing one).
    fn add_tab(&mut self, doc: Doc) {
        if let Some(i) = self.tab_index_of(&doc.path) {
            self.switch_tab(i);
        } else {
            if !self.tabs.is_empty() {
                let s = self.v.stash();
                self.tabs[self.cur] = Some(s);
            }
            self.tabs.push(None);
            self.cur = self.tabs.len() - 1;
        }
        self.v.show(doc);
        self.tab = Tab::Viewer;
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .exact_size(40.0)
            .frame(egui::Frame::new().fill(PANEL_DARK()).inner_margin(6))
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
                        let b = egui::Button::new(RichText::new(label).size(14.5).family(semibold()).color(if on { TEXT() } else { TEXT_DIM() }))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(64.0, 30.0));
                        let resp = ui.add(b);
                        if on {
                            let r = resp.rect;
                            ui.painter().hline(r.x_range().shrink(10.0), r.bottom() + 1.0, Stroke::new(2.0, ACCENT()));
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
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.right_buttons(ui));
                        return;
                    }
                    let doc_path = self.v.doc.as_ref().map(|d| d.path.display().to_string());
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
                        self.v.set_toast(m);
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
                        self.v.pending_fit = true;
                    }
                    if ui.add_enabled(!self.v.sel.is_empty(), egui::Button::new("Clear")).on_hover_text("Clear the measurement (Esc)").clicked() {
                        self.v.clear();
                    }
                    if let Some(path) = doc_path {
                        for target in crate::send::targets().into_iter().filter(|t| t.accepts(&path)) {
                            if ui.button(format!("Send to {}", target.name)).on_hover_text(format!("Add this drawing to {}'s inbox", target.name)).clicked() {
                                let msg = crate::search::send_message(&target, &path);
                                self.v.set_toast(msg);
                            }
                        }
                    }
                    ui.separator();
                    viewer::units_controls(ui, &mut self.v.settings);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.right_buttons(ui));
                });
            });
    }

    /// Help, Theme, update and default-app buttons on the right of the top bar.
    fn right_buttons(&mut self, ui: &mut egui::Ui) {
        if ui.button("Help").clicked() {
            self.show_help = !self.show_help;
        }
        let mut pick = None;
        ui.menu_button("Theme", |ui| {
            ui.set_min_width(220.0);
            egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                for (i, t) in crate::theme::themes().iter().enumerate() {
                    if i == 1 {
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(28.0, 14.0), Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(Rect::from_min_size(r.min, Vec2::new(14.0, 14.0)), 3.0, t.pal.panel);
                        p.rect_filled(Rect::from_min_size(r.min + Vec2::new(14.0, 0.0), Vec2::new(14.0, 14.0)), 3.0, t.pal.accent);
                        p.rect_stroke(r, 3.0, Stroke::new(1.0, BORDER_HI()), egui::StrokeKind::Inside);
                        let label = if t.id == self.settings.theme { RichText::new(&t.name).color(ACCENT_TEXT()).strong() } else { RichText::new(&t.name) };
                        if ui.selectable_label(t.id == self.settings.theme, label).clicked() {
                            pick = Some(t.id.clone());
                            ui.close();
                        }
                    });
                }
            });
        })
        .response
        .on_hover_text("Colour theme (the same themes as Nestor Control)");
        if let Some(id) = pick {
            crate::theme::use_theme(ui.ctx(), &id);
            self.settings.theme = id;
        }
        self.updater.chip(ui);
        self.default_chip(ui);
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status")
            .exact_size(30.0)
            .frame(egui::Frame::new().fill(PANEL_DARK()).inner_margin(4))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    self.v.status_line(ui);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(msg) = self.v.fresh_toast() {
                            ui.label(RichText::new(msg).color(ACCENT_TEXT()));
                        } else {
                            ui.label(
                                RichText::new("Click points/edges to measure · drag to pan · wheel to zoom · F fit · Esc clear")
                                    .color(TEXT_DIM()),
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
            .frame(egui::Frame::new().fill(PANEL()).inner_margin(10))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| self.v.side_sections(ui));
            });
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let dropping = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let busy = self.loading.as_ref().map(|l| l.path.clone());
        let resp = self.v.canvas(ui, busy.as_deref());
        let rect = resp.rect;
        let painter = ui.painter_at(rect);
        if self.v.doc.is_none() && busy.is_none() {
            if let Some(logo) = &self.logo {
                let r = Rect::from_center_size(rect.center() - Vec2::Y * 70.0, Vec2::splat(96.0));
                painter.image(logo.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            painter.text(rect.center(), Align2::CENTER_CENTER, "Open a DXF or DWG drawing", FontId::new(20.0, semibold()), TEXT());
            painter.text(
                rect.center() + Vec2::Y * 26.0,
                Align2::CENTER_CENTER,
                "Ctrl+O, the button below, or drop a file onto this window",
                FontId::proportional(14.0),
                TEXT_DIM(),
            );
            let b = ui.put(Rect::from_center_size(rect.center() + Vec2::Y * 70.0, Vec2::new(150.0, 34.0)), egui::Button::new(RichText::new("Open drawing…").size(15.0)));
            if b.clicked() {
                self.open_dialog(&ctx);
            }
        }
        if dropping {
            viewer::drop_overlay(&painter, rect);
        }
    }

    fn tab_paths(&self) -> Vec<Option<PathBuf>> {
        (0..self.tabs.len())
            .map(|i| {
                let doc = if i == self.cur { self.v.doc.as_ref() } else { self.tabs[i].as_ref().and_then(|s| s.doc.as_ref()) };
                doc.map(|d| d.path.clone())
            })
            .collect()
    }
    fn tab_index_of(&self, path: &Path) -> Option<usize> {
        self.tab_paths().iter().position(|p| p.as_deref().is_some_and(|p| same_file(p, path)))
    }
    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        if i == self.cur {
            drop(self.v.stash());
            if self.tabs.is_empty() {
                self.cur = 0;
                self.tab = Tab::Search;
                return;
            }
            self.cur = i.min(self.tabs.len() - 1);
            let next = self.tabs[self.cur].take().unwrap_or_default();
            self.v.unstash(next);
        } else if i < self.cur {
            self.cur -= 1;
        }
    }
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
            .frame(egui::Frame::new().fill(PANEL_DARK()).inner_margin(egui::Margin { left: 8, right: 8, top: 5, bottom: 0 }))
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
                                    let label = if i == self.cur { RichText::new(&name).color(ACCENT()) } else { RichText::new(&name) };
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
        let b = egui::Button::new(RichText::new("Make default for .dxf").color(WARN())).stroke(Stroke::new(1.0, WARN().gamma_multiply(0.6)));
        if ui.add_enabled(!busy, b).on_hover_text(tip).clicked() {
            self.make_default(ui.ctx());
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
                        ui.label(RichText::new(&msg).small().color(TEXT_DIM()));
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
                ui.label(RichText::new(format!("Version {} · settings in {}", crate::update::VERSION, data_dir().display())).small().color(TEXT_DIM()));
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
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::O)) {
            self.open_dialog(ctx);
        }
        if ctx.memory(|m| m.focused().is_some()) || self.tab == Tab::Search {
            return;
        }
        self.v.shortcuts(ctx);
    }

    fn install_update(&mut self, ctx: &egui::Context, installer: PathBuf) {
        // Reopen every tab after the update, the current one last so it is shown.
        let mut paths: Vec<PathBuf> = self.tab_paths().into_iter().enumerate().filter(|(i, _)| *i != self.cur).filter_map(|(_, p)| p).collect();
        paths.extend(self.v.doc.as_ref().map(|d| d.path.clone()));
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
    }}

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
    let galley = ui.painter().layout_no_wrap(short, FontId::proportional(13.0), if active { TEXT() } else { TEXT_DIM() });
    let w = galley.size().x + if closable { 44.0 } else { 24.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 31.0), Sense::click());
    let x_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(18.0));
    let x_resp = closable.then(|| ui.interact(x_rect, ui.id().with(("doc-tab-x", i)), Sense::click()));
    let p = ui.painter();
    let fill = if active { CANVAS() } else if resp.hovered() { SURFACE() } else { Color32::TRANSPARENT };
    p.rect_filled(rect, egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, fill);
    if active {
        p.hline(rect.x_range().shrink(8.0), rect.top() + 1.0, Stroke::new(2.0, ACCENT()));
    }
    p.galley(Pos2::new(rect.left() + 12.0, rect.center().y - galley.size().y * 0.5), galley, TEXT());
    let mut x_clicked = false;
    if let Some(x) = x_resp {
        if active || resp.hovered() || x.hovered() {
            if x.hovered() {
                p.circle_filled(x_rect.center(), 9.0, SURFACE_HI());
            }
            let (c, s) = (x_rect.center(), 3.5);
            let st = Stroke::new(1.4, if x.hovered() { TEXT() } else { TEXT_DIM() });
            p.line_segment([c + Vec2::new(-s, -s), c + Vec2::new(s, s)], st);
            p.line_segment([c + Vec2::new(-s, s), c + Vec2::new(s, -s)], st);
        }
        x_clicked = x.clicked();
    }
    (resp, x_clicked)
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
            qa.frames += 1;
            if qa.frames == 1 {
                if let Some(t) = qa.theme.take() {
                    crate::theme::use_theme(&ctx, &t);
                }
                self.v.qa = Some(viewer::QaView::new(qa.zoom, std::mem::take(&mut qa.picks), qa.hover));
            }
            if qa.frames == 30
                && let Some(q) = qa.picker.take()
            {
                let mut p = crate::picker::Picker::new(&ctx);
                p.qa(&ctx, &q, 2);
                self.qa_picker = Some(p);
            }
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
            let waited = started.elapsed().as_secs_f64() >= qa.wait;
            let shot = ctx.input(|i| {
                i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None })
            });
            if let Some(image) = shot {
                if let Err(e) = save_png(&qa.out, &image) {
                    eprintln!("QA screenshot failed: {e}");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if qa.frames >= 8 && waited && self.loading.is_none() && !qa.requested {
                qa.requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            ctx.request_repaint();
        }

        let title = match &self.v.doc {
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
            egui::CentralPanel::default().frame(egui::Frame::new().fill(CANVAS())).show(ui, |ui| self.canvas(ui));
        }
        self.dialogs(&ctx);
        if let Some(p) = &mut self.qa_picker
            && p.show_modal(&ctx, "Add parts").is_some()
        {
            self.qa_picker = None;
        }
        if let Some(installer) = self.updater.window(&ctx) {
            self.install_update(&ctx, installer);
        }
        if self.v.fresh_toast().is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.settings.m = self.v.settings.clone();
        if self.settings != self.saved_settings {
            self.settings.save();
            self.saved_settings = self.settings.clone();
        }
    }
}
