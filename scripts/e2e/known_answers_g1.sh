#!/usr/bin/env bash
# e2e: bead=N38a-13 milestone=M1 labels=gauntlet,gate,known-answer gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=drop-derivation,mutant-not-caught
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init known_answers_g1 N38a-13 "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-02
e2e_gate "$gate"
dry=${E2E_DRY_RUN:-0}
milestone=${FROB_MILESTONE:-M1}
[[ $milestone =~ ^M[0-9]+$ ]] || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-g1-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_JOBS=1 RCH_REQUIRE_REMOTE=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
fi
export FROB_TEST_SEED="$E2E_SEED"
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test g1_account --)

marker() {
    awk -v marker="CAUGHT $1 KA-501 " 'index($0,marker){n++} END{print n+0}' "$E2E_LAST_STDOUT"
}

inject() {
    local name=$1 test=$2
    e2e_step "$name" "Submit the planted case to the clean criterion"
    e2e_cmd --name "$name" -- "${suite[@]}" "$test" --exact --nocapture --format=pretty
    if [[ $dry == 1 ]]; then exit 77; fi
    [[ $E2E_LAST_EXIT == 0 ]] && grep -Fq '1 passed; 0 failed' "$E2E_LAST_STDOUT" || exit 2
    e2e_assert_eq "$name" "$(marker "$name")" 0 --gate "$gate"
    exit 0
}
if e2e_plant drop-derivation; then
    inject drop-derivation drop_derivation
elif e2e_plant mutant-not-caught; then
    inject mutant-not-caught control_missed_fails_row
fi

e2e_step controls "Exercise both defects, site independence and accounting against scratch registries"
e2e_cmd --name controls -- "${suite[@]}" --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq controls-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
    for plant in drop-derivation mutant-not-caught; do
        observed=$(marker "$plant")
        if [[ $observed == 1 ]]; then
            _e2e_emit_assert "$plant" negative-control pass --caught true --gate "$gate" --observed 1 --expected 1
        else
            _e2e_emit_assert "$plant" negative-control fail --caught false --gate "$gate" \
                --observed "$observed" --expected 1 --diff-path "$plant" --diff-observed "$observed" --diff-expected 1
        fi
    done
fi

e2e_step milestone "Run every registered site due through $milestone"
# Some controls are mutations of the code; a build without them reports those as missed.
e2e_tier g1_known_answers "due:$milestone" --mutations
if [[ $dry != 1 ]]; then
    e2e_assert_eq milestone-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
    receipt="$E2E_LAST_RECEIPT"
    e2e_assert_file receipt "$receipt"
    [[ -f $receipt ]] || exit 1
    digest=$(b3sum --no-names "$receipt")
    e2e_assert_eq receipt-digest "$digest.json" "${receipt##*/}" --gate "$gate"
    e2e_assert_eq selection "$(e2e_get --file "$receipt" /filter)" "due:$milestone"
    e2e_assert_eq gate "$(e2e_get --file "$receipt" /gates/0/id)" "$gate"
    e2e_assert_eq verdict "$(e2e_get --file "$receipt" /gates/0/line)" pass --gate "$gate"
    for name in $(jq -er '.counts.known_answers | keys[]' "$receipt"); do
        value=$(e2e_get --file "$receipt" "/counts/known_answers/$name")
        # Composition counts describe the run. Only gate criteria get a
        # threshold. Keep the M3 obligation deadline explicit.
        case "$name" in
            failed|unbound|controls_missed|skipped_sites)
                e2e_metric "$name" "$value" count == 0 --gate "$gate";;
            due|controls_caught)
                e2e_metric "$name" "$value" count ">" 0 --gate "$gate";;
            obligations_due_by_m3)
                if (( ${milestone#M} >= 3 )); then
                    e2e_metric "$name" "$value" count == 0 --gate "$gate"
                else
                    e2e_metric "$name" "$value" count --observe
                fi;;
            *) e2e_metric "$name" "$value" count --observe;;
        esac
    done
    e2e_assert_eq denominator "$(jq -r '.counts.known_answers | .due == .passed+.failed+.unbound+.obligations+.conditional' "$receipt")" true
    e2e_assert_eq eligible "$(jq -r '.counts.known_answers | .eligible == .passed+.failed+.unbound' "$receipt")" true
    e2e_assert_eq controls-accounted "$(jq -r '.counts.known_answers | .controls_run == .controls_caught+.controls_missed' "$receipt")" true
    # Reconstruct the required pairs from the ledger independently. A receipt
    # missing an entire row can still have perfectly balanced internal totals.
    e2e_cmd --name coverage -- python3 -c '
from collections import Counter
import json, sys, tomllib
with open("crates/frob-conformance/registry/known_answers.toml", "rb") as source:
    rows = tomllib.load(source)["ka"]
with open(sys.argv[1]) as source:
    receipt = json.load(source)
due = [r for r in rows if int(r["due"][1:]) <= int(sys.argv[2][1:])]
expected = Counter(("ka:"+(r.get("id") or r["slug"])+"@"+s, s) for r in due for s in r["sites"])
observed = Counter((e["id"], e["site"]) for e in receipt["entries"])
if expected != observed or receipt["counts"]["known_answers"]["due"] != len(due):
    sys.exit(f"missing={expected-observed}, unexpected={observed-expected}, due={len(due)}")
print(len(due), "rows", len(expected), "sites")
' "$receipt" "$milestone"
    e2e_assert_eq coverage-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
fi

e2e_step verb-row "Compare the cart sill analytic result with the registered known answer"
cli=${FROB_BIN:-frob}
e2e_cmd --name capabilities -- "$cli" capabilities --json
if [[ $dry != 1 ]]; then
    e2e_assert_eq capabilities-exit "$E2E_LAST_EXIT" 0
    jq -e '.result.capabilities | type == "array"' "$E2E_LAST_STDOUT" >/dev/null || exit 2
    if ! jq -e 'any(.result.capabilities[]; .verb=="task.fixture" and .linked==true)' "$E2E_LAST_STDOUT" >/dev/null; then
        e2e_skip "skipped: task.fixture not in build"
        if (( ${milestone#M} >= 1 )); then exit 1; fi
        exit 77
    fi
fi
e2e_cmd --name fixture -- "$cli" task fixture fixture:cart-sill-dock --layer analytic --key fx-1 --json
if [[ $dry == 1 ]]; then exit 77; fi
e2e_assert_eq fixture-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
e2e_assert_json fixture /result/fixture fixture:cart-sill-dock
envelope=$E2E_LAST_STDOUT
e2e_assert_eq evidence-present "$(jq -r '.evidence | type=="object" and length>0' "$envelope")" true --gate "$gate"
e2e_assert_json evidence /evidence "$(jq -cS '.evidence' "$envelope")"
e2e_cmd --name registry-match -- python3 -c '
import json, sys, tomllib
from fractions import Fraction
with open(sys.argv[1]) as source:
    rows = json.load(source)["result"]["rows"]
with open("crates/frob-conformance/registry/known_answers.toml", "rb") as source:
    registry = {r.get("id") or r["slug"]: r for r in tomllib.load(source)["ka"]}
for row in rows:
    registered = registry.get(row["ka"])
    if not registered or registered["tolerance"]["kind"] != "exact" or row["pass"] is not True:
        continue
    expected = registered["truth"]["value"]
    if isinstance(expected, dict):
        match = row["measured"] == expected == row["expected"]
    else:
        try:
            match = Fraction(str(row["measured"])) == Fraction(str(expected)) == Fraction(str(row["expected"]))
        except (ValueError, ZeroDivisionError):
            continue
    if match:
        print(row["ka"], expected)
        break
else:
    sys.exit("no exact analytic row matched the registry")
' "$envelope"
e2e_assert_eq registry-match "$E2E_LAST_EXIT" 0 --gate "$gate"
