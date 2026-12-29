#[path = "../src/bench.rs"]
mod bench;

use std::path::PathBuf;
use std::time::Instant;

use bench::{rtf, wer};
use parakeet_rs::{
    ExecutionConfig, ExecutionProvider, Nemotron, ParakeetTDT, TimestampMode, Transcriber,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct GroundTruth {
    lang: String,
    text: String,
}

fn load_wav_16k(path: &PathBuf) -> Result<(Vec<f32>, f64), String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
        hound::SampleFormat::Int => reader
            .samples::<i16>()
            .map(|s| s.map(|v| v as f32 / 32768.0))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
    };
    let mono: Vec<f32> = if spec.channels > 1 {
        samples
            .chunks(spec.channels as usize)
            .map(|c| c.iter().sum::<f32>() / spec.channels as f32)
            .collect()
    } else {
        samples
    };
    let dur_s = mono.len() as f64 / spec.sample_rate as f64;
    Ok((mono, dur_s))
}

fn peak_rss_mb() -> f64 {
    let pid = std::process::id();
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {pid}).PeakWorkingSet64"),
        ])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse::<f64>()
            .map(|b| b / (1024.0 * 1024.0))
            .unwrap_or(0.0),
        Err(_) => 0.0,
    }
}

#[test]
#[ignore]
fn bench_parakeet_tdt_v3() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model_dir = root.join("tools/models/parakeet-v3-int8");
    if !model_dir.join("encoder-model.int8.onnx").is_file() {
        eprintln!("SKIP parakeet: models not downloaded");
        return;
    }
    let dll = root.join("tools/models/onnxruntime.dll");
    let env = parakeet_rs::ort::init_from(&dll)
        .expect("load onnxruntime")
        .build()
        .expect("onnx env");
    let config = ExecutionConfig::new()
        .with_environment(env)
        .with_execution_provider(ExecutionProvider::Cpu)
        .with_intra_threads(4);
    let mut tdt = ParakeetTDT::from_pretrained(&model_dir, Some(config)).expect("load parakeet");

    for name in ["ted-fr", "ted-en", "ami-ES2004a-en"] {
        let dir = root.join(".pi/artifacts/bench/corpora").join(name);
        let gt_path = dir.join("ground_truth.json");
        let wav_path = dir.join("audio.wav");
        if !gt_path.is_file() || !wav_path.is_file() {
            continue;
        }
        let gt: GroundTruth =
            serde_json::from_str(&std::fs::read_to_string(&gt_path).expect("read gt"))
                .expect("parse gt");
        let (samples, audio_s) = load_wav_16k(&wav_path).expect("load wav");

        let start = Instant::now();
        let mut text = String::new();
        let chunk_len = 30 * 16000;
        for chunk in samples.chunks(chunk_len) {
            let res = tdt
                .transcribe_samples(chunk.to_vec(), 16000, 1, Some(TimestampMode::Words))
                .expect("transcribe chunk");
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(res.text.trim());
        }
        let wall_s = start.elapsed().as_secs_f64();
        let audio_ms = (audio_s * 1000.0).round() as u128;
        let wall_ms = (wall_s * 1000.0).round() as u128;
        println!(
            "parakeet {name}: lang={} audio_s={audio_s:.2} wall_s={wall_s:.2} rtf={:.3} wer={:.3} rss_mb={:.0}",
            gt.lang,
            rtf(wall_ms, audio_ms),
            wer(&gt.text, &text),
            peak_rss_mb()
        );
    }
}

#[test]
#[ignore]
fn bench_nemotron_streaming() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model_dir = root.join("tools/models/nemotron-3.5-int8");
    if !model_dir.join("encoder.onnx").is_file() {
        eprintln!("SKIP nemotron: models not downloaded");
        return;
    }
    let dll = root.join("tools/models/onnxruntime.dll");
    let env = parakeet_rs::ort::init_from(&dll)
        .expect("load onnxruntime")
        .build()
        .expect("onnx env");
    let config = ExecutionConfig::new()
        .with_environment(env)
        .with_execution_provider(ExecutionProvider::Cpu)
        .with_intra_threads(4);
    let mut nemotron = Nemotron::from_pretrained(&model_dir, Some(config)).expect("load nemotron");

    for name in ["ted-fr", "ted-en", "ami-ES2004a-en"] {
        let dir = root.join(".pi/artifacts/bench/corpora").join(name);
        let gt_path = dir.join("ground_truth.json");
        let wav_path = dir.join("audio.wav");
        if !gt_path.is_file() || !wav_path.is_file() {
            continue;
        }
        let gt: GroundTruth =
            serde_json::from_str(&std::fs::read_to_string(&gt_path).expect("read gt"))
                .expect("parse gt");
        let (samples, audio_s) = load_wav_16k(&wav_path).expect("load wav");

        nemotron.reset();
        let target = if gt.lang == "fr" { "fr-FR" } else { "en-US" };
        nemotron.set_target_lang(target).expect("set target lang");

        let start = Instant::now();
        let chunk_size = nemotron.chunk_samples();
        for chunk in samples.chunks(chunk_size) {
            nemotron.transcribe_chunk(chunk).expect("transcribe chunk");
        }
        let wall_s = start.elapsed().as_secs_f64();
        let audio_ms = (audio_s * 1000.0).round() as u128;
        let wall_ms = (wall_s * 1000.0).round() as u128;
        println!(
            "nemotron {name}: lang={} audio_s={audio_s:.2} wall_s={wall_s:.2} rtf={:.3} wer={:.3} rss_mb={:.0}",
            gt.lang,
            rtf(wall_ms, audio_ms),
            wer(&gt.text, &nemotron.get_transcript()),
            peak_rss_mb()
        );
    }
}
