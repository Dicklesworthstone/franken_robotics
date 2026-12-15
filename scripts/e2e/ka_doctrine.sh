#!/usr/bin/env bash
# e2e: bead=N09-KA milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=no-pilot-record,to-set-back,pilot-not-reproduced
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"

if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init ka_doctrine N09-KA "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-02
e2e_gate "$gate"
dry="${E2E_DRY_RUN:-0}"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-ka-doctrine-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    export FROB_DOCTRINE_SCRATCH="$E2E_WORK_DIR/inputs"
fi
export FROB_TEST_SEED="$E2E_SEED"
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test)
registry=crates/frob-conformance/registry

count_marker() {
    awk -v marker="$1" 'index($0, marker) {hits++} END {print hits+0}' "$E2E_LAST_STDOUT"
}

# In injected mode the submitted registry has to satisfy the clean criterion.
# A broken build or an empty test selection is a harness error.
inject() {
    local name=$1 test=$2
    e2e_step "$name" "Submit the altered input to the registry check"
    e2e_cmd --name "$name" -- "${suite[@]}" ka_doctrine -- "$test" --exact --nocapture --format=pretty
    if [[ $dry == 1 ]]; then exit 77; fi
    [[ $E2E_LAST_EXIT == 0 && $(count_marker "1 passed; 0 failed") == 1 ]] || exit 2
    e2e_assert_eq "$name" "$(count_marker "CAUGHT $name ")" 0 --gate "$gate"
    exit 0
}
if e2e_plant no-pilot-record; then
    inject no-pilot-record no_pilot_record
elif e2e_plant to-set-back; then
    inject to-set-back to_set_back
elif e2e_plant pilot-not-reproduced; then
    inject pilot-not-reproduced pilot_not_reproduced
fi

digest() {
    shasum -a 256 "$registry/$1.toml" | awk '{print $1}'
}

check_plant() {
    local name=$1 marker=$2 count
    count="$(count_marker "CAUGHT $name $marker")"
    if [[ $count == 1 ]]; then
        _e2e_emit_assert "$name" negative-control pass --caught true --gate "$gate" \
            --observed "$marker" --expected "$marker"
    else
        _e2e_emit_assert "$name" negative-control fail --caught false --gate "$gate" \
            --observed "$count" --expected 1 --diff-path "$name" --diff-observed "$count" --diff-expected 1
    fi
}

e2e_step doctrine "Check the four host calculations, derivations, seeded controls and pilot transitions"
ka_before="$(digest known_answers)"
pilots_before="$(digest pilots)"
e2e_cmd --name doctrine -- "${suite[@]}" ka_doctrine -- --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq doctrine-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    for id in KA-033 KA-034 KA-035 KA-036; do
        row="$(awk -v marker="DOCTRINE $id " 'index($0,marker) {print substr($0,index($0,marker))}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$row" "$(count_marker "DOCTRINE $id ")" 1 --ka "$id" --gate "$gate"
        e2e_assert_eq "$id-host" "$(count_marker "HOST $id ")" 1 --ka "$id"
    done
    check_plant no-pilot-record 'KA-033 derivation requires pilot PILOT-PT-01'
    check_plant to-set-back 'KA-035 obligation: tolerance'
    check_plant pilot-not-reproduced 'KA-034 obligation: rerun, flagged: unreconciled'
    totals="$(awk '/DOCTRINE_TOTAL / {print substr($0,index($0,"DOCTRINE_TOTAL "))}' "$E2E_LAST_STDOUT")"
    e2e_assert_eq totals "$(count_marker 'DOCTRINE_TOTAL ')" 1
fi

e2e_step loader "Validate the N38a-12 registry schema"
e2e_cmd --name loader -- "${suite[@]}" known_answer_registry -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq loader-exit "$E2E_LAST_EXIT" 0 --gate "$gate"
    e2e_assert_eq loader-ran "$(count_marker 'test fact_row_rerun_state ... ok')" 1
fi

selector() {
    local id=$1 target=$2 site index=0 observed expected reason skipped=0
    shift 2
    e2e_step "$id" "Run the numbered tier selector and inspect every site"
    e2e_tier "$target" "$id"
    if [[ $dry == 1 ]]; then return; fi
    e2e_assert_eq "$id-exit" "$E2E_LAST_EXIT" 0 --ka "$id"
    e2e_assert_file "$id-receipt" "$E2E_LAST_RECEIPT"
    [[ -f $E2E_LAST_RECEIPT ]] || exit 1
    e2e_assert_eq "$id-passes" "$(e2e_get --file "$E2E_LAST_RECEIPT" /counts/pass)" 0
    for site in "$@"; do
        expected=obligation
        if [[ $site == cuda || $site == metal ]]; then
            expected=skipped
            skipped=$((skipped+1))
        fi
        observed="$(e2e_get --file "$E2E_LAST_RECEIPT" "/entries/$index/id")"
        e2e_assert_eq "$id-$site" "$observed" "ka:$id@$site" --ka "$id"
        observed="$(e2e_get --file "$E2E_LAST_RECEIPT" "/entries/$index/outcome")"
        reason="$(e2e_get --file "$E2E_LAST_RECEIPT" "/entries/$index/first_diff")"
        e2e_assert_eq "$id@$site $reason" "$observed" "$expected" --ka "$id" --gate "$gate"
        index=$((index+1))
    done
    e2e_assert_eq "$id-obligations" "$(e2e_get --file "$E2E_LAST_RECEIPT" /counts/obligations)" "$((index-skipped))"
    e2e_assert_eq "$id-skips" "$(e2e_get --file "$E2E_LAST_RECEIPT" /counts/skipped)" "$skipped"
}
selector KA-033 g2_parity host
selector KA-034 g1_known_answers host referee strict lockstep cuda metal
selector KA-035 g1_known_answers host
selector KA-036 g1_known_answers host
if [[ $dry == 1 ]]; then exit 77; fi
e2e_step totals "$totals"
e2e_assert_digest_eq known_answers_sha256 "$(digest known_answers)" "$ka_before"
e2e_assert_digest_eq pilots_sha256 "$(digest pilots)" "$pilots_before"
