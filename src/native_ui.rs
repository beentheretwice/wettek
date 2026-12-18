use crate::ui_theme::{self, Palette, UiTheme};
use native_theme::{Palette as NativePalette, Preset, Scheme, Theme, ThemeContext};
use native_theme_egui::{to_color32, to_theme, Mapped, ThemeAtlas};

static WATCHER: std::sync::Mutex<Option<native_theme_egui::ThemeWatcher>> = std::sync::Mutex::new(None);

pub fn apply(ctx: &eframe::egui::Context, mode: UiTheme) {
    if let Ok(atlas) = build_atlas(mode) {
        atlas.install(ctx);
    }
    ui_theme::set_current(mode, palette_of(mode));
    let watcher = match mode {
        UiTheme::System => {
            native_theme_egui::ThemeWatcher::start(ctx, native_theme_egui::ThemeWatcher::system_rebuild).ok()
        }
        _ => None,
    };
    match WATCHER.lock() {
        Ok(mut g) => *g = watcher,
        Err(e) => *e.into_inner() = watcher,
    }
}

pub fn poll(ctx: &eframe::egui::Context) {
    let taken = match WATCHER.lock() {
        Ok(g) => g.as_ref().and_then(|w| w.take()),
        Err(e) => e.into_inner().as_ref().and_then(|w| w.take()),
    };
    if let Some(atlas) = taken {
        atlas.install(ctx);
        ui_theme::set_current(UiTheme::System, palette_of(UiTheme::System));
    }
}

pub fn build_atlas(mode: UiTheme) -> Mapped<ThemeAtlas> {
    let theme = base_theme(mode);
    let light = ThemeContext::light();
    let dark = if mode == UiTheme::Dark {
        ThemeContext::dark()
    } else {
        ThemeContext::light()
    };
    to_theme(
        &theme.resolve(&light),
        &theme.resolve(&light.with_window_active(false)),
        &theme.resolve(&dark),
        &theme.resolve(&dark.with_window_active(false)),
    )
}

pub fn palette_of(mode: UiTheme) -> Palette {
    let theme = base_theme(mode);
    let ctx = match mode {
        UiTheme::Dark => ThemeContext::dark(),
        _ => ThemeContext::light(),
    };
    convert(&theme.resolve(&ctx))
}

fn base_theme(mode: UiTheme) -> Theme {
    match mode {
        UiTheme::System => Theme::from_system_or_default(),
        UiTheme::Default => Theme::preset(Preset::Windows11).with_palette(pastel_palette()),
        UiTheme::Dark => Theme::preset(Preset::Windows11),
        UiTheme::Win11Light => Theme::preset(Preset::Windows11),
    }
}

fn pastel_palette() -> NativePalette {
    let base = Theme::preset(Preset::Windows11).resolve(&ThemeContext::light());
    let c = &base.colors;
    let srgb = |r: u8, g: u8, b: u8| native_theme::Color::from_srgb8(r, g, b, 255);
    NativePalette::new(
        "wettek-default",
        Scheme::Light,
        srgb(0xFF, 0xFF, 0xC5),
        srgb(0xFF, 0xFF, 0xC5),
        srgb(0xF7, 0xEF, 0xA8),
        srgb(0xFF, 0xFF, 0xC5),
        srgb(0xF7, 0xEF, 0xA8),
        c.tooltip
            .background
            .unwrap_or_else(|| srgb(0xFF, 0xFF, 0xC5)),
        srgb(0x2B, 0x2B, 0x2B),
        srgb(0x54, 0x4E, 0x3C),
        srgb(0xE0, 0xD5, 0x8A),
        srgb(0xE0, 0xD5, 0x8A),
        c.accent.fill,
        c.accent.foreground,
        c.selection.background,
        c.selection.foreground,
        c.link,
        c.caret,
        c.error.fill,
        c.warning.fill,
        c.success.fill,
        c.info.fill,
    )
}

fn convert(r: &native_theme::ResolvedTheme) -> Palette {
    let c = &r.colors;
    let window_bg = to_color32(c.window.background.unwrap_or(native_theme::Color::rgb(1.0, 1.0, 1.0)));
    let accent = to_color32(c.accent.fill);
    let on_surface = |s: &native_theme::StatusColors| {
        s.standalone.unwrap_or(s.fill)
    };
    let red = to_color32(on_surface(&c.error));
    let green = to_color32(on_surface(&c.success));
    let fallback_bg = c.view.background.or(c.window.background);
    Palette {
        bg_window: to_color32(c.window.background.unwrap_or(native_theme::Color::rgb(1.0, 1.0, 1.0))),
        bg_card: to_color32(
            c.card
                .background
                .or(fallback_bg)
                .unwrap_or_else(|| native_theme::Color::rgb(1.0, 1.0, 1.0)),
        ),
        separator: to_color32(
            c.window
                .divider
                .or(c.window.border)
                .unwrap_or_else(|| native_theme::Color::rgb(0.8, 0.8, 0.8)),
        ),
        label: to_color32(
            c.window
                .foreground
                .unwrap_or_else(|| native_theme::Color::rgb(0.0, 0.0, 0.0)),
        ),
        label_secondary: to_color32(
            c.window
                .foreground_muted
                .unwrap_or_else(|| native_theme::Color::rgb(0.4, 0.4, 0.4)),
        ),
        accent: to_color32(c.accent.fill),
        accent_text: to_color32(c.accent.standalone.unwrap_or(c.accent.fill)),
        red: to_color32(on_surface(&c.error)),
        green: to_color32(on_surface(&c.success)),
        amber: to_color32(on_surface(&c.warning)),
        bg_danger: ui_theme::tint_over(red, window_bg, 24),
        text_danger: ui_theme::ensure_contrast(red, ui_theme::tint_over(red, window_bg, 24), 4.5),
        bg_success: ui_theme::tint_over(green, window_bg, 24),
        text_success: ui_theme::ensure_contrast(green, ui_theme::tint_over(green, window_bg, 24), 4.5),
        bg_info: if ui_theme::relative_luminance(window_bg) > 0.5 {
            ui_theme::tint_over(accent, eframe::egui::Color32::WHITE, 24)
        } else {
            ui_theme::tint_over(accent, window_bg, 48)
        },
        border_info: accent,
        text_info: to_color32(
            c.window
                .foreground
                .unwrap_or_else(|| native_theme::Color::rgb(0.0, 0.0, 0.0)),
        ),
        user_bubble_bg: ui_theme::accent_surface_for_white(accent),
        user_bubble_fg: eframe::egui::Color32::WHITE,
        user_bubble_hit: eframe::egui::Color32::from_rgb(0xFF, 0xE5, 0x8F),
        logo_tip: if ui_theme::relative_luminance(window_bg) > 0.5 {
            eframe::egui::Color32::from_rgb(0x5A, 0x3A, 0x1E)
        } else {
            eframe::egui::Color32::from_rgb(0xD4, 0xA5, 0x7A)
        },
        danger_button_bg: ui_theme::accent_surface_for_white(red),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: eframe::egui::Color32) -> f64 {
        ui_theme::relative_luminance(c)
    }


    #[test]
    fn window_surface_matches_theme_window_background() {
        use native_theme_egui::Surface;
        for mode in [UiTheme::System, UiTheme::Win11Light, UiTheme::Default, UiTheme::Dark] {
            let atlas = build_atlas(mode).expect("atlas");
            let scheme = if mode == UiTheme::Dark {
                eframe::egui::Theme::Dark
            } else {
                eframe::egui::Theme::Light
            };
            let w = atlas.surface_frame(scheme, Surface::Window);
            let expected = palette_of(mode).bg_window;
            assert_eq!(w.fill, expected, "{mode:?}: Surface::Window fill must match theme window background");
        }
    }

    #[test]
    fn danger_button_has_aa_white_text_across_themes() {
        for mode in [UiTheme::System, UiTheme::Win11Light, UiTheme::Default, UiTheme::Dark] {
            let p = palette_of(mode);
            let ratio = ui_theme::contrast_ratio(eframe::egui::Color32::WHITE, p.danger_button_bg);
            assert!(ratio >= 4.5, "{mode:?}: white on danger_button_bg {ratio:.2}");
        }
    }

    #[test]
    fn checked_checkbox_cell_has_distinct_fill_and_legible_mark() {
        use native_theme_egui::NativeThemeUiExt;
        for mode in [UiTheme::System, UiTheme::Win11Light, UiTheme::Default, UiTheme::Dark] {
            let atlas = build_atlas(mode).expect("atlas");
            eframe::egui::__run_test_ui(|ui| {
                atlas.install(ui.ctx());
                let ufill = ui.native_scope(native_theme_egui::Role::Checkbox, native_theme_egui::RoleVariant::Normal, |ui| {
                    ui.style().visuals.widgets.inactive.bg_fill
                }).inner;
                let (cfill, mark) = ui.native_scope(native_theme_egui::Role::Checkbox, native_theme_egui::RoleVariant::Selected, |ui| {
                    (ui.style().visuals.widgets.inactive.bg_fill, ui.style().visuals.widgets.inactive.fg_stroke.color)
                }).inner;
                assert_ne!(cfill, ufill, "{mode:?}: checked fill must differ from unchecked");
                let ratio = ui_theme::contrast_ratio(mark, cfill);
                assert!(ratio >= 3.0, "{mode:?}: checkmark vs checked fill contrast {ratio}");
            });
        }
    }

    #[test]
    fn logo_tip_is_readable_on_card_across_themes() {
        for mode in [UiTheme::System, UiTheme::Win11Light, UiTheme::Default, UiTheme::Dark] {
            let p = palette_of(mode);
            let ratio = ui_theme::contrast_ratio(p.logo_tip, p.bg_card);
            assert!(ratio >= 3.0, "{mode:?} logo_tip contrast {ratio}");
        }
    }

    #[test]
    fn default_is_pastel_light() {
        let p = palette_of(UiTheme::Default);
        let [r, g, b, _] = p.bg_window.to_array();
        assert!((r as i32 - 0xFF).abs() <= 2);
        assert!((g as i32 - 0xFF).abs() <= 2);
        assert!((b as i32 - 0xC5).abs() <= 2);
        let [r, g, b, _] = p.label.to_array();
        assert!((r as i32 - 0x2B).abs() <= 2);
        assert!((g as i32 - 0x2B).abs() <= 2);
        assert!((b as i32 - 0x2B).abs() <= 2);
    }

    #[test]
    fn palettes_respect_scheme_luminance_order() {
        let dark = palette_of(UiTheme::Dark);
        assert!(luminance(dark.label) > luminance(dark.bg_window));
        let light = palette_of(UiTheme::Default);
        assert!(luminance(light.label) < luminance(light.bg_window));
    }

    #[test]
    fn system_palette_is_coherent() {
        let p = palette_of(UiTheme::System);
        let (l_text, l_bg) = (luminance(p.label), luminance(p.bg_window));
        let ratio = if l_text > l_bg {
            (l_text + 0.05) / (l_bg + 0.05)
        } else {
            (l_bg + 0.05) / (l_text + 0.05)
        };
        assert!(ratio > 4.5, "system text/bg contrast {ratio:.2}");
    }

    #[test]
    fn accent_is_saturated() {
        for mode in [UiTheme::System, UiTheme::Default, UiTheme::Dark, UiTheme::Win11Light] {
            let p = palette_of(mode);
            let [r, g, b, _] = p.accent.to_array();
            let mx = r.max(g).max(b) as f64 / 255.0;
            let mn = r.min(g).min(b) as f64 / 255.0;
            assert!(mx - mn > 0.15, "{mode:?} accent looks gray: {r},{g},{b}");
        }
    }

    #[test]
    fn all_modes_pass_aa() {
        for mode in [UiTheme::System, UiTheme::Default, UiTheme::Dark, UiTheme::Win11Light] {
            let p = palette_of(mode);
            for bg in [p.bg_window, p.bg_card] {
                assert!(
                    ui_theme::contrast_ratio(p.label, bg) >= 4.5,
                    "{mode:?} label on {bg:?}"
                );
                assert!(
                    ui_theme::contrast_ratio(p.label_secondary, bg) >= 4.5,
                    "{mode:?} secondary on {bg:?}"
                );
            }
            let rd = ui_theme::contrast_ratio(p.text_danger, p.bg_danger);
            assert!(rd >= 4.5, "{mode:?} danger {rd:.2} ({:?} on {:?})", p.text_danger, p.bg_danger);
            let rs = ui_theme::contrast_ratio(p.text_success, p.bg_success);
            assert!(rs >= 4.5, "{mode:?} success {rs:.2} ({:?} on {:?})", p.text_success, p.bg_success);
            assert!(ui_theme::contrast_ratio(p.text_info, p.bg_info) >= 4.5);
            assert!(ui_theme::contrast_ratio(p.user_bubble_fg, p.user_bubble_bg) >= 4.5);
            assert!(ui_theme::contrast_ratio(p.user_bubble_hit, p.user_bubble_bg) >= 4.5);
            if matches!(mode, UiTheme::Win11Light | UiTheme::Default) {
                let [r, g, b, _] = p.bg_info.to_array();
                assert!(b > r, "{mode:?} bg_info should be blue-tinted, got {r},{g},{b}");
            }
        }
    }
}
