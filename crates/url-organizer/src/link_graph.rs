//! Port of `src/analyzers/link_graph_analyzer.py`: link graph built from crawled pages, PageRank,
//! HITS, in/out degree, betweenness and closeness centrality, and page-type counts.
//!
//! NOT ported yet: `detect_communities` (networkx greedy modularity, tie-breaking is not reproducible
//! here) and the `graph.gexf` export. The analysis JSON therefore has no `communities` key.
//!
//! Parity is checked by `tests/parity/run_link_graph_parity.py` (floats compared within a stated
//! tolerance; integer and structural output exact).
use crate::page::PageContent;
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

/// networkx `nx.pagerank` defaults used by the Python analyzer (alpha=0.85; max_iter=100; tol=1e-6).
const PR_ALPHA: f64 = 0.85;
const PR_MAX_ITER: usize = 100;
const PR_TOL: f64 = 1.0e-6;
/// Power iteration for the HITS singular vector (converged to 1e-13 in L1).
const HITS_POWER_MAX_ITER: usize = 100_000;
const HITS_POWER_TOL: f64 = 1.0e-13;

/// Directed graph with networkx insertion order: nodes and successor lists keep first-insertion order.
#[derive(Default)]
pub struct Graph {
    nodes: Vec<String>,
    index: HashMap<String, usize>,
    succ: Vec<Vec<usize>>,
    pred: Vec<Vec<usize>>,
    edges: HashSet<(usize, usize)>,
}

impl Graph {
    fn add_node(&mut self, name: &str) -> usize {
        if let Some(&i) = self.index.get(name) {
            return i;
        }
        let i = self.nodes.len();
        self.nodes.push(name.to_string());
        self.index.insert(name.to_string(), i);
        self.succ.push(Vec::new());
        self.pred.push(Vec::new());
        i
    }

    fn add_edge(&mut self, u: usize, v: usize) {
        if self.edges.insert((u, v)) {
            self.succ[u].push(v);
            self.pred[v].push(u);
        }
    }

    fn len(&self) -> usize {
        self.nodes.len()
    }

    fn num_edges(&self) -> usize {
        self.edges.len()
    }

    /// `nx.is_weakly_connected` (raises for an empty graph, as networkx does).
    fn is_weakly_connected(&self) -> Result<bool> {
        if self.len() == 0 {
            bail!("Connectivity is undefined for the null graph.");
        }
        Ok(self.weak_components().len() == 1)
    }

    /// Weakly connected components, each as a list of node indices, in node order of discovery.
    fn weak_components(&self) -> Vec<Vec<usize>> {
        let n = self.len();
        let mut seen = vec![false; n];
        let mut comps = Vec::new();
        for s in 0..n {
            if seen[s] {
                continue;
            }
            seen[s] = true;
            let mut comp = vec![s];
            let mut q = VecDeque::from([s]);
            while let Some(v) = q.pop_front() {
                for &w in self.succ[v].iter().chain(self.pred[v].iter()) {
                    if !seen[w] {
                        seen[w] = true;
                        comp.push(w);
                        q.push_back(w);
                    }
                }
            }
            comps.push(comp);
        }
        comps
    }
}

/// `build_graph`: nodes are the page URLs; an edge is added for each internal link that names a page URL
/// or a page final URL. Link targets that are only final URLs become nodes too (networkx `add_edge`).
pub fn build_graph(pages: &[PageContent]) -> Result<Graph> {
    let mut g = Graph::default();
    let mut known: HashSet<String> = HashSet::new();
    for p in pages {
        known.insert(p.url().to_string());
        if let Some(f) = p.to_value()["final_url"].as_str() {
            known.insert(f.to_string());
        }
    }
    for p in pages {
        g.add_node(p.url());
    }
    for p in pages {
        let src = g.add_node(p.url());
        for link in p.str_list("internal_links")? {
            if known.contains(&link) || g.index.contains_key(&link) {
                let dst = g.add_node(&link);
                g.add_edge(src, dst);
            }
        }
    }
    Ok(g)
}

/// `nx.pagerank(G, alpha)` by power iteration (python variant of networkx; unweighted, uniform
/// personalization and dangling weights). Returns None when it does not converge (Python returns {}).
pub fn pagerank(g: &Graph) -> Option<Vec<f64>> {
    let n = g.len();
    if n == 0 {
        return Some(Vec::new());
    }
    let nf = n as f64;
    let p = 1.0 / nf;
    let dangling: Vec<usize> = (0..n).filter(|&i| g.succ[i].is_empty()).collect();
    let mut x = vec![p; n];
    for _ in 0..PR_MAX_ITER {
        let xlast = x.clone();
        x = vec![0.0; n];
        let danglesum = PR_ALPHA * dangling.iter().map(|&i| xlast[i]).sum::<f64>();
        for i in 0..n {
            let wt = 1.0 / g.succ[i].len() as f64;
            for &j in &g.succ[i] {
                x[j] += PR_ALPHA * xlast[i] * wt;
            }
            x[i] += danglesum * p + (1.0 - PR_ALPHA) * p;
        }
        let err: f64 = (0..n).map(|i| (x[i] - xlast[i]).abs()).sum();
        if err < nf * PR_TOL {
            let total: f64 = x.iter().sum();
            return Some(x.iter().map(|v| v / total).collect());
        }
    }
    None
}

/// `nx.hits(G)`: networkx computes the principal singular vector of the adjacency matrix (scipy `svds`),
/// then `h = A a`, both normalized to sum 1. This port finds the same vector by power iteration on
/// `A^T A` (nonnegative, so the Perron vector is nonnegative and the sign is fixed). Undefined (None)
/// when there are no edges; networkx returns an arbitrary vector there. Degenerate top singular value:
/// the vector is not unique and parity is not claimed (see the driver).
pub fn hits(g: &Graph) -> Option<(Vec<f64>, Vec<f64>)> {
    let n = g.len();
    if n == 0 || g.num_edges() == 0 {
        return None;
    }
    let mut a = vec![1.0; n];
    for _ in 0..HITS_POWER_MAX_ITER {
        let h = matvec_a(g, &a);
        let mut next = matvec_at(g, &h);
        let norm = next.iter().map(|v| v * v).sum::<f64>().sqrt();
        if norm == 0.0 {
            return None;
        }
        next.iter_mut().for_each(|v| *v /= norm);
        let err: f64 = (0..n).map(|i| (next[i] - a[i]).abs()).sum();
        a = next;
        if err < HITS_POWER_TOL {
            break;
        }
    }
    let mut h = matvec_a(g, &a);
    let sh: f64 = h.iter().sum();
    if sh <= 0.0 {
        return None;
    }
    h.iter_mut().for_each(|v| *v /= sh);
    let sa: f64 = a.iter().sum();
    if sa <= 0.0 {
        return None;
    }
    a.iter_mut().for_each(|v| *v /= sa);
    Some((h, a))
}

/// `(A x)[i] = sum_{j in succ(i)} x[j]`
fn matvec_a(g: &Graph, x: &[f64]) -> Vec<f64> {
    (0..g.len()).map(|i| g.succ[i].iter().map(|&j| x[j]).sum()).collect()
}

/// `(A^T x)[j] = sum_{i in pred(j)} x[i]`
fn matvec_at(g: &Graph, x: &[f64]) -> Vec<f64> {
    (0..g.len()).map(|j| g.pred[j].iter().map(|&i| x[i]).sum()).collect()
}

/// `nx.betweenness_centrality(G)` (directed, unweighted, normalized) by Brandes' algorithm.
pub fn betweenness(g: &Graph) -> Vec<f64> {
    let n = g.len();
    let mut cb = vec![0.0; n];
    for s in 0..n {
        let mut stack = Vec::new();
        let mut pred: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut sigma = vec![0.0_f64; n];
        let mut dist = vec![-1_i64; n];
        sigma[s] = 1.0;
        dist[s] = 0;
        let mut q = VecDeque::from([s]);
        while let Some(v) = q.pop_front() {
            stack.push(v);
            for &w in &g.succ[v] {
                if dist[w] < 0 {
                    dist[w] = dist[v] + 1;
                    q.push_back(w);
                }
                if dist[w] == dist[v] + 1 {
                    sigma[w] += sigma[v];
                    pred[w].push(v);
                }
            }
        }
        let mut delta = vec![0.0_f64; n];
        while let Some(w) = stack.pop() {
            for &v in &pred[w] {
                delta[v] += sigma[v] / sigma[w] * (1.0 + delta[w]);
            }
            if w != s {
                cb[w] += delta[w];
            }
        }
    }
    if n > 2 {
        let scale = 1.0 / (((n - 1) * (n - 2)) as f64);
        cb.iter_mut().for_each(|v| *v *= scale);
    }
    cb
}

/// networkx closeness (wf_improved, distances to the node along directed edges), computed per weakly
/// connected component. For a single-node component the value is 0.
pub fn closeness(g: &Graph) -> Vec<f64> {
    let n = g.len();
    let mut out = vec![0.0; n];
    for comp in g.weak_components() {
        let size = comp.len();
        for &u in &comp {
            let mut dist = vec![-1_i64; n];
            dist[u] = 0;
            let mut q = VecDeque::from([u]);
            let (mut reach, mut totsp) = (1_usize, 0_i64);
            while let Some(v) = q.pop_front() {
                for &w in &g.pred[v] {
                    if dist[w] < 0 {
                        dist[w] = dist[v] + 1;
                        totsp += dist[w];
                        reach += 1;
                        q.push_back(w);
                    }
                }
            }
            if totsp > 0 && size > 1 {
                let r = (reach - 1) as f64;
                out[u] = (r / totsp as f64) * (r / (size - 1) as f64);
            }
        }
    }
    out
}

/// Top-`k` `(node, score)` pairs, sorted by score descending. Equal scores keep node order (stable sort),
/// as Python's `sorted(..., reverse=True)` does.
fn top(scores: &[(usize, f64)], k: usize) -> Vec<(usize, f64)> {
    let mut v = scores.to_vec();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    v.truncate(k);
    v
}

fn classify(in_d: usize, out_d: usize) -> &'static str {
    if in_d >= 5 && out_d >= 3 {
        "cornerstone"
    } else if out_d >= 10 {
        "hub"
    } else if in_d >= 5 {
        "authority"
    } else if out_d == 0 {
        "leaf"
    } else if in_d == 0 {
        "orphan"
    } else {
        "normal"
    }
}

/// `LinkGraphAnalyzer.analyze` without communities and without the gexf export.
pub fn analyze(pages: &[PageContent]) -> Result<Value> {
    let g = build_graph(pages)?;
    let n = g.len();
    let m = g.num_edges();
    let density = if m == 0 || n <= 1 { json!(0) } else { json!(m as f64 / (n as f64 * (n as f64 - 1.0))) };
    let connected = g.is_weakly_connected()?;

    let mut analysis = Map::new();
    analysis.insert(
        "graph_stats".into(),
        json!({"num_nodes": n, "num_edges": m, "density": density, "is_connected": connected}),
    );

    if let Some(pr) = pagerank(&g).filter(|pr| !pr.is_empty()) {
        let scored: Vec<(usize, f64)> = pr.iter().cloned().enumerate().collect();
        let top10: Vec<Value> =
            top(&scored, 10).into_iter().map(|(i, s)| json!({"url": g.nodes[i], "score": s})).collect();
        analysis.insert("pagerank".into(), json!({"top_10": top10}));
    }

    if let Some((hubs, auths)) = hits(&g) {
        let hs: Vec<(usize, f64)> = hubs.iter().cloned().enumerate().collect();
        let au: Vec<(usize, f64)> = auths.iter().cloned().enumerate().collect();
        let th: Vec<Value> = top(&hs, 10).into_iter().map(|(i, s)| json!({"url": g.nodes[i], "score": s})).collect();
        let ta: Vec<Value> = top(&au, 10).into_iter().map(|(i, s)| json!({"url": g.nodes[i], "score": s})).collect();
        analysis.insert("hits".into(), json!({"top_hubs": th, "top_authorities": ta}));
    }

    let mut centrality = Map::new();
    if n > 0 {
        let indeg: Vec<(usize, f64)> = (0..n).map(|i| (i, g.pred[i].len() as f64)).collect();
        let v: Vec<Value> =
            top(&indeg, 10).into_iter().map(|(i, d)| json!({"url": g.nodes[i], "degree": d as i64})).collect();
        centrality.insert("top_in_degree".into(), json!(v));
    }
    if n > 1 {
        let bc: Vec<(usize, f64)> = betweenness(&g).into_iter().enumerate().collect();
        let v: Vec<Value> = top(&bc, 10).into_iter().map(|(i, s)| json!({"url": g.nodes[i], "score": s})).collect();
        centrality.insert("top_betweenness".into(), json!(v));
        let cc: Vec<(usize, f64)> = closeness(&g).into_iter().enumerate().collect();
        let v: Vec<Value> = top(&cc, 10).into_iter().map(|(i, s)| json!({"url": g.nodes[i], "score": s})).collect();
        centrality.insert("top_closeness".into(), json!(v));
    }
    analysis.insert("centrality".into(), Value::Object(centrality));

    // page types: counts in first-seen order (Python dict insertion order)
    let mut order: Vec<&str> = Vec::new();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for i in 0..n {
        let t = classify(g.pred[i].len(), g.succ[i].len());
        if !counts.contains_key(t) {
            order.push(t);
        }
        *counts.entry(t).or_insert(0) += 1;
    }
    let mut pt = Map::new();
    for t in order {
        pt.insert(t.into(), json!(counts[t]));
    }
    analysis.insert("page_types".into(), Value::Object(pt));

    Ok(Value::Object(analysis))
}

/// Writes `link_graph_analysis.json` (indent 2, like the Python `json.dump(..., indent=2)`).
pub fn save(analysis: &Value, out_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(out_dir.join("link_graph_analysis.json"), serde_json::to_string_pretty(analysis)?)?;
    Ok(())
}
