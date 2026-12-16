#!/usr/bin/env bash
# e2e: bead=N20a-18 milestone=M6 labels=frob-sense,frontier,m6,pilot,sensorium seed=18 timeout_s=600 needs=cpu plants=centre-sampling-taxel
#
# Analytic Hertz indentation pilot and funding-rule verification for tactile arrays
# (N20a-18, WP-74, BD-418, §20.5, §20.7, KILL-TAXEL, KA-523).
#
# Reads `pilots.toml` read-only for N20a-19 and WP-74, runs the standalone double-precision
# host script in `tools/pilots/tactile_arrays/`, and runs the in-workspace re-derivation
# (`pilot_tactile_arrays`) including the centre-sampling negative control.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

cd "${E2E_REPO_ROOT}" || exit 2
e2e_init "pilot_tactile_arrays" "N20a-18" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_tactile_arrays.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n20a-18-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"
SCRATCH="${E2E_WORK_DIR}/scratch_tactile_arrays"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Planted defect (`--verify-plants`): the oracle tests sample each taxel at its centre
# (FROB_PILOT_PLANT) instead of integrating its footprint, so the KA-523 checks must fail.
# ---------------------------------------------------------------------------
if e2e_plant "centre-sampling-taxel"; then
  e2e_step "plant_centre_sampling_taxel" "Run the oracle tests with centre-sampled taxels as the model under test"
  e2e_cmd --name "plant_centre-sampling-taxel" -- \
    env "FROB_TEST_SEED=18" "FROB_PILOT_PLANT=centre-sampling-taxel" "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance \
    --test pilot_tactile_arrays -- --nocapture
  e2e_assert_eq "centre-sampling-taxel:oracle_tests_exit" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Standalone double-precision host Hertz fixture & unit tests
# ---------------------------------------------------------------------------
e2e_step "host_fixture" "Run standalone double-precision Hertz indentation oracle and unit tests"
e2e_cmd --name "python_tactile_unittest" -- \
  python3 -B -m unittest discover -s "${E2E_REPO_ROOT}/tools/pilots/tactile_arrays" -v
e2e_assert_eq "python_tactile_unittest_exit" "${E2E_LAST_EXIT}" "0"

HOST_JSON="${SCRATCH}/tactile_host_oracle.json"
e2e_cmd --name "python_tactile_json" -- \
  python3 -B "${E2E_REPO_ROOT}/tools/pilots/tactile_arrays/tactile_arrays.py" --json
e2e_assert_eq "python_tactile_json_exit" "${E2E_LAST_EXIT}" "0"
cp "${E2E_LAST_STDOUT}" "${HOST_JSON}"

P0_KPA="$(e2e_get --file "${HOST_JSON}" /oracle/p0_kpa)"
RHO_S_MM="$(e2e_get --file "${HOST_JSON}" /oracle/rho_s_mm)"
DELTA_P_N="$(e2e_get --file "${HOST_JSON}" /oracle/delta_p_n)"
e2e_metric "hertz_peak_pressure_kpa" "${P0_KPA}" "kPa" ">" "298.0"
e2e_metric "saturation_radius_mm" "${RHO_S_MM}" "mm" ">" "2.96"
e2e_metric "clipped_load_n" "${DELTA_P_N}" "N" ">" "1.45"

# ---------------------------------------------------------------------------
# Step 2: Read-only pilot register & funding status for N20a-19 and WP-74
# ---------------------------------------------------------------------------
e2e_step "register_check" "Check pilots.toml funding status for N20a-19 and WP-74"
PILOTS_CMD=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}"
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots --)

e2e_cmd --name "fundable_n20a_19" -- "${PILOTS_CMD[@]}" fundable --root "${E2E_REPO_ROOT}" --bead N20a-19 --json
e2e_assert_eq "fundable_n20a_19_exit" "${E2E_LAST_EXIT}" "0"
if ! grep -F "docs/pilots/sense-tactile-arrays.md" "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" >/dev/null 2>&1; then
  e2e_assert_json "n20a_19_not_funded_without_task" "/fundable" "false"
fi

e2e_cmd --name "fundable_wp_74" -- "${PILOTS_CMD[@]}" fundable --root "${E2E_REPO_ROOT}" --package WP-74 --json
e2e_assert_eq "fundable_wp_74_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 3: In-workspace oracle re-derivation & centre-sampling negative control
# ---------------------------------------------------------------------------
e2e_step "workspace_oracle" "Run in-workspace pilot_tactile_arrays oracle and centre-sampling negative control"
e2e_cmd --name "cargo_test_pilot_tactile_arrays" -- \
  env "FROB_TEST_SEED=18" "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance \
  --test pilot_tactile_arrays -- --nocapture
e2e_assert_eq "pilot_tactile_arrays_test_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_pilot_tactile_arrays_mutations" -- \
  env "FROB_TEST_SEED=18" "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance \
  --features gauntlet-mutations --test pilot_tactile_arrays -- centre_sampling_mutant_fails --nocapture
e2e_assert_eq "centre_sampling_mutant_caught" "${E2E_LAST_EXIT}" "0"
