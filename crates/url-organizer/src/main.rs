use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use url_organizer::organizers::{Ctx, METHODS};
use url_organizer::page_organizers::PAGE_METHODS;

#[derive(Parser)]
#[command(name = "url-organizer", about = "URL Organizer (Rust port): runs the 21 URL organization methods")]
struct Cli {
    /// Run all organization methods
    #[arg(long)]
    all: bool,
    /// Full pipeline: analysis, advanced, all methods, visualizations, unified report
    #[arg(long)]
    full: bool,
    /// Advanced analysis (comprehensive report runs; blocked analyzers are reported)
    #[arg(long)]
    advanced: bool,
    /// Visualizations (ChartGenerator is not ported yet; exits 2)
    #[arg(long)]
    visualize: bool,
    /// Unified HTML report with the Python defaults (same as --report unified)
    #[arg(long)]
    unified_report: bool,
    /// Run a specific organization method
    #[arg(long)]
    method: Option<String>,
    /// List all available methods
    #[arg(long)]
    list: bool,
    /// Parity helper: emit one JSON line of parse/canonical results per input record
    #[arg(long, value_name = "URLS_JSONL")]
    probe: Option<PathBuf>,
    /// Analyzer to run, writing its report into --out: data-quality (--data), link-graph,
    /// advanced-analytics and semantic (--pages; semantic uses the stub embedder)
    #[arg(long, value_name = "NAME")]
    analyze: Option<String>,
    /// Report to generate from the analysis JSON: unified
    #[arg(long, value_name = "NAME")]
    report: Option<String>,
    /// Analysis results directory (for --report)
    #[arg(long, default_value = "data/results/analysis")]
    analysis_dir: PathBuf,
    /// Visualizations directory (for --report)
    #[arg(long, default_value = "data/results/visualizations")]
    viz_dir: PathBuf,
    /// Templates directory (for --report)
    #[arg(long, default_value = "src/templates")]
    template_dir: PathBuf,
    /// Page-level methods (22-24) over a JSONL of PageContent rows; writes to --out
    #[arg(long, value_name = "PAGES_JSONL")]
    pages: Option<PathBuf>,
    /// JSONL input (default: data/raw/urls.jsonl)
    #[arg(long, default_value = "data/raw/urls.jsonl")]
    data: PathBuf,
    /// Output root (default: data/results/methods)
    #[arg(long)]
    out: Option<PathBuf>,
    /// YAML config providing url_parsing.tracker_params (default: config/global.yaml)
    #[arg(long, default_value = "config/global.yaml")]
    config: PathBuf,
    /// Crawl the URLs listed one per line in this file (WebCrawler.fetch); writes --crawl-out
    #[arg(long, value_name = "URLS_TXT")]
    crawl: Option<PathBuf>,
    /// Crawl output: a JSON object mapping URL -> PageContent dict (default: data/results/crawl/pages.json)
    #[arg(long, default_value = "data/results/crawl/pages.json")]
    crawl_out: PathBuf,
    /// HTTP cache root for --crawl (default: data/cache/http)
    #[arg(long, default_value = "data/cache/http")]
    cache_dir: PathBuf,
    /// Disable the HTTP cache for --crawl
    #[arg(long)]
    no_cache: bool,
    /// Seconds to wait between requests for --crawl
    #[arg(long, default_value_t = 1.0)]
    delay: f64,
    /// Request timeout in seconds for --crawl
    #[arg(long, default_value_t = 10)]
    timeout: u64,
    /// Retries on 429/5xx and connection errors for --crawl
    #[arg(long, default_value_t = 3)]
    max_retries: u32,
    /// Serve the sidecar API (axum port of server/app.py) on this address, e.g. 127.0.0.1:8000
    #[arg(long, value_name = "ADDR")]
    serve: Option<String>,
    /// Sidecar: per-site results directory (default: data/results_by_site)
    #[arg(long, default_value = "data/results_by_site")]
    results_dir: PathBuf,
    /// Sidecar: crawl job directory (default: server/jobs)
    #[arg(long, default_value = "server/jobs")]
    jobs_dir: PathBuf,
    /// Sidecar: YAML config with rust_sitemapper_repo (default: server/config.yaml)
    #[arg(long, default_value = "server/config.yaml")]
    server_config: PathBuf,
    /// Sidecar: repo root used as the working directory for the import script (default: .)
    #[arg(long, default_value = ".")]
    repo_root: PathBuf,
    /// Parity helper: print the sidecar aggregate and job statuses as JSON
    #[arg(long)]
    sidecar_dump: bool,
    /// Parity helper: JSON object pid -> bool used instead of real process probes for --sidecar-dump
    #[arg(long, value_name = "JSON")]
    sidecar_liveness: Option<PathBuf>,
    /// Export organized buckets as seed JSONL (organize export-seeds)
    #[arg(long)]
    export_seeds: bool,
    /// Method label stored on each seed row (for --export-seeds)
    #[arg(long)]
    seeds_method: Option<String>,
    /// Organized JSON input ({bucket: [pages]} or {"buckets": ...}) for --export-seeds
    #[arg(long, value_name = "JSON")]
    seeds_input: Option<PathBuf>,
    /// Seeds JSONL output for --export-seeds
    #[arg(long, value_name = "JSONL")]
    seeds_out: Option<PathBuf>,
    /// Print the seed schema and exit (for --export-seeds)
    #[arg(long)]
    seeds_schema: bool,
    /// Print docs/METHODS.md content for the organizer registry
    #[arg(long)]
    methods_md: bool,
    /// Print the organizer registry as JSON
    #[arg(long)]
    methods_json: bool,
    /// Write docs/METHODS.md (prints its path)
    #[arg(long)]
    write_methods_md: bool,
    /// Fail if docs/METHODS.md has drifted from the organizers
    #[arg(long)]
    check_methods_md: bool,
    /// Run organizers into the SQLite results DB (`main.py --run-db`)
    #[arg(long)]
    run_db: bool,
    /// --run-db: URL list, one per line (`#` lines skipped)
    #[arg(long)]
    urls_file: Option<PathBuf>,
    /// --run-db: comma-separated runner methods, or `all`
    #[arg(long, default_value = "method_01_by_domain,method_02_by_depth")]
    run_methods: String,
    /// --run-db: SQLite results DB path
    #[arg(long, default_value = "data/results/results.db")]
    results_db: PathBuf,
    /// --run-db: keep only the first N methods (0 = no cap)
    #[arg(long, default_value_t = 0)]
    limit_methods: usize,
    /// --run-db: write method outputs under data/tmp instead of data/results
    #[arg(long)]
    no_export_fs: bool,
    /// Evaluate method labels against a golden set (`src/eval/harness.py`)
    #[arg(long)]
    evaluate: bool,
    /// --evaluate: golden JSONL
    #[arg(long, default_value = "tests/fixtures/urls.jsonl")]
    eval_golden: PathBuf,
    /// --evaluate: method to score, repeatable (`all` = every harness method)
    #[arg(long = "eval-method")]
    eval_method: Vec<String>,
    /// --evaluate: SQLite output
    #[arg(long, default_value = "data/processed/eval.sqlite")]
    eval_db: PathBuf,
    /// --evaluate: HTML disagreement explorer output
    #[arg(long, default_value = "data/processed/disagreement.html")]
    eval_html: PathBuf,
    /// --evaluate: also write the report as JSON
    #[arg(long)]
    eval_json_out: Option<PathBuf>,
    /// --evaluate: exit 1 when the primary method's accuracy is below this
    #[arg(long, default_value_t = 0.99)]
    evaluate_fail_under: f64,
}

fn crawl(cli: &Cli, urls_file: &std::path::Path) -> Result<i32> {
    use url_organizer::crawl::{Cache, Config, Crawler, DEFAULT_USER_AGENT, crawl_all};
    let text = std::fs::read_to_string(urls_file)?;
    let urls: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    let cache = if cli.no_cache { None } else { Some(Cache::new(&cli.cache_dir)?) };
    let mut crawler = Crawler::new(Config {
        timeout_s: cli.timeout,
        max_retries: cli.max_retries,
        delay_s: cli.delay,
        user_agent: DEFAULT_USER_AGENT.to_string(),
        cache,
    });
    let results = crawl_all(&mut crawler, &urls)?;
    println!("\nSuccessfully fetched {}/{} pages", results.len(), urls.len());
    let obj: serde_json::Map<String, serde_json::Value> =
        results.into_iter().map(|(k, v)| (k, serde_json::Value::Object(v))).collect();
    if let Some(parent) = cli.crawl_out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&cli.crawl_out, url_organizer::pyjson::dumps_indent(&serde_json::Value::Object(obj), 2))?;
    Ok(0)
}

fn run(cli: &Cli, id: &str) -> bool {
    let Some(m) = METHODS.iter().find(|m| m.id == id) else {
        eprintln!("Error: Unknown method '{id}'");
        println!("Available methods: {}", METHODS.iter().map(|m| m.id).collect::<Vec<_>>().join(", "));
        return false;
    };
    println!("\n{}", m.description);
    let ctx = Ctx { config: cli.config.clone() };
    match m.run(&ctx, &cli.data, &out_root(cli, "data/results/methods").join(m.id)) {
        Ok(_) => {
            println!("Completed successfully");
            true
        }
        Err(e) => {
            println!("Error: {e:#}");
            false
        }
    }
}

fn report(cli: &Cli, name: &str) -> Result<i32> {
    use url_organizer::report_unified;
    let now = chrono::Local::now();
    if name == "comprehensive" {
        let p = url_organizer::report_comprehensive::generate(
            &cli.analysis_dir,
            &out_root(cli, "data/results/reports"),
            now,
        )?;
        println!("Comprehensive report saved to: {}", p.display());
        return Ok(0);
    }
    if name != "unified" {
        eprintln!("Error: Unknown report '{name}' (available: unified, comprehensive)");
        return Ok(1);
    }
    let out = report_unified::generate(
        &cli.analysis_dir,
        &cli.viz_dir,
        &cli.template_dir,
        &out_root(cli, "data/results/unified_reports"),
        &now.format("%Y-%m-%d %H:%M:%S").to_string(),
        &now.format("%Y%m%d_%H%M%S").to_string(),
    )?;
    match out {
        Some(p) => {
            println!("Report saved to: {}", p.display());
            Ok(0)
        }
        None => {
            println!("No analysis data found (or template missing). Run analyzers first.");
            Ok(1)
        }
    }
}

fn analyze(cli: &Cli, name: &str) -> Result<i32> {
    use url_organizer::{analyzers, parser::UrlParser, records};
    match name {
        "data-quality" => {
            let recs = records::load(&cli.data)?;
            let analysis = analyzers::analyze_data_quality(&recs, &UrlParser::new(&[]))?;
            let out = out_root(cli, "data/results/analysis");
            analyzers::save_data_quality(&analysis, &out)?;
            println!("Data quality report written to {}", out.display());
            Ok(0)
        }
        "link-graph" => {
            let pages = url_organizer::page::load(
                cli.pages.as_deref().unwrap_or(std::path::Path::new("data/crawled/pages.jsonl")),
            )?;
            let out = out_root(cli, "data/results/analysis/link_graph");
            std::fs::create_dir_all(&out)?;
            url_organizer::link_graph::run(&pages, &out)?;
            println!("Link graph analysis written to {}", out.display());
            Ok(0)
        }
        "advanced-analytics" => {
            let pages = url_organizer::page::load_lenient(
                cli.pages.as_deref().unwrap_or(std::path::Path::new("data/crawled/pages.jsonl")),
            )?;
            let recs = records::load(&cli.data)?;
            let out = out_root(cli, "data/results/analysis/advanced");
            url_organizer::advanced_analytics::run(&pages, &recs, &out)?;
            println!("Advanced analytics written to {}", out.display());
            Ok(0)
        }
        "semantic" => {
            // Stub embedder only: the output says model "stub", not the MiniLM model Python uses.
            let pages = url_organizer::page::load_lenient(
                cli.pages.as_deref().unwrap_or(std::path::Path::new("data/crawled/pages.jsonl")),
            )?;
            let out = out_root(cli, "data/results/analysis/semantic");
            let embedder = url_organizer::semantic_cluster::StubEmbedder::default();
            url_organizer::semantic_analyzer::run(&pages, &embedder, "stub", &out)?;
            println!("Semantic analysis (stub embedder) written to {}", out.display());
            Ok(0)
        }
        other => {
            eprintln!(
                "Error: Unknown analyzer '{other}' (available: data-quality, link-graph, advanced-analytics, semantic)"
            );
            Ok(1)
        }
    }
}

fn sidecar_liveness(path: Option<&std::path::Path>) -> Result<Box<dyn Fn(u32) -> bool + Send + Sync>> {
    match path {
        None => Ok(Box::new(url_organizer::sidecar::jobs::is_pid_alive)),
        Some(p) => {
            let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(p)?)?;
            Ok(Box::new(move |pid| map.get(&pid.to_string()).and_then(serde_json::Value::as_bool).unwrap_or(false)))
        }
    }
}

fn sidecar_dump(cli: &Cli) -> Result<i32> {
    use url_organizer::sidecar::{aggregator, jobs};
    let liveness = sidecar_liveness(cli.sidecar_liveness.as_deref())?;
    let procs = std::sync::Mutex::new(std::collections::HashMap::new());
    let aggregate = aggregator::aggregate_all(&cli.results_dir).map_err(|e| anyhow::anyhow!("{e}"))?;
    let listed = jobs::list_jobs(&cli.jobs_dir, &procs, liveness.as_ref()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let out = serde_json::json!({ "aggregate": aggregate, "jobs": listed });
    println!("{}", url_organizer::pyjson::dumps_indent(&out, 2));
    Ok(0)
}

fn serve(cli: &Cli, addr: &str) -> Result<i32> {
    use url_organizer::sidecar::{AppState, router};
    let state =
        AppState::new(cli.results_dir.clone(), cli.jobs_dir.clone(), cli.server_config.clone(), cli.repo_root.clone());
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        println!("sidecar listening on http://{addr}");
        axum::serve(listener, router(state)).await?;
        Ok::<(), anyhow::Error>(())
    })?;
    Ok(0)
}

/// Output root for a mode: `--out` if given, otherwise the Python default for that mode.
fn out_root(cli: &Cli, default: &str) -> PathBuf {
    cli.out.clone().unwrap_or_else(|| PathBuf::from(default))
}

/// Steps the Rust port does not implement yet. Each is reported explicitly and makes the run exit 2.
const BLOCKED_SEMANTIC: &str = "semantic analysis with the sentence-transformers model (Rust has the stub embedder only; spaCy NER, TextBlob sentiment and LDA topics not ported)";
const BLOCKED_CHARTS: &str = "visualizations (ChartGenerator not ported)";

/// `run_all_methods`: every method, then the success count and the failed list.
fn run_all(cli: &Cli) -> i32 {
    println!(
        "
Running all organization methods"
    );
    let start = std::time::Instant::now();
    let mut failed: Vec<&str> = Vec::new();
    for m in METHODS {
        if !run(cli, m.id) {
            failed.push(m.id);
        }
    }
    let ok = METHODS.len() - failed.len();
    println!(
        "
Completed {ok}/{} methods in {:.2}s",
        METHODS.len(),
        start.elapsed().as_secs_f64()
    );
    if !failed.is_empty() {
        println!(
            "
Failed methods:"
        );
        for id in &failed {
            println!("  {id}");
        }
        return 1;
    }
    0
}

/// `run_advanced_analysis`: link graph and semantic steps run only when crawled pages exist.
fn advanced(cli: &Cli) -> Result<i32> {
    println!(
        "
Running advanced analysis"
    );
    let pages = std::path::Path::new("data/crawled/pages.jsonl");
    let has_pages = std::fs::read_to_string(pages).map(|t| t.lines().any(|l| !l.trim().is_empty())).unwrap_or(false);
    let mut blocked: Vec<&str> = Vec::new();
    if has_pages {
        println!(
            "
  [1/4] Link Graph Analysis"
        );
        analyze(cli, "link-graph")?;
        println!(
            "
  [2/4] Semantic Analysis"
        );
        println!("    BLOCKED: {BLOCKED_SEMANTIC}");
        blocked.push(BLOCKED_SEMANTIC);
    }
    println!(
        "
  [3/4] Advanced Analytics"
    );
    // Python catches errors here and carries on to the report, so a failure is reported and the run exits non-zero.
    if let Err(e) = analyze(cli, "advanced-analytics") {
        println!("    Error: {e}");
        blocked.push("advanced analytics failed");
    }
    println!(
        "
  [4/4] Generating Comprehensive Report"
    );
    let code = report(cli, "comprehensive")?;
    Ok(if blocked.is_empty() { code } else { 2 })
}

/// `run_visualization`: not ported, reported as blocked.
fn visualize() -> i32 {
    println!(
        "
Generating visualizations"
    );
    println!("  BLOCKED: {BLOCKED_CHARTS}");
    2
}

/// `run_unified_report`: the unified HTML report with the Python default directories.
fn unified(cli: &Cli) -> Result<i32> {
    println!(
        "
Generating unified HTML report"
    );
    let code = report(cli, "unified")?;
    if code == 0 {
        let latest = out_root(cli, "data/results/unified_reports").join("unified_report_latest.html");
        let abs = std::path::absolute(&latest).unwrap_or(latest);
        println!(
            "
[+] Unified report generated successfully"
        );
        println!("[+] Open in browser: file://{}", abs.display());
    } else {
        println!(
            "
[-] Failed to generate unified report"
        );
    }
    Ok(code)
}

/// `run_full_pipeline`: every step in order. A blocked step makes the whole run exit 2, after the others ran.
fn full(cli: &Cli) -> Result<i32> {
    println!(
        "
Full pipeline: analysis, advanced analytics, methods, visualization, and unified report"
    );
    let start = std::time::Instant::now();
    println!(
        "
Running data quality analysis"
    );
    let analysis = analyze(cli, "data-quality")?;
    let adv = advanced(cli)?;
    let methods = run_all(cli);
    let charts = visualize();
    let uni = unified(cli)?;
    println!(
        "
Pipeline complete in {:.2}s",
        start.elapsed().as_secs_f64()
    );
    println!("Results: {}", std::path::absolute("data/results").unwrap_or_default().display());
    let codes = [analysis, adv, methods, charts, uni];
    Ok(if codes.contains(&2) { 2 } else { codes.into_iter().max().unwrap_or(0) })
}

fn export_seeds(cli: &Cli) -> Result<i32> {
    use url_organizer::export_seeds::{SEED_SCHEMA_DOC, load_organized_json, seeds_from_organized, write_seeds_jsonl};
    if cli.seeds_schema {
        println!("{SEED_SCHEMA_DOC}");
        return Ok(0);
    }
    let (Some(method), Some(input), Some(out)) = (&cli.seeds_method, &cli.seeds_input, &cli.seeds_out) else {
        eprintln!("Error: --seeds-method, --seeds-input and --seeds-out are required");
        return Ok(2);
    };
    let organized = load_organized_json(input)?;
    let rows = seeds_from_organized(&organized, method)?;
    let n = write_seeds_jsonl(&rows, out)?;
    println!("Wrote {n} seeds to {}", out.display());
    Ok(0)
}

fn methods_registry(cli: &Cli) -> Result<Option<i32>> {
    use url_organizer::registry;
    let root = &cli.repo_root;
    if cli.methods_md {
        println!("{}", registry::render_methods_md(&registry::discover_methods(root)));
        return Ok(Some(0));
    }
    if cli.methods_json {
        let methods = registry::discover_methods(root);
        println!("{}", url_organizer::pyjson::dumps_indent(&serde_json::to_value(&methods)?, 2));
        return Ok(Some(0));
    }
    if cli.write_methods_md {
        println!("{}", std::path::absolute(registry::write_methods_md(root)?)?.display());
        return Ok(Some(0));
    }
    if cli.check_methods_md {
        return Ok(Some(registry::check_methods_md(root)));
    }
    Ok(None)
}

fn real_main() -> Result<i32> {
    let cli = Cli::parse();
    if let Some(p) = &cli.probe {
        return probe(p);
    }
    if let Some(name) = &cli.report {
        return report(&cli, name);
    }
    if let Some(name) = &cli.analyze {
        return analyze(&cli, name);
    }
    if let Some(addr) = &cli.serve {
        return serve(&cli, addr);
    }
    if cli.sidecar_dump {
        return sidecar_dump(&cli);
    }
    if cli.run_db {
        let Some(urls_file) = &cli.urls_file else {
            println!("--urls-file required with --run-db");
            return Ok(0);
        };
        return url_organizer::results_runner::run_db_cli(
            urls_file,
            &cli.run_methods,
            &cli.results_db,
            cli.limit_methods,
            &cli.repo_root,
            !cli.no_export_fs,
        );
    }
    if cli.evaluate {
        return url_organizer::eval_harness::run_eval(&url_organizer::eval_harness::EvalOptions {
            golden: &cli.eval_golden,
            methods: &cli.eval_method,
            db: &cli.eval_db,
            html: &cli.eval_html,
            json_out: cli.eval_json_out.as_deref(),
            fail_under: cli.evaluate_fail_under,
        });
    }
    if cli.export_seeds || cli.seeds_schema {
        return export_seeds(&cli);
    }
    if let Some(code) = methods_registry(&cli)? {
        return Ok(code);
    }
    if cli.full {
        return full(&cli);
    }
    if cli.advanced {
        return advanced(&cli);
    }
    if cli.visualize {
        return Ok(visualize());
    }
    if cli.unified_report {
        return unified(&cli);
    }
    if let Some(urls_file) = &cli.crawl {
        return crawl(&cli, urls_file);
    }
    if let Some(pages) = &cli.pages {
        let mut ok = 0;
        for m in PAGE_METHODS {
            println!(
                "
{}",
                m.description
            );
            match m.run(pages, &out_root(&cli, "data/results/methods").join(m.id)) {
                Ok(_) => {
                    println!("Completed successfully");
                    ok += 1;
                }
                Err(e) => println!("Error: {e:#}"),
            }
        }
        println!(
            "
Completed {ok}/{} page methods",
            PAGE_METHODS.len()
        );
        return Ok(if ok == PAGE_METHODS.len() { 0 } else { 1 });
    }
    if cli.list {
        println!("\nAvailable organization methods:");
        for m in METHODS {
            println!("  {}: {}", m.id, m.description);
        }
        println!("\nTotal: {} methods", METHODS.len());
        return Ok(0);
    }
    if cli.all {
        return Ok(run_all(&cli));
    }
    if let Some(id) = &cli.method {
        return Ok(if run(&cli, id) { 0 } else { 1 });
    }
    use clap::CommandFactory;
    Cli::command().print_help()?;
    Ok(0)
}

fn main() -> Result<()> {
    // build_node recursion is as deep as the URL parent chain
    let h = std::thread::Builder::new().stack_size(512 << 20).spawn(real_main)?;
    let code = h.join().map_err(|_| anyhow::anyhow!("worker panicked"))??;
    std::process::exit(code);
}

fn probe(path: &std::path::Path) -> Result<i32> {
    use serde_json::{Value, json};
    use url_organizer::{parser::UrlParser, pyjson::dumps};
    let p = UrlParser::new(&["utm_source".to_string(), "fbclid".to_string()]);
    for line in std::fs::read_to_string(path)?.lines() {
        let v: Value = serde_json::from_str(line)?;
        let url = v["url"].as_str().unwrap_or_default();
        let r = (|| -> Result<Value> {
            let pu = p.parse(url)?;
            let c = p.extract_components(url)?;
            let (a, b, d) = p.get_domain_parts(url)?;
            Ok(json!({"url": url,
                "parsed": [pu.scheme, pu.netloc, pu.hostname, pu.port, pu.path, pu.params, pu.query,
                    pu.query_dict.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(), pu.fragment],
                "canonical": p.get_canonical_url(url)?,
                "components": [c.path_segments, c.path_depth],
                "domain_parts": [a, b, d]}))
        })();
        println!("{}", dumps(&r.unwrap_or_else(|_| json!({"url": url, "error": true}))));
    }
    Ok(0)
}
