//! Look of the whole app: near-black navy surfaces, one bright blue accent, Inter type, soft
//! corners and hairline borders. Colours are only defined here.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle};
use std::sync::Arc;

// ------------------------------------------------------------------ surfaces (darkest first)
/// Drawing area, results background, preview tiles.
pub const CANVAS: Color32 = Color32::from_rgb(0x07, 0x09, 0x0D);
/// Top bar and status bar.
pub const PANEL_DARK: Color32 = Color32::from_rgb(0x0A, 0x0D, 0x13);
/// Side panels, toolbars, dialogs.
pub const PANEL: Color32 = Color32::from_rgb(0x0E, 0x12, 0x1A);
/// Cards, tiles and buttons.
pub const SURFACE: Color32 = Color32::from_rgb(0x13, 0x19, 0x24);
/// Hovered cards and buttons.
pub const SURFACE_HI: Color32 = Color32::from_rgb(0x1A, 0x22, 0x30);
pub const BORDER: Color32 = Color32::from_rgb(0x1C, 0x24, 0x31);
pub const BORDER_HI: Color32 = Color32::from_rgb(0x2A, 0x35, 0x46);

// ------------------------------------------------------------------ text
pub const TEXT: Color32 = Color32::from_rgb(0xE8, 0xEC, 0xF3);
pub const TEXT_SOFT: Color32 = Color32::from_rgb(0xB4, 0xBD, 0xCB);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x84, 0x8F, 0xA2);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x56, 0x61, 0x73);

// ------------------------------------------------------------------ accent and states
/// Bright blue: selection, primary actions and values, dimensions.
pub const ACCENT: Color32 = Color32::from_rgb(0x3D, 0x9D, 0xFF);
/// Selected cards and chips.
pub const SELECT_FILL: Color32 = Color32::from_rgb(0x0F, 0x24, 0x3D);
pub const HOVER: Color32 = Color32::from_rgb(0xFF, 0xC4, 0x3D);
pub const SELECT: Color32 = Color32::from_rgb(0x4C, 0xB2, 0xFF);
pub const DIM: Color32 = Color32::from_rgb(0x7F, 0xD8, 0xFF);
pub const GUIDE: Color32 = Color32::from_rgb(0x8A, 0x97, 0xA8);
pub const LABEL_BG: Color32 = Color32::from_rgba_premultiplied(0x07, 0x09, 0x0D, 0xEB);
pub const ERR: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x6B);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x40);
/// DWG file marker.
pub const DWG: Color32 = Color32::from_rgb(0xE2, 0x67, 0x2E);

/// Font family for headings, tabs and primary buttons.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Fonts, colours, corners and spacing for the whole app.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-Regular.ttf"))));
    fonts.font_data.insert("inter-semibold".into(), Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.ttf"))));
    // Inter first; egui's own fonts stay behind it for symbols Inter lacks.
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut semi = vec!["inter-semibold".to_string()];
    semi.extend(fallback);
    fonts.families.insert(semibold(), semi);
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.window_stroke = Stroke::new(1.0, BORDER_HI);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(170) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(150) };
    v.extreme_bg_color = CANVAS;
    v.faint_bg_color = SURFACE;
    v.code_bg_color = SURFACE;
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.indent_has_left_vline = false;
    let r = CornerRadius::same(7);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = PANEL;
    w.noninteractive.weak_bg_fill = PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SOFT);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = SURFACE;
    w.inactive.weak_bg_fill = SURFACE;
    w.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = SURFACE_HI;
    w.hovered.weak_bg_fill = SURFACE_HI;
    w.hovered.bg_stroke = Stroke::new(1.0, BORDER_HI);
    w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = SELECT_FILL;
    w.active.weak_bg_fill = SELECT_FILL;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = SURFACE_HI;
    w.open.weak_bg_fill = SURFACE_HI;
    w.open.bg_stroke = Stroke::new(1.0, BORDER_HI);
    w.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);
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
