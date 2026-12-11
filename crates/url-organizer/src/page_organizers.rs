//! Ports of the page-level organizers `method_22_by_http_status`, `method_23_by_schema_org_type`
//! and `method_24_by_page_authority` (they consume `PageContent`, not URL records).
//! Method 25 (semantic similarity) is in `semantic_cluster.rs`: stub embedder + sklearn-style KMeans.
use crate::page::{self, PageContent};
use crate::pyjson::dumps_indent;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

pub struct PageMethod {
    pub id: &'static str,
    pub description: &'static str,
    run: fn(&[PageContent], &Path) -> Result<Value>,
}

pub const PAGE_METHODS: &[PageMethod] = &[
    PageMethod { id: "method_22_by_http_status", description: "Organize by HTTP Status Code", run: m22 },
    PageMethod { id: "method_23_by_schema_org_type", description: "Organize by Schema.org Type", run: m23 },
    PageMethod { id: "method_24_by_page_authority", description: "Organize by Page Authority (PageRank)", run: m24 },
    PageMethod {
        id: "method_25_by_semantic_similarity",
        description: "Organize by Semantic Similarity (stub embedder)",
        run: m25,
    },
];

fn m25(pages: &[PageContent], out: &Path) -> Result<Value> {
    crate::semantic_cluster::method_25(pages, out)
}

impl PageMethod {
    /// Mirrors the Python flow: create the output dir (`__init__`), load pages, organize, save.
    pub fn run(&self, pages_file: &Path, out: &Path) -> Result<Value> {
        fs::create_dir_all(out)?;
        let pages = page::load(pages_file)?;
        (self.run)(&pages, out)
    }
}

/// Groups as (key -> page indices), in first-seen key order like Python's `defaultdict` + `dict()`.
type Groups = IndexMap<String, Vec<usize>>;

fn push(g: &mut Groups, k: String, i: usize) {
    g.entry(k).or_default().push(i);
}

fn write_list(path: &Path, pages: &[PageContent], idx: &[usize]) -> Result<()> {
    let items: Vec<Value> = idx.iter().map(|&i| pages[i].to_value()).collect();
    fs::write(path, dumps_indent(&Value::Array(items), 2))?;
    Ok(())
}

fn write_summary(out: &Path, summary: &Value) -> Result<()> {
    fs::write(out.join("summary.json"), dumps_indent(summary, 2))?;
    Ok(())
}

fn counts(g: &Groups) -> Value {
    Value::Object(g.iter().map(|(k, v)| (k.clone(), json!(v.len()))).collect())
}

/// Python `x / total * 100` when `total > 0`, otherwise the int `0`.
fn rate(part: usize, total: usize) -> Value {
    if total > 0 { json!((part as f64 / total as f64) * 100.0) } else { json!(0) }
}

// ---------------------------------------------------------------- method 22

fn categorize_status(code: i64) -> String {
    match code {
        200..=299 => format!("2xx_success_{code}"),
        300..=399 => format!("3xx_redirect_{code}"),
        400..=499 => format!("4xx_client_error_{code}"),
        500..=599 => format!("5xx_server_error_{code}"),
        _ => format!("other_{code}"),
    }
}

fn m22(pages: &[PageContent], out: &Path) -> Result<Value> {
    let mut g = Groups::new();
    for (i, p) in pages.iter().enumerate() {
        push(&mut g, categorize_status(p.status_code()?), i);
    }
    let total: usize = g.values().map(Vec::len).sum();
    let sum_prefix =
        |prefix: &str| -> usize { g.iter().filter(|(k, _)| k.starts_with(prefix)).map(|(_, v)| v.len()).sum() };
    let (success, redirects) = (sum_prefix("2xx"), sum_prefix("3xx"));
    let (client, server) = (sum_prefix("4xx"), sum_prefix("5xx"));
    let summary = json!({
        "method": "by_http_status",
        "total_status_codes": g.len(),
        "status_distribution": counts(&g),
        "health_metrics": {
            "success_rate": rate(success, total),
            "redirect_rate": rate(redirects, total),
            "error_rate": rate(client + server, total),
            "link_rot": client,
        },
    });
    write_summary(out, &summary)?;
    for (k, idx) in &g {
        write_list(&out.join(format!("{k}.json")), pages, idx)?;
    }
    Ok(summary)
}

// ---------------------------------------------------------------- method 23

fn m23(pages: &[PageContent], out: &Path) -> Result<Value> {
    let mut g = Groups::new();
    for (i, p) in pages.iter().enumerate() {
        let types = p.str_list("schema_org_types")?;
        if types.is_empty() {
            push(&mut g, "<no_structured_data>".into(), i);
        } else {
            // A type listed twice on one page is appended twice, as in Python.
            for t in types {
                push(&mut g, t, i);
            }
        }
    }
    let summary = json!({
        "method": "by_schema_org_type",
        "total_types": g.len(),
        "schema_org_types": counts(&g),
    });
    write_summary(out, &summary)?;
    for (k, idx) in &g {
        let name = k.replace('/', "_").replace(['<', '>'], "");
        write_list(&out.join(format!("{name}.json")), pages, idx)?;
    }
    Ok(summary)
}

// ---------------------------------------------------------------- method 24

const ALPHA: f64 = 0.85;
const MAX_ITER: usize = 100;
const TOL: f64 = 1.0e-6;

/// numpy's pairwise summation (`ndarray.sum()` for contiguous float64).
fn np_sum(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut res = 0.0;
        for x in a {
            res += x;
        }
        res
    } else if n <= 128 {
        let mut r = [0.0f64; 8];
        r.copy_from_slice(&a[..8]);
        let lim = n - n % 8;
        let mut i = 8;
        while i < lim {
            for (k, slot) in r.iter_mut().enumerate() {
                *slot += a[i + k];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for x in &a[lim..] {
            res += x;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        np_sum(&a[..n2]) + np_sum(&a[n2..])
    }
}

/// networkx 3.x `pagerank` (scipy path): power iteration on the row-normalised adjacency with
/// uniform personalization and uniform dangling weights. Returns scores in node order.
/// `out` holds each node's unique out-neighbours (self-loops included).
fn pagerank(out: &[Vec<usize>]) -> Result<Vec<f64>> {
    let n = out.len();
    if n == 0 {
        return Ok(vec![]);
    }
    let nf = n as f64;
    // A = diag(1/outdeg) @ adjacency; dangling rows (outdeg 0) stay zero.
    let deg: Vec<f64> = out.iter().map(|v| v.len() as f64).collect();
    let dangling: Vec<usize> = (0..n).filter(|&i| deg[i] == 0.0).collect();
    let w: Vec<f64> = deg.iter().map(|&d| if d != 0.0 { 1.0 / d } else { 0.0 }).collect();
    let p = 1.0 / nf;
    let mut x = vec![1.0 / nf; n];
    for _ in 0..MAX_ITER {
        let xlast = x.clone();
        // x @ A: column j accumulates contributions from rows i in ascending order.
        let mut y = vec![0.0f64; n];
        for (i, nbrs) in out.iter().enumerate() {
            for &j in nbrs {
                y[j] += xlast[i] * w[i];
            }
        }
        let mut dsum = 0.0f64; // builtin sum() over x[is_dangling]: sequential
        for &i in &dangling {
            dsum += xlast[i];
        }
        for j in 0..n {
            x[j] = ALPHA * (y[j] + dsum * p) + (1.0 - ALPHA) * p;
        }
        let diffs: Vec<f64> = x.iter().zip(&xlast).map(|(a, b)| (a - b).abs()).collect();
        let err = np_sum(&diffs);
        if err < nf * TOL {
            return Ok(x);
        }
    }
    bail!("PowerIterationFailedConvergence({MAX_ITER})")
}

fn m24(pages: &[PageContent], out: &Path) -> Result<Value> {
    // Graph: nodes in first-seen URL order; page_map keeps the last page per URL.
    let mut node_of: IndexMap<String, usize> = IndexMap::new();
    let mut page_map: HashMap<String, usize> = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        let u = p.url().to_string();
        let next = node_of.len();
        node_of.entry(u.clone()).or_insert(next);
        page_map.insert(u, i);
    }
    // DiGraph edges: unique (src, dst) pairs, self-loops kept.
    let mut out_edges: Vec<Vec<usize>> = vec![Vec::new(); node_of.len()];
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for p in pages {
        let src = node_of[p.url()];
        for link in p.str_list("internal_links")? {
            let Some(&dst) = node_of.get(&link) else { continue };
            if seen.insert((src, dst)) {
                out_edges[src].push(dst);
            }
        }
    }
    let scores = pagerank(&out_edges)?;

    let mut g: IndexMap<&str, Vec<usize>> = IndexMap::new();
    for level in ["very_high", "high", "medium", "low"] {
        g.insert(level, Vec::new());
    }
    if !scores.is_empty() {
        let mut sorted = scores.clone();
        sorted.sort_by(|a, b| b.total_cmp(a));
        let len = sorted.len();
        let at = |frac: f64| sorted[(len as f64 * frac) as usize];
        let t_very_high = if len > 10 { at(0.10) } else { 0.0 };
        let t_high = if len > 4 { at(0.25) } else { 0.0 };
        let t_medium = if len > 2 { at(0.50) } else { 0.0 };
        for (url, &idx) in &node_of {
            let score = scores[idx];
            let Some(&page) = page_map.get(url) else { continue };
            let level = if score >= t_very_high {
                "very_high"
            } else if score >= t_high {
                "high"
            } else if score >= t_medium {
                "medium"
            } else {
                "low"
            };
            g.get_mut(level).expect("level exists").push(page);
        }
    }
    let summary = json!({
        "method": "by_page_authority",
        "authority_distribution": Value::Object(g.iter().map(|(k, v)| (k.to_string(), json!(v.len()))).collect()),
    });
    write_summary(out, &summary)?;
    for (level, idx) in &g {
        write_list(&out.join(format!("{level}.json")), pages, idx)?;
    }
    Ok(summary)
}
