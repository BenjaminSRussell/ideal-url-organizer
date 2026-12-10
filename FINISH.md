# FINISH: ideal-url-organizer

Worktree: `E:\Github\_wt\uo-scratch-run`, branch `rust/run-and-use-fixes` (base `d687e63`, PR #23 head).
Sources: `HANDOFF.md` rows for ideal-url-organizer, `DECISIONS_FOR_REVIEW.md` "ideal-url-organizer (PR 23)" and pending entries, `_handoff/ideal-url-organizer.md`.
Status key: TODO = mine to do, OWNER = needs a decision or download from the owner, DONE = proven locally.

## Open PRs, in merge order
1. PR #23 `rust/convert` -> `main` (head d687e63, CI green on every job). Merge first; owner merges. OWNER.
2. This branch `rust/run-and-use-fixes` (11 commits on top of d687e63, latest 8540373). Push and PR are OWNER-only. Merge after #23.

## Not in Rust, or not verified
1. NER topics not ported. OWNER: decided 2026-12-09, no download, stays Python.
2. Sentiment topics not ported. OWNER: decided 2026-12-09 (DECISIONS, sentiment/LDA/ChartGenerator); needs TextBlob data, no oracle.
3. LDA topics not ported. OWNER: decided 2026-12-09 (learned sklearn model, not byte-reproducible here).
4. Real MiniLM embedding model: Rust uses the stub embedder only. OWNER: decided 2026-12-09, keep the stub.
5. Community ties: DONE in 9ed052e. Lowest node-id tie-break, communities emitted, documented in DECISIONS.
6. `advanced_analytics` `images` bug: DONE in b5ce49d. Rust analyses non-empty page lists, image_count 0; Python bug documented.
7. `--analyze link-graph` null titles: DONE in 7cb55b4. Empty title written; Python bug documented.
8. ChartGenerator (matplotlib) stays Python: decided 2026-12-09, out of scope (not pure logic).
9. Blocked pending entries (2026-12-05): superseded by the ported modules in HANDOFF (link_graph incl. GEXF, advanced_analytics, semantic_analyzer with stub embedder). Remaining model-bound pieces are items 1 to 4 above. DONE (superseded).
10. Pedantic lint sweep: deferred, owner-optional (not a correctness item; logged 2026-12-09).
11. Linux/ARM check (Pi): `cargo test --workspace` queued under ~/pi.lock on 9ed052e (log ~/work/uo2.log on the Pi). Pending result.
12. Flag-on crawl on the iMac (macOS check): not run. TODO.

## Proven locally so far
- iMac (macOS, 2026-12-09): `cargo test --workspace` on 9ed052e, exit 0 (all suites green; includes the three burn-down fixes).
- Windows PC: `cargo test` green, parity 7,754 URLs byte-identical across 21 methods (from PR #23 CI and local runs).
