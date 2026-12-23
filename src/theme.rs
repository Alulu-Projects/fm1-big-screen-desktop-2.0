//! Central visual theme for the desktop interface. The FM-1 screen itself is rendered
//! from device pixels and deliberately remains untouched by this theme.
use eframe::egui::{self, Color32, Stroke};

pub const BACKGROUND: Color32 = Color32::from_rgb(8, 13, 23);
pub const PANEL: Color32 = Color32::from_rgb(14, 22, 36);
pub const PANEL_RAISED: Color32 = Color32::from_rgb(20, 31, 49);
pub const SURFACE: Color32 = Color32::from_rgb(25, 38, 58);
pub const BORDER: Color32 = Color32::from_rgb(43, 61, 85);
pub const TEXT: Color32 = Color32::from_rgb(220, 231, 245);
pub const MUTED: Color32 = Color32::from_rgb(126, 146, 171);
pub const ACCENT: Color32 = Color32::from_rgb(35, 145, 255);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(62, 165, 255);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(18, 75, 132);

/// Apply the first desktop palette: blue-black foundations, restrained borders and
/// electric-blue interaction states. Does not alter device-screen pixels or MIDI state.
pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT);
    visuals.window_fill = PANEL;
    visuals.panel_fill = BACKGROUND;
    visuals.faint_bg_color = PANEL_RAISED;
    visuals.extreme_bg_color = Color32::from_rgb(5, 9, 16);
    visuals.code_bg_color = PANEL_RAISED;
    visuals.hyperlink_color = ACCENT_HOVER;
    visuals.selection.bg_fill = ACCENT_DIM;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_HOVER);
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.weak_bg_fill = PANEL_RAISED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.hovered.bg_fill = ACCENT_DIM;
    visuals.widgets.hovered.weak_bg_fill = ACCENT_DIM;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT_DIM;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.open.bg_fill = PANEL_RAISED;
    visuals.widgets.open.weak_bg_fill = PANEL_RAISED;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, TEXT);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(11.0, 7.0);
    style.spacing.window_margin = egui::Margin::same(12);
    ctx.set_style(style);
}
