//! The part of the Android app that reads and measures drawings. Compiled to WebAssembly and
//! called from `android/assets/engine.js` through the plain C functions at the bottom; `Session`
//! is the same thing for Rust tests.

pub mod dwg;
pub mod svg;

use dxfview_core::dxf::{self, Drawing, Prim};
use dxfview_core::geom::*;
use dxfview_core::measure::{self, Geo, Measurement, Row, Val, Viz};
use dxfview_core::pick::{self, Hit, SnapKind};
use serde_json::{Value, json};

struct Pick {
    geo: Geo,
    ent: usize,
    snap: Option<(V2, SnapKind)>,
}

/// World to screen for one frame.
#[derive(Clone, Copy)]
pub struct View {
    pub center: V2,
    pub scale: f64,
    pub w: f64,
    pub h: f64,
}
impl View {
    fn s(&self, p: V2) -> V2 {
        v2(self.w * 0.5 + (p.x - self.center.x) * self.scale, self.h * 0.5 - (p.y - self.center.y) * self.scale)
    }
}

pub struct Session {
    pub d: Drawing,
    kind: &'static str,
    svg: Option<(f64, f64, bool, bool)>,
    /// Entity order for drawing: one run per colour, so the canvas changes pens rarely.
    order: Vec<u32>,
    sel: Vec<Pick>,
}

impl Session {
    pub fn open(bytes: &[u8]) -> Result<Session, String> {
        if bytes.is_empty() {
            return Err("The file is empty.".into());
        }
        let (d, kind, svg) = if dwg::is_dwg(bytes) {
            (dwg::parse(bytes)?, "DWG", None)
        } else if svg::looks_like_svg(bytes) {
            let s = svg::parse(bytes)?;
            (s.drawing, "SVG", Some((s.width, s.height, s.real_size, s.has_picture)))
        } else {
            (dxf::parse(bytes)?, "DXF", None)
        };
        let mut order: Vec<u32> = (0..d.entities.len() as u32).collect();
        order.sort_by_key(|&i| d.entities[i as usize].color);
        Ok(Session { d, kind, svg, order, sel: vec![] })
    }

    pub fn info(&self) -> Value {
        let d = &self.d;
        let mm = if self.svg.is_some() { Some(svg::MM_PER_PX) } else { dxf::insunits_mm(d.insunits) };
        json!({
            "kind": self.kind,
            "version": version_name(&d.version),
            "units": if self.svg.is_some() { "pixels" } else { dxf::insunits_name(d.insunits) },
            "mm": mm,
            "imperial": d.metric == Some(false),
            "entities": d.entities.len(),
            "ext": d.has_extents().then(|| [d.min.x, d.min.y, d.max.x, d.max.y]),
            "layers": d.layers.iter().enumerate().filter(|(_, l)| l.count > 0)
                .map(|(i, l)| json!({"i": i, "name": l.name, "color": l.color, "on": l.visible, "n": l.count})).collect::<Vec<_>>(),
            "skipped": d.skipped,
            "svg": self.svg.map(|(w, h, real, pic)| json!({"w": w, "h": h, "real": real, "picture": pic})),
        })
    }

    pub fn texts(&self) -> Value {
        d_texts(&self.d)
    }

    /// Hidden layers cannot stay measured.
    pub fn set_layer(&mut self, i: usize, on: bool) {
        if let Some(l) = self.d.layers.get_mut(i) {
            l.visible = on;
        }
        let d = &self.d;
        self.sel.retain(|p| d.layers[d.entities[p.ent].layer as usize].visible);
    }

    /// Visible lines as numbers for the canvas: `-1, 0xRRGGBB` picks a pen, `n, x, y, …` is a
    /// polyline of n points in screen pixels.
    pub fn render(&self, v: View, out: &mut Vec<f32>) {
        out.clear();
        let half = v2(v.w, v.h) * (0.5 / v.scale);
        let pad = v2(4.0, 4.0) * (1.0 / v.scale);
        let (lo, hi) = (v.center - half - pad, v.center + half + pad);
        let mut color = None;
        let mut last_dot = (i32::MIN, i32::MIN);
        for &i in &self.order {
            let e = &self.d.entities[i as usize];
            if !self.d.layers[e.layer as usize].visible || matches!(e.prim, Prim::Text(_)) {
                continue;
            }
            if e.max.x < lo.x || e.min.x > hi.x || e.max.y < lo.y || e.min.y > hi.y {
                continue;
            }
            if color != Some(e.color) {
                color = Some(e.color);
                let [r, g, b] = e.color;
                out.extend([-1.0, ((r as u32) << 16 | (g as u32) << 8 | b as u32) as f32]);
            }
            // Detail smaller than a pixel: one dot, and not twice on the same pixel.
            let size = (e.max.x - e.min.x).max(e.max.y - e.min.y) * v.scale;
            if size < 0.7 && !matches!(e.prim, Prim::Point { .. }) {
                let s = v.s(e.min);
                let px = (s.x as i32, s.y as i32);
                if px != last_dot {
                    last_dot = px;
                    out.extend([2.0, s.x as f32, s.y as f32, s.x as f32 + 0.8, s.y as f32]);
                }
                continue;
            }
            outline(&e.prim, &v, out);
        }
    }

    /// Outlines of the picked items and the item under the finger: `-1, 1` = picked, `-1, 2` = hover.
    pub fn highlight(&self, v: View, hover: Option<usize>, out: &mut Vec<f32>) {
        out.clear();
        out.extend([-1.0, 1.0]);
        for p in &self.sel {
            // One snap point on an arc also shows the arc, because its radius is listed.
            if p.snap.is_none() || (self.sel.len() == 1 && self.is_arc(p.ent)) {
                outline(&self.d.entities[p.ent].prim, &v, out);
            }
        }
        if let Some(e) = hover.and_then(|i| self.d.entities.get(i)) {
            out.extend([-1.0, 2.0]);
            outline(&e.prim, &v, out);
        }
    }

    fn is_arc(&self, i: usize) -> bool {
        matches!(self.d.entities[i].prim, Prim::Arc { .. })
    }

    pub fn hover(&self, w: V2, snap: f64, edge: f64) -> Value {
        match pick::pick(&self.d, w, snap, edge) {
            Some(Hit::Snap { p, kind, ent }) => {
                json!({"ent": ent, "snap": kind_id(kind), "p": [p.x, p.y], "what": format!("{} of {}", kind.name(), self.d.entities[ent].kind.to_lowercase())})
            }
            Some(Hit::Edge { ent }) => json!({"ent": ent, "what": self.d.entities[ent].kind}),
            None => Value::Null,
        }
    }

    /// Picks what is at `w`, the same way a click does in the PC viewer: the same item again
    /// un-picks it, and a third item starts over. A finger covers a small hole and its centre
    /// marks, so a tap on a circle with a radius up to `hole` means the hole (0 turns that off).
    pub fn tap(&mut self, w: V2, snap: f64, edge: f64, hole: f64) -> bool {
        let hit = self.small_hole(w, hole).map(|ent| Hit::Edge { ent }).or_else(|| pick::pick(&self.d, w, snap, edge));
        let pick = match hit {
            Some(Hit::Snap { p, kind, ent }) => Pick { geo: Geo::Point(p), ent, snap: Some((p, kind)) },
            Some(Hit::Edge { ent }) => match Geo::from_prim(&self.d.entities[ent].prim) {
                Some(geo) => Pick { geo, ent, snap: None },
                None => return false,
            },
            None => return false,
        };
        if let Some(i) = self.sel.iter().position(|p| p.geo == pick.geo) {
            self.sel.remove(i);
        } else {
            if self.sel.len() >= 2 {
                self.sel.clear();
            }
            self.sel.push(pick);
        }
        true
    }

    fn small_hole(&self, w: V2, max: f64) -> Option<usize> {
        let mut best: Option<(f64, usize)> = None;
        for (i, e) in self.d.entities.iter().enumerate() {
            if let Prim::Arc { c, r, a0, a1 } = e.prim
                && Prim::is_full(a0, a1)
                && r <= max
                && self.d.layers[e.layer as usize].visible
            {
                let d = c.dist(w);
                if d <= r + max * 0.25 && best.is_none_or(|b| d < b.0) {
                    best = Some((d, i));
                }
            }
        }
        best.map(|b| b.1)
    }

    pub fn clear(&mut self) {
        self.sel.clear();
    }

    pub fn unpick(&mut self, i: usize) {
        if i < self.sel.len() {
            self.sel.remove(i);
        }
    }

    fn measurement(&self) -> Option<Measurement> {
        if let [p] = self.sel.as_slice()
            && let Some((pt, kind)) = p.snap
            && self.is_arc(p.ent)
            && let Some(curve) = Geo::from_prim(&self.d.entities[p.ent].prim)
            && let Some(mut m) = measure::measure(&[curve])
        {
            m.title = format!("{} · {}", m.title, kind.name().to_lowercase());
            m.rows.push(Row { label: "Picked point".into(), val: Val::Coord(pt), primary: false });
            m.viz.push(Viz::Dot(pt));
            return Some(m);
        }
        let geos: Vec<Geo> = self.sel.iter().map(|p| p.geo.clone()).collect();
        measure::measure(&geos)
    }

    pub fn result(&self) -> Value {
        let picks: Vec<Value> = self
            .sel
            .iter()
            .map(|p| {
                let e = &self.d.entities[p.ent];
                let mut j = json!({"kind": e.kind, "layer": self.d.layers[e.layer as usize].name});
                match (&p.snap, &e.prim) {
                    (Some((pt, k)), _) => {
                        j["snap"] = json!(kind_id(*k));
                        j["what"] = json!(format!("{} of {}", k.name(), e.kind.to_lowercase()));
                        j["p"] = json!([pt.x, pt.y]);
                    }
                    (None, Prim::Line { a, b }) => j["len"] = json!(a.dist(*b)),
                    (None, Prim::Arc { r, a0, a1, .. }) if Prim::is_full(*a0, *a1) => {
                        j["kind"] = json!("Circle");
                        j["dia"] = json!(2.0 * r)
                    }
                    (None, Prim::Arc { r, .. }) => {
                        j["kind"] = json!("Arc");
                        j["rad"] = json!(r)
                    }
                    _ => {}
                }
                j
            })
            .collect();
        let m = self.measurement().map(|m| {
            json!({
                "title": m.title,
                "note": m.note,
                "rows": m.rows.iter().map(|r| {
                    let (t, v) = match &r.val {
                        Val::Len(x) => ("len", json!(x)),
                        Val::Ang(a) => ("ang", json!(a.to_degrees())),
                        Val::Coord(p) => ("xy", json!([p.x, p.y])),
                        Val::Text(s) => ("text", json!(s)),
                    };
                    json!({"label": r.label, "t": t, "v": v, "main": r.primary})
                }).collect::<Vec<_>>(),
                "viz": m.viz.iter().map(|v| match v {
                    Viz::Dim { a, b, offset } => json!({"t": "dim", "a": [a.x, a.y], "b": [b.x, b.y], "o": offset}),
                    Viz::Radius { c, p } => json!({"t": "rad", "a": [c.x, c.y], "b": [p.x, p.y]}),
                    Viz::Diameter { a, b } => json!({"t": "dia", "a": [a.x, a.y], "b": [b.x, b.y]}),
                    Viz::Guide { a, b } => json!({"t": "guide", "a": [a.x, a.y], "b": [b.x, b.y]}),
                    Viz::Dot(p) => json!({"t": "dot", "a": [p.x, p.y]}),
                }).collect::<Vec<_>>(),
            })
        });
        json!({"picks": picks, "m": m})
    }
}

fn d_texts(d: &Drawing) -> Value {
    d.entities
        .iter()
        .filter_map(|e| match &e.prim {
            Prim::Text(t) => Some(json!({
                "p": [t.p.x, t.p.y], "h": t.h, "r": t.rot, "s": t.text, "hx": t.hx, "vy": t.vy,
                "l": e.layer, "c": e.color, "b": [e.min.x, e.min.y, e.max.x, e.max.y],
            })),
            _ => None,
        })
        .collect()
}

fn kind_id(k: SnapKind) -> &'static str {
    match k {
        SnapKind::End => "end",
        SnapKind::Mid => "mid",
        SnapKind::Center => "center",
        SnapKind::Node => "node",
    }
}

fn version_name(v: &str) -> String {
    match v {
        "AC1009" => "R12",
        "AC1012" => "R13",
        "AC1014" => "R14",
        "AC1015" => "2000",
        "AC1018" => "2004",
        "AC1021" => "2007",
        "AC1024" => "2010",
        "AC1027" => "2013",
        "AC1032" => "2018 or newer",
        _ => v,
    }
    .to_string()
}

/// Part of segment a–b inside the screen, so deep zoom never hands the canvas huge numbers.
fn clip(a: V2, b: V2, w: f64, h: f64) -> Option<(V2, V2)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d.x, a.x + 8.0), (d.x, w + 8.0 - a.x), (-d.y, a.y + 8.0), (d.y, h + 8.0 - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    (t0 <= t1).then(|| (a + d * t0, a + d * t1))
}

struct Pen<'a> {
    v: &'a View,
    out: &'a mut Vec<f32>,
    /// Where the current polyline's point count goes.
    head: Option<usize>,
    prev: V2,
}
impl Pen<'_> {
    fn to(&mut self, s: V2) {
        let from = std::mem::replace(&mut self.prev, s);
        let Some((a, b)) = clip(from, s, self.v.w, self.v.h) else {
            self.head = None;
            return;
        };
        let head = match self.head {
            Some(h) if a == from => h,
            _ => {
                let h = self.out.len();
                self.out.extend([1.0, a.x as f32, a.y as f32]);
                h
            }
        };
        self.out.extend([b.x as f32, b.y as f32]);
        self.out[head] += 1.0;
        self.head = (b == s).then_some(head);
    }
}

fn outline(prim: &Prim, v: &View, out: &mut Vec<f32>) {
    let mut path = |n: usize, at: &dyn Fn(usize) -> V2| {
        let mut pen = Pen { v, prev: v.s(at(0)), out, head: None };
        for i in 1..=n {
            pen.to(v.s(at(i)));
        }
    };
    let steps = |r: f64, sweep: f64| {
        let rs = (r * v.scale).max(0.35);
        (sweep / (2.0 * (1.0 - (0.2 / rs).min(1.0)).acos()).max(1e-6)).ceil().clamp(3.0, 8192.0) as usize
    };
    match prim {
        Prim::Line { a, b } => path(1, &|i| if i == 0 { *a } else { *b }),
        Prim::Arc { c, r, a0, a1 } => {
            let n = steps(*r, a1 - a0);
            path(n, &|i| *c + V2::polar(a0 + (a1 - a0) * i as f64 / n as f64) * *r)
        }
        Prim::Ellipse { c, u, v: w, t0, t1 } => {
            let n = steps(u.len().max(w.len()), t1 - t0);
            path(n, &|i| Prim::ellipse_at(*c, *u, *w, t0 + (t1 - t0) * i as f64 / n as f64))
        }
        Prim::Poly { pts, closed } if pts.len() > 1 => {
            path(if *closed { pts.len() } else { pts.len() - 1 }, &|i| pts[i % pts.len()])
        }
        Prim::Point { p } => {
            let r = 3.0 / v.scale;
            path(1, &|i| *p + v2(if i == 0 { -r } else { r }, 0.0));
            path(1, &|i| *p + v2(0.0, if i == 0 { -r } else { r }));
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------- WebAssembly calls

mod ffi {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct State {
        s: Option<Session>,
        text: String,
        nums: Vec<f32>,
    }
    thread_local!(static ST: RefCell<State> = RefCell::default());

    fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
        ST.with(|s| f(&mut s.borrow_mut()))
    }
    /// Runs `f` on the open drawing and leaves its JSON for `text_ptr` / `text_len`.
    fn say(f: impl FnOnce(&mut Session) -> Value) {
        with(|st| st.text = st.s.as_mut().map(f).unwrap_or(Value::Null).to_string())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn dv_alloc(n: usize) -> *mut u8 {
        Box::into_raw(vec![0u8; n].into_boxed_slice()) as *mut u8
    }

    /// Opens the file in the `n` bytes from `dv_alloc(n)` (and frees them). 1 = open, with the
    /// drawing's facts as text; 0 = not, with the reason as text.
    ///
    /// # Safety
    /// `p` must come from `dv_alloc(n)` and not be used afterwards.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dv_open(p: *mut u8, n: usize) -> u32 {
        let bytes = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)) };
        with(|st| st.s = None);
        let r = Session::open(&bytes);
        with(|st| match r {
            Ok(s) => {
                st.text = s.info().to_string();
                st.s = Some(s);
                1
            }
            Err(e) => {
                st.text = e;
                0
            }
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_text_ptr() -> *const u8 {
        with(|st| st.text.as_ptr())
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_text_len() -> usize {
        with(|st| st.text.len())
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_nums_ptr() -> *const f32 {
        with(|st| st.nums.as_ptr())
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_texts() {
        say(|s| s.texts())
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_layer(i: usize, on: u32) {
        with(|st| {
            if let Some(s) = &mut st.s {
                s.set_layer(i, on != 0)
            }
        })
    }
    /// Returns how many numbers are at `dv_nums_ptr`.
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_render(cx: f64, cy: f64, scale: f64, w: f64, h: f64) -> usize {
        with(|st| {
            let State { s, nums, .. } = st;
            nums.clear();
            if let Some(s) = s {
                s.render(View { center: v2(cx, cy), scale, w, h }, nums);
            }
            nums.len()
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_highlight(cx: f64, cy: f64, scale: f64, w: f64, h: f64, hover: i32) -> usize {
        with(|st| {
            let State { s, nums, .. } = st;
            nums.clear();
            if let Some(s) = s {
                s.highlight(View { center: v2(cx, cy), scale, w, h }, usize::try_from(hover).ok(), nums);
            }
            nums.len()
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_hover(x: f64, y: f64, snap: f64, edge: f64) {
        say(|s| s.hover(v2(x, y), snap, edge))
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_tap(x: f64, y: f64, snap: f64, edge: f64, hole: f64) -> u32 {
        with(|st| st.s.as_mut().is_some_and(|s| s.tap(v2(x, y), snap, edge, hole)) as u32)
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_result() {
        say(|s| s.result())
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_clear() {
        with(|st| {
            if let Some(s) = &mut st.s {
                s.clear()
            }
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn dv_unpick(i: usize) {
        with(|st| {
            if let Some(s) = &mut st.s {
                s.unpick(i)
            }
        })
    }
}
