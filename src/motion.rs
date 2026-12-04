//! Motion per the apple-design skill: restrained, meaningful, and OFF when the
//! OS requests reduced motion (Apple principle: accessibility is not optional).

/// Windows "Show animations" setting (SPI_GETCLIENTAREAANIMATION). Cached;
/// defaults to true when unavailable.
pub fn animations_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(detect_animations_enabled)
}

#[cfg(windows)]
fn detect_animations_enabled() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut value: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            &mut value as *mut i32 as *mut core::ffi::c_void,
            0,
        )
    };
    if ok == 0 { true } else { value != 0 }
}

#[cfg(not(windows))]
fn detect_animations_enabled() -> bool {
    true
}

/// ease-out cubic: fast start, gentle settle (Apple's default feel for
/// non-gesture transitions).
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// VU-meter smoothing: instant attack, exponential decay. Pure, per-frame.
pub fn meter_step(displayed: f32, target: f32) -> f32 {
    if target >= displayed { target } else { displayed * 0.86 + target * 0.14 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_cubic_shape() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5, "front-loaded");
        assert!(ease_out_cubic(0.5) < 1.0);
        assert_eq!(ease_out_cubic(2.0), 1.0, "clamped");
    }

    #[test]
    fn meter_attacks_instantly_decays_smoothly() {
        assert_eq!(meter_step(0.1, 0.8), 0.8, "attack is instant");
        let d = meter_step(0.8, 0.0);
        assert!(d < 0.8 && d > 0.5, "decay is gradual: {d}");
        // Converges toward target.
        let mut v = 0.8;
        for _ in 0..60 {
            v = meter_step(v, 0.0);
        }
        assert!(v < 0.01);
    }
}
