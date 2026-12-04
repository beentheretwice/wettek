//! Speaker clustering: average-linkage agglomerative over cosine distance.
//! Pure logic, mirrors sherpa-onnx FastClustering semantics: merge closest
//! clusters while their distance is <= threshold (default 0.5), or down to a
//! forced cluster count. Distance matrix + Lance-Williams style update keeps
//! it fast enough for meeting-sized inputs (hundreds of segments).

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
    // Distance matrix (full, symmetric; diagonal unused).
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
        // Closest alive pair.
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
        // Merge j into i with average-linkage update:
        // d(i∪j, k) = (|i|*d(i,k) + |j|*d(j,k)) / (|i|+|j|)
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

    // Label by first appearance of each surviving cluster's earliest member.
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
        // Blob A around [1,0,0], blob B around [0,1,0] — orthogonal.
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
        // Huge threshold merges everything.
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
        assert_eq!(labels.iter().max().unwrap(), &1); // exactly 2 clusters
        // Orthogonal singletons: first two merge by first-appearance order.
        assert_eq!(labels[0], 0);
    }

    #[test]
    fn labels_follow_first_appearance() {
        // B-like point first, then A-like, then B, then A.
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
    fn empty_and_single() {
        assert!(cluster(&[], 0.5, None).is_empty());
        assert_eq!(cluster(&[unit(&[1.0])], 0.5, None), vec![0]);
    }
}
