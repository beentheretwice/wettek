use std::collections::{BTreeMap, HashSet};

/// Lowercase Unicode text, keep letters and digits (including French accents),
/// split apostrophes and other punctuation into token boundaries, and collapse whitespace.
pub fn normalize_text(s: &str) -> String {
    let mut folded = String::with_capacity(s.len());
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            folded.push(c);
        } else {
            folded.push(' ');
        }
    }
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Word-level Levenshtein distance divided by reference word count.
/// Empty reference yields 0.0 for an empty hypothesis and 1.0 otherwise.
pub fn wer(reference: &str, hypothesis: &str) -> f64 {
    let r = normalize_text(reference);
    let h = normalize_text(hypothesis);
    let r_words: Vec<&str> = r.split_whitespace().collect();
    let h_words: Vec<&str> = h.split_whitespace().collect();
    if r_words.is_empty() {
        return if h_words.is_empty() { 0.0 } else { 1.0 };
    }
    levenshtein(&r_words, &h_words) as f64 / r_words.len() as f64
}

fn levenshtein(a: &[&str], b: &[&str]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &aw) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &bw) in b.iter().enumerate() {
            let sub_cost = usize::from(aw != bw);
            let del = prev[j + 1] + 1;
            let ins = curr[j] + 1;
            let sub = prev[j] + sub_cost;
            curr[j + 1] = del.min(ins).min(sub);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Greedy 1:1 cluster-to-reference mapping maximizing temporal overlap in integer milliseconds.
/// Overlapping turns of the same speaker or cluster are unioned before measuring overlap.
/// Ties break by lower cluster id, then lower reference speaker id.
/// Returns `(matched_ms, total_ms)` where `total_ms` sums each reference speaker's union duration.
pub fn best_speaker_agreement(
    refs: &[(f64, f64, usize)],
    hyps: &[(f64, f64, usize)],
) -> (usize, usize) {
    let ref_unions = union_by_speaker(refs);
    let hyp_unions = union_by_speaker(hyps);
    let total_ms: i64 = ref_unions.values().map(|iv| union_duration_ms(iv)).sum();

    let mut pairs: Vec<(i64, usize, usize)> = Vec::new();
    for (&cid, c_iv) in &hyp_unions {
        for (&rid, r_iv) in &ref_unions {
            let overlap = intersect_duration_ms(r_iv, c_iv);
            if overlap > 0 {
                pairs.push((overlap, cid, rid));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));

    let mut used_clusters = HashSet::new();
    let mut used_refs = HashSet::new();
    let mut matched_ms: i64 = 0;
    for (overlap, cid, rid) in pairs {
        if used_clusters.insert(cid) && used_refs.insert(rid) {
            matched_ms += overlap;
        }
    }

    (matched_ms.max(0) as usize, total_ms.max(0) as usize)
}

fn to_ms(seconds: f64) -> i64 {
    if !seconds.is_finite() || seconds <= 0.0 {
        0
    } else {
        (seconds * 1000.0).round().min(i64::MAX as f64) as i64
    }
}

fn union_by_speaker(turns: &[(f64, f64, usize)]) -> BTreeMap<usize, Vec<(i64, i64)>> {
    let mut grouped: BTreeMap<usize, Vec<(i64, i64)>> = BTreeMap::new();
    for &(start, end, id) in turns {
        let s = to_ms(start.min(end));
        let e = to_ms(start.max(end));
        if e > s {
            grouped.entry(id).or_default().push((s, e));
        }
    }
    for iv in grouped.values_mut() {
        *iv = merge_intervals(std::mem::take(iv));
    }
    grouped
}

fn merge_intervals(mut iv: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    iv.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(iv.len());
    for (s, e) in iv {
        if let Some(last) = out.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        out.push((s, e));
    }
    out
}

fn union_duration_ms(iv: &[(i64, i64)]) -> i64 {
    iv.iter().map(|&(s, e)| e - s).sum()
}

fn intersect_duration_ms(a: &[(i64, i64)], b: &[(i64, i64)]) -> i64 {
    let mut total = 0i64;
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let s = a[i].0.max(b[j].0);
        let e = a[i].1.min(b[j].1);
        if e > s {
            total += e - s;
        }
        if a[i].1 <= b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    total
}

/// Real-time factor: wall-clock milliseconds divided by audio milliseconds (0.0 when audio is empty).
pub fn rtf(wall_ms: u128, audio_ms: u128) -> f64 {
    if audio_ms == 0 {
        0.0
    } else {
        wall_ms as f64 / audio_ms as f64
    }
}

#[cfg(test)]
mod tests {
    use super::{best_speaker_agreement, normalize_text, rtf, wer};

    #[test]
    fn normalize_keeps_french_accents_and_folds_case() {
        assert_eq!(normalize_text("  Le Résumé, À Ça! "), "le résumé à ça");
        assert_eq!(normalize_text("ÉTÉ ÈRE À ÇA Ù"), "été ère à ça ù");
    }

    #[test]
    fn normalize_apostrophes_split_tokens() {
        assert_eq!(normalize_text("l'homme d’affaires"), "l homme d affaires");
        assert_eq!(normalize_text("c'est—bon; oui?!"), "c est bon oui");
    }

    #[test]
    fn wer_case_insensitive_and_accents_preserved() {
        assert_eq!(wer("Le résumé", "le résumé"), 0.0);
        assert_eq!(wer("Le resume", "le résumé"), 0.5);
    }

    #[test]
    fn wer_counts_edits_over_reference_words() {
        assert_eq!(wer("bonjour monde", "bonjour"), 0.5);
        assert_eq!(wer("bonjour", "bonjour monde"), 1.0);
        assert!((wer("un deux trois", "un quatre trois") - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(wer("un deux", "un deux trois quatre"), 1.0);
    }

    #[test]
    fn wer_empty_reference_has_no_divide_by_zero() {
        assert_eq!(wer("", ""), 0.0);
        assert_eq!(wer("  ,! ", ""), 0.0);
        assert_eq!(wer("", "x"), 1.0);
        assert_eq!(wer("", "deux mots"), 1.0);
    }

    #[test]
    fn wer_apostrophe_variants_match() {
        assert_eq!(wer("l'homme", "l’homme"), 0.0);
        assert_eq!(wer("l'homme", "l homme"), 0.0);
        assert_eq!(wer("l'homme", "homme"), 0.5);
    }

    #[test]
    fn speaker_agreement_is_permutation_invariant() {
        let refs = [
            (0.0, 2.0, 0),
            (3.0, 5.0, 1),
            (6.0, 8.0, 0),
            (9.0, 11.0, 1),
        ];
        let hyps_a = [
            (0.0, 2.0, 0),
            (3.0, 5.0, 1),
            (6.0, 8.0, 0),
            (9.0, 11.0, 1),
        ];
        let hyps_swapped = [
            (0.0, 2.0, 1),
            (3.0, 5.0, 0),
            (6.0, 8.0, 1),
            (9.0, 11.0, 0),
        ];
        assert_eq!(best_speaker_agreement(&refs, &hyps_a), (8000, 8000));
        assert_eq!(best_speaker_agreement(&refs, &hyps_swapped), (8000, 8000));
    }

    #[test]
    fn speaker_agreement_tie_break_prefers_lower_cluster_then_ref_id() {
        let refs = [(0.0, 2.0, 0), (2.0, 4.0, 1)];
        let hyps = [(0.0, 3.0, 0), (0.0, 2.0, 1)];
        assert_eq!(best_speaker_agreement(&refs, &hyps), (2000, 4000));

        let refs = [(0.0, 2.0, 0), (1.0, 3.0, 1)];
        let hyps = [(0.0, 3.0, 0), (2.0, 3.0, 1)];
        assert_eq!(best_speaker_agreement(&refs, &hyps), (3000, 4000));
    }

    #[test]
    fn speaker_agreement_overlapping_turns_use_union() {
        let refs = [(0.0, 2.0, 0), (1.0, 3.0, 0)];
        let hyps = [(0.0, 1.5, 0), (1.0, 3.0, 0)];
        assert_eq!(best_speaker_agreement(&refs, &hyps), (3000, 3000));
    }

    #[test]
    fn speaker_agreement_partial_overlap_and_empty() {
        let refs = [(0.0, 4.0, 0)];
        let hyps = [(1.0, 5.0, 7)];
        assert_eq!(best_speaker_agreement(&refs, &hyps), (3000, 4000));
        assert_eq!(best_speaker_agreement(&refs, &[]), (0, 4000));
        assert_eq!(best_speaker_agreement(&[], &hyps), (0, 0));
    }

    #[test]
    fn rtf_computes_ratio_and_handles_zero_audio() {
        assert_eq!(rtf(1000, 4000), 0.25);
        assert_eq!(rtf(1000, 0), 0.0);
        assert_eq!(rtf(0, 4000), 0.0);
    }
}
