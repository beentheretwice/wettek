//! Embedding helpers: fbank features (knf-rs) + vector math.
//! The CAMPPlus ONNX call itself lives in `mod.rs` next to the other session.

use crate::error::{Error, Result};

/// fbank features: 80 mel bins, 25 ms / 10 ms frames, CMN — our pure-Rust
/// kaldi-compatible implementation (see fbank.rs). Returns (frames, bins, data).
pub fn fbank_features(samples: &[f32]) -> Result<(usize, usize, Vec<f32>)> {
    super::fbank::compute(samples)
}

/// In-place L2 normalization; zero vectors are left untouched.
pub fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>().sqrt();
    if norm > 0.0 {
        let inv = (1.0 / norm) as f32;
        for x in v.iter_mut() {
            *x *= inv;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_unit_length() {
        let mut v = vec![3.0f32, 4.0];
        l2_normalize(&mut v);
        assert!((v[0] - 0.6).abs() < 1e-6);
        assert!((v[1] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn normalize_zero_is_noop() {
        let mut v = vec![0.0f32; 4];
        l2_normalize(&mut v);
        assert_eq!(v, vec![0.0; 4]);
    }

    #[test]
    fn fbank_shape_for_one_second() {
        // 1 s of 440 Hz at 16 kHz -> ~97-100 frames of 80 bins.
        let samples: Vec<f32> = (0..16_000)
            .map(|i| (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 16_000.0).sin() * 0.3)
            .collect();
        let (rows, cols, flat) = fbank_features(&samples).unwrap();
        assert_eq!(cols, 80);
        assert!((90..=101).contains(&rows), "rows {rows}");
        assert_eq!(flat.len(), rows * cols);
        assert!(flat.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn fbank_rejects_tiny_input() {
        assert!(fbank_features(&[0.0; 100]).is_err());
    }
}
