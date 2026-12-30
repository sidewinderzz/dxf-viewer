//! SVG as a measurable drawing. Every shape becomes lines, arcs and curves, so an SVG can be
//! checked with the same tools as a DXF. Drawing units are CSS pixels with Y pointing up.

use dxfview_core::dxf::{Drawing, Entity, Layer, Prim};
use dxfview_core::geom::*;
use std::f64::consts::TAU;
use usvg::tiny_skia_path::{PathSegment, Point};

/// SVG's own rule: 96 px to the inch.
pub const MM_PER_PX: f64 = 25.4 / 96.0;

pub struct Svg {
    pub drawing: Drawing,
    pub width: f64,
    pub height: f64,
    /// The file states its size in real units (mm, cm, in, pt, pc), so measurements can be trusted.
    pub real_size: bool,
    /// It has fills, text or images, so the picture shows more than the outlines.
    pub has_picture: bool,
}

pub fn looks_like_svg(b: &[u8]) -> bool {
    if b.starts_with(&[0x1f, 0x8b]) {
        return true; // svgz
    }
    let head = &b[..b.len().min(4096)];
    head.windows(4).any(|w| w == b"<svg") || head.windows(5).any(|w| w == b":svg ")
}

fn real_units(text: &str) -> bool {
    let opt = usvg::roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let Ok(doc) = usvg::roxmltree::Document::parse_with_options(text, opt) else { return false };
    let w = doc.root_element().attribute("width").or(doc.root_element().attribute("height")).unwrap_or("").trim();
    ["mm", "cm", "in", "pt", "pc", "Q"].iter().any(|u| w.ends_with(u))
}

pub fn parse(bytes: &[u8]) -> Result<Svg, String> {
    let plain;
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        plain = usvg::decompress_svgz(bytes).map_err(|e| format!("This SVGZ cannot be read: {e}"))?;
        &plain[..]
    } else {
        bytes
    };
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default(), &usvg::Resolvers::default()).map_err(|e| format!("This SVG cannot be read: {e}"))?;
    let (width, height) = (tree.size().width() as f64, tree.size().height() as f64);
    let mut b = Build { h: height, layers: vec![], out: vec![], has_picture: false };
    b.group(tree.root());
    let text = std::str::from_utf8(bytes).unwrap_or("");
    let mut skipped = vec![];
    for (tag, name) in [("<text", "Text (shown in the picture only)"), ("<image", "Images (shown in the picture only)")] {
        let n = text.matches(tag).count();
        if n > 0 {
            b.has_picture = true;
            skipped.push((name.to_string(), n));
        }
    }
    let mut min = v2(f64::INFINITY, f64::INFINITY);
    let mut max = -min;
    for e in &b.out {
        min = min.min(e.min);
        max = max.max(e.max);
    }
    if b.out.is_empty() {
        (min, max) = (v2(0.0, 0.0), v2(width, height));
    }
    Ok(Svg {
        drawing: Drawing { entities: b.out, layers: b.layers, insunits: 0, metric: None, version: String::new(), min, max, skipped },
        width,
        height,
        real_size: real_units(text),
        has_picture: b.has_picture,
    })
}

struct Build {
    h: f64,
    layers: Vec<Layer>,
    out: Vec<Entity>,
    has_picture: bool,
}

enum Piece {
    Line(V2, V2),
    /// Centre, radius, start angle, signed sweep, end point.
    Arc { c: V2, r: f64, a: f64, sweep: f64, n: usize },
    Curve(Vec<V2>),
}

impl Build {
    fn group(&mut self, g: &usvg::Group) {
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => self.group(g),
                usvg::Node::Path(p) if p.is_visible() => self.path(p),
                _ => {}
            }
        }
    }

    /// Cutting files separate cuts, scores and engraving by colour, so each colour is a layer.
    fn layer(&mut self, color: [u8; 3], filled: bool) -> u16 {
        let [r, g, b] = color;
        let name = format!("{} #{r:02x}{g:02x}{b:02x}", if filled { "Fill" } else { "Line" });
        if let Some(i) = self.layers.iter().position(|l| l.name == name) {
            return i as u16;
        }
        if self.layers.len() >= 512 {
            return 511;
        }
        self.layers.push(Layer { name, color, visible: true, count: 0 });
        self.layers.len() as u16 - 1
    }

    fn path(&mut self, p: &usvg::Path) {
        let solid = |paint: &usvg::Paint| match paint {
            usvg::Paint::Color(c) => [c.red, c.green, c.blue],
            _ => [128, 128, 128],
        };
        self.has_picture |= p.fill().is_some();
        let (color, filled) = match (p.stroke(), p.fill()) {
            (Some(s), _) => (solid(s.paint()), false),
            (None, Some(f)) => (solid(f.paint()), true),
            _ => return,
        };
        let layer = self.layer(color, filled);
        let t = p.abs_transform();
        let m = Affine { a: t.sx as f64, b: t.kx as f64, c: t.tx as f64, d: t.ky as f64, e: t.sy as f64, f: t.ty as f64 };
        let h = self.h;
        let at = |q: Point| {
            let q = m.apply(v2(q.x as f64, q.y as f64));
            v2(q.x, h - q.y)
        };
        let mut pieces: Vec<Piece> = vec![];
        let (mut start, mut cur) = (V2::default(), V2::default());
        for s in p.data().segments() {
            match s {
                PathSegment::MoveTo(q) => {
                    self.flush(&mut pieces, layer, color);
                    start = at(q);
                    cur = start;
                }
                PathSegment::LineTo(q) => {
                    let q = at(q);
                    if q.dist(cur) > 1e-9 {
                        pieces.push(Piece::Line(cur, q));
                    }
                    cur = q;
                }
                PathSegment::QuadTo(c, q) => {
                    let (c, q) = (at(c), at(q));
                    add_curve(&mut pieces, [cur, cur.lerp(c, 2.0 / 3.0), q.lerp(c, 2.0 / 3.0), q]);
                    cur = q;
                }
                PathSegment::CubicTo(c1, c2, q) => {
                    let q = at(q);
                    add_curve(&mut pieces, [cur, at(c1), at(c2), q]);
                    cur = q;
                }
                PathSegment::Close => {
                    // Exporters often close with a rounding-sized last line; that is not an edge.
                    if cur.dist(start) > 1e-3 {
                        pieces.push(Piece::Line(cur, start));
                    }
                    cur = start;
                }
            }
        }
        self.flush(&mut pieces, layer, color);
    }

    fn flush(&mut self, pieces: &mut Vec<Piece>, layer: u16, color: [u8; 3]) {
        for p in pieces.drain(..) {
            let (prim, kind) = match p {
                Piece::Line(a, b) => (Prim::Line { a, b }, "Line"),
                Piece::Arc { c, r, a, sweep, .. } => {
                    if sweep.abs() >= TAU - 1e-3 {
                        (Prim::Arc { c, r, a0: 0.0, a1: TAU }, "Circle")
                    } else {
                        let (a0, a1) = if sweep > 0.0 { (a, a + sweep) } else { (a + sweep, a) };
                        let (a0, a1) = norm_sweep(a0, a1);
                        (Prim::Arc { c, r, a0, a1 }, "Arc")
                    }
                }
                Piece::Curve(pts) => {
                    let closed = pts.len() > 3 && pts[0].dist(pts[pts.len() - 1]) < 1e-6;
                    (Prim::Poly { pts, closed }, "Curve")
                }
            };
            let (min, max) = prim.bbox();
            if min.is_finite() && max.is_finite() {
                self.layers[layer as usize].count += 1;
                self.out.push(Entity { prim, layer, color, kind, min, max });
            }
        }
    }
}

fn bez(p: &[V2; 4], t: f64) -> V2 {
    let u = 1.0 - t;
    p[0] * (u * u * u) + p[1] * (3.0 * u * u * t) + p[2] * (3.0 * u * t * t) + p[3] * (t * t * t)
}

/// SVG programs save circles and fillets as Bézier curves. Recognises those that really are
/// circular: centre, radius, start angle and signed sweep.
fn as_arc(p: &[V2; 4]) -> Option<(V2, f64, f64, f64)> {
    let (a, mid, b) = (p[0], bez(p, 0.5), p[3]);
    let chord = a.dist(b);
    let (d1, d2) = (mid - a, b - a);
    let den = 2.0 * d1.cross(d2);
    let sag = if chord > 1e-9 { d1.cross(d2).abs() / chord } else { return None };
    if sag < 1e-2 || den.abs() < 1e-12 {
        return None;
    }
    let (l1, l2) = (d1.dot(d1), d2.dot(d2));
    let c = a + v2(d2.y * l1 - d1.y * l2, d1.x * l2 - d2.x * l1) * (1.0 / den);
    let r = c.dist(a);
    // A quarter circle drawn as one Bézier is off by 0.027 %; allow for rounded coordinates too.
    let tol = (4e-4 * r).min(0.01 * sag) + 0.004;
    if (1..16).any(|i| (bez(p, i as f64 / 16.0).dist(c) - r).abs() > tol) {
        return None;
    }
    let a0 = (a - c).angle();
    let half = |q: V2, from: f64| {
        let d = (q - c).angle() - from;
        d - TAU * (d / TAU).round()
    };
    let s1 = half(mid, a0);
    Some((c, r, a0, s1 + half(b, a0 + s1)))
}

fn add_curve(pieces: &mut Vec<Piece>, p: [V2; 4]) {
    let size = p[0].dist(p[1]).max(p[0].dist(p[2])).max(p[0].dist(p[3]));
    if size < 1e-9 {
        return;
    }
    // A straight line saved as a curve.
    let chord = p[3] - p[0];
    if chord.len() > 1e-9 {
        let off = |q: V2| (q - p[0]).cross(chord).abs() / chord.len();
        let along = |q: V2| (q - p[0]).dot(chord) / chord.dot(chord);
        if off(p[1]).max(off(p[2])) < 1e-4 && [p[1], p[2]].iter().all(|q| (-1e-6..=1.000001).contains(&along(*q))) {
            pieces.push(Piece::Line(p[0], p[3]));
            return;
        }
    }
    if let Some((c, r, a, sweep)) = as_arc(&p) {
        if let Some(Piece::Arc { c: c0, r: r0, sweep: s0, n, .. }) = pieces.last_mut() {
            let tol = 2e-3 * r + 0.01;
            if c.dist(*c0) < tol && (r - *r0).abs() < tol && s0.signum() == sweep.signum() && (*s0 + sweep).abs() < TAU + 1e-3 {
                let k = *n as f64;
                *c0 = (*c0 * k + c) * (1.0 / (k + 1.0));
                *r0 = (*r0 * k + r) / (k + 1.0);
                *s0 += sweep;
                *n += 1;
                return;
            }
        }
        pieces.push(Piece::Arc { c, r, a, sweep, n: 1 });
        return;
    }
    let n = 24;
    let pts: Vec<V2> = (1..=n).map(|i| bez(&p, i as f64 / n as f64)).collect();
    // Curves that flow into each other are one curve to the person measuring it.
    if let Some(Piece::Curve(prev)) = pieces.last_mut()
        && prev.len() >= 2
    {
        let d0 = (prev[prev.len() - 1] - prev[prev.len() - 2]).norm();
        let d1 = (pts[0] - p[0]).norm();
        if d0.dot(d1) > 0.98 {
            prev.extend(pts);
            return;
        }
    }
    let mut all = vec![p[0]];
    all.extend(pts);
    pieces.push(Piece::Curve(all));
}
