#!/usr/bin/env bash
# e2e: bead=SPEC-C-05 milestone=M0 labels=marrow,kinesis,lemma,frob-lie seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"

if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c05 SPEC-C-05 "$@"
dry="${E2E_DRY_RUN:-0}"
cd "$E2E_REPO_ROOT" || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c05-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 2 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-lie --test laws_c05)

# The test runner can prefix a line with the test name. Require exactly
# one occurrence of each requested field, even in the oracle transcript.
reading() {
    awk -v marker="$1" -v key="$2=" '
        index($0,marker " ") {
            for (i=1;i<=NF;i++) if (index($i,key)==1) {
                count++
                value=substr($i,length(key)+1)
            }
        }
        END { if (count!=1 || value=="") exit 1
              print value }' "$E2E_LAST_STDOUT"
}

e2e_step laws "Check retractions, guarded admission, membership and free flight"
e2e_cmd --name laws_c05 -- "${law[@]}" -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    # A partial suite can have some readings but no control runs. Do not
    # publish a successful gate measurement from that transcript.
    if [[ $E2E_LAST_EXIT != 0 ]]; then exit 1; fi
    e2e_assert_eq step_count "$(reading C05_STEP count)" 1000000
    round_trip_f64="$(reading C05_STEP double)"
    round_trip_f32="$(reading C05_STEP single)"
    e2e_assert_eq fast_spin "$(reading C05_BOUND code)" FROB-REF-212 --ka KA-052
    e2e_assert_eq speed "$(reading C05_BOUND angle)" 0.61 --ka KA-052
    e2e_assert_eq substeps "$(reading C05_BOUND count)" 4 --ka KA-052
    e2e_assert_eq exact_fallback "$(reading C05_BOUND fallback)" 9
    for precision in f32 f64; do
        e2e_assert_eq "steps-$precision" "$(reading "C05_$precision" steps)" 10000000 --ka KA-053
        e2e_metric "projected-$precision" "$(reading "C05_$precision" peak)" ulp '<=' 4 --n 10000000
        e2e_metric "free-$precision" "$(reading "C05_$precision" free)" ratio '<=' 1 --n 5
    done
    e2e_assert_eq flight_length "$(reading C05_FLIGHT steps)" 1000000 --ka KA-054
    momentum="$(reading C05_FLIGHT momentum)"
    e2e_metric flight_norm "$(reading C05_FLIGHT membership)" ulp '<=' 4 --n 1000000
    e2e_metric energy_span "$(reading C05_FLIGHT span)" J '<=' 4e-6 --n 1000000
    drift="$(reading C05_FLIGHT drift)"
    e2e_metric energy_drift "${drift#-}" J '<=' "$(reading C05_FLIGHT limit)" --n 100
    e2e_metric stage_span "$(reading C05_FLIGHT stage_span)" J '<=' 4e-6 --n 1000000
    stage_drift="$(reading C05_FLIGHT stage_drift)"
    e2e_metric stage_drift "${stage_drift#-}" J '<=' "$(reading C05_FLIGHT stage_limit)" --n 100
    e2e_metric reversal "$(reading C05_FLIGHT reverse)" norm '<=' 1e-10
    for order in order0 order1; do
        e2e_metric "$order-low" "$(reading C05_FLIGHT "$order")" order '>=' 1.9
        e2e_metric "$order-high" "$(reading C05_FLIGHT "$order")" order '<=' 2.1
    done
fi

# A build error, a different failed test or an extra failure is not a catch.
mutant() {
    local id="$1" feature="$2" expected="$3" gate=GATE-MARROW-01
    case "$id" in NC-0473|NC-0474) gate=GATE-KIN-01 ;; esac
    e2e_cmd --name "$id" --expect-exit 101 -- env "FROB_PLANTED=frob-lie/$feature" "${law[@]}" --features planted -- --test-threads=1 --format=pretty
    if [[ $dry == 1 ]]; then return 0; fi
    e2e_assert_eq "exit-$id" "$E2E_LAST_EXIT" 101 --nc "$id"
    e2e_assert_libtest_control "$id" "$gate" --exact "$expected"
}
e2e_step controls "Inject one error per build"
mutant NC-0471 nc-0471 s1_cayley_orthogonal_exact
mutant NC-0472 nc-0472 s9_membership_residual
mutant NC-0473 nc-0473 s10_free_flight
mutant NC-0474 nc-0474 s10_free_flight
mutant NC-0475 cx-025 s7_cayley_angle
mutant NC-0476 nc-0476 s8_admission_bound

if [[ $dry != 1 ]]; then
    e2e_step measurements "Report the original suite readings after the isolated controls"
    e2e_metric round_trip_f64 "$round_trip_f64" ulp '<=' 64 --n 1000000 --gate GATE-MARROW-01
    e2e_metric round_trip_f32 "$round_trip_f32" ulp '<=' 16 --n 1000000 --gate GATE-MARROW-01
    e2e_metric momentum "$momentum" relative '<=' 1e-12 --gate GATE-KIN-01 --n 1000000
fi

e2e_step tiers "Check the host and referee rows in both builds"
for mode in normal mutations; do
    if [[ $mode == normal ]]; then
        e2e_tier g0_laws KA-052
        e2e_tier g1_known_answers KA-053
        e2e_tier g1_known_answers KA-054
    else
        e2e_tier g0_laws KA-052 --mutations
        e2e_tier g1_known_answers KA-053 --mutations
        e2e_tier g1_known_answers KA-054 --mutations
    fi
done
if [[ $dry == 1 ]]; then exit 77; fi

e2e_step proof "Obtain and replay the Cayley kernel certificate"
if ! grep -Fxq 'name = "prove.kernel"' registries/verbs.toml; then
    e2e_skip "pending BD-019, BD-021 and BD-027 kernel and proof commands"
else
    e2e_cmd --name kernel -- "$FROB_BIN" --json prove kernel K-cay-step
    e2e_assert_json kernel_class /evidence/class Certified
    digest="$(e2e_get /result/certificate_hash)"
    checker="$(e2e_get /result/checker)"
    [[ -n $digest && -n $checker ]] || exit 1
    e2e_assert_json kernel_hash /evidence/receipt_hash "$digest"
    e2e_assert_json kernel_checker /evidence/checker "$checker"
    cert="$(git ls-files -- '*/K-cay-step.cert' 'K-cay-step.cert')"
    e2e_assert_file cayley_certificate "$E2E_REPO_ROOT/$cert"
    e2e_cmd --name replay -- "$FROB_BIN" --json prove verify "$E2E_REPO_ROOT/$cert"
    e2e_assert_json replay_verdict /result/rows/0/verdict accept
    e2e_assert_json replay_digest /result/rows/0/digest "$digest"
    e2e_assert_json replay_class /evidence/class Certified
    e2e_assert_json replay_checker /evidence/checker "$checker"
fi

e2e_step oracle "Check the full SE(3) dynamics oracle independently"
if [[ ! -f crates/frob-dyn/tests/free_body_oracle.rs ]]; then
    e2e_skip "pending BD-087 free_body_oracle"
else
    e2e_cmd --name oracle -- cargo test -p frob-dyn --test free_body_oracle -- --nocapture --test-threads=1
    e2e_assert_eq oracle_exit "$E2E_LAST_EXIT" 0
    e2e_metric oracle_momentum "$(reading KA-054 momentum)" relative '<=' 1e-12 --gate GATE-KIN-01
    e2e_metric oracle_membership "$(reading KA-054 membership)" ulp '<=' 4
fi
