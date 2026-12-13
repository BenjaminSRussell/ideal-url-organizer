# Rust port status

`crates/url-organizer` is a Rust port of the URL-organizer **core**. The Python implementation is kept as the
parity oracle until the remaining pieces below are ported.

## Ported and proven (CI: `.github/workflows/rust.yml`)

| Python | Rust |
|---|---|
| `src/core/url_parser.py` + the `urllib.parse` behaviour it relies on | `parser.rs`, `urlparse.rs` |
| `src/core/data_loader.py` (JSONL load / URLRecord) | `records.rs` |
| `src/core/config.py` (`tracker_params`) | `config.rs` |
| `src/organizers/method_01..21` | `organizers.rs` |
| `src/main.py --list / --method / --all` | `main.rs` (`clap`) |
| `json.dumps` byte-exact output | `pyjson.rs` |

Proof: `tests/parity/run_parity.py` runs the original Python and the Rust binary on a deterministic corpus of
~7.7k tricky URLs (IDN, unicode, ports incl. invalid, IPv6, userinfo, query order/dups, fragments,
percent-encoding, `;params`, control characters, very long paths) and requires byte-identical per-URL parse /
canonical output, identical per-method success/failure, and byte-identical output files for all 21 methods
(also under a non-UTC `TZ` on Linux CI; locally on Windows both runtimes use the system zone). `tests/e2e.sh` runs the built binary on real input with its default paths.

The `url` crate (WHATWG) is **not** used for canonicalisation: the Python output is defined by `urllib.parse`
(it keeps IDN hosts un-punycoded, keeps userinfo-free netloc rebuilding, etc.), so identical output requires
re-implementing urllib's rules. The `url` crate is used in tests as an independent cross-check.

## Intentional differences

* Exit code is non-zero when a method fails (Python always exited 0).
* The crawler skips an unparseable `<a href>` (for example `http://[::1`) with a stderr note and keeps the page's other links; `web_crawler.py` lets urljoin's `ValueError` escape and aborts the whole crawl.
* Only `--list`, `--method`, `--all` exist (plus `--data/--out/--config` path overrides and `--probe` for parity).

## NOT ported yet (Python stays; PR is therefore not "done")

`src/core/web_crawler.py`, `http_cache.py`, `advanced_extraction.py`, `logger.py`; all of `src/analyzers/`,
`src/visualizers/`, `src/generators/` (HTML/report/charts); organizer methods 22-25 and the embedder stubs;
`src/organizers/registry.py` + METHODS.md drift check; `src/results/` (sqlite runner); `src/eval/`;
`src/export/` + `scripts/`; `server/` (FastAPI aggregator/jobs); the `--analyze/--advanced/--visualize/
--unified-report/--full/--run-db/--evaluate` CLI modes; the Python tests for those parts.

## Known unverified edge cases

* Lone UTF-16 surrogates in input URLs (valid in Python `str`, impossible in Rust `String`).
* Input records whose `url`/`depth`/`parent_url` have non-string/non-integer types (Rust rejects at load).
* `tree` depth > Python's recursion limit (Python fails, Rust succeeds).
* Parity is pinned to the newest CPython 3.11 patch `urllib` (includes the bracketed-host and `urlunsplit` fixes; older 3.11.x such as 3.11.9 differ on a few IPv6-bracket and `//`-path URLs).
* `cargo audit` runs in CI only.
* CPython 3.12.x `urlunsplit` differs from 3.11.18 for a scheme-with-empty-netloc URL such as `https:example.com` (3.12: `https:example.com`; 3.11.18 and this port: `https:///example.com`). Parity is verified against 3.11 only; 3.12 shows exactly that one URL (probe) and the 3 method_16 files that contain it.
