//! Regression (run-and-use pass 3, 2026-12-09): method 3 writes one file per subdomain key. An IPv6 host such as
//! `[::1]` put ':' into the key, which Windows rejects (os error 123; Python failed the same way). Names now go
//! through the method-4 sanitiser, so the run completes and the file name has no ':'.
use std::path::PathBuf;
use url_organizer::organizers::{Ctx, METHODS};

fn row(url: &str) -> String {
    format!(
        "{{\"schema_version\":1,\"url\":{},\"url_normalized\":{},\"depth\":0,\"parent_url\":\"\",\"fragments\":[],\"discovered_at\":1,\"queued_at\":1}}\n",
        serde_json::json!(url),
        serde_json::json!(url)
    )
}

#[test]
fn ipv6_host_subdomain_writes_a_valid_file() {
    let dir = std::env::temp_dir().join(format!("uo-subdomain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("hosts.jsonl");
    std::fs::write(&data, format!("{}{}", row("http://[::1]:8080/a"), row("http://www.example.com/b"))).unwrap();
    let out = dir.join("out");
    let ctx = Ctx { config: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/global.yaml.example") };
    let method = METHODS.iter().find(|m| m.id == "method_03_by_subdomain").expect("method 3 registered");
    method.run(&ctx, &data, &out).expect("method 3 completes on an IPv6 host");
    let names: Vec<String> =
        std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().all(|n| !n.contains(':')), "{names:?}");
    assert!(names.contains(&"www.jsonl".to_string()), "{names:?}");
}
