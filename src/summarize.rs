

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::error::{Error, Result};
use crate::settings::Settings;

const SYSTEM_PROMPT: &str = "\
You are a meeting-notes assistant. Produce a concise markdown summary with \
exactly these sections:\n\
## Overview\n(2-3 sentences: what this meeting was about)\n\
## Key Takeaways\n(bullets)\n\
## Action Items\n(bullets, each starting with the owner's name or speaker \
label, e.g. \"- Alex: send the quote by Friday\"; write \"none\" if there \
are none)\n\
## Decisions\n(bullets, or \"none\")\n\
Rules: be factual, no filler, keep the language of the transcript, attribute \
statements to the speaker labels given (Me, Speaker 1, …). Never invent \
content that is not in the transcript. The transcript lines are numbered \
like [12]; after EVERY sentence or bullet in Overview, Key Takeaways, \
Action Items and Decisions, append the numbers of the transcript lines \
that directly support it, as trailing markers like [12] or [3, 7] — \
never invent numbers beyond the transcript. Before the summary, output \
the first line as \"TITLE: <short meeting title, max 8 words, in the \
transcript's language>\", then one blank line, then the summary sections.";

/// Truncate a transcript for the context window, keeping head and tail
/// (openings set context; endings carry action items).
pub fn truncate_transcript(text: &str, max_chars: usize) -> String {
    if text.len() <= max_chars {
        return text.to_string();
    }
    let head = max_chars * 2 / 3;
    let tail = max_chars - head;

    let head_end = text.floor_char_boundary(head);
    let tail_start = text.ceil_char_boundary(text.len() - tail);
    format!(
        "{}\n\n[… {} characters omitted in the middle …]\n\n{}",
        &text[..head_end],
        tail_start - head_end,
        &text[tail_start..]
    )
}

pub fn build_user_prompt(title: &str, transcript: &str) -> String {
    format!("Meeting: {title}\n\nTranscript:\n{transcript}")
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}
#[derive(Debug, Deserialize)]
struct Choice {
    message: Message,
}
#[derive(Debug, Deserialize)]
struct Message {
    content: String,
}

/// Split "TITLE: ..." first line from the model output; the rest is the
/// summary body. Titles are unquoted and capped at 80 chars.
pub fn split_title_summary(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim();
    let Some((first, rest)) = trimmed.split_once('\n') else {
        return (None, trimmed.to_string());
    };
    let Some(title_raw) = first.trim().strip_prefix("TITLE:") else {
        return (None, trimmed.to_string());
    };
    let title: String = title_raw.trim().trim_matches('"').trim().chars().take(80).collect();
    let body = rest.trim().to_string();
    if title.is_empty() { (None, body) } else { (Some(title), body) }
}

/// Persist a generated title into the session's meta.json (atomic).
pub fn set_session_title(dir: &Path, title: &str) -> Result<()> {
    let meta_path = dir.join("meta.json");
    let raw = fs::read_to_string(&meta_path)?;
    let mut meta: crate::session::SessionMeta = serde_json::from_str(&raw)
        .map_err(|e| Error::Device(format!("meta.json parse: {e}")))?;
    meta.title = Some(title.to_string());
    crate::session::write_meta(dir, &meta)
}

/// Extract the assistant text from a chat/completions response body.
pub fn parse_chat_response(body: &str) -> Result<String> {
    let r: ChatResponse = serde_json::from_str(body)
        .map_err(|e| Error::Device(format!("bad LLM response: {e}")))?;
    r.choices
        .into_iter()
        .next()
        .map(|c| c.message.content.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Device("LLM returned no content".into()))
}

/// Thin shell: POST {base}/chat/completions, return the assistant text.
/// Optional forced summary language; empty means follow the transcript.
pub fn language_directive(lang: &str) -> Option<String> {
    let lang = lang.trim();
    if lang.is_empty() {
        None
    } else {
        Some(format!(
            "Write the entire summary — including the TITLE line — in {lang}, regardless of the transcript's language."
        ))
    }
}

/// Identity context so the model can attribute "Me" and name-mentions to
/// the user (research: system-prompt identity blocks + ASR-side name bias).
pub fn identity_block(name: &str, pronunciation: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let pron = pronunciation.trim();
    let pronounced = if pron.is_empty() {
        String::new()
    } else {
        format!(" (pronounced {pron})")
    };
    Some(format!(
        "The user — the person speaking on the microphone track, labeled \"Me\" — is {name}{pronounced}. Treat \"Me\" and any mis-transcribed variant of this name as the same person; attribute their action items and decisions under the name {name}."
    ))
}

/// Endpoint URL per wire format; tolerant of bases already ending in /v1.
pub fn endpoint_url(base: &str, format: &str) -> String {
    let base = base.trim_end_matches('/');
    if format == "anthropic" {
        if base.ends_with("/v1") { format!("{base}/messages") } else { format!("{base}/v1/messages") }
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    }
}

/// Anthropic Messages API request body (system is a top-level field).
pub fn anthropic_payload(model: &str, system: &str, user: &str) -> serde_json::Value {
    serde_json::json!({
        "model": model,
        "max_tokens": 4096,
        "system": system,
        "messages": [{"role": "user", "content": user}],
    })
}

#[derive(Debug, Deserialize)]
struct AnthropicResponse {
    content: Vec<AnthropicBlock>,
}
#[derive(Debug, Deserialize)]
struct AnthropicBlock {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

/// Extract the assistant text from a Messages API response body.
pub fn parse_anthropic_response(body: &str) -> Result<String> {
    let parsed: AnthropicResponse = serde_json::from_str(body)
        .map_err(|e| Error::Device(format!("anthropic response parse: {e}; body: {}", &body[..body.len().min(200)])))?;
    let text: String = parsed
        .content
        .iter()
        .filter(|b| b.kind == "text")
        .filter_map(|b| b.text.clone())
        .collect::<Vec<_>>()
        .join("");
    if text.trim().is_empty() {
        return Err(Error::Device("anthropic response had no text content".into()));
    }
    Ok(text)
}

fn call_llm(settings: &Settings, api_key: &str, user: &str) -> Result<String> {
    let url = endpoint_url(&settings.llm_base_url, &settings.llm_api_format);

    let mut system = SYSTEM_PROMPT.to_string();
    if let Some(block) = identity_block(&settings.user_name, &settings.user_name_pronunciation) {
        system.push_str("
");
        system.push_str(&block);
    }
    if let Some(directive) = language_directive(&settings.summary_language) {
        system.push_str("
");
        system.push_str(&directive);
    }
    if !settings.summary_extra.trim().is_empty() {
        system.push_str(&format!("
Additional instructions: {}", settings.summary_extra.trim()));
    }
    let anthropic = settings.llm_api_format == "anthropic";
    let payload = if anthropic {
        anthropic_payload(&settings.llm_model, &system, user)
    } else {
        serde_json::json!({
            "model": settings.llm_model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
        })
    };
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(180)))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    let mut req = agent.post(&url);
    req = if anthropic {
        req.header("x-api-key", api_key).header("anthropic-version", "2023-06-01")
    } else {
        req.header("Authorization", &format!("Bearer {api_key}"))
    };
    let mut resp = req
        .send_json(&payload)
        .map_err(|e| Error::Device(format!("LLM request failed: {e}")))?;
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| Error::Device(format!("LLM response read: {e}")))?;
    if status != 200 {
        let snippet: String = body.chars().take(300).collect();
        return Err(Error::Device(format!("LLM HTTP {status}: {snippet}")));
    }
    if anthropic {
        parse_anthropic_response(&body)
    } else {
        parse_chat_response(&body)
    }
}

/// Summarize one session: reads transcript.md, writes summary.md next to it.
pub fn summarize_session(dir: &Path, settings: &Settings, log: &mut dyn FnMut(String)) -> Result<PathBuf> {
    let transcript_path = dir.join("transcript.md");
    let transcript = fs::read_to_string(&transcript_path).map_err(|_| {
        Error::Device(format!("no transcript.md in {} — transcribe first", dir.display()))
    })?;
    let api_key = settings
        .resolve_api_key()
        .ok_or_else(|| Error::Device("no LLM API key (see Settings)".into()))?;
    let title = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let utterances: Vec<crate::transcript::Utterance> = fs::read_to_string(dir.join("transcript.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| serde_json::from_value::<Vec<crate::transcript::Utterance>>(v.get("utterances")?.clone()).ok())
        .unwrap_or_default();
    let turns = crate::transcript::merge_turns(&utterances, 2.0);
    let numbered = if turns.is_empty() {
        transcript.clone()
    } else {
        let triples: Vec<(String, String, f64)> = turns
            .iter()
            .map(|t| (t.speaker.clone(), t.text.clone(), t.start))
            .collect();
        crate::citations::numbered_transcript(&triples)
    };
    let max_line = turns.len() as u32;
    let (title, summary, citations) =
        summarize_numbered(&title, &numbered, max_line, settings, &api_key, log)?;
    let out = dir.join("summary.md");
    fs::write(&out, &summary)?;
    crate::citations::save(dir, &citations).ok();
    crate::session::write_generation_snapshot(dir, &summary, &citations);
    if let Some(t) = &title {
        match set_session_title(dir, t) {
            Ok(()) => log(format!("titled: {t}")),
            Err(e) => log(format!("title not saved: {e}")),
        }
    }
    log(format!("wrote {}", out.display()));
    Ok(out)
}

fn summarize_numbered(
    title: &str,
    numbered: &str,
    max_line: u32,
    settings: &Settings,
    api_key: &str,
    log: &mut dyn FnMut(String),
) -> Result<(Option<String>, String, std::collections::HashMap<usize, Vec<u32>>)> {
    let user = build_user_prompt(title, &truncate_transcript(numbered, settings.max_transcript_chars));
    log(format!("summarizing with {} …", settings.llm_model));
    let raw = call_llm(settings, api_key, &user)?;
    let (title, summary) = split_title_summary(&raw);
    let (summary, citations) = crate::citations::strip_summary(&summary, max_line);
    if summary.trim().is_empty() {
        return Err(Error::Device("model returned an empty summary".into()));
    }
    Ok((title, summary, citations))
}

pub fn combined_prompt_text(
    parts: &[(String, Vec<crate::transcript::Utterance>)],
) -> Result<(String, u32)> {
    if parts.is_empty() || parts.iter().any(|(_, u)| u.is_empty()) {
        return Err(Error::Device(
            "all parts must be transcribed before summarizing the full meeting".into(),
        ));
    }
    let mut triples = Vec::new();
    let mut out = String::new();
    for (label, utts) in parts {
        out.push_str(&format!("\n=== {label} ===\n"));
        let turns = crate::transcript::merge_turns(utts, 2.0);
        for t in turns {
            triples.push((t.speaker, t.text, t.start));
        }
    }
    let numbered = crate::citations::numbered_transcript(&triples);
    out.push_str(&numbered);
    Ok((out, triples.len() as u32))
}

pub fn summarize_combined(
    latest_dir: &Path,
    parts: &[(String, Vec<crate::transcript::Utterance>)],
    settings: &Settings,
    log: &mut dyn FnMut(String),
) -> Result<PathBuf> {
    let api_key = settings
        .resolve_api_key()
        .ok_or_else(|| Error::Device("no LLM API key (see Settings)".into()))?;
    let title = latest_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let (numbered, max_line) = combined_prompt_text(parts)?;
    let (_, summary, citations) =
        summarize_numbered(&title, &numbered, max_line, settings, &api_key, log)?;
    let out = latest_dir.join("summary.combined.md");
    fs::write(&out, &summary)?;
    crate::citations::save_named(latest_dir, "citations.combined.json", &citations).ok();
    log(format!("wrote {}", out.display()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_prompt_numbers_across_parts_and_rejects_untranscribed() {
        use crate::transcript::Utterance;
        let u = |t: &str| Utterance {
            start: 1.0,
            end: 2.0,
            speaker: "Speaker 1".into(),
            text: t.into(),
            words: vec![],
        };
        let parts = vec![
            ("Part 1".into(), vec![u("first")]),
            ("Part 2".into(), vec![u("second")]),
        ];
        let (txt, n) = combined_prompt_text(&parts).unwrap();
        assert_eq!(n, 2);
        assert!(txt.contains("=== Part 1 ===") && txt.contains("=== Part 2 ==="));
        assert!(txt.contains("[1]") && txt.contains("[2]"));
        let missing = vec![("Part 1".into(), vec![u("first")]), ("Part 2".into(), vec![])];
        assert!(combined_prompt_text(&missing).is_err());
    }

    #[test]
    fn truncation_keeps_head_and_tail() {
        let text: String = ("a".repeat(100) + &"b".repeat(100) + &"c".repeat(100)).repeat(10);
        let t = truncate_transcript(&text, 900);
        assert!(t.len() < 1000);
        assert!(t.starts_with('a'));
        assert!(t.ends_with('c'));
        assert!(t.contains("omitted"));

        assert_eq!(truncate_transcript("hello", 100), "hello");
    }

    #[test]
    fn parses_openai_shape() {
        let body = r#"{"choices":[{"message":{"role":"assistant","content":"Overview: Hi."}}]}"#;
        assert_eq!(parse_chat_response(body).unwrap(), "Overview: Hi.");
        assert!(parse_chat_response(r#"{"choices":[]}"#).is_err());
        assert!(parse_chat_response("not json").is_err());
    }

    #[test]
    fn endpoint_urls() {
        assert_eq!(endpoint_url("https://api.anthropic.com", "anthropic"), "https://api.anthropic.com/v1/messages");
        assert_eq!(endpoint_url("https://api.anthropic.com/v1/", "anthropic"), "https://api.anthropic.com/v1/messages");
        assert_eq!(endpoint_url("https://api.kimi.com/coding/v1", "openai"), "https://api.kimi.com/coding/v1/chat/completions");
        assert_eq!(endpoint_url("http://localhost:11434", "openai"), "http://localhost:11434/v1/chat/completions");
    }

    #[test]
    fn anthropic_payload_shape() {
        let p = anthropic_payload("claude-sonnet-4-5", "sys", "usr");
        assert_eq!(p["model"], "claude-sonnet-4-5");
        assert_eq!(p["system"], "sys");
        assert_eq!(p["max_tokens"], 4096);
        assert_eq!(p["messages"][0]["role"], "user");
        assert!(p.get("messages").unwrap().as_array().unwrap().iter().all(|m| m["role"] != "system"));
    }

    #[test]
    fn parses_anthropic_shape() {
        let body = "{\"id\":\"msg_1\",\"content\":[{\"type\":\"text\",\"text\":\"TITLE: X\"},{\"type\":\"text\",\"text\":\"\\n\\nBody\"}]}";
        assert_eq!(parse_anthropic_response(body).unwrap(), "TITLE: X\n\nBody");
        assert!(parse_anthropic_response(r#"{"content":[]}"#).is_err());
        assert!(parse_anthropic_response("not json").is_err());
    }

    #[test]
    fn language_directive_variants() {
        assert_eq!(language_directive(""), None);
        assert_eq!(language_directive("  "), None);
        let d = language_directive("French").unwrap();
        assert!(d.contains("in French"));
        assert!(d.contains("TITLE"));
    }

    #[test]
    fn identity_block_variants() {
        assert_eq!(identity_block("", "x"), None);
        assert_eq!(identity_block("   ", ""), None);
        let b = identity_block("Amina", "ah-MEE-nah").unwrap();
        assert!(b.contains("labeled \"Me\""));
        assert!(b.contains("Amina (pronounced ah-MEE-nah)"));
        let b2 = identity_block("Amina", "").unwrap();
        assert!(b2.contains("is Amina."));
        assert!(!b2.contains("pronounced"));
    }

    #[test]
    fn splits_title_line() {
        let raw = ["TITLE: Weekly sync recap", "", "## Overview", "All good."].join("\n");
        let (t, body) = split_title_summary(&raw);
        assert_eq!(t.as_deref(), Some("Weekly sync recap"));
        assert_eq!(body, ["## Overview", "All good."].join("\n"));
    }

    #[test]
    fn split_without_marker_keeps_everything() {
        let raw = ["## Overview", "No title here."].join("\n");
        let (t, body) = split_title_summary(&raw);
        assert_eq!(t, None);
        assert_eq!(body, raw);
    }

    #[test]
    fn split_strips_quotes_and_empty() {
        let (t, _) = split_title_summary(&["TITLE: \"Quoted title\"", "", "Body"].join("\n"));
        assert_eq!(t.as_deref(), Some("Quoted title"));
        let (t2, body2) = split_title_summary(&["TITLE:", "", "Body"].join("\n"));
        assert_eq!(t2, None);
        assert_eq!(body2, "Body");
    }

    #[test]
    fn prompt_contains_title_and_transcript() {
        let p = build_user_prompt("Weekly sync", "[00:01] Me: hello");
        assert!(p.contains("Meeting: Weekly sync"));
        assert!(p.contains("[00:01] Me: hello"));
    }
}
