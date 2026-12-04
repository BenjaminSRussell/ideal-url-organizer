# Rust Migration Plan

This document describes how the URL organizer can move parts of its stack to Rust, what this branch delivers, and what stays as it is.

## Current stack

- **Python (about 12,200 lines)** is the main implementation. It covers the 21 organization methods in `src/organizers/`, the URL parser in `src/core/url_parser.py`, the crawler in `src/core/web_crawler.py` (requests and BeautifulSoup), the results store in `src/results/db.py`, the FastAPI sidecar in `server/`, and the evaluation harness in `src/eval/`.
- **Semantic and NLP work** uses sentence-transformers, torch, spaCy, gensim, scikit-learn and textblob (`requirements.txt`).
- **Reporting and visualization** uses Jinja2 templates (`src/templates/`, about 1,060 lines of HTML), matplotlib, seaborn and plotly.
- **Node.js** has one small script, `src/utils/url_cleaner.js` (about 260 lines), that does URL cleaning.
- **Tests** are pytest-based, in `tests/`.

## What converts to Rust, and why

| Component | Source | Rust target | Why |
|---|---|---|---|
| URL parsing, tracker removal, normalization, canonical form | `src/core/url_parser.py`, `url_cleaner.js` | `rust/src/canonical.rs` (this branch) | Pure logic on every URL. It is the hot path in deduplication and in every organizer. The `url` crate follows the WHATWG standard, so it replaces hand-rolled parsing. |
| Canonical deduplication (method 16) | `src/organizers/method_16_canonical_deduplication.py` | `rust/src/dedup.rs` (this branch) | Groups by canonical form. Its summary keys match the Python `summary.json`. |
| Structure-based organizers (methods 1 to 15, 17, 18, 20, 21) | `src/organizers/method_*.py` | Later phase | These are grouping and counting over records. They are good candidates for pure functions over a record type. |
| Crawler and HTTP cache | `src/core/web_crawler.py`, `src/core/http_cache.py` | Later phase: `reqwest` + `tokio` | I/O-bound and concurrency-heavy, so async Rust helps most here. |
| Results store | `src/results/db.py` | Later phase: `rusqlite` | Small, well-defined schema. |
| Local API sidecar | `server/app.py` (FastAPI) | Later phase: `axum` | Only if the sidecar needs to ship as a single binary. |
| CLI | `src/main.py` (argparse) | Later phase: `clap` | Thin wrapper once the core modules are in Rust. |

## What stays, and why

- **Embeddings, NER, topic modeling and sentiment** (sentence-transformers, torch, spaCy, gensim, textblob). The Rust ecosystem has no drop-in equivalent with comparable model support, so these stay in Python. Rust can call them over HTTP or through a subprocess if needed.
- **Charts and reports** (matplotlib, seaborn, plotly, Jinja2 templates). The output is the report itself, so Python remains the practical choice for now.
- **Eval disagreement app** (`src/eval/disagreement_app.py`). This is interactive UI and stays as it is.
- **Existing Python organizers and tests.** The migration is additive. No Python file is deleted or changed in Phase 1.

## Crate choices

- `url` 2.x: WHATWG-compliant parsing and host handling.
- `thiserror` 2: typed errors.
- `serde` 1 with derive: serializes summaries with the Python key names.
- `serde_json` (dev-dependency): checks the summary JSON shape in tests.

Planned for later phases: `reqwest` and `tokio` (crawler), `rusqlite` (results), `clap` (CLI), `axum` (sidecar), `scraper` (HTML parsing for the crawler), and `rayon` if the organizers need data parallelism.

## Phased plan

**Phase 1 (this branch, `rust-conversion`).** A standalone crate at `rust/` named `url-organizer-core`.
- `canonical.rs`: `ParsedUrl`, `Canonicalizer`, `normalize_path_encoding`, `domain_parts`, and the default tracker list from `config/global.yaml.example`.
- `dedup.rs`: `DedupReport` and `DedupSummary`, which mirror method 16.
- Tests in `rust/tests/canonical_parity.rs` and `rust/tests/dedup_parity.rs`, plus unit tests in `canonical.rs`. The first four cases mirror `tests/test_canonical_url.py`.
- Nothing else in the repository changes, apart from a `target/` entry in `.gitignore`.

**Phase 2.** Port the structure-based organizers as pure functions over a record type. Start with methods 1 to 8, which depend only on parsed URLs. Compare their output with the Python `summary.json` files on the fixtures in `tests/fixtures/`.

**Phase 3.** Port `DataLoader`, the results store and the CLI. Add a Python-versus-Rust comparison step in CI.

**Phase 4.** Port the crawler and HTTP cache to `tokio` and `reqwest`. Keep the NLP and charting stages in Python and connect them through files or HTTP.

## Build and test

```bash
cd rust
cargo build
cargo test
cargo clippy --all-targets
```

The Python behavior that the Rust tests mirror is in `tests/test_canonical_url.py`, which runs under pytest.

## Known differences from the Python parser

- Parsing follows WHATWG rules through the `url` crate, not `urllib.parse`. Edge cases such as backslashes in paths and some host forms can therefore differ.
- `urllib.parse` splits `;params` from the path. The Rust port keeps `;` as part of the path.
- Query parameters are always sorted. The Python `sort_query_params=False` option is not ported.
- Invalid URLs are returned as `CanonicalError` values and collected by `DedupReport::invalid`. The Python code would raise instead.
- The summary has one added key, `invalid_urls`.

## Risks

- **Canonical-form drift.** Any difference from `urllib` changes deduplication groups. The mitigation is to run both implementations over a large sample of real URLs before switching the pipeline over.
- **Dual maintenance.** Python and Rust will both be live during migration. Keep the phases small, and do not port a component until its parity tests pass.
- **Toolchain.** The crate was built and tested with rustc 1.97. CI needs a Rust toolchain installed before it can run the crate's tests.
- **Scope creep.** The ML and reporting stack is large and stays in Python. Treat the Rust work as core-library and I/O improvements, not a full rewrite.
