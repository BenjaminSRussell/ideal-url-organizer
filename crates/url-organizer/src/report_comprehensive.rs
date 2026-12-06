//! Port of `src/analyzers/comprehensive_report_generator.py`: builds the comprehensive intelligence
//! report (JSON + markdown) from whichever analysis JSON files exist.
use crate::pyfmt::{get, list, py_str, truthy};
use crate::pyjson::dumps_indent;
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path, path::PathBuf};

/// Analysis components in the Python dict order (`_load_analysis_results`).
const FILES: &[(&str, &str)] = &[
    ("data_quality", "data_quality_report.json"),
    ("link_graph", "link_graph/link_graph_analysis.json"),
    ("semantic", "semantic/semantic_analysis.json"),
    ("advanced", "advanced/advanced_analytics.json"),
];

/// Loaded components, in order.
pub type Analyses = Vec<(String, Value)>;

pub fn load_results(analysis_dir: &Path) -> Analyses {
    FILES
        .iter()
        .filter_map(|(key, rel)| {
            let p = analysis_dir.join(rel);
            if !p.exists() {
                return None;
            }
            let v: Value = serde_json::from_str(&fs::read_to_string(p).ok()?).ok()?;
            Some(((*key).to_string(), v))
        })
        .collect()
}

fn a<'a>(an: &'a Analyses, key: &str) -> Option<&'a Value> {
    an.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Python `obj.get(k, default)` where `obj` may be a missing component (treated as `{}`).
fn g(v: Option<&Value>, k: &str, default: Value) -> Value {
    v.map_or(default.clone(), |x| get(x, k, default))
}

fn head(v: &Value, n: usize) -> Vec<Value> {
    list(v).into_iter().take(n).collect()
}

fn executive_summary(an: &Analyses, now_iso: &str) -> Value {
    let mut insights: Vec<String> = Vec::new();
    let mut recs: Vec<String> = Vec::new();
    if let Some(dq) = a(an, "data_quality") {
        let overview = get(dq, "overview", Value::Null);
        if truthy(&overview) {
            insights.push(format!(
                "Dataset contains {} URLs across {} domains",
                py_str(&get(&overview, "total_records", json!(0))),
                py_str(&get(&overview, "unique_domains", json!(0)))
            ));
        }
        let weaknesses = get(dq, "weaknesses", Value::Null);
        if truthy(&weaknesses) {
            for w in head(&weaknesses, 2) {
                insights.push(format!("Data quality: {}", py_str(&w)));
            }
        }
    }
    if let Some(lg) = a(an, "link_graph") {
        let stats = get(lg, "graph_stats", Value::Null);
        if truthy(&stats) {
            insights.push(format!(
                "Link structure: {} pages, {} internal links",
                py_str(&get(&stats, "num_nodes", json!(0))),
                py_str(&get(&stats, "num_edges", json!(0)))
            ));
        }
        let bt = g(lg.get("centrality"), "top_betweenness", Value::Null);
        if truthy(&bt) {
            insights.push(format!("Identified {} critical bridge pages", list(&bt).len().min(3)));
        }
        let tc = g(lg.get("communities"), "total_communities", Value::Null);
        if truthy(&tc) {
            insights.push(format!("Found {} content communities/silos", py_str(&tc)));
        }
    }
    if let Some(sem) = a(an, "semantic") {
        let tc = g(sem.get("clusters"), "total_clusters", Value::Null);
        if truthy(&tc) {
            insights.push(format!("Detected {} semantic clusters indicating content redundancy", py_str(&tc)));
        }
        let types = g(sem.get("entities"), "entity_types", Value::Null);
        if truthy(&types) {
            insights.push(format!("Extracted {} types of named entities", list(&types).len()));
        }
        let nt = g(sem.get("topics"), "num_topics", Value::Null);
        if truthy(&nt) {
            insights.push(format!("Discovered {} main topics across content", py_str(&nt)));
        }
    }
    if let Some(adv) = a(an, "advanced") {
        let dt = get(adv, "discovery_timeline", Value::Null);
        if truthy(&dt) {
            insights.push(format!("URL discovery trend: {}", py_str(&get(&dt, "trend", json!("unknown")))));
        }
        let td = g(adv.get("page_classification"), "type_distribution", Value::Null);
        if truthy(&td) {
            let n = td.as_object().map_or(0, |o| o.len());
            insights.push(format!("Classified pages into {n} types"));
        }
    }
    if let Some(lg) = a(an, "link_graph") {
        let orphan = g(lg.get("page_types"), "orphan", Value::Null);
        if truthy(&orphan) {
            recs.push(format!("Found {} orphan pages with no internal links - add internal linking", py_str(&orphan)));
        }
        let bt = g(lg.get("centrality"), "top_betweenness", Value::Null);
        if truthy(&bt) {
            recs.push("Prioritize updates to critical bridge pages identified by betweenness centrality".into());
        }
    }
    if let Some(sem) = a(an, "semantic") {
        let clusters = g(sem.get("clusters"), "clusters", Value::Null);
        if truthy(&clusters) {
            for c in head(&clusters, 3) {
                let size = get(&c, "size", json!(0)).as_f64().unwrap_or(0.0);
                if size > 2.0 {
                    recs.push(format!(
                        "Consolidate semantic cluster {} ({} similar pages) into pillar page",
                        py_str(&get(&c, "id", json!(0))),
                        py_str(&get(&c, "size", json!(0)))
                    ));
                }
            }
        }
    }
    let included: Vec<Value> = an.iter().map(|(k, _)| json!(k)).collect();
    insights.truncate(5);
    recs.truncate(5);
    json!({
        "report_date": now_iso,
        "analyses_included": included,
        "top_insights": insights,
        "top_recommendations": recs,
    })
}

fn data_overview(an: &Analyses) -> Value {
    let mut o = json!({"basic_stats": {}, "data_completeness": {}, "temporal_analysis": {}});
    if let Some(dq) = a(an, "data_quality") {
        let ov = get(dq, "overview", Value::Null);
        if truthy(&ov) {
            o["basic_stats"] = ov;
        }
        let comp = get(dq, "completeness", Value::Null);
        if truthy(&comp) {
            let mut m = serde_json::Map::new();
            for f in ["crawled_at", "status_code", "content_type", "title"] {
                m.insert(f.into(), get(&comp, f, json!({})));
            }
            o["data_completeness"] = Value::Object(m);
        }
    }
    if let Some(adv) = a(an, "advanced") {
        let dt = get(adv, "discovery_timeline", Value::Null);
        if truthy(&dt) {
            o["temporal_analysis"] = dt;
        }
    }
    o
}

fn architecture(an: &Analyses) -> Value {
    let mut out = json!({"key_hubs_authorities": {}, "centrality_analysis": {}, "community_structure": {}});
    if let Some(lg) = a(an, "link_graph") {
        let hits = get(lg, "hits", Value::Null);
        if truthy(&hits) {
            out["key_hubs_authorities"] = json!({
                "top_hubs": head(&get(&hits, "top_hubs", json!([])), 5),
                "top_authorities": head(&get(&hits, "top_authorities", json!([])), 5),
            });
        }
        let cen = get(lg, "centrality", Value::Null);
        if truthy(&cen) {
            out["centrality_analysis"] = json!({
                "top_in_degree": head(&get(&cen, "top_in_degree", json!([])), 5),
                "top_betweenness": head(&get(&cen, "top_betweenness", json!([])), 5),
                "top_closeness": head(&get(&cen, "top_closeness", json!([])), 5),
            });
        }
        let com = get(lg, "communities", Value::Null);
        if truthy(&com) {
            out["community_structure"] = json!({
                "total_communities": get(&com, "total_communities", json!(0)),
                "modularity": get(&com, "modularity", json!(0)),
                "top_communities": head(&get(&com, "communities", json!([])), 3),
            });
        }
    }
    out
}

fn semantic(an: &Analyses) -> Value {
    let mut s = json!({
        "main_topics": {}, "topic_distribution": {}, "content_redundancy": {},
        "key_entities": {}, "sentiment_analysis": {}
    });
    if let Some(sem) = a(an, "semantic") {
        let topics = get(sem, "topics", Value::Null);
        if truthy(&topics) {
            s["main_topics"] = json!({
                "total_topics": get(&topics, "num_topics", json!(0)),
                "topics": get(&topics, "topics", json!([])),
            });
            let sd = get(&topics, "section_distribution", Value::Null);
            if truthy(&sd) {
                s["topic_distribution"] = sd;
            }
        }
        let clusters = get(sem, "clusters", Value::Null);
        if truthy(&clusters) {
            s["content_redundancy"] = json!({
                "total_clusters": get(&clusters, "total_clusters", json!(0)),
                "clusters": head(&get(&clusters, "clusters", json!([])), 5),
            });
        }
        let ents = get(sem, "entities", Value::Null);
        if truthy(&ents) {
            s["key_entities"] = json!({
                "entity_types": get(&ents, "entity_types", json!([])),
                "top_entities_by_type": get(&ents, "top_entities_by_type", json!({})),
            });
        }
        let sent = get(sem, "sentiment", Value::Null);
        if truthy(&sent) {
            s["sentiment_analysis"] = sent;
        }
    }
    s
}

fn insights(an: &Analyses) -> Value {
    let mut content = Vec::new();
    let mut seo = Vec::new();
    let mut arch = Vec::new();
    let mut redundancy = Vec::new();
    if let Some(sem) = a(an, "semantic")
        && truthy(&get(sem, "topics", Value::Null))
    {
        content
            .push("Ensure content strategy aligns with discovered topic distribution across site sections".to_string());
    }
    if let Some(lg) = a(an, "link_graph") {
        let orphan = g(lg.get("page_types"), "orphan", Value::Null);
        if truthy(&orphan) {
            seo.push(format!("Fix {} orphan pages by adding internal links", py_str(&orphan)));
        }
        if truthy(&g(lg.get("centrality"), "top_betweenness", Value::Null)) {
            seo.push("Strengthen internal linking structure to critical bridge pages".to_string());
        }
    }
    if let (Some(lg), Some(_)) = (a(an, "link_graph"), a(an, "data_quality"))
        && truthy(&g(lg.get("graph_stats"), "num_edges", Value::Null))
    {
        arch.push("Optimize link distribution across site hierarchy".to_string());
    }
    if let Some(sem) = a(an, "semantic")
        && truthy(&g(sem.get("clusters"), "clusters", Value::Null))
    {
        redundancy.push("Consolidate semantically similar pages to reduce content cannibalization".to_string());
    }
    json!({
        "content_strategy": content,
        "technical_seo": seo,
        "architecture_optimization": arch,
        "redundancy_mitigation": redundancy,
    })
}

/// `generate_comprehensive_report`, given the loaded analyses and the `isoformat()` timestamp.
pub fn build(an: &Analyses, now_iso: &str) -> Value {
    json!({
        "metadata": {
            "title": "Comprehensive Website Intelligence Report",
            "generated_date": now_iso,
            "components": an.iter().map(|(k, _)| json!(k)).collect::<Vec<_>>(),
        },
        "executive_summary": executive_summary(an, now_iso),
        "data_overview": data_overview(an),
        "architecture": architecture(an),
        "semantic_analysis": semantic(an),
        "actionable_insights": insights(an),
    })
}

/// `_save_markdown_report` text.
pub fn markdown(r: &Value) -> String {
    let mut f = String::new();
    f.push_str("# Comprehensive Website Intelligence Report\n\n");
    f.push_str(&format!("**Generated:** {}\n\n", py_str(&r["metadata"]["generated_date"])));
    f.push_str("## Executive Summary\n\n### Top Insights\n\n");
    for (i, x) in list(&r["executive_summary"]["top_insights"]).iter().enumerate() {
        f.push_str(&format!("{}. {}\n", i + 1, py_str(x)));
    }
    f.push_str("\n### Top Recommendations\n\n");
    for (i, x) in list(&r["executive_summary"]["top_recommendations"]).iter().enumerate() {
        f.push_str(&format!("{}. {}\n\n", i + 1, py_str(x)));
    }
    f.push_str("## Data & Crawl Overview\n\n");
    let basic = &r["data_overview"]["basic_stats"];
    if truthy(basic) {
        f.push_str("### Basic Statistics\n\n");
        for (k, v) in basic.as_object().into_iter().flatten() {
            f.push_str(&format!("- **{k}**: {}\n", py_str(v)));
        }
        f.push('\n');
    }
    f.push_str("## Website Architecture & Link Structure\n\n");
    let arch = &r["architecture"];
    if truthy(&arch["centrality_analysis"]) {
        f.push_str("### Key Central Pages\n\n");
        let top = &arch["centrality_analysis"]["top_in_degree"];
        if truthy(top) {
            f.push_str("**Most Linked Pages (In-Degree):**\n");
            for item in list(top).iter().take(3) {
                f.push_str(&format!("- {} (links: {})\n", py_str(&item["url"]), py_str(&item["degree"])));
            }
            f.push('\n');
        }
    }
    if truthy(&arch["community_structure"]) {
        f.push_str("### Content Communities\n\n");
        f.push_str(&format!(
            "Found **{}** content communities\n\n",
            py_str(&get(&arch["community_structure"], "total_communities", json!(0)))
        ));
    }
    f.push_str("## Semantic Content Analysis\n\n");
    let sem = &r["semantic_analysis"];
    if truthy(&sem["main_topics"]) {
        f.push_str("### Main Topics\n\n");
        f.push_str(&format!(
            "Discovered **{}** main topics\n\n",
            py_str(&get(&sem["main_topics"], "total_topics", json!(0)))
        ));
    }
    if truthy(&sem["content_redundancy"]) {
        f.push_str("### Content Redundancy\n\n");
        f.push_str(&format!(
            "Found **{}** semantic clusters (similar pages)\n\n",
            py_str(&get(&sem["content_redundancy"], "total_clusters", json!(0)))
        ));
    }
    f.push_str("## Actionable Insights\n\n");
    let ins = &r["actionable_insights"];
    for (key, title) in [
        ("content_strategy", "Content Strategy"),
        ("technical_seo", "Technical SEO"),
        ("redundancy_mitigation", "Redundancy Mitigation"),
    ] {
        if truthy(&ins[key]) {
            f.push_str(&format!("### {title}\n\n"));
            for x in list(&ins[key]) {
                f.push_str(&format!("- {}\n", py_str(&x)));
            }
            f.push('\n');
        }
    }
    f
}

/// Python's `datetime.isoformat()`: microseconds are omitted when zero.
pub fn isoformat(now: chrono::DateTime<chrono::Local>) -> String {
    let micros = now.timestamp_subsec_micros();
    let base = now.format("%Y-%m-%dT%H:%M:%S").to_string();
    if micros == 0 { base } else { format!("{base}.{micros:06}") }
}

/// `save_report` + the timestamps from `run()`: writes the JSON and markdown reports into `out`.
pub fn generate(analysis_dir: &Path, out: &Path, now: chrono::DateTime<chrono::Local>) -> Result<PathBuf> {
    fs::create_dir_all(out)?;
    let an = load_results(analysis_dir);
    let report = build(&an, &isoformat(now));
    let json_path = out.join("comprehensive_intelligence_report.json");
    fs::write(&json_path, dumps_indent(&report, 2))?;
    fs::write(out.join("comprehensive_intelligence_report.md"), markdown(&report))?;
    Ok(json_path)
}
