

/// Cosine distance in [0, 2]; 0 for identical direction. Zero vectors are
/// maximally distant from everything (they carry no speaker information).
pub fn cosine_distance(a: &[f32], b: &[f32]) -> f64 {
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += *x as f64 * *y as f64;
        na += *x as f64 * *x as f64;
        nb += *y as f64 * *y as f64;
    }
    if na == 0.0 || nb == 0.0 {
        return 2.0;
    }
    1.0 - dot / (na.sqrt() * nb.sqrt())
}

/// Agglomerative clustering. Returns one cluster id per embedding, ids
/// numbered 0..k in order of first appearance of their earliest member.
///
/// - `threshold`: stop merging when the closest pair is farther than this.
/// - `num_speakers`: if Some(k), merge down to exactly k clusters instead
///   (threshold ignored) — mirrors sherpa's num_clusters > 0 behavior.
pub fn cluster(embeddings: &[Vec<f32>], threshold: f64, num_speakers: Option<usize>) -> Vec<u32> {
    let n = embeddings.len();
    if n == 0 {
        return Vec::new();
    }

    let mut dist = vec![vec![0.0f64; n]; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let d = cosine_distance(&embeddings[i], &embeddings[j]);
            dist[i][j] = d;
            dist[j][i] = d;
        }
    }
    let mut members: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut alive: Vec<bool> = vec![true; n];

    loop {
        if let Some(k) = num_speakers {
            if alive.iter().filter(|&&a| a).count() <= k.max(1) {
                break;
            }
        }

        let mut best = (f64::INFINITY, 0usize, 0usize);
        for i in 0..n {
            if !alive[i] {
                continue;
            }
            for j in (i + 1)..n {
                if alive[j] && dist[i][j] < best.0 {
                    best = (dist[i][j], i, j);
                }
            }
        }
        let (d, i, j) = best;
        if !d.is_finite() {
            break;
        }
        if num_speakers.is_none() && d > threshold {
            break;
        }

        let (ni, nj) = (members[i].len() as f64, members[j].len() as f64);
        for k in 0..n {
            if k != i && k != j && alive[k] {
                let nd = (ni * dist[i][k] + nj * dist[j][k]) / (ni + nj);
                dist[i][k] = nd;
                dist[k][i] = nd;
            }
        }
        let moved = std::mem::take(&mut members[j]);
        members[i].extend(moved);
        alive[j] = false;
    }

    let mut order: Vec<(usize, usize)> = members
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.is_empty())
        .map(|(idx, m)| (*m.iter().min().unwrap(), idx))
        .collect();
    order.sort_unstable();
    let mut labels = vec![0u32; n];
    for (cluster_id, (_, idx)) in order.iter().enumerate() {
        for &member in &members[*idx] {
            labels[member] = cluster_id as u32;
        }
    }
    labels
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkKey {
    pub window: usize,
    pub local_bit: u8,
    pub mixed: bool,
    pub short: bool,
}

pub fn cluster_constrained(
    keys: &[ChunkKey],
    embeddings: &[Vec<f32>],
    threshold: f64,
    num_speakers: Option<usize>,
) -> Vec<u32> {
    let n = embeddings.len();
    if n == 0 {
        return Vec::new();
    }
    let mut dist = vec![vec![0.0f64; n]; n];
    let mut linked = vec![vec![false; n]; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let d_raw = cosine_distance(&embeddings[i], &embeddings[j]);
            if keys[i].window == keys[j].window
                && keys[i].local_bit != keys[j].local_bit
                && !keys[i].mixed
                && !keys[j].mixed
                && !keys[i].short
                && !keys[j].short
                && d_raw > 0.15
            {
                dist[i][j] = f64::INFINITY;
                dist[j][i] = f64::INFINITY;
                linked[i][j] = true;
                linked[j][i] = true;
            } else {
                let d = cosine_distance(&embeddings[i], &embeddings[j]);
                dist[i][j] = d;
                dist[j][i] = d;
            }
        }
    }
    let mut members: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut alive: Vec<bool> = vec![true; n];
    let mut is_mixed: Vec<bool> = (0..n).map(|i| keys[i].mixed || keys[i].short).collect();

    loop {
        if let Some(k) = num_speakers {
            if alive.iter().filter(|&&a| a).count() <= k.max(1) {
                break;
            }
        }
        let mut best = (f64::INFINITY, 0usize, 0usize);
        for i in 0..n {
            if !alive[i] || is_mixed[i] {
                continue;
            }
            for j in (i + 1)..n {
                if alive[j] && !is_mixed[j] && dist[i][j] < best.0 {
                    best = (dist[i][j], i, j);
                }
            }
        }
        let (d, i, j) = best;
        if !d.is_finite() || (num_speakers.is_none() && d > threshold) {
            break;
        }
        let (ni, nj) = (members[i].len() as f64, members[j].len() as f64);
        for k in 0..n {
            if k != i && k != j && alive[k] {
                let nd = if linked[i][k] || linked[j][k] {
                    f64::INFINITY
                } else {
                    (ni * dist[i][k] + nj * dist[j][k]) / (ni + nj)
                };
                dist[i][k] = nd;
                dist[k][i] = nd;
            }
        }
        let moved = std::mem::take(&mut members[j]);
        members[i].extend(moved);
        alive[j] = false;
    }

    for m in 0..n {
        if !alive[m] || !is_mixed[m] {
            continue;
        }
        let mut best = (f64::INFINITY, m);
        for c in 0..n {
            if c == m || !alive[c] || is_mixed[c] {
                continue;
            }
            if linked[m][c] {
                continue;
            }
            let centroid = crate::voices::centroid(
                &members[c].iter().map(|&idx| embeddings[idx].clone()).collect::<Vec<_>>(),
            );
            let Some(centroid) = centroid else { continue };
            let d = cosine_distance(&embeddings[m], &centroid);
            if d < best.0 {
                best = (d, c);
            }
        }
        let (d, c) = best;
        if c != m && (num_speakers.is_some() || d <= threshold) {
            let moved = std::mem::take(&mut members[m]);
            members[c].extend(moved);
            alive[m] = false;
        }
    }

    let mut order: Vec<(usize, usize)> = members
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.is_empty())
        .map(|(idx, m)| (m.iter().min().copied().unwrap_or(usize::MAX), idx))
        .collect();
    order.sort_unstable();
    let mut labels = vec![0u32; n];
    for (cluster_id, (_, idx)) in order.iter().enumerate() {
        for &member in &members[*idx] {
            labels[member] = cluster_id as u32;
        }
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(v: &[f32]) -> Vec<f32> {
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter().map(|x| x / n).collect()
    }

    #[test]
    fn cosine_distance_basics() {
        assert!(cosine_distance(&unit(&[1.0, 0.0]), &unit(&[1.0, 0.0])).abs() < 1e-9);
        assert!((cosine_distance(&unit(&[1.0, 0.0]), &unit(&[0.0, 1.0])) - 1.0).abs() < 1e-9);
        assert!((cosine_distance(&[0.0, 0.0], &[1.0, 0.0]) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn two_blobs_become_two_clusters() {

        let embs = vec![
            unit(&[1.0, 0.01, 0.0]),
            unit(&[0.99, 0.0, 0.02]),
            unit(&[1.0, -0.01, 0.01]),
            unit(&[0.0, 1.0, 0.01]),
            unit(&[0.02, 0.99, 0.0]),
            unit(&[0.0, 1.0, -0.02]),
        ];
        let labels = cluster(&embs, 0.5, None);
        assert_eq!(labels, vec![0, 0, 0, 1, 1, 1]);
    }

    #[test]
    fn threshold_prevents_merging_distant_clusters() {
        let embs = vec![unit(&[1.0, 0.0]), unit(&[0.0, 1.0])];
        assert_eq!(cluster(&embs, 0.5, None), vec![0, 1]);

        assert_eq!(cluster(&embs, 1.5, None), vec![0, 0]);
    }

    #[test]
    fn forced_k_overrides_threshold() {
        let embs = vec![
            unit(&[1.0, 0.0, 0.0]),
            unit(&[0.0, 1.0, 0.0]),
            unit(&[0.0, 0.0, 1.0]),
        ];
        let labels = cluster(&embs, 0.5, Some(2));
        assert_eq!(labels.iter().max().unwrap(), &1);

        assert_eq!(labels[0], 0);
    }

    #[test]
    fn labels_follow_first_appearance() {

        let embs = vec![
            unit(&[0.0, 1.0]),
            unit(&[1.0, 0.0]),
            unit(&[0.05, 1.0]),
            unit(&[1.0, 0.05]),
        ];
        let labels = cluster(&embs, 0.5, None);
        assert_eq!(labels, vec![0, 1, 0, 1]);
    }

    #[test]
    fn cannot_link_keeps_same_window_local_speakers_apart() {
        let embs = vec![unit(&[1.0, 0.0, 0.0]), unit(&[0.99, 0.02, 0.02]), unit(&[0.98, 0.05, 0.0])];
        let keys = [
            ChunkKey { window: 0, local_bit: 0, mixed: false, short: false },
            ChunkKey { window: 0, local_bit: 1, mixed: false, short: false },
            ChunkKey { window: 1, local_bit: 0, mixed: false, short: false },
        ];
        let labels = cluster_constrained(&keys, &embs, 0.5, None);
        assert_ne!(labels[0], labels[1]);
        assert_eq!(labels[1], labels[2]);
        let unconstrained = cluster(&embs, 0.5, None);
        assert_eq!(unconstrained[0], unconstrained[1]);
    }

    #[test]
    fn short_chunks_attach_without_seeding_clusters() {
        let embs = vec![
            unit(&[1.0, 0.0, 0.0]),
            unit(&[0.99, 0.02, 0.0]),
            unit(&[0.0, 1.0, 0.0]),
            unit(&[0.0, 0.99, 0.02]),
        ];
        let keys = [
            ChunkKey { window: 0, local_bit: 0, mixed: false, short: true },
            ChunkKey { window: 1, local_bit: 0, mixed: false, short: false },
            ChunkKey { window: 0, local_bit: 1, mixed: false, short: false },
            ChunkKey { window: 1, local_bit: 1, mixed: false, short: true },
        ];
        let labels = cluster_constrained(&keys, &embs, 0.5, None);
        assert_eq!(labels[0], labels[1]);
        assert_eq!(labels[3], labels[2]);
        assert_ne!(labels[0], labels[2]);
    }

    #[test]
    fn mixed_chunk_does_not_pollute_clean_clusters() {
        let embs = vec![
            unit(&[1.0, 0.0, 0.0]),
            unit(&[0.99, 0.02, 0.0]),
            unit(&[0.0, 1.0, 0.0]),
            unit(&[0.95, 0.31, 0.0]),
        ];
        let keys = [
            ChunkKey { window: 0, local_bit: 0, mixed: false, short: false },
            ChunkKey { window: 1, local_bit: 0, mixed: false, short: false },
            ChunkKey { window: 0, local_bit: 1, mixed: false, short: false },
            ChunkKey { window: 0, local_bit: 0, mixed: true, short: false },
        ];
        let labels = cluster_constrained(&keys, &embs, 0.5, None);
        assert_eq!(labels[0], labels[1]);
        assert_ne!(labels[0], labels[2]);
        assert_eq!(labels[3], labels[0], "{labels:?}");
    }

    #[test]
    fn empty_and_single() {
        assert!(cluster(&[], 0.5, None).is_empty());
        assert_eq!(cluster(&[unit(&[1.0])], 0.5, None), vec![0]);
    }
}
