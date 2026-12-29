#[path = "../src/error.rs"]
mod error;
#[path = "../src/voices.rs"]
mod voices;
#[path = "../src/transcript.rs"]
mod transcript;
#[path = "../src/diarize/mod.rs"]
mod diarize;

#[path = "bench_corpora.rs"]
mod corpora;

use std::fs;
use std::path::{Path, PathBuf};

use corpora::Corpus;
use corpora::harness::bench::{compute_der, eer};
use diarize::Diarizer;
use diarize::cluster::cosine_distance;

fn load_wav_16k(path: &Path) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).expect("open wav");
    let spec = reader.spec();
    assert_eq!(spec.sample_rate, 16_000);
    match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>().expect("samples"),
        hound::SampleFormat::Int => reader
            .samples::<i16>()
            .map(|s| s.map(|v| v as f32 / 32768.0))
            .collect::<Result<_, _>>()
            .expect("samples"),
    }
}

#[test]
#[ignore]
fn bench_embedding_models() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let models_dir = root.join("tools/models");
    let corpora_dir = root.join(".pi/artifacts/bench/corpora");

    let mut loaded = Vec::new();
    for name in ["ted-fr", "ted-en", "ami-ES2004a-en"] {
        let dir = corpora_dir.join(name);
        let gt = dir.join("ground_truth.json");
        let wav = dir.join("audio.wav");
        if gt.is_file() && wav.is_file() {
            let corpus = Corpus::from_json(&fs::read_to_string(&gt).expect("read gt")).expect("parse gt");
            let samples = load_wav_16k(&wav);
            loaded.push((name.to_string(), corpus, samples));
        }
    }

    for model_file in [
        "3dspeaker_campplus_en.onnx",
        "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
        "wespeaker_en_voxceleb_resnet34_LM.onnx",
    ] {
        if !models_dir.join(model_file).is_file() {
            continue;
        }
        let short = model_file.split('_').take(3).collect::<Vec<_>>().join("_");
        let mut d = Diarizer::load_with_embedding(&models_dir, model_file).expect("load diarizer");
        let mut turn_embs: Vec<(usize, usize, Vec<f32>)> = Vec::new();
        if short.contains("campplus_en") {
            for thr in [0.50, 0.58, 0.64, 0.70] {
                for (name, corpus, samples) in &loaded {
                    let out = d.diarize_with_threshold(samples, thr, None, None, &mut |_| {}).expect("diarize");
                    let hyps: Vec<(f64, f64, usize)> = out.spans.iter().map(|s| (s.start, s.end, s.speaker as usize)).collect();
                    let refs: Vec<(f64, f64, usize)> = corpus.turns.iter().map(|t| (t.start, t.end, t.speaker)).collect();
                    let der = compute_der(&refs, &hyps, corpora::DER_COLLAR_S);
                    let nc = hyps.iter().map(|&(_, _, c)| c).collect::<std::collections::HashSet<_>>().len();
                    println!("SWEEP thr={thr:.2} {name}: DER={:.3} clusters={nc}", der.der());
                }
            }
        }

        for (ci, (name, corpus, samples)) in loaded.iter().enumerate() {
            let hyps: Vec<(f64, f64, usize)> = d
                .diarize(samples, None, None, &mut |l| eprintln!("LOG {short} {name}: {l}"))
                .expect("diarize")
                .spans
                .into_iter()
                .map(|s| (s.start, s.end, s.speaker as usize))
                .collect();
            let refs: Vec<(f64, f64, usize)> = corpus
                .turns
                .iter()
                .map(|t| (t.start, t.end, t.speaker))
                .collect();
            let der = compute_der(&refs, &hyps, corpora::DER_COLLAR_S);
            let n_clusters = hyps.iter().map(|&(_, _, c)| c).collect::<std::collections::HashSet<_>>().len();
            println!(
                "embed {short} {name}: DER={:.3} clusters={} (miss={:.3} fa={:.3} conf={:.3})",
                der.der(),
                n_clusters,
                der.miss / der.total_speech.max(1e-9),
                der.false_alarm / der.total_speech.max(1e-9),
                der.confusion / der.total_speech.max(1e-9)
            );

            for turn in corpus.turns.iter().filter(|t| t.end - t.start >= 2.5).take(20) {
                let a = (turn.start * 16_000.0) as usize;
                let b = ((turn.end * 16_000.0) as usize).min(samples.len());
                if let Ok(emb) = d.embed_samples(&samples[a..b]) {
                    turn_embs.push((ci, turn.speaker, emb));
                }
            }
        }

        let mut within = Vec::new();
        let mut cross = Vec::new();
        let mut overall = Vec::new();
        for i in 0..turn_embs.len() {
            for j in (i + 1)..turn_embs.len() {
                let same = turn_embs[i].0 == turn_embs[j].0 && turn_embs[i].1 == turn_embs[j].1;
                let sim = 1.0 - cosine_distance(&turn_embs[i].2, &turn_embs[j].2);
                overall.push((sim, same));
                if turn_embs[i].0 == turn_embs[j].0 {
                    within.push((sim, same));
                } else {
                    cross.push((sim, same));
                }
            }
        }
        let same_sims: Vec<f64> = within.iter().filter(|&&(_, s)| s).map(|&(v, _)| v).collect();
        let diff_sims: Vec<f64> = overall.iter().filter(|&&(_, s)| !s).map(|&(v, _)| v).collect();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        println!(
            "embed {short} SIMS: same mean={:.3} min={:.3} | diff mean={:.3} max={:.3}",
            mean(&same_sims),
            same_sims.iter().copied().fold(1.0, f64::min),
            mean(&diff_sims),
            diff_sims.iter().copied().fold(-1.0, f64::max)
        );
        println!(
            "embed {short} EER: within={:.4} cross_corpus={:.4} overall={:.4} (pairs={})",
            eer(&within),
            eer(&cross),
            eer(&overall),
            overall.len()
        );
    }
}
