//! Port of `src/organizers/method_25_by_semantic_similarity.py`.
//!
//! * Embeddings: the Python `StubSentenceEmbedder` (sha256 chain, deterministic). The real
//!   `SentenceTransformer` model is behind the [`Embedder`] trait and has no implementation here: model
//!   weights are not downloaded (owner rule), so only the stub path is ported.
//! * Clustering: scikit-learn 1.9 `KMeans(n_clusters, random_state=42)` with the default
//!   `init="k-means++"`, `n_init=1`, `algorithm="lloyd"`, `tol=1e-4`, `max_iter=300`. The seeding uses
//!   numpy's legacy `RandomState(42)` (MT19937), reproduced by [`Mt19937`].
//!
//! Evidence bar (see DECISIONS): labels are compared with the adjusted Rand index against sklearn (>= 0.99),
//! inertia relative to sklearn within 1e-6.
use crate::page::PageContent;
use crate::pyjson::dumps_indent;
use crate::records::py_strip;
use anyhow::Result;
use indexmap::IndexMap;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

/// Text embedder. The sentence-transformers model would implement this trait; it is not available here.
pub trait Embedder {
    fn encode(&self, texts: &[String]) -> Vec<Vec<f64>>;
}

/// Port of `StubSentenceEmbedder(dim=32).encode`: `sha256(sha256(text))` bytes divided by 255.
pub struct StubEmbedder {
    pub dim: usize,
}

impl Default for StubEmbedder {
    fn default() -> Self {
        StubEmbedder { dim: 32 }
    }
}

impl Embedder for StubEmbedder {
    fn encode(&self, texts: &[String]) -> Vec<Vec<f64>> {
        texts
            .iter()
            .map(|t| {
                let digest = Sha256::digest(t.as_bytes());
                let mut vals: Vec<f64> = Vec::new();
                let mut seed: Vec<u8> = digest.to_vec();
                while vals.len() < self.dim {
                    seed = Sha256::digest(&seed).to_vec();
                    vals.extend(seed.iter().map(|&b| b as f64 / 255.0));
                }
                vals.truncate(self.dim);
                vals
            })
            .collect()
    }
}

/// MT19937 with numpy's legacy integer seeding (`RandomState(seed)`), and `random_sample` (53-bit doubles).
pub struct Mt19937 {
    mt: [u32; 624],
    idx: usize,
}

impl Mt19937 {
    pub fn new(seed: u32) -> Self {
        let mut mt = [0u32; 624];
        mt[0] = seed;
        for i in 1..624 {
            mt[i] = 1812433253u32.wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_add(i as u32);
        }
        Mt19937 { mt, idx: 624 }
    }

    fn generate(&mut self) {
        for i in 0..624 {
            let y = (self.mt[i] & 0x8000_0000) | (self.mt[(i + 1) % 624] & 0x7fff_ffff);
            let mag = if y & 1 == 1 { 0x9908_b0df } else { 0 };
            self.mt[i] = self.mt[(i + 397) % 624] ^ (y >> 1) ^ mag;
        }
        self.idx = 0;
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.idx >= 624 {
            self.generate();
        }
        let mut y = self.mt[self.idx];
        self.idx += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// numpy `random_sample()`: `(a * 67108864 + b) / 9007199254740992` with `a = u32 >> 5`, `b = u32 >> 6`.
    pub fn random_sample(&mut self) -> f64 {
        let a = (self.next_u32() >> 5) as f64;
        let b = (self.next_u32() >> 6) as f64;
        (a * 67_108_864.0 + b) / 9_007_199_254_740_992.0
    }
}

fn sq_dist(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

/// Output of [`kmeans`].
pub struct KMeansFit {
    pub labels: Vec<usize>,
    pub inertia: f64,
    pub centers: Vec<Vec<f64>>,
}

/// `numpy.random.RandomState.choice(n, p=cdf-weights)` for a single draw (side="right" searchsorted).
fn choice_uniform(rng: &mut Mt19937, n: usize) -> usize {
    let p = 1.0 / n as f64;
    let mut cdf: Vec<f64> = Vec::with_capacity(n);
    let mut acc = 0.0;
    for _ in 0..n {
        acc += p;
        cdf.push(acc);
    }
    let last = *cdf.last().expect("n > 0");
    for c in cdf.iter_mut() {
        *c /= last;
    }
    let u = rng.random_sample();
    cdf.partition_point(|&c| c <= u).min(n - 1)
}

/// sklearn `_kmeans_plusplus` with unit sample weights.
fn kmeans_plusplus(x: &[Vec<f64>], k: usize, rng: &mut Mt19937) -> Vec<Vec<f64>> {
    let n = x.len();
    let n_local_trials = 2 + (k as f64).ln() as usize;
    let x_norm: Vec<f64> = x.iter().map(|r| r.iter().map(|v| v * v).sum()).collect();
    let mut centers: Vec<Vec<f64>> = Vec::with_capacity(k);
    let first = choice_uniform(rng, n);
    centers.push(x[first].clone());
    let c0 = &centers[0];
    let cc0: f64 = c0.iter().map(|v| v * v).sum();
    let mut closest: Vec<f64> = (0..n)
        .map(|i| (x_norm[i] + cc0 - 2.0 * x[i].iter().zip(c0).map(|(a, b)| a * b).sum::<f64>()).max(0.0))
        .collect();
    let mut current_pot: f64 = closest.iter().sum();
    while centers.len() < k {
        let rand_vals: Vec<f64> = (0..n_local_trials).map(|_| rng.random_sample() * current_pot).collect();
        // cumsum(sample_weight * closest) with unit weights
        let mut cum = Vec::with_capacity(n);
        let mut acc = 0.0;
        for &d in &closest {
            acc += d;
            cum.push(acc);
        }
        let candidates: Vec<usize> = rand_vals.iter().map(|&r| cum.partition_point(|&c| c < r).min(n - 1)).collect();
        let mut best: Option<(f64, usize, Vec<f64>)> = None;
        for &cand in &candidates {
            let cx = &x[cand];
            let cc: f64 = cx.iter().map(|v| v * v).sum();
            let newd: Vec<f64> = (0..n)
                .map(|i| {
                    let d = (x_norm[i] + cc - 2.0 * x[i].iter().zip(cx).map(|(a, b)| a * b).sum::<f64>()).max(0.0);
                    d.min(closest[i])
                })
                .collect();
            let pot: f64 = newd.iter().sum();
            if best.as_ref().is_none_or(|(bp, _, _)| pot < *bp) {
                best = Some((pot, cand, newd));
            }
        }
        let (pot, cand, newd) = best.expect("at least one candidate");
        current_pot = pot;
        closest = newd;
        centers.push(x[cand].clone());
    }
    centers
}

/// Nearest center per point (sklearn-style expanded distance, first minimum wins).
fn assign(x: &[Vec<f64>], centers: &[Vec<f64>]) -> Vec<usize> {
    x.iter()
        .map(|row| {
            let mut best = (f64::INFINITY, 0usize);
            for (j, c) in centers.iter().enumerate() {
                let d = sq_dist(row, c);
                if d < best.0 {
                    best = (d, j);
                }
            }
            best.1
        })
        .collect()
}

/// sklearn `KMeans(n_clusters=k, random_state=seed).fit_predict(x)` (k-means++, n_init=1, lloyd).
pub fn kmeans(x_in: &[Vec<f64>], k: usize, seed: u32) -> KMeansFit {
    let n = x_in.len();
    let d = x_in.first().map_or(0, |r| r.len());
    // sklearn centers the data before fitting and adds the mean back to the centers.
    let mut mean = vec![0.0; d];
    for row in x_in {
        for j in 0..d {
            mean[j] += row[j];
        }
    }
    for m in mean.iter_mut() {
        *m /= n as f64;
    }
    let x: Vec<Vec<f64>> = x_in.iter().map(|r| r.iter().zip(&mean).map(|(v, m)| v - m).collect()).collect();

    // tol: mean of per-feature variances times 1e-4
    let mut var_mean = 0.0;
    for j in 0..d {
        let m: f64 = x.iter().map(|r| r[j]).sum::<f64>() / n as f64;
        let v: f64 = x.iter().map(|r| (r[j] - m) * (r[j] - m)).sum::<f64>() / n as f64;
        var_mean += v;
    }
    let tol = (var_mean / d as f64) * 1e-4;

    let mut rng = Mt19937::new(seed);
    let mut centers = kmeans_plusplus(&x, k, &mut rng);
    let mut labels = vec![usize::MAX; n];
    let mut labels_old = labels.clone();
    let mut strict = false;
    for _ in 0..300 {
        let new_labels = assign(&x, &centers);
        // update centers as the mean of assigned points (sequential sums, like sklearn's chunked update)
        let mut sums = vec![vec![0.0; d]; k];
        let mut counts = vec![0usize; k];
        for (i, &l) in new_labels.iter().enumerate() {
            counts[l] += 1;
            for j in 0..d {
                sums[l][j] += x[i][j];
            }
        }
        let mut new_centers = centers.clone();
        for c in 0..k {
            if counts[c] > 0 {
                for j in 0..d {
                    new_centers[c][j] = sums[c][j] / counts[c] as f64;
                }
            }
        }
        // empty clusters: relocate to the points farthest from their centers (sklearn behaviour)
        let empty: Vec<usize> = (0..k).filter(|&c| counts[c] == 0).collect();
        if !empty.is_empty() {
            let mut far: Vec<(f64, usize)> = (0..n).map(|i| (sq_dist(&x[i], &centers[new_labels[i]]), i)).collect();
            far.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            for (slot, &c) in empty.iter().enumerate() {
                new_centers[c] = x[far[slot].1].clone();
            }
        }
        let shift_tot: f64 = (0..k).map(|c| sq_dist(&new_centers[c], &centers[c])).sum();
        labels = new_labels;
        centers = new_centers;
        if labels == labels_old {
            strict = true;
            break;
        }
        if shift_tot <= tol {
            break;
        }
        labels_old = labels.clone();
    }
    if !strict {
        labels = assign(&x, &centers);
    }
    let inertia: f64 = (0..n).map(|i| sq_dist(&x[i], &centers[labels[i]])).sum();
    // undo the centering on the centers
    let centers_out: Vec<Vec<f64>> =
        centers.iter().map(|c| c.iter().zip(&mean).map(|(v, m)| v + m).collect()).collect();
    KMeansFit { labels, inertia, centers: centers_out }
}

/// Method 25 with the stub embedder: groups pages by cluster and writes `summary.json` plus one
/// `cluster_<id>.json` per cluster, like the Python `BySemanticSimilarityOrganizer.run`.
pub fn method_25(pages: &[PageContent], out: &Path) -> Result<Value> {
    method_25_with(pages, out, &StubEmbedder::default(), 5)
}

/// Method 25 with an explicit embedder and cluster count (the Python constructor defaults are used by `method_25`).
pub fn method_25_with(pages: &[PageContent], out: &Path, embedder: &dyn Embedder, n_clusters: usize) -> Result<Value> {
    let mut texts: Vec<String> = Vec::new();
    let mut valid: Vec<&PageContent> = Vec::new();
    for p in pages {
        let v = p.to_value();
        let title = v["title"].as_str().unwrap_or("");
        let meta = v["meta_description"].as_str().unwrap_or("");
        let body: String = v["text_content"].as_str().unwrap_or("").chars().take(500).collect();
        let text = format!("{title} {meta} {body}");
        if !py_strip(&text).is_empty() {
            texts.push(text);
            valid.push(p);
        }
    }
    let mut organized: IndexMap<String, Vec<&PageContent>> = IndexMap::new();
    if valid.len() < 2 {
        organized.insert("cluster_0".to_string(), valid.clone());
    } else {
        let emb = embedder.encode(&texts);
        let k = n_clusters.min(valid.len());
        let fit = kmeans(&emb, k, 42);
        for (p, &l) in valid.iter().zip(&fit.labels) {
            organized.entry(format!("cluster_{l}")).or_default().push(p);
        }
    }
    let sizes: serde_json::Map<String, Value> = organized.iter().map(|(k, v)| (k.clone(), json!(v.len()))).collect();
    let summary = json!({
        "method": "by_semantic_similarity",
        "num_clusters": organized.len(),
        "cluster_sizes": sizes,
    });
    fs::create_dir_all(out)?;
    fs::write(out.join("summary.json"), dumps_indent(&summary, 2))?;
    for (id, group) in &organized {
        let items: Vec<Value> = group.iter().map(|p| p.to_value()).collect();
        fs::write(out.join(format!("{id}.json")), dumps_indent(&Value::Array(items), 2))?;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numpy_legacy_seed_42_first_sample() {
        // numpy: np.random.RandomState(42).random_sample() == 0.3745401188473625
        let mut rng = Mt19937::new(42);
        assert_eq!(rng.random_sample(), 0.3745401188473625);
    }

    #[test]
    fn numpy_choice_seed_42() {
        // numpy: RandomState(42).choice(10, p=np.full(10, 0.1)) == 3
        let mut rng = Mt19937::new(42);
        assert_eq!(choice_uniform(&mut rng, 10), 3);
    }

    #[test]
    fn stub_embedder_is_32_values_in_unit_interval() {
        let v = StubEmbedder::default().encode(&["hello".to_string()]);
        assert_eq!(v[0].len(), 32);
        assert!(v[0].iter().all(|x| (0.0..=1.0).contains(x)));
    }
}
