#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TuneCandidate {
    pub cpu_threads: u32,
    pub beam_size: u32,
    pub batch_size: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct TuneSample {
    pub candidate: TuneCandidate,
    pub wall_s: f64,
    pub peak_rss_mb: f64,
    pub wer_vs_ref: f64,
    pub dropped_spans: u32,
}

pub fn default_candidates(physical_cores: u32, total_ram_gb: u64) -> Vec<TuneCandidate> {
    let t = physical_cores.clamp(1, 16);
    let mut out = vec![
        TuneCandidate { cpu_threads: t, beam_size: 5, batch_size: 1 },
        TuneCandidate { cpu_threads: t, beam_size: 1, batch_size: 1 },
        TuneCandidate { cpu_threads: t, beam_size: 1, batch_size: 4 },
        TuneCandidate { cpu_threads: t, beam_size: 5, batch_size: 4 },
    ];
    if total_ram_gb >= 16 {
        out.push(TuneCandidate { cpu_threads: t, beam_size: 1, batch_size: 8 });
    }
    out
}

pub fn pick_best(
    samples: &[TuneSample],
    max_wer_drift: f64,
    ram_budget_mb: f64,
) -> Option<TuneCandidate> {
    samples
        .iter()
        .filter(|s| s.dropped_spans == 0 && s.wer_vs_ref <= max_wer_drift && s.peak_rss_mb <= ram_budget_mb)
        .min_by(|a, b| {
            a.wall_s
                .partial_cmp(&b.wall_s)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.peak_rss_mb.partial_cmp(&b.peak_rss_mb).unwrap_or(std::cmp::Ordering::Equal))
                .then(b.candidate.beam_size.cmp(&a.candidate.beam_size))
        })
        .map(|s| s.candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(c: TuneCandidate, wall_s: f64, rss: f64, wer: f64, dropped_spans: u32) -> TuneSample {
        TuneSample { candidate: c, wall_s, peak_rss_mb: rss, wer_vs_ref: wer, dropped_spans }
    }

    #[test]
    fn candidates_respect_core_and_ram_budgets() {
        let low = default_candidates(4, 8);
        assert_eq!(low.len(), 4);
        assert!(low.iter().all(|c| c.cpu_threads == 4));
        let high = default_candidates(4, 32);
        assert_eq!(high.len(), 5);
        assert_eq!(high.last().map(|c| c.batch_size), Some(8));
    }

    #[test]
    fn pick_best_rejects_wer_regressions_and_oom() {
        let base = TuneCandidate { cpu_threads: 4, beam_size: 5, batch_size: 1 };
        let greedy = TuneCandidate { cpu_threads: 4, beam_size: 1, batch_size: 1 };
        let batched = TuneCandidate { cpu_threads: 4, beam_size: 1, batch_size: 4 };
        let bad_wer = TuneCandidate { cpu_threads: 4, beam_size: 1, batch_size: 8 };
        let samples = [
            sample(base, 60.0, 700.0, 0.0, 0),
            sample(greedy, 42.0, 700.0, 0.008, 0),
            sample(batched, 25.0, 1800.0, 0.012, 0),
            sample(bad_wer, 18.0, 3200.0, 0.09, 0),
        ];
        assert_eq!(pick_best(&samples, 0.02, 2500.0), Some(batched));
        assert_eq!(pick_best(&samples, 0.02, 1000.0), Some(greedy));
        assert_eq!(pick_best(&samples, 0.005, 5000.0), Some(base));
        let dropping = [sample(base, 60.0, 700.0, 0.0, 0), sample(batched, 25.0, 1800.0, 0.01, 2)];
        assert_eq!(pick_best(&dropping, 0.05, 5000.0), Some(base), "must reject configs that drop speech spans");
        assert_eq!(pick_best(&[], 0.02, 5000.0), None);
    }
}
