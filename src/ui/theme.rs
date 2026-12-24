//! Dark theme palette, typography (Inter + JetBrains Mono), and egui style setup.

use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, Rounding, Stroke, Visuals};

/// Main window background (`#1e1e2e`).
pub const BG: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x2e);
/// Panel / card surface (`#282a36`).
pub const PANEL: Color32 = Color32::from_rgb(0x28, 0x2a, 0x36);
/// Slightly elevated widget surface (`#313444`).
pub const SURFACE: Color32 = Color32::from_rgb(0x31, 0x34, 0x44);
/// Subtle panel/widget border (`#3b3f54`).
pub const BORDER: Color32 = Color32::from_rgb(0x3b, 0x3f, 0x54);
/// Primary accent / target note blue (`#7aa2f7`).
pub const ACCENT: Color32 = Color32::from_rgb(0x7a, 0xa2, 0xf7);
/// Hover/brighter accent (`#8fb2ff`).
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x8f, 0xb2, 0xff);
/// Deeper accent for strokes/black keys (`#4b6bb5`).
pub const ACCENT_DARK: Color32 = Color32::from_rgb(0x4b, 0x6b, 0xb5);
/// Success / hit green (`#9ece6a`).
pub const SUCCESS: Color32 = Color32::from_rgb(0x9e, 0xce, 0x6a);
/// Error / wrong pitch red (`#f7768e`).
pub const ERROR: Color32 = Color32::from_rgb(0xf7, 0x76, 0x8e);
/// Missed / warning orange-amber (`#e0af68`).
pub const MISSED: Color32 = Color32::from_rgb(0xe0, 0xaf, 0x68);
/// Primary text (`#c0caf5`).
pub const TEXT: Color32 = Color32::from_rgb(0xc0, 0xca, 0xf5);
/// Secondary / muted text (`#7c83a3`).
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x7c, 0x83, 0xa3);
/// Dark text used on bright accent buttons (`#161622`).
pub const TEXT_ON_ACCENT: Color32 = Color32::from_rgb(0x16, 0x16, 0x22);

pub const PANEL_ROUNDING: f32 = 10.0;
pub const BUTTON_ROUNDING: f32 = 7.0;

const INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const JETBRAINS_MONO_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");

/// Configure bundled fonts and the dark palette on the egui [`Context`].
pub fn apply_theme(ctx: &Context) {
    install_fonts(ctx);
    install_visuals(ctx);
}

fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "inter".to_owned(),
        FontData::from_static(INTER_REGULAR),
    );
    fonts.font_data.insert(
        "jetbrains_mono".to_owned(),
        FontData::from_static(JETBRAINS_MONO_REGULAR),
    );

    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.insert(0, "inter".to_owned());
    }
    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
        family.insert(0, "jetbrains_mono".to_owned());
    }

    ctx.set_fonts(fonts);
}

fn install_visuals(ctx: &Context) {
    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.window_fill = BG;
    visuals.panel_fill = BG;
    visuals.faint_bg_color = PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(0x16, 0x16, 0x22);
    visuals.code_bg_color = SURFACE;
    visuals.window_rounding = Rounding::same(PANEL_ROUNDING);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.selection.bg_fill = ACCENT.linear_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);

    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.noninteractive.rounding = Rounding::same(BUTTON_ROUNDING);

    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.weak_bg_fill = SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    visuals.widgets.inactive.rounding = Rounding::same(BUTTON_ROUNDING);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x3c, 0x40, 0x55);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x3c, 0x40, 0x55);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.2_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = Rounding::same(BUTTON_ROUNDING);

    visuals.widgets.active.bg_fill = ACCENT_DARK;
    visuals.widgets.active.weak_bg_fill = ACCENT_DARK;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, ACCENT_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    visuals.widgets.active.rounding = Rounding::same(BUTTON_ROUNDING);

    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    ctx.set_style(style);
}

/// Standard rounded card frame used for top bar, bottom bar, and overlays.
pub fn panel_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(Rounding::same(PANEL_ROUNDING))
        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
}
