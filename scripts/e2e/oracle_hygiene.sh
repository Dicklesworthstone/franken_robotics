#!/usr/bin/env bash
# e2e: bead=N38a-05 milestone=M0 labels=gauntlet,oracle,gate gates=GATE-GAUNT-05 seed=0 timeout_s=3300 needs=cpu plants=parity-as-reality,foreign-dependency
# Produce the M0 receipt. Recording it belongs to an independent session.
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"

if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init oracle_hygiene N38a-05 "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-05
e2e_gate "$gate"
dry="${E2E_DRY_RUN:-0}"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-oracle-hygiene-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"
suite=(cargo test --locked --offline -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-conformance)

# libtest can prefix a marker with the current test name under --nocapture.
number() {
    awk -v marker="$1" -v key="$2=" '
        index($0, marker " ") {
            for (i=1; i<=NF; i++) if (index($i,key)==1) {
                hits++
                value=substr($i,length(key)+1)
            }
        }
        END { print hits==1 && value ~ /^[0-9]+$/ ? value : 0 }' "$E2E_LAST_STDOUT"
}
occurrences() {
    awk -v marker="$1" 'index($0,marker) {n++} END {print n+0}' "$E2E_LAST_STDOUT"
}

# In plant mode submit the rejected trial as the trial to be accepted.
# A build error or a missing rejection is a harness failure, never a catch.
planted_trial() {
    local name=$1 test_target=$2 test_case=$3 marker=$4
    e2e_step "$name" "Check the submitted trial against the positive criterion"
    e2e_cmd --name "$name" -- "${suite[@]}" --test "$test_target" -- "$test_case" --exact --nocapture --format=pretty
    if [[ $dry == 1 ]]; then exit 77; fi
    [[ $E2E_LAST_EXIT == 0 && $(occurrences "1 passed; 0 failed") == 1 ]] || exit 2
    e2e_assert_eq "$name" "$(occurrences "$marker")" 0 --gate "$gate"
    exit 0
}
if e2e_plant foreign-dependency; then
    planted_trial foreign-dependency parity_typing production_graph_plant_caught \
        'PARITY_PLANT foreign-dependency: frob reaches mujoco-sys'
elif e2e_plant parity-as-reality; then
    planted_trial parity-as-reality recorder reality_gate_refuses_parity_evidence \
        'PARITY_REFUSAL reason=claim-evidence-mismatch'
fi

e2e_step fixtures "Verify fixture metadata, inputs, capture scripts, bytes and pin moves"
e2e_cmd --name oracle-register -- "${suite[@]}" --test oracle_register -- --nocapture --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    fixtures="$(number oracle_register: fixtures)"
    e2e_metric pinned_fixtures "$fixtures" fixtures '>=' 3 --gate "$gate"
    e2e_assert_eq pins-dates-scripts "$E2E_LAST_EXIT" 0 --gate "$gate" --nc NC-0002
    e2e_assert_eq regenerated-without-pin-move "$(occurrences 'test changed_fixture_needs_pin_move ... ok')" 1 \
        --gate "$gate" --nc NC-0540
fi

e2e_step graph "Resolve production edges, then plant renamed transitive bindings in scratch"
e2e_cmd --name parity-typing -- "${suite[@]}" --test parity_typing -- --nocapture --test-threads=1
if [[ $dry != 1 ]]; then
    binaries="$(number PARITY_GRAPH binaries)"
    e2e_metric production_binaries "$binaries" binaries '>=' 2 --gate "$gate"
    e2e_assert_eq production-graph "$E2E_LAST_EXIT" 0 --gate "$gate"
    e2e_assert_eq foreign-dependency "$(occurrences 'PARITY_PLANT foreign-dependency: frob reaches mujoco-sys')" 1 \
        --gate "$gate" --nc NC-0541
    e2e_assert_eq published-anchor "$(occurrences 'claim=parity status=published-anchor matches')" 1 --gate "$gate"
fi

e2e_step typing "Require both compile failures and reject promotion before recorder writes"
e2e_cmd --name type-barriers -- "${suite[@]}" --doc -- parity::ParityResult
if [[ $dry != 1 ]]; then
    e2e_assert_eq compile-fail-pair "$(occurrences '2 passed; 0 failed')" 1 --gate "$gate"
    e2e_assert_eq compile-fail-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
fi
e2e_cmd --name recorder -- "${suite[@]}" --test recorder -- --exact --nocapture --format=pretty \
    reality_gate_refuses_parity_evidence hygiene_gate_refuses_a_partial_selection
if [[ $dry != 1 ]]; then
    e2e_assert_eq recorder-tests "$(occurrences '2 passed; 0 failed')" 1 --gate "$gate"
    e2e_assert_eq reality-refused "$E2E_LAST_EXIT" 0 --gate "$gate"
    e2e_assert_eq parity-as-reality "$(occurrences 'PARITY_REFUSAL reason=claim-evidence-mismatch')" 1 \
        --gate "$gate" --nc NC-0542
fi

e2e_step report "Check report.run when the capability is available"
if [[ $dry != 1 ]]; then
    status=absent
    if grep -Fxq 'name = "report.run"' registries/verbs.toml; then
        e2e_cmd --name capabilities -- "$FROB_BIN" --json capabilities --verb report.run
        e2e_assert_json report-name /result/capabilities/0/verb report.run
        status="$(e2e_get /result/capabilities/0/status)"
    fi
    if [[ $status == implemented ]]; then
        # VERBS-report's public example, or a run from this qualification.
        e2e_cmd --name report-run -- "$FROB_BIN" report run "${FROB_REPORT_RUN_ID:-r:19e2}" --json
        e2e_assert_json reality /result/reality no-claim --gate "$gate"
    else
        e2e_skip "report.run skipped: capability absent"
    fi
fi

e2e_step receipt "Require a G2 gate pass with same-run controls"
e2e_tier g2_parity GATE-GAUNT-05 --mutations
if [[ $dry == 1 ]]; then exit 77; fi
e2e_assert_eq tier-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
e2e_assert_file g2-receipt "$E2E_LAST_RECEIPT" --gate "$gate"
[[ -f $E2E_LAST_RECEIPT ]] || exit 1
receipt="${E2E_LAST_RECEIPT##*/}"
e2e_assert_eq receipt-hash "$(awk '/^receipt: / {n=split($2,a,"/"); print a[n]}' "$E2E_LAST_STDOUT")" "$receipt" --gate "$gate"
e2e_assert_eq tier "$(e2e_get --file "$E2E_LAST_RECEIPT" /tier)" G2 --gate "$gate"
e2e_assert_eq gate "$(e2e_get --file "$E2E_LAST_RECEIPT" /gates/0/id)" "$gate" --gate "$gate"
e2e_assert_eq gate-result "$(e2e_get --file "$E2E_LAST_RECEIPT" /gates/0/line)" pass --gate "$gate"
# The summary and lint count only negative-control events. A catch belongs
# to this gate only when the receipt names the right gate and control.
controls=(NC-0002 NC-0540 NC-0541 NC-0542)
for i in "${!controls[@]}"; do
    id="${controls[$i]}"
    actual_id="$(e2e_get --file "$E2E_LAST_RECEIPT" "/controls/$i/id")"
    actual_gate="$(e2e_get --file "$E2E_LAST_RECEIPT" "/controls/$i/gate")"
    outcome="$(e2e_get --file "$E2E_LAST_RECEIPT" "/controls/$i/outcome")"
    observed="$actual_gate $actual_id $outcome"
    expected="$gate $id caught"
    tags=(--gate "$gate" --nc "$id" --observed "$observed" --expected "$expected")
    if [[ $observed == "$expected" ]]; then
        _e2e_emit_assert "$id" negative-control pass --caught true "${tags[@]}"
    else
        _e2e_emit_assert "$id" negative-control fail --caught false "${tags[@]}" \
            --diff-path "/controls/$i" --diff-observed "$observed" --diff-expected "$expected"
    fi
done
