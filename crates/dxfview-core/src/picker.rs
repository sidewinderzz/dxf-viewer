//! "Add parts" picker for the Nestor apps: DXF Viewer's whole-computer search with tick boxes
//! and quantities, every part type Nestor takes (DXF, DWG, STEP, cutting programs), the
//! measuring view, and a way out to the normal Windows file picker. The host app draws it
//! inside its own popup window and acts on the `Outcome`.

use crate::search::Search;
use crate::theme::*;
use crate::viewer::{self, Doc, LoadErr, MeasureSettings, Measurer};
use eframe::egui::{self, RichText, Stroke, Vec2};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

/// What the person chose.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Files to add, with how many of each, in the order they were picked.
    Add(Vec<(PathBuf, u32)>),
    Cancel,
    /// "Use Windows file picker…": close this and show the normal Windows dialog.
    UseWindows,
}

struct Measure {
    v: Measurer,
    path: PathBuf,
    loading: Option<mpsc::Receiver<Result<Doc, String>>>,
    error: Option<String>,
}

pub struct Picker {
    search: Search,
    measure: Option<Measure>,
    settings: MeasureSettings,
}

impl Picker {
    pub fn new(ctx: &egui::Context) -> Self {
        Picker { search: Search::picker(ctx), measure: None, settings: MeasureSettings::default() }
    }

    /// Call each time the popup opens: clears the ticks, focuses the search box and refreshes
    /// an index older than five minutes.
    pub fn reopen(&mut self, ctx: &egui::Context) {
        self.search.ticked.clear();
        self.measure = None;
        self.search.focus();
        self.search.refresh_if_older(ctx, 300);
    }

    /// Scripted screenshots: search for `q` and tick the first `n` results.
    pub fn qa(&mut self, ctx: &egui::Context, q: &str, n: usize) {
        let (q, measure) = match q.strip_prefix("measure:") {
            Some(q) => (q, true),
            None => (q, false),
        };
        self.search.set_query(q);
        self.search.qa_tick_first(n);
        if measure && let Some(p) = self.search.ticked.first().map(|t| t.0.clone()) {
            self.start_measure(ctx, PathBuf::from(p));
        }
    }

    /// The picker as a popup over the host window (dimmed backdrop, title bar with a close
    /// button). Esc or ✕ cancels.
    pub fn show_modal(&mut self, ctx: &egui::Context, title: &str) -> Option<Outcome> {
        let screen = ctx.content_rect();
        let size = Vec2::new((screen.width() - 80.0).clamp(560.0, 1240.0), (screen.height() - 70.0).clamp(400.0, 820.0));
        let frame = egui::Frame::new().fill(PANEL()).stroke(Stroke::new(1.0, BORDER_HI())).corner_radius(12).inner_margin(0);
        let mut out = None;
        egui::Modal::new(egui::Id::new("dxfview-picker")).frame(frame).backdrop_color(egui::Color32::from_black_alpha(110)).show(ctx, |ui| {
            ui.set_min_size(size);
            ui.set_max_size(size);
            egui::Panel::top("picker-title").frame(egui::Frame::new().fill(PANEL_DARK()).inner_margin(egui::Margin { left: 14, right: 8, top: 8, bottom: 8 }).corner_radius(egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 })).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(15.0).strong().color(TEXT()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new("×").size(18.0)).frame(false)).on_hover_text("Close (Esc)").clicked() {
                            out = Some(Outcome::Cancel);
                        }
                    });
                });
            });
            if let Some(o) = self.ui(ui) {
                out = Some(o);
            }
        });
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.measure.is_none() && !ctx.memory(|m| m.focused().is_some());
        if esc {
            out = Some(Outcome::Cancel);
        }
        out
    }

    fn picked(&self) -> Vec<(PathBuf, u32)> {
        self.search.ticked.iter().map(|(p, q)| (PathBuf::from(p), *q)).collect()
    }

    /// Everything ticked plus `path` (which keeps its quantity if already ticked).
    fn picked_with(&self, path: &str) -> Vec<(PathBuf, u32)> {
        let mut v = self.picked();
        if self.search.qty_of(path).is_none() {
            v.push((PathBuf::from(path), 1));
        }
        v
    }

    fn start_measure(&mut self, ctx: &egui::Context, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        let (p, ctx2) = (path.clone(), ctx.clone());
        std::thread::spawn(move || {
            let t = Instant::now();
            let r = match viewer::load_file(&p) {
                Ok(d) => Ok(Doc::new(p, d, t.elapsed().as_secs_f64() * 1000.0)),
                Err(LoadErr::Msg(m)) => Err(m),
                Err(LoadErr::NeedDwgConverter) => {
                    Err("Measuring a DWG needs the free ODA File Converter (DXF Viewer > Help shows where to get it). You can still add it.".into())
                }
            };
            let _ = tx.send(r);
            ctx2.request_repaint();
        });
        let mut v = Measurer::new(self.settings.clone());
        v.doc = None;
        self.measure = Some(Measure { v, path, loading: Some(rx), error: None });
    }

    /// Draws the picker filling `ui`. Returns what the person chose once they are done.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<Outcome> {
        let ctx = ui.ctx().clone();
        let mut out = None;
        self.footer(ui, &mut out);
        if let Some(m) = &mut self.measure {
            if let Some(rx) = &m.loading
                && let Ok(r) = rx.try_recv()
            {
                m.loading = None;
                match r {
                    Ok(doc) => {
                        if let Some(code) = Some(doc.d.insunits).filter(|c| *c == 1 || *c == 4) {
                            m.v.settings.display = if code == 1 { viewer::Unit::In } else { viewer::Unit::Mm };
                        }
                        m.v.show(doc);
                    }
                    Err(e) => m.error = Some(e),
                }
            }
            let path = m.path.display().to_string();
            let mut back = false;
            egui::Panel::top("picker-measure-bar").frame(egui::Frame::new().fill(PANEL()).inner_margin(egui::Margin::symmetric(12, 8))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("‹ Back to files").clicked() {
                        back = true;
                    }
                    ui.label(RichText::new(m.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).strong());
                    ui.separator();
                    viewer::units_controls(ui, &mut m.v.settings);
                    if ui.button("Fit").on_hover_text("Zoom to the whole drawing (F)").clicked() {
                        m.v.pending_fit = true;
                    }
                    if ui.add_enabled(!m.v.sel.is_empty(), egui::Button::new("Clear")).on_hover_text("Clear the measurement (Esc)").clicked() {
                        m.v.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = egui::Button::new(RichText::new("Add this part").strong().color(ON_ACCENT())).fill(ACCENT()).stroke(Stroke::NONE);
                        if ui.add(b).on_hover_text("Add this part (and anything else ticked)").clicked() {
                            out = Some(Outcome::Add(Vec::new()));
                        }
                    });
                });
            });
            if matches!(out, Some(Outcome::Add(ref v)) if v.is_empty()) {
                out = Some(Outcome::Add(self.picked_with(&path)));
                return out;
            }
            let m = self.measure.as_mut().unwrap();
            egui::Panel::bottom("picker-measure-status").exact_size(26.0).frame(egui::Frame::new().fill(PANEL_DARK()).inner_margin(4)).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    m.v.status_line(ui);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tip = m.v.fresh_toast().map(str::to_string).unwrap_or_else(|| "Click points or edges to measure · drag to pan · wheel to zoom".into());
                        ui.label(RichText::new(tip).color(TEXT_DIM()));
                    });
                });
            });
            if m.v.doc.is_some() {
                egui::Panel::right("picker-measure-side")
                    .default_size(300.0)
                    .size_range(240.0..=480.0)
                    .resizable(true)
                    .frame(egui::Frame::new().fill(PANEL()).inner_margin(10))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| m.v.side_sections(ui));
                    });
            }
            egui::CentralPanel::default().frame(egui::Frame::new().fill(CANVAS())).show(ui, |ui| {
                let busy = m.loading.is_some().then(|| m.path.clone());
                let resp = m.v.canvas(ui, busy.as_deref());
                if let Some(e) = &m.error {
                    ui.painter_at(resp.rect).text(resp.rect.center(), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(15.0), TEXT_DIM());
                }
            });
            if !ctx.memory(|mem| mem.focused().is_some()) {
                m.v.shortcuts(&ctx);
            }
            self.settings = m.v.settings.clone();
            if back {
                self.measure = None;
            }
            return out;
        }
        if let Some(p) = self.search.ui(ui) {
            // Double-click or Enter: add it (with anything already ticked) right away.
            out = Some(Outcome::Add(self.picked_with(&p.display().to_string())));
        }
        if let Some(p) = self.search.measure_request.take() {
            self.start_measure(&ctx, PathBuf::from(p));
        }
        out
    }

    fn footer(&mut self, ui: &mut egui::Ui, out: &mut Option<Outcome>) {
        egui::Panel::bottom("picker-footer").frame(egui::Frame::new().fill(PANEL_DARK()).inner_margin(egui::Margin::symmetric(12, 9))).show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.link(RichText::new("Use Windows file picker…").color(ACCENT_TEXT())).on_hover_text("Close this and pick files with the normal Windows dialog").clicked() {
                    *out = Some(Outcome::UseWindows);
                }
                ui.label(RichText::new("·").color(TEXT_DIM()));
                self.search.locations_menu(ui);
                self.search.scan_status(ui, true);
                self.search.toast_label(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let files = self.search.ticked.len();
                    let pcs: u32 = self.search.ticked.iter().map(|t| t.1).sum();
                    let label = match (files, pcs as usize) {
                        (0, _) => "Add parts".to_string(),
                        (1, 1) => "Add 1 part".to_string(),
                        (f, p) if f == p => format!("Add {f} parts"),
                        (f, p) => format!("Add {f} parts ({p} pcs)"),
                    };
                    let b = egui::Button::new(RichText::new(label).size(14.0).strong().color(if files > 0 { ON_ACCENT() } else { TEXT_DIM() }))
                        .fill(if files > 0 { ACCENT() } else { SURFACE() })
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(120.0, 32.0));
                    if ui.add_enabled(files > 0, b).clicked() {
                        *out = Some(Outcome::Add(self.picked()));
                    }
                    if ui.add(egui::Button::new("Cancel").min_size(Vec2::new(0.0, 32.0))).clicked() {
                        *out = Some(Outcome::Cancel);
                    }
                    let hint = if files == 0 { "Tick files to add · double-click adds one right away".to_string() } else { format!("{files} picked · double-click adds one right away") };
                    ui.label(RichText::new(hint).color(TEXT_DIM()));
                });
            });
        });
    }
}
