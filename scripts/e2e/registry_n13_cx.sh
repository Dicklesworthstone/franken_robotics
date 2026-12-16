#!/usr/bin/env bash
# e2e: bead=N13-CX milestone=M1 labels=marrow,registry gates=GATE-GAUNT-01 seed=0 timeout_s=3300 needs=cpu plants=unresolved-slug
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init registry_n13_cx N13-CX "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-01
e2e_gate "$gate"
dry="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="$E2E_SEED"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-n13-cx-$E2E_RUN_ID")"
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
if e2e_plant unresolved-slug; then
    e2e_step unresolved-slug "Submit an unresolved identifier to the catalogue loader"
    e2e_cmd --name unresolved-slug -- "${suite[@]}" cx_marrow -- --exact cx_late_slug_mapped --nocapture
    if [[ $dry == 1 ]]; then exit 77; fi
    [[ $E2E_LAST_EXIT == 0 && $(hits '1 passed; 0 failed') == 1 ]] || exit 2
    e2e_assert_eq unresolved-slug "$(hits 'MARROW_REJECT unresolved-slug')" 0 --gate "$gate"
    exit 0
fi
e2e_step laws "Check the exact Marrow witnesses through G0"
e2e_tier g0_laws cx_registry_marrow
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws "$E2E_LAST_EXIT" 0 --gate "$gate"
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    e2e_assert_file host-receipt "$E2E_LAST_RECEIPT"
    e2e_assert_eq selected "$(e2e_get --file "$E2E_LAST_RECEIPT" /entries/0/id)" law:cx_marrow@host
    e2e_assert_eq outcome "$(e2e_get --file "$E2E_LAST_RECEIPT" /entries/0/outcome)" pass
fi

e2e_step chapter "Check the chapter join and report the latest recorded observations"
e2e_cmd --name chapter -- "${suite[@]}" cx_marrow -- --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq chapter "$E2E_LAST_EXIT" 0 --gate "$gate"
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    e2e_assert_eq chapter-tests "$(hits '6 passed; 0 failed')" 1
    # cx_late_slug_mapped emits this only after the real loader rejects the
    # scratch catalogue. Historical last_caught values are never this run's proof.
    rejected="$(hits 'MARROW_REJECT unresolved-slug')"
    if [[ $rejected != 1 ]]; then
        e2e_assert_eq "expected one rejected unresolved slug" "$rejected" 1 --gate "$gate"
        exit 1
    fi
    _e2e_emit_assert unresolved-slug negative-control pass --caught true --gate "$gate" \
        --observed "$rejected" --expected 1
    summary="$(awk '/MARROW_COUNTS / {print substr($0,index($0,"MARROW_COUNTS "))}' "$E2E_LAST_STDOUT")"
    e2e_assert_eq "Known answer Tested G0 host D0 $summary" "$(hits 'MARROW_COUNTS entries=9+1 controls=10 ')" 1
    e2e_metric plan-entries "$(hits 'MARROW_ROW CX-1')" rows == 9
    e2e_metric all-controls "$(hits 'MARROW_ROW ')" controls == 10
    while read -r id fields; do
        e2e_assert_eq "$id $fields" "$(hits "MARROW_ROW $id ")" 1 --cx "$id" --gate "$gate"
    done < <(awk '/MARROW_ROW / {print substr($0,index($0,"MARROW_ROW ")+11)}' "$E2E_LAST_STDOUT")
fi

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
e2e_step preview "Resolve the turn-count request in an isolated copy"
e2e_cmd --name preview -- env "FROB_SEED_ROOT=$tree" "${suite[@]}" cx_marrow -- --ignored --exact preview_issued_chapter --nocapture
if [[ $dry != 1 ]]; then
    e2e_assert_eq preview "$E2E_LAST_EXIT" 0
    e2e_assert_eq mapped "$(hits 'MARROW_PREVIEW CX-')" 1
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
fi
for pass in 1 2; do
    e2e_step "seed-$pass" "Seed the scratch registry, pass $pass"
    e2e_cmd --name "seed-$pass" -- env "FROB_SEED_ROOT=$tree" "${suite[@]}" seed_controls -- --ignored --exact seed --nocapture
    if [[ $dry != 1 ]]; then
        e2e_assert_eq "seed-$pass" "$E2E_LAST_EXIT" 0
        e2e_assert_eq "seed-$pass-ran" "$(hits 'seed_controls: plan_time=')" 1
        [[ $E2E_LAST_EXIT == 0 ]] || exit 1
        if [[ $pass == 1 ]]; then
            before="$(digest "$tree/$reg/controls.toml")"
        else
            e2e_assert_eq no-op "$(hits 'noop=true')" 1
            e2e_assert_digest_eq idempotent "$before" "$(digest "$tree/$reg/controls.toml")"
        fi
    fi
done
e2e_step join "Resolve each seed, control and gate"
e2e_cmd --name seed_join -- env "FROB_SEED_ROOT=$tree" "${suite[@]}" seed_join -- --nocapture
if [[ $dry == 1 ]]; then exit 77; fi
e2e_assert_eq join-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
e2e_assert_eq joined "$(hits 'seed_join: cx_rows=')" 1
e2e_assert_digest_eq live-unchanged "$live" "$(digest "$reg/controls.toml")"
