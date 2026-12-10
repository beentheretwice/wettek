#[path = "bench_corpora.rs"]
mod corpora;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use corpora::Corpus;
use corpora::harness::bench::{compute_der, rtf};
use parakeet_rs::sortformer::{DiarizationConfig, Sortformer};
use parakeet_rs::{ExecutionConfig, ExecutionProvider};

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
fn bench_nemotron_diarization() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model_path = root.join("tools/models/nemotron3_diar_v3.mm-int8.onnx");
    if !model_path.is_file() {
        eprintln!("SKIP sortformer: model missing");
        return;
    }
    let corpora_dir = root.join(".pi/artifacts/bench/corpora");
    let dll = root.join("tools/models/onnxruntime.dll");
    let env = parakeet_rs::ort::init_from(&dll)
        .expect("load onnxruntime")
        .build()
        .expect("onnx env");
    let exec = ExecutionConfig::new()
        .with_environment(env)
        .with_execution_provider(ExecutionProvider::Cpu)
        .with_intra_threads(2);

    for name in ["ted-fr", "ted-en", "ami-ES2004a-en"] {
        let dir = corpora_dir.join(name);
        let gt = dir.join("ground_truth.json");
        let wav = dir.join("audio.wav");
        if !gt.is_file() || !wav.is_file() {
            continue;
        }
        let corpus = Corpus::from_json(&fs::read_to_string(&gt).expect("read gt")).expect("parse gt");
        let samples = load_wav_16k(&wav);
        let audio_s = samples.len() as f64 / 16_000.0;
        let refs: Vec<(f64, f64, usize)> = corpus.turns.iter().map(|t| (t.start, t.end, t.speaker)).collect();

        let mut sf = Sortformer::with_config(&model_path, Some(exec.clone()), DiarizationConfig::default())
            .expect("load sortformer");
        let t0 = Instant::now();
        let segs = sf.diarize(samples.clone(), 16_000, 1).expect("offline diarize");
        let wall_s = t0.elapsed().as_secs_f64();
        let hyps: Vec<(f64, f64, usize)> = segs
            .iter()
            .map(|s| (s.start as f64 / 16_000.0, s.end as f64 / 16_000.0, s.speaker_id))
            .collect();
        let der = compute_der(&refs, &hyps, corpora::DER_COLLAR_S);
        let nc = hyps.iter().map(|&(_, _, c)| c).collect::<std::collections::HashSet<_>>().len();
        println!(
            "sortformer-offline {name}: DER={:.3} clusters={} rtf={:.3} (miss={:.3} fa={:.3} conf={:.3})",
            der.der(),
            nc,
            rtf((wall_s * 1000.0).round() as u128, (audio_s * 1000.0).round() as u128),
            der.miss / der.total_speech.max(1e-9),
            der.false_alarm / der.total_speech.max(1e-9),
            der.confusion / der.total_speech.max(1e-9)
        );

        let mut sf_stream = Sortformer::with_config(&model_path, Some(exec.clone()), DiarizationConfig::default())
            .expect("load sortformer stream");
        sf_stream.reset_state();
        let t1 = Instant::now();
        let chunk = 16_640;
        let mut stream_hyps = Vec::new();
        for (i, c) in samples.chunks(chunk).enumerate() {
            let mut buf = c.to_vec();
            buf.resize(chunk, 0.0);
            let _ = i;
            for seg in sf_stream.feed(&buf).expect("stream feed") {
                let s = seg.start as f64 / 16_000.0;
                let e = seg.end as f64 / 16_000.0;
                if e > s {
                    stream_hyps.push((s, e, seg.speaker_id));
                }
            }
        }
        for seg in sf_stream.flush().expect("stream flush") {
            let s = seg.start as f64 / 16_000.0;
            let e = seg.end as f64 / 16_000.0;
            if e > s {
                stream_hyps.push((s, e, seg.speaker_id));
            }
        }
        let wall_stream_s = t1.elapsed().as_secs_f64();
        let der_s = compute_der(&refs, &stream_hyps, corpora::DER_COLLAR_S);
        println!(
            "sortformer-stream {name}: DER={:.3} rtf={:.3}",
            der_s.der(),
            rtf((wall_stream_s * 1000.0).round() as u128, (audio_s * 1000.0).round() as u128)
        );
    }
}
