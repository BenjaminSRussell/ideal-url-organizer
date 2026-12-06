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
    /// Run a specific organization method
    #[arg(long)]
    method: Option<String>,
    /// List all available methods
    #[arg(long)]
    list: bool,
    /// Parity helper: emit one JSON line of parse/canonical results per input record
    #[arg(long, value_name = "URLS_JSONL")]
    probe: Option<PathBuf>,
    /// Analyzer to run over --data, writing its report into --out: data-quality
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
    #[arg(long, default_value = "data/results/methods")]
    out: PathBuf,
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
    match m.run(&ctx, &cli.data, &cli.out.join(m.id)) {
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
        let p = url_organizer::report_comprehensive::generate(&cli.analysis_dir, &cli.out, now)?;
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
        &cli.out,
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
            analyzers::save_data_quality(&analysis, &cli.out)?;
            println!("Data quality report written to {}", cli.out.display());
            Ok(0)
        }
        other => {
            eprintln!("Error: Unknown analyzer '{other}' (available: data-quality)");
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
            match m.run(pages, &cli.out.join(m.id)) {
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
        println!("\nRunning all organization methods");
        let mut ok = 0;
        for m in METHODS {
            if run(&cli, m.id) {
                ok += 1;
            }
        }
        println!("\nCompleted {ok}/{} methods", METHODS.len());
        return Ok(if ok == METHODS.len() { 0 } else { 1 });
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
