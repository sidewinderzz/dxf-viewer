//! Part previews for the Search tab: DXF files are parsed and rasterised on worker threads (a
//! small anti-aliased line renderer, no GPU needed); DWG files use the preview image AutoCAD stores
//! inside them. Results are cached as PNGs keyed by path + size + date, so a preview is only
//! ever drawn once per file version.

use crate::dxf::{self, Drawing, Prim};
use crate::geom::V2;
use eframe::egui;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};

/// Bump when the look of previews changes so old cached PNGs are redrawn.
const STYLE: u32 = 3;
pub const SMALL: u32 = 96;
pub const LARGE: u32 = 320;
const BG: [f32; 3] = [0x07 as f32 / 255.0, 0x09 as f32 / 255.0, 0x0D as f32 / 255.0];
/// Files bigger than this are not previewed (parsing would take too long for a thumbnail).
const MAX_BYTES: u64 = 150 * 1024 * 1024;

pub struct Rgba {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

// ------------------------------------------------------------------------------------- raster

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 3]>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Canvas { w, h, px: vec![BG; w * h] }
    }

    /// Black canvas for line coverage (see `into_mono`).
    fn blank(w: usize, h: usize) -> Self {
        Canvas { w, h, px: vec![[0.0; 3]; w * h] }
    }

    fn plot(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h || a <= 0.0 {
            return;
        }
        let p = &mut self.px[y as usize * self.w + x as usize];
        for k in 0..3 {
            p[k] += (c[k] - p[k]) * a;
        }
    }

    /// Anti-aliased segment of width `w` pixels: exact distance-to-segment coverage over a band
    /// around the line, walking along its major axis.
    fn seg(&mut self, a: (f32, f32), b: (f32, f32), c: [f32; 3], w: f32) {
        let h = w * 0.5;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let len = len2.sqrt();
        let lim = (self.w.max(self.h) as f32) * 4.0;
        if !(a.0.abs() < lim && a.1.abs() < lim && b.0.abs() < lim && b.1.abs() < lim) {
            return;
        }
        let cover = |px: f32, py: f32| -> f32 {
            let t = if len2 > 1e-9 { (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let (qx, qy) = (a.0 + dx * t - px, a.1 + dy * t - py);
            (h + 0.5 - (qx * qx + qy * qy).sqrt()).clamp(0.0, 1.0)
        };
        let xmajor = dx.abs() >= dy.abs();
        let (along, across) = if len > 1e-6 { (if xmajor { dx.abs() } else { dy.abs() } / len, 0.0) } else { (1.0, 0.0) };
        let _ = across;
        let span = (h + 1.0) / along.max(0.3) + 1.0;
        if xmajor {
            let (x0, x1) = (a.0.min(b.0) - h - 1.0, a.0.max(b.0) + h + 1.0);
            for xi in x0.floor() as i32..=x1.ceil() as i32 {
                let cx = xi as f32 + 0.5;
                let t = if dx.abs() > 1e-6 { ((cx - a.0) / dx).clamp(0.0, 1.0) } else { 0.5 };
                let cy = a.1 + dy * t;
                for yi in (cy - span).floor() as i32..=(cy + span).ceil() as i32 {
                    self.plot(xi, yi, c, cover(cx, yi as f32 + 0.5));
                }
            }
        } else {
            let (y0, y1) = (a.1.min(b.1) - h - 1.0, a.1.max(b.1) + h + 1.0);
            for yi in y0.floor() as i32..=y1.ceil() as i32 {
                let cy = yi as f32 + 0.5;
                let t = if dy.abs() > 1e-6 { ((cy - a.1) / dy).clamp(0.0, 1.0) } else { 0.5 };
                let cx = a.0 + dx * t;
                for xi in (cx - span).floor() as i32..=(cx + span).ceil() as i32 {
                    self.plot(xi, yi, c, cover(xi as f32 + 0.5, cy));
                }
            }
        }
    }

    fn into_rgba(self) -> Rgba {
        let px = self
            .px
            .iter()
            .flat_map(|p| [(p[0] * 255.0).round() as u8, (p[1] * 255.0).round() as u8, (p[2] * 255.0).round() as u8, 255])
            .collect();
        Rgba { w: self.w as u32, h: self.h as u32, px }
    }

    /// White lines on a transparent tile, so the viewer can tint them with the theme's ink.
    fn into_mono(self) -> Rgba {
        let px = self.px.iter().flat_map(|p| [255, 255, 255, (p[0] * 255.0).round() as u8]).collect();
        Rgba { w: self.w as u32, h: self.h as u32, px }
    }
}

/// True for a line-coverage preview (tinted at draw time); DWG bitmaps are opaque.
pub fn is_mono(img: &Rgba) -> bool {
    img.px.chunks(4).any(|p| p[3] < 255)
}

#[allow(dead_code)]
fn entity_color(c: [u8; 3]) -> [f32; 3] {
    let mut f = [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0];
    let luma = 0.3 * f[0] + 0.59 * f[1] + 0.11 * f[2];
    if luma < 0.35 {
        // Dark colours (e.g. black on a white-background drawing) would vanish on the dark tile.
        let k = 0.35 / luma.max(0.01);
        if luma < 0.05 {
            f = [0.85, 0.87, 0.9];
        } else {
            f = f.map(|v| (v * k).min(1.0));
        }
    }
    f
}

/// Draws the whole drawing fitted into a `size`×`size` tile: white lines on transparent, so any
/// theme can show it in its own ink colour.
pub fn render(d: &Drawing, size: u32) -> Option<Rgba> {
    let (min, max) = bounds(d)?;
    let s = size as f64;
    let pad = s * 0.07;
    let ext = V2 { x: (max.x - min.x).max(1e-9), y: (max.y - min.y).max(1e-9) };
    let scale = ((s - 2.0 * pad) / ext.x).min((s - 2.0 * pad) / ext.y);
    let (ox, oy) = (s * 0.5 - (min.x + max.x) * 0.5 * scale, s * 0.5 + (min.y + max.y) * 0.5 * scale);
    let xf = |p: V2| ((ox + p.x * scale) as f32, (oy - p.y * scale) as f32);
    let width = if size <= SMALL { 1.0 } else { 1.35 };
    let mut cv = Canvas::blank(size as usize, size as usize);
    for e in &d.entities {
        if d.layers.get(e.layer as usize).is_some_and(|l| !l.visible) {
            continue;
        }
        let c = [1.0f32; 3];
        match &e.prim {
            Prim::Line { a, b } => cv.seg(xf(*a), xf(*b), c, width),
            Prim::Arc { c: ctr, r, a0, a1 } => {
                let rp = r * scale;
                let n = (((a1 - a0).abs() * rp.max(0.5).sqrt() * 1.6).ceil() as usize).clamp(2, 720);
                let mut prev = xf(*ctr + V2::polar(*a0) * *r);
                for i in 1..=n {
                    let p = xf(*ctr + V2::polar(a0 + (a1 - a0) * i as f64 / n as f64) * *r);
                    cv.seg(prev, p, c, width);
                    prev = p;
                }
            }
            Prim::Ellipse { c: ctr, u, v, t0, t1 } => {
                let rp = u.len().max(v.len()) * scale;
                let n = (((t1 - t0).abs() * rp.max(0.5).sqrt() * 1.6).ceil() as usize).clamp(2, 720);
                let mut prev = xf(Prim::ellipse_at(*ctr, *u, *v, *t0));
                for i in 1..=n {
                    let p = xf(Prim::ellipse_at(*ctr, *u, *v, t0 + (t1 - t0) * i as f64 / n as f64));
                    cv.seg(prev, p, c, width);
                    prev = p;
                }
            }
            Prim::Poly { pts, closed } => {
                for w in pts.windows(2) {
                    cv.seg(xf(w[0]), xf(w[1]), c, width);
                }
                if *closed && pts.len() > 2 {
                    cv.seg(xf(pts[pts.len() - 1]), xf(pts[0]), c, width);
                }
            }
            Prim::Point { .. } | Prim::Text(_) => {}
        }
    }
    Some(cv.into_mono())
}

/// Extent of the geometry, ignoring text and points (stray labels far from the part would
/// otherwise shrink it to a dot).
fn bounds(d: &Drawing) -> Option<(V2, V2)> {
    let mut min = V2 { x: f64::MAX, y: f64::MAX };
    let mut max = V2 { x: f64::MIN, y: f64::MIN };
    for e in &d.entities {
        if matches!(e.prim, Prim::Text(_) | Prim::Point { .. }) || d.layers.get(e.layer as usize).is_some_and(|l| !l.visible) {
            continue;
        }
        min = min.min(e.min);
        max = max.max(e.max);
    }
    if min.x > max.x {
        if d.min.x <= d.max.x && d.max.x.is_finite() {
            return Some((d.min, d.max));
        }
        return None;
    }
    Some((min, max))
}

// ------------------------------------------------------------------------------------- DWG preview

/// The preview AutoCAD embeds in a DWG (R13 and later): a BMP (DIB) or, from 2013, a PNG.
pub fn dwg_preview(b: &[u8]) -> Option<Rgba> {
    const SENTINEL: [u8; 16] = [0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B];
    let rd32 = |o: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) };
    let at = rd32(0x0D)? as usize;
    if b.get(at..at + 16)? != SENTINEL {
        return None;
    }
    let count = *b.get(at + 20)? as usize;
    let mut bmp = None;
    let mut png = None;
    for i in 0..count.min(8) {
        let o = at + 21 + i * 9;
        let code = *b.get(o)?;
        let (start, size) = (rd32(o + 1)? as usize, rd32(o + 5)? as usize);
        let data = b.get(start..start.checked_add(size)?)?;
        match code {
            2 => bmp = Some(data),
            6 => png = Some(data),
            _ => {}
        }
    }
    if let Some(p) = png
        && let Some(img) = decode_png(p)
    {
        return Some(img);
    }
    decode_dib(bmp?)
}

fn decode_png(data: &[u8]) -> Option<Rgba> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(data));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    let px = match info.color_type {
        png::ColorType::Rgba => buf[..(w * h * 4) as usize].to_vec(),
        png::ColorType::Rgb => buf[..(w * h * 3) as usize].chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::Grayscale => buf[..(w * h) as usize].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf[..(w * h * 2) as usize].chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        _ => return None,
    };
    Some(Rgba { w, h, px })
}

/// BITMAPINFOHEADER + palette + pixels (8 or 24 bit, uncompressed), as stored in DWG files.
fn decode_dib(b: &[u8]) -> Option<Rgba> {
    let rd32 = |o: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) };
    let rd16 = |o: usize| -> Option<u16> { Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?)) };
    let hsize = rd32(0)? as usize;
    let w = rd32(4)? as i32;
    let h = rd32(8)? as i32;
    let bpp = rd16(14)?;
    let comp = rd32(16)?;
    if w <= 0 || h == 0 || w > 4096 || h.abs() > 4096 || comp != 0 {
        return None;
    }
    let colors = match rd32(32)? {
        0 if bpp <= 8 => 1usize << bpp,
        n => n as usize,
    };
    let pal_at = hsize;
    let data_at = pal_at + if bpp <= 8 { colors * 4 } else { 0 };
    let stride = ((w as usize * bpp as usize + 31) / 32) * 4;
    let (w_u, h_u) = (w as usize, h.unsigned_abs() as usize);
    let mut px = vec![0u8; w_u * h_u * 4];
    for y in 0..h_u {
        let src_row = if h > 0 { h_u - 1 - y } else { y };
        let row = b.get(data_at + src_row * stride..data_at + src_row * stride + stride)?;
        for x in 0..w_u {
            let (r, g, bl) = match bpp {
                8 => {
                    let i = row[x] as usize;
                    let p = b.get(pal_at + i * 4..pal_at + i * 4 + 4)?;
                    (p[2], p[1], p[0])
                }
                4 => {
                    let i = ((row[x / 2] >> if x % 2 == 0 { 4 } else { 0 }) & 0xF) as usize;
                    let p = b.get(pal_at + i * 4..pal_at + i * 4 + 4)?;
                    (p[2], p[1], p[0])
                }
                24 => (row[x * 3 + 2], row[x * 3 + 1], row[x * 3]),
                32 => (row[x * 4 + 2], row[x * 4 + 1], row[x * 4]),
                _ => return None,
            };
            px[(y * w_u + x) * 4..(y * w_u + x) * 4 + 4].copy_from_slice(&[r, g, bl, 255]);
        }
    }
    Some(Rgba { w: w as u32, h: h_u as u32, px })
}

/// Fits an image into a square tile on the preview background (bilinear).
fn fit_square(img: &Rgba, size: u32) -> Rgba {
    let s = size as usize;
    let mut out = Canvas::new(s, s);
    let k = (s as f32 * 0.94 / img.w as f32).min(s as f32 * 0.94 / img.h as f32);
    let (dw, dh) = (img.w as f32 * k, img.h as f32 * k);
    let (ox, oy) = ((s as f32 - dw) * 0.5, (s as f32 - dh) * 0.5);
    let get = |x: i32, y: i32| -> [f32; 4] {
        let x = x.clamp(0, img.w as i32 - 1) as usize;
        let y = y.clamp(0, img.h as i32 - 1) as usize;
        let p = &img.px[(y * img.w as usize + x) * 4..][..4];
        [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
    };
    for y in 0..s {
        for x in 0..s {
            let (fx, fy) = ((x as f32 + 0.5 - ox) / k - 0.5, (y as f32 + 0.5 - oy) / k - 0.5);
            if fx < -0.5 || fy < -0.5 || fx > img.w as f32 - 0.5 || fy > img.h as f32 - 0.5 {
                continue;
            }
            let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let mut c = [0.0f32; 4];
            for (dx, dy, wgt) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
                let p = get(x0 + dx, y0 + dy);
                for i in 0..4 {
                    c[i] += p[i] * wgt;
                }
            }
            out.plot(x as i32, y as i32, [c[0], c[1], c[2]], c[3]);
        }
    }
    out.into_rgba()
}

// ------------------------------------------------------------------------------------- cache + workers

pub fn cache_dir() -> PathBuf {
    crate::paths::data_dir().join("thumbs")
}

fn cache_key(path: &str, size: u64, mtime: i64) -> String {
    let mut h = Sha256::new();
    h.update(path.to_lowercase().as_bytes());
    h.update(size.to_le_bytes());
    h.update(mtime.to_le_bytes());
    h.update(STYLE.to_le_bytes());
    h.finalize()[..12].iter().map(|b| format!("{b:02x}")).collect()
}

/// Deletes cached previews of files that are no longer in the index (after a day, so files on a
/// briefly disconnected drive keep theirs).
pub fn prune(entries: &[(String, u64, i64)]) {
    let keep: HashSet<String> = entries.iter().map(|(p, s, m)| cache_key(p, *s, *m)).collect();
    let Ok(rd) = std::fs::read_dir(cache_dir()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let key = name.split(['-', '.']).next().unwrap_or("");
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 86_400);
        if !keep.contains(key) && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn write_png(path: &Path, img: &Rgba) {
    let Ok(f) = std::fs::File::create(path) else { return };
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), img.w, img.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let _ = enc.write_header().and_then(|mut w| w.write_image_data(&img.px));
}

/// Produces (from cache or by drawing) the preview of one file. `Err` is a short reason.
pub fn make(path: &str, size: u64, mtime: i64, large: bool) -> Result<Rgba, String> {
    let dir = cache_dir();
    let key = cache_key(path, size, mtime);
    let file = dir.join(format!("{key}-{}.png", if large { 'l' } else { 's' }));
    if let Ok(b) = std::fs::read(&file)
        && let Some(img) = decode_png(&b)
    {
        return Ok(img);
    }
    let err_file = dir.join(format!("{key}.err"));
    if let Ok(msg) = std::fs::read_to_string(&err_file) {
        return Err(msg);
    }
    let result = draw_both(path, size);
    let _ = std::fs::create_dir_all(&dir);
    match result {
        Ok((s, l)) => {
            write_png(&dir.join(format!("{key}-s.png")), &s);
            write_png(&dir.join(format!("{key}-l.png")), &l);
            Ok(if large { l } else { s })
        }
        Err(e) => {
            // Remember failures for files that will never preview (not for read errors, which
            // may be a cloud file that is offline right now).
            if !e.starts_with("Can't read") {
                let _ = std::fs::write(&err_file, &e);
            }
            Err(e)
        }
    }
}

fn draw_both(path: &str, size: u64) -> Result<(Rgba, Rgba), String> {
    if size > MAX_BYTES {
        return Err("Too large to preview".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Can't read: {e}"))?;
    if bytes.starts_with(b"AC10") || bytes.starts_with(b"AC1.") {
        let img = dwg_preview(&bytes).ok_or("No preview stored in this DWG")?;
        return Ok((fit_square(&img, SMALL), fit_square(&img, LARGE)));
    }
    let d = dxf::parse(&bytes)?;
    let s = render(&d, SMALL).ok_or("Empty drawing")?;
    let l = render(&d, LARGE).ok_or("Empty drawing")?;
    Ok((s, l))
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    large: bool,
}

struct Job {
    key: Key,
    size: u64,
    mtime: i64,
}

enum Slot {
    Waiting(u64),
    Ready(egui::TextureHandle, u64, bool),
    Failed(String),
}

pub enum Thumb<'a> {
    Loading,
    /// The texture, and whether it is a line preview to tint with the theme's ink.
    Ready(&'a egui::TextureHandle, bool),
    Failed(&'a str),
}

/// Preview cache for the UI: textures for what is on screen, a LIFO job queue (the most recently
/// requested, i.e. currently visible, previews are drawn first) and a few worker threads.
pub struct Thumbs {
    queue: Arc<(Mutex<Vec<Job>>, Condvar)>,
    rx: mpsc::Receiver<(Key, Result<Rgba, String>)>,
    slots: HashMap<Key, Slot>,
    frame: u64,
    cap: usize,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        let queue: Arc<(Mutex<Vec<Job>>, Condvar)> = Arc::new((Mutex::new(vec![]), Condvar::new()));
        let (tx, rx) = mpsc::channel();
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).saturating_sub(1).clamp(2, 6);
        for _ in 0..n {
            let (queue, tx, ctx) = (queue.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let job = {
                        let (lock, cv) = &*queue;
                        let mut q = lock.lock().unwrap();
                        loop {
                            if let Some(j) = q.pop() {
                                break j;
                            }
                            q = cv.wait(q).unwrap();
                        }
                    };
                    let r = make(&job.key.path, job.size, job.mtime, job.key.large);
                    if tx.send((job.key, r)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Thumbs { queue, rx, slots: HashMap::new(), frame: 0, cap: 400 }
    }

    /// Call once per frame before any `get`.
    pub fn begin_frame(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let mut got = false;
        while let Ok((key, r)) = self.rx.try_recv() {
            got = true;
            let slot = match r {
                Ok(img) => {
                    let mono = is_mono(&img);
                    let ci = egui::ColorImage::from_rgba_unmultiplied([img.w as usize, img.h as usize], &img.px);
                    let opts = egui::TextureOptions {
                        magnification: egui::TextureFilter::Linear,
                        minification: egui::TextureFilter::Linear,
                        wrap_mode: egui::TextureWrapMode::ClampToEdge,
                        mipmap_mode: Some(egui::TextureFilter::Linear),
                    };
                    Slot::Ready(ctx.load_texture(format!("thumb:{}", key.path), ci, opts), self.frame, mono)
                }
                Err(e) => Slot::Failed(e),
            };
            self.slots.insert(key, slot);
        }
        // Drop queued work for previews that scrolled out of view a while ago.
        let frame = self.frame;
        let stale: Vec<Key> = {
            let mut q = self.queue.0.lock().unwrap();
            let mut stale = vec![];
            q.retain(|j| {
                let keep = matches!(self.slots.get(&j.key), Some(Slot::Waiting(f)) if frame - f < 30);
                if !keep {
                    stale.push(j.key.clone());
                }
                keep
            });
            stale
        };
        for k in stale {
            self.slots.remove(&k);
        }
        // Keep GPU memory bounded: forget the least recently shown textures.
        let ready = self.slots.values().filter(|s| matches!(s, Slot::Ready(..))).count();
        if got && ready > self.cap {
            let mut ages: Vec<(u64, Key)> = self
                .slots
                .iter()
                .filter_map(|(k, s)| if let Slot::Ready(_, f, _) = s { Some((*f, k.clone())) } else { None })
                .collect();
            ages.sort_by_key(|a| a.0);
            for (_, k) in ages.into_iter().take(ready - self.cap * 3 / 4) {
                self.slots.remove(&k);
            }
        }
    }

    pub fn get(&mut self, path: &str, size: u64, mtime: i64, large: bool) -> Thumb<'_> {
        let key = Key { path: path.to_string(), large };
        let frame = self.frame;
        match self.slots.get_mut(&key) {
            Some(Slot::Ready(_, f, _)) | Some(Slot::Waiting(f)) => *f = frame,
            Some(Slot::Failed(_)) => {}
            None => {
                self.slots.insert(key.clone(), Slot::Waiting(frame));
                let (lock, cv) = &*self.queue;
                lock.lock().unwrap().push(Job { key: key.clone(), size, mtime });
                cv.notify_one();
            }
        }
        match self.slots.get(&key) {
            Some(Slot::Ready(t, _, m)) => Thumb::Ready(t, *m),
            Some(Slot::Failed(e)) => Thumb::Failed(e),
            _ => Thumb::Loading,
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_sample_plate() {
        let d = dxf::parse(include_bytes!("../../../examples/sample-plate.dxf")).unwrap();
        let img = render(&d, SMALL).unwrap();
        assert_eq!((img.w, img.h), (SMALL, SMALL));
        // Lines were drawn on a transparent tile.
        assert!(is_mono(&img));
        let lit = img.px.chunks(4).filter(|p| p[3] > 100).count();
        assert!(lit > 200, "only {lit} lit pixels");
    }

    #[test]
    fn decodes_8bit_dib() {
        // 2x2, 8 bpp, palette of 2: black and red; bottom-up rows.
        let mut b = vec![];
        b.extend(40u32.to_le_bytes());
        b.extend(2i32.to_le_bytes());
        b.extend(2i32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(8u16.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend([0u8; 12]);
        b.extend(2u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend([0, 0, 0, 0, 0, 0, 255, 0]); // palette BGRA
        b.extend([1, 0, 0, 0, 0, 1, 0, 0]); // bottom row: red, black; top row: black, red
        let img = decode_dib(&b).unwrap();
        assert_eq!(&img.px[0..4], &[0, 0, 0, 255]); // top-left black
        assert_eq!(&img.px[4..8], &[255, 0, 0, 255]); // top-right red
        assert_eq!(&img.px[8..12], &[255, 0, 0, 255]); // bottom-left red
    }
}
