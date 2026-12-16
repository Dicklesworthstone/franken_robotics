#!/usr/bin/env bash
# e2e: bead=N20a-29 milestone=M6 labels=sensorium,frontier,pilot seed=0 timeout_s=600 needs=cpu plants=one-event-per-crossing,one-way-extinction
#
# Analytic fixture and funding-rule verification for the three late Frontier sensor models
# (N20a-29, WP-74, §20.6, §20.7, §19.3.1): event-camera, retro-bloom, volume-backscatter.
#
# No `frob` verb is involved (ADR-GAUNT-01). Reads `pilots.toml` read-only via the
# `frob-conformance --example pilots` driver, verifies N20a-30 is not funded until a task
# registers a model, and runs the closed-form unit tests and both planted negative controls
# (`one-event-per-crossing` and `one-way-extinction`).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

cd "${E2E_REPO_ROOT}" || exit 2
e2e_init "pilot_frontier_sensors" "N20a-29" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_frontier_sensors.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n20a-29-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"
SCRATCH="${E2E_WORK_DIR}/scratch_frontier_sensors"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Planted defects (`--verify-plants`): the analytic tests run with the planted mutant in place
# of the honest model (FROB_PILOT_PLANT), so their truth checks must fail.
# ---------------------------------------------------------------------------
for _plant in one-event-per-crossing one-way-extinction; do
  if e2e_plant "${_plant}"; then
    e2e_step "plant_${_plant}" "Run the analytic tests with the ${_plant} mutant as the model under test"
    e2e_cmd --name "plant_${_plant}" -- \
      env "FROB_TEST_SEED=0" "FROB_PILOT_PLANT=${_plant}" "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
      cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance \
      --test pilot_frontier_sensors -- --nocapture
    e2e_assert_eq "${_plant}:analytic_tests_exit" "${E2E_LAST_EXIT}" "0"
    exit 0
  fi
done

# ---------------------------------------------------------------------------
# Step 1: Read-only pilot register & funding status for N20a-30
# ---------------------------------------------------------------------------
e2e_step "register_check" "Check pilots.toml funding status for N20a-30 across event-camera, retro-bloom, and volume-backscatter"
PILOTS_CMD=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}"
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots --)

e2e_cmd --name "fundable_n20a_30" -- "${PILOTS_CMD[@]}" fundable --root "${E2E_REPO_ROOT}" --bead N20a-30 --json
e2e_assert_eq "fundable_n20a_30_exit" "${E2E_LAST_EXIT}" "0"

PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
for model in event-camera retro-bloom volume-backscatter; do
  PROTO_REL="docs/pilots/sense-${model}.md"
  if grep -F "${PROTO_REL}" "${PILOTS_TOML}" >/dev/null 2>&1; then
    e2e_assert_file "${model}_protocol_present" "${E2E_REPO_ROOT}/${PROTO_REL}"
  else
    # No task registered this model in pilots.toml yet: confirm N20a-30 is not funded.
    e2e_assert_json "${model}_not_funded_without_task" "/fundable" "false"
  fi
done

# ---------------------------------------------------------------------------
# Step 2: Closed-form analytic fixture tests & both planted negative controls
# ---------------------------------------------------------------------------
e2e_step "analytic_fixtures" "Run closed-form unit tests and negative controls (one-event-per-crossing, one-way-extinction)"
e2e_cmd --name "cargo_test_pilot_frontier_sensors" -- \
  env "FROB_TEST_SEED=0" "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance \
  --test pilot_frontier_sensors -- --nocapture
e2e_assert_eq "pilot_frontier_sensors_test_exit" "${E2E_LAST_EXIT}" "0"

METRICS_JSON="${SCRATCH}/frontier_sensors_metrics.json"
sed -n 's/^FRONTIER_SENSORS_METRICS //p' "${E2E_LAST_STDOUT}" | head -n 1 > "${METRICS_JSON}"
e2e_assert_file "metrics_json_emitted" "${METRICS_JSON}"

EV_PER_PX="$(e2e_get --file "${METRICS_JSON}" /events_per_pixel)"
ROW_EVENTS="$(e2e_get --file "${METRICS_JSON}" /row_events)"
SB_FIRST="$(e2e_get --file "${METRICS_JSON}" /sb_first_gate)"
SB_DECAY="$(e2e_get --file "${METRICS_JSON}" /sb_decay_0p5m)"
BLOOM_DSAT="$(e2e_get --file "${METRICS_JSON}" /bloom_d_sat_m)"
COST_LIMIT="$(e2e_get --file "${METRICS_JSON}" /cost_limit)"

e2e_metric "event_camera_events_per_pixel" "${EV_PER_PX}" "events" "==" "6"
e2e_metric "event_camera_row_events" "${ROW_EVENTS}" "events" "==" "600"
e2e_metric "backscatter_first_gate_sb" "${SB_FIRST}" "return" ">=" "0.05"
e2e_metric "backscatter_decay_0p5m_sb" "${SB_DECAY}" "return" "<" "0.05"
e2e_metric "bloom_threshold_range_m" "${BLOOM_DSAT}" "m" ">" "2.23"
e2e_metric "cost_fraction_limit" "${COST_LIMIT}" "fraction" "<=" "0.25"
