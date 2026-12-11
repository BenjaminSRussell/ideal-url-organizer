//! Port of `src/analyzers/semantic_analyzer.py`, with the model-backed steps behind seams.
//!
//! Python's `SemanticAnalyzer.analyze` has five steps. Here:
//! - Step 1 (embeddings) and step 3 (`SemanticClusterer`: cosine distances, then sklearn's
//!   DBSCAN with `eps = 1 - threshold`, `min_samples = 2`, precomputed metric) are ported in
//!   full, through the `Embedder` trait. Only the stub embedder exists in Rust, so the
//!   `model` reported is "stub" and the clusters come from stub vectors. They are not what
//!   all-MiniLM-L6-v2 would give.
//! - Step 2 (spaCy NER), step 4 (TextBlob sentiment) and step 5 (LDA topics) are not ported.
//!   Python gates each one on an optional package. Here they stay at their empty defaults,
//!   which is what Python produces when those packages are missing. The parity driver
//!   (`tests/parity/run_semantic_analyzer_parity.py`) puts Python in that same configuration.
//! - Not written: Python's `embeddings.npy` (a pickled dict), which is not reproduced.
//!
//! Everything this module writes is integers and strings, so the parity check is byte-exact.

use crate::page::PageContent;
use crate::pyjson::dumps_indent;
use crate::records::py_strip;
use crate::semantic_cluster::Embedder;
use anyhow::Result;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::path::Path;

/// `TextEmbedder.embed_pages` input: title, meta description, first 500 characters of the body.
fn embed_text(p: &PageContent) -> String {
    let title = p.get("title").as_str().unwrap_or("");
    let meta = p.get("meta_description").as_str().unwrap_or("");
    let body: String = p.get("text_content").as_str().unwrap_or("").chars().take(500).collect();
    format!("{title} {meta} {body}")
}

/// `TextEmbedder.embed_pages`: URL → vector in first-seen order; a repeated URL overwrites its
/// vector in place, as a Python dict does.
fn embed_pages(embedder: &dyn Embedder, pages: &[PageContent]) -> IndexMap<String, Vec<f64>> {
    let mut urls = Vec::new();
    let mut texts = Vec::new();
    for p in pages {
        let text = embed_text(p);
        if !py_strip(&text).is_empty() {
            urls.push(p.url().to_string());
            texts.push(text);
        }
    }
    let mut out = IndexMap::new();
    if texts.is_empty() {
        return out;
    }
    for (url, vector) in urls.into_iter().zip(embedder.encode(&texts)) {
        out.insert(url, vector);
    }
    out
}

/// `sklearn.metrics.pairwise.cosine_distances(X)`: rows are L2-normalised (zero rows left as
/// they are), distance = clip(1 - dot, 0, 2), and the diagonal is set to 0.
fn cosine_distances(x: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let normed: Vec<Vec<f64>> = x
        .iter()
        .map(|row| {
            let norm = row.iter().map(|v| v * v).sum::<f64>().sqrt();
            let scale = if norm == 0.0 { 1.0 } else { norm };
            row.iter().map(|v| v / scale).collect()
        })
        .collect();
    let n = normed.len();
    let mut d = vec![vec![0.0f64; n]; n];
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            let dot: f64 = normed[i].iter().zip(&normed[j]).map(|(a, b)| a * b).sum();
            d[i][j] = (1.0 - dot).clamp(0.0, 2.0);
        }
    }
    d
}

/// sklearn `DBSCAN(eps, min_samples, metric='precomputed').fit_predict(D)`.
///
/// Neighbourhoods are `D <= eps` (self included). A point is core when its neighbourhood has
/// at least `min_samples` points. Clusters are grown from core points in index order, and
/// border points take the first cluster that reaches them, as sklearn's `_dbscan_inner` does.
fn dbscan(d: &[Vec<f64>], eps: f64, min_samples: usize) -> Vec<i64> {
    let n = d.len();
    let neighbours: Vec<Vec<usize>> = (0..n).map(|i| (0..n).filter(|&j| d[i][j] <= eps).collect()).collect();
    let is_core: Vec<bool> = neighbours.iter().map(|nb| nb.len() >= min_samples).collect();
    let mut labels = vec![-1i64; n];
    let mut next_label = 0i64;
    for start in 0..n {
        if labels[start] != -1 || !is_core[start] {
            continue;
        }
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            if labels[i] != -1 {
                continue;
            }
            labels[i] = next_label;
            if is_core[i] {
                for &v in &neighbours[i] {
                    if labels[v] == -1 {
                        stack.push(v);
                    }
                }
            }
        }
        next_label += 1;
    }
    labels
}

/// `SemanticClusterer.cluster_pages`. `None` where Python returns `{}` (no embeddings).
fn cluster_pages(embeddings: &IndexMap<String, Vec<f64>>, threshold: f64) -> Option<Value> {
    if embeddings.is_empty() {
        return None;
    }
    let urls: Vec<&String> = embeddings.keys().collect();
    let matrix: Vec<Vec<f64>> = embeddings.values().cloned().collect();
    let distances = cosine_distances(&matrix);
    let labels = dbscan(&distances, 1.0 - threshold, 2);

    // clusters in first-seen label order, as a defaultdict(list) would hold them
    let mut clusters: IndexMap<i64, Vec<&String>> = IndexMap::new();
    for (url, label) in urls.into_iter().zip(labels) {
        clusters.entry(label).or_default().push(url);
    }
    let mut cluster_list: Vec<(i64, Vec<&String>)> = clusters
        .iter()
        .filter(|(id, members)| **id != -1 && members.len() > 1)
        .map(|(id, members)| (*id, members.clone()))
        .collect();
    // Python's sort(reverse=True) is stable for equal keys
    cluster_list.sort_by_key(|c| std::cmp::Reverse(c.1.len()));
    let singleton_count = clusters.iter().filter(|(id, m)| **id != -1 && m.len() == 1).count();

    let list: Vec<Value> = cluster_list
        .iter()
        .map(|(id, members)| {
            json!({
                "id": id,
                "size": members.len(),
                "members": members.iter().map(|u| u.as_str()).collect::<Vec<_>>(),
            })
        })
        .collect();
    Some(json!({
        "clusters": list,
        "total_clusters": cluster_list.len(),
        "singleton_count": singleton_count,
    }))
}

/// `SemanticAnalyzer.analyze` with the model-backed steps at their unavailable defaults.
pub fn analyze(pages: &[PageContent], embedder: &dyn Embedder, model_name: &str) -> Value {
    let embeddings = embed_pages(embedder, pages);
    let dimension = embeddings.values().next().map_or(0, Vec::len);
    let mut analysis = Map::new();
    analysis.insert("total_pages".into(), json!(pages.len()));
    analysis.insert(
        "embeddings".into(),
        json!({"model": model_name, "dimension": dimension, "num_embedded": embeddings.len()}),
    );
    analysis.insert("entities".into(), json!({}));
    analysis.insert("topics".into(), json!({}));
    analysis.insert("similarity".into(), json!({}));
    if let Some(clusters) = cluster_pages(&embeddings, 0.7) {
        analysis.insert("clusters".into(), clusters);
    }
    Value::Object(analysis)
}

/// Writes `semantic_analysis.json` (indent 2, no trailing newline, as Python's `json.dump`).
pub fn run(pages: &[PageContent], embedder: &dyn Embedder, model_name: &str, out_dir: &Path) -> Result<Value> {
    let analysis = analyze(pages, embedder, model_name);
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(out_dir.join("semantic_analysis.json"), dumps_indent(&analysis, 2))?;
    Ok(analysis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dbscan_groups_and_noise() {
        // 0,1,2 mutually close; 3 far away (noise)
        let d = vec![
            vec![0.0, 0.1, 0.1, 0.9],
            vec![0.1, 0.0, 0.1, 0.9],
            vec![0.1, 0.1, 0.0, 0.9],
            vec![0.9, 0.9, 0.9, 0.0],
        ];
        assert_eq!(dbscan(&d, 0.3, 2), vec![0, 0, 0, -1]);
    }

    #[test]
    fn dbscan_two_clusters_and_noise() {
        let far = 0.9;
        let d = vec![
            vec![0.0, 0.1, far, far, far],
            vec![0.1, 0.0, far, far, far],
            vec![far, far, 0.0, 0.2, far],
            vec![far, far, 0.2, 0.0, far],
            vec![far, far, far, far, 0.0],
        ];
        assert_eq!(dbscan(&d, 0.3, 2), vec![0, 0, 1, 1, -1]);
    }

    #[test]
    fn no_embeddings_no_clusters_key() {
        assert!(cluster_pages(&IndexMap::new(), 0.7).is_none());
    }
}
