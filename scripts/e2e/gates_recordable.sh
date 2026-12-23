#!/usr/bin/env bash
# e2e: bead=RC2-52 milestone=M0 labels=gate,gauntlet,registry gates=GATE-GAUNT-01,GATE-TRAC-01,GATE-GAUNT-05 seed=0 timeout_s=3500 needs=cpu
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"

# The table and the mutation probes come from the same Rust check. A build
# error or an empty test selection must never count as a caught control.
check_registration_probes() {
    local output=$1 plant actual
    for plant in missing-tier empty-controls wrong-seed; do
        actual="$(awk -F '\t' -v p="$plant" '
            $1=="plant" && $2=="GATE-GAUNT-01" && $3==p && $4=="caught" && length($5) {n++}
            END {print n+0}' "$output")"
        e2e_assert_eq "$plant evidence" "$actual" 1 --gate GATE-GAUNT-01
        [[ $actual == 1 ]] || return 1
        _e2e_emit_assert "$plant" negative-control pass --caught true --gate GATE-GAUNT-01 \
            --observed "GATE-GAUNT-01 rejected $plant" --expected "GATE-GAUNT-01 rejected $plant"
    done
}

# Verify the new receipt named by the harness, including its binding to this
# exact run. Select by (gate, NC) because a receipt can carry several gates.
receipt_controls() {
    local receipt=$1 table=$2 tier=$3 gate=$4 seed=$5 digest
    digest="$(b3sum --num-threads 1 --no-names "$receipt")" || return 1
    [[ ${receipt##*/} == "$digest.json" ]] || { printf 'receipt hash mismatch for %s\n' "$gate" >&2; return 1; }
    python3 -B - "$receipt" "$table" "$tier" "$gate" "$seed" <<'PY'
import json
from pathlib import Path
import sys

receipt, table, tier, gate, seed = sys.argv[1:]
def require(condition, reason):
    if not condition:
        sys.exit(f"{gate} ({tier}): {reason}")

rows = [line.split("\t") for line in Path(table).read_text().splitlines()
        if line.startswith("gate\t")]
matches = [r for r in rows if len(r) == 5 and r[2] == gate]
require(len(matches) == 1, "missing or duplicate gate in registry table")
_, milestone, _, targets, controls = matches[0]
require(tier in {s.split(":")[0] for s in targets.split(",")}, "unregistered tier")
expected = [c.split("=")[0] for c in controls.split(",") if c.endswith("=runnable")]
require(expected and len(set(expected)) == len(expected), "no unique runnable controls")
doc = json.loads(Path(receipt).read_bytes())
require(doc["schema"] == "frob.gauntlet.receipt/1" and doc["filter"] == gate
        and doc["tier"] == tier and doc["seed"] == int(seed), "wrong receipt identity")
require(doc["entries"] and not doc.get("planted"), "empty or mutant child receipt")
lines = [g for g in doc["gates"] if g["id"] == gate]
require(len(lines) == 1 and lines[0]["line"] == "pass" and not lines[0].get("reduced"),
        "missing, duplicate, reduced or failed gate line")
for nc in expected:
    results = [c["outcome"] for c in doc["controls"] if c["id"] == nc and c["gate"] == gate]
    require(results == ["caught"], f"{nc} observed {results}, expected one catch at {milestone}")
    print(nc)
PY
}

check_tier() {
    local milestone=$1 target=$2 tier=$3 gate=$4 table=$5 caught nc hash
    e2e_step "$gate/$tier" "Catch the registered controls on $target"
    e2e_gate "$gate"
    E2E_LAST_RECEIPT=""
    FROB_MILESTONE="$milestone" e2e_tier "$target" "$gate" --mutations
    e2e_assert_eq "$tier exit" "$E2E_LAST_EXIT" 0 --gate "$gate"
    [[ $E2E_LAST_EXIT == 0 && -f $E2E_LAST_RECEIPT ]] || return 1
    caught="$(receipt_controls "$E2E_LAST_RECEIPT" "$table" "$tier" "$gate" "$E2E_SEED")" || return 1
    hash="$(basename "$E2E_LAST_RECEIPT" .json)"
    while IFS= read -r nc; do
        _e2e_emit_assert "$tier $nc" negative-control pass --gate "$gate" --nc "$nc" --caught true \
            --observed "$tier caught $nc in $hash" --expected "$tier caught $nc"
        printf '%s\t%s\t%s\tcaught\t%s\n' "$gate" "$tier" "$nc" "$hash"
    done <<<"$caught"
}

main() {
    if [[ ${E2E_DRY_RUN:-0} == 1 || ${1:-} == --dry-run ]]; then
        printf '%s\n' 'gates_recordable: missing-tier empty-controls wrong-seed' \
            'e2e_tier g0_laws GATE-GAUNT-01 --mutations' \
            'e2e_tier g1_known_answers GATE-TRAC-01 --mutations' \
            'e2e_tier g2_parity GATE-GAUNT-05 --mutations'
        return 77
    fi
    cd "$E2E_REPO_ROOT" || return 1
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 10
    frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 2
    e2e_init gates_recordable RC2-52 "$@"
    CARGO_TARGET_DIR="$(frob_target_dir "frob-recordable-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
    export FROB_REGISTRY_ROOT="$E2E_REPO_ROOT" FROB_CONFORMANCE_ROOT="$E2E_REPO_ROOT"
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_SCRATCH_DIR/receipts"
    # Cargo and its offload shim discover the workspace config from cwd.
    cd "$E2E_REPO_ROOT" || return 1
    e2e_step registration "Check current and next milestone registrations"
    e2e_cmd --name gates_recordable -- cargo test --locked -j 1 -p frob-conformance \
        --test gates_recordable -- --nocapture --test-threads=1
    local table="$E2E_LAST_STDOUT"
    awk -F '\t' '$1=="recordability" || $1=="gate" || $1=="later"' "$table"
    e2e_assert_eq "registry guard exit" "$E2E_LAST_EXIT" 0
    [[ $E2E_LAST_EXIT == 0 ]] || return 1
    check_registration_probes "$table"
    check_tier M0 g0_laws G0 GATE-GAUNT-01 "$table"
    check_tier M1 g1_known_answers G1 GATE-TRAC-01 "$table"
    check_tier M0 g2_parity G2 GATE-GAUNT-05 "$table"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    main "$@"
fi
