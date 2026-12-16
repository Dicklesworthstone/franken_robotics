#!/usr/bin/env bash
# e2e: bead=N11-KA milestone=M1 labels=marrow,registry gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=unset-tolerance-at-gate,missing-row,unknown-test
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init ka_conventions N11-KA "$@"
cd "$E2E_REPO_ROOT" || exit 2
e2e_gate GATE-GAUNT-02
dry="${E2E_DRY_RUN:-0}"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-ka-conventions-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts" FROB_KA_SCRATCH="$E2E_WORK_DIR/inputs"
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
fi
export FROB_TEST_SEED="$E2E_SEED" FROB_MILESTONE="${FROB_MILESTONE:-M1}"
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test)
digest() { shasum -a 256 crates/frob-conformance/registry/known_answers.toml | awk '{print $1}'; }
hits() { awk -v key="$1" 'index($0,key) {n++} END {print n+0}' "$E2E_LAST_STDOUT"; }
before="$(digest)"
e2e_step chapter "Check derivations, exact arithmetic, gate citations and controls on private copies"
e2e_cmd --name chapter -- "${suite[@]}" ka_conventions -- --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq chapter "$E2E_LAST_EXIT" 0
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    chapter="$E2E_LAST_STDOUT"
    e2e_assert_eq test-count "$(hits '5 passed; 0 failed')" 1
    e2e_assert_eq row-count "$(hits 'KA_CONVENTION KA-')" 16
    e2e_assert_eq plant-links "$(hits 'KA_LINK KA-')" 17
    for plant in unset-tolerance-at-gate missing-row unknown-test; do
        evidence="$(awk -v p="KA_REJECT $plant " 'index($0,p){print substr($0,index($0,p))}' "$chapter")"
        count="$(hits "KA_REJECT $plant ")"
        if e2e_plant "$plant"; then
            e2e_assert_eq "planted invalid input $evidence" "$count" 0
            exit 1
        fi
        if [[ $count != 1 ]]; then
            e2e_assert_eq "reject $plant exactly once" "$count" 1
            exit 1
        fi
        _e2e_emit_assert "$plant" negative-control pass --caught true --gate GATE-GAUNT-02 \
            --observed "$evidence" --expected "KA_REJECT $plant"
    done
fi
e2e_step loader "Check the same registry with the suite loader"
e2e_cmd --name loader -- "${suite[@]}" known_answer_registry -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq loader "$E2E_LAST_EXIT" 0
    e2e_assert_eq loader-ran "$(hits 'test row_roundtrip ... ok')" 1
fi

passed=0 failed=0 unbound=0 not_run=0
for n in {191..206}; do
    id="KA-$n"
    case "$n" in
        197|201|202|204|205) tier=G1 target=g1_known_answers ;;
        203) tier=G5 target=g5_determinism ;;
        206) tier=G3 target=g3_metamorphic ;;
        *) tier=G0 target=g0_laws ;;
    esac
    e2e_step "$id" "Collect the registry receipt and run bound $target entries"
    # G1 dispatches to the declared tier and emits a receipt even without
    # a binding. A bare selector with no matching test cannot emit one.
    e2e_tier g1_known_answers "ka:$id"
    if [[ $dry == 1 ]]; then
        e2e_tier "$target" "$id"
        continue
    fi
    e2e_assert_eq "$id registry exit" "$E2E_LAST_EXIT" 0 --ka "$id"
    e2e_assert_file "$id receipt" "$E2E_LAST_RECEIPT"
    [[ -f $E2E_LAST_RECEIPT ]] || exit 1
    descriptor="$(awk -v key="KA_CONVENTION $id " 'index($0,key){print substr($0,index($0,key)+length(key))}' "$chapter")"
    read -r declared sites tolerance owner eligibility truth <<<"$descriptor"
    e2e_assert_eq "$id tier" "$declared" "$tier" --ka "$id"
    [[ -n $sites && -n $truth ]] || exit 2
    IFS=, read -ra site_list <<<"$sites"
    e2e_assert_eq "$id site count" "$(jq -er '.entries | length' "$E2E_LAST_RECEIPT")" "${#site_list[@]}" --ka "$id"
    state=pass
    index=0 bound=0
    for site in "${site_list[@]}"; do
        prefix="/entries/$index"
        row="$(e2e_get --file "$E2E_LAST_RECEIPT" "$prefix/id")"
        outcome="$(e2e_get --file "$E2E_LAST_RECEIPT" "$prefix/outcome")"
        measured="$(jq -er --argjson i "$index" '.entries[$i].measured.value // "none"' "$E2E_LAST_RECEIPT")"
        if [[ $measured != none ]]; then bound=1; fi
        case "$outcome" in
            pass)
                [[ $eligibility == eligible && -n $measured && $measured != none ]] || exit 1 ;;
            fail|control-missed)
                state=fail
                measured="$(e2e_get --file "$E2E_LAST_RECEIPT" "$prefix/first_diff")" ;;
            unbound|obligation)
                if [[ $state != fail && $measured == none ]]; then state=unbound; fi
                if [[ $state == pass ]]; then state=not-run; fi ;;
            conditional|skipped)
                if [[ $state == pass ]]; then state=not-run; fi ;;
            *) exit 2 ;;
        esac
        e2e_assert_eq "$id@$site $tier $owner $eligibility $outcome row=$state measured=$measured expected=$truth tolerance=$tolerance" "$row" "ka:$id@$site" --ka "$id"
        index=$((index+1))
    done
    if [[ $bound == 1 ]]; then
        e2e_tier "$target" "$id"
        e2e_assert_eq "$id tier exit" "$E2E_LAST_EXIT" 0 --ka "$id"
        e2e_assert_file "$id direct receipt" "$E2E_LAST_RECEIPT"
        e2e_assert_eq "$id direct selection" "$(e2e_get --file "$E2E_LAST_RECEIPT" /filter)" "$id" --ka "$id"
    fi
    case "$state" in
        pass) passed=$((passed+1)) ;;
        fail) failed=$((failed+1)) ;;
        unbound) unbound=$((unbound+1)) ;;
        not-run) not_run=$((not_run+1)) ;;
    esac
done
if [[ $dry == 1 ]]; then exit 77; fi
e2e_assert_digest_eq registry "$before" "$(digest)"
e2e_metric rows-passed "$passed" rows == 16 --observe
e2e_metric rows-failed "$failed" rows == 0
e2e_metric rows-unbound "$unbound" rows == 0 --observe
e2e_metric rows-not-run "$not_run" rows == 0 --observe
e2e_assert_eq denominator "$((passed+failed+unbound+not_run))" 16
if ((failed)); then exit 1; fi
if ((passed != 16)); then
    e2e_skip "Conventions passed=$passed failed=$failed unbound=$unbound not-run=$not_run. Owner bindings and eligibility required."
    exit 77
fi
