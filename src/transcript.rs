

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub word: String,
    #[serde(default)]
    pub prob: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrackTranscript {
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub segments: Vec<Segment>,
}

pub fn parse_track_json(json: &str) -> Result<TrackTranscript> {
    serde_json::from_str(json).map_err(|e| Error::Device(format!("bad transcript json: {e}")))
}

/// One line of the merged transcript.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Utterance {
    pub start: f64,
    pub end: f64,
    pub speaker: String,
    pub text: String,
    pub words: Vec<Word>,
}


/// Stable key for a merged transcript turn: its start time in milliseconds.
pub fn turn_key(start_s: f64) -> u64 {
    (start_s.max(0.0) * 1000.0).round() as u64
}

/// Overlay user edits (turn start-ms -> text) onto merged turns, in place.
pub fn apply_turn_edits(turns: &mut [Utterance], edits: &std::collections::BTreeMap<u64, String>) {
    for t in turns {
        if let Some(edited) = edits.get(&turn_key(t.start)) {
            t.text = edited.clone();
        }
    }
}

/// A labeled time span from diarization (seconds).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpeakerSpan {
    pub start: f64,
    pub end: f64,
    pub speaker: u32,
}

/// Merge mic + system transcripts into one timeline.
///
/// `mic_offset`/`sys_offset` shift each track's local timestamps to session
/// time (capture threads start a few hundred ms apart). System segments get
/// `speaker_labels` when diarization ran (index-aligned with `system.segments`),
/// otherwise the generic "Them".
pub fn merge(
    mic: &TrackTranscript,
    mic_offset: f64,
    system: &TrackTranscript,
    sys_offset: f64,
    speaker_labels: Option<&[String]>,
) -> Vec<Utterance> {
    let mut out: Vec<Utterance> = Vec::new();
    for seg in &mic.segments {
        out.push(Utterance {
            start: seg.start + mic_offset,
            end: seg.end + mic_offset,
            speaker: "Me".to_string(),
            text: seg.text.clone(),
            words: seg.words.clone(),
        });
    }
    for (i, seg) in system.segments.iter().enumerate() {
        let speaker = speaker_labels
            .and_then(|l| l.get(i).cloned())
            .unwrap_or_else(|| "Them".to_string());
        out.push(Utterance {
            start: seg.start + sys_offset,
            end: seg.end + sys_offset,
            speaker,
            text: seg.text.clone(),
            words: seg.words.clone(),
        });
    }
    out.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Merge consecutive same-speaker utterances separated by at most `max_gap_s`
/// into single turns (paragraph-by-turn). ASR (Whisper on sparse audio,
/// Vibe imports) emits 1-2-word micro-segments; readers want sentences.
/// Pure; applied at display/export time so raw segments stay on disk.
pub fn merge_turns(us: &[Utterance], max_gap_s: f64) -> Vec<Utterance> {
    let mut out: Vec<Utterance> = Vec::with_capacity(us.len());
    for u in us {
        if let Some(last) = out.last_mut() {
            if last.speaker == u.speaker && u.start - last.end <= max_gap_s {
                last.text = format!("{} {}", last.text, u.text);
                last.end = u.end;
                last.words.extend(u.words.clone());
                continue;
            }
        }
        out.push(u.clone());
    }
    out
}

/// `**[mm:ss] Speaker:** text` per line, with a small header.
/// Renders merged turns (see `merge_turns`).
pub fn render_markdown(utterances: &[Utterance], title: &str) -> String {
    let turns = merge_turns(utterances, 2.0);
    let mut md = format!("# {title}\n\n");
    for u in &turns {
        let s = u.start.max(0.0).round() as u64;
        let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
        let stamp = if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m:02}:{sec:02}") };
        md.push_str(&format!("**[{stamp}] {}:** {}\n\n", u.speaker, u.text));
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIC_JSON: &str = r#"{
      "language": "en",
      "segments": [
        {"start": 1.0, "end": 3.0, "text": "Hello team.", "words": [
          {"start": 1.0, "end": 1.4, "word": " Hello", "prob": 0.9},
          {"start": 1.5, "end": 2.9, "word": " team.", "prob": 0.8}]},
        {"start": 10.0, "end": 12.0, "text": "Any questions?", "words": []}
      ]}"#;

    const SYS_JSON: &str = r#"{
      "language": "en",
      "segments": [
        {"start": 4.0, "end": 6.0, "text": "Hi, glad to be here.", "words": []},
        {"start": 7.0, "end": 9.0, "text": "The deploy is done.", "words": []}
      ]}"#;


    #[test]
    fn apply_turn_edits_replaces_by_start_key() {
        let mut turns = vec![
            Utterance { start: 0.0, end: 1.0, speaker: "A".into(), text: "one".into(), words: vec![] },
            Utterance { start: 5.0, end: 6.0, speaker: "B".into(), text: "two".into(), words: vec![] },
        ];
        let mut edits = std::collections::BTreeMap::new();
        edits.insert(turn_key(5.0), "TWO edited".into());
        apply_turn_edits(&mut turns, &edits);
        assert_eq!(turns[0].text, "one");
        assert_eq!(turns[1].text, "TWO edited");
    }

    #[test]
    fn parse_track_json_ok() {
        let t = parse_track_json(MIC_JSON).unwrap();
        assert_eq!(t.segments.len(), 2);
        assert_eq!(t.segments[0].words.len(), 2);
        assert!((t.segments[0].words[1].prob - 0.8).abs() < 1e-6);
    }

    #[test]
    fn parse_track_json_rejects_garbage() {
        assert!(parse_track_json("not json").is_err());
    }

    #[test]
    fn merge_orders_by_shifted_time_and_labels() {
        let mic = parse_track_json(MIC_JSON).unwrap();
        let sys = parse_track_json(SYS_JSON).unwrap();

        let merged = merge(&mic, 0.5, &sys, 0.2, None);
        let texts: Vec<&str> = merged.iter().map(|u| u.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["Hello team.", "Hi, glad to be here.", "The deploy is done.", "Any questions?"]
        );
        assert_eq!(merged[0].speaker, "Me");
        assert_eq!(merged[1].speaker, "Them");
        assert!((merged[0].start - 1.5).abs() < 1e-9);
        assert!((merged[1].start - 4.2).abs() < 1e-9);
    }

    #[test]
    fn merge_applies_diarization_labels() {
        let mic = parse_track_json(MIC_JSON).unwrap();
        let sys = parse_track_json(SYS_JSON).unwrap();
        let labels = vec!["Speaker 2".to_string(), "Speaker 1".to_string()];
        let merged = merge(&mic, 0.0, &sys, 0.0, Some(&labels));
        assert_eq!(merged[1].speaker, "Speaker 2");
        assert_eq!(merged[2].speaker, "Speaker 1");
    }

    fn u(start: f64, end: f64, speaker: &str, text: &str) -> Utterance {
        Utterance {
            start,
            end,
            speaker: speaker.into(),
            text: text.into(),
            words: vec![],
        }
    }

    #[test]
    fn merge_turns_joins_micro_segments() {
        let us = vec![
            u(0.0, 0.5, "Speaker 1", "to"),
            u(0.6, 1.0, "Speaker 1", "Nordin"),
            u(1.1, 1.5, "Speaker 1", "for the"),
            u(4.0, 4.5, "Speaker 1", "room"),
            u(4.6, 5.0, "Speaker 2", "no"),
            u(5.1, 5.5, "Speaker 2", "this one"),
        ];
        let m = merge_turns(&us, 2.0);
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].text, "to Nordin for the");
        assert_eq!((m[0].start, m[0].end), (0.0, 1.5));
        assert_eq!(m[1].text, "room");
        assert_eq!(m[2].text, "no this one");
    }

    #[test]
    fn merge_turns_empty_and_single() {
        assert!(merge_turns(&[], 2.0).is_empty());
        let one = vec![u(0.0, 1.0, "Me", "hi")];
        assert_eq!(merge_turns(&one, 2.0).len(), 1);
    }

    #[test]
    fn markdown_renders_header_and_lines() {
        let mic = parse_track_json(MIC_JSON).unwrap();
        let sys = parse_track_json(SYS_JSON).unwrap();
        let merged = merge(&mic, 0.0, &sys, 0.0, None);
        let md = render_markdown(&merged, "Session 2026-12-04");
        assert!(md.starts_with("# Session 2026-12-04\n"));
        assert!(md.contains("**[00:01] Me:** Hello team."));
        assert!(md.contains("**[00:04] Them:** Hi, glad to be here."));
    }
}
