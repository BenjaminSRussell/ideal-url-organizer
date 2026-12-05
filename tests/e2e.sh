#!/usr/bin/env bash
# Real end-to-end run of the built binary on real input, using its default paths
# (data/raw/urls.jsonl, config/global.yaml -> data/results/methods/*).
set -euo pipefail
BIN="${1:-target/release/url-organizer}"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
mkdir -p "$work/data/raw" "$work/config"
cp tests/fixtures/sample_urls.jsonl "$work/data/raw/urls.jsonl"
cp config/global.yaml.example "$work/config/global.yaml"
cd "$work"
"$OLDPWD/$BIN" --list | tail -1 | grep -q "Total: 21 methods"
"$OLDPWD/$BIN" --all | tee run.log
grep -q "Completed 21/21 methods" run.log
for d in data/results/methods/method_*; do test -s "$d/summary.json" || { echo "missing summary in $d"; exit 1; }; done
test "$(ls -d data/results/methods/method_* | wc -l)" = 21
# spot-check real content: 5 sample records are accounted for by the domain method
python3 - <<'PY'
import json, glob
s = json.load(open("data/results/methods/method_01_by_domain/summary.json"))
assert sum(s["domains"].values()) == 5, s
n = sum(1 for _ in open("data/raw/urls.jsonl"))
g = json.load(open("data/results/methods/method_19_network_graph/graph.json"))
assert g["node_count"] == n == 5
print("e2e OK:", s["total_domains"], "domains")
PY
# unknown method must fail loudly
if "$OLDPWD/$BIN" --method nope >/dev/null 2>&1; then echo "unknown method should exit non-zero"; exit 1; fi
