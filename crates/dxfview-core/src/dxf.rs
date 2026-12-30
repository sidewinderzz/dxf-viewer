//! Tolerant DXF reader (ASCII and binary) that flattens model space into world-space primitives.
//!
//! Blocks/INSERTs (with arrays, nesting, mirroring), dimensions (via their anonymous blocks), OCS
//! extrusion, LWPOLYLINE/POLYLINE bulges, splines (NURBS), ellipses, text/mtext/attributes, solids
//! and leaders are supported. Hatches, meshes, ACIS solids, images etc. are counted and skipped.

use crate::geom::*;
use std::collections::HashMap;
use std::f64::consts::TAU;

#[derive(Clone, Debug)]
pub struct Text {
    pub p: V2,
    /// Cap height in drawing units.
    pub h: f64,
    pub rot: f64,
    pub text: String,
    /// Anchor as fractions of the text block: 0 = left / bottom, 1 = right / top.
    pub hx: f32,
    pub vy: f32,
}

#[derive(Clone, Debug)]
pub enum Prim {
    Line { a: V2, b: V2 },
    /// Counter-clockwise from a0 to a1 (radians, a0 < a1 ≤ a0 + TAU).
    Arc { c: V2, r: f64, a0: f64, a1: f64 },
    /// p(t) = c + u·cos t + v·sin t, t from t0 to t1.
    Ellipse { c: V2, u: V2, v: V2, t0: f64, t1: f64 },
    Poly { pts: Vec<V2>, closed: bool },
    Point { p: V2 },
    Text(Box<Text>),
}

impl Prim {
    pub fn is_full(a0: f64, a1: f64) -> bool {
        a1 - a0 >= TAU - 1e-9
    }
    pub fn ellipse_at(c: V2, u: V2, v: V2, t: f64) -> V2 {
        c + u * t.cos() + v * t.sin()
    }
    pub fn bbox(&self) -> (V2, V2) {
        let mut lo = v2(f64::INFINITY, f64::INFINITY);
        let mut hi = v2(f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut add = |p: V2| {
            lo = lo.min(p);
            hi = hi.max(p);
        };
        match self {
            Prim::Line { a, b } => {
                add(*a);
                add(*b);
            }
            Prim::Arc { c, r, a0, a1 } => {
                add(*c + V2::polar(*a0) * *r);
                add(*c + V2::polar(*a1) * *r);
                for k in 0..4 {
                    let q = k as f64 * TAU / 4.0;
                    if angle_in(q, *a0, *a1) {
                        add(*c + V2::polar(q) * *r);
                    }
                }
            }
            Prim::Ellipse { c, u, v, t0, t1 } => {
                for i in 0..=64 {
                    add(Prim::ellipse_at(*c, *u, *v, t0 + (t1 - t0) * i as f64 / 64.0));
                }
            }
            Prim::Poly { pts, .. } => pts.iter().for_each(|p| add(*p)),
            Prim::Point { p } => add(*p),
            Prim::Text(t) => {
                let lines = t.text.lines().count().max(1) as f64;
                let chars = t.text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f64;
                let (w, h) = (chars * t.h * 0.9, lines * t.h * 1.6);
                let x = V2::polar(t.rot);
                let y = x.perp();
                let o = t.p - x * (w * t.hx as f64) - y * (h * t.vy as f64);
                for (i, j) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                    add(o + x * (w * i) + y * (h * j));
                }
            }
        }
        (lo, hi)
    }
}

pub struct Entity {
    pub prim: Prim,
    pub layer: u16,
    pub color: [u8; 3],
    pub kind: &'static str,
    pub min: V2,
    pub max: V2,
}

pub struct Layer {
    pub name: String,
    pub color: [u8; 3],
    pub visible: bool,
    pub count: usize,
}

pub struct Drawing {
    pub entities: Vec<Entity>,
    pub layers: Vec<Layer>,
    /// $INSUNITS (0 = unitless).
    pub insunits: i64,
    /// $MEASUREMENT: Some(true) metric, Some(false) imperial.
    pub metric: Option<bool>,
    pub version: String,
    pub min: V2,
    pub max: V2,
    /// Entity types that were present but not drawn, with counts.
    pub skipped: Vec<(String, usize)>,
}

impl Drawing {
    pub fn has_extents(&self) -> bool {
        self.min.is_finite() && self.max.is_finite() && self.min.x <= self.max.x
    }
}

/// Millimetres per drawing unit for a $INSUNITS code.
pub fn insunits_mm(code: i64) -> Option<f64> {
    Some(match code {
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.0,
        4 => 1.0,
        5 => 10.0,
        6 => 1000.0,
        7 => 1_000_000.0,
        8 => 0.0000254,
        9 => 0.0254,
        10 => 914.4,
        13 => 0.001,
        14 => 100.0,
        _ => return None,
    })
}

pub fn insunits_name(code: i64) -> &'static str {
    match code {
        1 => "inches",
        2 => "feet",
        3 => "miles",
        4 => "millimetres",
        5 => "centimetres",
        6 => "metres",
        7 => "kilometres",
        8 => "microinches",
        9 => "mils",
        10 => "yards",
        13 => "microns",
        14 => "decimetres",
        _ => "unitless",
    }
}

// ---------------------------------------------------------------------------------------- decode

const BINARY_SENTINEL: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

pub fn decode(bytes: &[u8]) -> Result<String, String> {
    if let Some(rest) = bytes.strip_prefix(BINARY_SENTINEL) {
        return binary_to_text(rest);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    Ok(match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        // Pre-2007 DXF is in the drawing's ANSI code page; Latin-1 is right for everything that matters here.
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    })
}

fn binary_to_text(b: &[u8]) -> Result<String, String> {
    let two_byte_codes = b.len() > 1 && b[1] == 0;
    let mut i = 0;
    let mut out = String::with_capacity(b.len() * 2);
    let err = || "Binary DXF is truncated or corrupt.".to_string();
    let take = |i: &mut usize, n: usize| -> Result<&[u8], String> {
        let s = b.get(*i..*i + n).ok_or_else(err)?;
        *i += n;
        Ok(s)
    };
    while i < b.len() {
        let code = if two_byte_codes {
            let s = take(&mut i, 2)?;
            u16::from_le_bytes([s[0], s[1]]) as i32
        } else {
            let c = take(&mut i, 1)?[0];
            if c == 255 {
                let s = take(&mut i, 2)?;
                u16::from_le_bytes([s[0], s[1]]) as i32
            } else {
                c as i32
            }
        };
        let value = match code {
            310..=319 | 1004 => {
                let n = take(&mut i, 1)?[0] as usize;
                let s = take(&mut i, n)?;
                s.iter().map(|x| format!("{x:02X}")).collect()
            }
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                let s = take(&mut i, 8)?;
                f64::from_le_bytes(s.try_into().unwrap()).to_string()
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                let s = take(&mut i, 2)?;
                i16::from_le_bytes([s[0], s[1]]).to_string()
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => {
                let s = take(&mut i, 4)?;
                i32::from_le_bytes(s.try_into().unwrap()).to_string()
            }
            160..=169 => {
                let s = take(&mut i, 8)?;
                i64::from_le_bytes(s.try_into().unwrap()).to_string()
            }
            290..=299 => take(&mut i, 1)?[0].to_string(),
            _ => {
                let end = b[i..].iter().position(|&c| c == 0).ok_or_else(err)?;
                let s = &b[i..i + end];
                i += end + 1;
                match std::str::from_utf8(s) {
                    Ok(s) => s.to_string(),
                    Err(_) => s.iter().map(|&c| c as char).collect(),
                }
            }
        };
        out.push_str(&code.to_string());
        out.push('\n');
        out.push_str(&value);
        out.push('\n');
        if code == 0 && value == "EOF" {
            break;
        }
    }
    Ok(out)
}

type G<'a> = (i32, &'a str);

fn tokenize(text: &str) -> Result<Vec<G<'_>>, String> {
    let mut out = Vec::with_capacity(text.len() / 12);
    let mut lines = text.lines();
    let mut line_no = 0usize;
    while let Some(c) = lines.next() {
        line_no += 1;
        let c = c.trim();
        if c.is_empty() {
            // Tolerate trailing blank lines.
            if lines.clone().all(|l| l.trim().is_empty()) {
                break;
            }
        }
        let Some(v) = lines.next() else { break };
        line_no += 1;
        let Ok(code) = c.parse::<i32>() else {
            if out.len() < 4 {
                return Err("This is not a DXF file (it does not start with DXF group codes).".into());
            }
            return Err(format!("DXF is malformed near line {line_no} (expected a group code, found {c:?})."));
        };
        let v = if code == 1 || code == 3 { v.trim_end() } else { v.trim() };
        out.push((code, v));
    }
    if out.is_empty() {
        return Err(if text.trim().is_empty() {
            "The file is empty.".into()
        } else {
            "This is not a DXF file (it does not start with DXF group codes).".into()
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------- groups

fn gs<'a>(g: &[G<'a>], code: i32) -> Option<&'a str> {
    g.iter().find(|x| x.0 == code).map(|x| x.1)
}
fn gf(g: &[G], code: i32) -> Option<f64> {
    gs(g, code).and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}
fn gi(g: &[G], code: i32) -> Option<i64> {
    gs(g, code).and_then(|s| {
        let s = s.trim();
        s.parse::<i64>().ok().or_else(|| s.parse::<f64>().ok().map(|f| f as i64))
    })
}
fn pt(g: &[G], code: i32) -> V2 {
    v2(gf(g, code).unwrap_or(0.0), gf(g, code + 10).unwrap_or(0.0))
}
fn num(s: &str) -> f64 {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0)
}

struct Raw<'a> {
    kind: &'a str,
    g: &'a [G<'a>],
    sub: Vec<Raw<'a>>,
}

fn record<'a>(p: &'a [G<'a>], i: &mut usize) -> (&'a str, &'a [G<'a>]) {
    let kind = p[*i].1;
    *i += 1;
    let start = *i;
    while *i < p.len() && p[*i].0 != 0 {
        *i += 1;
    }
    (kind, &p[start..*i])
}

fn is_end(g: &G) -> bool {
    g.0 == 0 && matches!(g.1, "ENDSEC" | "ENDBLK" | "EOF" | "SECTION")
}

fn read_entities<'a>(p: &'a [G<'a>], i: &mut usize) -> Vec<Raw<'a>> {
    let mut out = Vec::new();
    while *i < p.len() {
        if p[*i].0 != 0 {
            *i += 1;
            continue;
        }
        if is_end(&p[*i]) {
            break;
        }
        let (kind, g) = record(p, i);
        let mut raw = Raw { kind, g, sub: Vec::new() };
        let has_seq = kind == "POLYLINE" || (kind == "INSERT" && gi(g, 66) == Some(1));
        if has_seq {
            while *i < p.len() && !is_end(&p[*i]) {
                let (k2, g2) = record(p, i);
                match k2 {
                    "SEQEND" => break,
                    "VERTEX" | "ATTRIB" => raw.sub.push(Raw { kind: k2, g: g2, sub: Vec::new() }),
                    _ => {}
                }
            }
        }
        out.push(raw);
    }
    out
}

struct Block<'a> {
    base: V2,
    ents: Vec<Raw<'a>>,
}

// ---------------------------------------------------------------------------------------- colours

fn hsv(h: f64, s: f64, v: f64) -> [u8; 3] {
    let c = v * s;
    let hp = (h / 60.0) % 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [((r + m) * 255.0).round() as u8, ((g + m) * 255.0).round() as u8, ((b + m) * 255.0).round() as u8]
}

/// AutoCAD Color Index → RGB (7 is drawn white on the dark canvas).
pub fn aci(n: i64) -> [u8; 3] {
    match n {
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        8 => [128, 128, 128],
        9 => [192, 192, 192],
        10..=249 => {
            let k = (n - 10) % 10;
            let v = [1.0, 0.65, 0.5, 0.3, 0.15][(k / 2) as usize];
            hsv(((n - 10) / 10) as f64 * 15.0, if k % 2 == 0 { 1.0 } else { 0.5 }, v)
        }
        250..=255 => {
            let g = [51, 91, 132, 173, 214, 255][(n - 250) as usize];
            [g, g, g]
        }
        _ => [255, 255, 255],
    }
}

// ---------------------------------------------------------------------------------------- text

fn special(out: &mut String, chars: &mut std::iter::Peekable<std::str::Chars>) -> bool {
    // Called after a '%' — handles %%c %%d %%p %%% %%u %%o
    if chars.peek() != Some(&'%') {
        return false;
    }
    let mut look = chars.clone();
    look.next();
    match look.next().map(|c| c.to_ascii_lowercase()) {
        Some('c') => out.push('Ø'),
        Some('d') => out.push('°'),
        Some('p') => out.push('±'),
        Some('%') => out.push('%'),
        Some('u') | Some('o') | Some('k') => {}
        _ => return false,
    }
    chars.next();
    chars.next();
    true
}

fn unicode_escape(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<char> {
    // after "\U": expects "+XXXX"
    let mut look = chars.clone();
    if look.next()? != '+' {
        return None;
    }
    let hex: String = look.by_ref().take(4).collect();
    let c = char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?;
    for _ in 0..5 {
        chars.next();
    }
    Some(c)
}

pub fn clean_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' && special(&mut out, &mut chars) {
            continue;
        }
        if c == '\\' && matches!(chars.peek(), Some('U') | Some('u')) {
            let mut look = chars.clone();
            look.next();
            let mut look2 = look.clone();
            if let Some(u) = unicode_escape(&mut look2) {
                out.push(u);
                chars = look2;
                continue;
            }
        }
        out.push(c);
    }
    out
}

pub fn clean_mtext(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => {}
            '%' if special(&mut out, &mut chars) => {}
            '^' if chars.peek() == Some(&'I') => {
                chars.next();
                out.push(' ');
            }
            '\\' => match chars.next() {
                Some('P') | Some('n') => out.push('\n'),
                Some('~') => out.push(' '),
                Some(c @ ('\\' | '{' | '}')) => out.push(c),
                Some('U') | Some('u') => {
                    if let Some(u) = unicode_escape(&mut chars) {
                        out.push(u);
                    }
                }
                Some('S') => {
                    let mut stack = String::new();
                    for c in chars.by_ref() {
                        if c == ';' {
                            break;
                        }
                        stack.push(if matches!(c, '^' | '#') { '/' } else { c });
                    }
                    out.push_str(stack.trim());
                }
                Some('f' | 'F' | 'H' | 'h' | 'W' | 'w' | 'Q' | 'q' | 'T' | 't' | 'A' | 'a' | 'C' | 'c' | 'p') => {
                    for c in chars.by_ref() {
                        if c == ';' {
                            break;
                        }
                    }
                }
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k' | 'N') => {}
                Some(c) => out.push(c),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------- explode

#[derive(Clone, Copy)]
struct Ctx {
    m: Affine,
    layer: Option<u16>,
    color: Option<[u8; 3]>,
    depth: u32,
}

struct Builder {
    layer_ix: HashMap<String, u16>,
    layers: Vec<Layer>,
    out: Vec<Entity>,
    skipped: HashMap<String, usize>,
}

const MAX_ENTITIES: usize = 4_000_000;

impl Builder {
    fn layer(&mut self, name: &str) -> u16 {
        if let Some(&i) = self.layer_ix.get(name) {
            return i;
        }
        let i = self.layers.len().min(u16::MAX as usize) as u16;
        self.layers.push(Layer { name: name.to_string(), color: [255, 255, 255], visible: true, count: 0 });
        self.layer_ix.insert(name.to_string(), i);
        i
    }

    fn color(&self, g: &[G], layer: u16, ctx: &Ctx) -> [u8; 3] {
        if let Some(tc) = gi(g, 420) {
            return [(tc >> 16 & 255) as u8, (tc >> 8 & 255) as u8, (tc & 255) as u8];
        }
        match gi(g, 62).unwrap_or(256) {
            0 => ctx.color.unwrap_or([255, 255, 255]),
            256 => self.layers[layer as usize].color,
            n => aci(n.abs()),
        }
    }

    fn skip(&mut self, what: &str) {
        *self.skipped.entry(what.to_string()).or_default() += 1;
    }

    fn push(&mut self, prim: Prim, layer: u16, color: [u8; 3], kind: &'static str) {
        if self.out.len() >= MAX_ENTITIES {
            self.skip("(entity limit reached)");
            return;
        }
        let (min, max) = prim.bbox();
        if !min.is_finite() || !max.is_finite() {
            return;
        }
        self.layers[layer as usize].count += 1;
        self.out.push(Entity { prim, layer, color, kind, min, max });
    }

    fn arc(&mut self, m: Affine, c: V2, r: f64, a0: f64, a1: f64, layer: u16, color: [u8; 3], kind: &'static str) {
        if !(r > 0.0) {
            return;
        }
        let (a0, a1) = norm_sweep(a0, a1);
        let prim = match m.similarity() {
            Some((s, rot, mirrored)) => {
                let (b0, b1) = if mirrored { (rot - a1, rot - a0) } else { (a0 + rot, a1 + rot) };
                let full = Prim::is_full(a0, a1);
                let (b0, b1) = if full { (0.0, TAU) } else { norm_sweep(b0, b1) };
                Prim::Arc { c: m.apply(c), r: r * s, a0: b0, a1: b1 }
            }
            None => Prim::Ellipse { c: m.apply(c), u: m.vec(v2(r, 0.0)), v: m.vec(v2(0.0, r)), t0: a0, t1: a1 },
        };
        self.push(prim, layer, color, kind);
    }

    /// One polyline segment with bulge (tan of a quarter of the included angle).
    fn bulge_seg(&mut self, m: Affine, p0: V2, p1: V2, bulge: f64, layer: u16, color: [u8; 3], kind: &'static str) {
        if p0.dist(p1) < 1e-12 {
            return;
        }
        if bulge.abs() < 1e-10 {
            self.push(Prim::Line { a: m.apply(p0), b: m.apply(p1) }, layer, color, kind);
            return;
        }
        let theta = 4.0 * bulge.atan();
        let chord = p1 - p0;
        let d = chord.len();
        let h = (d * 0.5) / (theta * 0.5).tan();
        let c = p0.lerp(p1, 0.5) + chord.perp().norm() * h;
        let r = c.dist(p0);
        let (a0, a1) = if theta > 0.0 {
            let s = (p0 - c).angle();
            (s, s + theta)
        } else {
            let s = (p1 - c).angle();
            (s, s - theta)
        };
        self.arc(m, c, r, a0, a1, layer, color, kind);
    }

    fn poly_segments(&mut self, m: Affine, verts: &[(V2, f64)], closed: bool, layer: u16, color: [u8; 3], kind: &'static str) {
        let n = verts.len();
        if n < 2 {
            if let Some(&(p, _)) = verts.first() {
                self.push(Prim::Point { p: m.apply(p) }, layer, color, kind);
            }
            return;
        }
        let segs = if closed { n } else { n - 1 };
        for i in 0..segs {
            let (p0, b) = verts[i];
            let (p1, _) = verts[(i + 1) % n];
            self.bulge_seg(m, p0, p1, b, layer, color, kind);
        }
    }

    fn text(&mut self, m: Affine, p: V2, h: f64, rot: f64, text: String, hx: f32, vy: f32, layer: u16, color: [u8; 3], kind: &'static str) {
        if text.trim().is_empty() || !(h > 0.0) {
            return;
        }
        let dir = m.vec(V2::polar(rot));
        let t = Text { p: m.apply(p), h: h * m.scale_factor(), rot: dir.angle(), text, hx, vy };
        self.push(Prim::Text(Box::new(t)), layer, color, kind);
    }

    fn emit(&mut self, e: &Raw, ctx: Ctx, blocks: &HashMap<&str, Block>) {
        let g = e.g;
        if ctx.depth == 0 && gi(g, 67) == Some(1) {
            return; // paper space
        }
        if gi(g, 60) == Some(1) {
            return; // invisible
        }
        let layer_name = gs(g, 8).unwrap_or("0");
        let layer = match ctx.layer {
            Some(l) if layer_name == "0" => l,
            _ => self.layer(layer_name),
        };
        let color = self.color(g, layer, &ctx);
        let nz = gf(g, 230).unwrap_or(1.0);
        let m = ctx.m;
        let mo = m.then(ocs(nz));
        match e.kind {
            "LINE" => self.push(Prim::Line { a: m.apply(pt(g, 10)), b: m.apply(pt(g, 11)) }, layer, color, "Line"),
            "POINT" => self.push(Prim::Point { p: m.apply(pt(g, 10)) }, layer, color, "Point"),
            "CIRCLE" => self.arc(mo, pt(g, 10), gf(g, 40).unwrap_or(0.0), 0.0, TAU, layer, color, "Circle"),
            "ARC" => self.arc(
                mo,
                pt(g, 10),
                gf(g, 40).unwrap_or(0.0),
                gf(g, 50).unwrap_or(0.0).to_radians(),
                gf(g, 51).unwrap_or(360.0).to_radians(),
                layer,
                color,
                "Arc",
            ),
            "LWPOLYLINE" => {
                let mut verts: Vec<(V2, f64)> = Vec::new();
                for &(c, v) in g {
                    match c {
                        10 => verts.push((v2(num(v), 0.0), 0.0)),
                        20 => {
                            if let Some(l) = verts.last_mut() {
                                l.0.y = num(v)
                            }
                        }
                        42 => {
                            if let Some(l) = verts.last_mut() {
                                l.1 = num(v)
                            }
                        }
                        _ => {}
                    }
                }
                let closed = gi(g, 70).unwrap_or(0) & 1 == 1;
                self.poly_segments(mo, &verts, closed, layer, color, "Polyline");
            }
            "POLYLINE" => {
                let flags = gi(g, 70).unwrap_or(0);
                if flags & (16 | 64) != 0 {
                    self.skip("POLYLINE mesh / polyface");
                    return;
                }
                let verts: Vec<(V2, f64)> = e
                    .sub
                    .iter()
                    .filter(|v| gi(v.g, 70).unwrap_or(0) & 16 == 0)
                    .map(|v| (pt(v.g, 10), gf(v.g, 42).unwrap_or(0.0)))
                    .collect();
                let mm = if flags & 8 != 0 { m } else { mo };
                self.poly_segments(mm, &verts, flags & 1 == 1, layer, color, "Polyline");
            }
            "SPLINE" => {
                let pts = spline_points(g);
                if pts.len() >= 2 {
                    let closed = gi(g, 70).unwrap_or(0) & 1 == 1 && pts.first() != pts.last();
                    let pts = pts.into_iter().map(|p| m.apply(p)).collect();
                    self.push(Prim::Poly { pts, closed }, layer, color, "Spline");
                }
            }
            "ELLIPSE" => {
                let c = m.apply(pt(g, 10));
                let u0 = pt(g, 11);
                let ratio = gf(g, 40).unwrap_or(1.0);
                let v0 = u0.perp() * (ratio * nz.signum());
                let (u, v) = (m.vec(u0), m.vec(v0));
                let (t0, t1) = norm_sweep(gf(g, 41).unwrap_or(0.0), gf(g, 42).unwrap_or(TAU));
                let (ul, vl) = (u.len(), v.len());
                if ul > 0.0 && (ul - vl).abs() < 1e-9 * ul && u.dot(v).abs() < 1e-9 * ul * vl {
                    // Circular after transform: keep it measurable as a circle/arc.
                    let th = u.angle();
                    let (a0, a1) = if Prim::is_full(t0, t1) {
                        (0.0, TAU)
                    } else if u.cross(v) > 0.0 {
                        norm_sweep(th + t0, th + t1)
                    } else {
                        norm_sweep(th - t1, th - t0)
                    };
                    self.push(Prim::Arc { c, r: ul, a0, a1 }, layer, color, "Ellipse");
                } else {
                    self.push(Prim::Ellipse { c, u, v, t0, t1 }, layer, color, "Ellipse");
                }
            }
            "TEXT" | "ATTRIB" => {
                if e.kind == "ATTRIB" && gi(g, 70).unwrap_or(0) & 1 == 1 {
                    return;
                }
                let h72 = gi(g, 72).unwrap_or(0);
                let v73 = gi(g, if e.kind == "ATTRIB" { 74 } else { 73 }).unwrap_or(0);
                let second = (h72 != 0 || v73 != 0) && h72 != 3 && h72 != 5 && gs(g, 11).is_some();
                let p = if second { pt(g, 11) } else { pt(g, 10) };
                let hx = match h72 {
                    1 | 4 => 0.5,
                    2 => 1.0,
                    _ => 0.0,
                };
                let vy = match (h72, v73) {
                    (4, _) | (_, 2) => 0.5,
                    (_, 3) => 1.0,
                    _ => 0.0,
                };
                let text = clean_text(gs(g, 1).unwrap_or(""));
                let rot = gf(g, 50).unwrap_or(0.0).to_radians();
                self.text(mo, p, gf(g, 40).unwrap_or(1.0), rot, text, hx, vy, layer, color, "Text");
            }
            "MTEXT" => {
                let mut s = String::new();
                for &(c, v) in g {
                    if c == 3 {
                        s.push_str(v);
                    }
                }
                s.push_str(gs(g, 1).unwrap_or(""));
                let rot = if gs(g, 11).is_some() { pt(g, 11).angle() } else { gf(g, 50).unwrap_or(0.0) };
                let a = (gi(g, 71).unwrap_or(1).clamp(1, 9) - 1) as usize;
                let hx = [0.0, 0.5, 1.0][a % 3];
                let vy = [1.0, 0.5, 0.0][a / 3];
                self.text(m, pt(g, 10), gf(g, 40).unwrap_or(1.0), rot, clean_mtext(&s), hx, vy, layer, color, "MText");
            }
            "INSERT" => {
                let name = gs(g, 2).unwrap_or("");
                match blocks.get(name) {
                    Some(block) if ctx.depth < 24 => {
                        let ins = pt(g, 10);
                        let sx = gf(g, 41).unwrap_or(1.0);
                        let sy = gf(g, 42).unwrap_or(1.0);
                        let rot = gf(g, 50).unwrap_or(0.0).to_radians();
                        let cols = gi(g, 70).unwrap_or(1).clamp(1, 10_000);
                        let rows = gi(g, 71).unwrap_or(1).clamp(1, 10_000);
                        let (csp, rsp) = (gf(g, 44).unwrap_or(0.0), gf(g, 45).unwrap_or(0.0));
                        let child = |r: i64, c: i64| Ctx {
                            m: mo
                                .then(Affine::translate(ins))
                                .then(Affine::rotate(rot))
                                .then(Affine::translate(v2(c as f64 * csp, r as f64 * rsp)))
                                .then(Affine::scale(sx, sy))
                                .then(Affine::translate(-block.base)),
                            layer: Some(layer),
                            color: Some(color),
                            depth: ctx.depth + 1,
                        };
                        'grid: for r in 0..rows {
                            for c in 0..cols {
                                if self.out.len() >= MAX_ENTITIES {
                                    break 'grid;
                                }
                                let cc = child(r, c);
                                for be in &block.ents {
                                    self.emit(be, cc, blocks);
                                }
                            }
                        }
                    }
                    Some(_) => self.skip("INSERT (nested too deep)"),
                    None => self.skip("INSERT (missing block)"),
                }
                for a in &e.sub {
                    self.emit(a, ctx, blocks);
                }
            }
            "DIMENSION" => {
                if let Some(block) = gs(g, 2).and_then(|n| blocks.get(n)) {
                    let cc = Ctx { m, layer: Some(layer), color: Some(color), depth: ctx.depth + 1 };
                    for be in &block.ents {
                        self.emit(be, cc, blocks);
                    }
                } else {
                    self.skip("DIMENSION (no block)");
                }
            }
            "SOLID" | "TRACE" | "3DFACE" => {
                let c = [pt(g, 10), pt(g, 11), pt(g, 12), pt(g, 13)];
                let order = if e.kind == "3DFACE" { [0, 1, 2, 3] } else { [0, 1, 3, 2] };
                let mm = if e.kind == "3DFACE" { m } else { mo };
                for k in 0..4 {
                    let (a, b) = (c[order[k]], c[order[(k + 1) % 4]]);
                    if a.dist(b) > 0.0 {
                        self.push(Prim::Line { a: mm.apply(a), b: mm.apply(b) }, layer, color, "Solid");
                    }
                }
            }
            "LEADER" => {
                let mut pts: Vec<V2> = Vec::new();
                for &(c, v) in g {
                    match c {
                        10 => pts.push(v2(num(v), 0.0)),
                        20 => {
                            if let Some(l) = pts.last_mut() {
                                l.y = num(v)
                            }
                        }
                        _ => {}
                    }
                }
                if pts.len() >= 2 {
                    let pts = pts.into_iter().map(|p| m.apply(p)).collect();
                    self.push(Prim::Poly { pts, closed: false }, layer, color, "Leader");
                }
            }
            "ATTDEF" | "VIEWPORT" | "SEQEND" | "VERTEX" => {}
            other => self.skip(other),
        }
    }
}

/// NURBS evaluation (de Boor, homogeneous) or fit/control-point fallback, in drawing coordinates.
fn spline_points(g: &[G]) -> Vec<V2> {
    let degree = gi(g, 71).unwrap_or(3).clamp(1, 11) as usize;
    let mut knots = Vec::new();
    let mut weights = Vec::new();
    let mut ctrl: Vec<V2> = Vec::new();
    let mut fit: Vec<V2> = Vec::new();
    for &(c, v) in g {
        match c {
            40 => knots.push(num(v)),
            41 => weights.push(num(v)),
            10 => ctrl.push(v2(num(v), 0.0)),
            20 => {
                if let Some(l) = ctrl.last_mut() {
                    l.y = num(v)
                }
            }
            11 => fit.push(v2(num(v), 0.0)),
            21 => {
                if let Some(l) = fit.last_mut() {
                    l.y = num(v)
                }
            }
            _ => {}
        }
    }
    let n = ctrl.len();
    if n > degree && knots.len() == n + degree + 1 {
        let w: Vec<f64> = if weights.len() == n { weights } else { vec![1.0; n] };
        let (t_start, t_end) = (knots[degree], knots[n]);
        if t_end > t_start {
            let samples = (n * 12).clamp(32, 4000);
            let mut out = Vec::with_capacity(samples + 1);
            for s in 0..=samples {
                let t = t_start + (t_end - t_start) * s as f64 / samples as f64;
                let mut k = degree;
                while k < n - 1 && knots[k + 1] <= t {
                    k += 1;
                }
                let mut d: Vec<(f64, f64, f64)> = (0..=degree)
                    .map(|j| {
                        let i = j + k - degree;
                        (ctrl[i].x * w[i], ctrl[i].y * w[i], w[i])
                    })
                    .collect();
                for r in 1..=degree {
                    for j in (r..=degree).rev() {
                        let lo = knots[j + k - degree];
                        let hi = knots[j + 1 + k - r];
                        let a = if hi - lo != 0.0 { (t - lo) / (hi - lo) } else { 0.0 };
                        d[j] = (
                            (1.0 - a) * d[j - 1].0 + a * d[j].0,
                            (1.0 - a) * d[j - 1].1 + a * d[j].1,
                            (1.0 - a) * d[j - 1].2 + a * d[j].2,
                        );
                    }
                }
                let (x, y, ww) = d[degree];
                if ww != 0.0 {
                    out.push(v2(x / ww, y / ww));
                }
            }
            return out;
        }
    }
    if fit.len() >= 2 { fit } else { ctrl }
}

// ---------------------------------------------------------------------------------------- parse

pub fn parse(bytes: &[u8]) -> Result<Drawing, String> {
    let text = decode(bytes)?;
    let p = tokenize(&text)?;
    let n = p.len();
    let mut b = Builder { layer_ix: HashMap::new(), layers: Vec::new(), out: Vec::new(), skipped: HashMap::new() };
    b.layer("0");
    let mut blocks: HashMap<&str, Block> = HashMap::new();
    let mut model: Vec<Raw> = Vec::new();
    let mut insunits = 0;
    let mut metric = None;
    let mut version = String::new();
    let mut saw_section = false;
    let mut i = 0;
    while i < n {
        if !(p[i] == (0, "SECTION") && i + 1 < n && p[i + 1].0 == 2) {
            i += 1;
            continue;
        }
        saw_section = true;
        let name = p[i + 1].1;
        i += 2;
        match name {
            "HEADER" => {
                while i < n && !is_end(&p[i]) {
                    if p[i].0 == 9 {
                        let var = p[i].1;
                        let v = p.get(i + 1).map(|x| x.1).unwrap_or("");
                        match var {
                            "$INSUNITS" => insunits = v.trim().parse().unwrap_or(0),
                            "$MEASUREMENT" => metric = Some(v.trim() == "1"),
                            "$ACADVER" => version = v.to_string(),
                            _ => {}
                        }
                    }
                    i += 1;
                }
            }
            "TABLES" => {
                while i < n && !(p[i] == (0, "ENDSEC") || p[i] == (0, "EOF")) {
                    if p[i] == (0, "LAYER") {
                        let (_, g) = record(&p, &mut i);
                        let lname = gs(g, 2).unwrap_or("0");
                        let ix = b.layer(lname) as usize;
                        let c = gi(g, 62).unwrap_or(7);
                        let layer = &mut b.layers[ix];
                        layer.color = match gi(g, 420) {
                            Some(tc) => [(tc >> 16 & 255) as u8, (tc >> 8 & 255) as u8, (tc & 255) as u8],
                            None => aci(c.abs()),
                        };
                        layer.visible = c >= 0 && gi(g, 70).unwrap_or(0) & 1 == 0;
                    } else {
                        i += 1;
                    }
                }
            }
            "BLOCKS" => {
                while i < n && !(p[i] == (0, "ENDSEC") || p[i] == (0, "EOF")) {
                    if p[i] == (0, "BLOCK") {
                        let (_, g) = record(&p, &mut i);
                        let bname = gs(g, 2).unwrap_or("");
                        let base = pt(g, 10);
                        let ents = read_entities(&p, &mut i);
                        if i < n && p[i] == (0, "ENDBLK") {
                            record(&p, &mut i);
                        }
                        blocks.insert(bname, Block { base, ents });
                    } else {
                        i += 1;
                    }
                }
            }
            "ENTITIES" => model.extend(read_entities(&p, &mut i)),
            _ => {
                while i < n && !is_end(&p[i]) {
                    i += 1;
                }
            }
        }
    }
    if !saw_section {
        return Err("No DXF sections found — this does not look like a DXF file.".into());
    }
    let root = Ctx { m: Affine::IDENTITY, layer: None, color: None, depth: 0 };
    for e in &model {
        b.emit(e, root, &blocks);
    }
    let mut min = v2(f64::INFINITY, f64::INFINITY);
    let mut max = v2(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for e in &b.out {
        min = min.min(e.min);
        max = max.max(e.max);
    }
    let mut skipped: Vec<(String, usize)> = b.skipped.into_iter().collect();
    skipped.sort_by(|a, b| b.1.cmp(&a.1));
    Ok(Drawing { entities: b.out, layers: b.layers, insunits, metric, version, min, max, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dxf(entities: &str) -> String {
        format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")
    }

    #[test]
    fn line_circle_and_units() {
        let d = parse(dxf("0\nLINE\n8\nA\n10\n0\n20\n0\n11\n10\n21\n0\n0\nCIRCLE\n8\nA\n10\n5\n20\n5\n40\n2.5\n").as_bytes()).unwrap();
        assert_eq!(d.insunits, 4);
        assert_eq!(d.entities.len(), 2);
        match d.entities[1].prim {
            Prim::Arc { c, r, a0, a1 } => {
                assert_eq!(c, v2(5.0, 5.0));
                assert_eq!(r, 2.5);
                assert!(Prim::is_full(a0, a1));
            }
            _ => panic!(),
        }
        assert!((d.max.x - 10.0).abs() < 1e-12 && (d.max.y - 7.5).abs() < 1e-12);
    }

    #[test]
    fn lwpolyline_bulge_makes_semicircle() {
        let d = parse(dxf("0\nLWPOLYLINE\n8\n0\n90\n2\n70\n0\n10\n0\n20\n0\n42\n1\n10\n10\n20\n0\n").as_bytes()).unwrap();
        match d.entities[0].prim {
            Prim::Arc { c, r, a0, a1 } => {
                assert!((c - v2(5.0, 0.0)).len() < 1e-9);
                assert!((r - 5.0).abs() < 1e-9);
                assert!(((a1 - a0) - std::f64::consts::PI).abs() < 1e-9);
                // ccw from (0,0) → angle π, sweeping to 2π (through the bottom)
                assert!((a0 - std::f64::consts::PI).abs() < 1e-9);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn mirrored_insert_keeps_circles() {
        let s = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n0\nARC\n8\n0\n10\n0\n20\n0\n40\n1\n50\n0\n51\n90\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\nL\n2\nB\n10\n10\n20\n0\n41\n-2\n42\n2\n0\nENDSEC\n0\nEOF\n";
        let d = parse(s.as_bytes()).unwrap();
        match d.entities[0].prim {
            Prim::Arc { c, r, a0, a1 } => {
                assert_eq!(c, v2(10.0, 0.0));
                assert!((r - 2.0).abs() < 1e-12);
                // Quarter arc 0..90° mirrored in X → 90..180°
                assert!((a0 - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
                assert!((a1 - std::f64::consts::PI).abs() < 1e-9);
            }
            ref p => panic!("{p:?}"),
        }
        assert_eq!(d.layers[d.entities[0].layer as usize].name, "L");
    }

    #[test]
    fn mtext_cleanup() {
        assert_eq!(clean_mtext("{\\fArial|b0;Hello}\\PWorld \\S1^2; %%c5"), "Hello\nWorld 1/2 Ø5");
        assert_eq!(clean_text("%%d45 \\U+00B1"), "°45 ±");
    }

    #[test]
    fn rejects_non_dxf() {
        assert!(parse(b"hello world\nthis is text\n").is_err());
    }
}
