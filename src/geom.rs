//! 2D double-precision vectors and affine transforms (drawing coordinates stay f64 until screen space).

use std::f64::consts::TAU;
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V2 {
    pub x: f64,
    pub y: f64,
}

pub const fn v2(x: f64, y: f64) -> V2 {
    V2 { x, y }
}

impl V2 {
    pub fn dot(self, o: V2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: V2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn norm(self) -> V2 {
        let l = self.len();
        if l > 0.0 { self * (1.0 / l) } else { v2(1.0, 0.0) }
    }
    /// Rotated 90° counter-clockwise.
    pub fn perp(self) -> V2 {
        v2(-self.y, self.x)
    }
    pub fn angle(self) -> f64 {
        self.y.atan2(self.x)
    }
    pub fn polar(a: f64) -> V2 {
        v2(a.cos(), a.sin())
    }
    pub fn lerp(self, o: V2, t: f64) -> V2 {
        self + (o - self) * t
    }
    pub fn dist(self, o: V2) -> f64 {
        (self - o).len()
    }
    pub fn min(self, o: V2) -> V2 {
        v2(self.x.min(o.x), self.y.min(o.y))
    }
    pub fn max(self, o: V2) -> V2 {
        v2(self.x.max(o.x), self.y.max(o.y))
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

impl Add for V2 {
    type Output = V2;
    fn add(self, o: V2) -> V2 {
        v2(self.x + o.x, self.y + o.y)
    }
}
impl Sub for V2 {
    type Output = V2;
    fn sub(self, o: V2) -> V2 {
        v2(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for V2 {
    type Output = V2;
    fn mul(self, s: f64) -> V2 {
        v2(self.x * s, self.y * s)
    }
}
impl Neg for V2 {
    type Output = V2;
    fn neg(self) -> V2 {
        v2(-self.x, -self.y)
    }
}

/// x' = a·x + b·y + c,  y' = d·x + e·y + f
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 0.0, e: 1.0, f: 0.0 };
    pub fn translate(t: V2) -> Affine {
        Affine { c: t.x, f: t.y, ..Self::IDENTITY }
    }
    pub fn rotate(r: f64) -> Affine {
        let (s, c) = r.sin_cos();
        Affine { a: c, b: -s, c: 0.0, d: s, e: c, f: 0.0 }
    }
    pub fn scale(sx: f64, sy: f64) -> Affine {
        Affine { a: sx, e: sy, ..Self::IDENTITY }
    }
    /// `self ∘ o`: apply `o` first, then `self`.
    pub fn then(self, o: Affine) -> Affine {
        // returns self * o
        Affine {
            a: self.a * o.a + self.b * o.d,
            b: self.a * o.b + self.b * o.e,
            c: self.a * o.c + self.b * o.f + self.c,
            d: self.d * o.a + self.e * o.d,
            e: self.d * o.b + self.e * o.e,
            f: self.d * o.c + self.e * o.f + self.f,
        }
    }
    pub fn apply(&self, p: V2) -> V2 {
        v2(self.a * p.x + self.b * p.y + self.c, self.d * p.x + self.e * p.y + self.f)
    }
    pub fn vec(&self, p: V2) -> V2 {
        v2(self.a * p.x + self.b * p.y, self.d * p.x + self.e * p.y)
    }
    pub fn det(&self) -> f64 {
        self.a * self.e - self.b * self.d
    }
    /// Uniform scale factor (geometric mean of the axis scales).
    pub fn scale_factor(&self) -> f64 {
        self.det().abs().sqrt()
    }
    /// Some((scale, rotation, mirrored)) when this is a similarity transform (circles stay circles).
    pub fn similarity(&self) -> Option<(f64, f64, bool)> {
        let c1 = v2(self.a, self.d);
        let c2 = v2(self.b, self.e);
        let (s1, s2) = (c1.len(), c2.len());
        let tol = 1e-9 * s1.max(s2).max(1e-300);
        if (s1 - s2).abs() <= tol * 10.0 && c1.dot(c2).abs() <= tol * s1.max(s2) * 10.0 {
            Some((s1, c1.angle(), self.det() < 0.0))
        } else {
            None
        }
    }
}

/// Arbitrary-axis algorithm reduced to 2D: entities whose extrusion points down (-Z) are mirrored in X.
pub fn ocs(nz: f64) -> Affine {
    if nz < 0.0 { Affine::scale(-1.0, 1.0) } else { Affine::IDENTITY }
}

/// Normalise so that a0 ∈ [0, TAU) and a0 < a1 ≤ a0 + TAU.
pub fn norm_sweep(a0: f64, a1: f64) -> (f64, f64) {
    let s = a0.rem_euclid(TAU);
    let mut sweep = (a1 - a0).rem_euclid(TAU);
    if sweep < 1e-12 {
        sweep = TAU;
    }
    (s, s + sweep)
}

/// Is angle `a` inside the ccw sweep [a0, a1] (a0 normalised by norm_sweep)?
pub fn angle_in(a: f64, a0: f64, a1: f64) -> bool {
    let t = (a - a0).rem_euclid(TAU);
    t <= (a1 - a0) + 1e-12
}

pub fn closest_on_segment(p: V2, a: V2, b: V2) -> (V2, f64) {
    let d = b - a;
    let l2 = d.dot(d);
    let t = if l2 > 0.0 { ((p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + d * t, t)
}

pub fn dist_point_segment(p: V2, a: V2, b: V2) -> f64 {
    closest_on_segment(p, a, b).0.dist(p)
}

pub fn segments_intersect(a: V2, b: V2, c: V2, d: V2) -> Option<V2> {
    let r = b - a;
    let s = d - c;
    let den = r.cross(s);
    if den.abs() < 1e-300 {
        return None;
    }
    let t = (c - a).cross(s) / den;
    let u = (c - a).cross(r) / den;
    if (-1e-12..=1.0 + 1e-12).contains(&t) && (-1e-12..=1.0 + 1e-12).contains(&u) {
        Some(a + r * t)
    } else {
        None
    }
}

/// Intersection of two infinite lines.
pub fn line_intersection(a: V2, b: V2, c: V2, d: V2) -> Option<V2> {
    let r = b - a;
    let s = d - c;
    let den = r.cross(s);
    if den.abs() < 1e-12 * r.len() * s.len() {
        return None;
    }
    Some(a + r * ((c - a).cross(s) / den))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn affine_compose_and_similarity() {
        let m = Affine::translate(v2(5.0, 1.0)).then(Affine::rotate(1.0)).then(Affine::scale(2.0, 2.0));
        let p = m.apply(v2(1.0, 0.0));
        assert!((p - v2(5.0 + 2.0 * 1f64.cos(), 1.0 + 2.0 * 1f64.sin())).len() < 1e-12);
        let (s, r, mir) = m.similarity().unwrap();
        assert!((s - 2.0).abs() < 1e-12 && (r - 1.0).abs() < 1e-12 && !mir);
        assert!(Affine::scale(-1.0, 1.0).similarity().unwrap().2);
        assert!(Affine::scale(2.0, 1.0).similarity().is_none());
    }
    #[test]
    fn sweeps() {
        let (a0, a1) = norm_sweep(-0.5, 0.5);
        assert!((a1 - a0 - 1.0).abs() < 1e-12);
        assert!(angle_in(0.0, a0, a1));
        assert!(!angle_in(3.0, a0, a1));
        let (b0, b1) = norm_sweep(0.0, TAU);
        assert!((b1 - b0 - TAU).abs() < 1e-12);
    }
}
