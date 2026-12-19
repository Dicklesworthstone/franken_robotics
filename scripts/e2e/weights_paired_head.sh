#!/usr/bin/env bash
# e2e: bead=frob-paired-head-gnvev milestone=M0 labels=m0,wsp,ackermann seed=100011 timeout_s=600 needs=cpu
# Exercise the in-process verb dispatcher and the actual checkpoint reload.
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

export RCH_REQUIRE_REMOTE=1 RCH_NO_FAIL_OPEN=1
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 8
e2e_init "weights_paired_head" "frob-paired-head-gnvev" "$@"
e2e_step "paired_replay" "Patch, reload and compare raw and projected Ackermann actions"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  e2e_skip "Dry run skips the seeded native dispatch test"
  exit 77
fi
e2e_assert_eq "fixture_seed" "${E2E_SEED}" "100011"
target_dir="$(frob_target_dir "frob-paired-${E2E_RUN_ID}")"
cd "${E2E_REPO_ROOT}"
e2e_cmd --name paired_dispatch -- env "CARGO_TARGET_DIR=${target_dir}" \
  cargo test --offline -j 1 -p frob-verbs --test cluster_weights \
  paired_ackermann_patch_reloads_and_measures_1000_seeded_pairs -- --exact --nocapture
cat "${E2E_LAST_STDERR}" >&2
cat "${E2E_LAST_STDOUT}"
e2e_assert_eq "paired_dispatch_exit" "${E2E_LAST_EXIT}" "0"
count="$(awk '/paired_ackermann seed=100011 weight=w:/ && /"pairs":1000/ && /"forward_calls":2000/ && /"plant_steps":4000/ && /"accepted":true/ {n++} END {print n+0}' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "one_measured_run" "${count}" "1"
replay="$(awk '/paired_ackermann seed=100011 weight=w:/ {sub(/^.* replay=/, ""); print}' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "precision" "$(jq -er '.precision' <<< "$replay")" f64
e2e_assert_eq "mode" "$(jq -er '.mode' <<< "$replay")" output-reynolds
e2e_assert_eq "two_views_per_pair" "$(jq -r '.forward_calls == (2 * .pairs)' <<< "$replay")" true
e2e_assert_eq "no_lane_regression" "$(jq -r '.projected_lane_mse <= .raw_lane_mse' <<< "$replay")" true
e2e_metric "raw_defect" "$(jq -er '.raw_defect' <<< "$replay")" action ">" 0.59
e2e_metric "projected_defect" "$(jq -er '.projected_defect' <<< "$replay")" action "<" \
  "$(jq -er '.eps_sym' <<< "$replay")"
# Time of suite serialization, checkpoint reload, eval and the plant steps.
# The test dispatch timer deliberately excludes compilation and patching.
dispatch_ns="$(awk '/paired_ackermann seed=100011 weight=w:/ {
  for (i=1; i<=NF; i++) if ($i ~ /^dispatch_ns=[0-9]+$/) print substr($i,13)
}' "${E2E_LAST_STDOUT}")"
e2e_metric "paired_dispatch_wall_ns" "${dispatch_ns}" "ns" ">" 0
