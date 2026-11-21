//! Procedural "file format" icon: a document page with a folded corner, a small CAD sketch and a
//! coloured band carrying the format letters (DXF / DWG). Used by build.rs to produce the .ico files
//! embedded in the exe, and the RGBA window icon. Pure Rust, no font or image dependencies.

type P = (f32, f32);

#[derive(Clone, Copy)]
pub enum Label {
    Dxf,
    Dwg,
}

enum Shape {
    Poly(Vec<P>),
    /// Polyline strokes (round caps/joins) with a half-thickness.
    Stroke(Vec<Vec<P>>, f32),
    RoundRect { x0: f32, y0: f32, x1: f32, y1: f32, r: f32 },
}

struct Layer {
    shape: Shape,
    rgba: [f32; 4],
}

fn hex(c: u32) -> [f32; 4] {
    [
        ((c >> 16) & 255) as f32 / 255.0,
        ((c >> 8) & 255) as f32 / 255.0,
        (c & 255) as f32 / 255.0,
        1.0,
    ]
}

fn arc(cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32, n: usize) -> Vec<P> {
    (0..=n)
        .map(|i| {
            let t = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
            (cx + rx * t.cos(), cy - ry * t.sin())
        })
        .collect()
}

/// Letter strokes inside a box (x0, top, w, h).
fn letter(ch: char, x0: f32, top: f32, w: f32, h: f32, t: f32) -> Vec<Vec<P>> {
    let (l, r, tp, bt) = (x0 + t, x0 + w - t, top + t, top + h - t);
    let my = (tp + bt) * 0.5;
    match ch {
        'D' => {
            let rx = (r - l) * 0.5;
            let ry = (bt - tp) * 0.5;
            let mut bowl = vec![(l, tp), (l + rx * 0.6, tp)];
            bowl.extend(arc(l + rx * 0.6, my, r - (l + rx * 0.6), ry, 90.0, -90.0, 18));
            bowl.push((l, bt));
            bowl.push((l, tp));
            vec![bowl]
        }
        'X' => vec![vec![(l, tp), (r, bt)], vec![(r, tp), (l, bt)]],
        'F' => vec![
            vec![(r, tp), (l, tp), (l, bt)],
            vec![(l, my), (l + (r - l) * 0.78, my)],
        ],
        'W' => vec![vec![
            (l - t * 0.3, tp),
            (l + (r - l) * 0.24, bt),
            (l + (r - l) * 0.5, tp + (bt - tp) * 0.32),
            (l + (r - l) * 0.76, bt),
            (r + t * 0.3, tp),
        ]],
        'G' => {
            let cx = (l + r) * 0.5;
            let mut g = arc(cx, my, (r - l) * 0.5, (bt - tp) * 0.5, 40.0, 360.0, 28);
            g.push((cx + (r - l) * 0.08, my));
            vec![g]
        }
        _ => vec![],
    }
}

fn layers(label: Label) -> Vec<Layer> {
    let page = vec![
        (52.0, 14.0),
        (168.0, 14.0),
        (212.0, 58.0),
        (212.0, 242.0),
        (52.0, 242.0),
    ];
    let mut outline = page.clone();
    outline.push(page[0]);
    let band = match label {
        Label::Dxf => hex(0x0696D7),
        Label::Dwg => hex(0xD9531E),
    };
    let letters: [char; 3] = match label {
        Label::Dxf => ['D', 'X', 'F'],
        Label::Dwg => ['D', 'W', 'G'],
    };
    let (lw, gap, lh, top) = (52.0, 12.0, 56.0, 158.0);
    let x_start = 128.0 - (3.0 * lw + 2.0 * gap) * 0.5;
    let mut strokes = Vec::new();
    for (i, ch) in letters.iter().enumerate() {
        strokes.extend(letter(*ch, x_start + i as f32 * (lw + gap), top, lw, lh, 9.0));
    }
    vec![
        Layer { shape: Shape::Poly(page), rgba: hex(0xF5F7FA) },
        Layer { shape: Shape::Stroke(vec![outline], 4.0), rgba: hex(0x7D8A97) },
        Layer {
            shape: Shape::Poly(vec![(168.0, 14.0), (168.0, 58.0), (212.0, 58.0)]),
            rgba: hex(0xC8D1DA),
        },
        Layer {
            shape: Shape::Stroke(vec![vec![(168.0, 14.0), (168.0, 58.0), (212.0, 58.0)]], 4.0),
            rgba: hex(0x7D8A97),
        },
        // Little CAD sketch: a hole with centre mark and a dimension line.
        Layer {
            shape: Shape::Stroke(vec![arc(112.0, 88.0, 30.0, 30.0, 0.0, 360.0, 40)], 5.0),
            rgba: hex(0x2B3640),
        },
        Layer {
            shape: Shape::Stroke(
                vec![
                    vec![(100.0, 88.0), (124.0, 88.0)],
                    vec![(112.0, 76.0), (112.0, 100.0)],
                    vec![(76.0, 130.0), (186.0, 130.0)],
                    vec![(76.0, 122.0), (76.0, 138.0)],
                    vec![(186.0, 122.0), (186.0, 138.0)],
                    vec![(160.0, 50.0), (160.0, 108.0)],
                ],
                3.0,
            ),
            rgba: hex(0x4A5866),
        },
        Layer {
            shape: Shape::RoundRect { x0: 18.0, y0: 146.0, x1: 238.0, y1: 226.0, r: 12.0 },
            rgba: band,
        },
        Layer { shape: Shape::Stroke(strokes, 7.5), rgba: hex(0xFFFFFF) },
    ]
}

fn inside_poly(poly: &[P], p: P) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > p.1) != (yj > p.1) && p.0 < (xj - xi) * (p.1 - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn seg_dist2(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qy) = (a.0 + dx * t - p.0, a.1 + dy * t - p.1);
    qx * qx + qy * qy
}

fn covers(shape: &Shape, p: P) -> bool {
    match shape {
        Shape::Poly(poly) => inside_poly(poly, p),
        Shape::Stroke(lines, hw) => lines.iter().any(|l| {
            l.windows(2).any(|w| seg_dist2(p, w[0], w[1]) <= hw * hw)
        }),
        Shape::RoundRect { x0, y0, x1, y1, r } => {
            let cx = p.0.clamp(x0 + r, x1 - r);
            let cy = p.1.clamp(y0 + r, y1 - r);
            let (dx, dy) = (p.0 - cx, p.1 - cy);
            p.0 >= *x0 && p.0 <= *x1 && p.1 >= *y0 && p.1 <= *y1 && dx * dx + dy * dy <= r * r
        }
    }
}

/// Straight (non-premultiplied) RGBA pixels, `size`×`size`.
pub fn render(label: Label, size: u32) -> Vec<u8> {
    let layers = layers(label);
    let ss = if size <= 64 { 6 } else { 4 };
    let scale = 256.0 / size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4]; // premultiplied
            for sy in 0..ss {
                for sx in 0..ss {
                    let p = (
                        (x as f32 + (sx as f32 + 0.5) / ss as f32) * scale,
                        (y as f32 + (sy as f32 + 0.5) / ss as f32) * scale,
                    );
                    let mut c = [0f32; 4];
                    for layer in &layers {
                        if covers(&layer.shape, p) {
                            let a = layer.rgba[3];
                            for k in 0..3 {
                                c[k] = layer.rgba[k] * a + c[k] * (1.0 - a);
                            }
                            c[3] = a + c[3] * (1.0 - a);
                        }
                    }
                    for k in 0..4 {
                        acc[k] += c[k];
                    }
                }
            }
            let n = (ss * ss) as f32;
            let a = acc[3] / n;
            let i = ((y * size + x) * 4) as usize;
            for k in 0..3 {
                out[i + k] = if a > 0.0 {
                    ((acc[k] / n / a) * 255.0).round().clamp(0.0, 255.0) as u8
                } else {
                    0
                };
            }
            out[i + 3] = (a * 255.0).round() as u8;
        }
    }
    out
}

/// Builds a multi-resolution .ico. `png256` is an already-encoded PNG for the 256px entry; the
/// smaller sizes are stored as 32-bit DIBs, which every Windows version renders crisply.
pub fn ico(label: Label, png256: &[u8]) -> Vec<u8> {
    let sizes = [16u32, 20, 24, 32, 40, 48, 64];
    let mut images: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .map(|&s| {
            let rgba = render(label, s);
            let mut d = Vec::new();
            let mask_row = (s.div_ceil(32) * 4) as usize;
            let len = 40 + s * s * 4 + mask_row as u32 * s;
            for v in [40u32, s, s * 2] {
                d.extend_from_slice(&v.to_le_bytes());
            }
            d.extend_from_slice(&1u16.to_le_bytes());
            d.extend_from_slice(&32u16.to_le_bytes());
            for v in [0u32, len - 40, 0, 0, 0, 0] {
                d.extend_from_slice(&v.to_le_bytes());
            }
            for y in (0..s).rev() {
                for x in 0..s {
                    let i = ((y * s + x) * 4) as usize;
                    d.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
                }
            }
            d.extend(std::iter::repeat_n(0u8, mask_row * s as usize));
            (s, d)
        })
        .collect();
    images.push((256, png256.to_vec()));
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (s, data) in &images {
        let dim = if *s >= 256 { 0 } else { *s as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        out.extend_from_slice(data);
    }
    out
}
