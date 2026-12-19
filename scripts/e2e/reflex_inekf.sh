#!/usr/bin/env bash
# e2e: bead=frob-bd-114-nbcft milestone=M4 labels=control,geometry,estimation gates=GATE-REFLEX-03 seed=1 timeout_s=3500 needs=cpu plants=
# Synthetic library evidence only. The downstream referee owns gate registration.
set -euo pipefail
export LC_ALL=C RCH_REQUIRE_REMOTE=1 RCH_NO_SELF_HEALING=1 CARGO_BUILD_JOBS=1
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 6
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
e2e_init reflex_inekf frob-bd-114-nbcft "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
    printf '[dry-run] reflex_inekf.sh\n'
    exit 77
fi
cd "$E2E_REPO_ROOT" || exit 1
fixture=fixtures/reflex/synthetic_trot.json
e2e_step fixture "Independent analytic IMU and contact streams in $fixture"
e2e_assert_file synthetic_trot "$fixture"

# Remove the libtest line prefix and timing text only. Retain the native
# decimal bytes and order, including the adverse controls and every SVD.
baseline=
for profile in debug release; do
    options=(--config profile.test.debug=0)
    if [ "$profile" = release ]; then options=(--release); fi
    CARGO_TARGET_DIR="$(frob_target_dir "frob-inekf-${E2E_RUN_ID}-$profile")"
    export CARGO_TARGET_DIR
    for repetition in 1 2; do
        label="${profile}_${repetition}"
        e2e_step "$label" "Native $label on $fixture, trot seeds 1..50, rank seeds 1..1000"
        e2e_cmd --name "$label" --expect-exit 0,101 -- cargo test "${options[@]}" -j 1 -p frob-control \
            --test inekf -- --nocapture --test-threads=1
        if [ "$E2E_LAST_EXIT" != 0 ]; then
            first="$(awk '/seed=.*tick=/{ print; exit }' "$E2E_LAST_STDERR" "$E2E_LAST_STDOUT")"
            e2e_assert_eq "$fixture.$label.first_failure" "${first:-no-seed-diagnostic}" no-failures
            exit 1
        fi
        passed="$(awk '/test result: ok\./ {print $4}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$label.passed" "$passed" 22
        metrics="$E2E_WORK_DIR/$label.metrics"
        awk 'index($0,"INEKF ") {print substr($0,index($0,"INEKF ")+6)}' "$E2E_LAST_STDOUT" > "$metrics"
        if [ -z "$baseline" ]; then baseline="$metrics"; fi
        same=0
        if cmp "$baseline" "$metrics"; then same=1; fi
        e2e_assert_eq "$label.identical_bytes" "$same" 1
    done
done

# Validate cardinality, ranges and both sides of the rank gap independently
# of libtest status. The first invalid record includes its seed and tick.
e2e_step scoring "Gauge, calibration, drift and adverse controls on $fixture"
summary="$(awk '
    function fail(reason) {if (!bad) problem=reason " " $0; bad=1}
    BEGIN {
        width["trot"]=15; width["rank"]=13; width["log"]=4; width["gyro"]=4
        width["slip"]=6; width["wheel"]=5; width["bias"]=9; width["calibration"]=6
        width["gauge"]=4; width["symmetry"]=5; width["deriv"]=4
        width["transport"]=3; width["oracle"]=4; width["coverage"]=12
    }
    {
        if (!($1 in width) || NF!=width[$1]) {fail("bad-record"); next}
        n[$1]++
        for (i=2;i<=NF;i++) {
            if ($1=="trot" && (i==4 || i==5)) {
                if (length($i)!=64 || $i !~ /^[0-9a-f]+$/) fail("bad-hash")
            } else if ($i !~ /^[0-9]+([.][0-9]+)?([eE][-+]?[0-9]+)?$/) fail("bad-number")
        }
        if (($1=="trot" || $1=="rank" || $1=="log" || $1=="coverage") && $2!=n[$1]) fail("bad-seed")
    }
    $1=="rank" {
        if ($3!=25 || $4!=4 || $5!=3 || $11<=0 || $13<=0 ||
            $9>=1e-10*$11 || $10<=1e-6*$11 || $12<=1e-6*$13) fail("bad-rank")
    }
    $1=="trot" {
        if ($2==1) model=$4
        if ($3!=4000 || $4!=model || $15!=23520 || $7>$8 || $9>=0.2 || $10>=0.02) fail("bad-trot")
        if (($6>=$7 && $6<=$8)!=$11) fail("bad-NIS")
        accepted+=$11
    }
    $1=="coverage" {
        if ($3!=4000 || $4>1 || $5>1 || $8>1 || $9>1 ||
            $6 !~ /^[01]$/ || $7 !~ /^[01]$/ || $10 !~ /^[01]$/ || $11 !~ /^[01]$/) fail("bad-coverage")
    }
    $1=="calibration" {
        reported=$2
        if ($3!=50 || $4<$5 || $4>$6) fail("bad-endpoint-NEES")
    }
    END {
        for (key in width) {
            goal=key=="rank" ? 1000 : (key=="trot" || key=="log" || key=="coverage" ? 50 : 1)
            if (n[key]!=goal) fail("bad-count-" key)
        }
        if (reported!=accepted) fail("bad-inside-count")
        print bad ? problem : "valid"
    }
' "$baseline")"
e2e_assert_eq "$fixture.complete_records" "$summary" valid
if [ "$summary" != valid ]; then exit 1; fi

# Each 20-second run has a matched rank and log-linearity stress test.
# Keep all 1,000 spectra in the command artifact, including rows 51..1000
# whose singular-value bounds are checked above.
model="$(awk '$1=="trot"{print $4;exit}' "$baseline")"
flags=0
comparator_flags=0
while read -r -a row; do
    seed="${row[1]}"
    case "${row[0]}" in
        coverage)
            flags=$((flags + row[5]))
            comparator_flags=$((comparator_flags + row[9]))
            e2e_step "trot_$seed" "$fixture seed=$seed tick=4000"
            e2e_metric "observable_coverage_$seed" "${row[3]}" ratio
            e2e_metric "relative_coverage_$seed" "${row[4]}" ratio
            e2e_metric "overconfident_$seed" "${row[5]}" count
            e2e_metric "drifting_$seed" "${row[6]}" count
            e2e_metric "comparator_observable_coverage_$seed" "${row[7]}" ratio
            e2e_metric "comparator_relative_coverage_$seed" "${row[8]}" ratio
            e2e_metric "comparator_overconfident_$seed" "${row[9]}" count
            e2e_metric "comparator_drifting_$seed" "${row[10]}" count
            e2e_metric "comparator_nees_$seed" "${row[11]}" ratio
            ;;
        trot)
            e2e_step "drift_$seed" "$fixture seed=$seed tick=4000 scorer=${row[4]}"
            e2e_assert_eq "seed_${seed}_filter_digest" "${row[3]}" "$model"
            e2e_metric "nis_$seed" "${row[5]}" ratio --interval "${row[6]}" "${row[7]}" --n 3920
            e2e_metric "drift_m_$seed" "${row[8]}" m '<' 0.2
            e2e_metric "drift_fraction_$seed" "${row[9]}" ratio '<' 0.02
            e2e_metric "nees_$seed" "${row[11]}" ratio
            e2e_metric "comparator_drift_$seed" "${row[12]}" m
            e2e_metric "comparator_nis_$seed" "${row[13]}" ratio
            ;;
        rank)
            if [ "$seed" -le 50 ]; then
                e2e_metric "rank_nullity_$seed" "${row[3]}" count '==' 4
                e2e_metric "comparator_nullity_$seed" "${row[4]}" count '==' 3
                for i in 1 2 3 4 5; do
                    e2e_metric "sv${i}_$seed" "${row[i+4]}" ratio
                done
            fi
            ;;
        log) e2e_metric "log_error_$seed" "${row[3]}" ratio '<' 1e-9 ;;
        gyro) e2e_metric gyro_bias_departure "${row[3]}" ratio '>' 1e-9 ;;
        gauge) e2e_metric gauge_discrepancy "${row[3]}" mixed_si '<' 1e-12 ;;
        deriv)
            e2e_metric differential_error "${row[2]}" ratio '<' 1e-6 --n "${row[1]}"
            e2e_metric sign_flip "${row[3]}" m/s2 '>' 19
            ;;
        transport) e2e_metric covariance_error "${row[2]}" mixed_si '<' 1e-12 --n "${row[1]}" ;;
        oracle)
            e2e_metric left_axes_changed "${row[1]}" count '==' 100
            e2e_metric invariant_error "${row[3]}" ratio '<' 1e-12
            ;;
        symmetry)
            e2e_metric frame_permutation "${row[3]}" mixed_si '<' 1e-10
            e2e_metric wrong_gyro_sign "${row[4]}" mixed_si '>' 0.01
            ;;
        bias)
            e2e_assert_eq frozen_clean_flag "${row[3]}" 0
            e2e_assert_eq frozen_planted_flag "${row[4]}" 1
            e2e_metric nominal_coverage "${row[5]}" ratio
            e2e_metric planted_coverage "${row[6]}" ratio
            ;;
        slip)
            e2e_metric contact_downweighted "${row[3]}" count '==' 45
            e2e_metric slip_drift "${row[4]}" ratio '<' 0.02
            e2e_metric trusted_slip "${row[5]}" ratio '>' 0.02
            ;;
        wheel) e2e_metric wheel_drift "${row[3]}" ratio '<' 0.02 ;;
        calibration)
            e2e_metric accepted_nis "${row[1]}" seeds '>=' 43 --n "${row[2]}" --gate GATE-REFLEX-03
            e2e_metric endpoint_nees "${row[3]}" ratio --interval "${row[4]}" "${row[5]}" --n "${row[2]}"
            ;;
    esac
done < "$baseline"
e2e_step totals "Unplanted warnings across the 50 independent synthetic runs"
e2e_metric overconfident_runs "$flags" seeds --n 50
e2e_metric comparator_overconfident_runs "$comparator_flags" seeds --n 50
