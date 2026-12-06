//! Port of `src/generators/unified_report_generator.py`: loads the analysis JSON files, builds the
//! template context and renders the single-file HTML report. The Python code only uses
//! `str.replace` on the template (no Jinja rendering), so the output is plain string assembly.
//! The timestamp is passed in, so tests can normalise it.
use crate::pyfmt::{capitalize, comma, get, head_chars, list, num, py_str, round, title, truthy};
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

/// A loaded analysis component: name and JSON.
pub type Data = Map<String, Value>;

/// Image cards: (title, filename, base64 png).
pub struct Viz {
    pub title: String,
    pub filename: String,
    pub image_base64: String,
}

const VIZ_FILES: &[(&str, &str)] = &[
    ("depth_distribution.png", "URL Distribution by Crawl Depth"),
    ("domain_distribution.png", "URL Distribution by Domain"),
    ("protocol_distribution.png", "Protocol Distribution (HTTP vs HTTPS)"),
    ("url_length_distribution.png", "URL Length Distribution"),
    ("crawl_status.png", "Crawl Status"),
];

/// Standard base64 (RFC 4648, with padding), as `base64.b64encode`.
pub fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// `_load_json_file` + the truthiness check used by `if x := ...:` in `_load_all_analysis_data`.
fn load_json(path: &Path) -> Option<Value> {
    if !path.exists() {
        return None;
    }
    let v: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    truthy(&v).then_some(v)
}

/// `_load_all_analysis_data`: the four components, in the Python insertion order.
pub fn load_all(analysis_dir: &Path) -> Data {
    let mut data = Map::new();
    let sources = [
        ("data_quality", analysis_dir.join("data_quality_report.json")),
        ("advanced", analysis_dir.join("advanced").join("advanced_analytics.json")),
        ("link_graph", analysis_dir.join("link_graph").join("link_graph_analysis.json")),
        ("semantic", analysis_dir.join("semantic").join("semantic_analysis.json")),
    ];
    for (name, path) in sources {
        if let Some(v) = load_json(&path) {
            data.insert(name.into(), v);
        }
    }
    data
}

/// `_load_visualizations`: encodes whichever chart PNGs exist.
pub fn load_visualizations(viz_dir: &Path) -> Vec<Viz> {
    VIZ_FILES
        .iter()
        .filter_map(|(file, title)| {
            let bytes = fs::read(viz_dir.join(file)).ok()?;
            Some(Viz { title: (*title).into(), filename: (*file).into(), image_base64: b64(&bytes) })
        })
        .collect()
}

fn calculate_quality_score(data: &Data) -> Result<Value> {
    let Some(dq) = data.get("data_quality") else { return Ok(json!(0.0)) };
    let completeness = get(dq, "completeness", json!({}));
    let key_fields = ["crawled_at", "status_code", "content_type", "title", "discovered_at", "queued_at"];
    let mut percentages = Vec::new();
    for f in key_fields {
        if let Some(metrics) = completeness.get(f) {
            percentages.push(num(&get(metrics, "percentage", json!(0)))?);
        }
    }
    if percentages.is_empty() {
        return Ok(json!(0.0));
    }
    let avg = percentages.iter().sum::<f64>() / percentages.len() as f64;
    let weaknesses = list(&get(dq, "weaknesses", json!([]))).len();
    let deduction = (weaknesses * 5).min(20) as f64;
    let score = avg - deduction;
    // Python max(0, score): the int 0 unless score is positive.
    if score > 0.0 { round(&json!(score), 1) } else { Ok(json!(0)) }
}

fn process_executive_summary(data: &Data) -> Result<Value> {
    let mut s = json!({
        "total_urls": 0, "total_domains": 0, "crawl_coverage": 0.0, "avg_depth": 0.0,
        "quality_score": 0.0, "top_insights": [], "top_recommendations": [],
        "crawled_count": 0, "min_depth": 0, "max_depth": 0
    });
    if let Some(dq) = data.get("data_quality") {
        let overview = get(dq, "overview", json!({}));
        s["total_urls"] = get(&overview, "total_records", json!(0));
        s["total_domains"] = get(&overview, "unique_domains", json!(0));
        let depth_range = get(&overview, "depth_range", json!({}));
        s["avg_depth"] = round(&get(&depth_range, "avg", json!(0.0)), 1)?;
        s["min_depth"] = get(&depth_range, "min", json!(0));
        s["max_depth"] = get(&depth_range, "max", json!(0));
        let temporal = get(dq, "temporal_analysis", json!({}));
        s["crawl_coverage"] = round(&get(&temporal, "crawl_rate", json!(0)), 1)?;
        s["crawled_count"] = get(&temporal, "crawled_count", json!(0));
        s["quality_score"] = calculate_quality_score(data)?;
        s["top_insights"] = json!(head(&list(&get(dq, "strengths", json!([]))), 5));
        s["top_recommendations"] = json!(head(&list(&get(dq, "recommendations", json!([]))), 5));
    }
    Ok(s)
}

fn head(v: &[Value], n: usize) -> Vec<Value> {
    v.iter().take(n).cloned().collect()
}

fn progress_class(p: f64) -> &'static str {
    if p < 40.0 {
        "low"
    } else if p < 70.0 {
        "medium"
    } else {
        "high"
    }
}

fn process_data_overview(data: &Data) -> Result<Value> {
    let mut o = json!({
        "total_records": 0, "unique_urls": 0, "unique_domains": 0, "https_count": 0,
        "http_count": 0, "avg_url_length": 0, "orphan_count": 0, "completeness_data": {}
    });
    let Some(dq) = data.get("data_quality") else { return Ok(o) };
    let dq_overview = get(dq, "overview", json!({}));
    o["total_records"] = get(&dq_overview, "total_records", json!(0));
    o["unique_urls"] = get(&dq_overview, "unique_urls", json!(0));
    o["unique_domains"] = get(&dq_overview, "unique_domains", json!(0));
    let uq = get(dq, "url_quality", json!({}));
    let protocols = get(&uq, "protocols", json!({}));
    o["https_count"] = get(&protocols, "https", json!(0));
    o["http_count"] = get(&protocols, "http", json!(0));
    o["avg_url_length"] = round(&get(&get(&uq, "url_length", json!({})), "avg", json!(0)), 1)?;
    o["orphan_count"] = get(&get(dq, "relationships", json!({})), "orphan_count", json!(0));
    let mut cd = Map::new();
    if let Some(comp) = get(dq, "completeness", json!({})).as_object() {
        for (field, metrics) in comp {
            let p = get(metrics, "percentage", json!(0));
            let pf = num(&p)?;
            cd.insert(
                field.clone(),
                json!({
                    "count": get(metrics, "count", json!(0)),
                    "percentage": round(&p, 1)?,
                    "class": progress_class(pf),
                }),
            );
        }
    }
    o["completeness_data"] = Value::Object(cd);
    Ok(o)
}

fn process_data_quality(data: &Data) -> Value {
    let mut q = json!({"strengths": [], "weaknesses": [], "recommendations": []});
    if let Some(dq) = data.get("data_quality") {
        q["strengths"] = get(dq, "strengths", json!([]));
        q["weaknesses"] = get(dq, "weaknesses", json!([]));
        q["recommendations"] = get(dq, "recommendations", json!([]));
    }
    q
}

fn process_advanced_analytics(data: &Data) -> Result<Value> {
    let mut a = json!({
        "discovery_days": 0, "discovery_trend": "N/A", "daily_avg": 0,
        "anomalies_count": 0, "page_classification": {}
    });
    let Some(adv) = data.get("advanced") else { return Ok(a) };
    if let Some(dt) = adv.get("discovery_timeline") {
        a["discovery_days"] = get(dt, "total_discovery_days", json!(0));
        let trend = get(dt, "trend", json!("unknown"));
        let Some(t) = trend.as_str() else { bail!("trend must be a string") };
        a["discovery_trend"] = json!(capitalize(t));
        a["daily_avg"] = round(&get(&get(dt, "daily_stats", json!({})), "mean", json!(0)), 1)?;
        a["anomalies_count"] = json!(list(&get(dt, "anomalies", json!([]))).len());
    }
    if let Some(pc) = adv.get("page_classification") {
        let type_dist = get(pc, "type_distribution", json!({}));
        let entries: Vec<(String, Value)> =
            type_dist.as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        let mut total = 0.0;
        let mut counts: Vec<(String, Value)> = Vec::new();
        for (k, v) in entries {
            total += num(&v)?;
            counts.push((k, v));
        }
        counts.sort_by(|x, y| num(&y.1).unwrap_or(0.0).total_cmp(&num(&x.1).unwrap_or(0.0)));
        let mut rows = Vec::new();
        for (ptype, count) in counts {
            let pct = if total > 0.0 { round(&json!(num(&count)? / total * 100.0), 1)? } else { json!(0) };
            rows.push(json!({"page_type": ptype, "count": count, "percentage": pct}));
        }
        a["page_classification"] = json!(rows);
    }
    Ok(a)
}

fn process_architecture(data: &Data) -> Result<Value> {
    let mut a = json!({"num_nodes": 0, "num_edges": 0, "density": 0.0, "communities": 0, "top_pages": []});
    let Some(lg) = data.get("link_graph") else { return Ok(a) };
    if let Some(stats) = lg.get("graph_stats") {
        a["num_nodes"] = get(stats, "num_nodes", json!(0));
        a["num_edges"] = get(stats, "num_edges", json!(0));
        a["density"] = round(&get(stats, "density", json!(0)), 4)?;
    }
    if let Some(c) = lg.get("communities") {
        a["communities"] = get(c, "total_communities", json!(0));
    }
    let centrality = get(lg, "centrality", json!({}));
    let pagerank = get(lg, "pagerank", json!({}));
    let top_in = head(&list(&get(&centrality, "top_in_degree", json!([]))), 5);
    let top_pr = head(&list(&get(&pagerank, "top_10", json!([]))), 5);
    let mut pages = Vec::new();
    for item in top_in {
        let url = get(&item, "url", json!(""));
        let url = url.as_str().unwrap_or_default().to_string();
        let in_degree = get(&item, "degree", json!(0));
        let mut pr_score = json!(0);
        for pr in &top_pr {
            if get(pr, "url", Value::Null).as_str() == Some(url.as_str()) {
                pr_score = round(&get(pr, "score", json!(0)), 4)?;
                break;
            }
        }
        let shown = if url.chars().count() > 80 { format!("{}...", head_chars(&url, 80)) } else { url };
        let kind = if num(&in_degree)? > 10.0 { "Hub" } else { "Regular" };
        pages.push(json!({"url": shown, "in_degree": in_degree, "pagerank": pr_score, "type": kind}));
    }
    a["top_pages"] = json!(pages);
    Ok(a)
}

fn process_semantic(data: &Data) -> Result<Value> {
    let mut s = json!({"topics": [], "clusters": [], "entity_data": {}});
    let Some(sem) = data.get("semantic") else { return Ok(s) };
    if let Some(t) = sem.get("topics") {
        s["topics"] = json!(head(&list(&get(t, "topics", json!([]))), 5));
    }
    if let Some(c) = sem.get("clusters") {
        let clusters = head(&list(&get(c, "clusters", json!([]))), 10);
        let mut rows = Vec::new();
        for cl in clusters {
            let rep = get(&cl, "representative_url", json!("N/A"));
            let rep = rep.as_str().unwrap_or_default().to_string();
            rows.push(json!({
                "id": get(&cl, "id", json!(0)),
                "size": get(&cl, "size", json!(0)),
                "representative": head_chars(&rep, 80),
            }));
        }
        s["clusters"] = json!(rows);
    }
    if let Some(e) = sem.get("entities") {
        let top = get(e, "top_entities_by_type", json!({}));
        let mut ed = Map::new();
        if let Some(o) = top.as_object() {
            for (etype, edict) in o.iter().take(5) {
                let pairs: Vec<Value> = edict
                    .as_object()
                    .map(|m| m.iter().take(10).map(|(k, v)| json!([k, v])).collect())
                    .unwrap_or_default();
                ed.insert(etype.clone(), json!(pairs));
            }
        }
        s["entity_data"] = Value::Object(ed);
    }
    Ok(s)
}

fn process_actionable_insights(data: &Data) -> Result<Value> {
    let mut content = Vec::new();
    let mut seo = Vec::new();
    let mut arch = Vec::new();
    let mut redundancy = Vec::new();
    if let Some(dq) = data.get("data_quality") {
        for rec in list(&get(dq, "recommendations", json!([]))) {
            let r = rec.as_str().unwrap_or_default().to_string();
            let low = r.to_lowercase();
            if low.contains("crawl") || low.contains("content") {
                content.push(r);
            } else if low.contains("http") || low.contains("seo") {
                seo.push(r);
            }
        }
    }
    if let Some(sem) = data.get("semantic")
        && let Some(c) = sem.get("clusters")
    {
        let total = num(&get(c, "total_clusters", json!(0)))?;
        if total > 0.0 {
            redundancy.push(format!(
                "Found {} semantic clusters indicating content redundancy - consolidate similar pages",
                py_str(&get(c, "total_clusters", json!(0)))
            ));
        }
    }
    if let Some(lg) = data.get("link_graph") {
        if let Some(pt) = lg.get("page_types") {
            let orphans = get(pt, "orphan", json!(0));
            if num(&orphans)? > 0.0 {
                seo.push(format!("Fix {} orphan pages by adding internal links", py_str(&orphans)));
            }
        }
        if let Some(c) = lg.get("communities") {
            let total = get(c, "total_communities", json!(0));
            if num(&total)? > 0.0 {
                arch.push(format!("Optimize link distribution across {} content communities", py_str(&total)));
            }
        }
    }
    if content.is_empty() {
        content.push("Continue monitoring content quality and completeness".into());
    }
    if seo.is_empty() {
        seo.push("Maintain current SEO practices".into());
    }
    if arch.is_empty() {
        arch.push("Review internal linking structure regularly".into());
    }
    if redundancy.is_empty() {
        redundancy.push("No significant content redundancy detected".into());
    }
    Ok(json!({
        "content_strategy": content,
        "technical_seo": seo,
        "architecture_optimization": arch,
        "redundancy_mitigation": redundancy,
    }))
}

/// `_build_template_context`. `now` is the `%Y-%m-%d %H:%M:%S` timestamp.
pub fn build_context(data: &Data, viz: &[Viz], now: &str) -> Result<Value> {
    let es = process_executive_summary(data)?;
    let total_urls = es["total_urls"].clone();
    let total_domains = es["total_domains"].clone();
    Ok(json!({
        "report_title": "Comprehensive Website Intelligence Report",
        "generated_timestamp": now,
        "components_count": data.len(),
        "executive_summary": es,
        "data_overview": process_data_overview(data)?,
        "data_quality": process_data_quality(data),
        "advanced_analytics": process_advanced_analytics(data)?,
        "architecture": process_architecture(data)?,
        "semantic_analysis": process_semantic(data)?,
        "actionable_insights": process_actionable_insights(data)?,
        "visualizations": viz.iter().map(|v| json!({
            "title": v.title, "filename": v.filename, "image_base64": v.image_base64
        })).collect::<Vec<_>>(),
        "total_urls": total_urls,
        "total_domains": total_domains,
    }))
}

/// Python `f"{x}"` for a value used in an f-string (no format spec).
fn s(v: &Value) -> String {
    py_str(v)
}

/// `"\n".join(items)` where each item is a rendered line, or the fallback when the list is empty.
fn join_or(items: Vec<String>, fallback: &str) -> String {
    if items.is_empty() { fallback.to_string() } else { items.join("\n") }
}

fn render_executive_summary(c: &Value) -> Result<String> {
    let es = &c["executive_summary"];
    let insights = join_or(
        list(&es["top_insights"])
            .iter()
            .map(|i| format!("            <li class=\"insight-item\">{}</li>", s(i)))
            .collect(),
        "            <li class=\"insight-item\">No specific insights available</li>",
    );
    let recs = join_or(
        list(&es["top_recommendations"])
            .iter()
            .map(|r| format!("            <li class=\"insight-item recommendation\">{}</li>", s(r)))
            .collect(),
        "            <li class=\"insight-item recommendation\">No recommendations at this time</li>",
    );
    Ok(format!(
        r#"
<section id="executive-summary" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Executive Summary
            <span class="section-badge">Overview</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('exec-summary-content')">Collapse</button>
    </div>
    <div id="exec-summary-content" class="section-content">
        <div class="card-grid">
            <div class="metric-card success">
                <div class="metric-label">Total URLs Analyzed</div>
                <div class="metric-value">{total_urls}</div>
                <div class="metric-description">Across {total_domains} unique domains</div>
            </div>
            <div class="metric-card info">
                <div class="metric-label">Crawl Coverage</div>
                <div class="metric-value">{crawl_coverage}%</div>
                <div class="metric-description">{crawled_count} of {total_urls} URLs crawled</div>
            </div>
            <div class="metric-card warning">
                <div class="metric-label">Average Depth</div>
                <div class="metric-value">{avg_depth}</div>
                <div class="metric-description">Range: {min_depth} - {max_depth}</div>
            </div>
            <div class="metric-card">
                <div class="metric-label">Data Quality Score</div>
                <div class="metric-value">{quality_score}/100</div>
                <div class="metric-description">Based on completeness metrics</div>
            </div>
        </div>

        <h3 class="mb-md">Top Insights</h3>
        <ul class="insight-list">
{insights}
        </ul>

        <h3 class="mb-md mt-lg">Top Recommendations</h3>
        <ul class="insight-list">
{recs}
        </ul>
    </div>
</section>"#,
        total_urls = comma(&es["total_urls"])?,
        total_domains = s(&es["total_domains"]),
        crawl_coverage = s(&es["crawl_coverage"]),
        crawled_count = comma(&es["crawled_count"])?,
        avg_depth = s(&es["avg_depth"]),
        min_depth = s(&es["min_depth"]),
        max_depth = s(&es["max_depth"]),
        quality_score = s(&es["quality_score"]),
    ))
}

fn render_data_overview(c: &Value) -> Result<String> {
    let d = &c["data_overview"];
    let mut rows = Vec::new();
    if let Some(cd) = d["completeness_data"].as_object() {
        for (field, m) in cd.iter().take(8) {
            rows.push(format!(
                r#"        <div class="progress-item">
            <div class="progress-header">
                <span class="progress-label">{label}</span>
                <span class="progress-value">{pct}%</span>
            </div>
            <div class="progress-bar-container">
                <div class="progress-bar {class}" style="width: {pct}%;">
                    {count} records
                </div>
            </div>
        </div>"#,
                label = title(&field.replace('_', " ")),
                pct = s(&m["percentage"]),
                class = s(&m["class"]),
                count = comma(&m["count"])?,
            ));
        }
    }
    let completeness_html = rows.join("\n");
    let https = num(&d["https_count"])?;
    let http = num(&d["http_count"])?;
    let coverage =
        if https + http > 0.0 { round(&json!(https / (https + http) * 100.0), 1)? } else { round(&json!(0), 1)? };
    Ok(format!(
        r#"
<section id="data-overview" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Data Overview
            <span class="section-badge">Statistics</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('data-overview-content')">Collapse</button>
    </div>
    <div id="data-overview-content" class="section-content">
        <h3 class="mb-md">Basic Statistics</h3>
        <div class="stats-grid mb-lg">
            <div class="stat-box">
                <div class="stat-value">{total_records}</div>
                <div class="stat-label">Total Records</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{unique_urls}</div>
                <div class="stat-label">Unique URLs</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{unique_domains}</div>
                <div class="stat-label">Unique Domains</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{orphans}</div>
                <div class="stat-label">Orphan URLs</div>
            </div>
        </div>

        <h3 class="mb-md">URL Quality</h3>
        <div class="stats-grid mb-lg">
            <div class="stat-box">
                <div class="stat-value">{https}</div>
                <div class="stat-label">HTTPS URLs</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{http}</div>
                <div class="stat-label">HTTP URLs</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{avg_len}</div>
                <div class="stat-label">Avg URL Length</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{coverage}%</div>
                <div class="stat-label">HTTPS Coverage</div>
            </div>
        </div>

        <h3 class="mb-md">Data Completeness</h3>
{completeness_html}
    </div>
</section>"#,
        total_records = comma(&d["total_records"])?,
        unique_urls = comma(&d["unique_urls"])?,
        unique_domains = s(&d["unique_domains"]),
        orphans = comma(&d["orphan_count"])?,
        https = comma(&d["https_count"])?,
        http = comma(&d["http_count"])?,
        avg_len = s(&d["avg_url_length"]),
        coverage = s(&coverage),
    ))
}

fn render_data_quality(c: &Value) -> String {
    let dq = &c["data_quality"];
    let strengths = join_or(
        list(&dq["strengths"])
            .iter()
            .map(|x| format!("            <li class=\"insight-item strength\">{}</li>", s(x)))
            .collect(),
        "            <li class=\"insight-item strength\">No specific strengths identified</li>",
    );
    let weaknesses = join_or(
        list(&dq["weaknesses"])
            .iter()
            .map(|x| format!("            <li class=\"insight-item weakness\">{}</li>", s(x)))
            .collect(),
        "            <li class=\"insight-item\">No weaknesses identified</li>",
    );
    let recs = join_or(
        list(&dq["recommendations"])
            .iter()
            .map(|x| format!("            <li class=\"insight-item recommendation\">{}</li>", s(x)))
            .collect(),
        "            <li class=\"insight-item\">No recommendations at this time</li>",
    );
    format!(
        r#"
<section id="data-quality" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Data Quality Assessment
            <span class="section-badge">Quality</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('data-quality-content')">Collapse</button>
    </div>
    <div id="data-quality-content" class="section-content">
        <h3 class="mb-md">Strengths</h3>
        <ul class="insight-list mb-lg">
{strengths}
        </ul>

        <h3 class="mb-md">Weaknesses</h3>
        <ul class="insight-list mb-lg">
{weaknesses}
        </ul>

        <h3 class="mb-md">Recommendations</h3>
        <ul class="insight-list">
{recs}
        </ul>
    </div>
</section>"#
    )
}

fn render_advanced_analytics(c: &Value) -> Result<String> {
    let aa = &c["advanced_analytics"];
    let pcs = list(&aa["page_classification"]);
    let rows = if pcs.is_empty() {
        "                <tr>\n                    <td colspan=\"3\">No page classification data available</td>\n                </tr>".to_string()
    } else {
        let mut v = Vec::new();
        for pc in pcs.iter().take(10) {
            v.push(format!(
                "                <tr>\n                    <td>{}</td>\n                    <td>{}</td>\n                    <td>{}%</td>\n                </tr>",
                title(&s(&pc["page_type"]).replace('_', " ")),
                comma(&pc["count"])?,
                s(&pc["percentage"]),
            ));
        }
        v.join("\n")
    };
    Ok(format!(
        r#"
<section id="advanced-analytics" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Advanced Analytics
            <span class="section-badge">Trends</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('advanced-analytics-content')">Collapse</button>
    </div>
    <div id="advanced-analytics-content" class="section-content">
        <h3 class="mb-md">Discovery Timeline</h3>
        <div class="stats-grid mb-lg">
            <div class="stat-box">
                <div class="stat-value">{days}</div>
                <div class="stat-label">Discovery Days</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{trend}</div>
                <div class="stat-label">Trend</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{daily}</div>
                <div class="stat-label">Daily Average</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{anoms}</div>
                <div class="stat-label">Anomalies Detected</div>
            </div>
        </div>

        <h3 class="mb-md">Page Classification</h3>
        <table class="data-table">
            <thead>
                <tr>
                    <th>Page Type</th>
                    <th>Count</th>
                    <th>Percentage</th>
                </tr>
            </thead>
            <tbody>
{rows}
            </tbody>
        </table>
    </div>
</section>"#,
        days = s(&aa["discovery_days"]),
        trend = s(&aa["discovery_trend"]),
        daily = s(&aa["daily_avg"]),
        anoms = s(&aa["anomalies_count"]),
    ))
}

fn render_architecture(c: &Value) -> Result<String> {
    let a = &c["architecture"];
    let rows = {
        let pages = list(&a["top_pages"]);
        if pages.is_empty() {
            "                <tr>\n                    <td colspan=\"4\">No page data available</td>\n                </tr>".to_string()
        } else {
            pages
                .iter()
                .map(|p| {
                    format!(
                        "                <tr>\n                    <td class=\"font-mono\">{}</td>\n                    <td>{}</td>\n                    <td>{}</td>\n                    <td><span class=\"badge info\">{}</span></td>\n                </tr>",
                        s(&p["url"]),
                        s(&p["in_degree"]),
                        s(&p["pagerank"]),
                        s(&p["type"]),
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    Ok(format!(
        r#"
<section id="architecture" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Website Architecture
            <span class="section-badge">Structure</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('architecture-content')">Collapse</button>
    </div>
    <div id="architecture-content" class="section-content">
        <h3 class="mb-md">Link Graph Statistics</h3>
        <div class="stats-grid mb-lg">
            <div class="stat-box">
                <div class="stat-value">{nodes}</div>
                <div class="stat-label">Total Nodes</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{edges}</div>
                <div class="stat-label">Total Links</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{density}</div>
                <div class="stat-label">Graph Density</div>
            </div>
            <div class="stat-box">
                <div class="stat-value">{communities}</div>
                <div class="stat-label">Communities</div>
            </div>
        </div>

        <h3 class="mb-md">Top Pages by Centrality</h3>
        <table class="data-table">
            <thead>
                <tr>
                    <th>URL</th>
                    <th>In-Degree</th>
                    <th>PageRank</th>
                    <th>Type</th>
                </tr>
            </thead>
            <tbody>
{rows}
            </tbody>
        </table>
    </div>
</section>"#,
        nodes = comma(&a["num_nodes"])?,
        edges = comma(&a["num_edges"])?,
        density = s(&a["density"]),
        communities = s(&a["communities"]),
    ))
}

fn render_semantic(c: &Value) -> String {
    let sem = &c["semantic_analysis"];
    let topics = join_or(
        list(&sem["topics"])
            .iter()
            .map(|t| {
                let words: Vec<String> = list(&t["words"])
                    .iter()
                    .take(10)
                    .map(|w| format!("<span class=\"badge info\">{}</span>", s(w)))
                    .collect();
                format!(
                    "            <div class=\"mb-md\">\n                <strong>Topic {}:</strong>\n                {}\n            </div>",
                    s(&t["id"]),
                    words.join(" ")
                )
            })
            .collect(),
        "            <div class=\"mb-md\">No topics discovered</div>",
    );
    let clusters = {
        let cl = list(&sem["clusters"]);
        if cl.is_empty() {
            "                <tr>\n                    <td colspan=\"3\">No content redundancy clusters detected</td>\n                </tr>".to_string()
        } else {
            cl.iter()
                .map(|x| {
                    format!(
                        "                <tr>\n                    <td>{}</td>\n                    <td>{}</td>\n                    <td class=\"font-mono\">{}</td>\n                </tr>",
                        s(&x["id"]),
                        s(&x["size"]),
                        s(&x["representative"]),
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    let entities = {
        let mut rows = Vec::new();
        if let Some(ed) = sem["entity_data"].as_object() {
            for (etype, entities) in ed.iter().take(5) {
                let pairs: Vec<String> = list(entities)
                    .iter()
                    .take(8)
                    .map(|p| {
                        let arr = list(p);
                        format!(
                            "<span class=\"badge success\">{} ({})</span>",
                            arr.first().map(s).unwrap_or_default(),
                            arr.get(1).map(s).unwrap_or_default()
                        )
                    })
                    .collect();
                rows.push(format!(
                    "            <div class=\"mb-md\">\n                <strong>{etype}:</strong>\n                {}\n            </div>",
                    pairs.join(" ")
                ));
            }
        }
        join_or(rows, "            <div class=\"mb-md\">No named entities extracted</div>")
    };
    format!(
        r#"
<section id="semantic-analysis" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Semantic Analysis
            <span class="section-badge">Content</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('semantic-content')">Collapse</button>
    </div>
    <div id="semantic-content" class="section-content">
        <h3 class="mb-md">Main Topics Discovered</h3>
        <div class="mb-lg">
{topics}
        </div>

        <h3 class="mb-md">Content Redundancy Analysis</h3>
        <table class="data-table mb-lg">
            <thead>
                <tr>
                    <th>Cluster ID</th>
                    <th>Pages</th>
                    <th>Representative URL</th>
                </tr>
            </thead>
            <tbody>
{clusters}
            </tbody>
        </table>

        <h3 class="mb-md">Key Named Entities</h3>
        <div class="mb-lg">
{entities}
        </div>
    </div>
</section>"#
    )
}

fn render_visualizations(c: &Value) -> String {
    let vs = list(&c["visualizations"]);
    let cards = join_or(
        vs.iter()
            .map(|v| {
                format!(
                    "            <div class=\"visualization-card\">\n                <h3 class=\"visualization-title\">{}</h3>\n                <img src=\"data:image/png;base64,{}\" alt=\"{}\">\n            </div>",
                    s(&v["title"]),
                    s(&v["image_base64"]),
                    s(&v["title"])
                )
            })
            .collect(),
        "            <div class=\"visualization-card\"><p>No visualizations available</p></div>",
    );
    format!(
        r#"
<section id="visualizations" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Visualizations
            <span class="section-badge">Charts</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('visualizations-content')">Collapse</button>
    </div>
    <div id="visualizations-content" class="section-content">
        <div class="visualization-grid">
{cards}
        </div>
    </div>
</section>"#
    )
}

fn render_actionable_insights(c: &Value) -> String {
    let ai = &c["actionable_insights"];
    let lis = |key: &str, cls: &str| -> String {
        list(&ai[key])
            .iter()
            .map(|i| format!("            <li class=\"insight-item{cls}\">{}</li>", s(i)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let content = lis("content_strategy", "");
    let seo = lis("technical_seo", "");
    let arch = lis("architecture_optimization", "");
    let redundancy = lis("redundancy_mitigation", " recommendation");
    format!(
        r#"
<section id="insights" class="section">
    <div class="section-header">
        <h2 class="section-title">
            Actionable Insights
            <span class="section-badge">Recommendations</span>
        </h2>
        <button class="toggle-btn" onclick="toggleSection('insights-content')">Collapse</button>
    </div>
    <div id="insights-content" class="section-content">
        <h3 class="mb-md">Content Strategy</h3>
        <ul class="insight-list mb-lg">
{content}
        </ul>

        <h3 class="mb-md">Technical SEO</h3>
        <ul class="insight-list mb-lg">
{seo}
        </ul>

        <h3 class="mb-md">Architecture Optimization</h3>
        <ul class="insight-list mb-lg">
{arch}
        </ul>

        <h3 class="mb-md">Redundancy Mitigation</h3>
        <ul class="insight-list">
{redundancy}
        </ul>
    </div>
</section>"#
    )
}

/// `_render_html_sections`: the section HTML joined by blank lines, with the same conditions.
pub fn render_sections(c: &Value) -> Result<String> {
    let mut parts = vec![render_executive_summary(c)?, render_data_overview(c)?, render_data_quality(c)];
    parts.push(render_advanced_analytics(c)?);
    if num(&c["architecture"]["num_nodes"])? > 0.0 {
        parts.push(render_architecture(c)?);
    }
    let sem = &c["semantic_analysis"];
    if truthy(&sem["topics"]) || truthy(&sem["clusters"]) {
        parts.push(render_semantic(c));
    }
    parts.push(render_visualizations(c));
    parts.push(render_actionable_insights(c));
    Ok(parts.join("\n\n"))
}

/// The `generate_report` body after loading: fills the header placeholders in the same order as
/// the Python `str.replace` chain and returns the HTML. `template` is the template text with
/// universal newlines (as Python's text-mode read gives).
pub fn render_html(template: &str, data: &Data, viz: &[Viz], now: &str) -> Result<String> {
    let c = build_context(data, viz, now)?;
    let sections = render_sections(&c)?;
    let total_urls = comma(&c["total_urls"])?;
    Ok(template
        .replace("{{ report_title }}", c["report_title"].as_str().unwrap_or_default())
        .replace("{{ generated_timestamp }}", now)
        .replace("{{ total_urls }}", &total_urls)
        .replace("{{ total_domains }}", &s(&c["total_domains"]))
        .replace("{{ components_count }}", &data.len().to_string())
        .replace("{{ content }}", &sections))
}

/// `generate_report` without the optional cleanup step: writes `unified_report_<stamp>.html` and a
/// `unified_report_latest.html` copy into `out`. Returns `None` when there is no analysis data or no
/// template, as the Python does.
pub fn generate(
    analysis_dir: &Path,
    viz_dir: &Path,
    template_dir: &Path,
    out: &Path,
    now_display: &str,
    now_stamp: &str,
) -> Result<Option<std::path::PathBuf>> {
    fs::create_dir_all(out)?;
    let data = load_all(analysis_dir);
    if data.is_empty() {
        return Ok(None);
    }
    let viz = load_visualizations(viz_dir);
    let template_path = template_dir.join("unified_report_template.html");
    if !template_path.exists() {
        return Ok(None);
    }
    // Python reads in text mode: CRLF becomes LF.
    let template = fs::read_to_string(&template_path)?.replace("\r\n", "\n");
    let html = render_html(&template, &data, &viz, now_display)?;
    let path = out.join(format!("unified_report_{now_stamp}.html"));
    fs::write(&path, html)?;
    fs::copy(&path, out.join("unified_report_latest.html"))?;
    Ok(Some(path))
}
