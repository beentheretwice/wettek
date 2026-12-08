

use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const BG_WINDOW: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1E);
pub const BG_CARD: Color32 = Color32::from_rgb(0x2C, 0x2C, 0x2E);
pub const SEPARATOR: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3C);
pub const LABEL: Color32 = Color32::WHITE;
pub const LABEL_SECONDARY: Color32 = Color32::from_rgba_premultiplied(235, 235, 245, 153);
pub const ACCENT: Color32 = Color32::from_rgb(0x0A, 0x84, 0xFF);
/// Text-level accent: Apple system blue fails AA on cards (3.8:1); this
/// lighter variant reaches 4.9:1 on cards / 6.0:1 on the window.
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x40, 0x9C, 0xFF);
/// Apple's #FF453A fails AA as text on cards (4.1:1); this lighter red
/// reaches 5.0:1 while staying in the same family.
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x61);
pub const GREEN: Color32 = Color32::from_rgb(0x30, 0xD1, 0x58);
pub const AMBER: Color32 = Color32::from_rgb(0xFF, 0xD6, 0x0A);

/// Semantic danger pair (banner, errors). Contrast-tested below like the rest.
pub const BG_DANGER: Color32 = Color32::from_rgb(0x46, 0x1E, 0x1E);
pub const TEXT_DANGER: Color32 = Color32::from_rgb(0xFF, 0xB4, 0xB4);
pub const BG_SUCCESS: Color32 = Color32::from_rgb(0x1E, 0x3A, 0x28);
pub const TEXT_SUCCESS: Color32 = GREEN;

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
    if let Some(regular) = load(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".into(), egui::FontData::from_owned(regular).into());
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    if let Some(bold) = load(r"C:\Windows\Fonts\segoeuib.ttf") {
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
    load_system_fonts(ctx);

    ctx.set_theme(egui::ThemePreference::Dark);
    let mut v = egui::Visuals::dark();
    v.window_fill = BG_WINDOW;
    v.panel_fill = BG_WINDOW;
    v.extreme_bg_color = BG_CARD;
    v.faint_bg_color = BG_CARD;

    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, LABEL);
    v.widgets.noninteractive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.weak_bg_fill = BG_CARD;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, LABEL);
    v.widgets.hovered.weak_bg_fill = SEPARATOR;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.weak_bg_fill = SEPARATOR;
    v.widgets.active.bg_stroke = Stroke::NONE;
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, LABEL);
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
    ACCENT,
    GREEN,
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

    /// Apple HIG / WCAG AA: text must reach 4.5:1 on its background.
    #[test]
    fn text_tokens_meet_aa_contrast() {
        for bg in [BG_WINDOW, BG_CARD] {
            assert!(
                contrast_ratio(LABEL, bg) >= 4.5,
                "LABEL on {bg:?}: {:.2}",
                contrast_ratio(LABEL, bg)
            );
            let secondary = blend_over(LABEL_SECONDARY, bg);
            assert!(
                contrast_ratio(secondary, bg) >= 4.5,
                "LABEL_SECONDARY on {bg:?}: {:.2}",
                contrast_ratio(secondary, bg)
            );
            for accent in [ACCENT_TEXT, RED, GREEN, AMBER] {

                assert!(
                    contrast_ratio(TEXT_DANGER, BG_DANGER) >= 4.5,
                    "TEXT_DANGER on BG_DANGER: {:.2}",
                    contrast_ratio(TEXT_DANGER, BG_DANGER)
                );

                assert!(
                    contrast_ratio(accent, bg) >= 4.5,
                    "accent {accent:?} on {bg:?}: {:.2}",
                    contrast_ratio(accent, bg)
                );
            }
        }
    }

    #[test]
    fn contrast_math_is_sane() {
        assert!((contrast_ratio(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 0.1);
        assert!((contrast_ratio(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.01);
    }

    #[test]
    fn speaker_color_varies_across_names() {
        let colors: std::collections::HashSet<_> =
            ["Me", "Speaker 1", "Speaker 2", "Speaker 3"].iter().map(|n| speaker_color(n)).collect();
        assert!(colors.len() >= 2, "palette should distinguish common speakers");
    }
}
