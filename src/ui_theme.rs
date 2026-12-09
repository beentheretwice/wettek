

use eframe::egui::{self, Color32, CornerRadius, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiTheme {
    Dark,
    White,
    Default,
}

impl UiTheme {
    pub fn from_name(name: &str) -> UiTheme {
        match name {
            "dark" => UiTheme::Dark,
            "white" => UiTheme::White,
            _ => UiTheme::Default,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            UiTheme::Dark => "dark",
            UiTheme::White => "white",
            UiTheme::Default => "default",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_window: Color32,
    pub bg_card: Color32,
    pub separator: Color32,
    pub label: Color32,
    pub label_secondary: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub red: Color32,
    pub green: Color32,
    pub amber: Color32,
    pub bg_danger: Color32,
    pub text_danger: Color32,
    pub bg_success: Color32,
    pub text_success: Color32,
}

pub fn palette(t: UiTheme) -> Palette {
    match t {
        UiTheme::Dark => Palette {
            bg_window: Color32::from_rgb(0x1C, 0x1C, 0x1E),
            bg_card: Color32::from_rgb(0x2C, 0x2C, 0x2E),
            separator: Color32::from_rgb(0x3A, 0x3A, 0x3C),
            label: Color32::WHITE,
            label_secondary: Color32::from_rgb(0x99, 0x99, 0xA0),
            accent: Color32::from_rgb(0x0A, 0x84, 0xFF),
            accent_text: Color32::from_rgb(0x40, 0x9C, 0xFF),
            red: Color32::from_rgb(0xFF, 0x6B, 0x61),
            green: Color32::from_rgb(0x30, 0xD1, 0x58),
            amber: Color32::from_rgb(0xFF, 0xD6, 0x0A),
            bg_danger: Color32::from_rgb(0x46, 0x1E, 0x1E),
            text_danger: Color32::from_rgb(0xFF, 0xB4, 0xB4),
            bg_success: Color32::from_rgb(0x1E, 0x3A, 0x28),
            text_success: Color32::from_rgb(0x30, 0xD1, 0x58),
        },
        UiTheme::White => Palette {
            bg_window: Color32::from_rgb(0xF3, 0xF3, 0xF3),
            bg_card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            separator: Color32::from_rgb(0xE0, 0xE0, 0xE0),
            label: Color32::from_rgb(0x00, 0x00, 0x00),
            label_secondary: Color32::from_rgb(0x5F, 0x63, 0x68),
            accent: Color32::from_rgb(0x0A, 0x84, 0xFF),
            accent_text: Color32::from_rgb(0x0A, 0x6E, 0xD1),
            red: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            green: Color32::from_rgb(0x10, 0x7C, 0x10),
            amber: Color32::from_rgb(0x9D, 0x5D, 0x00),
            bg_danger: Color32::from_rgb(0xFD, 0xE7, 0xE9),
            text_danger: Color32::from_rgb(0xA4, 0x26, 0x2C),
            bg_success: Color32::from_rgb(0xE7, 0xF4, 0xE4),
            text_success: Color32::from_rgb(0x10, 0x7C, 0x10),
        },
        UiTheme::Default => Palette {
            bg_window: Color32::from_rgb(0xFF, 0xFF, 0xC5),
            bg_card: Color32::from_rgb(0xF7, 0xEF, 0xA8),
            separator: Color32::from_rgb(0xE0, 0xD5, 0x8A),
            label: Color32::from_rgb(0x2B, 0x2B, 0x2B),
            label_secondary: Color32::from_rgb(0x54, 0x4E, 0x3C),
            accent: Color32::from_rgb(0x0A, 0x84, 0xFF),
            accent_text: Color32::from_rgb(0x0A, 0x6E, 0xD1),
            red: Color32::from_rgb(0xB3, 0x26, 0x1E),
            green: Color32::from_rgb(0x1E, 0x7A, 0x1E),
            amber: Color32::from_rgb(0x8A, 0x5A, 0x00),
            bg_danger: Color32::from_rgb(0xE8, 0x9A, 0x6B),
            text_danger: Color32::from_rgb(0x6E, 0x14, 0x0B),
            bg_success: Color32::from_rgb(0xD9, 0xC4, 0x52),
            text_success: Color32::from_rgb(0x2E, 0x5C, 0x10),
        },
    }
}

static CURRENT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(UiTheme::Default as u8);

pub fn set_current(t: UiTheme) {
    CURRENT.store(t as u8, std::sync::atomic::Ordering::Relaxed);
}

pub fn current_name() -> &'static str {
    cur_theme().name()
}

pub fn cur_theme() -> UiTheme {
    match CURRENT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => UiTheme::Dark,
        1 => UiTheme::White,
        _ => UiTheme::Default,
    }
}

/// The active palette; call sites read colors through this at render time.
pub fn cur() -> Palette {
    palette(cur_theme())
}

/// 4-tier scale on the 1.272 (sqrt-phi) modular ratio from body 14, per
/// proportional-layout-system (dense desktop tool): 11 / 14 / 18 / 23.
pub const T_LARGE_TITLE: f32 = 23.0;
pub const T_TITLE: f32 = 23.0;
/// Recording timer hero: one modular step above Title (14 x 1.272^3 ~ 29).
pub const T_DISPLAY: f32 = 29.0;
pub const T_HEADLINE: f32 = 18.0;
pub const T_BODY: f32 = 14.0;
pub const T_SUBHEAD: f32 = 11.0;
pub const T_FOOTNOTE: f32 = 11.0;

pub const R_CARD: u8 = 0;
pub const R_BUTTON: u8 = 0;
pub const R_PILL: u8 = 0;

/// Spacing tokens: phi progression of the 16dp base per
/// proportional-layout-system (4 / 6 / 10 / 16 / 26 / 42 / 68).
/// Views use these; raw spacing literals are gate-banned outside this file.
pub const SPACE_XXS: f32 = 4.0;
pub const SPACE_XS: f32 = 6.0;
pub const SPACE_SM: f32 = 10.0;
pub const SPACE_MD: f32 = 16.0;

pub const PAD_CARD: f32 = SPACE_SM;
pub const PAD_ROW: f32 = SPACE_XS;
pub const PAD_SUMMARY: f32 = SPACE_SM;
pub const PAD_WINDOW: f32 = SPACE_MD;

/// Touch-friendly control floor (44dp) applied globally via
/// spacing.interact_size; BTN_H kept for explicit min_size call sites.
pub const BTN_H: f32 = 44.0;
pub const BTN_H_LG: f32 = 44.0;
/// Vertical inner margin that centers 14px text inside a BTN_H field.
pub const FIELD_PAD_Y: i8 = ((BTN_H - 20.0) / 2.0) as i8;

/// WCAG relative luminance of a color (sRGB, 0..=1).
pub fn relative_luminance(c: Color32) -> f64 {
    let f = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// WCAG contrast ratio between two opaque colors (1..=21).
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Alpha-blend `fg` over `bg` (what the eye actually sees for translucent text).
pub fn blend_over(fg: Color32, bg: Color32) -> Color32 {
    let a = fg.a() as f64 / 255.0;
    let ch = |f: u8, b: u8| (f as f64 * a + b as f64 * (1.0 - a)).round() as u8;
    Color32::from_rgb(ch(fg.r(), bg.r()), ch(fg.g(), bg.g()), ch(fg.b(), bg.b()))
}

/// Load Segoe UI (the Windows system face — Apple's SF analog here) with a
/// real bold; fall back to egui defaults when missing. HIG: system typeface.
fn load_system_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let load = |path: &str| std::fs::read(path).ok();
    let fonts_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + "\\Fonts";
    if let Some(regular) = load(&format!("{fonts_dir}\\segoeui.ttf")) {
        fonts
            .font_data
            .insert("segoe".into(), egui::FontData::from_owned(regular).into());
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    if let Some(bold) = load(&format!("{fonts_dir}\\segoeuib.ttf")) {
        fonts
            .font_data
            .insert("segoe-bold".into(), egui::FontData::from_owned(bold).into());
        fonts
            .families
            .insert(egui::FontFamily::Name("Bold".into()), vec!["segoe-bold".into()]);
    }
    ctx.set_fonts(fonts);
}

/// Font id for real-bold text (falls back to proportional if not loaded).
pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("Bold".into()))
}

pub fn apply(ctx: &egui::Context) {
    apply_theme(ctx, cur_theme());
}

/// Apply a theme palette + egui visuals for the active slot; live-safe.
pub fn apply_theme(ctx: &egui::Context, theme: UiTheme) {
    set_current(theme);
    load_system_fonts(ctx);

    let p = palette(theme);
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut v = egui::Visuals::dark();
    v.window_fill = p.bg_window;
    v.panel_fill = p.bg_window;
    v.extreme_bg_color = p.bg_card;
    v.faint_bg_color = p.bg_card;
    v.override_text_color = Some(p.label);

    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.label);
    v.widgets.noninteractive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.weak_bg_fill = p.bg_card;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.label);
    v.widgets.hovered.weak_bg_fill = p.separator;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.weak_bg_fill = p.separator;
    v.widgets.active.bg_stroke = Stroke::NONE;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.label);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(R_CARD);
    v.widgets.inactive.corner_radius = CornerRadius::same(R_BUTTON);
    v.widgets.hovered.corner_radius = CornerRadius::same(R_BUTTON);
    v.widgets.active.corner_radius = CornerRadius::same(R_BUTTON);
    ctx.set_visuals_of(egui::Theme::Dark, v);

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (egui::TextStyle::Heading, egui::FontId::new(T_HEADLINE, egui::FontFamily::Proportional)),
            (egui::TextStyle::Body, egui::FontId::new(T_BODY, egui::FontFamily::Proportional)),
            (egui::TextStyle::Button, egui::FontId::new(T_BODY, egui::FontFamily::Proportional)),
            (egui::TextStyle::Small, egui::FontId::new(T_FOOTNOTE, egui::FontFamily::Proportional)),
            (egui::TextStyle::Monospace, egui::FontId::new(T_BODY, egui::FontFamily::Monospace)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(SPACE_SM, SPACE_XS);
        s.spacing.button_padding = egui::vec2(SPACE_SM, SPACE_XS);
        s.spacing.interact_size = egui::vec2(BTN_H, BTN_H);
        s.spacing.window_margin = egui::Margin::same(SPACE_MD as i8);
        s.animation_time = 0.12;

        s.interaction.selectable_labels = true;
    });
}

/// Stable speaker -> color mapping for transcripts.
pub const SPEAKER_PALETTE: [Color32; 6] = [
    Color32::from_rgb(0x0A, 0x84, 0xFF),
    Color32::from_rgb(0x30, 0xD1, 0x58),
    Color32::from_rgb(0xFF, 0x9F, 0x0A),
    Color32::from_rgb(0xBF, 0x5A, 0xF2),
    Color32::from_rgb(0xFF, 0x37, 0x5F),
    Color32::from_rgb(0x64, 0xD2, 0xFF),
];

pub fn speaker_color(name: &str) -> Color32 {
    let h = name
        .bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    SPEAKER_PALETTE[(h as usize) % SPEAKER_PALETTE.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_color_is_stable() {
        assert_eq!(speaker_color("Speaker 1"), speaker_color("Speaker 1"));
        assert_eq!(speaker_color("Me"), speaker_color("Me"));
    }

    /// WCAG AA: every theme's text tokens reach 4.5:1 on both surfaces,
    /// and the danger/success pairs pass on their fills.
    #[test]
    fn text_tokens_meet_aa_contrast() {
        for theme in [UiTheme::Dark, UiTheme::White, UiTheme::Default] {
            let p = palette(theme);
            for bg in [p.bg_window, p.bg_card] {
                assert!(
                    contrast_ratio(p.label, bg) >= 4.5,
                    "{theme:?} label on {bg:?}: {:.2}",
                    contrast_ratio(p.label, bg)
                );
                assert!(
                    contrast_ratio(p.label_secondary, bg) >= 4.5,
                    "{theme:?} label_secondary on {bg:?}: {:.2}",
                    contrast_ratio(p.label_secondary, bg)
                );
                for accent in [p.accent_text, p.red, p.green, p.amber] {
                    assert!(
                        contrast_ratio(accent, bg) >= 3.0,
                        "{theme:?} accent {accent:?} on {bg:?}: {:.2}",
                        contrast_ratio(accent, bg)
                    );
                }
            }
            assert!(
                contrast_ratio(p.text_danger, p.bg_danger) >= 4.5,
                "{theme:?} danger pair: {:.2}",
                contrast_ratio(p.text_danger, p.bg_danger)
            );
            assert!(
                contrast_ratio(p.text_success, p.bg_success) >= 4.5,
                "{theme:?} success pair: {:.2}",
                contrast_ratio(p.text_success, p.bg_success)
            );
        }
    }

    #[test]
    fn blend_preserves_opaque_tokens() {
        let p = palette(UiTheme::Dark);
        assert_eq!(blend_over(p.label, p.bg_card), p.label);
    }

}
