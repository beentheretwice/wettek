use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parakeet_rs::{ExecutionConfig, ExecutionProvider, Nemotron, NemotronHandle, TimestampMode};

use crate::error::{Error, Result};
use crate::transcript::{Segment, TrackTranscript, Word};

pub const ENGINE_NAME: &str = "nemotron-3.5-int8";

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
    let dir = models_dir().ok_or_else(|| Error::Device("nemotron models missing".into()))?;
    let env = crate::diarize::onnx_env()?.clone();
    let config = ExecutionConfig::new()
        .with_environment(env)
        .with_execution_provider(ExecutionProvider::Cpu)
        .with_intra_threads(4);
    NemotronHandle::from_pretrained(&dir, Some(config))
        .map_err(|e| Error::Device(format!("load nemotron: {e}")))
}

pub fn parse_hotwords(bias: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in bias.split(['\n', ',']) {
        let phrase = raw.trim();
        if phrase.is_empty() {
            continue;
        }
        if !out.iter().any(|p| p.eq_ignore_ascii_case(phrase)) {
            out.push(phrase.to_string());
        }
        if out.len() >= 100 {
            break;
        }
    }
    out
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

    for (piece, start, end) in tokens {
        let (start, end) = (f64::from(*start), f64::from(*end));
        let piece = piece.replace('\u{2581}', " ");
        if let Some(prev) = current.last()
            && start - prev.end > 1.2
        {
            flush(&mut segments, &mut current, &mut text);
        }
        if !piece.starts_with(' ') && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&piece);
        let sentence_end = piece.ends_with('.') || piece.ends_with('?') || piece.ends_with('!');
        current.push(Word {
            start,
            end,
            word: piece,
            prob: 1.0,
        });
        if current.len() >= 12 || sentence_end {
            flush(&mut segments, &mut current, &mut text);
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
            nemotron.set_hotwords(&refs, 1.5);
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

#[cfg(test)]
mod tests {
    use super::{parse_hotwords, target_lang, words_to_segments};

    #[test]
    fn hotwords_split_trim_and_dedup() {
        let phrases = parse_hotwords(" Acme Corp, Projet Falcon\nacme corp, , IPX ");
        assert_eq!(phrases, vec!["Acme Corp", "Projet Falcon", "IPX"]);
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
