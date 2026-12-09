# FINISH: ideal-url-organizer

Worktree: `E:\Github\_wt\uo-scratch-run`, branch `rust/run-and-use-fixes` (base `d687e63`, PR #23 head).
Sources: `HANDOFF.md` rows for ideal-url-organizer, `DECISIONS_FOR_REVIEW.md` "ideal-url-organizer (PR 23)" and pending entries, `_handoff/ideal-url-organizer.md`.
Status key: TODO = mine to do, OWNER = needs a decision or download from the owner, DONE = proven locally.

## Open PRs, in merge order
1. PR #23 `rust/convert` -> `main` (head d687e63, CI green on every job). Merge first; owner merges. OWNER.
2. This branch `rust/run-and-use-fixes` (11 commits on top of d687e63, latest 8540373). Push and PR are OWNER-only. Merge after #23.

## Not in Rust, or not verified
1. NER topics not ported. TODO (needs the NER model weights: OWNER for the download).
2. Sentiment topics not ported. TODO.
3. LDA topics not ported. TODO.
4. Real MiniLM embedding model: Rust uses the stub embedder only. OWNER (model download).
5. Community-tie partition (Python-only). OWNER (decision).
6. `advanced_analytics` `images` bug: reproduced in Rust for parity. OWNER (decision: fix or keep).
7. `--analyze link-graph` fails on null titles (logged owner decision). OWNER.
8. ChartGenerator (matplotlib) stays Python. Logged; OWNER to confirm it is out of scope.
9. The networkx / sklearn / spaCy blocked entries in DECISIONS "pending entries" (2026-12-05): HANDOFF says link_graph incl. GEXF and semantic parity are now ported; verify each entry is superseded and close it. TODO.
10. Pedantic lint sweep for the Rust crates (doc sections and numeric casts), if the owner wants it. TODO.
11. Linux/ARM check (Pi): not run yet. TODO.
12. Flag-on crawl on the iMac (macOS check): not run yet. TODO.

## Proven locally so far
- iMac (macOS, 2026-12-09): `cargo test --workspace` on 8540373, exit 0.
- Windows PC: `cargo test` green, parity 7,754 URLs byte-identical across 21 methods (from PR #23 CI and local runs).
