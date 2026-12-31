

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LlmProfile {
    pub name: String,
    #[serde(default = "default_api_format")]
    pub api_format: String,
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
}

impl LlmProfile {
    pub fn kimi_default() -> Self {
        Self {
            name: "kimi".into(),
            api_format: default_api_format(),
            base_url: default_base_url(),
            model: default_model(),
            api_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_base_url")]
    pub llm_base_url: String,
    #[serde(default = "default_model")]
    pub llm_model: String,
    #[serde(default)]
    pub llm_api_key: String,
    #[serde(default)]
    pub llm_api_key_file: String,
    #[serde(default = "default_max_transcript_chars")]
    pub max_transcript_chars: usize,
    /// "auto" (OS UI language) | "en" | "fr"
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub auto_notes: bool,
    /// Whisper bias terms edited in Settings; overrides vocab.txt when set.
    #[serde(default)]
    pub vocab_prompt: String,
    /// Extra global instructions appended to the summarize system prompt.
    #[serde(default)]
    pub summary_extra: String,
    /// The user's name: injected into the summarize identity block and the
    /// whisper bias so transcripts and action items use it.
    #[serde(default)]
    pub user_name: String,
    /// Plain respelling, stressed syllable in caps ("ah-MEE-nah"); helps the
    /// LLM match mis-transcribed variants of the user's name.
    #[serde(default)]
    pub user_name_pronunciation: String,
    /// Forced summary language ("French", "English", …); empty = follow the
    /// conversation's language.
    #[serde(default)]
    pub summary_language: String,
    /// Wire format of the LLM endpoint: "openai" (chat/completions) or
    /// "anthropic" (Messages API).
    #[serde(default = "default_api_format")]
    pub llm_api_format: String,
    /// Python interpreter used for transcription; empty = auto-detect.
    #[serde(default)]
    pub python_path: String,
    /// Offline ASR engine: "nemotron" (native Rust) | "tinyasr" (Telegram native Rust) | "whisper" (faster-whisper).
    #[serde(default = "default_asr_engine")]
    pub asr_engine: String,
    /// Spoken language hint for Nemotron ("auto" | "en" | "fr").
    #[serde(default = "default_language")]
    pub language_target: String,
    /// "system" | "default" | "dark".
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Stop the recording automatically after prolonged silence (with a
    /// countdown warning); transcription + summary chain via Automatic notes.
    #[serde(default = "default_true")]
    pub auto_stop_silence: bool,
    #[serde(default = "default_silence_minutes")]
    pub silence_minutes: u32,
    #[serde(default = "default_true")]
    pub detect_meetings: bool,
    #[serde(default)]
    pub auto_record_meetings: bool,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default = "default_player_volume")]
    pub player_volume: f32,
    /// Library date filter: "all" | "1w" | "2w" | "1m" | "3m" | "6m".
    #[serde(default = "default_library_filter")]
    pub library_filter: String,
    /// faster-whisper model size ("tiny" | "base" | "small" | "medium" | "large-v3-turbo" | "distil-small.en" | "distil-medium.en").
    #[serde(default = "default_whisper_model")]
    pub whisper_model: String,
    /// faster-whisper CPU threads (0 = auto physical cores).
    #[serde(default)]
    pub whisper_cpu_threads: u32,
    /// faster-whisper beam search width (1 = greedy, 5 = default).
    #[serde(default = "default_whisper_beam")]
    pub whisper_beam_size: u32,
    /// faster-whisper batch size (1 = sequential chunks, >1 = BatchedInferencePipeline).
    #[serde(default = "default_whisper_batch")]
    pub whisper_batch_size: u32,
    /// Active library tag filter ("" = all tags).
    #[serde(default)]
    pub library_tag: String,
    /// Named LLM connection profiles; the active profile mirrors into `llm_*` on save/load.
    #[serde(default)]
    pub llm_profiles: Vec<LlmProfile>,
    #[serde(default = "default_active_llm_profile")]
    pub active_llm_profile: String,
}

fn default_base_url() -> String {
    "https://api.kimi.com/coding/v1".into()
}
fn default_model() -> String {
    "kimi-for-coding".into()
}
fn default_theme() -> String {
    "yellow".into()
}

fn default_true() -> bool {
    true
}

fn default_player_volume() -> f32 {
    0.8
}

fn default_library_filter() -> String {
    "all".into()
}

fn default_whisper_model() -> String {
    "small".into()
}

fn default_whisper_beam() -> u32 {
    5
}

fn default_whisper_batch() -> u32 {
    1
}

fn default_active_llm_profile() -> String {
    "kimi".into()
}

fn default_silence_minutes() -> u32 {
    5
}

fn default_api_format() -> String {
    "openai".into()
}

fn default_language() -> String {
    "auto".into()
}

fn default_asr_engine() -> String {
    "nemotron".into()
}

fn default_max_transcript_chars() -> usize {
    120_000
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            llm_base_url: default_base_url(),
            llm_model: default_model(),
            llm_api_key: String::new(),
            llm_api_key_file: String::new(),
            max_transcript_chars: default_max_transcript_chars(),
            language: default_language(),
            theme: default_theme(),
            auto_notes: false,
            vocab_prompt: String::new(),
            summary_extra: String::new(),
            user_name: String::new(),
            user_name_pronunciation: String::new(),
            summary_language: String::new(),
            llm_api_format: default_api_format(),
            python_path: String::new(),
            asr_engine: default_asr_engine(),
            language_target: default_language(),
            auto_stop_silence: true,
            silence_minutes: 5,
            detect_meetings: true,
            auto_record_meetings: false,
            launch_at_startup: false,
            player_volume: 0.8,
            library_filter: default_library_filter(),
            whisper_model: default_whisper_model(),
            whisper_cpu_threads: 0,
            whisper_beam_size: default_whisper_beam(),
            whisper_batch_size: default_whisper_batch(),
            library_tag: String::new(),
            llm_profiles: vec![LlmProfile::kimi_default()],
            active_llm_profile: default_active_llm_profile(),
        }
    }
}

fn sanitize_suffix(raw: &str) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if clean.is_empty() { None } else { Some(clean) }
}

pub fn instance_suffix() -> Option<String> {
    let raw = std::env::var("WETTEK_INSTANCE_SUFFIX").ok()?;
    sanitize_suffix(&raw)
}

pub fn test_instance_dir() -> Option<PathBuf> {
    instance_suffix().map(|s| std::env::temp_dir().join(format!("WettekNotes-test-{s}")))
}

fn real_settings_path() -> PathBuf {
    let base = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    base.join("WettekNotes").join("settings.json")
}

pub fn settings_path() -> PathBuf {
    match test_instance_dir() {
        Some(dir) => dir.join("settings.json"),
        None => real_settings_path(),
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = settings_path();
        if let Some(dir) = test_instance_dir() {
            if !path.is_file() {
                let _ = fs::create_dir_all(&dir);
                if let Ok(raw) = fs::read_to_string(real_settings_path()) {
                    let _ = fs::write(&path, raw);
                }
            }
        }
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        let mut s: Settings = fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        s.ensure_llm_profiles();
        s
    }

    pub fn ensure_llm_profiles(&mut self) {
        if self.llm_profiles.is_empty() {
            self.llm_profiles.push(LlmProfile {
                name: "kimi".into(),
                api_format: self.llm_api_format.clone(),
                base_url: self.llm_base_url.clone(),
                model: self.llm_model.clone(),
                api_key: self.llm_api_key.clone(),
            });
            self.active_llm_profile = "kimi".into();
        }
        if !self.llm_profiles.iter().any(|p| p.name == self.active_llm_profile) {
            self.active_llm_profile = self.llm_profiles[0].name.clone();
        }
        self.sync_active_llm_fields();
    }

    pub fn active_llm_index(&self) -> usize {
        self.llm_profiles
            .iter()
            .position(|p| p.name == self.active_llm_profile)
            .unwrap_or(0)
    }

    pub fn sync_active_llm_fields(&mut self) {
        if let Some(p) = self.llm_profiles.get(self.active_llm_index()) {
            self.llm_api_format = p.api_format.clone();
            self.llm_base_url = p.base_url.clone();
            self.llm_model = p.model.clone();
            self.llm_api_key = p.api_key.clone();
        }
    }

    fn unique_profile_name(&self, wanted: &str) -> String {
        let base = wanted.trim();
        let base = if base.is_empty() { "profile" } else { base };
        if !self.llm_profiles.iter().any(|p| p.name.eq_ignore_ascii_case(base)) {
            return base.to_string();
        }
        for i in 2..100 {
            let cand = format!("{base}-{i}");
            if !self.llm_profiles.iter().any(|p| p.name.eq_ignore_ascii_case(&cand)) {
                return cand;
            }
        }
        format!("{base}-{}", self.llm_profiles.len() + 1)
    }

    pub fn add_llm_profile(&mut self, name: &str) -> usize {
        let clean = self.unique_profile_name(name);
        let mut next = self.llm_profiles[self.active_llm_index()].clone();
        next.name = clean.clone();
        self.llm_profiles.push(next);
        self.active_llm_profile = clean;
        self.sync_active_llm_fields();
        self.llm_profiles.len() - 1
    }

    pub fn upsert_llm_profile(&mut self, original_name: Option<&str>, profile: LlmProfile) -> bool {
        let name = profile.name.trim().to_string();
        if name.is_empty() || profile.base_url.trim().is_empty() || profile.model.trim().is_empty() {
            return false;
        }
        let mut clean = profile;
        clean.name = name.clone();
        match original_name {
            None => {
                if self.llm_profiles.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
                    return false;
                }
                self.llm_profiles.push(clean);
                self.active_llm_profile = name;
                self.sync_active_llm_fields();
                true
            }
            Some(orig) => {
                let Some(idx) = self.llm_profiles.iter().position(|p| p.name == orig) else {
                    return false;
                };
                if self.llm_profiles.iter().enumerate().any(|(i, p)| i != idx && p.name.eq_ignore_ascii_case(&name)) {
                    return false;
                }
                self.llm_profiles[idx] = clean;
                self.active_llm_profile = name;
                self.sync_active_llm_fields();
                true
            }
        }
    }

    pub fn remove_active_llm_profile(&mut self) -> bool {
        if self.llm_profiles.len() <= 1 {
            return false;
        }
        let idx = self.active_llm_index();
        self.llm_profiles.remove(idx);
        self.active_llm_profile = self.llm_profiles[0].name.clone();
        self.sync_active_llm_fields();
        true
    }

    pub fn rename_active_llm_profile(&mut self, new_name: &str) {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return;
        }
        let idx = self.active_llm_index();
        let taken = self.llm_profiles.iter().enumerate().any(|(i, p)| i != idx && p.name.eq_ignore_ascii_case(trimmed));
        if taken {
            return;
        }
        self.llm_profiles[idx].name = trimmed.to_string();
        self.active_llm_profile = trimmed.to_string();
    }

    pub fn save(&self) -> Result<()> {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| Error::Device(format!("settings serialize: {e}")))?;
        fs::write(&path, json)?;
        Ok(())
    }

    /// Resolve the API key (see module docs for the order).
    pub fn resolve_api_key(&self) -> Option<String> {
        self.resolve_api_key_with(&pi_auth_path())
    }

    /// Testable core: `pi_auth` is the path of pi's auth.json.
    pub fn resolve_api_key_with(&self, pi_auth: &Path) -> Option<String> {
        if !self.llm_api_key.trim().is_empty() {
            return Some(self.llm_api_key.trim().to_string());
        }
        if !self.llm_api_key_file.trim().is_empty() {
            if let Ok(k) = fs::read_to_string(self.llm_api_key_file.trim()) {
                let k = k.trim().to_string();
                if !k.is_empty() {
                    return Some(k);
                }
            }
        }
        if let Ok(s) = fs::read_to_string(pi_auth) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                if let Some(k) = v.get("kimi-coding").and_then(|e| e.get("key")).and_then(|k| k.as_str()) {
                    let k = k.trim().to_string();
                    if !k.is_empty() {
                        return Some(k);
                    }
                }
            }
        }
        for var in ["KIMI_API_KEY", "OPENAI_COMPATIBLE_API_KEY"] {
            if let Ok(k) = std::env::var(var) {
                let k = k.trim().to_string();
                if !k.is_empty() {
                    return Some(k);
                }
            }
        }
        if self.is_loopback_llm() {
            return Some("wettek-loopback".to_string());
        }
        None
    }

    /// True when the LLM endpoint is a loopback address — local servers such as
    /// llama-server accept any (or no) API key, so a dummy key is safe there.
    pub fn is_loopback_llm(&self) -> bool {
        let base = self.llm_base_url.trim().to_lowercase();
        let rest = base
            .strip_prefix("https://")
            .or_else(|| base.strip_prefix("http://"))
            .unwrap_or(&base);
        let host = rest.split('/').next().unwrap_or("");
        let host = host.split(':').next().unwrap_or("");
        host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "[::1]"
    }
}

fn pi_auth_path() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".pi")
        .join("agent")
        .join("auth.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_llm_config_migrates_to_kimi_profile() {
        let dir = std::env::temp_dir().join(format!("wettek-llm-mig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        std::fs::write(&p, "{\"llm_model\":\"custom-kimi\",\"llm_base_url\":\"https://example.test/v1\",\"llm_api_format\":\"openai\"}").unwrap();
        let s = Settings::load_from(&p);
        assert_eq!(s.llm_profiles.len(), 1);
        assert_eq!(s.llm_profiles[0].name, "kimi");
        assert_eq!(s.active_llm_profile, "kimi");
        assert_eq!(s.llm_model, "custom-kimi");
        assert_eq!(s.llm_base_url, "https://example.test/v1");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn upsert_llm_profile_adds_and_edits_with_uniqueness_guard() {
        let mut s = Settings::default();
        let mut p = LlmProfile::kimi_default();
        p.name = "local".into();
        p.base_url = "http://127.0.0.1:8080/v1".into();
        assert!(s.upsert_llm_profile(None, p.clone()));
        assert_eq!(s.llm_profiles.len(), 2);
        assert_eq!(s.active_llm_profile, "local");
        assert!(!s.upsert_llm_profile(None, p.clone()), "duplicate name on add must fail");
        p.model = "granite-4.2-3b".into();
        assert!(s.upsert_llm_profile(Some("local"), p.clone()));
        assert_eq!(s.llm_model, "granite-4.2-3b");
        p.name = "kimi".into();
        assert!(!s.upsert_llm_profile(Some("local"), p), "rename collision must fail");
        assert_eq!(s.llm_profiles.len(), 2);
    }

    #[test]
    fn llm_profile_add_switch_remove_syncs_legacy_fields() {
        let mut s = Settings::default();
        s.llm_model = "kimi-for-coding".into();
        s.sync_active_llm_fields();
        s.add_llm_profile("local-granite");
        let idx = s.active_llm_index();
        s.llm_profiles[idx].base_url = "http://127.0.0.1:8080/v1".into();
        s.llm_profiles[idx].model = "granite-4.2-3b".into();
        s.sync_active_llm_fields();
        assert_eq!(s.llm_base_url, "http://127.0.0.1:8080/v1");
        s.active_llm_profile = "kimi".into();
        s.sync_active_llm_fields();
        assert_eq!(s.llm_model, "kimi-for-coding");
        assert!(s.remove_active_llm_profile());
        assert_eq!(s.llm_profiles.len(), 1);
        assert!(!s.remove_active_llm_profile());
    }

    #[test]
    fn sanitize_suffix_keeps_safe_chars() {
        assert_eq!(sanitize_suffix("ui-test_1"), Some("ui-test_1".into()));
        assert_eq!(sanitize_suffix("..\\evil path!"), Some("evilpath".into()));
        assert_eq!(sanitize_suffix("!!!"), None);
        assert_eq!(sanitize_suffix(""), None);
    }

    #[test]
    fn defaults_are_kimi() {
        let s = Settings::default();
        assert_eq!(s.llm_base_url, "https://api.kimi.com/coding/v1");
        assert_eq!(s.llm_model, "kimi-for-coding");
        assert!(s.max_transcript_chars > 10_000);
    }

    #[test]
    fn partial_json_gets_defaults() {
        let s: Settings = serde_json::from_str(r#"{"llm_model":"other"}"#).unwrap();
        assert_eq!(s.llm_model, "other");
        assert_eq!(s.llm_base_url, "https://api.kimi.com/coding/v1");
    }

    #[test]
    fn asr_engine_defaults_to_nemotron() {
        assert_eq!(Settings::default().asr_engine, "nemotron");
        let legacy: Settings = serde_json::from_str(r#"{"language":"fr"}"#).unwrap();
        assert_eq!(legacy.asr_engine, "nemotron");
        let whisper: Settings = serde_json::from_str(r#"{"asr_engine":"whisper"}"#).unwrap();
        assert_eq!(whisper.asr_engine, "whisper");
        let tiny: Settings = serde_json::from_str(r#"{"asr_engine":"tinyasr"}"#).unwrap();
        assert_eq!(tiny.asr_engine, "tinyasr");
    }

    #[test]
    fn key_resolution_order() {
        let dir = std::env::temp_dir().join(format!("wettek-set-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let pi_auth = dir.join("auth.json");
        fs::write(&pi_auth, r#"{"kimi-coding":{"key":"pi-key-123"}}"#).unwrap();

        let mut s = Settings { llm_api_key: "inline".into(), ..Default::default() };
        assert_eq!(s.resolve_api_key_with(&pi_auth).as_deref(), Some("inline"));

        let keyfile = dir.join("key.txt");
        fs::write(&keyfile, "file-key\n").unwrap();
        s = Settings { llm_api_key_file: keyfile.display().to_string(), ..Default::default() };
        assert_eq!(s.resolve_api_key_with(&pi_auth).as_deref(), Some("file-key"));

        s.llm_api_key_file.clear();
        assert_eq!(s.resolve_api_key_with(&pi_auth).as_deref(), Some("pi-key-123"));

        let missing = dir.join("nope.json");
        let got = s.resolve_api_key_with(&missing);

        if std::env::var("KIMI_API_KEY").is_err()
            && std::env::var("OPENAI_COMPATIBLE_API_KEY").is_err()
        {
            assert_eq!(got, None);
        }
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn loopback_dummy_key_only_on_loopback() {
        let mut s = Settings::default();
        s.llm_api_key.clear();
        s.llm_api_key_file.clear();
        let missing = std::path::Path::new("definitely-missing-auth.json");
        s.llm_base_url = "https://api.kimi.com/coding/v1".into();
        assert!(!s.is_loopback_llm());
        let remote = s.resolve_api_key_with(missing);
        assert!(remote.as_deref() != Some("wettek-loopback"), "dummy key must never satisfy remote URLs");
        s.llm_base_url = "http://127.0.0.1:8080/v1".into();
        assert!(s.is_loopback_llm());
        assert!(s.resolve_api_key_with(missing).is_some(), "loopback must not hard-fail without a key");
        s.llm_base_url = "http://localhost:11434/v1".into();
        assert!(s.is_loopback_llm());
        assert!(s.resolve_api_key_with(missing).is_some());
    }
}
