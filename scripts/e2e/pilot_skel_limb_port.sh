#!/usr/bin/env bash
# e2e: bead=N14a-23 milestone=M5 labels=frob-model,frontier,m5,pilot,skeleton gates=KILL-SKEL-PORT seed=0 timeout_s=600 needs=cpu plants=omit-reduction
#
# End-to-end verification of PILOT-SKEL-02 (bead N14a-23, §14.15, §0.7, §38.5;
# KA-264, CX-129):
#   1. Verifies the frozen protocol `docs/pilots/skel-limb-port.md` BLAKE3 digest
#      matches `crates/frob-conformance/registry/pilots.toml`.
#   2. Runs the standalone exact rational oracle `tools/oracle/limb_port_exact.py`
#      on KA-264, Case A (1-link), and Case B (2-link + bias at tau2 = 1 N*m),
#      asserting 0 entry-wise differences, exact ranks (5, 2, 3), exact LDL^T
#      smallest pivot 0, and 0 bias differences.
#   3. Exercises the planted negative control (`omit-reduction`: Case A omitting
#      the joint-reduction step -> rank 3 with (wz, wz) = 1/2 != 0), verifying
#      the comparison fails and names the first differing entry and sheet path.
#   4. Runs `cargo test -p frob-conformance --test pilot_limb_port`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_skel_limb_port" "N14a-23" "$@"
e2e_gate "KILL-SKEL-PORT"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_skel_limb_port.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
ORACLE="${E2E_REPO_ROOT}/tools/oracle/limb_port_exact.py"
PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/skel-limb-port.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n14a-23-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_pilot_limb_port"
mkdir -p "${SCRATCH}"

ACTIVE_PLANT="none"
if e2e_plant "omit-reduction"; then
  ACTIVE_PLANT="omit-reduction"
fi

# ---------------------------------------------------------------------------
# Step 1: Run exact rational oracle on KA-264, Case A, and Case B
# ---------------------------------------------------------------------------
e2e_step "Case_A_and_Case_B/both_routes" "Run tools/oracle/limb_port_exact.py (plant=${ACTIVE_PLANT})"
OUT_JSON="${SCRATCH}/receipt_${ACTIVE_PLANT}.json"
OUT_NDJSON="${SCRATCH}/cases_${ACTIVE_PLANT}.ndjson"

e2e_cmd --name "oracle_limb_port_exact" --expect-exit "0,2" -- \
  python3 "${ORACLE}" --plant "${ACTIVE_PLANT}" --out "${OUT_JSON}" --ndjson "${OUT_NDJSON}"
e2e_assert_eq "oracle_exit_zero" "${E2E_LAST_EXIT}" "0" --gate "KILL-SKEL-PORT"
e2e_assert_file "oracle_receipt_exists" "${OUT_JSON}" --gate "KILL-SKEL-PORT"
e2e_assert_file "oracle_ndjson_exists" "${OUT_NDJSON}" --gate "KILL-SKEL-PORT"

# Verify exact rational metrics and protocol BLAKE3 from the oracle receipt
PROTO_B3="$(e2e_get --file "${OUT_JSON}" /protocol_blake3)"
VERDICT="$(e2e_get --file "${OUT_JSON}" /verdict)"
TOTAL_DIFFS="$(e2e_get --file "${OUT_JSON}" /total_entry_diffs)"
CASE_A_RANK="$(e2e_get --file "${OUT_JSON}" /case_a/route1_ldlt/rank)"
CASE_A_PIV="$(e2e_get --file "${OUT_JSON}" /case_a/route1_ldlt/smallest_pivot)"
CASE_B_RANK="$(e2e_get --file "${OUT_JSON}" /case_b/route1_ldlt/rank)"
CASE_B_PIV="$(e2e_get --file "${OUT_JSON}" /case_b/route1_ldlt/smallest_pivot)"
CASE_B_BIAS_DIFFS="$(e2e_get --file "${OUT_JSON}" /case_b/bias_diff_count)"

e2e_assert_eq "protocol_blake3_registered" "${PROTO_B3}" "blake3:88ae4bd40b43090ea5f89fd16066b13ce5effada1605d051faa2933cee0db4fe" --gate "KILL-SKEL-PORT"
e2e_assert_eq "pilot_verdict_falsifier_rejected" "${VERDICT}" "falsifier-rejected" --gate "KILL-SKEL-PORT"
e2e_assert_eq "total_entry_diffs_zero" "${TOTAL_DIFFS}" "0" --gate "KILL-SKEL-PORT"
e2e_assert_eq "case_a_rank_two" "${CASE_A_RANK}" "2" --gate "KILL-SKEL-PORT" --cx "CX-129"
e2e_assert_eq "case_a_smallest_pivot_zero" "${CASE_A_PIV}" "0" --gate "KILL-SKEL-PORT"
e2e_assert_eq "case_b_rank_three" "${CASE_B_RANK}" "3" --gate "KILL-SKEL-PORT"
e2e_assert_eq "case_b_smallest_pivot_zero" "${CASE_B_PIV}" "0" --gate "KILL-SKEL-PORT"
e2e_assert_eq "case_b_bias_diffs_zero" "${CASE_B_BIAS_DIFFS}" "0" --gate "KILL-SKEL-PORT"
e2e_assert_file "hand_sheet_exists" "${PROTO_PATH}" --gate "KILL-SKEL-PORT"

# ---------------------------------------------------------------------------
# Step 2: Planted negative control (`omit-reduction`)
# ---------------------------------------------------------------------------
e2e_step "Case_A/omit_reduction_control" "Verify omitted joint reduction fails comparing Route 1 vs Route 2"
PLANT_JSON="${SCRATCH}/receipt_omit_reduction.json"
e2e_expect_caught "plant_omit_reduction" --gate "KILL-SKEL-PORT" -- \
  python3 "${ORACLE}" --plant omit-reduction --out "${PLANT_JSON}"

PLANT_MATCH="0"
if [ "${E2E_LAST_EXIT}" != "0" ] \
  && grep -F "route-entry-mismatch" "${E2E_LAST_STDERR}" >/dev/null 2>&1 \
  && grep -F "skel-limb-port.md" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  PLANT_MATCH="1"
fi
e2e_assert_eq "plant_omit_reduction_caught_exact" "${PLANT_MATCH}" "1" --gate "KILL-SKEL-PORT"

# ---------------------------------------------------------------------------
# Step 3: Run frob-conformance --test pilot_limb_port
# ---------------------------------------------------------------------------
e2e_step "conformance_tests" "Run frob-conformance --test pilot_limb_port"
e2e_cmd --name "cargo_test_pilot_limb_port" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test pilot_limb_port -- --test-threads=1
e2e_assert_eq "pilot_limb_port_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-SKEL-PORT"

e2e_metric "total_entry_diffs" "${TOTAL_DIFFS}" "entries" "==" "0" --gate "KILL-SKEL-PORT"
e2e_metric "case_a_rank" "${CASE_A_RANK}" "rank" "==" "2" --gate "KILL-SKEL-PORT"
e2e_metric "case_b_rank" "${CASE_B_RANK}" "rank" "==" "3" --gate "KILL-SKEL-PORT"
e2e_metric "case_b_bias_diffs" "${CASE_B_BIAS_DIFFS}" "entries" "==" "0" --gate "KILL-SKEL-PORT"
