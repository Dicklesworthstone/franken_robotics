#!/usr/bin/env bash
# e2e: bead=N11-CX milestone=M1 labels=marrow,registry gates=GATE-GAUNT-01 seed=0 timeout_s=3300 needs=cpu plants=missing-entry,missing-gate,plan-case,missing-finding,wrong-mass
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init registry_n11_cx N11-CX "$@"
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
    CARGO_TARGET_DIR="$(frob_target_dir "frob-n11-cx-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts" FROB_CX_SCRATCH="$E2E_WORK_DIR/inputs"
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
fi

e2e_step laws "Recompute conventions from the host frame, inertia, connection and docking laws"
e2e_tier g0_laws cx_registry_conventions
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws "$E2E_LAST_EXIT" 0
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    e2e_assert_file host-receipt "$E2E_LAST_RECEIPT"
    e2e_assert_eq selected "$(e2e_get --file "$E2E_LAST_RECEIPT" /entries/0/id)" law:cx_conventions@host
    e2e_assert_eq outcome "$(e2e_get --file "$E2E_LAST_RECEIPT" /entries/0/outcome)" pass
fi

e2e_step chapter "Check the eight entries and plant five defects on private copies"
e2e_cmd --name chapter -- "${suite[@]}" cx_conventions -- --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq chapter "$E2E_LAST_EXIT" 0
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    e2e_assert_eq chapter-tests "$(hits '5 passed; 0 failed')" 1
    for name in missing-entry missing-gate plan-case missing-finding wrong-mass; do
        count="$(hits "CONVENTIONS_REJECT $name ")"
        if e2e_plant "$name"; then
            e2e_assert_eq "$name rejected by chapter" "$count" 0
            exit 1
        fi
        if [[ $count != 1 ]]; then
            e2e_assert_eq "$name must be rejected exactly once" "$count" 1
            exit 1
        fi
        _e2e_emit_assert "$name" negative-control pass --caught true --gate GATE-GAUNT-01 \
            --observed "$count" --expected 1
    done
    for id in CX-098 CX-099 CX-100 CX-101 CX-102 CX-103 CX-104 CX-105 KA-194 KA-204; do
        row="$(awk -v id=" $id " '/CONVENTIONS_(ROW|KA) / && index($0,id) {print substr($0,index($0,"CONVENTIONS_"))}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$id $row" "$(printf '%s\n' "$row" | awk 'NF {n++} END {print n+0}')" 1
    done
    counts="$(awk '/CONVENTIONS_COUNTS / {print substr($0,index($0,"CONVENTIONS_COUNTS "))}' "$E2E_LAST_STDOUT")"
    [[ $counts =~ ^CONVENTIONS_COUNTS\ entries=([0-9]+)\ controls=([0-9]+)\ findings=([0-9]+)\ pending=([0-9]+)$ ]] || exit 2
    entries=${BASH_REMATCH[1]} controls=${BASH_REMATCH[2]} findings=${BASH_REMATCH[3]} pending=${BASH_REMATCH[4]}
    e2e_metric entries "$entries" rows == 8
    e2e_metric controls "$controls" controls == 10 --observe
    e2e_metric open-findings "$findings" findings == 0 --observe
    e2e_metric pending-ka "$pending" rows == 0 --observe
    live="$(digest "$reg/controls.toml")"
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
e2e_step join "Join every seed to its control and gate or an explicit finding"
e2e_cmd --name join -- env "FROB_SEED_ROOT=$tree" "${suite[@]}" seed_join -- --exact join_no_unmatched_row --nocapture
if [[ $dry == 1 ]]; then exit 77; fi
e2e_assert_eq join "$E2E_LAST_EXIT" 0
e2e_assert_eq joined "$(hits 'seed_join: cx_rows=')" 1
e2e_assert_digest_eq live-unchanged "$live" "$(digest "$reg/controls.toml")"
e2e_assert_eq accounted "$((controls + findings + pending))" 10
if (( findings != 0 || pending != 0 )); then
    reason="$counts."
    if (( findings != 0 )); then
        reason+=" CX-101 awaits the FROB-REF-168 gate mapping from N13-04."
    fi
    if (( pending != 0 )); then
        reason+=" See the pending KA rows above for missing N11-KA seeds."
    fi
    e2e_skip "$reason"
    exit 77
fi
