//! The measuring view: one open drawing with pan/zoom, snap markers and click-two-things
//! measuring, plus its side-panel sections (measure results, drawing info, layers). DXF Viewer's
//! Viewer tab and Nestor Control's picker both show it.

use crate::dxf::{self, Drawing, Prim};
use crate::geom::*;
use crate::measure::{self, Geo, Measurement, Val, Viz};
use crate::theme::*;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Key, Pos2, Rect, RichText, Sense, Shape, Stroke, Vec2,
    epaint::{Mesh, TextShape, Vertex},
};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------------------------- settings

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Unit {
    Mm,
    In,
}
impl Unit {
    pub fn mm(self) -> f64 {
        match self {
            Unit::Mm => 1.0,
            Unit::In => 25.4,
        }
    }
    pub fn suffix(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::In => "in",
        }
    }
}


/// How measurements are shown. Saved by the host app (DXF Viewer keeps them in settings.json).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct MeasureSettings {
    pub display: Unit,
    pub decimals_mm: usize,
    pub decimals_in: usize,
    pub show_text: bool,
    /// How to read files that do not declare units ($INSUNITS = 0).
    pub unitless_as: Unit,
}
impl Default for MeasureSettings {
    fn default() -> Self {
        MeasureSettings { display: Unit::Mm, decimals_mm: 3, decimals_in: 4, show_text: true, unitless_as: Unit::Mm }
    }
}

// ------------------------------------------------------------------------------------- loading


pub enum LoadErr {
    Msg(String),
    NeedDwgConverter,
}

/// Reads a DXF, or a DWG through the ODA converter. Slow for big files: call it off the UI thread.
pub fn load_file(path: &Path) -> Result<Drawing, LoadErr> {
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

static NEXT_DOC_ID: AtomicU64 = AtomicU64::new(1);

pub struct Doc {
    pub path: PathBuf,
    pub d: Drawing,
    /// Load time in milliseconds.
    pub ms: f64,
    id: u64,
}
impl Doc {
    pub fn new(path: PathBuf, d: Drawing, ms: f64) -> Self {
        Doc { path, d, ms, id: NEXT_DOC_ID.fetch_add(1, Ordering::Relaxed) }
    }
}

// ------------------------------------------------------------------------------------- view

#[derive(Clone, Copy)]
pub struct View {
    pub center: V2,
    /// Screen points per drawing unit.
    pub scale: f64,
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
pub enum SnapKind {
    End,
    Mid,
    Center,
    Node,
}
impl SnapKind {
    pub fn name(self) -> &'static str {
        match self {
            SnapKind::End => "Endpoint",
            SnapKind::Mid => "Midpoint",
            SnapKind::Center => "Center",
            SnapKind::Node => "Point",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Hit {
    Snap { p: V2, kind: SnapKind, ent: usize },
    Edge { ent: usize },
}

#[derive(Clone)]
pub struct Pick {
    geo: Geo,
    label: String,
    ent: Option<usize>,
    snap: Option<SnapKind>,
    /// For a snap point: the entity it was found on (so an arc's midpoint can still show its radius).
    on: Option<usize>,
}

#[derive(Default)]
pub struct DocState {
    pub doc: Option<Doc>,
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

/// Extra steps for scripted screenshots: zoom after the first fit, clicks and a hover in
/// drawing coordinates.
#[derive(Default)]
pub struct QaView {
    pub zoom: f64,
    pub picks: Vec<V2>,
    pub hover: Option<V2>,
    frames: u32,
}
impl QaView {
    pub fn new(zoom: f64, picks: Vec<V2>, hover: Option<V2>) -> Self {
        QaView { zoom, picks, hover, frames: 0 }
    }
}

/// Units, decimal places and the Text switch, as one row of controls.
pub fn units_controls(ui: &mut egui::Ui, s: &mut MeasureSettings) {
    ui.label("Units");
    egui::ComboBox::from_id_salt("display-units").width(56.0).selected_text(s.display.suffix()).show_ui(ui, |ui| {
        ui.selectable_value(&mut s.display, Unit::Mm, "mm");
        ui.selectable_value(&mut s.display, Unit::In, "in");
    });
    let dec = match s.display {
        Unit::Mm => &mut s.decimals_mm,
        Unit::In => &mut s.decimals_in,
    };
    ui.add(egui::DragValue::new(dec).range(0..=6).prefix("0.").suffix(" dp")).on_hover_text("Decimal places");
    ui.checkbox(&mut s.show_text, "Text");
}

/// The open drawing and everything about measuring it.
pub struct Measurer {
    pub doc: Option<Doc>,
    pub view: View,
    pub pending_fit: bool,
    canvas: Rect,
    hover: Option<Hit>,
    pub sel: Vec<Pick>,
    pub result: Option<Measurement>,
    pub settings: MeasureSettings,
    mesh_cache: Option<(u64, Arc<Mesh>)>,
    layers_version: u64,
    cursor: Option<V2>,
    /// Short message ("Copied 12.700") and when it was set.
    pub toast: Option<(String, Instant)>,
    pub qa: Option<QaView>,
}

impl Measurer {
    pub fn new(settings: MeasureSettings) -> Self {
        Measurer {
            doc: None,
            view: View::default(),
            pending_fit: false,
            canvas: Rect::NOTHING,
            hover: None,
            sel: vec![],
            result: None,
            settings,
            mesh_cache: None,
            layers_version: 0,
            cursor: None,
            toast: None,
            qa: None,
        }
    }

    /// Shows a freshly loaded drawing, fitted, with nothing measured.
    pub fn show(&mut self, doc: Doc) {
        self.unstash(DocState { doc: Some(doc), view: View::default(), pending_fit: true, sel: vec![], result: None });
    }

    /// Takes the drawing and its view out (for a tab that is being hidden).
    pub fn stash(&mut self) -> DocState {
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

    pub fn unstash(&mut self, s: DocState) {
        self.doc = s.doc;
        self.view = s.view;
        self.pending_fit = s.pending_fit;
        self.sel = s.sel;
        self.result = s.result;
        self.hover = None;
        self.mesh_cache = None;
        self.cursor = None;
    }

    /// Clears the measurement.
    pub fn clear(&mut self) {
        self.sel.clear();
        self.recompute();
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

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn copy(&mut self, ctx: &egui::Context, text: String) {
        ctx.copy_text(text.clone());
        self.set_toast(format!("Copied {text}"));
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
            draw_prim(&mut mesh, &e.prim, &xf, 1.0, on_canvas(Color32::from_rgb(r, g, b)), feather, clip);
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
            let color = on_canvas(Color32::from_rgb(r, g, b));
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
                draw_prim(&mut mesh, &doc.d.entities[i].prim, &xf, 3.0, SELECT(), feather, clip);
            }
        }
        if let Some(i) = self.snapped_curve() {
            draw_prim(&mut mesh, &doc.d.entities[i].prim, &xf, 2.5, SELECT().gamma_multiply(0.8), feather, clip);
        }
        if let Some(Hit::Edge { ent }) = &self.hover
            && !self.sel.iter().any(|p| p.ent == Some(*ent))
        {
            draw_prim(&mut mesh, &doc.d.entities[*ent].prim, &xf, 3.0, HOVER(), feather, clip);
        }
        painter.add(Shape::mesh(mesh));

        // Measurement graphics.
        if let Some(m) = &self.result {
            for v in &m.viz {
                match v {
                    Viz::Guide { a, b } => {
                        painter.extend(Shape::dashed_line(&[xf.p(*a), xf.p(*b)], Stroke::new(1.0, GUIDE()), 5.0, 4.0));
                    }
                    Viz::Dot(p) => {
                        let s = xf.p(*p);
                        painter.circle_filled(s, 3.5, DIM());
                        painter.line_segment([s - Vec2::X * 7.0, s + Vec2::X * 7.0], Stroke::new(1.0, DIM()));
                        painter.line_segment([s - Vec2::Y * 7.0, s + Vec2::Y * 7.0], Stroke::new(1.0, DIM()));
                    }
                    Viz::Dim { a, b, offset } => self.draw_dim(painter, xf.p(*a), xf.p(*b), *offset, a.dist(*b), "", true),
                    Viz::Radius { c, p } => self.draw_dim(painter, xf.p(*c), xf.p(*p), 0.0, c.dist(*p), "R ", false),
                    Viz::Diameter { a, b } => self.draw_dim(painter, xf.p(*a), xf.p(*b), 0.0, a.dist(*b), "Ø ", true),
                }
            }
        }
        for p in &self.sel {
            if let (Geo::Point(w), Some(kind)) = (&p.geo, p.snap) {
                snap_marker(painter, xf.p(*w), kind, SELECT(), true);
            }
        }
        if let Some(Hit::Snap { p, kind, .. }) = &self.hover {
            snap_marker(painter, xf.p(*p), *kind, HOVER(), false);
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
        let stroke = Stroke::new(1.5, DIM());
        if offset.abs() > 0.5 {
            let ext = n * offset.signum() * 5.0;
            painter.line_segment([a, pa + ext], Stroke::new(1.0, DIM().gamma_multiply(0.7)));
            painter.line_segment([b, pb + ext], Stroke::new(1.0, DIM().gamma_multiply(0.7)));
        }
        if len > 1e-3 {
            painter.line_segment([pa, pb], stroke);
            if len > 22.0 {
                for (tip, back) in [(pa, dir), (pb, -dir)].into_iter().skip(if both_arrows { 0 } else { 1 }) {
                    painter.add(Shape::convex_polygon(
                        vec![tip, tip + back * 10.0 + n * 3.5, tip + back * 10.0 - n * 3.5],
                        DIM(),
                        Stroke::NONE,
                    ));
                }
            }
        }
        let galley = painter.layout_no_wrap(label, FontId::proportional(13.5), LABEL_TEXT());
        let mid = pa + (pb - pa) * 0.5;
        // Keep the label off the line for short dimensions.
        let at = if len < galley.size().x + 30.0 { mid + n * (galley.size().y * 0.5 + 10.0) * if offset < 0.0 { -1.0 } else { 1.0 } } else { mid };
        let r = Rect::from_center_size(at, galley.size() + Vec2::new(10.0, 5.0));
        painter.rect_filled(r, 4.0, LABEL_BG());
        painter.rect_stroke(r, 4.0, Stroke::new(1.0, DIM().gamma_multiply(0.6)), egui::StrokeKind::Inside);
        painter.galley(r.min + Vec2::new(5.0, 2.5), galley, LABEL_TEXT());
    }


    // ------------------------------------------------------------------ status line

    /// Cursor position and what is under the pointer, for a status bar.
    pub fn status_line(&self, ui: &mut egui::Ui) {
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
        ui.label(RichText::new(hover).color(HOVER()));
    }

    /// The measure, drawing and layers sections stacked (for a side panel).
    pub fn side_sections(&mut self, ui: &mut egui::Ui) {
        self.measure_section(ui);
        ui.add_space(8.0);
        ui.separator();
        self.drawing_section(ui);
        ui.add_space(4.0);
        self.layers_section(ui);
    }

    /// Keys for the measuring view (F fit, Esc clear, T text, Ctrl+C copy the main value,
    /// Ctrl+Shift+C copy the file path). Call only while the view is showing and no text box
    /// has focus.
    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        let (fit, esc, copy, text) = ctx.input(|i| {
            (
                !i.modifiers.command && (i.key_pressed(Key::F) || i.key_pressed(Key::Home)),
                i.key_pressed(Key::Escape),
                i.modifiers.command && i.key_pressed(Key::C) || i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                !i.modifiers.command && i.key_pressed(Key::T),
            )
        });
        if fit {
            self.pending_fit = true;
        }
        if esc {
            self.clear();
        }
        if text {
            self.settings.show_text = !self.settings.show_text;
        }
        let copy_path = ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::C));
        if copy_path && let Some(p) = self.doc.as_ref().map(|d| d.path.display().to_string()) {
            ctx.copy_text(p);
            self.set_toast("Path copied");
        } else if copy && let Some(row) = self.result.as_ref().and_then(|m| m.rows.iter().find(|r| r.primary)) {
            let v = self.fmt_val(&row.val);
            let v = v.split_whitespace().next().unwrap_or("").to_string();
            self.copy(ctx, v);
        }
    }

    /// The toast while it is fresh (3 s).
    pub fn fresh_toast(&self) -> Option<&str> {
        self.toast.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(3)).map(|(m, _)| m.as_str())
    }

    // ------------------------------------------------------------------ panels

    pub fn measure_section(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("MEASURE").strong().color(ACCENT()));
        ui.add_space(4.0);
        if self.sel.is_empty() {
            ui.label("Click a point, line, circle or arc to inspect it. Click a second item to measure between the two.");
            ui.label(
                RichText::new("Snap markers appear near endpoints, midpoints and centers. Two parallel lines give their perpendicular distance; two circles give center and edge distances.")
                    .color(TEXT_DIM())
                    .small(),
            );
            return;
        }
        let mut remove = None;
        for (i, p) in self.sel.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}", i + 1)).color(SELECT()).strong());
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
            ui.label(RichText::new("Click another item to measure between them.").color(TEXT_DIM()).small());
        }
        let Some(m) = self.result.clone() else { return };
        ui.add_space(6.0);
        egui::Frame::new().fill(PANEL_DARK()).corner_radius(6.0).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(&m.title).strong());
            ui.add_space(2.0);
            let mut copy = None;
            egui::Grid::new("results").num_columns(2).spacing([10.0, 4.0]).striped(false).show(ui, |ui| {
                for row in &m.rows {
                    let value = self.fmt_val(&row.val);
                    if row.primary {
                        ui.label(RichText::new(&row.label).color(TEXT()));
                        let r = ui.add(egui::Label::new(RichText::new(&value).size(17.0).strong().color(ACCENT())).sense(Sense::click()));
                        if r.on_hover_text("Click to copy").on_hover_cursor(CursorIcon::Copy).clicked() {
                            copy = Some(value);
                        }
                    } else {
                        ui.label(RichText::new(&row.label).color(TEXT_DIM()));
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
                ui.label(RichText::new(note).small().color(TEXT_DIM()));
            }
            if let Some(c) = copy {
                let c = c.split_whitespace().take(if c.starts_with('X') { 4 } else { 1 }).collect::<Vec<_>>().join(" ");
                self.copy(ui.ctx(), c);
            }
        });
    }

    pub fn drawing_section(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = &self.doc else {
            ui.label(RichText::new("No drawing open").color(TEXT_DIM()));
            return;
        };
        let name = doc.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let path = doc.path.display().to_string();
        let resp = ui
            .add(egui::Label::new(RichText::new(name).strong()).sense(Sense::click()))
            .on_hover_text(format!("{path}\nRight-click for Show in folder, Copy path and more"));
        let mut file_act = None;
        resp.context_menu(|ui| file_act = crate::fileops::menu(ui, &path, false));
        ui.add(egui::Label::new(RichText::new(crate::index::parent(&path)).small().color(TEXT_DIM())).truncate());
        if let Some(a) = file_act
            && let Some(m) = crate::fileops::run(ui.ctx(), a, &path)
        {
            self.set_toast(m);
        }
        let Some(doc) = &self.doc else { return };
        let code = doc.d.insunits;
        let declared = dxf::insunits_mm(code).is_some();
        let mut unitless_as = self.settings.unitless_as;
        egui::Grid::new("drawing-info").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
            ui.label(RichText::new("File units").color(TEXT_DIM()));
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
                ui.label(RichText::new("Overall size").color(TEXT_DIM()));
                ui.label(format!("{} × {} {}", self.fmt_num(s.x), self.fmt_num(s.y), self.settings.display.suffix()));
                ui.end_row();
            }
            ui.label(RichText::new("Entities").color(TEXT_DIM()));
            ui.label(format!("{}", doc.d.entities.len()));
            ui.end_row();
            if !doc.d.version.is_empty() {
                ui.label(RichText::new("Format").color(TEXT_DIM()));
                ui.label(acad_version(&doc.d.version));
                ui.end_row();
            }
            ui.label(RichText::new("Load time").color(TEXT_DIM()));
            ui.label(format!("{:.0} ms", doc.ms));
            ui.end_row();
        });
        if !declared && !doc.d.entities.is_empty() && doc.d.metric == Some(false) && unitless_as == Unit::Mm {
            ui.label(RichText::new("The file is marked imperial; units may be inches.").small().color(WARN()));
        }
        if !doc.d.skipped.is_empty() {
            ui.collapsing(RichText::new("Not drawn").color(TEXT_DIM()), |ui| {
                for (k, n) in &doc.d.skipped {
                    ui.label(RichText::new(format!("{k} × {n}")).small());
                }
            });
        }
        if unitless_as != self.settings.unitless_as {
            self.settings.unitless_as = unitless_as;
        }
    }

    pub fn layers_section(&mut self, ui: &mut egui::Ui) {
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
                    ui.label(RichText::new(format!("{}", l.count)).small().color(TEXT_DIM()));
                });
            }
        });
        if changed {
            self.layers_version += 1;
            self.hover = None;
        }
    }
    /// Draws the drawing filling `ui` and handles pan, zoom, hover and clicks. `busy` names a
    /// file that is loading (hover is off and a "Loading" label shows). With no drawing it only
    /// fills the background and returns its rect, so the host can draw its own empty state.
    pub fn canvas(&mut self, ui: &mut egui::Ui, busy: Option<&Path>) -> egui::Response {
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = response.rect;
        self.canvas = rect;
        painter.rect_filled(rect, 0.0, CANVAS());
        let ctx = ui.ctx().clone();
        if self.doc.is_none() {
            self.cursor = None;
            self.hover = None;
            if let Some(p) = busy {
                loading_text(&painter, rect, p);
            }
            return response;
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
        self.hover = if response.dragged() || busy.is_some() { None } else { pointer.and_then(|p| self.pick(rect, p)) };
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
        if let Some(p) = busy {
            loading_text(&painter, rect, p);
        }
        response
    }
}

pub fn acad_version(v: &str) -> String {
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

pub fn loading_text(painter: &egui::Painter, rect: Rect, path: &Path) {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let r = Rect::from_center_size(rect.center(), Vec2::new(360.0, 44.0));
    painter.rect_filled(r, 8.0, LABEL_BG());
    painter.text(r.center(), Align2::CENTER_CENTER, format!("Loading {name}…"), FontId::proportional(15.0), LABEL_TEXT());
}

pub fn drop_overlay(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect.shrink(8.0), 10.0, ACCENT().gamma_multiply(0.12));
    painter.rect_stroke(rect.shrink(8.0), 10.0, Stroke::new(2.0, ACCENT()), egui::StrokeKind::Inside);
    painter.text(rect.center(), Align2::CENTER_CENTER, "Drop to open", FontId::proportional(22.0), TEXT());
}

pub fn snap_marker(painter: &egui::Painter, p: Pos2, kind: SnapKind, color: Color32, filled: bool) {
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
