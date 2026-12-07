//! Apple-HIG-inspired design tokens (dark). See
//! docs/plans/2026-12-04-ux-vibe-import.md for the rationale:
//! Clarity (legible type scale, precise spacing), Deference (chrome recedes,
//! fills over borders, color only where semantic), Depth (clear hierarchy).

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

// 4-tier scale per egui-design-craft: Title / Section / Body / Caption.
// Names kept for call-site stability; values collapsed (13/14 and 11.5/12 were
// visually identical pairs).
pub const T_LARGE_TITLE: f32 = 22.0; // Title
pub const T_TITLE: f32 = 22.0; // Title
pub const T_HEADLINE: f32 = 15.0; // Section
pub const T_BODY: f32 = 14.0; // Body
pub const T_SUBHEAD: f32 = 12.0; // Caption
pub const T_FOOTNOTE: f32 = 12.0; // Caption

pub const R_CARD: u8 = 10;
pub const R_BUTTON: u8 = 8;
/// Pill shape for toggle chips.
pub const R_PILL: u8 = 20;

// Card/section padding (Margin tokens — no numeric literals in views).
pub const PAD_CARD: f32 = 12.0;
pub const PAD_ROW: f32 = 10.0;
pub const PAD_SUMMARY: f32 = 14.0;
pub const PAD_WINDOW: f32 = 16.0;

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
    // Lock dark: egui follows the OS theme by default, which flipped the app
    // to a half-light/half-dark mix on light-mode systems (craft bug).
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut v = egui::Visuals::dark();
    v.window_fill = BG_WINDOW;
    v.panel_fill = BG_WINDOW;
    v.extreme_bg_color = BG_CARD;
    v.faint_bg_color = BG_CARD;
    // Chrome recedes: no stroked boxes, fills carry the structure.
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
    // egui 0.38: spacing lives on Style, not Visuals.
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.animation_time = 0.12; // hover/press fades: fast, per apple-design
        // Text is content: everything readable must be selectable/copyable
        // (WinUI guidance + the #1 user complaint about non-native UIs).
        s.interaction.selectable_labels = true;
    });
}

/// Stable speaker -> color mapping for transcripts.
pub const SPEAKER_PALETTE: [Color32; 6] = [
    ACCENT,
    GREEN,
    Color32::from_rgb(0xFF, 0x9F, 0x0A), // orange
    Color32::from_rgb(0xBF, 0x5A, 0xF2), // purple
    Color32::from_rgb(0xFF, 0x37, 0x5F), // pink
    Color32::from_rgb(0x64, 0xD2, 0xFF), // teal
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
                // danger pair on its own surface
                assert!(
                    contrast_ratio(TEXT_DANGER, BG_DANGER) >= 4.5,
                    "TEXT_DANGER on BG_DANGER: {:.2}",
                    contrast_ratio(TEXT_DANGER, BG_DANGER)
                );
                // (ACCENT itself is fills-only, exempt as non-text)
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
