//! What is under the pointer: the snap points and edges of a drawing near a position. Shared by the
//! PC measuring view and the Android app.

use crate::dxf::{Drawing, Prim};
use crate::geom::*;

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

/// Snap points of one entity.
pub fn snaps(prim: &Prim) -> Vec<(V2, SnapKind)> {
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

/// Distance from `w` to the entity itself.
pub fn edge_dist(prim: &Prim, w: V2) -> f64 {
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

/// The snap point within `snap_tol` of `w`, or else the nearest edge within `edge_tol` (drawing
/// units). Hidden layers and text are ignored.
pub fn pick(d: &Drawing, w: V2, snap_tol: f64, edge_tol: f64) -> Option<Hit> {
    let tol = snap_tol.max(edge_tol);
    let mut best_snap: Option<(f64, V2, SnapKind, usize)> = None;
    let mut best_edge: Option<(f64, usize)> = None;
    for (i, e) in d.entities.iter().enumerate() {
        if matches!(e.prim, Prim::Text(_)) || !d.layers[e.layer as usize].visible {
            continue;
        }
        if w.x < e.min.x - tol || w.x > e.max.x + tol || w.y < e.min.y - tol || w.y > e.max.y + tol {
            // An arc's centre can lie outside its box, but is only offered near the arc itself.
            continue;
        }
        for (p, kind) in snaps(&e.prim) {
            let d = p.dist(w);
            if d <= snap_tol && best_snap.is_none_or(|b| d < b.0) {
                best_snap = Some((d, p, kind, i));
            }
        }
        let d = edge_dist(&e.prim, w);
        if d <= edge_tol && best_edge.is_none_or(|b| d < b.0) {
            best_edge = Some((d, i));
        }
    }
    if let Some((_, p, kind, ent)) = best_snap {
        return Some(Hit::Snap { p, kind, ent });
    }
    best_edge.map(|(_, ent)| Hit::Edge { ent })
}
