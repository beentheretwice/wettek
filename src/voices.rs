//! Voice enrollment: local store of speaker embeddings (%APPDATA%/wettek/voices.json)
//! and cosine matching of diarization clusters against enrolled voices.
//! Pure matching logic is unit-tested; the store is plain JSON.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::diarize::cluster::cosine_distance;
use crate::error::{Error, Result};

/// Same-speaker cosine-similarity floor for naming a cluster after an
/// enrolled voice (1 - cosine_distance). Tunable; verification models
/// typically threshold same-speaker around 0.35-0.55.
pub const MATCH_THRESHOLD: f64 = 0.45;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrolledVoice {
    pub name: String,
    pub embedding: Vec<f32>,
    #[serde(default)]
    pub samples: u32,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VoiceStore {
    pub voices: Vec<EnrolledVoice>,
}

pub fn voices_path() -> PathBuf {
    let base = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    base.join("WettekNotes").join("voices.json")
}

impl VoiceStore {
    pub fn load() -> Self {
        Self::load_from(&voices_path())
    }

    pub fn load_from(path: &std::path::Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = voices_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| Error::Device(format!("voices serialize: {e}")))?;
        fs::write(&path, json)?;
        Ok(())
    }

    /// Add a sample embedding; re-enrolling the same name updates the
    /// running average (properly weighted by prior sample count).
    pub fn enroll(&mut self, name: &str, embedding: Vec<f32>) {
        let norm = l2(&embedding);
        let unit: Vec<f32> = embedding.iter().map(|x| x / norm).collect();
        if let Some(v) = self.voices.iter_mut().find(|v| v.name == name) {
            let n = v.samples.max(1) as f32;
            let avg: Vec<f32> = v
                .embedding
                .iter()
                .zip(unit.iter())
                .map(|(a, b)| ((a * n) + b) / (n + 1.0))
                .collect();
            let norm = l2(&avg);
            v.embedding = avg.iter().map(|x| x / norm).collect();
            v.samples += 1;
        } else {
            self.voices.push(EnrolledVoice {
                name: name.to_string(),
                embedding: unit,
                samples: 1,
                created_at: chrono::Local::now().to_rfc3339(),
            });
        }
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.voices.len();
        self.voices.retain(|v| v.name != name);
        self.voices.len() != before
    }

    /// Best enrolled match for an embedding, if similarity clears the threshold.
    pub fn best_match(&self, embedding: &[f32]) -> Option<String> {
        let norm = l2(embedding);
        if norm == 0.0 {
            return None;
        }
        let unit: Vec<f32> = embedding.iter().map(|x| x / norm).collect();
        let mut best: Option<(String, f64)> = None;
        for v in &self.voices {
            let sim = 1.0 - cosine_distance(&unit, &v.embedding);
            if sim >= MATCH_THRESHOLD && best.as_ref().map(|(_, b)| sim > *b).unwrap_or(true) {
                best = Some((v.name.clone(), sim));
            }
        }
        best.map(|(name, _)| name)
    }

    /// Name each cluster centroid after the best enrolled voice (if any).
    pub fn name_clusters(&self, centroids: &[(u32, Vec<f32>)]) -> std::collections::HashMap<u32, String> {
        centroids
            .iter()
            .filter_map(|(id, emb)| self.best_match(emb).map(|name| (*id, name)))
            .collect()
    }
}

fn l2(v: &[f32]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>().sqrt()
}

/// Weighted-average, L2-normalized centroid of a cluster's embeddings.
pub fn centroid(embeddings: &[Vec<f32>]) -> Option<Vec<f32>> {
    if embeddings.is_empty() {
        return None;
    }
    let dim = embeddings[0].len();
    let mut acc = vec![0.0f32; dim];
    for e in embeddings {
        for (i, x) in e.iter().enumerate() {
            acc[i] += x;
        }
    }
    let n = embeddings.len() as f32;
    let mut c: Vec<f32> = acc.iter().map(|x| x / n).collect();
    let norm = l2(&c);
    if norm == 0.0 {
        return None;
    }
    for x in c.iter_mut() {
        *x /= norm;
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(v: &[f32]) -> Vec<f32> {
        let n = l2(v);
        v.iter().map(|x| x / n).collect()
    }

    #[test]
    fn enroll_averages_and_normalizes() {
        let mut s = VoiceStore::default();
        s.enroll("Ahmed", unit(&[1.0, 0.0, 0.0]));
        s.enroll("Ahmed", unit(&[0.0, 1.0, 0.0]));
        let v = &s.voices[0];
        assert_eq!(v.samples, 2);
        let n = l2(&v.embedding);
        assert!((n - 1.0).abs() < 1e-5, "unit norm: {n}");
        assert!((v.embedding[0] - v.embedding[1]).abs() < 1e-5, "averaged");
    }

    #[test]
    fn best_match_respects_threshold() {
        let mut s = VoiceStore::default();
        s.enroll("Ahmed", unit(&[1.0, 0.0, 0.0]));
        s.enroll("Sara", unit(&[0.0, 1.0, 0.0]));
        assert_eq!(s.best_match(&unit(&[0.98, 0.02, 0.0])).as_deref(), Some("Ahmed"));
        assert_eq!(s.best_match(&unit(&[0.0, 0.98, 0.02])).as_deref(), Some("Sara"));
        assert_eq!(s.best_match(&unit(&[0.4, 0.4, 0.83])), None, "below threshold for both");
        assert_eq!(s.best_match(&[0.0, 0.0, 0.0]), None, "zero vector");
    }

    #[test]
    fn name_clusters_maps_only_confident_matches() {
        let mut s = VoiceStore::default();
        s.enroll("Ahmed", unit(&[1.0, 0.0]));
        let named = s.name_clusters(&[(7, unit(&[1.0, 0.01])), (8, unit(&[0.0, 1.0]))]);
        assert_eq!(named.get(&7).map(String::as_str), Some("Ahmed"));
        assert!(!named.contains_key(&8));
    }

    #[test]
    fn centroid_averages_and_normalizes() {
        let c = centroid(&[unit(&[1.0, 0.0]), unit(&[0.0, 1.0])]).unwrap();
        assert!((l2(&c) - 1.0).abs() < 1e-5);
        assert!((c[0] - c[1]).abs() < 1e-4);
        assert!(centroid(&[]).is_none());
    }

    #[test]
    fn store_roundtrip_and_remove() {
        let dir = std::env::temp_dir().join(format!("wettek-voices-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("voices.json");
        let mut s = VoiceStore::default();
        s.enroll("Ahmed", vec![1.0, 0.0]);
        fs::write(&p, serde_json::to_string(&s).unwrap()).unwrap();
        let mut back = VoiceStore::load_from(&p);
        assert_eq!(back.voices.len(), 1);
        assert!(back.remove("Ahmed"));
        assert!(!back.remove("Ahmed"));
        fs::remove_dir_all(&dir).ok();
    }
}
