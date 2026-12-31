//! TinyASR (Telegram) integration: official Rust recognizer and INT4 language packs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{Error, Result};
use crate::transcript::{Segment, TrackTranscript, Word};

pub const ENGINE_NAME: &str = "tinyasr-int4";
pub const DIR_NAME: &str = "tinyasr";
pub const VAD_FILE: &str = "silero_vad.onnx";
pub const LID_FILE: &str = "tinylid.bin";
pub const PARA_FILE: &str = "tinypar.tpar";

pub const PACKS: &[(&str, &[&str])] = &[
    ("am.tzf", &["am"]),
    ("ar.tzf", &["ar"]),
    ("be.tzf", &["be"]),
    ("bg-sr-hr-bs-sl-mk.tzf", &["bg", "sr", "hr", "bs", "sl", "mk"]),
    ("bn.tzf", &["bn"]),
    ("el.tzf", &["el"]),
    ("en-es-it-pt.tzf", &["en", "es", "it", "pt"]),
    ("en-fa.tzf", &["en", "fa"]),
    ("en-km.tzf", &["en", "km"]),
    ("en-ru-uk.tzf", &["en", "ru", "uk"]),
    ("fa.tzf", &["fa"]),
    ("fr-de.tzf", &["fr", "de"]),
    ("gu-bn-pa-si-or-as.tzf", &["gu", "bn", "pa", "si", "or", "as"]),
    ("he.tzf", &["he"]),
    ("hi-mr-ur.tzf", &["hi", "mr", "ur"]),
    ("hu-fi-et.tzf", &["hu", "fi", "et"]),
    ("id-ms.tzf", &["id", "ms"]),
    ("ja.tzf", &["ja"]),
    ("ka-hy.tzf", &["ka", "hy"]),
    ("kk-ky.tzf", &["kk", "ky"]),
    ("ko.tzf", &["ko"]),
    ("ku.tzf", &["ku"]),
    ("lt-lv.tzf", &["lt", "lv"]),
    ("mn.tzf", &["mn"]),
    ("my.tzf", &["my"]),
    ("nl-sv-no-da-is-af.tzf", &["nl", "sv", "no", "da", "is", "af"]),
    ("pl-cs-sk.tzf", &["pl", "cs", "sk"]),
    ("ro-sq.tzf", &["ro", "sq"]),
    ("ta-te-kn-ml.tzf", &["ta", "te", "kn", "ml"]),
    ("tg.tzf", &["tg"]),
    ("th-lo.tzf", &["th", "lo"]),
    ("tk.tzf", &["tk"]),
    ("tr-az.tzf", &["tr", "az"]),
    ("tt-ba.tzf", &["tt", "ba"]),
    ("uz.tzf", &["uz"]),
    ("vi.tzf", &["vi"]),
    ("yue.tzf", &["yue"]),
    ("zh.tzf", &["zh"]),
];

pub fn models_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("tools").join("models").join(DIR_NAME));
            candidates.push(dir.join("..").join("..").join("tools").join("models").join(DIR_NAME));
        }
    }
    candidates.push(PathBuf::from("tools").join("models").join(DIR_NAME));
    candidates.into_iter().find(|d| d.join(VAD_FILE).is_file())
}

pub fn hint_code(language: Option<&str>) -> Option<String> {
    let raw = language?.trim().to_ascii_lowercase();
    if raw.is_empty() || raw == "auto" {
        return None;
    }
    Some(raw.split(['-', '_']).next().unwrap_or("").to_string())
}

pub fn pack_for_language(language: &str) -> Option<&'static str> {
    let base = hint_code(Some(language))?;
    PACKS
        .iter()
        .find(|(_, codes)| codes.iter().any(|c| c.eq_ignore_ascii_case(&base)))
        .map(|(pack, _)| *pack)
}

pub fn available_codes(dir: &Path) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (pack, codes) in PACKS {
        if dir.join(pack).is_file() {
            out.extend_from_slice(codes);
        }
    }
    out
}

pub fn models_present() -> bool {
    models_dir().is_some_and(|dir| !available_codes(&dir).is_empty())
}

pub fn ready_for(language: Option<&str>) -> bool {
    let Some(dir) = models_dir() else { return false; };
    if !dir.join(VAD_FILE).is_file() {
        return false;
    }
    match hint_code(language) {
        Some(code) => pack_for_language(&code).is_some_and(|pack| dir.join(pack).is_file()),
        None => !available_codes(&dir).is_empty(),
    }
}

pub fn render_words<'a>(words: impl IntoIterator<Item = &'a tinyasr::Word>) -> String {
    let mut out = String::new();
    for w in words {
        if w.text.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join && !out.ends_with(char::is_whitespace) {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out.trim().to_string()
}

fn load_lid(dir: &Path) -> Option<tinyasr::lid::Model> {
    let mut model = tinyasr::lid::Model::from_file(dir.join(LID_FILE)).ok()?;
    if let Ok(vad) = std::fs::read(dir.join(VAD_FILE)) {
        let _ = model.set_vad(&vad);
    }
    Some(model)
}

pub fn resolve_language(dir: &Path, samples: &[f32], language: Option<&str>) -> Result<String> {
    let candidates = available_codes(dir);
    if candidates.is_empty() {
        return Err(Error::Device("tinyasr models missing".into()));
    }
    if let Some(code) = hint_code(language) {
        let pack = pack_for_language(&code)
            .ok_or_else(|| Error::Device(format!("tinyasr language not supported: {code}")))?;
        if !dir.join(pack).is_file() {
            return Err(Error::Device(format!("tinyasr pack missing for {code}: {pack}")));
        }
        return Ok(code);
    }
    if !samples.is_empty() {
        if let Some(lid) = load_lid(dir) {
            if let Some((lang, _)) = lid.detect(samples, &candidates) {
                if candidates.iter().any(|c| c.eq_ignore_ascii_case(&lang)) {
                    return Ok(lang);
                }
            }
        }
    }
    for preferred in ["en", "fr"] {
        if candidates.iter().any(|c| *c == preferred) {
            return Ok(preferred.to_string());
        }
    }
    Ok(candidates[0].to_string())
}

fn load_models_for(dir: &Path, code: &str, threads: usize) -> Result<Arc<tinyasr::Models>> {
    let pack = pack_for_language(code)
        .ok_or_else(|| Error::Device(format!("tinyasr language not supported: {code}")))?;
    let pack_path = dir.join(pack);
    if !pack_path.is_file() {
        return Err(Error::Device(format!("tinyasr pack missing: {pack}")));
    }
    let vad_path = dir.join(VAD_FILE);
    let mut models = tinyasr::Models::load_file(&pack_path, &vad_path)
        .map_err(|e| Error::Device(format!("load tinyasr: {e}")))?;
    let para = dir.join(PARA_FILE);
    if para.is_file() {
        models
            .set_para_file(Some(&para))
            .map_err(|e| Error::Device(format!("load tinypar: {e}")))?;
    }
    models.set_threads(threads.max(1));
    Ok(Arc::new(models))
}

pub struct Pool {
    dir: PathBuf,
    threads: usize,
    loaded: HashMap<String, Arc<tinyasr::Models>>,
}

impl Pool {
    pub fn new(threads: usize) -> Result<Self> {
        let dir = models_dir().ok_or_else(|| Error::Device("tinyasr models missing".into()))?;
        Ok(Self { dir, threads: threads.max(1), loaded: HashMap::new() })
    }

    pub fn transcribe(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        bias: Option<&str>,
        cancel: Option<Arc<AtomicBool>>,
        mut on_progress: impl FnMut(f64),
    ) -> Result<TrackTranscript> {
        let code = resolve_language(&self.dir, samples, language)?;
        let models = match self.loaded.get(&code) {
            Some(m) => m.clone(),
            None => {
                let m = load_models_for(&self.dir, &code, self.threads)?;
                self.loaded.insert(code.clone(), m.clone());
                m
            }
        };
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(Error::Device("cancelled".into()));
        }
        let mut tr = tinyasr::Transcription::new(&models, &code, tinyasr::DEFAULT_BEAM)
            .map_err(|e| Error::Device(format!("tinyasr init: {e}")))?;
        if let Some(b) = bias {
            let phrases = crate::asr::parse_hotwords(b);
            if !phrases.is_empty() {
                let refs: Vec<&str> = phrases.iter().map(String::as_str).collect();
                tr.set_context_phrases(&refs, tinyasr::DEFAULT_CONTEXT_SCORE);
            }
        }
        tr.push(samples);
        tr.finish();
        let mut segments = Vec::new();
        let mut last_progress = 0.0f64;
        loop {
            if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(Error::Device("cancelled".into()));
            }
            let Some(piece) = tr.next() else { break; };
            if piece.is_empty() {
                continue;
            }
            let text = render_words(piece.iter());
            if text.is_empty() {
                continue;
            }
            let start = piece.first().map(|w| f64::from(w.start)).unwrap_or(0.0);
            let end = piece.last().map(|w| f64::from(w.end)).unwrap_or(start);
            let words = piece
                .iter()
                .map(|w| Word {
                    start: f64::from(w.start),
                    end: f64::from(w.end),
                    word: w.text.clone(),
                    prob: 1.0,
                })
                .collect();
            segments.push(Segment { start, end, text, words });
            let pos = f64::from(tr.position());
            if pos > last_progress {
                last_progress = pos;
                on_progress(pos);
            }
        }
        on_progress(samples.len() as f64 / 16_000.0);
        Ok(TrackTranscript { language: tr.lang().to_string(), segments })
    }
}

#[derive(Clone)]
pub struct TinyAsrLive {
    pub models: Arc<tinyasr::Models>,
    pub language: String,
}

pub fn select_live_code(codes: &[&str], language: Option<&str>) -> Result<String> {
    if codes.is_empty() {
        return Err(Error::Device("tinyasr model has no languages".into()));
    }
    if let Some(c) = hint_code(language) {
        if let Some(found) = codes.iter().find(|code| {
            code.eq_ignore_ascii_case(&c)
                || code
                    .split(['-', '_'])
                    .next()
                    .is_some_and(|p| p.eq_ignore_ascii_case(&c))
        }) {
            return Ok((*found).to_string());
        }
        return Err(Error::Device(format!("tinyasr pack missing for {c}")));
    }
    for preferred in ["en", "fr"] {
        if codes.iter().any(|c| *c == preferred) {
            return Ok(preferred.to_string());
        }
    }
    Ok(codes[0].to_string())
}

pub fn load_live(language: Option<&str>, threads: usize) -> Result<TinyAsrLive> {
    let dir = models_dir().ok_or_else(|| Error::Device("tinyasr models missing".into()))?;
    let codes = available_codes(&dir);
    let code = select_live_code(&codes, language)?;
    let models = load_models_for(&dir, &code, threads)?;
    Ok(TinyAsrLive { models, language: code })
}

pub struct LiveRecognizer<'m> {
    session: tinyasr::Session<'m>,
    committed: Vec<tinyasr::Word>,
    open: Vec<tinyasr::Word>,
    tail: Vec<tinyasr::Word>,
    text: String,
}

impl<'m> LiveRecognizer<'m> {
    pub fn new(models: &'m tinyasr::Models, language: Option<&str>, bias: Option<&str>) -> Result<Self> {
        let langs = models.langs();
        let code = select_live_code(&langs, language)?;
        let options = tinyasr::Options { beam: tinyasr::DEFAULT_BEAM, ..Default::default() };
        let mut session = tinyasr::Session::new(models, &code, options)
            .map_err(|e| Error::Device(format!("tinyasr live init: {e}")))?;
        if let Some(b) = bias {
            let phrases = crate::asr::parse_hotwords(b);
            if !phrases.is_empty() {
                let refs: Vec<&str> = phrases.iter().map(String::as_str).collect();
                session.set_context_phrases(&refs, tinyasr::DEFAULT_CONTEXT_SCORE);
            }
        }
        Ok(Self {
            session,
            committed: Vec::new(),
            open: Vec::new(),
            tail: Vec::new(),
            text: String::new(),
        })
    }

    fn apply(&mut self, events: Vec<tinyasr::Event>) -> bool {
        for ev in events {
            match ev {
                tinyasr::Event::Commit(words) => self.committed.extend(words),
                tinyasr::Event::Replace(words) => {
                    self.committed = words;
                    self.open.clear();
                    self.tail.clear();
                }
                tinyasr::Event::Partial { open, tail } => {
                    self.open = open;
                    self.tail = tail;
                }
                tinyasr::Event::Eou { .. } => {}
            }
        }
        let next = render_words(
            self.committed.iter().chain(self.open.iter()).chain(self.tail.iter()),
        );
        let changed = next != self.text;
        if changed {
            self.text = next;
        }
        changed
    }

    pub fn push_16k(&mut self, samples: &[f32]) -> bool {
        let events = self.session.push(samples);
        self.apply(events)
    }

    pub fn finish(&mut self) -> String {
        let events = self.session.finish();
        self.apply(events);
        self.text.clone()
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> tinyasr::Word {
        tinyasr::Word { text: text.into(), start: 0.0, end: 1.0, join }
    }

    #[test]
    fn hint_code_normalizes_variants_and_auto() {
        assert_eq!(hint_code(Some("fr-FR")).as_deref(), Some("fr"));
        assert_eq!(hint_code(Some("en_US")).as_deref(), Some("en"));
        assert_eq!(hint_code(Some("auto")), None);
        assert_eq!(hint_code(Some("")), None);
        assert_eq!(hint_code(None), None);
    }

    #[test]
    fn pack_for_language_maps_official_packs() {
        assert_eq!(pack_for_language("en"), Some("en-es-it-pt.tzf"));
        assert_eq!(pack_for_language("es"), Some("en-es-it-pt.tzf"));
        assert_eq!(pack_for_language("fr-FR"), Some("fr-de.tzf"));
        assert_eq!(pack_for_language("de"), Some("fr-de.tzf"));
        assert_eq!(pack_for_language("ja"), Some("ja.tzf"));
        assert_eq!(pack_for_language("xx"), None);
    }

    #[test]
    fn render_words_respects_join_and_spacing() {
        let words = vec![
            word("Bonjour", false),
            word(",", true),
            word("monde", false),
            word(".", true),
        ];
        assert_eq!(render_words(words.iter()), "Bonjour, monde.");
        let joined = vec![word("你", false), word("好", true), word("。", true)];
        assert_eq!(render_words(joined.iter()), "你好。");
    }

    #[test]
    fn select_live_code_prefers_requested_then_available() {
        assert_eq!(select_live_code(&["en", "es", "it", "pt"], Some("en-US")).unwrap(), "en");
        assert_eq!(select_live_code(&["fr", "de"], Some("fr")).unwrap(), "fr");
        assert!(select_live_code(&["en"], Some("fr")).is_err());
        assert_eq!(select_live_code(&["fr", "de"], None).unwrap(), "fr");
        assert_eq!(select_live_code(&["es", "it"], None).unwrap(), "es");
        assert!(select_live_code(&[], None).is_err());
    }

    #[test]
    fn ready_for_checks_the_requested_pack() {
        let dir = std::env::temp_dir().join(format!("wettek-tinyasr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(VAD_FILE), b"vad").unwrap();
        assert!(available_codes(&dir).is_empty());
        std::fs::write(dir.join("en-es-it-pt.tzf"), b"pack").unwrap();
        assert_eq!(available_codes(&dir), vec!["en", "es", "it", "pt"]);
        assert!(pack_for_language("fr").is_some());
        assert!(resolve_language(&dir, &[], Some("fr")).is_err());
        assert_eq!(resolve_language(&dir, &[], Some("en")).unwrap(), "en");
        assert_eq!(resolve_language(&dir, &[], None).unwrap(), "en");
        std::fs::remove_dir_all(&dir).ok();
    }
}
