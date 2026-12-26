#!/usr/bin/env bash
# e2e: bead=RC2-52 milestone=M0 labels=gate,gauntlet,registry gates=GATE-GAUNT-01,GATE-KIN-01,GATE-GAUNT-05 seed=0 timeout_s=3500 needs=cpu plants=missing-tier,empty-controls,wrong-seed
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"

# The Rust test checks the live row, then mutates a copy for each defect.
# Validate the whole run before crediting any of its rejections.
registration_rejection() {
    awk -F '\t' -v selected="$2" '
        BEGIN {
            why["missing-tier"] = "missing or invalid tier"
            why["empty-controls"] = "empty controls"
            why["wrong-seed"] = "NC-0001 seeded by another gate GATE-GAUNT-05"
        }
        $1 == "plant" {
            if (NF != 5 || $2 != "GATE-GAUNT-01" || !($3 in why) ||
                $4 != "caught" || $5 != why[$3] || ++seen[$3] != 1) bad = 1
            if ($3 == selected) result = $5
        }
        /^test result:/ {
            if ($0 !~ /^test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored; 0 measured; 0 filtered out(; finished in [0-9]+(\.[0-9]+)?s)?$/) bad = 1
            runs++
        }
        END {
            for (p in why) if (seen[p] != 1) bad = 1
            if (bad || runs != 1 || !result) exit 1
            print result
        }' "$1"
}

check_registration_probes() {
    local output=$1 plant reason
    for plant in missing-tier empty-controls wrong-seed; do
        if [[ -n ${E2E_PLANT_FAILURE:-} ]] && ! e2e_plant "$plant"; then
            continue
        fi
        reason="$(registration_rejection "$output" "$plant")" || {
            printf 'incomplete or inconsistent GATE-GAUNT-01 registration evidence\n' >&2
            return 2
        }
        if e2e_plant "$plant"; then
            # Apply the clean-row requirement to this particular mutated row.
            e2e_assert_eq "GATE-GAUNT-01 $plant" "$reason" "no registration errors" --gate GATE-GAUNT-01
            return
        fi
        _e2e_emit_assert "$plant" negative-control pass --caught true --gate GATE-GAUNT-01 \
            --observed "$reason" --expected "GATE-GAUNT-01 rejects $plant"
    done
    [[ -z ${E2E_PLANT_FAILURE:-} ]] || return 2
}

# Verify the new receipt named by the harness, including its binding to this
# exact run. Select by (gate, NC) because a receipt can carry several gates.
receipt_controls() {
    local receipt=$1 table=$2 tier=$3 gate=$4 seed=$5
    # Bash may block writing a here-document before the reader starts on a
    # busy host. Pass the fixed program as an argument and keep all data in argv.
    python3 -B -c '
import json
from pathlib import Path
import subprocess
import sys

receipt, table, tier, gate, seed = sys.argv[1:]
def require(condition, reason):
    if not condition:
        sys.exit(f"{gate} ({tier}): {reason}")

def distinct_fields(pairs):
    obj = {}
    for name, value in pairs:
        require(name not in obj, f"duplicate receipt field {name}")
        obj[name] = value
    return obj

# Hash and parse one snapshot even if another writer replaces the file.
payload = Path(receipt).read_bytes()
digest = subprocess.check_output(
    ["b3sum", "--num-threads", "1", "--no-names"], input=payload
).decode("ascii").strip()
require(Path(receipt).name == digest + ".json", "receipt hash mismatch")
rows = [line.split("\t") for line in Path(table).read_text().splitlines()
        if line.startswith("gate\t")]
matches = [r for r in rows if len(r) == 5 and r[2] == gate]
require(len(matches) == 1, "missing or duplicate gate in registry table")
_, milestone, _, targets, controls = matches[0]
sites = {s.partition(":")[2] for s in targets.split(",") if s.startswith(tier + ":")}
require(sites and "" not in sites, "unregistered tier")
registered = {}
for pair in controls.split(","):
    nc, _, state = pair.partition("=")
    require(nc and nc not in registered, f"missing or duplicate control {nc}")
    require(state in {"runnable", "not-yet-due"}, f"{nc} has status {state} at {milestone}")
    registered[nc] = "caught" if state == "runnable" else "not-yet-due"
expected = [nc for nc, result in registered.items() if result == "caught"]
require(expected, "no runnable controls")
doc = json.loads(payload, object_pairs_hook=distinct_fields)
require(doc["schema"] == "frob.gauntlet.receipt/1" and doc["filter"] == gate
        and doc["tier"] == tier and type(doc["seed"]) is int and doc["seed"] == int(seed),
        "wrong receipt identity")
require(doc["entries"] and "planted" not in doc, "empty or mutant child receipt")
observed_sites = {e.get("site") for e in doc["entries"]}
require(sites <= observed_sites, f"missing registered sites {sorted(sites - observed_sites)}")
# The gate filter selects only contributing entries. A passing line cannot
# override a skipped, failed or reduced contributor.
require(all(e.get("outcome") == "pass" and "reduced" not in e for e in doc["entries"]),
        "partial or failed entry in a passing gate")
for field in ("pass", "fail", "refused", "skipped", "obligations"):
    count = doc.get("counts", {}).get(field)
    wanted = len(doc["entries"]) if field == "pass" else 0
    require(type(count) is int and count == wanted, f"inconsistent {field} count")
lines = [g for g in doc["gates"] if g["id"] == gate]
require(len(lines) == 1 and lines[0]["line"] == "pass" and not lines[0].get("reduced"),
        "missing, duplicate, reduced or failed gate line")
observed = {}
for item in doc["controls"]:
    if item["gate"] != gate:
        continue
    nc = item["id"]
    require(nc in registered and nc not in observed, f"unexpected or duplicate result {nc}")
    observed[nc] = item["outcome"]
for nc, wanted in registered.items():
    require(observed.get(nc) == wanted, f"{nc} observed {observed.get(nc)}, expected {wanted} at {milestone}")
# A failure in the last control must not leak apparent catches for earlier ones.
print(*expected, sep="\n")
' "$receipt" "$table" "$tier" "$gate" "$seed"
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
            'e2e_tier g1_known_answers GATE-KIN-01 --mutations' \
            'e2e_tier g2_parity GATE-GAUNT-05 --mutations'
        return 77
    fi
    cd "$E2E_REPO_ROOT" || return 1
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 10
    frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 2
    e2e_init gates_recordable RC2-52 "$@"
    # The three sequential plant invocations can share the lane's isolated build.
    CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "frob-recordable-$E2E_RUN_ID")}"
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
    check_registration_probes "$table" || return $?
    [[ -z ${E2E_PLANT_FAILURE:-} ]] || return 0
    check_tier M0 g0_laws G0 GATE-GAUNT-01 "$table"
    # KIN has both host and referee entries. A single-site pass would be partial.
    check_tier M1 g1_known_answers G1 GATE-KIN-01 "$table"
    check_tier M0 g2_parity G2 GATE-GAUNT-05 "$table"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    main "$@"
fi
