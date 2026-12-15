#!/usr/bin/env bash
# e2e: bead=N09-CX milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-01 seed=0 timeout_s=3300 needs=cpu plants=missing-entry,duplicate-entry,bad-kind,missing-gate,no-receipt
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init registry_n09_cx N09-CX "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-01
e2e_gate "$gate"
dry="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="$E2E_SEED"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-n09-cx-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    export FROB_CX_SCRATCH="$E2E_WORK_DIR/inputs"
fi
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test)
hits() {
    awk -v marker="$1" 'index($0, marker) {n++} END {print n+0}' "$E2E_LAST_STDOUT"
}
submitted() {
    local name=$1 test=$2
    e2e_step "$name" "Submit the altered catalogue to $test"
    e2e_cmd --name "$name" -- "${suite[@]}" cx_doctrine -- "$test" --exact --nocapture --format=pretty
    if [[ $dry == 1 ]]; then exit 77; fi
    [[ $E2E_LAST_EXIT == 0 && $(hits '1 passed; 0 failed') == 1 ]] || exit 2
    e2e_assert_eq "$name" "$(hits "CX_CAUGHT $name ")" 0 --gate "$gate"
    exit 0
}
if e2e_plant missing-entry; then
    submitted missing-entry cx_doctrine_count
elif e2e_plant duplicate-entry; then
    submitted duplicate-entry cx_doctrine_append_only
elif e2e_plant bad-kind; then
    submitted bad-kind cx_doctrine_entry_shape
elif e2e_plant missing-gate; then
    submitted missing-gate cx_doctrine_gates_resolved
elif e2e_plant no-receipt; then
    submitted no-receipt cx_doctrine_entry_shape
fi

e2e_step laws "Verify the three doctrine rows through G0 on the host"
e2e_tier g0_laws cx_doctrine
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws "$E2E_LAST_EXIT" 0 --gate "$gate"
    e2e_assert_file host-receipt "$E2E_LAST_RECEIPT"
    e2e_assert_eq selected "$(e2e_get --file "$E2E_LAST_RECEIPT" /entries/0/id)" law:cx_doctrine@host
    e2e_assert_eq outcome "$(e2e_get --file "$E2E_LAST_RECEIPT" /entries/0/outcome)" pass
fi

e2e_step chapter "Check the table, pilot transitions, comparator pair and planted copies"
e2e_cmd --name chapter -- "${suite[@]}" cx_doctrine -- --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq chapter "$E2E_LAST_EXIT" 0 --gate "$gate"
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    totals="$(awk '/CX_COUNTS / {print substr($0,index($0,"CX_COUNTS "))}' "$E2E_LAST_STDOUT")"
    e2e_assert_eq "Known answer Tested G0 host D0 $totals" "$(hits 'CX_COUNTS entries=3 controls=3 ')" 1
    for id in CX-016 CX-017 CX-018; do
        row="$(awk -v key="CX_ROW $id " 'index($0,key) {print substr($0,index($0,key))}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$row" "$(hits "CX_ROW $id ")" 1 --cx "$id" --gate "$gate"
    done
    for name in missing-entry duplicate-entry bad-kind missing-gate no-receipt; do
        count="$(hits "CX_CAUGHT $name ")"
        if [[ $count == 1 ]]; then
            _e2e_emit_assert "$name" negative-control pass --caught true --observed "$count" --expected 1 --gate "$gate"
        else
            _e2e_emit_assert "$name" negative-control fail --caught false --observed "$count" --expected 1 --gate "$gate" \
                --diff-path "$name" --diff-observed "$count" --diff-expected 1
        fi
    done
fi

# Use only scratch copies for the writing CLI. Read-only support trees are
# linked so that the pilot loader checks the original content-addressed files.
tree="$E2E_WORK_DIR/seeded"
reg=crates/frob-conformance/registry
digest() { shasum -a 256 "$1" | awk '{print $1}'; }
if [[ $dry != 1 ]]; then
    mkdir -p "$tree/$reg" "$tree/registries"
    cp Cargo.toml franken-stack.lock "$tree/"
    cp registries/*.toml "$tree/registries/"
    cp "$reg"/*.toml "$tree/$reg/"
    for dir in docs fixtures receipts; do
        ln -s "$E2E_REPO_ROOT/$dir" "$tree/$dir"
    done
    live="$(digest "$reg/controls.toml")"
fi
for pass in 1 2; do
    e2e_step "seed-$pass" "Seed the scratch registry, pass $pass"
    e2e_cmd --name "seed-$pass" -- env "FROB_SEED_ROOT=$tree" "${suite[@]}" seed_controls -- --ignored --exact seed --nocapture
    if [[ $dry != 1 ]]; then
        e2e_assert_eq "seed-$pass" "$E2E_LAST_EXIT" 0
        e2e_assert_eq "seed-$pass-ran" "$(hits 'seed_controls: plan_time=')" 1
        if [[ $pass == 1 ]]; then
            before="$(digest "$tree/$reg/controls.toml")"
        else
            e2e_assert_eq no-op "$(hits 'noop=true')" 1
            e2e_assert_digest_eq idempotent "$before" "$(digest "$tree/$reg/controls.toml")"
        fi
    fi
done
e2e_step join "Verify the catalogue, control and gate join"
e2e_cmd --name seed_join -- env "FROB_SEED_ROOT=$tree" "${suite[@]}" seed_join -- --nocapture
if [[ $dry == 1 ]]; then exit 77; fi
e2e_assert_eq join-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
e2e_assert_eq joined "$(hits 'seed_join: cx_rows=')" 1
e2e_assert_digest_eq live-unchanged "$live" "$(digest "$reg/controls.toml")"
