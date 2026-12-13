#!/usr/bin/env bash
# e2e: bead=N31b-08 milestone=M4 labels=foundry,frob-foundry,frontier,m4,pilot gates=KILL-TOLERANCE seed=5634901381148442625 timeout_s=600 needs=cpu
#
# Registered pilot runner for PILOT-FOUNDRY-01 (N31b-08, §31.11, §31.19, KILL-TOLERANCE).
# Runs the standalone sibling-linked crate `tools/pilots/foundry_tolerance` against
# `../frankensim/crates/fs-toleralloc` (zero product code changes).
#
# Convention 15: exits 0 whenever the measurement completed cleanly and all self-checks
# and negative controls passed, whatever verdict (`falsifier-rejected` or `falsifier-holds`)
# the measurement produces. Exits non-zero only on a broken step, failed self-check,
# or uncaught control.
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
e2e_init "pilot_foundry_tolerance" "N31b-08" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "KILL-TOLERANCE"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] foundry_tolerance.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

PILOT_MANIFEST="${E2E_REPO_ROOT}/tools/pilots/foundry_tolerance/Cargo.toml"
PROTOCOL_FILE="${E2E_REPO_ROOT}/docs/pilots/foundry-tolerance.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n31b-08-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/pilot}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_foundry_tolerance"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Step 1: Self-checks (unit tests in tools/pilots/foundry_tolerance)
# ---------------------------------------------------------------------------
e2e_step "self_checks" "Run planar four-bar closure, exact derivative, worked-case, budget, binomial, and band-extreme self-checks"
e2e_cmd --name "cargo_test_foundry_tolerance" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  "RCH_SYNC_TIMEOUT_MS=${RCH_SYNC_TIMEOUT_MS:-450000}" \
  cargo test --locked --offline -j 2 --manifest-path "${PILOT_MANIFEST}" -- --test-threads=1
e2e_assert_eq "self_checks_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOLERANCE"

# ---------------------------------------------------------------------------
# Step 2: Build and run registered measurement twice (determinism check)
# ---------------------------------------------------------------------------
e2e_step "measurement" "Run PILOT-FOUNDRY-01 via sibling fs-toleralloc (sensitivities, two arms, 256-corner check, 100k held-out MC)"
PILOT_BIN="${FROB_FOUNDRY_TOLERANCE_BIN:-${CARGO_DIR}/release/foundry_tolerance_pilot}"
if [ ! -x "${PILOT_BIN}" ]; then
  e2e_cmd --name "cargo_build_foundry_tolerance" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
    "RCH_SYNC_TIMEOUT_MS=${RCH_SYNC_TIMEOUT_MS:-450000}" \
    cargo build --locked --offline -j 2 --release --manifest-path "${PILOT_MANIFEST}"
  e2e_assert_eq "build_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOLERANCE"
fi
e2e_assert_file "pilot_bin_exists" "${PILOT_BIN}" --gate "KILL-TOLERANCE"

RUN1_JSON="${SCRATCH}/receipt_run1.json"
RUN2_JSON="${SCRATCH}/receipt_run2.json"

e2e_cmd --name "pilot_run_1" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN1_JSON}"
e2e_assert_eq "pilot_run_1_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOLERANCE"
if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

e2e_cmd --name "pilot_run_2_determinism" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN2_JSON}"
e2e_assert_eq "pilot_run_2_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOLERANCE"

D1="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN1_JSON}")"
D2="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN2_JSON}")"
e2e_assert_digest_eq "determinism_identical_receipt" "${D1}" "${D2}" --gate "KILL-TOLERANCE"

e2e_assert_json "pilot_id_exact" "/pilot_id" "PILOT-FOUNDRY-01" --gate "KILL-TOLERANCE"
e2e_assert_json "protocol_blake3_exact" "/protocol_blake3" "blake3:19a7519b8f10a109ff69eb9e13fe81dadbc947fd32e067c0a7483264c9bdda54" --gate "KILL-TOLERANCE"
e2e_assert_json "sibling_pin_exact" "/sibling_pin" "frankensim@efa657c166071826221ebf8936254fd28947fca7" --gate "KILL-TOLERANCE"
e2e_assert_json "draws_exact" "/draws" "100000" --gate "KILL-TOLERANCE"
e2e_assert_json "held_out_seed_exact" "/held_out_seed" "0x4E33316230380001" --gate "KILL-TOLERANCE"

COST_RATIO="$(e2e_get --file "${RUN1_JSON}" /cost_ratio)"
CORNER_FAILS="$(e2e_get --file "${RUN1_JSON}" /corner_failures)"
FAIL_SHARE="$(e2e_get --file "${RUN1_JSON}" /failing_feature_share)"
COV_ALLOC="$(e2e_get --file "${RUN1_JSON}" /coverage_allocated)"
COV_ALLOC_LO="$(e2e_get --file "${RUN1_JSON}" /coverage_allocated_ci99/0)"
COV_ALLOC_HI="$(e2e_get --file "${RUN1_JSON}" /coverage_allocated_ci99/1)"
COV_EQUAL="$(e2e_get --file "${RUN1_JSON}" /coverage_equal)"
COV_EQUAL_LO="$(e2e_get --file "${RUN1_JSON}" /coverage_equal_ci99/0)"
COV_EQUAL_HI="$(e2e_get --file "${RUN1_JSON}" /coverage_equal_ci99/1)"
TOL_ALLOC_0="$(e2e_get --file "${RUN1_JSON}" /tolerances_allocated_um/0)"
TOL_ALLOC_1="$(e2e_get --file "${RUN1_JSON}" /tolerances_allocated_um/1)"
TOL_EQ_0="$(e2e_get --file "${RUN1_JSON}" /tolerances_equal_um/0)"
VERDICT="$(e2e_get --file "${RUN1_JSON}" /verdict)"

e2e_metric "tolerances_allocated_um_L1" "${TOL_ALLOC_0}" "um" --observe
e2e_metric "tolerances_allocated_um_L2" "${TOL_ALLOC_1}" "um" --observe
e2e_metric "tolerances_equal_um" "${TOL_EQ_0}" "um" --observe
e2e_metric "cost_ratio" "${COST_RATIO}" "ratio" --observe
e2e_metric "corner_failures" "${CORNER_FAILS}" "corners" --observe
e2e_metric "failing_feature_share" "${FAIL_SHARE}" "fraction" "<=" "0.2" --observe --gate "KILL-TOLERANCE"
e2e_metric "coverage_allocated" "${COV_ALLOC}" "fraction" ">=" "0.99692" --observe --gate "KILL-TOLERANCE" --interval "${COV_ALLOC_LO}" "${COV_ALLOC_HI}" --n 100000
e2e_metric "coverage_equal" "${COV_EQUAL}" "fraction" ">=" "0.99692" --observe --gate "KILL-TOLERANCE" --interval "${COV_EQUAL_LO}" "${COV_EQUAL_HI}" --n 100000

case "${VERDICT}" in
  falsifier-rejected|falsifier-holds)
    e2e_assert_eq "verdict_vocabulary_valid" "${VERDICT}" "${VERDICT}" --gate "KILL-TOLERANCE"
    ;;
  *)
    e2e_assert_eq "verdict_vocabulary_valid" "${VERDICT}" "falsifier-rejected|falsifier-holds" --gate "KILL-TOLERANCE"
    exit 1
    ;;
esac

# ---------------------------------------------------------------------------
# Step 3: Controls (known answer, potency, zero-sensitivity, seed-reuse, edited protocol)
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify worked two-feature case, near-singular potency, zero-sensitivity, seed-reuse, and edited-protocol controls"
e2e_assert_json "control_worked_case_ok" "/controls/known_answer_worked/ok" "true" --gate "KILL-TOLERANCE"
e2e_assert_json "control_potency_failed_coverage" "/controls/potency_near_singular/failed_coverage" "true" --gate "KILL-TOLERANCE"
e2e_assert_json "control_null_equal_arm_met_target" "/controls/null_equal_arm/met_target" "true" --gate "KILL-TOLERANCE"
e2e_assert_json "control_zero_sensitivity_refused" "/controls/zero_sensitivity_refused" "true" --gate "KILL-TOLERANCE"
e2e_assert_json "control_seed_reuse_refused" "/controls/seed_reuse_refused" "true" --gate "KILL-TOLERANCE"

# Live CLI negative control 1: edited protocol after registration must be refused.
EDITED_PROTO="${SCRATCH}/foundry-tolerance-edited.md"
cp "${PROTOCOL_FILE}" "${EDITED_PROTO}"
printf '\n<!-- post-registration tamper -->\n' >> "${EDITED_PROTO}"
e2e_expect_caught "control_edited_protocol_refused" --gate "KILL-TOLERANCE" -- \
  "${PILOT_BIN}" --protocol "${EDITED_PROTO}"
EDITED_MATCH="0"
if grep -F "protocol-edited-after-registration" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  EDITED_MATCH="1"
fi
e2e_assert_eq "control_edited_protocol_reason" "${EDITED_MATCH}" "1" --gate "KILL-TOLERANCE"

# Live CLI negative control 2: reused seed must be refused.
e2e_expect_caught "control_cli_seed_reuse_refused" --gate "KILL-TOLERANCE" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --seed "0x4E33316230380001" --forbid-seed "0x4E33316230380001"
SEED_MATCH="0"
if grep -F "seed-reused" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  SEED_MATCH="1"
fi
e2e_assert_eq "control_cli_seed_reuse_reason" "${SEED_MATCH}" "1" --gate "KILL-TOLERANCE"

# ---------------------------------------------------------------------------
# Step 4: Committed receipt & pilot register check (optional native query lane)
# ---------------------------------------------------------------------------
if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native register and funding queries skipped under --measure-only"
  exit 0
fi

e2e_step "register_check" "Verify pilots.toml, docs/delivery/pilots.md printout, and WP-71 funding query"
PILOTS_TARGET="${TARGET_BASE}/conformance"
mkdir -p "${PILOTS_TARGET}"
e2e_cmd --name "pilots_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots -- \
  check --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "pilots_check_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOLERANCE"

e2e_cmd --name "pilots_printout_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots -- \
  printout --root "${E2E_REPO_ROOT}" --check
e2e_assert_eq "pilots_printout_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOLERANCE"

e2e_cmd --name "pilots_fundable_n31a32" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots -- \
  fundable --root "${E2E_REPO_ROOT}" --bead "N31a-32" --json
e2e_assert_eq "pilots_fundable_n31a32_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOLERANCE"
e2e_assert_json "pilots_fundable_bead_exact" "/bead" "N31a-32" --gate "KILL-TOLERANCE"
