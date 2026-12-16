#!/usr/bin/env bash
# e2e: bead=N12-CX milestone=M1 labels=lemma,registry gates=GATE-GAUNT-01 seed=0 timeout_s=3300 needs=cpu plants=removed-control
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init registry_n12_cx N12-CX "$@"
cd "$E2E_REPO_ROOT" || exit 2
e2e_gate GATE-GAUNT-01
dry="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="$E2E_SEED"
tree="$E2E_WORK_DIR/seeded"
reg=crates/frob-conformance/registry
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test)
hits() { awk -v key="$1" 'index($0,key) {n++} END {print n+0}' "$E2E_LAST_STDOUT"; }
digest() { shasum -a 256 "$1" | awk '{print $1}'; }

if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-n12-cx-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_CX_SCRATCH="$E2E_WORK_DIR/inputs"
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    live="$(digest "$reg/controls.toml")"
fi

e2e_step chapter "Audit the Lemma mutants and check the latest outcomes for all ten rows"
e2e_cmd --name chapter -- "${suite[@]}" cx_registry_lemma -- --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq chapter "$E2E_LAST_EXIT" 0
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    e2e_assert_eq chapter-tests "$(hits '10 passed; 0 failed')" 1
    for id in CX-106 CX-107 CX-108 CX-109 CX-110 CX-111 CX-112 CX-113 CX-114 CX-115; do
        row="$(awk -v key="LEMMA_ROW $id " 'index($0,key) {print substr($0,index($0,key))}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$id $row" "$(hits "LEMMA_ROW $id ")" 1
    done
    for id in CX-037 CX-045 CX-075 CX-077 CX-096 CX-097 CX-109; do
        row="$(awk -v key="LEMMA_CROSS $id " 'index($0,key) {print substr($0,index($0,key))}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$id $row" "$(hits "LEMMA_CROSS $id ")" 1
    done
    counts="$(awk '/LEMMA_COUNTS / {print substr($0,index($0,"LEMMA_COUNTS "))}' "$E2E_LAST_STDOUT")"
    [[ $counts =~ ^LEMMA_COUNTS\ entries=([0-9]+)\ controls=([0-9]+)\ pending=([0-9]+)$ ]] || exit 2
    entries=${BASH_REMATCH[1]} controls=${BASH_REMATCH[2]} pending=${BASH_REMATCH[3]}
    e2e_metric entries "$entries" rows == 10
    e2e_metric controls "$controls" controls == 15
    e2e_metric pending "$pending" rows == 0 --observe
    count="$(hits 'LEMMA_REJECT removed-control ')"
    if e2e_plant removed-control; then
        e2e_assert_eq "removed-control rejected by join" "$count" 0
        exit 1
    fi
    if [[ $count != 1 ]]; then
        e2e_assert_eq "removed_control_fails_check must reject CX-107 exactly once" "$count" 1
        exit 1
    fi
    _e2e_emit_assert removed-control negative-control pass --caught true --gate GATE-GAUNT-01 \
        --observed "$count" --expected 1
    mkdir -p "$tree/$reg" "$tree/registries"
    cp Cargo.toml franken-stack.lock "$tree/"
    cp registries/*.toml "$tree/registries/"
    cp "$reg"/*.toml "$tree/$reg/"
    for dir in docs fixtures receipts; do
        ln -s "$E2E_REPO_ROOT/$dir" "$tree/$dir"
    done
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
            e2e_assert_digest_eq seeded-twice "$before" "$(digest "$tree/$reg/controls.toml")"
        fi
    fi
done
e2e_step join "Join scratch seeds to their registered controls and gates"
e2e_cmd --name join -- env "FROB_SEED_ROOT=$tree" "${suite[@]}" seed_join -- --exact join_no_unmatched_row --nocapture
if [[ $dry == 1 ]]; then exit 77; fi
e2e_assert_eq join "$E2E_LAST_EXIT" 0
e2e_assert_eq joined "$(hits 'seed_join: cx_rows=')" 1
e2e_assert_digest_eq live-unchanged "$live" "$(digest "$reg/controls.toml")"
