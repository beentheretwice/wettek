use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parakeet_rs::{ExecutionConfig, ExecutionProvider, Nemotron, NemotronHandle, TimestampMode};

use crate::error::{Error, Result};
use crate::transcript::{Segment, TrackTranscript, Word};

pub const ENGINE_NAME: &str = "nemotron-3.5-int8";

#[derive(Clone)]
pub enum LiveAsrHandle {
    Nemotron(NemotronHandle),
    TinyAsr(crate::tiny_asr::TinyAsrLive),
}

#[derive(Clone)]
pub struct LiveAsrSetup {
    pub handle: LiveAsrHandle,
    pub language: Option<String>,
    pub bias: Option<String>,
}

pub fn models_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("tools").join("models").join(ENGINE_NAME));
            candidates.push(dir.join("..").join("..").join("tools").join("models").join(ENGINE_NAME));
        }
    }
    candidates.push(PathBuf::from("tools").join("models").join(ENGINE_NAME));
    candidates.into_iter().find(|d| d.join("encoder.onnx").is_file())
}

pub fn models_present() -> bool {
    models_dir().is_some()
}

pub fn load_handle() -> Result<NemotronHandle> {
    load_handle_with_threads(4)
}

pub fn load_live_handle() -> Result<NemotronHandle> {
    load_handle_with_threads(2)
}

fn load_handle_with_threads(threads: usize) -> Result<NemotronHandle> {
    let dir = models_dir().ok_or_else(|| Error::Device("nemotron models missing".into()))?;
    let env = crate::diarize::onnx_env()?.clone();
    let config = ExecutionConfig::new()
        .with_environment(env)
        .with_execution_provider(crate::diarize::selected_ep())
        .with_intra_threads(threads);
    NemotronHandle::from_pretrained(&dir, Some(config))
        .map_err(|e| Error::Device(format!("load nemotron: {e}")))
}

pub const MAX_HOTWORDS: usize = 32;
pub const HOTWORD_ALPHA: f32 = 1.0;

pub fn parse_hotwords(bias: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in bias.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        for raw in line.split(',') {
            let phrase = raw.trim();
            if phrase.is_empty() {
                continue;
            }
            if phrase.chars().count() <= 2 && phrase.chars().all(|c| c.is_alphabetic()) {
                continue;
            }
            if !out.iter().any(|p| p.eq_ignore_ascii_case(phrase)) {
                out.push(phrase.to_string());
            }
            if out.len() >= MAX_HOTWORDS {
                return out;
            }
        }
    }
    out
}

fn is_closing_punct(p: &str) -> bool {
    matches!(p, "," | "." | "!" | "?" | ";" | ":" | "%" | ")" | "]" | "}" | "…")
}

fn is_opening_punct(p: &str) -> bool {
    matches!(p, "(" | "[" | "{" | "«" | "“" | "\"")
}

fn append_detokenized(text: &mut String, no_space_after: &mut bool, piece: &str) {
    if piece.is_empty() {
        return;
    }
    if is_closing_punct(piece) {
        text.push_str(piece);
        *no_space_after = false;
        return;
    }
    if piece == "'" || piece == "’" {
        let at_word_start = text.is_empty()
            || text.ends_with(char::is_whitespace)
            || text.ends_with('\'')
            || text.ends_with('“')
            || text.ends_with('(');
        if at_word_start {
            if !text.ends_with('\'') && !text.ends_with('’') {
                text.push('\'');
            }
            *no_space_after = true;
        } else {
            text.push('\'');
            *no_space_after = false;
        }
        return;
    }
    if !text.is_empty() && !*no_space_after && !text.ends_with(char::is_whitespace) {
        text.push(' ');
    }
    text.push_str(piece);
    *no_space_after = is_opening_punct(piece);
}

pub fn target_lang(language: Option<&str>) -> &'static str {
    match language.map(|l| l.trim().to_ascii_lowercase()).as_deref() {
        Some("fr") | Some("fr-fr") => "fr-FR",
        Some("en") | Some("en-us") | Some("en-gb") => "en-US",
        _ => "auto",
    }
}

pub fn words_to_segments(tokens: &[(String, f32, f32)]) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut current: Vec<Word> = Vec::new();
    let mut text = String::new();

    let flush = |segments: &mut Vec<Segment>, current: &mut Vec<Word>, text: &mut String| {
        if let (Some(first), Some(last)) = (current.first(), current.last()) {
            segments.push(Segment {
                start: first.start,
                end: last.end,
                text: text.trim().to_string(),
                words: std::mem::take(current),
            });
            text.clear();
        }
    };

    let mut no_space_after = false;
    for (piece, start, end) in tokens {
        let (start, end) = (f64::from(*start), f64::from(*end));
        let piece = piece.replace('\u{2581}', " ");
        let clean = piece.trim();
        if clean.is_empty() {
            continue;
        }
        if let Some(prev) = current.last()
            && start - prev.end > 1.2
        {
            flush(&mut segments, &mut current, &mut text);
            no_space_after = false;
        }
        append_detokenized(&mut text, &mut no_space_after, clean);
        let sentence_end = clean.ends_with('.') || clean.ends_with('?') || clean.ends_with('!');
        current.push(Word {
            start,
            end,
            word: clean.to_string(),
            prob: 1.0,
        });
        if current.len() >= 12 || sentence_end {
            flush(&mut segments, &mut current, &mut text);
            no_space_after = false;
        }
    }
    flush(&mut segments, &mut current, &mut text);
    segments
}

pub fn transcribe_track(
    handle: &NemotronHandle,
    samples: &[f32],
    language: Option<&str>,
    bias: Option<&str>,
    cancel: Option<Arc<AtomicBool>>,
    mut on_progress: impl FnMut(f64),
) -> Result<TrackTranscript> {
    let mut nemotron = Nemotron::from_shared(handle);
    let lang = target_lang(language);
    nemotron
        .set_target_lang(lang)
        .map_err(|e| Error::Device(format!("nemotron lang: {e}")))?;
    if let Some(b) = bias {
        let phrases = parse_hotwords(b);
        let refs: Vec<&str> = phrases.iter().map(String::as_str).collect();
        if !refs.is_empty() {
            nemotron.set_hotwords(&refs, HOTWORD_ALPHA);
        }
    }

    if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Error::Device("cancelled".into()));
    }
    on_progress(samples.len() as f64 / 16000.0);
    let result = nemotron
        .transcribe_audio_with_timestamps(samples, Some(TimestampMode::Words))
        .map_err(|e| Error::Device(format!("nemotron timestamps: {e}")))?;
    let tokens: Vec<(String, f32, f32)> = result
        .tokens
        .into_iter()
        .map(|t| (t.text, t.start, t.end))
        .collect();
    let segments = words_to_segments(&tokens);
    Ok(TrackTranscript {
        language: lang.to_string(),
        segments,
    })
}

pub struct Resampler3To1 {
    history: VecDeque<f32>,
}

impl Default for Resampler3To1 {
    fn default() -> Self {
        Self { history: VecDeque::new() }
    }
}

impl Resampler3To1 {
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        self.history.extend(samples.iter().copied());
        let mut out = Vec::with_capacity(samples.len() / 3 + 1);
        while self.history.len() >= 6 {
            let v = self.history[0] * 0.1
                + self.history[1] * 0.2
                + self.history[2] * 0.4
                + self.history[3] * 0.2
                + self.history[4] * 0.1;
            out.push(v);
            self.history.drain(0..3);
        }
        out
    }

    pub fn finish(mut self) -> Vec<f32> {
        let mut out = Vec::new();
        while !self.history.is_empty() {
            out.push(self.history[0]);
            if self.history.len() <= 3 {
                break;
            }
            self.history.drain(0..3);
        }
        out
    }
}

struct LiveDiarizer {
    inner: Option<parakeet_rs::sortformer::Sortformer>,
    spans: Vec<(f64, f64, u32)>,
}

impl LiveDiarizer {
    fn new() -> Self {
        let inner = crate::diarize::find_models_dir()
            .map(|d| d.join("nemotron3_diar_v3.mm-int8.onnx"))
            .filter(|p| p.is_file())
            .and_then(|path| {
                let env = crate::diarize::onnx_env().ok()?.clone();
                let cfg = ExecutionConfig::new()
                    .with_environment(env)
                    .with_execution_provider(ExecutionProvider::Cpu)
                    .with_intra_threads(1);
                parakeet_rs::sortformer::Sortformer::with_config(
                    &path,
                    Some(cfg),
                    parakeet_rs::sortformer::DiarizationConfig::default(),
                )
                .ok()
            });
        Self { inner, spans: Vec::new() }
    }

    fn feed(&mut self, frame: &[f32]) {
        if let Some(sf) = &mut self.inner {
            if let Ok(segs) = sf.feed(frame) {
                for seg in segs {
                    self.spans.push((
                        seg.start as f64 / 16_000.0,
                        seg.end as f64 / 16_000.0,
                        seg.speaker_id as u32,
                    ));
                }
            }
        }
    }

    fn flush(&mut self) {
        if let Some(sf) = &mut self.inner {
            if let Ok(segs) = sf.flush() {
                for seg in segs {
                    self.spans.push((
                        seg.start as f64 / 16_000.0,
                        seg.end as f64 / 16_000.0,
                        seg.speaker_id as u32,
                    ));
                }
            }
        }
    }
}

pub struct LiveAsr {
    nemotron: Nemotron,
    resampler: Resampler3To1,
    buf_16k: Vec<f32>,
    diarizer: LiveDiarizer,
}

impl LiveAsr {
    pub fn new(handle: &NemotronHandle, language: Option<&str>, bias: Option<&str>) -> Result<Self> {
        let mut nemotron = Nemotron::from_shared(handle);
        nemotron
            .set_target_lang(target_lang(language))
            .map_err(|e| Error::Device(format!("nemotron lang: {e}")))?;
        if let Some(b) = bias {
            let phrases = parse_hotwords(b);
            let refs: Vec<&str> = phrases.iter().map(String::as_str).collect();
            if !refs.is_empty() {
                nemotron.set_hotwords(&refs, HOTWORD_ALPHA);
            }
        }
        Ok(Self {
            nemotron,
            resampler: Resampler3To1::default(),
            buf_16k: Vec::new(),
            diarizer: LiveDiarizer::new(),
        })
    }

    pub fn push_48k(&mut self, samples: &[f32]) -> Result<Option<String>> {
        let mut next = self.resampler.push(samples);
        if next.is_empty() {
            return Ok(None);
        }
        self.buf_16k.append(&mut next);
        let frame_len = self.nemotron.chunk_samples().max(8960);
        let mut changed = false;
        while self.buf_16k.len() >= frame_len {
            let rest = self.buf_16k.split_off(frame_len);
            let frame = std::mem::replace(&mut self.buf_16k, rest);
            self.nemotron
                .transcribe_chunk(&frame)
                .map_err(|e| Error::Device(format!("nemotron live chunk: {e}")))?;
            self.diarizer.feed(&frame);
            changed = true;
        }
        Ok(changed.then(|| self.nemotron.get_transcript()))
    }

    pub fn finish(mut self) -> Result<(String, Vec<(f64, f64, u32)>)> {
        let mut tail = self.resampler.finish();
        self.buf_16k.append(&mut tail);
        if !self.buf_16k.is_empty() {
            let frame_len = self.nemotron.chunk_samples().max(8960);
            self.buf_16k.resize(frame_len, 0.0);
            self.nemotron
                .transcribe_chunk(&self.buf_16k)
                .map_err(|e| Error::Device(format!("nemotron live tail: {e}")))?;
            self.diarizer.feed(&self.buf_16k);
        }
        self.diarizer.flush();
        Ok((self.nemotron.get_transcript(), self.diarizer.spans))
    }
}

pub fn write_partial(dir: &Path, file: &str, text: &str) -> Result<()> {
    let line = serde_json::json!({ "start": 0.0, "text": text.trim() });
    let content = format!("{line}\n");
    std::fs::write(dir.join(file), content)?;
    Ok(())
}

pub fn run_live_worker(
    dir: &Path,
    partial_file: &str,
    handle: &LiveAsrHandle,
    language: Option<&str>,
    bias: Option<&str>,
    rx: &crossbeam_channel::Receiver<Vec<f32>>,
    log: impl FnMut(String),
) {
    match handle {
        LiveAsrHandle::Nemotron(h) => {
            run_live_nemotron_worker(dir, partial_file, h, language, bias, rx, log)
        }
        LiveAsrHandle::TinyAsr(live) => run_live_tinyasr_worker(dir, partial_file, live, bias, rx, log),
    }
}

fn run_live_nemotron_worker(
    dir: &Path,
    partial_file: &str,
    handle: &NemotronHandle,
    language: Option<&str>,
    bias: Option<&str>,
    rx: &crossbeam_channel::Receiver<Vec<f32>>,
    mut log: impl FnMut(String),
) {
    let mut asr = match LiveAsr::new(handle, language, bias) {
        Ok(a) => a,
        Err(e) => {
            log(format!("live asr init failed: {e}"));
            return;
        }
    };
    let spans_file = partial_file.replace(".partial.jsonl", ".spans.partial.jsonl");
    let mut last_span_len = 0usize;
    loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(chunk) => match asr.push_48k(&chunk) {
                Ok(Some(text)) => {
                    if let Err(e) = write_partial(dir, partial_file, &text) {
                        log(format!("live partial write: {e}"));
                    }
                    if asr.diarizer.spans.len() > last_span_len {
                        last_span_len = asr.diarizer.spans.len();
                        let _ = write_spans_partial(dir, &spans_file, &asr.diarizer.spans);
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    log(format!("live asr stopped: {e}"));
                    return;
                }
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
    match asr.finish() {
        Ok((text, spans)) => {
            let _ = write_partial(dir, partial_file, &text);
            let _ = write_spans_partial(dir, &spans_file, &spans);
        }
        Err(e) => log(format!("live asr finish: {e}")),
    }
}

fn run_live_tinyasr_worker(
    dir: &Path,
    partial_file: &str,
    live: &crate::tiny_asr::TinyAsrLive,
    bias: Option<&str>,
    rx: &crossbeam_channel::Receiver<Vec<f32>>,
    mut log: impl FnMut(String),
) {
    let mut asr = match crate::tiny_asr::LiveRecognizer::new(&live.models, Some(&live.language), bias) {
        Ok(a) => a,
        Err(e) => {
            log(format!("live asr init failed: {e}"));
            return;
        }
    };
    let mut resampler = Resampler3To1::default();
    let mut buf_16k: Vec<f32> = Vec::new();
    let mut diarizer = LiveDiarizer::new();
    let spans_file = partial_file.replace(".partial.jsonl", ".spans.partial.jsonl");
    let mut last_span_len = 0usize;
    let mut last_text = String::new();
    let frame_len = 8960usize;
    loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(chunk) => {
                let next = resampler.push(&chunk);
                if next.is_empty() {
                    continue;
                }
                buf_16k.extend_from_slice(&next);
                while buf_16k.len() >= frame_len {
                    let rest = buf_16k.split_off(frame_len);
                    let frame = std::mem::replace(&mut buf_16k, rest);
                    diarizer.feed(&frame);
                }
                if asr.push_16k(&next) {
                    let text = asr.text().to_string();
                    if text != last_text {
                        last_text = text;
                        if let Err(e) = write_partial(dir, partial_file, &last_text) {
                            log(format!("live partial write: {e}"));
                        }
                    }
                }
                if diarizer.spans.len() > last_span_len {
                    last_span_len = diarizer.spans.len();
                    let _ = write_spans_partial(dir, &spans_file, &diarizer.spans);
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
    let tail = resampler.finish();
    if !tail.is_empty() {
        buf_16k.extend_from_slice(&tail);
        asr.push_16k(&tail);
    }
    if !buf_16k.is_empty() {
        if buf_16k.len() < frame_len {
            buf_16k.resize(frame_len, 0.0);
        }
        diarizer.feed(&buf_16k);
    }
    diarizer.flush();
    let text = asr.finish();
    let _ = write_partial(dir, partial_file, &text);
    let _ = write_spans_partial(dir, &spans_file, &diarizer.spans);
}

fn write_spans_partial(dir: &Path, file: &str, spans: &[(f64, f64, u32)]) -> Result<()> {
    let mut out = String::new();
    for &(start, end, speaker) in spans {
        out.push_str(&format!("{{\"start\":{start:.3},\"end\":{end:.3},\"speaker\":{speaker}}}
"));
    }
    std::fs::write(dir.join(file), out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{MAX_HOTWORDS, Resampler3To1, parse_hotwords, target_lang, words_to_segments};

    #[test]
    fn resampler_3to1_preserves_dc_and_length() {
        let mut r = Resampler3To1::default();
        let mut out = Vec::new();
        for block in 0..10 {
            out.extend(r.push(&vec![0.5f32; 4800 + block * 3]));
        }
        out.extend(r.finish());
        let expected = 48135 / 3;
        assert!((out.len() as i32 - expected as i32).abs() <= 3, "{}", out.len());
        for v in &out[2..out.len() - 2] {
            assert!((*v - 0.5).abs() < 1e-4);
        }
    }

    #[test]
    fn hotwords_split_trim_and_dedup() {
        let phrases = parse_hotwords(" Acme Corp, Projet Falcon\nacme corp, , VoLTE ");
        assert_eq!(phrases, vec!["Acme Corp", "Projet Falcon", "VoLTE"]);
        assert!(parse_hotwords("  ,\n ").is_empty());
    }

    #[test]
    fn target_lang_maps_french_english_and_auto() {
        assert_eq!(target_lang(Some("fr")), "fr-FR");
        assert_eq!(target_lang(Some("FR")), "fr-FR");
        assert_eq!(target_lang(Some("en")), "en-US");
        assert_eq!(target_lang(None), "auto");
        assert_eq!(target_lang(Some("de")), "auto");
    }

    #[test]
    fn hotwords_strip_comments_short_fragments_and_cap() {
        let raw = "# Whisper initial_prompt bias list\n# '#' lines are stripped by tools/transcribe.py\nE, SA, VoLTE, PoP, volte, 5G, Sara";
        let hw = parse_hotwords(raw);
        assert_eq!(hw, vec!["VoLTE", "PoP", "5G", "Sara"]);
        let many: String = (0..50).map(|i| format!("term{i},")).collect();
        assert_eq!(parse_hotwords(&many).len(), MAX_HOTWORDS);
    }

    #[test]
    fn detokenizes_punctuation_and_quotes_without_stray_spaces() {
        let cases: Vec<(Vec<&str>, &str)> = vec![
            (vec!["Yeah", ",", "usage"], "Yeah, usage"),
            (vec!["via", "E", "."], "via E."),
            (vec!["'", "'", "'", "Lines", "Are"], "'Lines Are"),
            (vec!["we", "'", "happy"], "we' happy"),
            (vec!["hello", "(", "world", ")"], "hello (world)"),
            (vec!["▁Bonjour", "▁monde", ",", "▁ça", "va", "!"], "Bonjour monde, ça va!"),
        ];
        for (pieces, expected) in cases {
            let toks: Vec<(String, f32, f32)> = pieces
                .iter()
                .enumerate()
                .map(|(i, p)| ((*p).into(), i as f32 * 0.2, i as f32 * 0.2 + 0.15))
                .collect();
            let segs = words_to_segments(&toks);
            assert_eq!(segs.len(), 1, "{pieces:?}");
            assert_eq!(segs[0].text, expected, "{pieces:?}");
        }
    }

    #[test]
    fn words_group_on_sentence_pause_and_twelve_words() {
        let toks = vec![
            ("Bonjour".into(), 0.0, 0.3),
            (" monde".into(), 0.3, 0.6),
            (".".into(), 0.6, 0.7),
            ("Suite".into(), 2.5, 2.8),
            (" ici".into(), 2.8, 3.0),
        ];
        let segs = words_to_segments(&toks);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].words.len(), 3);
        assert_eq!(segs[1].start, 2.5);
    }
}
