//! Regression (run-and-use pass, 2026-12-08): method 4 writes one file per first path segment. A NUL in a path
//! made the save fail on Windows, and `con` is a device name. Both now give a writable file name.
use std::path::PathBuf;
use url_organizer::organizers::{Ctx, METHODS};
use url_organizer::records;

fn row(url: &str) -> String {
    format!(
        "{{\"schema_version\":1,\"url\":{},\"url_normalized\":{},\"depth\":0,\"parent_url\":\"\",\"fragments\":[],\"discovered_at\":1,\"queued_at\":1}}\n",
        serde_json::json!(url),
        serde_json::json!(url)
    )
}

#[test]
fn control_and_device_names_become_writable_files() {
    let dir = std::env::temp_dir().join(format!("uo-pathnames-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join("paths.jsonl");
    let body = format!(
        "{}{}{}",
        row("http://example.test/a\u{0}ctl/x"),
        row("http://example.test/con/y"),
        row("http://example.test/docs/z")
    );
    std::fs::write(&data, body).unwrap();
    let out = dir.join("out");
    let recs = records::load(&data).unwrap();
    let ctx = Ctx { config: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/global.yaml.example") };
    let method = METHODS.iter().find(|m| m.id == "method_04_by_path_structure").expect("method 4 registered");
    method.run(&ctx, &data, &out).expect("method 4 completes");
    let names: Vec<String> =
        std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(names.contains(&"a_ctl.jsonl".to_string()), "{names:?}");
    assert!(names.contains(&"_con.jsonl".to_string()), "{names:?}");
    assert!(names.contains(&"docs.jsonl".to_string()), "{names:?}");
    assert!(names.iter().all(|n| !n.contains('\u{0}')), "{names:?}");
    assert_eq!(recs.len(), 3);
}
