#[path = "bench_local_models.rs"]
pub(crate) mod harness;

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use harness::bench::{best_speaker_agreement, compute_der, rtf, wer};
use harness::{
    FFMPEG_TIMEOUT, SAMPLE_RATE, crate_root, diarization_spans, models_missing, overlap_fraction,
    run_cli, run_output_bounded, transcript_text,
};
use serde::Deserialize;

pub(crate) const DER_COLLAR_S: f64 = 0.25;
const MAX_WER: f64 = 0.50;
const MAX_RTF: f64 = 5.0;
const MAX_DER: f64 = 1.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CorpusTurn {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) speaker: usize,
    pub(crate) text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Corpus {
    pub(crate) lang: String,
    pub(crate) speakers: Vec<String>,
    pub(crate) turns: Vec<CorpusTurn>,
    pub(crate) text: String,
}

#[derive(Deserialize)]
struct RawCorpus {
    lang: String,
    #[serde(default)]
    speakers: Vec<String>,
    turns: Vec<RawTurn>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct RawTurn {
    start: f64,
    end: f64,
    speaker: String,
    text: String,
}

impl Corpus {
    pub(crate) fn from_json(raw: &str) -> Result<Self, String> {
        let parsed: RawCorpus = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        if parsed.lang.trim().is_empty() {
            return Err("corpus lang is empty".to_string());
        }
        if parsed.turns.is_empty() {
            return Err("corpus has no turns".to_string());
        }

        let mut speakers: Vec<String> = Vec::new();
        for name in &parsed.speakers {
            if name.trim().is_empty() {
                return Err("empty speaker name in roster".to_string());
            }
            if !speakers.contains(name) {
                speakers.push(name.clone());
            }
        }
        let mut extra: BTreeSet<&str> = BTreeSet::new();
        for turn in &parsed.turns {
            if turn.speaker.trim().is_empty() {
                return Err("empty turn speaker".to_string());
            }
            if !speakers.iter().any(|s| s == &turn.speaker) {
                extra.insert(turn.speaker.as_str());
            }
        }
        speakers.extend(extra.into_iter().map(str::to_string));

        let mut index_of = HashMap::new();
        for (idx, name) in speakers.iter().enumerate() {
            index_of.insert(name.as_str(), idx);
        }

        let mut turns: Vec<CorpusTurn> = Vec::with_capacity(parsed.turns.len());
        for (i, rt) in parsed.turns.iter().enumerate() {
            if !rt.start.is_finite() || !rt.end.is_finite() || rt.start < 0.0 || rt.end <= rt.start {
                return Err(format!(
                    "invalid turn bounds at index {i}: {}..{}",
                    rt.start, rt.end
                ));
            }
            if let Some(prev) = turns.last() {
                if rt.start < prev.start {
                    return Err(format!("turns not sorted by start at index {i}"));
                }
            }
            let speaker = index_of[rt.speaker.as_str()];
            turns.push(CorpusTurn {
                start: rt.start,
                end: rt.end,
                speaker,
                text: rt.text.clone(),
            });
        }

        let joined = turns
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(text) = &parsed.text {
            if text != &joined {
                return Err("corpus text does not match concatenated turn texts".to_string());
            }
        }

        Ok(Corpus {
            lang: parsed.lang,
            speakers,
            turns,
            text: joined,
        })
    }

    pub(crate) fn reference_spans(&self) -> Vec<(f64, f64, usize)> {
        self.turns
            .iter()
            .map(|t| (t.start, t.end, t.speaker))
            .collect()
    }
}

fn validate_corpus_metrics(
    asr_rtf: f64,
    total_rtf: Option<f64>,
    wer_score: f64,
    der: Option<f64>,
) -> Result<(), String> {
    if !asr_rtf.is_finite() || asr_rtf <= 0.0 || asr_rtf >= MAX_RTF {
        return Err(format!("asr_rtf out of (0, {MAX_RTF}): {asr_rtf}"));
    }
    if let Some(tr) = total_rtf {
        if !tr.is_finite() || tr <= 0.0 || tr >= MAX_RTF {
            return Err(format!("total_rtf out of (0, {MAX_RTF}): {tr}"));
        }
    }
    if !wer_score.is_finite() || !(0.0..=MAX_WER).contains(&wer_score) {
        return Err(format!("WER out of [0, {MAX_WER}]: {wer_score}"));
    }
    if let Some(d) = der {
        if !d.is_finite() || !(0.0..=MAX_DER).contains(&d) {
            return Err(format!("DER out of [0, {MAX_DER}]: {d}"));
        }
    }
    Ok(())
}

fn max_rss(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    a.into_iter().chain(b).reduce(f64::max)
}

fn wav_duration_s(path: &Path) -> f64 {
    let reader = hound::WavReader::open(path)
        .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    let rate = reader.spec().sample_rate;
    assert!(rate > 0, "zero sample rate in {}", path.display());
    reader.duration() as f64 / rate as f64
}

fn prepare_corpus_session(dir: &Path, wav: &Path, audio_s: f64) {
    if dir.exists() {
        fs::remove_dir_all(dir).expect("clean corpus session dir");
    }
    fs::create_dir_all(dir).expect("create corpus session dir");
    let sys_opus = dir.join("system.opus");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-y", "-v", "error", "-i"])
        .arg(wav)
        .args(["-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "32k"])
        .arg(&sys_opus);
    let out = run_output_bounded(cmd, FFMPEG_TIMEOUT, "corpus ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg failed on {}: {}",
        wav.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    fs::copy(&sys_opus, dir.join("mic.opus")).expect("copy mic.opus");
    let bytes = fs::metadata(&sys_opus).map(|m| m.len()).unwrap_or(1);
    let meta = serde_json::json!({
        "app": "wettek-bench-corpora",
        "started_at": "2026-12-10T12:00:00+00:00",
        "stopped_at": "2026-12-10T12:00:30+00:00",
        "paused_s": 0.0,
        "tracks": [["system", {
            "file": "system.opus",
            "device": "corpus",
            "duration_s": audio_s,
            "bytes": bytes,
            "sample_rate": SAMPLE_RATE,
            "bitrate_bps": 32000,
            "dropped_chunks": 0,
            "start_offset_ms": 0
        }]]
    });
    fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).expect("meta json"),
    )
    .expect("write meta.json");
}

#[test]
#[ignore]
fn bench_real_corpora() {
    let corpora_root = crate_root()
        .join(".pi")
        .join("artifacts")
        .join("bench")
        .join("corpora");
    let mut corpus_dirs: Vec<PathBuf> = match fs::read_dir(&corpora_root) {
        Ok(entries) => entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect(),
        Err(err) => {
            println!("SKIP: cannot read {}: {err}", corpora_root.display());
            return;
        }
    };
    corpus_dirs.sort();
    if corpus_dirs.is_empty() {
        println!("SKIP: no corpora in {}", corpora_root.display());
        return;
    }

    let has_models = !models_missing();
    if !has_models {
        println!("SKIP diarization: models missing (tools/get-models.ps1)");
    }
    let runs_root = crate_root()
        .join(".pi")
        .join("artifacts")
        .join("bench")
        .join("runs");

    for dir in corpus_dirs {
        let name = dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "unknown".to_string());
        let gt_path = dir.join("ground_truth.json");
        let wav_path = dir.join("audio.wav");
        if !gt_path.is_file() || !wav_path.is_file() {
            println!("SKIP {name}: missing ground_truth.json or audio.wav");
            continue;
        }
        let raw = fs::read_to_string(&gt_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", gt_path.display()));
        let corpus = Corpus::from_json(&raw)
            .unwrap_or_else(|e| panic!("parse {}: {e}", gt_path.display()));
        let audio_s = wav_duration_s(&wav_path);
        let audio_ms = (audio_s * 1000.0).round() as u128;

        let asr_dir = runs_root.join(&name).join("asr");
        prepare_corpus_session(&asr_dir, &wav_path, audio_s);
        let (asr_wall, asr_rss) = run_cli(&asr_dir, false);
        let asr_json = fs::read_to_string(asr_dir.join("transcript.json"))
            .expect("read asr transcript.json");
        let hyp_text = transcript_text(&asr_json).expect("parse asr transcript");
        let wer_score = wer(&corpus.text, &hyp_text);
        let asr_rtf = rtf((asr_wall.as_secs_f64() * 1000.0).round() as u128, audio_ms);

        let mut total_rtf = None;
        let mut der = None;
        let mut overlap_pct = None;
        let mut peak_rss_mb = asr_rss;

        if has_models {
            let diar_dir = runs_root.join(&name).join("diar");
            prepare_corpus_session(&diar_dir, &wav_path, audio_s);
            let (total_wall, diar_rss) = run_cli(&diar_dir, true);
            peak_rss_mb = max_rss(peak_rss_mb, diar_rss);
            let spans_json = fs::read_to_string(diar_dir.join("spans.json"))
                .expect("read diar spans.json");
            let hyp_spans = diarization_spans(&spans_json).expect("parse diar spans");
            let refs = corpus.reference_spans();
            der = Some(compute_der(&refs, &hyp_spans, DER_COLLAR_S).der());
            let (matched_ms, total_ms) = best_speaker_agreement(&refs, &hyp_spans);
            overlap_pct = Some(overlap_fraction(matched_ms, total_ms) * 100.0);
            total_rtf = Some(rtf(
                (total_wall.as_secs_f64() * 1000.0).round() as u128,
                audio_ms,
            ));
        }

        let total_rtf_str = total_rtf
            .map(|r| format!("{r:.2}"))
            .unwrap_or_else(|| "n/a".to_string());
        let der_str = der
            .map(|d| format!("{d:.3}"))
            .unwrap_or_else(|| "n/a".to_string());
        let overlap_str = overlap_pct
            .map(|p| format!("{p:.1}"))
            .unwrap_or_else(|| "n/a".to_string());
        let rss_str = peak_rss_mb
            .map(|m| format!("{m:.0}"))
            .unwrap_or_else(|| "unavailable".to_string());
        println!(
            "{name}: lang={} audio_s={audio_s:.2} asr_rtf={asr_rtf:.2} total_rtf={total_rtf_str} wer={wer_score:.3} der={der_str} overlap_pct={overlap_str} peak_rss_mb={rss_str}",
            corpus.lang
        );

        validate_corpus_metrics(asr_rtf, total_rtf, wer_score, der)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TED_FR_FIXTURE: &str = r#"{
        "lang": "fr",
        "source": "https://www.ted.com/talks/example?language=fr",
        "audio": "C:\\corpora\\ted-fr\\audio.wav",
        "speakers": ["SPEAKER_A", "SPEAKER_B"],
        "turns": [
            {"start": 20.495, "end": 22.215, "speaker": "SPEAKER_B", "text": "Bonsoir !"},
            {"start": 22.215, "end": 27.52, "speaker": "SPEAKER_A", "text": "Je m'appelle Arnaud Hoedt à Liège."},
            {"start": 27.52, "end": 31.977, "speaker": "SPEAKER_B", "text": "Je suis Jérome Piron."}
        ],
        "text": "Bonsoir ! Je m'appelle Arnaud Hoedt à Liège. Je suis Jérome Piron."
    }"#;

    #[test]
    fn parses_ground_truth_fixture_maps_speakers_and_concatenates_text() {
        let corpus = Corpus::from_json(TED_FR_FIXTURE).expect("valid fixture");
        assert_eq!(corpus.lang, "fr");
        assert_eq!(corpus.speakers, vec!["SPEAKER_A", "SPEAKER_B"]);
        assert_eq!(corpus.turns.len(), 3);
        assert_eq!(corpus.turns[0].speaker, 1);
        assert_eq!(corpus.turns[1].speaker, 0);
        assert_eq!(corpus.turns[2].speaker, 1);
        assert_eq!(
            corpus.speakers[corpus.turns[0].speaker],
            "SPEAKER_B"
        );
        assert_eq!(
            corpus.text,
            "Bonsoir ! Je m'appelle Arnaud Hoedt à Liège. Je suis Jérome Piron."
        );
        let spans = corpus.reference_spans();
        assert_eq!(
            spans,
            vec![(20.495, 22.215, 1), (22.215, 27.52, 0), (27.52, 31.977, 1)]
        );
        assert_eq!(wer(&corpus.text, &corpus.text), 0.0);
        assert_eq!(compute_der(&spans, &spans, 0.25).der(), 0.0);
    }

    #[test]
    fn speaker_index_mapping_is_deterministic_for_unsorted_or_missing_roster() {
        let unsorted = r#"{
            "lang": "en",
            "speakers": ["SPEAKER_B", "SPEAKER_A", "SPEAKER_B"],
            "turns": [
                {"start": 0.0, "end": 1.0, "speaker": "SPEAKER_A", "text": "alpha"},
                {"start": 1.0, "end": 2.0, "speaker": "SPEAKER_B", "text": "beta"}
            ],
            "text": "alpha beta"
        }"#;
        let corpus = Corpus::from_json(unsorted).expect("unsorted roster");
        assert_eq!(corpus.speakers, vec!["SPEAKER_B", "SPEAKER_A"]);
        assert_eq!(corpus.turns[0].speaker, 1);
        assert_eq!(corpus.turns[1].speaker, 0);

        let missing_roster = r#"{
            "lang": "en",
            "turns": [
                {"start": 0.0, "end": 1.0, "speaker": "SPEAKER_1", "text": "one"},
                {"start": 1.0, "end": 2.0, "speaker": "SPEAKER_0", "text": "zero"}
            ]
        }"#;
        let corpus = Corpus::from_json(missing_roster).expect("missing roster");
        assert_eq!(corpus.speakers, vec!["SPEAKER_0", "SPEAKER_1"]);
        assert_eq!(corpus.turns[0].speaker, 1);
        assert_eq!(corpus.turns[1].speaker, 0);
        assert_eq!(corpus.text, "one zero");

        let partial_roster = r#"{
            "lang": "en",
            "speakers": ["SPEAKER_A"],
            "turns": [
                {"start": 0.0, "end": 1.0, "speaker": "SPEAKER_C", "text": "c"},
                {"start": 1.0, "end": 2.0, "speaker": "SPEAKER_B", "text": "b"},
                {"start": 2.0, "end": 3.0, "speaker": "SPEAKER_A", "text": "a"}
            ],
            "text": "c b a"
        }"#;
        let corpus = Corpus::from_json(partial_roster).expect("partial roster");
        assert_eq!(corpus.speakers, vec!["SPEAKER_A", "SPEAKER_B", "SPEAKER_C"]);
        assert_eq!(
            corpus.turns.iter().map(|t| t.speaker).collect::<Vec<_>>(),
            vec![2, 1, 0]
        );
    }

    #[test]
    fn overlapping_turns_from_ami_style_meeting_are_accepted() {
        let ami = r#"{
            "lang": "en",
            "speakers": ["SPEAKER_0", "SPEAKER_1"],
            "turns": [
                {"start": 0.0, "end": 41.0, "speaker": "SPEAKER_1", "text": "functional design"},
                {"start": 39.5, "end": 45.0, "speaker": "SPEAKER_0", "text": "can I interrupt"},
                {"start": 45.0, "end": 50.0, "speaker": "SPEAKER_1", "text": "go ahead"}
            ],
            "text": "functional design can I interrupt go ahead"
        }"#;
        let corpus = Corpus::from_json(ami).expect("overlapping AMI turns");
        let refs = corpus.reference_spans();
        assert_eq!(refs[1], (39.5, 45.0, 0));
        let hyps = [(0.0, 40.0, 7), (39.0, 46.0, 8), (45.0, 50.0, 7)];
        let (matched, total) = best_speaker_agreement(&refs, &hyps);
        assert!(matched > 0 && total > 0);
        let der = compute_der(&refs, &hyps, 0.25);
        assert!(der.der() >= 0.0 && der.der() <= 1.0);
    }

    #[test]
    fn rejects_invalid_bounds_unsorted_turns_and_text_mismatch() {
        let unsorted = r#"{
            "lang": "en",
            "speakers": ["SPEAKER_A"],
            "turns": [
                {"start": 5.0, "end": 6.0, "speaker": "SPEAKER_A", "text": "b"},
                {"start": 2.0, "end": 3.0, "speaker": "SPEAKER_A", "text": "a"}
            ],
            "text": "b a"
        }"#;
        let err = Corpus::from_json(unsorted).expect_err("unsorted must fail");
        assert!(err.contains("sorted"), "{err}");

        for bounds in [(2.0, 2.0), (3.0, 1.0), (-0.1, 1.0)] {
            let raw = format!(
                r#"{{
                    "lang": "en",
                    "speakers": ["SPEAKER_A"],
                    "turns": [{{"start": {}, "end": {}, "speaker": "SPEAKER_A", "text": "x"}}],
                    "text": "x"
                }}"#,
                bounds.0, bounds.1
            );
            assert!(
                Corpus::from_json(&raw).is_err(),
                "expected bounds rejection for {bounds:?}"
            );
        }

        let empty_turns = r#"{"lang":"en","speakers":[],"turns":[],"text":""}"#;
        assert!(Corpus::from_json(empty_turns).is_err());

        let blank_speaker = r#"{
            "lang": "en",
            "speakers": [""],
            "turns": [{"start": 0.0, "end": 1.0, "speaker": "SPEAKER_A", "text": "x"}],
            "text": "x"
        }"#;
        assert!(Corpus::from_json(blank_speaker).is_err());

        let bad_text = r#"{
            "lang": "en",
            "speakers": ["SPEAKER_A"],
            "turns": [{"start": 0.0, "end": 1.0, "speaker": "SPEAKER_A", "text": "actual"}],
            "text": "different"
        }"#;
        let err = Corpus::from_json(bad_text).expect_err("text mismatch must fail");
        assert!(err.contains("text"), "{err}");

        assert!(Corpus::from_json("{not json").is_err());
    }

    #[test]
    fn corpus_metrics_gate_enforces_wer_rtf_and_der_bounds() {
        assert!(validate_corpus_metrics(0.5, Some(0.8), 0.50, Some(0.0)).is_ok());
        assert!(validate_corpus_metrics(0.5, Some(0.8), 0.1, Some(1.0)).is_ok());
        assert!(validate_corpus_metrics(0.5, None, 0.1, None).is_ok());

        assert!(validate_corpus_metrics(0.5, Some(0.8), 0.51, Some(0.5)).is_err());
        assert!(validate_corpus_metrics(0.0, Some(0.8), 0.1, Some(0.1)).is_err());
        assert!(validate_corpus_metrics(5.0, Some(0.8), 0.1, Some(0.1)).is_err());
        assert!(validate_corpus_metrics(0.5, Some(0.0), 0.1, Some(0.1)).is_err());
        assert!(validate_corpus_metrics(0.5, Some(5.1), 0.1, Some(0.1)).is_err());
        assert!(validate_corpus_metrics(0.5, Some(0.8), 0.1, Some(-0.01)).is_err());
        assert!(validate_corpus_metrics(0.5, Some(0.8), 0.1, Some(1.01)).is_err());
        assert!(validate_corpus_metrics(f64::NAN, None, 0.1, None).is_err());
    }

    #[test]
    fn max_rss_combines_optional_peaks() {
        assert_eq!(max_rss(None, None), None);
        assert_eq!(max_rss(Some(10.0), None), Some(10.0));
        assert_eq!(max_rss(None, Some(20.0)), Some(20.0));
        assert_eq!(max_rss(Some(30.0), Some(20.0)), Some(30.0));
    }
}
