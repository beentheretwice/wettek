use eframe::egui::Color32;

pub const RECORD_PANEL_MAX_WIDTH: f32 = 640.0;
pub const START_BUTTON_MAX_WIDTH: f32 = 280.0;
pub const DIALOG_MAX_WIDTH: f32 = 420.0;
pub const DIALOG_BUTTON_MAX_WIDTH: f32 = 280.0;
pub const MODAL_BTN_MIN_W: f32 = 104.0;
pub const MODAL_BTN_PRIMARY_W: f32 = 116.0;
pub const CARD_RADIUS: u8 = 6;
pub const ITEM_CHIP: f32 = 22.0;
pub const CHIP_ARC_START: f32 = 2.4;
pub const CHIP_ARC_END: f32 = 4.6;
pub const WIDE_BREAKPOINT: f32 = 1024.0;
pub const PANE_LEFT_MIN: f32 = 360.0;
pub const PANE_LEFT_MAX: f32 = 440.0;
pub const PLACEHOLDER_TEXT_WIDTH: f32 = 360.0;
pub const COLLAPSE_TRIANGLE_W: f32 = 18.0;
pub const LOGO_TILE_SIZE: f32 = 94.0;
pub const LOGO_TILE_RADIUS: f32 = 20.0;
pub const LOGO_TEXT_GAP: f32 = 68.0;
pub const REFRESH_ARC_TOP_START: f32 = 2.8;
pub const REFRESH_ARC_TOP_END: f32 = 4.4;
pub const REFRESH_ARC_BOT_START: f32 = 5.9;
pub const REFRESH_ARC_BOT_END: f32 = 7.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiTheme {
    System,
    Default,
    Dark,
    Win11Light,
}

impl UiTheme {
    pub fn from_name(name: &str) -> UiTheme {
        match name {
            "dark" => UiTheme::Dark,
            "default" | "yellow" => UiTheme::Default,
            "win11" => UiTheme::Win11Light,
            _ => UiTheme::System,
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
    pub bg_info: Color32,
    pub border_info: Color32,
    pub text_info: Color32,
    pub user_bubble_bg: Color32,
    pub user_bubble_fg: Color32,
    pub user_bubble_hit: Color32,
    pub logo_tip: Color32,
    pub danger_button_bg: Color32,
}

const FALLBACK: Palette = Palette {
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
    bg_success: Color32::from_rgb(0xE9, 0xF5, 0xE9),
    text_success: Color32::from_rgb(0x1E, 0x7A, 0x1E),
    bg_info: Color32::from_rgb(0xE5, 0xF1, 0xFB),
    border_info: Color32::from_rgb(0x0A, 0x84, 0xFF),
    text_info: Color32::from_rgb(0x2B, 0x2B, 0x2B),
    user_bubble_bg: Color32::from_rgb(0x0A, 0x6E, 0xD1),
    user_bubble_fg: Color32::WHITE,
    user_bubble_hit: Color32::from_rgb(0xFF, 0xE5, 0x8F),
    logo_tip: Color32::from_rgb(0x5A, 0x3A, 0x1E),
    danger_button_bg: Color32::from_rgb(0xA6, 0x2B, 0x23),
};

static PALETTE: std::sync::RwLock<Palette> = std::sync::RwLock::new(FALLBACK);

pub fn set_current(_mode: UiTheme, palette: Palette) {
    match PALETTE.write() {
        Ok(mut g) => *g = palette,
        Err(e) => *e.into_inner() = palette,
    }
}

pub fn cur() -> Palette {
    match PALETTE.read() {
        Ok(g) => *g,
        Err(e) => *e.into_inner(),
    }
}

pub fn accent_surface_for_white(accent: Color32) -> Color32 {
    if contrast_ratio(Color32::WHITE, accent) >= 6.0 {
        return accent;
    }
    for step in 1..=20 {
        let a = (step as f32 * 0.04).min(0.8) as f32;
        let shade = |v: u8| (v as f32 * (1.0 - a)).round() as u8;
        let cand = Color32::from_rgb(shade(accent.r()), shade(accent.g()), shade(accent.b()));
        if contrast_ratio(Color32::WHITE, cand) >= 6.0 {
            return cand;
        }
    }
    Color32::from_rgb(0x08, 0x4E, 0xA8)
}

pub fn ensure_contrast(fg: Color32, bg: Color32, min_ratio: f64) -> Color32 {
    if contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }
    let target = if relative_luminance(bg) > 0.35 {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let lerp = |a: u8, b: u8, t: f32| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    for step in 1..=20 {
        let t = step as f32 / 20.0;
        let cand = Color32::from_rgb(
            lerp(fg.r(), target.r(), t),
            lerp(fg.g(), target.g(), t),
            lerp(fg.b(), target.b(), t),
        );
        if contrast_ratio(cand, bg) >= min_ratio {
            return cand;
        }
    }
    target
}

pub fn tint_over(tint: Color32, bg: Color32, alpha: u8) -> Color32 {
    blend_over(Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), alpha), bg)
}

pub fn relative_luminance(c: Color32) -> f64 {
    let f = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn blend_over(fg: Color32, bg: Color32) -> Color32 {
    let a = fg.a() as f64 / 255.0;
    let ch = |f: u8, b: u8| (f as f64 * a + b as f64 * (1.0 - a)).round() as u8;
    Color32::from_rgb(ch(fg.r(), bg.r()), ch(fg.g(), bg.g()), ch(fg.b(), bg.b()))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_surface_for_white_passes_aa() {
        for accent in [
            Color32::from_rgb(0x0A, 0x84, 0xFF),
            Color32::from_rgb(0x4C, 0xC2, 0xFF),
            Color32::from_rgb(0x30, 0xD1, 0x58),
        ] {
            let bg = accent_surface_for_white(accent);
            assert!(contrast_ratio(Color32::WHITE, bg) >= 4.5, "{bg:?}");
        }
    }

    #[test]
    fn ensure_contrast_reaches_aa_on_tinted_surface() {
        let bg = tint_over(Color32::from_rgb(0xC4, 0x2B, 0x1C), Color32::from_rgb(0xDE, 0xDD, 0xDC), 24);
        let fixed = ensure_contrast(Color32::from_rgb(0xC4, 0x2B, 0x1C), bg, 4.5);
        assert!(contrast_ratio(fixed, bg) >= 4.5);
        assert_eq!(ensure_contrast(Color32::BLACK, Color32::WHITE, 4.5), Color32::BLACK);
    }

    #[test]
    fn tint_over_keeps_background_dominant() {
        let white = Color32::WHITE;
        let blue = Color32::from_rgb(0x0A, 0x84, 0xFF);
        let t = tint_over(blue, white, 24);
        assert!(t.b() > t.r());
        assert!(contrast_ratio(blue, t) >= 2.5);
        assert_eq!(tint_over(blue, white, 255), blue);
    }

    #[test]
    fn blend_preserves_opaque_tokens() {
        let p = cur();
        assert_eq!(blend_over(p.label, p.bg_card), p.label);
    }

    #[test]
    fn legacy_names_map_sensibly() {
        assert_eq!(UiTheme::from_name("yellow"), UiTheme::Default);
        assert_eq!(UiTheme::from_name("white"), UiTheme::System);
        assert_eq!(UiTheme::from_name("dark"), UiTheme::Dark);
        assert_eq!(UiTheme::from_name("default"), UiTheme::Default);
        assert_eq!(UiTheme::from_name("win11"), UiTheme::Win11Light);
    }
}
