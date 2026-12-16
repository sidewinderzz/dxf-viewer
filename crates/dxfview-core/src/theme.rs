//! Look of the whole app: near-black navy surfaces, one bright blue accent, Inter type, soft
//! corners and hairline borders. Colours are only defined here.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle};
use std::sync::Arc;

// ------------------------------------------------------------------ palette

/// Every colour the views use. The app sets one with `set_palette` (from a theme, or from the
/// host app's own theme when embedded), and the UPPER_CASE functions below read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pal {
    pub dark: bool,
    /// Drawing area, results background, preview tiles.
    pub canvas: Color32,
    /// Top bar and status bar.
    pub panel_dark: Color32,
    /// Side panels, toolbars, dialogs.
    pub panel: Color32,
    /// Cards, tiles and buttons.
    pub surface: Color32,
    /// Hovered cards and buttons.
    pub surface_hi: Color32,
    pub border: Color32,
    pub border_hi: Color32,
    pub text: Color32,
    pub text_soft: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    /// Selection, primary actions and values.
    pub accent: Color32,
    /// Text on a filled accent button.
    pub on_accent: Color32,
    /// Accent for text on panels (readable).
    pub accent_text: Color32,
    /// Selected cards and chips.
    pub select_fill: Color32,
    /// Hovered item in the drawing.
    pub hover: Color32,
    /// Picked items in the drawing.
    pub select: Color32,
    /// Dimension lines and values in the drawing.
    pub dim: Color32,
    pub guide: Color32,
    pub label_bg: Color32,
    pub label_text: Color32,
    /// Default line colour on the canvas and in previews.
    pub ink: Color32,
    pub err: Color32,
    pub warn: Color32,
    /// DWG file marker.
    pub dwg: Color32,
}

/// DXF Viewer's own look: near-black navy, one bright blue accent.
pub const NAVY: Pal = Pal {
    dark: true,
    canvas: Color32::from_rgb(0x07, 0x09, 0x0D),
    panel_dark: Color32::from_rgb(0x0A, 0x0D, 0x13),
    panel: Color32::from_rgb(0x0E, 0x12, 0x1A),
    surface: Color32::from_rgb(0x13, 0x19, 0x24),
    surface_hi: Color32::from_rgb(0x1A, 0x22, 0x30),
    border: Color32::from_rgb(0x1C, 0x24, 0x31),
    border_hi: Color32::from_rgb(0x2A, 0x35, 0x46),
    text: Color32::from_rgb(0xE8, 0xEC, 0xF3),
    text_soft: Color32::from_rgb(0xB4, 0xBD, 0xCB),
    text_dim: Color32::from_rgb(0x84, 0x8F, 0xA2),
    text_faint: Color32::from_rgb(0x56, 0x61, 0x73),
    accent: Color32::from_rgb(0x3D, 0x9D, 0xFF),
    on_accent: Color32::WHITE,
    accent_text: Color32::from_rgb(0x3D, 0x9D, 0xFF),
    select_fill: Color32::from_rgb(0x0F, 0x24, 0x3D),
    hover: Color32::from_rgb(0xFF, 0xC4, 0x3D),
    select: Color32::from_rgb(0x4C, 0xB2, 0xFF),
    dim: Color32::from_rgb(0x7F, 0xD8, 0xFF),
    guide: Color32::from_rgb(0x8A, 0x97, 0xA8),
    label_bg: Color32::from_rgba_premultiplied(0x07, 0x09, 0x0D, 0xEB),
    label_text: Color32::WHITE,
    ink: Color32::from_rgb(0xD9, 0xDE, 0xE6),
    err: Color32::from_rgb(0xFF, 0x6B, 0x6B),
    warn: Color32::from_rgb(0xFF, 0xB0, 0x40),
    dwg: Color32::from_rgb(0xE2, 0x67, 0x2E),
};

impl Pal {
    /// Builds a palette from theme role colours (the role names of the SolidCraft-derived
    /// themes in `assets/themes.json`, also used by Nestor Control). Missing roles keep NAVY's.
    pub fn from_roles(dark: bool, role: impl Fn(&str) -> Option<Color32>) -> Pal {
        let n = NAVY;
        let g = |k: &str, d: Color32| role(k).unwrap_or(d);
        let canvas = g("viewbot", n.canvas);
        let panel = g("panel", n.panel);
        let accent = g("acc", n.accent);
        let ink = readable(g("viewtext", g("ink", n.ink)), &[canvas], 7.0);
        let label_bg = canvas.gamma_multiply(0.92);
        Pal {
            dark,
            canvas,
            panel_dark: g("panelhead", n.panel_dark),
            panel,
            surface: g("control", n.surface),
            surface_hi: g("hover", n.surface_hi),
            border: g("border", n.border),
            border_hi: g("border2", n.border_hi),
            text: g("text", n.text),
            text_soft: g("text2", n.text_soft),
            text_dim: g("dim", n.text_dim),
            text_faint: g("faint", n.text_faint),
            accent,
            on_accent: g("onacc", n.on_accent),
            accent_text: g("acctext", accent),
            select_fill: g("selbg", n.select_fill),
            hover: readable(g("warn", n.hover), &[canvas], 3.0),
            select: readable(accent, &[canvas], 3.0),
            dim: readable(g("info", accent), &[canvas], 4.5),
            guide: readable(g("viewdim", n.guide), &[canvas], 2.5),
            label_bg,
            label_text: readable(ink, &[label_bg], 7.0),
            ink,
            err: g("errtext", n.err),
            warn: g("warntext", n.warn),
            dwg: n.dwg,
        }
    }
}

/// One of the built-in themes (the same 25 as Nestor Control, adapted from SolidCraft).
#[derive(Clone, Debug)]
pub struct ThemeDef {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub pal: Pal,
}

fn hex(s: &str) -> Option<Color32> {
    let s = s.trim_start_matches('#');
    let v = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// "DXF Viewer navy" first, then the 25 themes (Cupertino and Graphite lead them).
pub fn themes() -> &'static [ThemeDef] {
    static T: std::sync::OnceLock<Vec<ThemeDef>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut out = vec![ThemeDef { id: "navy".into(), name: "DXF Viewer navy".into(), dark: true, pal: NAVY }];
        let v: serde_json::Value = serde_json::from_str(include_str!("../assets/themes.json")).unwrap_or_default();
        for t in v.as_array().into_iter().flatten() {
            let s = |k: &str| t.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let dark = t.get("dark").and_then(|x| x.as_bool()).unwrap_or(true);
            let Some(r) = t.get("r").and_then(|x| x.as_object()) else { continue };
            let pal = Pal::from_roles(dark, |k| r.get(k).and_then(|x| x.as_str()).and_then(hex));
            out.push(ThemeDef { id: s("id"), name: s("name"), dark, pal });
        }
        out
    })
}

/// A theme by id (falls back to navy).
pub fn theme_def(id: &str) -> &'static ThemeDef {
    let t = themes();
    t.iter().find(|x| x.id == id).unwrap_or(&t[0])
}

fn lum(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// WCAG contrast ratio between two colours (1 to 21).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Nudges `c` toward black or white until it reaches `need` against every colour in `bgs`.
pub fn readable(c: Color32, bgs: &[Color32], need: f32) -> Color32 {
    let ok = |c: Color32| bgs.iter().all(|b| contrast(c, *b) >= need);
    if ok(c) {
        return c;
    }
    let avg = bgs.iter().map(|b| lum(*b)).sum::<f32>() / bgs.len().max(1) as f32;
    let target = if avg < 0.18 { Color32::WHITE } else { Color32::BLACK };
    for i in 1..=40 {
        let n = mix(c, target, i as f32 / 40.0);
        if ok(n) {
            return n;
        }
    }
    target
}

/// A drawing's own line colour, made visible on the canvas: white lines (AutoCAD colour 7)
/// on a light theme become the theme's ink, other faint colours are darkened or lightened.
pub fn on_canvas(c: Color32) -> Color32 {
    let p = pal();
    if contrast(c, p.canvas) >= 2.2 {
        return c;
    }
    let grey = (c.r() as i32 - c.g() as i32).abs() < 12 && (c.g() as i32 - c.b() as i32).abs() < 12;
    if grey { p.ink } else { readable(c, &[p.canvas], 2.2) }
}

static PAL: std::sync::RwLock<Pal> = std::sync::RwLock::new(NAVY);

/// The colours in use right now.
pub fn pal() -> Pal {
    *PAL.read().unwrap_or_else(|e| e.into_inner())
}

/// Switches every view to `p`. Call `apply` too in an app that uses this crate's widget look.
pub fn set_palette(p: Pal) {
    *PAL.write().unwrap_or_else(|e| e.into_inner()) = p;
}

macro_rules! colours {
    ($($name:ident => $field:ident),* $(,)?) => {
        $(#[allow(non_snake_case)] #[inline] pub fn $name() -> Color32 { pal().$field })*
    };
}
colours! {
    CANVAS => canvas, PANEL_DARK => panel_dark, PANEL => panel, SURFACE => surface,
    SURFACE_HI => surface_hi, BORDER => border, BORDER_HI => border_hi, TEXT => text,
    TEXT_SOFT => text_soft, TEXT_DIM => text_dim, TEXT_FAINT => text_faint, ACCENT => accent,
    ON_ACCENT => on_accent, ACCENT_TEXT => accent_text, SELECT_FILL => select_fill,
    HOVER => hover, SELECT => select, DIM => dim, GUIDE => guide, LABEL_BG => label_bg,
    LABEL_TEXT => label_text, INK => ink, ERR => err, WARN => warn, DWG => dwg,
}

static FONTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Font family for headings, tabs and primary buttons (plain proportional in a host app that
/// did not install DXF Viewer's fonts).
pub fn semibold() -> FontFamily {
    if FONTS.load(std::sync::atomic::Ordering::Relaxed) { FontFamily::Name("semibold".into()) } else { FontFamily::Proportional }
}

/// Fonts, colours, corners and spacing for the whole app (DXF Viewer).
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-Regular.ttf"))));
    fonts.font_data.insert("inter-semibold".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.ttf"))));
    // Inter first; egui's own fonts stay behind it for symbols Inter lacks.
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut semi = vec!["inter-semibold".to_string()];
    semi.extend(fallback);
    fonts.families.insert(FontFamily::Name("semibold".into()), semi);
    ctx.set_fonts(fonts);
    FONTS.store(true, std::sync::atomic::Ordering::Relaxed);
    apply(ctx);
}

/// Widget colours, corners and spacing from the palette in use (DXF Viewer's own window).
pub fn apply(ctx: &egui::Context) {
    let p = pal();
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = PANEL();
    v.window_fill = PANEL();
    v.window_stroke = Stroke::new(1.0, BORDER_HI());
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(if p.dark { 170 } else { 60 }) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if p.dark { 150 } else { 50 }) };
    v.extreme_bg_color = CANVAS();
    v.faint_bg_color = SURFACE();
    v.code_bg_color = SURFACE();
    v.hyperlink_color = ACCENT_TEXT();
    v.selection.bg_fill = ACCENT().gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, ACCENT());
    v.indent_has_left_vline = false;
    let r = CornerRadius::same(7);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = PANEL();
    w.noninteractive.weak_bg_fill = PANEL();
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER());
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SOFT());
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = SURFACE();
    w.inactive.weak_bg_fill = SURFACE();
    w.inactive.bg_stroke = Stroke::new(1.0, BORDER());
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT());
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = SURFACE_HI();
    w.hovered.weak_bg_fill = SURFACE_HI();
    w.hovered.bg_stroke = Stroke::new(1.0, BORDER_HI());
    w.hovered.fg_stroke = Stroke::new(1.0, TEXT());
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = SELECT_FILL();
    w.active.weak_bg_fill = SELECT_FILL();
    w.active.bg_stroke = Stroke::new(1.0, ACCENT());
    w.active.fg_stroke = Stroke::new(1.0, TEXT());
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = SURFACE_HI();
    w.open.weak_bg_fill = SURFACE_HI();
    w.open.bg_stroke = Stroke::new(1.0, BORDER_HI());
    w.open.fg_stroke = Stroke::new(1.0, TEXT());
    w.open.corner_radius = r;
    ctx.set_visuals(v);

    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(16);
        s.spacing.interact_size.y = 26.0;
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
        s.text_styles.insert(TextStyle::Heading, FontId::new(19.0, semibold()));
    });
}

/// Switches DXF Viewer's own window to the theme `id` (palette plus widget look).
pub fn use_theme(ctx: &egui::Context, id: &str) {
    set_palette(theme_def(id).pal);
    apply(ctx);
}
