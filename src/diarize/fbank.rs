//! Pure-Rust kaldi-compatible fbank (replaces the bindgen-dependent knf-rs,
//! per the no-heavy-toolchain supply-chain policy). Verified against the
//! reference `kaldi-native-fbank` python package via tests/fixtures/fbank_ref.json.
//!
//! Kaldi defaults, as used by sherpa-onnx speaker embedding:
//! 16 kHz, 25 ms window (400 samples), 10 ms shift (160), snip_edges=true,
//! per-frame DC removal, pre-emphasis 0.97, Povey window (hanning^0.85),
//! 512-point FFT, power spectrum, 80 HTK-mel triangular bins 20 Hz..8 kHz,
//! natural log with epsilon floor, input scaled to int16 range, and
//! per-utterance mean normalization (CMN) applied at the end.

use std::sync::OnceLock;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

use crate::error::{Error, Result};

const SAMPLE_RATE: usize = 16_000;
const WINDOW_LEN: usize = 400; // 25 ms
const WINDOW_SHIFT: usize = 160; // 10 ms
const FFT_LEN: usize = 512;
const NUM_BINS: usize = 80;
const LOW_FREQ: f64 = 20.0;
const HIGH_FREQ: f64 = SAMPLE_RATE as f64 / 2.0;
const PREEMPH: f32 = 0.97;
/// kaldi works on int16-scale waveforms.
const INT16_SCALE: f32 = 32768.0;

struct FbankCore {
    window: Vec<f32>,          // povey window, WINDOW_LEN
    mel_filters: Vec<(usize, Vec<f32>)>, // (first fft bin, weights) per mel bin
}

fn htk_mel(f: f64) -> f64 {
    1127.0 * (1.0 + f / 700.0).ln()
}

fn build_core() -> FbankCore {
    // Povey window: hanning^0.85.
    let window: Vec<f32> = (0..WINDOW_LEN)
        .map(|i| {
            let h = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (WINDOW_LEN - 1) as f64).cos();
            h.powf(0.85) as f32
        })
        .collect();

    // Triangular mel filters over FFT-bin frequencies (kaldi GetMelBanks).
    let num_fft_bins = FFT_LEN / 2 + 1;
    let fft_bin_width = SAMPLE_RATE as f64 / FFT_LEN as f64;
    let mel_low = htk_mel(LOW_FREQ);
    let mel_high = htk_mel(HIGH_FREQ);
    let mel_points: Vec<f64> = (0..NUM_BINS + 2)
        .map(|i| mel_low + (mel_high - mel_low) * i as f64 / (NUM_BINS + 1) as f64)
        .collect();

    let mut mel_filters = Vec::with_capacity(NUM_BINS);
    for b in 0..NUM_BINS {
        let (left, center, right) = (mel_points[b], mel_points[b + 1], mel_points[b + 2]);
        let mut first_bin = num_fft_bins;
        let mut weights = Vec::new();
        for (j, w) in weights_iter(num_fft_bins, fft_bin_width, left, center, right).enumerate() {
            if w > 0.0 {
                if first_bin == num_fft_bins {
                    first_bin = j;
                }
                weights.push(w as f32);
            } else if first_bin != num_fft_bins {
                break;
            }
        }
        mel_filters.push((first_bin, weights));
    }
    FbankCore { window, mel_filters }
}

fn weights_iter(
    num_fft_bins: usize,
    fft_bin_width: f64,
    left: f64,
    center: f64,
    right: f64,
) -> impl Iterator<Item = f64> {
    (0..num_fft_bins).map(move |j| {
        let freq = fft_bin_width * j as f64;
        let mel = htk_mel(freq);
        if mel <= left || mel >= right {
            0.0
        } else if mel <= center {
            (mel - left) / (center - left)
        } else {
            (right - mel) / (right - center)
        }
    })
}

fn core() -> &'static FbankCore {
    static CORE: OnceLock<FbankCore> = OnceLock::new();
    CORE.get_or_init(build_core)
}

/// Compute CMN-normalized fbank. Returns (num_frames, NUM_BINS, row-major data).
pub fn compute(samples: &[f32]) -> Result<(usize, usize, Vec<f32>)> {
    if samples.len() < WINDOW_LEN {
        return Err(Error::Device(format!(
            "audio chunk too short for fbank: {} samples",
            samples.len()
        )));
    }
    let core = core();
    let num_frames = 1 + (samples.len() - WINDOW_LEN) / WINDOW_SHIFT;

    let fft = {
        let mut planner = FftPlanner::new();
        planner.plan_fft_forward(FFT_LEN)
    };
    let num_fft_bins = FFT_LEN / 2 + 1;
    let mut out = vec![0.0f32; num_frames * NUM_BINS];
    let mut buf = vec![Complex32::ZERO; FFT_LEN];

    for f in 0..num_frames {
        let start = f * WINDOW_SHIFT;
        let frame = &samples[start..start + WINDOW_LEN];

        // Kaldi ExtractWindow order: int16 scale, per-frame DC removal,
        // THEN pre-emphasis, THEN window.
        let mean = frame.iter().sum::<f32>() / WINDOW_LEN as f32;
        let mut windowed = [0.0f32; WINDOW_LEN];
        for i in 0..WINDOW_LEN {
            windowed[i] = (frame[i] - mean) * INT16_SCALE;
        }
        // Pre-emphasis (backwards so it uses pre-emphasis-source values).
        for i in (1..WINDOW_LEN).rev() {
            windowed[i] -= PREEMPH * windowed[i - 1];
        }
        windowed[0] *= 1.0 - PREEMPH;
        for i in 0..WINDOW_LEN {
            windowed[i] *= core.window[i];
        }

        buf.fill(Complex32::ZERO);
        for (i, &w) in windowed.iter().enumerate() {
            buf[i] = Complex32::new(w, 0.0);
        }
        fft.process(&mut buf);

        // Power spectrum -> mel energies -> log.
        let power: Vec<f32> = buf[..num_fft_bins].iter().map(|c| c.norm_sqr()).collect();
        for (b, (first, weights)) in core.mel_filters.iter().enumerate() {
            let mut e = 0.0f32;
            for (k, &w) in weights.iter().enumerate() {
                e += w * power[first + k];
            }
            out[f * NUM_BINS + b] = e.max(f32::EPSILON).ln();
        }
    }

    // Per-utterance CMN (per bin), matching knf-rs behavior.
    for b in 0..NUM_BINS {
        let mean = (0..num_frames).map(|f| out[f * NUM_BINS + b]).sum::<f32>() / num_frames as f32;
        for f in 0..num_frames {
            out[f * NUM_BINS + b] -= mean;
        }
    }
    Ok((num_frames, NUM_BINS, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Fixture {
        samples: Vec<f32>,
        num_frames: usize,
        num_bins: usize,
        fbank_cmn: Vec<f32>,
    }

    /// Must match the reference kaldi-native-fbank output within tolerance.
    #[test]
    fn matches_kaldi_reference() {
        let fx: Fixture =
            serde_json::from_str(include_str!("../../tests/fixtures/fbank_ref.json")).unwrap();
        let (frames, bins, data) = compute(&fx.samples).unwrap();
        assert_eq!(frames, fx.num_frames, "frame count");
        assert_eq!(bins, fx.num_bins, "bin count");
        assert_eq!(data.len(), fx.fbank_cmn.len());
        let (argmax, max_diff) = data
            .iter()
            .zip(fx.fbank_cmn.iter())
            .map(|(a, b)| (a - b).abs())
            .enumerate()
            .fold((0usize, 0.0f32), |(bi, bv), (i, d)| if d > bv { (i, d) } else { (bi, bv) });
        let (frame, bin) = (argmax / fx.num_bins, argmax % fx.num_bins);
        // Raw (non-CMN) reference energy at that point, recomputed from the
        // fixture by undoing CMN is overkill; report our value instead.
        assert!(
            max_diff < 0.15,
            "max diff vs kaldi reference: {max_diff} at frame {frame} bin {bin} (ours: {})",
            data[argmax]
        );
    }

    #[test]
    fn rejects_short_input() {
        assert!(compute(&[0.0; 100]).is_err());
    }

    #[test]
    fn frame_count_snip_edges() {
        // 8000 samples: 1 + (8000-400)/160 = 48 frames.
        let (frames, _, _) = compute(&vec![0.01f32; 8000]).unwrap();
        assert_eq!(frames, 48);
    }
}
