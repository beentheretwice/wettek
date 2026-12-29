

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

/// Above this many chars, the transcript is summarized via chunked map-reduce
/// instead of a single LLM pass.
pub const MAP_REDUCE_THRESHOLD: usize = 6000;
/// Target size for one map chunk (turn-boundary aligned).
const MAP_CHUNK_CHARS: usize = 4500;
/// Trailing lines repeated at the next chunk's start for context continuity.
const MAP_CHUNK_OVERLAP_LINES: usize = 8;

const REDUCE_JSON_PROMPT: &str = "You receive extracted bullet notes from a meeting transcript, \
with [n] line markers. Reply with STRICT JSON only (no markdown fences, no commentary) shaped \
exactly like: {\"title\": string (short, max 8 words, in the transcript's language), \
\"overview\": string (2-3 sentences, each ending with its [n] markers), \
\"key_takeaways\": [strings, each with [n] markers], \
\"action_items\": [strings starting with the owner's name and a colon, each with [n] markers], \
\"decisions\": [strings with [n] markers, or empty]}. Rules: (1) Every figure, price, weekday, \
date, deadline and proper name that appears in the notes MUST be copied exactly into the \
JSON, in the most relevant field; do not drop the last lines of the notes. (2) Never invent \
a date, deadline, owner, action item or number that is not in the notes. (3) One short \
sentence per bullet (max 22 words); never repeat the same bullet in two fields; never emit \
a bullet that is only 'Owner: X'. (4) Ignore routine repetitive status checks unless they \
are exceptions. Never invent line numbers beyond the notes.";

const MAP_PROMPT: &str = "You receive one numbered slice of a longer meeting transcript, where \
lines start with a line number like [12] and a clock like [mm:ss]. Extract, in the transcript's \
language, as terse bullet lines: (a) key facts, figures, names, exceptions and decisions, each \
with its line number [n] only; (b) action items with owner and deadline when explicitly stated, \
each with its [n]. Rules: (1) Every concrete figure, number, price, date and name must be \
copied exactly as spoken; never invent dates, deadlines, owners, action items or numbers. \
(2) Ignore routine boilerplate status lines that repeat with only counters changing; \
summarize them in at most one bullet. (3) Cite only [n] line numbers — never copy the \
[mm:ss] clock. (4) At most 8 bullets, one short sentence each (max 22 words); no speaker \
prefixes, no title, no sections, no commentary.";

/// Split a numbered transcript into chunk texts on line boundaries, each up to
/// `max_chars`, repeating the last `overlap` lines of the previous chunk at the
/// start of the next. Line numbering stays global and untouched.
pub fn chunk_numbered_transcript(text: &str, max_chars: usize, overlap: usize) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut cur_len = 0usize;
    for line in text.lines() {
        let need = line.len() + usize::from(!cur.is_empty());
        if !cur.is_empty() && cur_len + need > max_chars {
            chunks.push(cur.join("\n"));
            let take = overlap.min(cur.len());
            cur = cur[cur.len() - take..].to_vec();
            cur_len = cur.iter().map(|l| l.len() + 1).sum::<usize>().saturating_sub(1);
        }
        cur.push(line);
        cur_len += need;
    }
    if !cur.is_empty() {
        chunks.push(cur.join("\n"));
    }
    chunks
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

#[derive(serde::Deserialize)]
struct ReduceDoc {
    title: String,
    overview: serde_json::Value,
    #[serde(default)]
    key_takeaways: Vec<String>,
    #[serde(default)]
    action_items: Vec<String>,
    #[serde(default)]
    decisions: Vec<String>,
}

/// Assemble the exact Wettek markdown shape from a structured reduce JSON
/// document (TITLE line + the four `##` sections). Returns None when the
/// JSON cannot be parsed so the caller can fall back to free text.
pub fn assemble_summary_json(raw: &str) -> Option<String> {
    let text = raw.trim();
    let text = text.strip_prefix("```json").or_else(|| text.strip_prefix("```")).unwrap_or(text);
    let text = text.strip_suffix("```").unwrap_or(text).trim();
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let doc: ReduceDoc = serde_json::from_str(&text[start..=end]).ok()?;
    let overview = match &doc.overview {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let title = doc.title.split_whitespace().take(8).collect::<Vec<_>>().join(" ");
    if title.is_empty() || overview.trim().is_empty() {
        return None;
    }
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut section = |bullets: &[String]| -> String {
        let mut s = String::new();
        for b in bullets {
            let line = b.trim().trim_start_matches('-').trim().to_string();
            if line.is_empty() || !seen.insert(line.clone()) {
                continue;
            }
            s.push_str(&format!("- {line}\n"));
        }
        if s.is_empty() {
            s.push_str("none\n");
        }
        s
    };
    let mut out = format!("TITLE: {title}\n\n## Overview\n{}\n", overview.trim());
    out.push_str("\n## Key Takeaways\n");
    out.push_str(&section(&doc.key_takeaways));
    out.push_str("\n## Action Items\n");
    out.push_str(&section(&doc.action_items));
    out.push_str("\n## Decisions\n");
    out.push_str(&section(&doc.decisions));
    Some(out)
}

/// Remove clock tokens like `[00:12]` or `[1:02:03]` that models sometimes
/// echo from the numbered transcript; only `[n]` citation markers are wanted.
pub fn strip_clock_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close_rel) = rest[open..].find(']') else { break };
        let close = open + close_rel;
        let inner = &rest[open + 1..close];
        let is_clock = inner.contains(':') && inner.chars().all(|c| c.is_ascii_digit() || c == ':');
        if is_clock {
            out.push_str(&rest[..open]);
            if out.ends_with(' ') {
                out.pop();
            }
            rest = &rest[close + 1..];
            if rest.starts_with(' ') && (out.ends_with('.') || out.ends_with(',') || out.ends_with(';') || out.ends_with(':')) {
                rest = &rest[1..];
            }
        } else {
            out.push_str(&rest[..=close]);
            rest = &rest[close + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// Clean map notes before the reduce pass: strip clock markers, drop lines
/// that carry only bracketed markers, and drop exact duplicate bullet lines
/// (chunk overlap repeats lines across chunks).
pub fn compact_map_notes(text: &str) -> String {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let cleaned = strip_clock_markers(raw);
        let line = cleaned.trim();
        if !line.chars().any(|c| c.is_alphanumeric()) {
            continue;
        }
        let mut key = String::new();
        let mut rest = line;
        while let Some(open) = rest.find('[') {
            if let Some(close_rel) = rest[open..].find(']') {
                key.push_str(&rest[..open]);
                rest = &rest[open + close_rel + 1..];
            } else {
                break;
            }
        }
        key.push_str(rest);
        let key: String = key.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let key = key.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        out.push(line.to_string());
    }
    out.join("\n")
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

fn compose_system(base: &str, settings: &Settings) -> String {
    let mut system = base.to_string();
    if let Some(block) = identity_block(&settings.user_name, &settings.user_name_pronunciation) {
        system.push_str("\n");
        system.push_str(&block);
    }
    if let Some(directive) = language_directive(&settings.summary_language) {
        system.push_str("\n");
        system.push_str(&directive);
    }
    if !settings.summary_extra.trim().is_empty() {
        system.push_str(&format!("\nAdditional instructions: {}", settings.summary_extra.trim()));
    }
    system
}

/// Per-request LLM timeout: 900 s by default; `WETTEK_LLM_TIMEOUT_SECS`
/// overrides it for very slow loopback models (values below 30 s are ignored).
pub fn llm_request_timeout(raw: Option<&str>) -> Duration {
    let secs = raw
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&v| v >= 30)
        .unwrap_or(900);
    Duration::from_secs(secs)
}

fn call_llm(settings: &Settings, api_key: &str, user: &str) -> Result<String> {
    call_llm_with_system(settings, api_key, &compose_system(SYSTEM_PROMPT, settings), user)
}

fn call_llm_mapped(settings: &Settings, api_key: &str, user: &str) -> Result<String> {
    call_llm_with_system(settings, api_key, &compose_system(MAP_PROMPT, settings), user)
}

fn call_llm_json(settings: &Settings, api_key: &str, system: &str, user: &str) -> Result<String> {
    call_llm_with_system_mode(settings, api_key, system, user, true)
}

fn call_llm_with_system(settings: &Settings, api_key: &str, system: &str, user: &str) -> Result<String> {
    call_llm_with_system_mode(settings, api_key, system, user, false)
}

fn call_llm_with_system_mode(settings: &Settings, api_key: &str, system: &str, user: &str, json_mode: bool) -> Result<String> {
    let url = endpoint_url(&settings.llm_base_url, &settings.llm_api_format);
    let anthropic = settings.llm_api_format == "anthropic";
    let payload = if anthropic {
        anthropic_payload(&settings.llm_model, &system, user)
    } else {
        let mut p = serde_json::json!({
            "model": settings.llm_model,
            "max_tokens": 4096,
            "chat_template_kwargs": {"enable_thinking": false, "reasoning_effort": "none"},
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
        });
        if json_mode {
            p["response_format"] = serde_json::json!({"type": "json_object"});
        }
        p
    };
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(llm_request_timeout(std::env::var("WETTEK_LLM_TIMEOUT_SECS").ok().as_deref())))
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
        summarize_numbered(&title, &numbered, max_line, settings, &api_key, Some(dir), log)?;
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
    debug_dir: Option<&Path>,
    log: &mut dyn FnMut(String),
) -> Result<(Option<String>, String, std::collections::HashMap<usize, Vec<u32>>)> {
    let (raw, last_user) = if numbered.len() <= MAP_REDUCE_THRESHOLD {
        let user = build_user_prompt(title, &truncate_transcript(numbered, settings.max_transcript_chars));
        log(format!("summarizing with {} …", settings.llm_model));
        (call_llm(settings, api_key, &user)?, user)
    } else {
        let chunks = chunk_numbered_transcript(numbered, MAP_CHUNK_CHARS, MAP_CHUNK_OVERLAP_LINES);
        log(format!(
            "map-reduce with {}: {} chunks × ~{} chars",
            settings.llm_model,
            chunks.len(),
            MAP_CHUNK_CHARS
        ));
        let mut mapped = Vec::with_capacity(chunks.len());
        for (i, chunk) in chunks.iter().enumerate() {
            log(format!("map {}/{} …", i + 1, chunks.len()));
            mapped.push(call_llm_mapped(settings, api_key, &build_user_prompt(title, chunk))?);
        }
        let joined = mapped.join("\n\n");
        if let Some(dir) = debug_dir {
            fs::write(dir.join("summary.mapnotes.txt"), &joined).ok();
        }
        let compact = compact_map_notes(&joined);
        if let Some(dir) = debug_dir {
            fs::write(dir.join("summary.mapnotes.compact.txt"), &compact).ok();
        }
        let notes = truncate_transcript(&compact, settings.max_transcript_chars);
        let json_user = format!("Meeting: {title}\n\nExtracted notes:\n{notes}");
        log("reduce (structured) …".to_string());
        let mut raw = call_llm_json(settings, api_key, REDUCE_JSON_PROMPT, &json_user)?;
        if let Some(dir) = debug_dir {
            fs::write(dir.join("summary.reduceraw.txt"), &raw).ok();
        }
        if assemble_summary_json(&raw).is_none() {
            log("reduce JSON invalid — one retry".to_string());
            raw = call_llm_json(settings, api_key, REDUCE_JSON_PROMPT, &json_user)?;
            if let Some(dir) = debug_dir {
                fs::write(dir.join("summary.reduceraw.txt"), &raw).ok();
            }
        }
        let legacy_user = build_user_prompt(title, &notes);
        let final_raw = match assemble_summary_json(&raw) {
            Some(doc) => doc,
            None => {
                log("reduce JSON unrecoverable — falling back to free-text reduce".to_string());
                call_llm(settings, api_key, &legacy_user)?
            }
        };
        (final_raw, legacy_user)
    };
    let mut raw = raw;
    let required_headings = ["## Overview", "## Key Takeaways", "## Action Items", "## Decisions"];
    let headings: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("## "))
        .collect();
    let shape_ok = raw.trim_start_matches("```").trim_start().starts_with("TITLE:")
        && headings.as_slice() == required_headings;
    if !shape_ok {
        log("format check failed — retrying with an explicit template reminder".to_string());
        raw = call_llm(
            settings,
            api_key,
            &format!(
                "{last_user}\n\nYour previous answer missed the required shape. Emit exactly: a first \
line `TITLE: <short meeting title, max 8 words>`, one blank line, then these sections in \
this order with [n] citations and no other headings: ## Overview, ## Key Takeaways, \
## Action Items, ## Decisions. No preamble."
            ),
        )?;
    }
    let raw = strip_clock_markers(&raw);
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
        summarize_numbered(&title, &numbered, max_line, settings, &api_key, Some(latest_dir), log)?;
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
    fn chunk_passthrough_when_small() {
        let text = "[1] Alice: hello\n[2] Bob: hi";
        let chunks = chunk_numbered_transcript(text, 4500, 8);
        assert_eq!(chunks, vec![text.to_string()]);
    }

    #[test]
    fn chunk_splits_on_boundaries_with_overlap_and_global_order() {
        let lines: Vec<String> = (1..=60)
            .map(|i| format!("[{i}] Speaker: word{i} {}", "x".repeat(200)))
            .collect();
        let text = lines.join("\n");
        let chunks = chunk_numbered_transcript(&text, 4500, 3);
        assert!(chunks.len() >= 3, "expected multiple chunks, got {}", chunks.len());
        let mut idx = 0usize;
        for chunk in &chunks {
            for line in chunk.lines() {
                if idx < lines.len() && line == &lines[idx] {
                    idx += 1;
                }
            }
        }
        assert_eq!(idx, lines.len(), "every line must appear exactly once in global order (overlap aside)");
        for w in chunks.windows(2) {
            let mut tail: Vec<&str> = w[0].lines().rev().take(3).collect();
            tail.reverse();
            let head: Vec<&str> = w[1].lines().take(3).collect();
            assert_eq!(tail, head, "overlap must repeat the previous chunk's tail");
        }
        for chunk in &chunks {
            assert!(chunk.len() <= 4500 + 100, "chunk of {} chars exceeds bound", chunk.len());
        }
    }

    #[test]
    fn chunk_preserves_global_line_numbers() {
        let lines: Vec<String> = (1..=12)
            .map(|i| format!("[{i}] S: {}", "y".repeat(200)))
            .collect();
        let text = lines.join("\n");
        let chunks = chunk_numbered_transcript(&text, 1000, 2);
        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            for line in chunk.lines() {
                let end = line.find(']').expect("numbered line");
                let n: usize = line[1..end].parse().expect("line number");
                assert!((1..=12).contains(&n));
            }
        }
        let first = chunks.first().unwrap().lines().next().unwrap().to_string();
        assert!(first.starts_with("[1] "));
    }

    #[test]
    fn assemble_summary_json_builds_exact_shape() {
        let doc = r#"{"title": "Capacity planning session", "overview": ["The meeting covered capacity. [1]"], "key_takeaways": ["Manchester peaked at 184G. [3]"], "action_items": ["Claire: draft the quote by Friday. [5]"], "decisions": []}"#;
        let out = assemble_summary_json(doc).expect("assembled");
        assert!(out.starts_with("TITLE: Capacity planning session\n\n## Overview\n"));
        for h in ["## Overview", "## Key Takeaways", "## Action Items", "## Decisions"] {
            assert!(out.contains(h), "missing {h}");
        }
        assert!(out.contains("\n## Decisions\nnone\n"), "empty decisions must emit plain 'none'");
        assert!(assemble_summary_json("not json").is_none());
        assert!(assemble_summary_json("{}").is_none());
    }

    #[test]
    fn assemble_summary_json_dedupes_and_empties_to_none() {
        let doc = r#"{"title": "Sync", "overview": "x. [1]", "key_takeaways": ["same. [1]"], "action_items": ["same. [1]"], "decisions": ["same. [1]"]}"#;
        let out = assemble_summary_json(doc).expect("assembled");
        assert_eq!(out.matches("- same. [1]").count(), 1);
        assert!(out.contains("## Action Items\nnone\n"));
        assert!(out.contains("## Decisions\nnone\n"));
    }

    #[test]
    fn assemble_summary_json_caps_title_words() {
        let doc = r#"{"title": "one two three four five six seven eight nine ten", "overview": "x. [1]"}"#;
        let out = assemble_summary_json(doc).expect("assembled");
        assert!(out.lines().next().unwrap().split_whitespace().count() <= 9);
    }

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
    fn strip_clock_markers_removes_only_clocks() {
        assert_eq!(strip_clock_markers("Decision. [1] [00:01]"), "Decision. [1]");
        assert_eq!(strip_clock_markers("No markers [00:01] here"), "No markers here");
        assert_eq!(strip_clock_markers("arr [12:34:56] x [3]"), "arr x [3]");
        assert_eq!(strip_clock_markers("keep [1, 2] and [n]"), "keep [1, 2] and [n]");
    }

    #[test]
    fn compact_map_notes_dedupes_and_drops_marker_lines() {
        let notes = "- Fact A [1] [00:01]\n[2] [00:02]\n- Fact A [2]\n- Fact B [3]\n\n- fact b. [3]\n";
        let c = compact_map_notes(notes);
        assert_eq!(c, "- Fact A [1]\n- Fact B [3]");
    }

    #[test]
    fn llm_request_timeout_defaults_and_overrides() {
        assert_eq!(llm_request_timeout(None), Duration::from_secs(900));
        assert_eq!(llm_request_timeout(Some("3600")), Duration::from_secs(3600));
        assert_eq!(llm_request_timeout(Some("10")), Duration::from_secs(900));
        assert_eq!(llm_request_timeout(Some("abc")), Duration::from_secs(900));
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
