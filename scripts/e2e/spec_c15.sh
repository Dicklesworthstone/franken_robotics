#!/usr/bin/env bash
# e2e: bead=SPEC-C-15 milestone=M1 labels=arena,lemma,frob-arena seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"

if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c15 SPEC-C-15 "$@"
dry="${E2E_DRY_RUN:-0}"
cd "$E2E_REPO_ROOT" || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c15-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 2 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-arena --test laws_c15)

reading() {
    awk -v marker="C15_$1" -v field="$2=" '
        index($0, marker " ") {
            for (i=1; i<=NF; i++) if (index($i,field)==1) {
                hits++
                value=substr($i,length(field)+1)
            }
        }
        END { if (hits!=1 || value=="") exit 1
              print value }' "$E2E_LAST_STDOUT"
}

check_counts() {
    local landmark="$1" field
    shift
    for field in pairs prefer inferior tie inconclusive; do
        e2e_assert_eq "$landmark-$field" "$(reading "$landmark" "$field")" "$1"
        shift
    done
}

e2e_step laws "Compare the betting process and the sealed fixed-size design"
e2e_cmd --name laws_c15 -- "${law[@]}" -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    if [[ $E2E_LAST_EXIT != 0 ]]; then exit 1; fi
    e2e_assert_eq studies "$(reading NULL studies)" 10000 --ka KA-088
    e2e_assert_eq horizon "$(reading NULL pairs)" 500
    e2e_metric crossings "$(reading NULL crossings)" studies '<=' 565 --n 10000
    e2e_metric repeated "$(reading NULL repeated)" studies '>' 565 --n 10000
    e2e_metric hindsight "$(reading NULL hindsight)" studies '>' 565 --n 10000
    e2e_assert_eq clean "$(reading ODDS clean)" 16 --ka KA-089
    e2e_assert_eq one "$(reading ODDS one)" 22 --ka KA-089
    e2e_assert_eq two "$(reading ODDS two)" 29 --ka KA-089
    check_counts N64 2145 521 521 0 1103
    check_counts N86 3828 1031 1031 1 1765
    check_counts N128 8385 2517 2517 4 3347
    check_counts N256 33153 11384 11384 39 10346
fi

mutant() {
    local id="$1" feature="$2" expected="$3" gate=GATE-ATEL-06
    case "$id" in
        NC-0508|NC-0509|NC-0517|NC-0521) gate=GATE-QUAL-01 ;;
        NC-0510|NC-0511|NC-0523) gate=GATE-ARENA-05 ;;
    esac
    e2e_cmd --name "$id" --expect-exit 101 -- env "FROB_PLANTED=frob-arena/$feature" "${law[@]}" --features planted -- --test-threads=1 --format=pretty
    if [[ $dry == 1 ]]; then return 0; fi
    e2e_assert_eq "exit-$id" "$E2E_LAST_EXIT" 101 --nc "$id"
    e2e_assert_libtest_control "$id" "$gate" --exact "$expected"
}
e2e_step controls "Require exactly the targeted failure in each isolated build"
mutant NC-0508 nc-0508 s1_null_calibration
mutant NC-0509 nc-0509 s1_predictable_bets
mutant NC-0510 nc-0510 s2_promotion_table
mutant NC-0511 nc-0511 s2_rejection_table
mutant NC-0512 nc-0512 s3_reachability_64
mutant NC-0513 nc-0513 s3_reachability_86
mutant NC-0514 nc-0514 s3_reachability_128
mutant NC-0515 nc-0515 s3_reachability_256
mutant NC-0516 nc-0516 s3_perfect_concordance
mutant NC-0517 nc-0517 s4_level_series
mutant NC-0518 nc-0518 s5_mixed_types_refused
mutant NC-0519 cx-040 s6_unreachable_verdict_refused
mutant NC-0520 nc-0520 s7_uncontrolled_class_refused
mutant NC-0521 nc-0521 s8_proper_scores
mutant NC-0522 nc-0522 pair_accounting_identity
mutant NC-0523 nc-0523 s2_envelope_frozen
mutant NC-0524 nc-0524 s7_pairing_preconditions

e2e_step tiers "Host reference rows in both modes"
for mode in normal mutations; do
    flags=()
    if [[ $mode == mutations ]]; then flags=(--mutations); fi
    e2e_tier g0_laws KA-088 "${flags[@]}"
    e2e_tier g1_known_answers KA-089 "${flags[@]}"
    e2e_tier g0_laws KA-090 "${flags[@]}"
    e2e_tier g0_laws KA-091 "${flags[@]}"
done
if [[ $dry == 1 ]]; then exit 77; fi

# The production clauses become mandatory as their verbs arrive (N10a-01 §6).
registered() { grep -Fxq "name = \"$1\"" registries/verbs.toml; }
preanalysis() {
    local n="$1" total="$2" wins="$3" ties="$4" unsure="$5" hash tie_present
    e2e_cmd --name "preanalyze-$n" -- "$FROB_BIN" eval preanalyze --rule paired-clopper-pearson/1 --n "$n" --level 0.05 --margin 0.05 --json
    e2e_assert_json "total-$n" /result/outcomes "$total"
    e2e_assert_json "wins-$n" /result/counts/promote "$wins"
    e2e_assert_json "inferior-$n" /result/counts/inferior "$wins"
    e2e_assert_json "ties-$n" /result/counts/practical-tie "$ties"
    e2e_assert_json "unsure-$n" /result/counts/inconclusive "$unsure"
    e2e_assert_json "level-$n" /result/interval_level 39/40
    e2e_assert_json "evidence-$n" /evidence/class Tested
    tie_present="$(jq -r '.result.reachable | index("practical-tie") != null' "$E2E_LAST_STDOUT")"
    if [[ $ties == 0 ]]; then
        e2e_assert_eq "reachable-$n" "$tie_present" false
    else
        e2e_assert_eq "reachable-$n" "$tie_present" true
    fi
    hash="$(e2e_get /result/hash)"
    [[ $hash =~ ^b3:[0-9a-f]{64}$ ]] || exit 1
    e2e_cmd --name "replay-$n" -- "$FROB_BIN" eval preanalyze --rule paired-clopper-pearson/1 --n "$n" --level 1/20 --margin 0.05 --json
    e2e_assert_json "stable-hash-$n" /result/hash "$hash"
}

e2e_step planner "Reproduce the fixed-n tables and the level-bound record"
if registered eval.preanalyze; then
    preanalysis 64 2145 521 0 1103
    preanalysis 86 3828 1031 1 1765
else
    e2e_skip "path-pending N24b-06 eval.preanalyze"
fi

# Bind the live manifests and arm arguments at BD-124/BD-262. Read
# one argument per line so no shell evaluation touches a stored request.
for verb in study.plan eval.compare; do
    e2e_step "${verb//./-}" "Check the refusal code and repair on $verb"
    # eval.compare already compares two designs; these refusals and their requests come with BD-262.
    if ! registered "$verb" || ! ls fixtures/arena/c15-unreachable.* > /dev/null 2>&1; then
        e2e_skip "path-pending BD-124 and BD-262 for $verb"
        continue
    fi
    for defect in unreachable mixed; do
        case "$verb/$defect" in
            study.plan/unreachable) code=FROB-REF-532 ;;
            study.plan/mixed) code=FROB-REF-552 ;;
            eval.compare/unreachable) code=FROB-REF-555 ;;
            eval.compare/mixed) code=FROB-REF-553 ;;
        esac
        if [[ $verb == study.plan ]]; then
            args=(study plan "fixtures/arena/c15-$defect.json")
        else
            args=(eval compare)
            while IFS= read -r arg || [[ -n $arg ]]; do args+=("$arg"); done < "fixtures/arena/c15-$defect.args"
            args+=(--key "spec-c15-$defect")
        fi
        e2e_expect_refusal "$code" 3 -- "$FROB_BIN" "${args[@]}" --json
        if [[ $defect == unreachable ]]; then
            grep -Fq 'first reachable at n = 86' "$E2E_LAST_STDOUT" || exit 1
        fi
    done
done
