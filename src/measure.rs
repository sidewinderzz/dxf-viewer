//! Fusion-style "Measure": pick one or two items (snap points, lines, circles/arcs, curves) and get
//! the meaningful distances between them — perpendicular distance for parallel lines, centre and
//! edge distances for circles, angles for non-parallel lines, and so on.

use crate::dxf::Prim;
use crate::geom::*;
use std::f64::consts::{PI, TAU};

#[derive(Clone, Debug, PartialEq)]
pub enum Geo {
    Point(V2),
    Line(V2, V2),
    /// `arc`: Some((a0, a1)) for a partial arc, None for a full circle.
    Circle { c: V2, r: f64, arc: Option<(f64, f64)> },
    Curve(Vec<V2>),
}

impl Geo {
    pub fn from_prim(p: &Prim) -> Option<Geo> {
        Some(match p {
            Prim::Line { a, b } => Geo::Line(*a, *b),
            Prim::Arc { c, r, a0, a1 } => Geo::Circle {
                c: *c,
                r: *r,
                arc: (!Prim::is_full(*a0, *a1)).then_some((*a0, *a1)),
            },
            Prim::Ellipse { c, u, v, t0, t1 } => Geo::Curve(
                (0..=360).map(|i| Prim::ellipse_at(*c, *u, *v, t0 + (t1 - t0) * i as f64 / 360.0)).collect(),
            ),
            Prim::Poly { pts, closed } => {
                let mut pts = pts.clone();
                if *closed && pts.len() > 2 {
                    pts.push(pts[0]);
                }
                Geo::Curve(pts)
            }
            Prim::Point { p } => Geo::Point(*p),
            Prim::Text(_) => return None,
        })
    }
    fn rank(&self) -> u8 {
        match self {
            Geo::Point(_) => 0,
            Geo::Line(..) => 1,
            Geo::Circle { .. } => 2,
            Geo::Curve(_) => 3,
        }
    }
    /// Dense polyline approximation (used for generic minimum-distance queries).
    fn samples(&self) -> Vec<V2> {
        match self {
            Geo::Point(p) => vec![*p],
            Geo::Line(a, b) => vec![*a, *b],
            Geo::Circle { c, r, arc } => {
                let (a0, a1) = arc.unwrap_or((0.0, TAU));
                let n = (((a1 - a0) / TAU) * 1440.0).ceil().max(8.0) as usize;
                (0..=n).map(|i| *c + V2::polar(a0 + (a1 - a0) * i as f64 / n as f64) * *r).collect()
            }
            Geo::Curve(p) => p.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Val {
    Len(f64),
    Ang(f64),
    Coord(V2),
    Text(String),
}

#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    pub val: Val,
    pub primary: bool,
}

#[derive(Clone, Debug)]
pub enum Viz {
    /// Dimension line with arrows and a length label; `offset` shifts it sideways in screen pixels.
    Dim { a: V2, b: V2, offset: f32 },
    /// Radius leader from the centre to a point on the curve, labelled "R …".
    Radius { c: V2, p: V2 },
    /// Diameter across a circle, labelled "Ø …".
    Diameter { a: V2, b: V2 },
    /// Thin dashed construction line.
    Guide { a: V2, b: V2 },
    Dot(V2),
}

#[derive(Clone, Debug, Default)]
pub struct Measurement {
    pub title: String,
    pub rows: Vec<Row>,
    pub viz: Vec<Viz>,
    pub note: Option<String>,
}

impl Measurement {
    fn new(title: &str) -> Self {
        Measurement { title: title.into(), ..Default::default() }
    }
    fn row(&mut self, label: &str, val: Val, primary: bool) -> &mut Self {
        self.rows.push(Row { label: label.into(), val, primary });
        self
    }
    fn len(&mut self, label: &str, v: f64, primary: bool) -> &mut Self {
        self.row(label, Val::Len(v), primary)
    }
}

pub fn measure(sel: &[Geo]) -> Option<Measurement> {
    match sel {
        [a] => Some(single(a)),
        [a, b] => {
            let (a, b) = if a.rank() <= b.rank() { (a, b) } else { (b, a) };
            Some(pair(a, b))
        }
        _ => None,
    }
}

fn line_angle(a: V2, b: V2) -> f64 {
    (b - a).angle().rem_euclid(TAU)
}

fn single(g: &Geo) -> Measurement {
    match g {
        Geo::Point(p) => {
            let mut m = Measurement::new("Point");
            m.row("Position", Val::Coord(*p), true);
            m.viz.push(Viz::Dot(*p));
            m
        }
        Geo::Line(a, b) => {
            let mut m = Measurement::new("Line");
            m.len("Length", a.dist(*b), true)
                .row("Angle", Val::Ang(line_angle(*a, *b)), false)
                .len("ΔX", (b.x - a.x).abs(), false)
                .len("ΔY", (b.y - a.y).abs(), false)
                .row("Start", Val::Coord(*a), false)
                .row("End", Val::Coord(*b), false);
            m.viz.push(Viz::Dim { a: *a, b: *b, offset: 18.0 });
            m
        }
        Geo::Circle { c, r, arc: None } => {
            let mut m = Measurement::new("Circle");
            m.len("Diameter", 2.0 * r, true)
                .len("Radius", *r, false)
                .len("Circumference", TAU * r, false)
                .row("Center", Val::Coord(*c), false);
            m.viz.push(Viz::Diameter { a: *c - v2(*r, 0.0), b: *c + v2(*r, 0.0) });
            m.viz.push(Viz::Dot(*c));
            m
        }
        Geo::Circle { c, r, arc: Some((a0, a1)) } => {
            let sweep = a1 - a0;
            let (p0, p1) = (*c + V2::polar(*a0) * *r, *c + V2::polar(*a1) * *r);
            let mut m = Measurement::new("Arc");
            m.len("Radius", *r, true)
                .len("Diameter", 2.0 * r, false)
                .len("Arc length", r * sweep, false)
                .row("Included angle", Val::Ang(sweep), false)
                .len("Chord", p0.dist(p1), false)
                .row("Center", Val::Coord(*c), false);
            m.viz.push(Viz::Radius { c: *c, p: *c + V2::polar(a0 + sweep * 0.5) * *r });
            m.viz.push(Viz::Dot(*c));
            m
        }
        Geo::Curve(pts) => {
            let len: f64 = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
            let mut m = Measurement::new("Curve");
            m.len("Length", len, true);
            if let (Some(a), Some(b)) = (pts.first(), pts.last()) {
                if a.dist(*b) > 0.0 {
                    m.len("Chord (start to end)", a.dist(*b), false);
                }
                m.row("Start", Val::Coord(*a), false).row("End", Val::Coord(*b), false);
            }
            m
        }
    }
}

/// Nearest point on a circle or arc to p.
fn nearest_on_circle(p: V2, c: V2, r: f64, arc: Option<(f64, f64)>) -> V2 {
    let a = (p - c).angle();
    match arc {
        Some((a0, a1)) if !angle_in(a, a0, a1) => {
            let (e0, e1) = (c + V2::polar(a0) * r, c + V2::polar(a1) * r);
            if e0.dist(p) <= e1.dist(p) { e0 } else { e1 }
        }
        _ => c + (p - c).norm() * r,
    }
}

fn seg_seg(a: V2, b: V2, c: V2, d: V2) -> (f64, V2, V2) {
    if let Some(x) = segments_intersect(a, b, c, d) {
        return (0.0, x, x);
    }
    let mut best = (f64::INFINITY, a, c);
    for (p, s0, s1, flip) in [(a, c, d, false), (b, c, d, false), (c, a, b, true), (d, a, b, true)] {
        let (q, _) = closest_on_segment(p, s0, s1);
        let dd = p.dist(q);
        if dd < best.0 {
            best = if flip { (dd, q, p) } else { (dd, p, q) };
        }
    }
    best
}

/// Minimum distance between two polylines (a point is a 1-vertex polyline). Returns the closest pair.
fn poly_min(a: &[V2], b: &[V2]) -> (f64, V2, V2) {
    let seg = |s: &[V2], i: usize| if s.len() == 1 { (s[0], s[0]) } else { (s[i], s[i + 1]) };
    let na = a.len().saturating_sub(1).max(1);
    let nb = b.len().saturating_sub(1).max(1);
    let mut best = (f64::INFINITY, V2::default(), V2::default());
    for i in 0..na {
        let (a0, a1) = seg(a, i);
        for j in 0..nb {
            let (b0, b1) = seg(b, j);
            let r = seg_seg(a0, a1, b0, b1);
            if r.0 < best.0 {
                best = r;
            }
        }
    }
    best
}

fn min_dist(a: &Geo, b: &Geo) -> (f64, V2, V2) {
    match (a, b) {
        (Geo::Point(p), Geo::Circle { c, r, arc }) => {
            let q = nearest_on_circle(*p, *c, *r, *arc);
            (p.dist(q), *p, q)
        }
        _ => poly_min(&a.samples(), &b.samples()),
    }
}

fn pair(a: &Geo, b: &Geo) -> Measurement {
    match (a, b) {
        (Geo::Point(p), Geo::Point(q)) => {
            let mut m = Measurement::new("Point to point");
            m.len("Distance", p.dist(*q), true)
                .len("ΔX", (q.x - p.x).abs(), false)
                .len("ΔY", (q.y - p.y).abs(), false)
                .row("Angle", Val::Ang(line_angle(*p, *q)), false);
            m.viz.push(Viz::Dim { a: *p, b: *q, offset: 0.0 });
            m
        }
        (Geo::Point(p), Geo::Line(a, b)) => {
            let d = *b - *a;
            let foot = *a + d * ((*p - *a).dot(d) / d.dot(d).max(1e-300));
            let (near, _) = closest_on_segment(*p, *a, *b);
            let mut m = Measurement::new("Point to line");
            m.len("Perpendicular distance", p.dist(foot), true);
            if near.dist(foot) > 1e-9 {
                m.len("Nearest distance to segment", p.dist(near), false);
                m.viz.push(Viz::Guide { a: near, b: foot });
            }
            m.viz.push(Viz::Dim { a: *p, b: foot, offset: 0.0 });
            m
        }
        (Geo::Point(p), Geo::Circle { c, r, arc }) => {
            let d = p.dist(*c);
            let edge = *c + (*p - *c).norm() * *r;
            let mut m = Measurement::new(if arc.is_some() { "Point to arc" } else { "Point to circle" });
            m.len("To edge (nearest)", (d - r).abs(), true)
                .len("To center", d, true)
                .len("To edge (farthest)", d + r, false)
                .len("Radius", *r, false);
            let on = nearest_on_circle(*p, *c, *r, *arc);
            if on.dist(edge) > 1e-9 {
                m.len("To nearest point on arc", p.dist(on), false);
                m.note = Some("Edge distances use the arc's full circle.".into());
            }
            m.viz.push(Viz::Guide { a: *p, b: *c });
            m.viz.push(Viz::Dim { a: *p, b: edge, offset: 0.0 });
            m.viz.push(Viz::Dot(*c));
            m
        }
        (Geo::Line(a1, b1), Geo::Line(a2, b2)) => line_line(*a1, *b1, *a2, *b2),
        (Geo::Line(a, b), Geo::Circle { c, r, arc }) => {
            let d = *b - *a;
            let foot = *a + d * ((*c - *a).dot(d) / d.dot(d).max(1e-300));
            let dc = c.dist(foot);
            let mut m = Measurement::new(if arc.is_some() { "Line to arc" } else { "Line to circle" });
            m.len("Center to line", dc, true);
            if dc > *r + 1e-9 {
                m.len("Edge to line (nearest)", dc - r, true);
            } else if (dc - r).abs() <= 1e-9 * r.max(1.0) {
                m.row("Edge to line", Val::Text("Tangent (0)".into()), true);
            } else {
                m.row("Edge to line", Val::Text("Line crosses the circle".into()), true);
            }
            m.len("Edge to line (farthest)", dc + r, false).len("Radius", *r, false);
            if arc.is_some() {
                m.note = Some("Edge distances use the arc's full circle.".into());
            }
            let dir = (foot - *c).norm();
            m.viz.push(Viz::Guide { a: *c, b: foot });
            m.viz.push(Viz::Dot(*c));
            if dc > *r {
                m.viz.push(Viz::Dim { a: *c + dir * *r, b: foot, offset: 0.0 });
            }
            m.viz.push(Viz::Dim { a: *c, b: foot, offset: 22.0 });
            extend_guide(&mut m, foot, *a, *b);
            m
        }
        (Geo::Circle { c: c1, r: r1, arc: arc1 }, Geo::Circle { c: c2, r: r2, arc: arc2 }) => {
            let d = c1.dist(*c2);
            let mut m = Measurement::new("Circle to circle");
            if d < 1e-9 * r1.max(*r2).max(1.0) {
                m.title = "Concentric circles".into();
                m.len("Radial gap", (r1 - r2).abs(), true)
                    .len("Center to center", 0.0, false)
                    .len("Diameter 1", 2.0 * r1, false)
                    .len("Diameter 2", 2.0 * r2, false);
                let p = *c1 + v2(r1.min(*r2), 0.0);
                let q = *c1 + v2(r1.max(*r2), 0.0);
                m.viz.push(Viz::Dim { a: p, b: q, offset: 0.0 });
                m.viz.push(Viz::Dot(*c1));
                return m;
            }
            let dir = (*c2 - *c1).norm();
            m.len("Center to center", d, true);
            let (big, small) = if r1 >= r2 { ((*c1, *r1), (*c2, *r2)) } else { ((*c2, *r2), (*c1, *r1)) };
            if d >= r1 + r2 {
                m.len("Edge to edge (nearest)", d - r1 - r2, true);
                m.viz.push(Viz::Dim { a: *c1 + dir * *r1, b: *c2 - dir * *r2, offset: -22.0 });
            } else if d <= big.1 - small.1 {
                m.len("Wall gap (inside, nearest)", big.1 - small.1 - d, true);
                let dd = (small.0 - big.0).norm();
                m.viz.push(Viz::Dim { a: small.0 + dd * small.1, b: big.0 + dd * big.1, offset: 0.0 });
            } else {
                m.row("Edge to edge", Val::Text("Circles overlap".into()), true);
            }
            m.len("Edge to edge (farthest)", d + r1 + r2, false)
                .len("ΔX (centers)", (c2.x - c1.x).abs(), false)
                .len("ΔY (centers)", (c2.y - c1.y).abs(), false)
                .row("Angle (centers)", Val::Ang(line_angle(*c1, *c2)), false)
                .len("Diameter 1", 2.0 * r1, false)
                .len("Diameter 2", 2.0 * r2, false);
            if arc1.is_some() || arc2.is_some() {
                m.note = Some("Arcs are measured as their full circles (like Fusion's cylindrical faces).".into());
            }
            m.viz.push(Viz::Dim { a: *c1, b: *c2, offset: 0.0 });
            m.viz.push(Viz::Dot(*c1));
            m.viz.push(Viz::Dot(*c2));
            m
        }
        _ => {
            let (d, p, q) = min_dist(a, b);
            let mut m = Measurement::new("Minimum distance");
            m.len("Minimum distance", d, true)
                .len("ΔX", (q.x - p.x).abs(), false)
                .len("ΔY", (q.y - p.y).abs(), false);
            m.viz.push(Viz::Dim { a: p, b: q, offset: 0.0 });
            m
        }
    }
}

/// Dashed extension from a segment to a point on its infinite line, when the point is outside it.
fn extend_guide(m: &mut Measurement, p: V2, a: V2, b: V2) {
    let (near, _) = closest_on_segment(p, a, b);
    if near.dist(p) > 1e-9 {
        m.viz.push(Viz::Guide { a: near, b: p });
    }
}

fn line_line(a1: V2, b1: V2, a2: V2, b2: V2) -> Measurement {
    let d1 = (b1 - a1).norm();
    let d2 = (b2 - a2).norm();
    let acute = d1.dot(d2).abs().clamp(0.0, 1.0).acos();
    let (gap, p, q) = seg_seg(a1, b1, a2, b2);
    if acute < 0.01f64.to_radians() {
        let perp = (a2 - a1).cross(d1).abs();
        if perp <= 1e-9 * a1.dist(b1).max(a2.dist(b2)).max(1.0) {
            let mut m = Measurement::new("Collinear lines");
            let ts = [0.0, (b1 - a1).dot(d1), (a2 - a1).dot(d1), (b2 - a1).dot(d1)];
            let span = ts.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - ts.iter().cloned().fold(f64::INFINITY, f64::min);
            m.len("Gap between segments", gap, true).len("Overall span", span, false);
            if gap > 0.0 {
                m.viz.push(Viz::Dim { a: p, b: q, offset: 18.0 });
            }
            return m;
        }
        let mut m = Measurement::new("Parallel lines");
        m.len("Perpendicular distance", perp, true);
        if (gap - perp).abs() > 1e-9 * perp.max(1.0) {
            m.len("Gap between segments", gap, false);
        }
        // Place the dimension in the overlap of the two segments, if they overlap.
        let l1 = a1.dist(b1);
        let (t0, t1) = {
            let (u, v) = ((a2 - a1).dot(d1), (b2 - a1).dot(d1));
            (u.min(v), u.max(v))
        };
        let (lo, hi) = (t0.max(0.0), t1.min(l1));
        let t = if lo <= hi { (lo + hi) * 0.5 } else { l1 * 0.5 };
        let pa = a1 + d1 * t;
        let pb = a2 + d2 * (pa - a2).dot(d2);
        m.row("Angle", Val::Text(format!("Parallel ({:.4}°)", acute.to_degrees())), false);
        m.len("Overlap length", (hi - lo).max(0.0), false);
        m.viz.push(Viz::Dim { a: pa, b: pb, offset: 0.0 });
        extend_guide(&mut m, pb, a2, b2);
        return m;
    }
    let mut m = Measurement::new("Angle between lines");
    m.row("Angle", Val::Ang(acute), true)
        .row("Supplementary angle", Val::Ang(PI - acute), false)
        .len("Minimum distance", gap, gap > 0.0);
    if let Some(x) = line_intersection(a1, b1, a2, b2) {
        m.row("Intersection", Val::Coord(x), false);
        m.viz.push(Viz::Dot(x));
        extend_guide(&mut m, x, a1, b1);
        extend_guide(&mut m, x, a2, b2);
    }
    if gap > 0.0 {
        m.viz.push(Viz::Dim { a: p, b: q, offset: 0.0 });
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn primary(m: &Measurement, label: &str) -> f64 {
        match m.rows.iter().find(|r| r.label == label).map(|r| &r.val) {
            Some(Val::Len(v)) | Some(Val::Ang(v)) => *v,
            other => panic!("{label}: {other:?} in {m:?}"),
        }
    }

    #[test]
    fn parallel_lines_give_perpendicular_distance() {
        let m = measure(&[Geo::Line(v2(0.0, 0.0), v2(10.0, 0.0)), Geo::Line(v2(20.0, 3.0), v2(5.0, 3.0))]).unwrap();
        assert_eq!(m.title, "Parallel lines");
        assert!((primary(&m, "Perpendicular distance") - 3.0).abs() < 1e-12);
        assert!((primary(&m, "Overlap length") - 5.0).abs() < 1e-12);
    }

    #[test]
    fn collinear_lines_give_gap_and_span() {
        let m = measure(&[Geo::Line(v2(0.0, 0.0), v2(10.0, 0.0)), Geo::Line(v2(18.0, 0.0), v2(30.0, 0.0))]).unwrap();
        assert_eq!(m.title, "Collinear lines");
        assert!((primary(&m, "Gap between segments") - 8.0).abs() < 1e-12);
        assert!((primary(&m, "Overall span") - 30.0).abs() < 1e-12);
    }

    #[test]
    fn crossing_lines_give_angle() {
        let m = measure(&[Geo::Line(v2(0.0, 0.0), v2(10.0, 0.0)), Geo::Line(v2(0.0, 0.0), v2(10.0, 10.0))]).unwrap();
        assert!((primary(&m, "Angle").to_degrees() - 45.0).abs() < 1e-9);
    }

    #[test]
    fn circles_center_and_edge() {
        let c1 = Geo::Circle { c: v2(0.0, 0.0), r: 5.0, arc: None };
        let c2 = Geo::Circle { c: v2(30.0, 40.0), r: 10.0, arc: None };
        let m = measure(&[c1.clone(), c2]).unwrap();
        assert!((primary(&m, "Center to center") - 50.0).abs() < 1e-12);
        assert!((primary(&m, "Edge to edge (nearest)") - 35.0).abs() < 1e-12);
        assert!((primary(&m, "Edge to edge (farthest)") - 65.0).abs() < 1e-12);
        let inner = Geo::Circle { c: v2(1.0, 0.0), r: 2.0, arc: None };
        let m = measure(&[c1, inner]).unwrap();
        assert!((primary(&m, "Wall gap (inside, nearest)") - 2.0).abs() < 1e-12);
    }

    #[test]
    fn line_to_circle() {
        let m = measure(&[
            Geo::Circle { c: v2(0.0, 10.0), r: 4.0, arc: None },
            Geo::Line(v2(-5.0, 0.0), v2(5.0, 0.0)),
        ])
        .unwrap();
        assert!((primary(&m, "Center to line") - 10.0).abs() < 1e-12);
        assert!((primary(&m, "Edge to line (nearest)") - 6.0).abs() < 1e-12);
    }

    #[test]
    fn point_and_curve_minimum() {
        let m = measure(&[Geo::Curve(vec![v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 10.0)]), Geo::Point(v2(5.0, 2.0))]).unwrap();
        assert!((primary(&m, "Minimum distance") - 2.0).abs() < 1e-12);
    }

    #[test]
    fn arcs_and_circles_get_labelled_radius_and_diameter() {
        let arc = measure(&[Geo::Circle { c: v2(0.0, 0.0), r: 10.0, arc: Some((0.0, PI / 2.0)) }]).unwrap();
        assert_eq!(arc.rows[0].label, "Radius");
        assert!(arc.rows[0].primary);
        assert!(arc.viz.iter().any(|v| matches!(v, Viz::Radius { c, p } if c.dist(*p) > 9.999 && c.dist(*p) < 10.001)));
        let circle = measure(&[Geo::Circle { c: v2(0.0, 0.0), r: 5.0, arc: None }]).unwrap();
        assert_eq!(circle.rows[0].label, "Diameter");
        assert!(circle.viz.iter().any(|v| matches!(v, Viz::Diameter { a, b } if a.dist(*b) > 9.999)));
    }
}