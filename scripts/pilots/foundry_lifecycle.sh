#!/usr/bin/env bash
# e2e: bead=N31b-11 milestone=M6 labels=foundry,moonshot,pilot gates=KILL-LIFECYCLE seed=0 needs=cpu plants=average-input,step-across-collapse,compression-500,window-20.125
#
# Registered pilot runner for PILOT-FOUNDRY-04 (N31b-11, BD-423, §31.14, §31.19, KILL-LIFECYCLE).
# Runs the standalone zero-workspace-crate f64 program `tools/pilots/foundry_lifecycle`
# comparing two-timescale averaging against a 100-hour (1.8e8-step at 500 Hz) RK4 reference.
#
# Convention 15: exits 0 whenever the measurement completed cleanly and all self-checks
# and negative controls passed, whatever verdict (`falsifier-rejected` or `falsifier-holds`)
# the measurement produces. Exits non-zero only on a broken step, failed self-check, or
# uncaught control.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/../e2e/lib.sh"

MEASURE_ONLY="0"
PASS_ARGS=()
for arg in "$@"; do
  if [ "$arg" = "--measure-only" ]; then
    MEASURE_ONLY="1"
  else
    PASS_ARGS=(${PASS_ARGS[@]+"${PASS_ARGS[@]}"} "$arg")
  fi
done

cd "${E2E_REPO_ROOT}" || exit 2
e2e_init "pilot_foundry_lifecycle" "N31b-11" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "KILL-LIFECYCLE"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] foundry_lifecycle.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

PILOT_MANIFEST="${E2E_REPO_ROOT}/tools/pilots/foundry_lifecycle/Cargo.toml"
PROTOCOL_FILE="${E2E_REPO_ROOT}/docs/pilots/foundry-lifecycle.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n31b-11-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/pilot}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_foundry_lifecycle"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Step 1: register (verify frozen protocol file exists and unit self-checks pass)
# ---------------------------------------------------------------------------
e2e_step "register" "Verify frozen protocol and run standalone unit self-checks"
e2e_assert_file "protocol_exists" "${PROTOCOL_FILE}" --gate "KILL-LIFECYCLE"
e2e_cmd --name "cargo_test_foundry_lifecycle" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  cargo test --locked --offline -j 2 --manifest-path "${PILOT_MANIFEST}" -- --test-threads=1
e2e_assert_eq "self_checks_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-LIFECYCLE"

# ---------------------------------------------------------------------------
# Step 2: reference & compressed measurement (twice for bit-identical determinism)
# ---------------------------------------------------------------------------
e2e_step "reference" "Build release binary and run 100-hour direct RK4 reference (1.8e8 steps)"
PILOT_BIN="${FROB_FOUNDRY_LIFECYCLE_BIN:-${CARGO_DIR}/release/foundry_lifecycle_pilot}"
if [ ! -x "${PILOT_BIN}" ]; then
  e2e_cmd --name "cargo_build_foundry_lifecycle" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
    cargo build --locked --offline -j 2 --release --manifest-path "${PILOT_MANIFEST}"
  e2e_assert_eq "build_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-LIFECYCLE"
fi
e2e_assert_file "pilot_bin_exists" "${PILOT_BIN}" --gate "KILL-LIFECYCLE"

RUN1_JSON="${SCRATCH}/receipt_run1.json"
RUN2_JSON="${SCRATCH}/receipt_run2.json"

e2e_step "compressed" "Run reference, two-timescale compressed solver, and determinism replay"
e2e_cmd --name "pilot_run_1" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN1_JSON}"
e2e_assert_eq "pilot_run_1_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-LIFECYCLE"
if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

e2e_cmd --name "pilot_run_2_determinism" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN2_JSON}"
e2e_assert_eq "pilot_run_2_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-LIFECYCLE"

D1="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN1_JSON}")"
D2="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN2_JSON}")"
e2e_assert_digest_eq "determinism_identical_receipt" "${D1}" "${D2}" --gate "KILL-LIFECYCLE"

e2e_assert_json "pilot_id_exact" "/pilot_id" "PILOT-FOUNDRY-04" --gate "KILL-LIFECYCLE"
e2e_assert_json "protocol_blake3_exact" "/protocol_blake3" "blake3:378b1177bb6bacee6ad66fa958bce484bc3073168f1c72c82738cb325d9d5bd0" --gate "KILL-LIFECYCLE"
e2e_assert_json "compression_basis_steps" "/compression_basis" "simulated_steps" --gate "KILL-LIFECYCLE"
e2e_assert_json "steps_reference_exact" "/steps_reference" "180000000" --gate "KILL-LIFECYCLE"

STEPS_REF="$(e2e_get --file "${RUN1_JSON}" /steps_reference)"
STEPS_COMP="$(e2e_get --file "${RUN1_JSON}" /steps_compressed)"
COMPRESSION="$(e2e_get --file "${RUN1_JSON}" /compression)"
Z_ERR_MAX="$(e2e_get --file "${RUN1_JSON}" /z_error_max)"
RET_Z="$(e2e_get --file "${RUN1_JSON}" /controls/planted_collapse/returned_to_full_resolution_at_z)"
VERDICT="$(e2e_get --file "${RUN1_JSON}" /verdict)"

e2e_metric "steps_reference" "${STEPS_REF}" "steps" --observe
e2e_metric "steps_compressed" "${STEPS_COMP}" "steps" --observe
e2e_metric "compression" "${COMPRESSION}" "ratio" ">=" "50" --observe --gate "KILL-LIFECYCLE"
e2e_metric "z_error_max" "${Z_ERR_MAX}" "fraction" "<=" "0.05" --observe --gate "KILL-LIFECYCLE"
e2e_metric "returned_to_full_resolution_at_z" "${RET_Z}" "state" "<" "0.84" --observe --gate "KILL-LIFECYCLE"

case "${VERDICT}" in
  falsifier-rejected|falsifier-holds|inconclusive)
    e2e_assert_eq "verdict_vocabulary_valid" "${VERDICT}" "${VERDICT}" --gate "KILL-LIFECYCLE"
    ;;
  *)
    e2e_assert_eq "verdict_vocabulary_valid" "${VERDICT}" "falsifier-rejected|falsifier-holds|inconclusive" --gate "KILL-LIFECYCLE"
    exit 1
    ;;
esac

# ---------------------------------------------------------------------------
# Step 3: controls (four planted controls + known answers + edited protocol)
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify known answers and all four planted controls (average-input, step-across-collapse, compression-500, window-20.125) plus tampered protocol"
e2e_assert_json "known_answers_ok" "/known_answers/ok" "true" --gate "KILL-LIFECYCLE"
e2e_assert_json "control_average_input_caught" "/controls/average_input/caught" "true" --gate "KILL-LIFECYCLE"
e2e_assert_json "control_planted_collapse_before_z_star" "/controls/planted_collapse/returned_before_z_star" "true" --gate "KILL-LIFECYCLE"
e2e_assert_json "control_potency_500x_failed_threshold" "/controls/potency_500x/failed_threshold" "true" --gate "KILL-LIFECYCLE"
e2e_assert_json "control_non_integer_window_20_125" "/controls/non_integer_window/bias_matches_ka750" "true" --gate "KILL-LIFECYCLE"

EDITED_PROTO="${SCRATCH}/foundry-lifecycle-edited.md"
cp "${PROTOCOL_FILE}" "${EDITED_PROTO}"
printf '\n<!-- post-registration tamper -->\n' >> "${EDITED_PROTO}"
e2e_expect_caught "control_edited_protocol_refused" --gate "KILL-LIFECYCLE" -- \
  "${PILOT_BIN}" --protocol "${EDITED_PROTO}"
EDITED_MATCH="0"
if grep -F "protocol-edited-after-registration" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  EDITED_MATCH="1"
fi
e2e_assert_eq "control_edited_protocol_reason" "${EDITED_MATCH}" "1" --gate "KILL-LIFECYCLE"

# ---------------------------------------------------------------------------
# Step 4: record (native pilot register & printout check)
# ---------------------------------------------------------------------------
if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native register and printout checks skipped under --measure-only"
  exit 0
fi

e2e_step "record" "Verify pilots.toml, docs/delivery/pilots.md printout, and row-specific register tests"
PILOTS_TARGET="${TARGET_BASE}/conformance"
mkdir -p "${PILOTS_TARGET}"
e2e_cmd --name "pilots_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots -- \
  check --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "pilots_check_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-LIFECYCLE"

e2e_cmd --name "pilots_printout_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots -- \
  printout --root "${E2E_REPO_ROOT}" --check
e2e_assert_eq "pilots_printout_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-LIFECYCLE"
