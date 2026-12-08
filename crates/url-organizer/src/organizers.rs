//! The 21 organization methods (`src/organizers/method_01..21`).
use crate::parser::UrlParser;
use crate::pyjson::{dumps, dumps_indent};
use crate::records::{Record, py_strip};
use anyhow::{Result, bail};
use chrono::{Local, TimeZone};
use indexmap::IndexMap;
use md5::{Digest, Md5};
use serde_json::{Value, json};
use std::{fs, path::Path};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

pub struct Ctx {
    pub config: std::path::PathBuf,
}

pub struct Method {
    pub id: &'static str,
    pub description: &'static str,
    run: fn(&Ctx, &[Record], &Path) -> Result<Value>,
}

type Groups = IndexMap<String, Vec<usize>>;

fn add(g: &mut Groups, k: String, i: usize) {
    g.entry(k).or_default().push(i);
}

fn write_jsonl(path: &Path, recs: &[Record], idx: &[usize]) -> Result<()> {
    let mut s = String::new();
    for &i in idx {
        s.push_str(&dumps(&recs[i].to_value()));
        s.push('\n');
    }
    fs::write(path, s)?;
    Ok(())
}

fn write_json(path: &Path, v: &Value) -> Result<()> {
    fs::write(path, dumps_indent(v, 2))?;
    Ok(())
}

fn counts(g: &Groups) -> Value {
    Value::Object(g.iter().map(|(k, v)| (k.clone(), json!(v.len()))).collect())
}

/// Common shape: summary {method, total_<x>, <x>: {key: count}} then one jsonl per key.
fn save_groups(
    out: &Path,
    recs: &[Record],
    g: &Groups,
    summary: Value,
    fname: impl Fn(&str) -> String,
) -> Result<Value> {
    write_json(&out.join("summary.json"), &summary)?;
    for (k, idx) in g {
        write_jsonl(&out.join(fname(k)), recs, idx)?;
    }
    Ok(summary)
}

fn strip_ab(s: &str) -> String {
    s.replace(['<', '>'], "")
}

fn simple(
    out: &Path,
    recs: &[Record],
    g: Groups,
    method: &str,
    total_key: &str,
    dist_key: &str,
    fname: impl Fn(&str) -> String,
) -> Result<Value> {
    let summary = json!({"method": method, total_key: g.len(), dist_key: counts(&g)});
    save_groups(out, recs, &g, summary, fname)
}

fn g01(r: &[Record]) -> Result<Groups> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        add(&mut g, p.parse(&x.url)?.hostname, i);
    }
    Ok(g)
}

fn m01(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    simple(o, r, g01(r)?, "by_domain", "total_domains", "domains", |k| format!("{}.jsonl", k.replace([':', '/'], "_")))
}

/// Depth groups keyed by the integer depth (labels are `str(depth)` in the DB runner).
fn g02(r: &[Record]) -> IndexMap<i64, Vec<usize>> {
    let mut g: IndexMap<i64, Vec<usize>> = IndexMap::new();
    for (i, x) in r.iter().enumerate() {
        g.entry(x.depth).or_default().push(i);
    }
    g
}

fn m02(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let g = g02(r);
    let (Some(min), Some(max)) = (g.keys().min().copied(), g.keys().max().copied()) else {
        bail!("min() arg is an empty sequence");
    };
    let mut sorted: Vec<_> = g.iter().collect();
    sorted.sort_by_key(|(d, _)| **d);
    let dist: serde_json::Map<String, Value> =
        sorted.iter().map(|(d, v)| (format!("depth_{d}"), json!(v.len()))).collect();
    let summary = json!({"method": "by_depth", "total_depth_levels": g.len(), "min_depth": min,
        "max_depth": max, "depth_distribution": dist});
    write_json(&o.join("summary.json"), &summary)?;
    for (d, idx) in &g {
        write_jsonl(&o.join(format!("depth_{d}.jsonl")), r, idx)?;
    }
    Ok(summary)
}

fn g03(r: &[Record]) -> Result<Groups> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let (sub, dom, tld) = p.get_domain_parts(&x.url)?;
        let key = if !sub.is_empty() {
            sub
        } else if tld.is_empty() && dom.parse::<std::net::Ipv4Addr>().is_ok() {
            format!("<root>.{dom}")
        } else {
            format!("<root>.{dom}.{tld}")
        };
        add(&mut g, key, i);
    }
    Ok(g)
}

fn m03(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    simple(o, r, g03(r)?, "by_subdomain", "total_subdomains", "subdomains", |k| {
        format!("{}.jsonl", k.replace('.', "_").replace(['<', '>'], ""))
    })
}

/// Windows device names: a file called `con.jsonl` is a device, not a file.
const DOS_DEVICES: &[&str] = &["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];

/// Path segments come from URLs, which may contain control characters and characters Windows forbids in file
/// names (a NUL in a path made method 4 fail when saving). Those become `_`, as `/` and `.` already do.
fn safe_filename(name: &str) -> String {
    let max = 200;
    let mut safe: String = name
        .chars()
        .filter(|c| !matches!(c, '<' | '>'))
        .map(|c| if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '|' | '.') { '_' } else { c })
        .collect();
    if DOS_DEVICES.contains(&safe.to_ascii_lowercase().as_str()) {
        safe.insert(0, '_');
    }
    if safe.chars().count() <= max {
        return format!("{safe}.jsonl");
    }
    let h = Md5::digest(name.as_bytes());
    let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
    let trunc: String = safe.chars().take(max - 9).collect();
    format!("{trunc}_{}.jsonl", &hex[..8])
}

fn m04(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let c = p.extract_components(&x.url)?;
        add(&mut g, c.path_segments.first().cloned().unwrap_or_else(|| "<root>".into()), i);
    }
    simple(o, r, g, "by_path_structure", "total_paths", "paths", safe_filename)
}

fn m05(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let c = p.extract_components(&x.url)?;
        let sig = if c.query_params.is_empty() {
            "<no_params>".to_string()
        } else {
            let mut k: Vec<&String> = c.query_params.keys().collect();
            k.sort();
            k.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(",")
        };
        add(&mut g, sig, i);
    }
    simple(o, r, g, "by_query_params", "total_signatures", "signatures", |k| {
        format!("{}.jsonl", k.replace(',', "_").replace(['<', '>'], ""))
    })
}

fn m06(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let k = match &x.parent_url {
            Some(u) => p.parse(u)?.hostname,
            None => "<no_parent>".into(),
        };
        add(&mut g, k, i);
    }
    simple(o, r, g, "by_parent_domain", "total_parent_domains", "parent_domains", |k| {
        format!("{}.jsonl", k.replace([':', '/'], "_").replace(['<', '>'], ""))
    })
}

fn g07(r: &[Record]) -> Result<Groups> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let (_, _, tld) = p.get_domain_parts(&x.url)?;
        add(&mut g, if tld.is_empty() { "<no_tld>".into() } else { tld }, i);
    }
    Ok(g)
}

fn m07(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    simple(o, r, g07(r)?, "by_tld", "total_tlds", "tlds", |k| format!("{}.jsonl", strip_ab(k)))
}

fn g08(r: &[Record]) -> Result<Groups> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let s = p.parse(&x.url)?.scheme;
        add(&mut g, if s.is_empty() { "<no_protocol>".into() } else { s }, i);
    }
    Ok(g)
}

fn m08(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    simple(o, r, g08(r)?, "by_protocol", "total_protocols", "protocols", |k| format!("{}.jsonl", strip_ab(k)))
}

fn m09(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let u = p.parse(&x.url)?;
        let k = match u.port {
            Some(n) if n != 0 => n.to_string(),
            _ => match u.scheme.as_str() {
                "http" => "80_default".into(),
                "https" => "443_default".into(),
                _ => "<no_port>".into(),
            },
        };
        add(&mut g, k, i);
    }
    simple(o, r, g, "by_port", "total_ports", "ports", |k| format!("port_{k}.jsonl"))
}

fn m10(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let p = UrlParser::default();
    let mut g: IndexMap<usize, Vec<usize>> = IndexMap::new();
    for (i, x) in r.iter().enumerate() {
        g.entry(p.extract_components(&x.url)?.path_depth).or_default().push(i);
    }
    let mut sorted: Vec<_> = g.iter().collect();
    sorted.sort_by_key(|(d, _)| **d);
    let dist: serde_json::Map<String, Value> =
        sorted.iter().map(|(d, v)| (format!("path_depth_{d}"), json!(v.len()))).collect();
    let summary = json!({"method": "by_path_depth", "total_depth_levels": g.len(),
        "min_path_depth": g.keys().min().copied().unwrap_or(0),
        "max_path_depth": g.keys().max().copied().unwrap_or(0), "path_depth_distribution": dist});
    write_json(&o.join("summary.json"), &summary)?;
    for (d, idx) in &g {
        write_jsonl(&o.join(format!("path_depth_{d}.jsonl")), r, idx)?;
    }
    Ok(summary)
}

/// Python `str.isalnum()`: letters (L*) or numbers (N*).
pub fn py_isalnum(c: char) -> bool {
    matches!(c.general_category_group(), GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number)
}

fn g11(r: &[Record]) -> Result<Groups> {
    let p = UrlParser::default();
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let path = p.parse(&x.url)?.path;
        let path = path.split('?').next().unwrap().split('#').next().unwrap();
        let mut ext = "<no_extension>".to_string();
        if let Some((_, e)) = path.rsplit_once('.')
            && e.chars().count() <= 6
            && !e.is_empty()
            && e.chars().all(py_isalnum)
        {
            ext = e.to_string();
        }
        add(&mut g, ext, i);
    }
    Ok(g)
}

fn m11(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    simple(o, r, g11(r)?, "by_file_extension", "total_extensions", "extensions", |k| format!("{}.jsonl", strip_ab(k)))
}

fn m12(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let k = match &x.fields["content_type"] {
            Value::Null => "<not_crawled>".to_string(),
            Value::String(s) if s.is_empty() => "<not_crawled>".to_string(),
            Value::String(s) => {
                if s.contains(';') {
                    py_strip(s.split(';').next().unwrap()).to_string()
                } else {
                    s.clone()
                }
            }
            _ => bail!("content_type must be a string"),
        };
        add(&mut g, k, i);
    }
    simple(o, r, g, "by_content_type", "total_content_types", "content_types", |k| {
        format!("{}.jsonl", k.replace('/', "_").replace(['<', '>'], ""))
    })
}

fn m13(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let mut url_map: IndexMap<&str, &Record> = IndexMap::new();
    for x in r {
        url_map.insert(&x.url, x);
    }
    let mut children: IndexMap<&str, Vec<&str>> = IndexMap::new();
    let mut roots: Vec<&str> = Vec::new();
    for x in r {
        match &x.parent_url {
            Some(p) if url_map.contains_key(p.as_str()) => children.entry(p).or_default().push(&x.url),
            _ => roots.push(&x.url),
        }
    }
    fn node(u: &str, um: &IndexMap<&str, &Record>, ch: &IndexMap<&str, Vec<&str>>) -> (Value, usize) {
        let rec = um[u];
        let mut kids = Vec::new();
        let mut depth_below = 0;
        for c in ch.get(u).map(|v| v.as_slice()).unwrap_or(&[]) {
            let (v, d) = node(c, um, ch);
            kids.push(v);
            depth_below = depth_below.max(d);
        }
        let has_kids = !kids.is_empty();
        (
            json!({"url": u, "depth": rec.fields["depth"], "crawled": rec.is_crawled(), "children": kids}),
            if has_kids { depth_below + 1 } else { 0 },
        )
    }
    let mut nodes = Vec::new();
    let mut tree_depth = if roots.is_empty() { 0 } else { 1 };
    for u in &roots {
        let (v, d) = node(u, &url_map, &children);
        nodes.push(v);
        tree_depth = tree_depth.max(d + 1);
    }
    let tree = json!({"roots": nodes, "total_urls": r.len(), "total_roots": roots.len()});
    write_json(&o.join("tree.json"), &tree)?;
    let summary = json!({"method": "hierarchical_tree", "total_urls": r.len(),
        "total_roots": roots.len(), "tree_depth": tree_depth});
    write_json(&o.join("summary.json"), &summary)?;
    Ok(summary)
}

fn m14(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let ts = match &x.fields["discovered_at"] {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            Value::Number(n) => n.as_f64().filter(|f| *f != 0.0),
            _ => bail!("discovered_at must be numeric"),
        };
        let k = match ts {
            Some(t) => {
                let dt = Local
                    .timestamp_opt(t.floor() as i64, 0)
                    .single()
                    .ok_or_else(|| anyhow::anyhow!("timestamp out of range"))?;
                dt.format("%Y-%m-%d_%H:00").to_string()
            }
            None => "<no_discovery_time>".into(),
        };
        add(&mut g, k, i);
    }
    simple(o, r, g, "by_discovery_time", "total_time_buckets", "time_buckets", |k| {
        format!("{}.jsonl", k.replace(['<', '>'], "").replace(':', "_"))
    })
}

fn m15(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let (mut c, mut n) = (vec![], vec![]);
    for (i, x) in r.iter().enumerate() {
        if x.is_crawled() { c.push(i) } else { n.push(i) }
    }
    let total = c.len() + n.len();
    let pct = if total > 0 { json!(c.len() as f64 / total as f64 * 100.0) } else { json!(0) };
    let summary = json!({"method": "by_crawl_status", "crawled": c.len(), "not_crawled": n.len(),
        "total": total, "crawl_percentage": pct});
    write_json(&o.join("summary.json"), &summary)?;
    write_jsonl(&o.join("crawled.jsonl"), r, &c)?;
    write_jsonl(&o.join("not_crawled.jsonl"), r, &n)?;
    Ok(summary)
}

fn m16(c: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let p = UrlParser::new(&crate::config::tracker_params(&c.config)?);
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        add(&mut g, p.get_canonical_url(&x.url)?, i);
    }
    let unique: Vec<(&String, &Vec<usize>)> = g.iter().filter(|(_, v)| v.len() == 1).collect();
    let dups: Vec<(&String, &Vec<usize>)> = g.iter().filter(|(_, v)| v.len() > 1).collect();
    let summary = json!({"method": "canonical_deduplication",
        "total_original_urls": g.values().map(|v| v.len()).sum::<usize>(),
        "total_canonical_urls": g.len(), "unique_urls": unique.len(), "duplicate_groups": dups.len(),
        "total_duplicates": dups.iter().map(|(_, v)| v.len()).sum::<usize>(),
        "deduplication_savings": dups.iter().map(|(_, v)| v.len() - 1).sum::<usize>()});
    write_json(&o.join("summary.json"), &summary)?;
    let uidx: Vec<usize> = unique.iter().flat_map(|(_, v)| v.iter().copied()).collect();
    write_jsonl(&o.join("unique.jsonl"), r, &uidx)?;
    let details: Vec<Value> = dups
        .iter()
        .map(|(k, v)| {
            json!({"canonical_url": k, "count": v.len(),
                "original_urls": v.iter().map(|&i| r[i].url.clone()).collect::<Vec<_>>(),
                "records": v.iter().map(|&i| r[i].to_value()).collect::<Vec<_>>()})
        })
        .collect();
    write_json(&o.join("duplicates.json"), &Value::Array(details))?;
    Ok(summary)
}

fn m17(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    const PATTERNS: &[(&str, &str)] = &[
        ("repository", "repositories"),
        ("course", "course"),
        ("program", "program"),
        ("entity", "entity"),
        ("catalog_home", "catalog.hartford.edu/"),
        ("archives", "archives.hartford.edu"),
        ("libguides", "libguides.hartford.edu"),
        ("academics", "academics"),
        ("music", "music"),
        ("education", "education"),
    ];
    let mut g = Groups::new();
    for (i, x) in r.iter().enumerate() {
        let l = x.url.to_lowercase();
        let k = PATTERNS.iter().find(|(_, p)| l.contains(p)).map_or("<other>", |(k, _)| k);
        add(&mut g, k.to_string(), i);
    }
    simple(o, r, g, "by_resource_type", "total_resource_types", "resource_types", |k| format!("{}.jsonl", strip_ab(k)))
}

fn m18(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let mut g = Groups::new();
    let mut lens = Vec::new();
    for (i, x) in r.iter().enumerate() {
        let n = x.url.chars().count();
        lens.push(n);
        let k = match n {
            0..50 => "very_short_0-50",
            50..100 => "short_50-100",
            100..150 => "medium_100-150",
            150..200 => "long_150-200",
            _ => "very_long_200-plus",
        };
        add(&mut g, k.into(), i);
    }
    let avg = if lens.is_empty() { json!(0) } else { json!(lens.iter().sum::<usize>() as f64 / lens.len() as f64) };
    let summary = json!({"method": "by_url_length", "total_categories": g.len(), "categories": counts(&g),
        "statistics": {"min_length": lens.iter().min().copied().unwrap_or(0),
            "max_length": lens.iter().max().copied().unwrap_or(0), "avg_length": avg}});
    save_groups(o, r, &g, summary, |k| format!("{k}.jsonl"))
}

fn m19(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let mut ids: IndexMap<&str, usize> = IndexMap::new();
    let mut nodes = Vec::new();
    for (i, x) in r.iter().enumerate() {
        ids.insert(&x.url, i);
        nodes.push(json!({"id": i, "url": x.url, "depth": x.fields["depth"], "crawled": x.is_crawled()}));
    }
    let mut edges = Vec::new();
    for x in r {
        if let Some(p) = &x.parent_url
            && let (Some(pi), Some(ci)) = (ids.get(p.as_str()), ids.get(x.url.as_str()))
        {
            edges.push(json!({"source": pi, "target": ci, "depth": x.fields["depth"]}));
        }
    }
    let (nc, ec) = (nodes.len(), edges.len());
    write_json(&o.join("graph.json"), &json!({"nodes": nodes, "edges": edges, "node_count": nc, "edge_count": ec}))?;
    let avg = if nc > 0 { json!(ec as f64 / nc as f64) } else { json!(0) };
    let summary = json!({"method": "network_graph", "node_count": nc, "edge_count": ec, "avg_connections": avg});
    write_json(&o.join("summary.json"), &summary)?;
    Ok(summary)
}

fn m20(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    const TRACKED: &[&str] = &["catoid", "poid", "ent_oid", "coid", "returnto", "hl"];
    let p = UrlParser::default();
    let (mut presence, mut cat, mut poid) = (Groups::new(), Groups::new(), Groups::new());
    for (i, x) in r.iter().enumerate() {
        let c = p.extract_components(&x.url)?;
        let mut pat: Vec<(&str, &str)> = Vec::new();
        for t in TRACKED {
            if let Some(v) = c.query_params.get(*t) {
                pat.push((t, v[0].as_str()));
            }
        }
        let mut keys: Vec<&str> = pat.iter().map(|(k, _)| *k).collect();
        keys.sort();
        add(&mut presence, if keys.is_empty() { "<no_tracked_params>".into() } else { keys.join(",") }, i);
        for (k, v) in &pat {
            if *k == "catoid" {
                add(&mut cat, format!("catoid_{v}"), i);
            }
            if *k == "poid" {
                add(&mut poid, format!("poid_{v}"), i);
            }
        }
    }
    let summary = json!({"method": "by_param_patterns", "param_presence_groups": presence.len(),
        "catoid_values": cat.len(), "poid_values": poid.len()});
    write_json(&o.join("summary.json"), &summary)?;
    fs::create_dir_all(o.join("param_presence"))?;
    for (k, idx) in &presence {
        let f = format!("{}.jsonl", k.replace(',', "_").replace(['<', '>'], ""));
        write_jsonl(&o.join("param_presence").join(f), r, idx)?;
    }
    fs::create_dir_all(o.join("by_catoid"))?;
    for (k, idx) in &cat {
        write_jsonl(&o.join("by_catoid").join(format!("{k}.jsonl")), r, idx)?;
    }
    Ok(summary)
}

fn m21(_: &Ctx, r: &[Record], o: &Path) -> Result<Value> {
    let p = UrlParser::default();
    let mut m: IndexMap<String, IndexMap<i64, usize>> = IndexMap::new();
    for x in r {
        *m.entry(p.parse(&x.url)?.hostname).or_default().entry(x.depth).or_default() += 1;
    }
    let matrix: serde_json::Map<String, Value> = m
        .iter()
        .map(|(d, ds)| (d.clone(), Value::Object(ds.iter().map(|(k, v)| (k.to_string(), json!(v))).collect())))
        .collect();
    let mut depths: Vec<i64> = m.values().flat_map(|d| d.keys().copied()).collect();
    depths.sort();
    depths.dedup();
    let summary = json!({"method": "domain_depth_matrix", "matrix": matrix,
        "domains": m.keys().collect::<Vec<_>>(), "depths": depths});
    write_json(&o.join("summary.json"), &summary)?;
    write_json(&o.join("matrix.json"), &json!({"matrix": matrix}))?;
    Ok(summary)
}

pub const METHODS: &[Method] = &[
    Method { id: "method_01_by_domain", description: "Organize by Domain", run: m01 },
    Method { id: "method_02_by_depth", description: "Organize by Crawl Depth", run: m02 },
    Method { id: "method_03_by_subdomain", description: "Organize by Subdomain", run: m03 },
    Method { id: "method_04_by_path_structure", description: "Organize by Path Structure", run: m04 },
    Method { id: "method_05_by_query_params", description: "Organize by Query Parameters", run: m05 },
    Method { id: "method_06_by_parent_domain", description: "Organize by Parent Domain", run: m06 },
    Method { id: "method_07_by_tld", description: "Organize by TLD", run: m07 },
    Method { id: "method_08_by_protocol", description: "Organize by Protocol", run: m08 },
    Method { id: "method_09_by_port", description: "Organize by Port", run: m09 },
    Method { id: "method_10_by_path_depth", description: "Organize by Path Depth", run: m10 },
    Method { id: "method_11_by_file_extension", description: "Organize by File Extension", run: m11 },
    Method { id: "method_12_by_content_type", description: "Organize by Content Type", run: m12 },
    Method { id: "method_13_hierarchical_tree", description: "Create Hierarchical Tree", run: m13 },
    Method { id: "method_14_by_discovery_time", description: "Organize by Discovery Time", run: m14 },
    Method { id: "method_15_by_crawl_status", description: "Organize by Crawl Status", run: m15 },
    Method { id: "method_16_canonical_deduplication", description: "Canonical URL Deduplication", run: m16 },
    Method { id: "method_17_by_resource_type", description: "Organize by Resource Type", run: m17 },
    Method { id: "method_18_by_url_length", description: "Organize by URL Length", run: m18 },
    Method { id: "method_19_network_graph", description: "Create Network Graph", run: m19 },
    Method { id: "method_20_by_param_patterns", description: "Organize by Parameter Patterns", run: m20 },
    Method { id: "method_21_domain_and_depth_matrix", description: "Create Domain-Depth Matrix", run: m21 },
];

impl Method {
    /// Mirrors the Python flow: create the output dir, load records, organize, save.
    pub fn run(&self, ctx: &Ctx, data: &Path, out: &Path) -> Result<Value> {
        fs::create_dir_all(out)?;
        let recs = crate::records::load(data)?;
        (self.run)(ctx, &recs, out)
    }
}

/// `(label, record indexes)` pairs in the order the Python `organize()` dict yields them.
pub type LabelGroups = Vec<(String, Vec<usize>)>;

/// The six methods `src/results/runner.py` (METHOD_IMPORTS) can run, in its order.
pub const RUNNER_METHODS: [&str; 6] = [
    "method_01_by_domain",
    "method_02_by_depth",
    "method_03_by_subdomain",
    "method_07_by_tld",
    "method_08_by_protocol",
    "method_11_by_file_extension",
];

/// Label groups that the Python `organize()` returns for a runner method, in its dict order
/// (labels are `str(label)`). `None` when the method is not one of `RUNNER_METHODS`.
pub fn label_groups(method_id: &str, recs: &[Record]) -> Result<Option<LabelGroups>> {
    let groups: LabelGroups = match method_id {
        "method_01_by_domain" => g01(recs)?.into_iter().collect(),
        "method_02_by_depth" => g02(recs).into_iter().map(|(d, v)| (d.to_string(), v)).collect(),
        "method_03_by_subdomain" => g03(recs)?.into_iter().collect(),
        "method_07_by_tld" => g07(recs)?.into_iter().collect(),
        "method_08_by_protocol" => g08(recs)?.into_iter().collect(),
        "method_11_by_file_extension" => g11(recs)?.into_iter().collect(),
        _ => return Ok(None),
    };
    Ok(Some(groups))
}

/// Look up a registered organizer by its id.
pub fn find_method(id: &str) -> Option<&'static Method> {
    METHODS.iter().find(|m| m.id == id)
}

impl Method {
    /// Organize records that are already loaded and save the outputs into `out`.
    pub fn organize(&self, ctx: &Ctx, recs: &[Record], out: &Path) -> Result<Value> {
        fs::create_dir_all(out)?;
        (self.run)(ctx, recs, out)
    }
}
