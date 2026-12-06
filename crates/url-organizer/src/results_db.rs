//! Port of `src/results/db.py`: the SQLite sink for method assignments (`--run-db`).
//! Same schema and the same SQL as the Python `ResultsDB`; timestamps come from SQLite as before.
use crate::pyjson::dumps;
use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::Value;
use std::{fs, path::Path};

/// `SCHEMA` in `src/results/db.py`, verbatim.
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS urls (
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL UNIQUE,
    url_normalized TEXT,
    created_at TEXT DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS method_assignments (
    id INTEGER PRIMARY KEY,
    method_id TEXT NOT NULL,
    url_id INTEGER NOT NULL REFERENCES urls(id) ON DELETE CASCADE,
    label TEXT,
    payload_json TEXT,
    run_id TEXT,
    created_at TEXT DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_ma_method ON method_assignments(method_id);
CREATE INDEX IF NOT EXISTS idx_ma_url ON method_assignments(url_id);
CREATE TABLE IF NOT EXISTS crawl_content (
    id INTEGER PRIMARY KEY,
    url_id INTEGER NOT NULL REFERENCES urls(id) ON DELETE CASCADE,
    title TEXT,
    text TEXT,
    status_code INTEGER,
    fetched_at TEXT DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS embeddings (
    id INTEGER PRIMARY KEY,
    url_id INTEGER NOT NULL REFERENCES urls(id) ON DELETE CASCADE,
    model TEXT,
    dim INTEGER,
    vector_json TEXT,
    created_at TEXT DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS runs (
    id TEXT PRIMARY KEY,
    started_at TEXT,
    finished_at TEXT,
    methods_json TEXT,
    status TEXT
);
"#;

pub struct ResultsDb {
    conn: Connection,
}

impl ResultsDb {
    /// `ResultsDB(path)`: creates the parent directory, opens the file and applies the schema.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// `upsert_url`: insert or refresh the URL row and return its id. An empty or missing
    /// normalized form falls back to the URL itself (Python `url_normalized or url`).
    pub fn upsert_url(&self, url: &str, url_normalized: Option<&str>) -> Result<i64> {
        let norm = url_normalized.filter(|s| !s.is_empty()).unwrap_or(url);
        self.conn.execute(
            "INSERT INTO urls(url, url_normalized) VALUES (?1, ?2) \
             ON CONFLICT(url) DO UPDATE SET url_normalized=COALESCE(excluded.url_normalized, urls.url_normalized)",
            params![url, norm],
        )?;
        Ok(self.conn.query_row("SELECT id FROM urls WHERE url=?1", params![url], |r| r.get(0))?)
    }

    /// `add_assignment`: one method/label/payload row for a URL. The payload is `json.dumps(payload)`.
    pub fn add_assignment(
        &self,
        method_id: &str,
        url: &str,
        label: Option<&str>,
        payload: Option<&Value>,
        run_id: Option<&str>,
        url_normalized: Option<&str>,
    ) -> Result<()> {
        let uid = self.upsert_url(url, url_normalized)?;
        let payload_json = payload.map(dumps);
        self.conn.execute(
            "INSERT INTO method_assignments(method_id, url_id, label, payload_json, run_id) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![method_id, uid, label, payload_json, run_id],
        )?;
        Ok(())
    }

    /// `start_run`: record the run with its requested methods as a JSON list.
    pub fn start_run(&self, run_id: &str, methods: &[String]) -> Result<()> {
        let methods_json = dumps(&Value::Array(methods.iter().map(|m| Value::String(m.clone())).collect()));
        self.conn.execute(
            "INSERT OR REPLACE INTO runs(id, started_at, methods_json, status) \
             VALUES (?1, datetime('now'), ?2, 'running')",
            params![run_id, methods_json],
        )?;
        Ok(())
    }

    /// `finish_run`: stamp the end time and final status.
    pub fn finish_run(&self, run_id: &str, status: &str) -> Result<()> {
        self.conn
            .execute("UPDATE runs SET finished_at=datetime('now'), status=?1 WHERE id=?2", params![status, run_id])?;
        Ok(())
    }

    /// `count_assignments()`: all rows in `method_assignments`.
    pub fn count_assignments(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM method_assignments", [], |r| r.get(0))?)
    }
}
