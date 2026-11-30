#!/usr/bin/env bash
# Runs Str_* configs of StreamReplication.tla (spike S44) with kripke, one
# after another, exhaustively with checkpoints, into ~/tla-runs/s44-<date>
# (STR_RUNS overrides). KRIPKE names the binary (default
# ~/git/erlang_research/kripke/target/release/kripke). Usage: str-run.sh
# CONFIG... STR_SIMULATE=<minutes> runs random simulation instead.
set -euo pipefail
cd "$(dirname "$0")"
out=${STR_RUNS:-$HOME/tla-runs/s44-$(date +%F)}
kripke=${KRIPKE:-$HOME/git/erlang_research/kripke/target/release/kripke}
mkdir -p "$out"
for name in "$@"; do
    if [ -n "${STR_SIMULATE:-}" ]; then
        log=$out/$name-sim.log
        timeout --signal=INT "$((STR_SIMULATE * 60))" \
            "$kripke" -workers "${STR_WORKERS:-8}" -deadlock -simulate -depth 400 \
            -metadir "$out/$name-sim" -config "$name.cfg" StreamReplication.tla > "$log" 2>&1 || true
    else
        log=$out/$name.log
        "$kripke" -workers "${STR_WORKERS:-8}" -deadlock -checkpoint 30 \
            -metadir "$out/$name" -result "$out/$name.json" \
            -config "$name.cfg" StreamReplication.tla > "$log" 2>&1 || true
    fi
    result=$(grep -E 'is violated|No error has been found|Error:' "$log" | head -1 || true)
    states=$(grep -E 'distinct states found|states generated' "$log" | tail -1 || true)
    echo "$name: $result | $states" | tee -a "$out/summary.txt"
done
