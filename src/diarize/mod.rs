

pub mod cluster;
mod embed;
mod fbank;
pub mod segment;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::session::Session;
use ort::value::Tensor;

use crate::error::{Error, Result};
use crate::transcript::{Segment, SpeakerSpan};

use segment::{FRAMES_PER_WINDOW, WINDOW_SAMPLES};

/// Default agglomerative threshold (sherpa-onnx FastClustering default).
pub const CLUSTER_THRESHOLD: f64 = 0.5;
/// Regions longer than this are split so each embedding covers <= 10 s.
const MAX_CHUNK_S: f64 = 10.0;

/// Path of the ONNX Runtime shared library (a *library*, fetched by
/// tools/get-models.ps1 from NuGet — no executables, per supply-chain policy).
fn onnxruntime_dll() -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::env::var_os("WETTEK_ORT_DLL")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    candidates.push(PathBuf::from("tools").join("models").join("onnxruntime.dll"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("onnxruntime.dll"));
            candidates.push(dir.join("tools").join("models").join("onnxruntime.dll"));
            candidates.push(dir.join("..").join("..").join("tools").join("models").join("onnxruntime.dll"));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| Error::Device("onnxruntime.dll not found: run tools/get-models.ps1".into()))
}

pub fn selected_ep() -> parakeet_rs::ExecutionProvider {
    #[cfg(feature = "gpu-spike")]
    {
        match std::env::var("WETTEK_ASR_EP").as_deref() {
            Ok("directml") => return parakeet_rs::ExecutionProvider::DirectML,
            Ok("openvino") => return parakeet_rs::ExecutionProvider::OpenVINO,
            _ => {}
        }
    }
    parakeet_rs::ExecutionProvider::Cpu
}

pub fn onnx_env() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<ort::environment::Environment> = OnceLock::new();
    if let Some(env) = ENV.get() {
        return Ok(env);
    }
    let dll = onnxruntime_dll()?;
    let env = ort::init_from(&dll)
        .map_err(|e| Error::Device(format!("load {}: {e}", dll.display())))?
        .with_telemetry(false)
        .build()
        .map_err(|e| Error::Device(format!("onnx env: {e}")))?;

    Ok(ENV.get_or_init(|| env))
}

/// Locate tools/models next to the exe (installed) or in cwd (development).
pub fn find_models_dir() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("tools").join("models")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("tools").join("models"));
            candidates.push(dir.join("..").join("..").join("tools").join("models"));
        }
    }
    candidates.into_iter().find(|d| {
        d.join("pyannote-segmentation-3-0.onnx").is_file()
            && d.join("3dspeaker_campplus_en.onnx").is_file()
            && d.join("onnxruntime.dll").is_file()
    })
}

pub fn models_present() -> bool {
    find_models_dir().is_some()
}

enum SegBackend {
    Sortformer(Box<parakeet_rs::sortformer::Sortformer>),
    Legacy(Session),
}

pub struct Diarizer {
    seg: SegBackend,
    emb: Session,
}

impl Diarizer {
    pub fn load(models_dir: &Path) -> Result<Self> {
        Self::load_with_embedding(models_dir, "3dspeaker_campplus_en.onnx")
    }

    pub fn load_with_embedding(models_dir: &Path, emb_file: &str) -> Result<Self> {
        let env = onnx_env()?;
        let sf_path = models_dir.join("nemotron3_diar_v3.mm-int8.onnx");
        let seg: SegBackend = if sf_path.is_file() {
            let cfg = parakeet_rs::ExecutionConfig::new()
                .with_environment(env.clone())
                .with_execution_provider(selected_ep())
                .with_intra_threads(2);
            let sf = parakeet_rs::sortformer::Sortformer::with_config(
                &sf_path,
                Some(cfg),
                parakeet_rs::sortformer::DiarizationConfig::default(),
            )
            .map_err(|e| Error::Device(format!("load sortformer: {e}")))?;
            SegBackend::Sortformer(Box::new(sf))
        } else {
            SegBackend::Legacy(
                Session::builder(env)
                    .and_then(|mut b| b.commit_from_file(models_dir.join("pyannote-segmentation-3-0.onnx")))
                    .map_err(|e| Error::Device(format!("load segmentation model: {e}")))?,
            )
        };
        let emb = Session::builder(env)
            .and_then(|mut b| b.commit_from_file(models_dir.join(emb_file)))
            .map_err(|e| Error::Device(format!("load embedding model: {e}")))?;
        Ok(Self { seg, emb })
    }

    /// Diarize 16 kHz mono f32 samples. `num_speakers` forces a cluster
    /// count; `voices` optionally names clusters after enrolled voices.
    pub fn diarize(
        &mut self,
        samples: &[f32],
        num_speakers: Option<usize>,
        voices: Option<&crate::voices::VoiceStore>,
        log: &mut dyn FnMut(String),
    ) -> Result<DiarizeOutcome> {
        self.diarize_with_threshold(samples, CLUSTER_THRESHOLD, num_speakers, voices, log)
    }

    pub fn diarize_with_threshold(
        &mut self,
        samples: &[f32],
        threshold: f64,
        num_speakers: Option<usize>,
        voices: Option<&crate::voices::VoiceStore>,
        log: &mut dyn FnMut(String),
    ) -> Result<DiarizeOutcome> {
        if matches!(self.seg, SegBackend::Sortformer(_)) {
            return self.diarize_sortformer(samples, voices, log);
        }
        if samples.is_empty() {
            return Ok(DiarizeOutcome { spans: Vec::new(), names: HashMap::new() });
        }
        let total_s = samples.len() as f64 / segment::SAMPLE_RATE as f64;

        let mut masks: Vec<u8> = Vec::new();
        let mut window_frame_ranges: Vec<(usize, usize)> = Vec::new();
        let n_windows = samples.len().div_ceil(WINDOW_SAMPLES);
        for w in 0..n_windows {
            let start = w * WINDOW_SAMPLES;
            let end = (start + WINDOW_SAMPLES).min(samples.len());
            let mut window = vec![0.0f32; WINDOW_SAMPLES];
            window[..end - start].copy_from_slice(&samples[start..end]);
            let logits = self.run_segmentation(&window)?;
            let mut frame_masks = segment::decode_powerset(&logits)?;
            debug_assert_eq!(frame_masks.len(), FRAMES_PER_WINDOW);
            let f0 = masks.len();
            masks.append(&mut frame_masks);
            window_frame_ranges.push((f0, masks.len()));
        }

        let frame_dur = segment::frame_duration_s();
        let valid_frames = (total_s / frame_dur).ceil() as usize;
        masks.truncate(valid_frames.min(masks.len()));
        for r in &mut window_frame_ranges {
            r.0 = r.0.min(masks.len());
            r.1 = r.1.min(masks.len());
        }

        let frame_dur = segment::frame_duration_s();
        let mut chunks: Vec<(f64, f64)> = Vec::new();
        let mut chunk_keys: Vec<cluster::ChunkKey> = Vec::new();
        for w in 0..n_windows {
            let (wf0, wf1) = window_frame_ranges[w];
            let w_start = wf0 as f64 * frame_dur;
            let w_end = (wf1 as f64 * frame_dur).min(total_s);
            for bit in 0..segment::LOCAL_SPEAKERS as u8 {
                let regions = segment::mask_to_regions(
                    &masks[wf0..wf1],
                    bit,
                    segment::MIN_DURATION_ON_S,
                    segment::MIN_DURATION_OFF_S,
                    w_end - w_start,
                );
                for (s, e) in regions {
                    let (s, e) = (s + w_start, e + w_start);
                    let mut cs = s;
                    while cs < e - 1e-6 {
                        let ce = (cs + MAX_CHUNK_S).min(e);
                        let f0 = ((cs / frame_dur).round() as usize).max(wf0).min(wf1);
                        let f1 = ((ce / frame_dur).round() as usize).max(wf0).min(wf1);
                        let mut active = 0usize;
                        let mut clean = 0usize;
                        for &m in &masks[f0..f1] {
                            if m & (1 << bit) != 0 {
                                active += 1;
                                if m == (1 << bit) {
                                    clean += 1;
                                }
                            }
                        }
                        let mixed = active == 0 || clean * 5 < active * 3;
                        chunks.push((cs, ce));
                        let short = ce - cs < 1.5;
                        chunk_keys.push(cluster::ChunkKey { window: w, local_bit: bit, mixed, short });
                        cs = ce;
                    }
                }
            }
        }
        if chunks.is_empty() {
            return Ok(DiarizeOutcome { spans: Vec::new(), names: HashMap::new() });
        }
        let n_clean = chunk_keys.iter().filter(|k| !k.mixed && !k.short).count();
        let n_mixed = chunk_keys.iter().filter(|k| k.mixed).count();
        let n_short = chunk_keys.iter().filter(|k| k.short && !k.mixed).count();
        log(format!(
            "embedding {} speech chunks… ({} clean long, {} mixed, {} short)",
            chunks.len(),
            n_clean,
            n_mixed,
            n_short
        ));
        let mut embeddings: Vec<Vec<f32>> = Vec::with_capacity(chunks.len());
        let sr = segment::SAMPLE_RATE as f64;
        for &(s, e) in &chunks {
            let a = (s * sr) as usize;
            let b = ((e * sr) as usize).min(samples.len());
            embeddings.push(self.embed(&samples[a..b])?);
        }

        let labels = cluster::cluster_constrained(&chunk_keys, &embeddings, threshold, num_speakers);
        let mut spans: Vec<SpeakerSpan> = chunks
            .iter()
            .zip(labels.iter())
            .map(|(&(start, end), &speaker)| SpeakerSpan { start, end, speaker })
            .collect();
        spans.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        let mut names = display_names(&spans);
        if let (Some(store), false) = (voices, embeddings.is_empty()) {
            let mut by_cluster: HashMap<u32, Vec<Vec<f32>>> = HashMap::new();
            for (i, emb) in embeddings.iter().enumerate() {
                by_cluster.entry(labels[i]).or_default().push(emb.clone());
            }
            let centroids: Vec<(u32, Vec<f32>)> = by_cluster
                .into_iter()
                .filter_map(|(id, embs)| crate::voices::centroid(&embs).map(|c| (id, c)))
                .collect();
            for (id, name) in store.name_clusters(&centroids) {
                names.insert(id, name);
            }
        }
        Ok(DiarizeOutcome { spans, names })
    }

    /// Embed any 16 kHz mono audio (for voice enrollment).
    pub fn embed_samples(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        self.embed(samples)
    }

    fn diarize_sortformer(
        &mut self,
        samples: &[f32],
        voices: Option<&crate::voices::VoiceStore>,
        log: &mut dyn FnMut(String),
    ) -> Result<DiarizeOutcome> {
        if samples.is_empty() {
            return Ok(DiarizeOutcome { spans: Vec::new(), names: HashMap::new() });
        }
        let segs = match &mut self.seg {
            SegBackend::Sortformer(sf) => sf
                .diarize(samples.to_vec(), 16_000, 1)
                .map_err(|e| Error::Device(format!("sortformer diarize: {e}")))?,
            SegBackend::Legacy(_) => unreachable!(),
        };
        let mut spans: Vec<SpeakerSpan> = segs
            .into_iter()
            .map(|s| SpeakerSpan {
                start: s.start as f64 / 16_000.0,
                end: s.end as f64 / 16_000.0,
                speaker: s.speaker_id as u32,
            })
            .collect();
        spans.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        log(format!("sortformer diarization: {} spans", spans.len()));
        let mut names = display_names(&spans);
        if let Some(store) = voices {
            let mut by_cluster: HashMap<u32, Vec<f32>> = HashMap::new();
            for sp in &spans {
                let entry = by_cluster.entry(sp.speaker).or_default();
                if entry.len() < 30 * 16_000 {
                    let a = (sp.start * 16_000.0) as usize;
                    let b = ((sp.end * 16_000.0) as usize).min(samples.len());
                    if b > a {
                        entry.extend_from_slice(&samples[a..b]);
                    }
                }
            }
            let mut centroids = Vec::new();
            for (id, audio) in by_cluster {
                if audio.len() >= 16_000 / 2
                    && let Ok(emb) = self.embed(&audio)
                {
                    centroids.push((id, emb));
                }
            }
            for (id, name) in store.name_clusters(&centroids) {
                names.insert(id, name);
            }
        }
        Ok(DiarizeOutcome { spans, names })
    }

    fn run_segmentation(&mut self, window: &[f32]) -> Result<Vec<f32>> {
        debug_assert_eq!(window.len(), WINDOW_SAMPLES);
        let input = Tensor::from_array((vec![1, 1, WINDOW_SAMPLES as i64], window.to_vec()))
            .map_err(|e| Error::Device(format!("seg input: {e}")))?;
        let SegBackend::Legacy(seg) = &mut self.seg else {
            return Err(Error::Device("segmentation called on sortformer backend".into()));
        };
        let outputs = seg
            .run(ort::inputs!["x" => input])
            .map_err(|e| Error::Device(format!("segmentation run: {e}")))?;
        let (_shape, data) = outputs["y"]
            .try_extract_tensor::<f32>()
            .map_err(|e| Error::Device(format!("seg output: {e}")))?;
        Ok(data.to_vec())
    }

    fn embed(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        let (rows, cols, flat) = embed::fbank_features(samples)?;
        let input = Tensor::from_array((vec![1, rows as i64, cols as i64], flat))
            .map_err(|e| Error::Device(format!("emb input: {e}")))?;
        let input_name = self
            .emb
            .inputs()
            .first()
            .map(|i| i.name().to_string())
            .unwrap_or_else(|| "x".to_string());
        let output_name = self
            .emb
            .outputs()
            .first()
            .map(|o| o.name().to_string())
            .unwrap_or_else(|| "embedding".to_string());
        let outputs = self
            .emb
            .run(ort::inputs![input_name.as_str() => input])
            .map_err(|e| Error::Device(format!("embedding run: {e}")))?;
        let (_shape, data) = outputs[output_name.as_str()]
            .try_extract_tensor::<f32>()
            .map_err(|e| Error::Device(format!("emb output: {e}")))?;
        let mut v = data.to_vec();
        embed::l2_normalize(&mut v);
        Ok(v)
    }
}

/// What `diarize` returns: speaker spans plus cluster display names.
#[derive(Debug, Clone)]
pub struct DiarizeOutcome {
    pub spans: Vec<SpeakerSpan>,
    pub names: HashMap<u32, String>,
}

/// Cluster ids -> stable display names, numbered by first appearance.
pub fn display_names(spans: &[SpeakerSpan]) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    for s in spans {
        let n = map.len() + 1;
        map.entry(s.speaker).or_insert_with(|| format!("Speaker {n}"));
    }
    map
}

/// Label each ASR segment with the speaker whose span overlaps it most;
/// "Them" when diarization has no coverage (e.g. music).
pub fn assign_labels(
    segments: &[Segment],
    spans: &[SpeakerSpan],
    names: Option<&HashMap<u32, String>>,
) -> Vec<String> {
    let names = names.cloned().unwrap_or_else(|| display_names(spans));
    segments
        .iter()
        .map(|seg| {
            let mut best: Option<(u32, f64)> = None;
            for sp in spans {
                let overlap = seg.end.min(sp.end) - seg.start.max(sp.start);
                if overlap > 0.0 && best.map(|(_, b)| overlap > b).unwrap_or(true) {
                    best = Some((sp.speaker, overlap));
                }
            }
            match best {
                Some((id, _)) => names.get(&id).cloned().unwrap_or_else(|| format!("Speaker {}", id + 1)),
                None => "Them".to_string(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: f64) -> Segment {
        Segment { start, end, text: "x".into(), words: vec![] }
    }

    #[test]
    fn labels_by_max_overlap_and_stable_names() {
        let spans = vec![
            SpeakerSpan { start: 0.0, end: 5.0, speaker: 7 },
            SpeakerSpan { start: 5.0, end: 9.0, speaker: 3 },
            SpeakerSpan { start: 9.0, end: 12.0, speaker: 7 },
        ];
        let labels = assign_labels(&[seg(1.0, 4.0), seg(5.5, 8.0), seg(8.5, 11.0)], &spans, None);
        assert_eq!(labels, vec!["Speaker 1", "Speaker 2", "Speaker 1"]);
    }

    #[test]
    fn uncovered_segment_falls_back_to_them() {
        let spans = vec![SpeakerSpan { start: 0.0, end: 2.0, speaker: 0 }];
        assert_eq!(assign_labels(&[seg(10.0, 12.0)], &spans, None), vec!["Them"]);
    }

    /// Real model smoke test — needs tools/models/*.onnx (ignored by default).
    #[test]
    #[ignore]
    fn models_load_and_diarize_silence() {
        let dir = find_models_dir().expect("models missing: run tools/get-models.ps1");
        let mut d = Diarizer::load(&dir).unwrap();

        let samples: Vec<f32> = (0..16_000 * 12).map(|i| ((i * 7919) % 100) as f32 / 5000.0).collect();
        let outcome = d.diarize(&samples, None, None, &mut |_| {}).unwrap();
        for s in &outcome.spans {
            assert!(s.end > s.start && s.end <= 12.01);
        }
    }
}
