//! Segmentation: pyannote powerset decode + frame-mask -> time regions.
//! Pure logic except the thin ONNX runner, which lives in `mod.rs`.
//!
//! Constants match the pyannote-segmentation-3.0 model card / sherpa-onnx:
//! 10 s windows @16 kHz -> 589 frames x 7 powerset classes for up to 3 local
//! speakers; min_duration_on 0.3 s, min_duration_off 0.5 s
//! (offline-speaker-diarization.h).

use crate::error::{Error, Result};

pub const SAMPLE_RATE: usize = 16_000;
pub const WINDOW_SAMPLES: usize = 160_000; // 10 s
pub const FRAMES_PER_WINDOW: usize = 589;
pub const NUM_CLASSES: usize = 7;
pub const LOCAL_SPEAKERS: usize = 3;

pub const MIN_DURATION_ON_S: f64 = 0.3;
pub const MIN_DURATION_OFF_S: f64 = 0.5;

pub fn frame_duration_s() -> f64 {
    (WINDOW_SAMPLES as f64 / SAMPLE_RATE as f64) / FRAMES_PER_WINDOW as f64
}

/// Powerset class index -> which of the 3 local speakers are active.
/// Class order per pyannote: none, s0, s1, s2, s0+s1, s0+s2, s1+s2.
pub fn powerset_active(class: usize) -> &'static [u8] {
    match class {
        0 => &[],
        1 => &[0],
        2 => &[1],
        3 => &[2],
        4 => &[0, 1],
        5 => &[0, 2],
        6 => &[1, 2],
        _ => &[],
    }
}

/// Argmax each frame's 7 logits into a bitmask (bit i = local speaker i active).
/// `logits.len()` must be a multiple of NUM_CLASSES.
pub fn decode_powerset(logits: &[f32]) -> Result<Vec<u8>> {
    if logits.len() % NUM_CLASSES != 0 {
        return Err(Error::Device(format!(
            "segmentation output length {} not a multiple of {NUM_CLASSES}",
            logits.len()
        )));
    }
    Ok(logits
        .chunks_exact(NUM_CLASSES)
        .map(|frame| {
            let (best, _) = frame
                .iter()
                .enumerate()
                .fold((0usize, f32::NEG_INFINITY), |(bi, bv), (i, &v)| {
                    if v > bv { (i, v) } else { (bi, bv) }
                });
            powerset_active(best).iter().fold(0u8, |acc, &s| acc | (1 << s))
        })
        .collect())
}

/// Contiguous active runs for one local speaker, with pyannote's duration
/// rules: gaps shorter than `min_off` are bridged, runs shorter than `min_on`
/// are dropped. Returns (start_s, end_s) pairs, clipped to `total_s`.
pub fn mask_to_regions(
    masks: &[u8],
    speaker_bit: u8,
    min_on_s: f64,
    min_off_s: f64,
    total_s: f64,
) -> Vec<(f64, f64)> {
    let fd = frame_duration_s();
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut start: Option<f64> = None;
    for (i, &m) in masks.iter().enumerate() {
        let active = m & (1 << speaker_bit) != 0;
        let t = i as f64 * fd;
        match (active, start) {
            (true, None) => start = Some(t),
            (false, Some(s)) => {
                runs.push((s, t));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        runs.push((s, masks.len() as f64 * fd));
    }

    // Bridge short gaps.
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in runs {
        if let Some(last) = merged.last_mut() {
            if s - last.1 < min_off_s {
                last.1 = e;
                continue;
            }
        }
        merged.push((s, e));
    }
    // Drop too-short runs, clip to audio length.
    merged
        .into_iter()
        .filter(|(s, e)| e - s >= min_on_s)
        .map(|(s, e)| (s, e.min(total_s)))
        .filter(|(s, e)| e > s)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powerset_mapping_is_pyannote_order() {
        assert_eq!(powerset_active(0), &[] as &[u8]);
        assert_eq!(powerset_active(1), &[0]);
        assert_eq!(powerset_active(2), &[1]);
        assert_eq!(powerset_active(3), &[2]);
        assert_eq!(powerset_active(4), &[0, 1]);
        assert_eq!(powerset_active(5), &[0, 2]);
        assert_eq!(powerset_active(6), &[1, 2]);
    }

    #[test]
    fn decode_argmax_to_bitmask() {
        // frame 1: class 1 wins (s0); frame 2: class 6 wins (s1+s2); frame 3: class 0.
        let mut logits = vec![0.0f32; 3 * NUM_CLASSES];
        logits[NUM_CLASSES + 1] = 5.0; // frame 1 -> class 1
        logits[2 * NUM_CLASSES + 6] = 9.0; // frame 2 -> class 6
        let masks = decode_powerset(&logits).unwrap();
        assert_eq!(masks, vec![0b000, 0b001, 0b110]);
    }

    #[test]
    fn decode_rejects_bad_length() {
        assert!(decode_powerset(&[0.0; 8]).is_err());
    }

    #[test]
    fn regions_bridge_short_gaps_and_drop_short_runs() {
        let fd = frame_duration_s();
        // 60 frames active, 10 inactive (gap 0.17s < min_off), 60 active,
        // then 300 inactive, then 5 active (0.08s < min_on -> dropped).
        let mut masks = vec![1u8; 60];
        masks.extend(vec![0; 10]);
        masks.extend(vec![1u8; 60]);
        masks.extend(vec![0u8; 300]);
        masks.extend(vec![1u8; 5]);
        let total = masks.len() as f64 * fd;
        let regions = mask_to_regions(&masks, 0, MIN_DURATION_ON_S, MIN_DURATION_OFF_S, total);
        assert_eq!(regions.len(), 1);
        assert!((regions[0].0 - 0.0).abs() < 1e-9);
        assert!((regions[0].1 - 130.0 * fd).abs() < 1e-9, "got {:?}", regions);
    }

    #[test]
    fn regions_split_on_long_gaps() {
        let fd = frame_duration_s();
        let mut masks = vec![1u8; 40];
        masks.extend(vec![0u8; 60]); // 1.0 s gap > min_off
        masks.extend(vec![1u8; 40]);
        let total = masks.len() as f64 * fd;
        let regions = mask_to_regions(&masks, 0, MIN_DURATION_ON_S, MIN_DURATION_OFF_S, total);
        assert_eq!(regions.len(), 2);
        assert!((regions[1].0 - 100.0 * fd).abs() < 1e-9);
    }
}
