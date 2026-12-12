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
use indexmap::IndexMap;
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
    if let Some(c) = communities(&g) {
        analysis.insert("communities".into(), c);
    }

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

/// Heap element of networkx's `_HeapElement`: ordered by priority, then by the element (a node-name pair).
#[derive(Clone, Copy)]
struct HeapEl {
    pri: f64,
    el: (usize, usize),
}

/// networkx `MappedQueue`: a binary min-heap keyed by element, with the same sift code, so that the
/// sequence of operations (and hence which entry is the maximum) matches networkx exactly.
struct MappedQueue {
    heap: Vec<HeapEl>,
    pos: HashMap<(usize, usize), usize>,
}

impl MappedQueue {
    fn new(items: Vec<HeapEl>, rk: &[usize]) -> Self {
        let mut q = MappedQueue { heap: items, pos: HashMap::new() };
        // networkx builds the heap with heapq.heapify, whose sift stops at the start index (not the root).
        // Sifting to the root here broke the heap order and later corrupted the merge queue (issue: random-30-4).
        let n = q.heap.len();
        for i in (0..n / 2).rev() {
            q.siftup_bounded(i, i, rk);
        }
        q.pos = q.heap.iter().enumerate().map(|(i, h)| (h.el, i)).collect();
        q
    }

    fn len(&self) -> usize {
        self.heap.len()
    }

    fn lt(a: &HeapEl, b: &HeapEl, rk: &[usize]) -> bool {
        // Equal gains: the lowest node-id pair wins (owner decision 2026-12-09). Python's heap ties depend on
        // hash order, so this is a documented choice, not a reproduction. `rk` is kept for the other heap calls.
        let _ = rk;
        if a.pri == b.pri { a.el < b.el } else { a.pri < b.pri }
    }

    fn push(&mut self, el: (usize, usize), pri: f64, rk: &[usize]) -> bool {
        if self.pos.contains_key(&el) {
            return false;
        }
        let p = self.heap.len();
        self.heap.push(HeapEl { pri, el });
        self.pos.insert(el, p);
        self.siftdown(0, p, rk);
        true
    }

    fn pop(&mut self, rk: &[usize]) -> HeapEl {
        let top = self.heap[0];
        self.pos.remove(&top.el);
        if self.heap.len() == 1 {
            self.heap.pop();
            return top;
        }
        let last = self.heap.pop().expect("non-empty");
        self.heap[0] = last;
        self.pos.insert(last.el, 0);
        self.siftup(0, rk);
        top
    }

    fn update(&mut self, key: (usize, usize), new: HeapEl, rk: &[usize]) {
        let p = self.pos[&key];
        self.heap[p] = new;
        self.pos.remove(&key);
        self.pos.insert(new.el, p);
        self.siftup(p, rk);
    }

    fn remove(&mut self, key: (usize, usize), rk: &[usize]) {
        let p = self.pos.remove(&key).expect("element present");
        if p == self.heap.len() - 1 {
            self.heap.pop();
            return;
        }
        let last = self.heap.pop().expect("non-empty");
        self.heap[p] = last;
        self.pos.insert(last.el, p);
        self.siftup(p, rk);
    }

    /// networkx `_siftup`: bottom-up to a leaf, then back up to the root.
    fn siftup(&mut self, pos: usize, rk: &[usize]) {
        self.siftup_bounded(pos, 0, rk);
    }

    /// heapq's `_siftup` (heapify): bottom-up to a leaf, then back up only to `bound`.
    fn siftup_bounded(&mut self, mut pos: usize, bound: usize, rk: &[usize]) {
        let end = self.heap.len();
        let newitem = self.heap[pos];
        let mut child = 2 * pos + 1;
        while child < end {
            let mut c = child;
            let right = child + 1;
            if right < end && !Self::lt(&self.heap[child], &self.heap[right], rk) {
                c = right;
            }
            self.heap[pos] = self.heap[c];
            self.pos.insert(self.heap[pos].el, pos);
            pos = c;
            child = 2 * pos + 1;
        }
        while pos > bound {
            let parent = (pos - 1) >> 1;
            if !Self::lt(&newitem, &self.heap[parent], rk) {
                break;
            }
            self.heap[pos] = self.heap[parent];
            self.pos.insert(self.heap[pos].el, pos);
            pos = parent;
        }
        self.heap[pos] = newitem;
        self.pos.insert(newitem.el, pos);
    }

    fn siftdown(&mut self, start: usize, mut pos: usize, rk: &[usize]) {
        let newitem = self.heap[pos];
        while pos > start {
            let parent = (pos - 1) >> 1;
            if !Self::lt(&newitem, &self.heap[parent], rk) {
                break;
            }
            self.heap[pos] = self.heap[parent];
            self.pos.insert(self.heap[pos].el, pos);
            pos = parent;
        }
        self.heap[pos] = newitem;
        self.pos.insert(newitem.el, pos);
    }
}

/// Equal merge gains are broken by the lowest node-id pair (owner decision, DECISIONS_FOR_REVIEW.md). networkx
/// breaks them by hash order, so tie cases can differ from Python; all other cases follow networkx's heap.
///
/// `detect_communities`: networkx `greedy_modularity_communities` (Clauset-Newman-Moore) with the
/// Python defaults (cutoff 1, best_n = N). This follows networkx's generator step by step, including its
/// max-heap bookkeeping (which does not always select the global best gain). Returns the partition as
/// lists of node indices in networkx's community order (node order of the surviving representative,
/// stable-sorted by size, descending), or None when the graph has no edges (Python's modularity() then
/// fails and the key is dropped).
///
/// Parity: member order inside a community is hash-dependent in Python and is not reproduced. Set
/// iteration over neighbours (also hash-dependent) is replaced by index order; the driver checks
/// that this does not change the result.
pub fn greedy_partition(g: &Graph) -> Option<Vec<Vec<usize>>> {
    let n = g.len();
    // undirected view, adjacency in networkx insertion order (DiGraph.to_undirected)
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for u in 0..n {
        for &v in &g.succ[u] {
            if !adj[u].contains(&v) {
                adj[u].push(v);
            }
            if !adj[v].contains(&u) {
                adj[v].push(u);
            }
        }
    }
    // G.edges(): each undirected edge once, as (n, nbr) for the first endpoint in node order
    let mut m = 0_usize;
    let mut dq_dict: Vec<IndexMap<usize, f64>> = vec![IndexMap::new(); n];
    let mut seen = vec![false; n];
    for u in 0..n {
        for &v in &adj[u] {
            if !seen[v] {
                m += 1;
                if u != v {
                    *dq_dict[u].entry(v).or_insert(0.0) += 1.0;
                    *dq_dict[v].entry(u).or_insert(0.0) += 1.0;
                }
            }
        }
        seen[u] = true;
    }
    if m == 0 {
        return None;
    }
    let deg: Vec<f64> = (0..n).map(|u| (adj[u].len() + usize::from(adj[u].contains(&u))) as f64).collect();
    let q0 = 1.0 / m as f64;
    let mut a: Vec<f64> = deg.iter().map(|d| d * q0 * 0.5).collect();
    for u in 0..n {
        let keys: Vec<usize> = dq_dict[u].keys().cloned().collect();
        for v in keys {
            let wt = dq_dict[u][&v];
            dq_dict[u].insert(v, q0 * wt - (a[u] * a[v] + a[u] * a[v]));
        }
    }
    // rank of node names (networkx compares (u, v) tuples of strings)
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&x, &y| g.nodes[x].cmp(&g.nodes[y]));
    let mut rk = vec![0_usize; n];
    for (r, &i) in order.iter().enumerate() {
        rk[i] = r;
    }

    let mut dq_heap: Vec<MappedQueue> = (0..n)
        .map(|u| {
            let items: Vec<HeapEl> = dq_dict[u].iter().map(|(&v, &dq)| HeapEl { pri: -dq, el: (u, v) }).collect();
            MappedQueue::new(items, &rk)
        })
        .collect();
    let mut h = MappedQueue::new((0..n).filter(|&u| dq_heap[u].len() > 0).map(|u| dq_heap[u].heap[0]).collect(), &rk);
    let mut alive = vec![true; n];
    let mut members: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut n_alive = n;

    loop {
        if n_alive <= 1 || h.len() <= 1 {
            break;
        }
        let top = h.pop(&rk);
        let dq = -top.pri;
        let (u, v) = top.el;
        if dq < 0.0 {
            break;
        }
        // generator body after `yield dq`
        dq_heap[u].pop(&rk);
        if dq_heap[u].len() > 0 {
            let t = dq_heap[u].heap[0];
            h.push(t.el, t.pri, &rk);
        }
        if dq_heap[v].len() > 0 && dq_heap[v].heap[0].el == (v, u) {
            h.remove((v, u), &rk);
            dq_heap[v].remove((v, u), &rk);
            if dq_heap[v].len() > 0 {
                let t = dq_heap[v].heap[0];
                h.push(t.el, t.pri, &rk);
            }
        } else {
            dq_heap[v].remove((v, u), &rk);
        }
        let moved = std::mem::take(&mut members[u]);
        members[v].extend(moved);
        alive[u] = false;
        n_alive -= 1;

        let u_nbrs: HashSet<usize> = dq_dict[u].keys().cloned().collect();
        let v_nbrs: HashSet<usize> = dq_dict[v].keys().cloned().collect();
        let mut all_nbrs: Vec<usize> = u_nbrs.union(&v_nbrs).cloned().filter(|&w| w != u && w != v).collect();
        all_nbrs.sort_unstable();
        for &w in &all_nbrs {
            let dq_vw = if u_nbrs.contains(&w) && v_nbrs.contains(&w) {
                dq_dict[v][&w] + dq_dict[u][&w]
            } else if v_nbrs.contains(&w) {
                dq_dict[v][&w] - (a[u] * a[w] + a[w] * a[u])
            } else {
                dq_dict[u][&w] - (a[v] * a[w] + a[w] * a[v])
            };
            for (row, col) in [(v, w), (w, v)] {
                dq_dict[row].insert(col, dq_vw);
                let d_oldmax = if dq_heap[row].len() > 0 { Some(dq_heap[row].heap[0]) } else { None };
                let d = (row, col);
                let d_negdq = -dq_vw;
                if v_nbrs.contains(&w) {
                    dq_heap[row].update(d, HeapEl { pri: d_negdq, el: d }, &rk);
                } else {
                    dq_heap[row].push(d, d_negdq, &rk);
                }
                match d_oldmax {
                    None => {
                        h.push(d, d_negdq, &rk);
                    }
                    Some(old) => {
                        let row_max = dq_heap[row].heap[0];
                        if old.el != row_max.el || old.pri != row_max.pri {
                            h.update(old.el, row_max, &rk);
                        }
                    }
                }
            }
        }
        let u_keys: Vec<usize> = dq_dict[u].keys().cloned().collect();
        for w in u_keys {
            dq_dict[w].shift_remove(&u);
            if w != v {
                for (row, col) in [(w, u), (u, w)] {
                    if dq_heap[row].len() > 0 && dq_heap[row].heap[0].el == (row, col) {
                        dq_heap[row].remove((row, col), &rk);
                        h.remove((row, col), &rk);
                        if dq_heap[row].len() > 0 {
                            let t = dq_heap[row].heap[0];
                            h.push(t.el, t.pri, &rk);
                        }
                    } else {
                        dq_heap[row].remove((row, col), &rk);
                    }
                }
            }
        }
        dq_dict[u].clear();
        dq_heap[u] = MappedQueue::new(Vec::new(), &rk);
        a[v] += a[u];
        a[u] = 0.0;
    }

    let mut out: Vec<Vec<usize>> = (0..n)
        .filter(|&c| alive[c])
        .map(|c| {
            let mut v = members[c].clone();
            v.sort_unstable();
            v
        })
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.len()));
    Some(out)
}

/// The `communities` block: `communities` (sorted by size, descending), `total_communities`,
/// `modularity` (networkx `modularity` with resolution 1).
pub fn communities(g: &Graph) -> Option<Value> {
    let parts = greedy_partition(g)?;
    let mut und: HashSet<(usize, usize)> = HashSet::new();
    for (u, outs) in g.succ.iter().enumerate() {
        for &v in outs {
            und.insert((u.min(v), u.max(v)));
        }
    }
    let m = und.len() as f64;
    let mut deg = vec![0_usize; g.len()];
    for &(x, y) in &und {
        if x == y {
            deg[x] += 2;
        } else {
            deg[x] += 1;
            deg[y] += 1;
        }
    }
    let mut modularity = 0.0_f64;
    let mut list = Vec::new();
    for (idx, part) in parts.iter().enumerate() {
        let set: HashSet<usize> = part.iter().cloned().collect();
        let inner = und.iter().filter(|(x, y)| set.contains(x) && set.contains(y)).count() as f64;
        let dsum: usize = part.iter().map(|&u| deg[u]).sum();
        modularity += inner / m - (dsum as f64 / (2.0 * m)).powi(2);
        list.push(json!({
            "id": idx,
            "size": part.len(),
            "members": part.iter().map(|&u| g.nodes[u].clone()).collect::<Vec<String>>(),
        }));
    }
    Some(json!({
        "communities": list,
        "total_communities": parts.len(),
        "modularity": modularity,
    }))
}

/// `nx.write_gexf(G)` (networkx 3.6, GEXF 1.2draft, pretty printed). Node attributes are the last page
/// values for each node: `title` (string) and `status_code` (long). Python's networkx cannot write a None
/// value, so a page with no title makes its `write_gexf` raise `TypeError` after the JSON is saved: a Python
/// bug. The port writes an empty title for such a page instead, so the export completes (see DECISIONS).
pub fn gexf(g: &Graph, pages: &[PageContent], today: &str) -> Result<String> {
    let mut attrs: HashMap<&str, (Option<String>, i64)> = HashMap::new();
    for p in pages {
        let v = p.to_value();
        attrs.insert(p.url(), (v["title"].as_str().map(str::to_string), v["status_code"].as_i64().unwrap_or(0)));
    }
    let mut x = String::new();
    x.push_str("<?xml version='1.0' encoding='utf-8'?>\n");
    x.push_str("<gexf xmlns=\"http://www.gexf.net/1.2draft\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://www.gexf.net/1.2draft http://www.gexf.net/1.2draft/gexf.xsd\" version=\"1.2\">\n");
    x.push_str(&format!("  <meta lastmodifieddate=\"{today}\">\n"));
    x.push_str(&format!("    <creator>NetworkX {NETWORKX_VERSION}</creator>\n"));
    x.push_str("  </meta>\n");
    x.push_str("  <graph defaultedgetype=\"directed\" mode=\"static\" name=\"\">\n");
    x.push_str("    <attributes mode=\"static\" class=\"node\">\n");
    x.push_str("      <attribute id=\"0\" title=\"title\" type=\"string\" />\n");
    x.push_str("      <attribute id=\"1\" title=\"status_code\" type=\"long\" />\n");
    x.push_str("    </attributes>\n");
    x.push_str("    <nodes>\n");
    for (i, name) in g.nodes.iter().enumerate() {
        let id = attr_escape(name);
        match attrs.get(name.as_str()) {
            Some((title, status)) => {
                x.push_str(&format!("      <node id=\"{id}\" label=\"{id}\">\n        <attvalues>\n"));
                x.push_str(&format!(
                    "          <attvalue for=\"0\" value=\"{}\" />\n",
                    attr_escape(title.as_deref().unwrap_or(""))
                ));
                x.push_str(&format!("          <attvalue for=\"1\" value=\"{status}\" />\n"));
                x.push_str("        </attvalues>\n      </node>\n");
            }
            None => x.push_str(&format!("      <node id=\"{id}\" label=\"{id}\" />\n")),
        }
        let _ = i;
    }
    x.push_str("    </nodes>\n");
    let mut edges = Vec::new();
    for (u, outs) in g.succ.iter().enumerate() {
        for &v in outs {
            edges.push((u, v));
        }
    }
    if edges.is_empty() {
        x.push_str("    <edges />\n");
    } else {
        x.push_str("    <edges>\n");
        for (k, (u, v)) in edges.iter().enumerate() {
            x.push_str(&format!(
                "      <edge source=\"{}\" target=\"{}\" id=\"{k}\" />\n",
                attr_escape(&g.nodes[*u]),
                attr_escape(&g.nodes[*v])
            ));
        }
        x.push_str("    </edges>\n");
    }
    x.push_str("  </graph>\n</gexf>\n");
    Ok(x)
}

/// networkx version written into GEXF `creator` (the version the parity oracle ran with).
const NETWORKX_VERSION: &str = "3.6.1";

/// ElementTree attribute escaping (`&`, `<`, `>`, `"`, and CR, LF, TAB as character references).
fn attr_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#09;"),
            _ => out.push(c),
        }
    }
    out
}

/// Full `LinkGraphAnalyzer.analyze` output step: writes `link_graph_analysis.json`, then `graph.gexf`.
pub fn run(pages: &[PageContent], out_dir: &Path) -> Result<Value> {
    let g = build_graph(pages)?;
    let analysis = analyze(pages)?;
    save(&analysis, out_dir)?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    std::fs::write(out_dir.join("graph.gexf"), gexf(&g, pages, &today)?)?;
    Ok(analysis)
}

/// Writes `link_graph_analysis.json` (indent 2, like the Python `json.dump(..., indent=2)`).
pub fn save(analysis: &Value, out_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(out_dir.join("link_graph_analysis.json"), serde_json::to_string_pretty(analysis)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gexf_with_a_null_title_is_written_not_refused() {
        // Regression: a page with no title used to make the GEXF export fail (Python's networkx cannot
        // write None). The port writes an empty title for it.
        let pages: Vec<PageContent> = vec![
            PageContent::from_value(json!({
                "url": "https://example.edu/a", "final_url": "https://example.edu/a",
                "status_code": 200, "response_time_ms": 1, "redirect_chain": [],
                "title": null, "internal_links": ["https://example.edu/b"]
            }))
            .unwrap(),
            PageContent::from_value(json!({
                "url": "https://example.edu/b", "final_url": "https://example.edu/b",
                "status_code": 200, "response_time_ms": 1, "redirect_chain": [],
                "title": "Bee"
            }))
            .unwrap(),
        ];
        let g = build_graph(&pages).unwrap();
        let xml = gexf(&g, &pages, "2026-01-01").expect("a null title must not fail the export");
        assert!(xml.contains("<attvalue for=\"0\" value=\"\" />"), "null title is an empty attribute");
        assert!(xml.contains("value=\"Bee\""));
    }
}

#[cfg(test)]
mod community_tie_tests {
    use super::*;
    use serde_json::json;

    fn page(url: &str, links: &[&str]) -> PageContent {
        PageContent::from_value(json!({
            "url": url, "final_url": url, "status_code": 200, "response_time_ms": 1, "redirect_chain": [],
            "title": "t", "internal_links": links
        }))
        .unwrap()
    }

    #[test]
    fn mapped_queue_new_keeps_heap_order_for_unsorted_items() {
        // Regression (random-30-4): building the queue sifted to the root and broke heap order, so a later
        // remove() on a non-top entry moved the top and the merge panicked on a missing entry.
        let rk: Vec<usize> = (0..40).collect();
        let items: Vec<HeapEl> =
            (0..40).map(|i| HeapEl { pri: ((i * 7919) % 23) as f64 - 11.0, el: (i, (i * 31) % 40) }).collect();
        let q = MappedQueue::new(items.clone(), &rk);
        assert_eq!(q.len(), items.len());
        for i in 1..q.heap.len() {
            let parent = (i - 1) >> 1;
            assert!(!MappedQueue::lt(&q.heap[i], &q.heap[parent], &rk), "child {i} below parent {parent}");
        }
        for (k, h) in q.heap.iter().enumerate() {
            assert_eq!(q.pos[&h.el], k);
        }
    }

    #[test]
    fn equal_gains_pick_the_lowest_id_pair_and_the_result_is_stable() {
        // Two identical, disconnected edges: both first merges have equal gain. The lowest-id pair (a,b)
        // must be chosen, and the partition must come out the same on every run.
        let pages = vec![
            page("https://x.edu/a", &["https://x.edu/b"]),
            page("https://x.edu/b", &[]),
            page("https://x.edu/c", &["https://x.edu/d"]),
            page("https://x.edu/d", &[]),
        ];
        let g = build_graph(&pages).unwrap();
        let first = greedy_partition(&g).expect("graph has edges");
        for _ in 0..5 {
            assert_eq!(greedy_partition(&g).unwrap(), first, "tie-break must be deterministic");
        }
        let mut sets: Vec<Vec<usize>> = first
            .iter()
            .map(|part| {
                let mut p = part.clone();
                p.sort();
                p
            })
            .collect();
        sets.sort();
        assert_eq!(sets, vec![vec![0, 1], vec![2, 3]]);
    }
}
