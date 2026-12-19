#!/usr/bin/env bash
# e2e: bead=frob-n22a-02-uob1 milestone=M4 labels=control,geometry,estimation gates= seed=0 timeout_s=3500 needs=cpu plants=
# Truth and packet fixtures are constructed in estimator_scoring.rs. The
# generated debug and release transcripts carry every measured scalar.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
export RCH_REQUIRE_REMOTE=1 RCH_NO_SELF_HEALING=1 CARGO_BUILD_JOBS=1
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 6
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
e2e_init reflex_estimator_scoring frob-n22a-02-uob1 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
    printf '[dry-run] reflex_estimator_scoring.sh\n'
    exit 77
fi

# A missing field or two records for the same field both fail closed.
scoring_value() {
    awk -v key="$1" '{
        for(i=1;i+2<=NF;i++)
            if($i=="synthetic.estimator" && $(i+1)==key) { count++; value=$(i+2) }
    } END { print count==1 ? value : "missing-or-duplicate" }' "$E2E_LAST_STDOUT"
}

cd "$E2E_REPO_ROOT" || exit 1
fixture=crates/frob-control/tests/estimator_scoring.rs
debug_manifest=
for profile in debug release; do
    CARGO_TARGET_DIR="$(frob_target_dir "frob-estimator-${E2E_RUN_ID}-$profile")"
    export CARGO_TARGET_DIR
    e2e_step "$profile" "Synthetic estimator scores from $fixture in $profile"
    options=(--config profile.test.debug=0)
    if [ "$profile" = release ]; then options=(--release); fi
    e2e_cmd --name "$profile" --expect-exit 0,101 -- cargo test "${options[@]}" -j 1 -p frob-control \
        --test estimator_scoring -- --nocapture --test-threads=1
    e2e_assert_eq "$fixture.$profile.exit" "$E2E_LAST_EXIT" 0
    passed="$(awk '/test result: ok\./ {print $4}' "$E2E_LAST_STDOUT")"
    e2e_assert_eq "$fixture.$profile.passed" "$passed" 15
    e2e_assert_eq refusal "$(scoring_value refusal)" FROB-REF-464
    e2e_assert_eq calibration_seeds "$(scoring_value seed_range)" 0..199
    digest="$(scoring_value manifest)"
    if [ "$profile" = debug ]; then
        debug_manifest="$digest"
        valid=0
        if [[ "$digest" =~ ^[0-9a-f]{64}$ ]]; then valid=1; fi
        e2e_assert_eq manifest_is_blake3 "$valid" 1
    fi
    e2e_assert_eq manifest_hash "$digest" "$debug_manifest"
    e2e_assert_close metric_drift "$(scoring_value metric_drift)" 1 abs 1e-12 m
    e2e_assert_close drift_fraction "$(scoring_value drift_fraction)" 1 abs 1e-12 ratio
    e2e_assert_close roll_drift "$(scoring_value roll_drift)" 0.08723877473 abs 1e-10 m
    e2e_assert_close alignment_rms "$(scoring_value alignment_rms)" 0.2887 abs 5e-5 m
    while read -r key op limit unit; do
        e2e_assert_num "$key" "$(scoring_value "$key")" "$op" "$limit" "$unit"
    done <<'FIELDS'
gauge_error < 1e-12 m
rms_search_error < 1e-9 m
chi3_error < 1e-8 ratio
chi12_error < 1e-8 ratio
nis_inside >= 180 seeds
nees_inside >= 180 seeds
false_alarms <= 2 seeds
bias_coverage < 0.8 ratio
bias_nees > 20.515 ratio
inflated_drift_only == 1 count
horizontal_ratio < 0.1 ratio
yaw_variance_change < 1e-12 rad2
paired_packets == 35 packets
accepted_rows == 6 count
charts == 3 count
mixed_dof == 5 count
FIELDS
done
