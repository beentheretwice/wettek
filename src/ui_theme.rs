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
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x45, 0x3A);
pub const GREEN: Color32 = Color32::from_rgb(0x30, 0xD1, 0x58);
pub const AMBER: Color32 = Color32::from_rgb(0xFF, 0xD6, 0x0A);

pub const T_LARGE_TITLE: f32 = 26.0;
pub const T_TITLE: f32 = 20.0;
pub const T_HEADLINE: f32 = 15.0;
pub const T_BODY: f32 = 14.0;
pub const T_SUBHEAD: f32 = 13.0;
pub const T_FOOTNOTE: f32 = 11.5;

pub const R_CARD: u8 = 10;
pub const R_BUTTON: u8 = 8;

pub fn apply(ctx: &egui::Context) {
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
    ctx.set_visuals(v);
    // egui 0.38: spacing lives on Style, not Visuals.
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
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

    #[test]
    fn speaker_color_varies_across_names() {
        let colors: std::collections::HashSet<_> =
            ["Me", "Speaker 1", "Speaker 2", "Speaker 3"].iter().map(|n| speaker_color(n)).collect();
        assert!(colors.len() >= 2, "palette should distinguish common speakers");
    }
}
