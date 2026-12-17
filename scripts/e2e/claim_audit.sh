#!/usr/bin/env bash
# e2e: bead=N00-31 milestone=M0 labels=delivery,exit-review,gauntlet seed=0 timeout_s=300 needs=cpu plants=missing-evidence,round1-edited,c053-one-byte
#
# End-to-end verification of the Round-2 audit of the 18 unaudited MOR planning claims
# (bead N00-31, §0.6, Appendix K.1 round 3, Appendix K.5):
#   1. Run `tools/oracle/audit_claims/test_arithmetic.py` (all 9 named unit tests + controls).
#   2. Run `tools/oracle/audit_claims/arithmetic.py --json` and assert exact recomputed values
#      against N00-31 step 2 expected values; verify `planning/fable/mor/MOR_CLAIMS_AUDITED.jsonl`
#      is byte-identical to its committed SHA-256 digest.
#   3. Validate `planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl` against the Round-2 claim
#      schema, C061 conditioning status (`PILOT-PT-20` / N38a-11), and `docs/provenance/review_log.toml`
#      round-17 outcome counts; log per-claim outcomes, recomputed values, reopened sources,
#      summary counts, and print the formatted outcome table.
#      (When an active `--plant` is set, mutate an isolated scratch copy and assert exit 0 so
#       genuine detection fails only the plant-named assert with zero hardcoded `exit 1`.)
#   4. Exercise all three negative controls (`missing-evidence`, `round1-edited`, `c053-one-byte`)
#      through `e2e_expect_caught` on isolated scratch copies.
#
# Compatible with bash 3.2 (macOS) and Linux. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

for _arg in "$@"; do
  if [ "${_arg}" = "--dry-run" ]; then
    E2E_DRY_RUN=1
  fi
done

e2e_init "claim_audit" "N00-31"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] claim_audit.sh (N00-31: test_arithmetic.py, arithmetic.py, validate.py, plants=missing-evidence,round1-edited,c053-one-byte)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

ROUND1_FILE="${E2E_REPO_ROOT}/planning/fable/mor/MOR_CLAIMS_AUDITED.jsonl"
ROUND2_FILE="${E2E_REPO_ROOT}/planning/fable/mor/MOR_CLAIMS_AUDIT_ROUND_2.jsonl"
ARITH_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/audit_claims/arithmetic.py"
VALIDATE_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/audit_claims/validate.py"
TEST_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/audit_claims/test_arithmetic.py"
COMMITTED_R1_SHA256="edfcc08de5f871c536d23c2ac8812591afadf5e0584c970979db026b41906630"

# Helper to materialize a planted negative control into a caller-provided scratch directory.
_stage_claim_plant() {
  local plant="$1"
  local dst="$2"
  mkdir -p "${dst}"
  cp "${ROUND1_FILE}" "${dst}/round1.jsonl"
  cp "${ROUND2_FILE}" "${dst}/round2.jsonl"

  case "${plant}" in
    missing-evidence)
      python3 - "${dst}/round2.jsonl" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
rows = [json.loads(line) for line in p.read_text(encoding="utf-8").splitlines() if line.strip()]
for r in rows:
    if r.get("claim_id") == "C088":
        r["audit_sources_reopened"] = []
        r["audit_arithmetic"] = None
p.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n", encoding="utf-8")
PY
      ;;
    round1-edited)
      printf ' ' >> "${dst}/round1.jsonl"
      ;;
    c053-one-byte)
      python3 - "${dst}/round2.jsonl" <<'PY'
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
rows = [json.loads(line) for line in p.read_text(encoding="utf-8").splitlines() if line.strip()]
for r in rows:
    if r.get("claim_id") == "C053":
        r["audit_computed_values"]["bytes_per_sample"] = 1
        r["audit_computed_values"]["scene_mb"] = 37.5
        r["audit_computed_values"]["total_gb"] = 307.2
p.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n", encoding="utf-8")
PY
      ;;
    *)
      printf 'claim_audit.sh: unknown plant %s\n' "${plant}" >&2
      return 2
      ;;
  esac
}

# ---------------------------------------------------------------------------
# Step 1: Run tools/oracle/audit_claims/test_arithmetic.py
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run N00-31 exact arithmetic and negative-control unit tests"

e2e_cmd --name "audit_claims_unit_tests" -- \
  python3 "${TEST_SCRIPT}" -v
e2e_assert_eq "audit_claims_unit_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Recompute arithmetic from clean checkout & verify Round-1 digest
# ---------------------------------------------------------------------------
e2e_step "arithmetic_and_round1_digest" "Recompute expected values and verify first-round file immutability"

e2e_assert_file "round1_exists" "${ROUND1_FILE}"
e2e_assert_file "round2_exists" "${ROUND2_FILE}"

e2e_cmd --name "round1_sha256" -- \
  python3 -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "${ROUND1_FILE}"
e2e_assert_eq "round1_sha256_exit" "${E2E_LAST_EXIT}" "0"
ACTUAL_R1_SHA="$(tr -d '[:space:]' < "${E2E_LAST_STDOUT}")"
e2e_assert_eq "round1_sha256_immutable" "${ACTUAL_R1_SHA}" "${COMMITTED_R1_SHA256}"

e2e_cmd --name "recompute_arithmetic_json" -- \
  python3 "${ARITH_SCRIPT}" --json
e2e_assert_eq "recompute_arithmetic_exit" "${E2E_LAST_EXIT}" "0"
cp "${E2E_LAST_STDOUT}" "${E2E_ARTIFACTS_DIR}/recomputed_arithmetic.json"

e2e_assert_json "c053_scene_mb_exact" "/C053/scene_mb/exact" "75"
e2e_assert_json "c053_total_gb_rounded" "/C053/total_gb_rounded_int" "614"
e2e_assert_json "c055_quantum_mm_3dp" "/C055/quantum_mm_3dp" "0.305"
e2e_assert_json "c055_force_quantum_n_1dp" "/C055/force_quantum_n_1dp" "30.5"
e2e_assert_json "c089_overall_gain_exact" "/C089/overall_gain/exact" "15/14"
e2e_assert_json "c089_overall_gain_3dp" "/C089/overall_gain_3dp" "1.071"
e2e_assert_json "c054_wh_2cm_gb" "/C054/scenes/warehouse/2cm/dense_gb/float" "4.8"
e2e_assert_json "c054_wh_1cm_gb" "/C054/scenes/warehouse/1cm/dense_gb/float" "38.4"
e2e_assert_json "c045_world_steps_exact" "/C045/world_steps/exact" "20480000"
e2e_assert_json "c045_control_steps_exact" "/C045/control_steps/exact" "2048000"
e2e_assert_json "c040_quadruped_cap_exact" "/C040/quadruped_cap/exact" "59/9"
e2e_assert_json "c040_quadruped_cap_2dp" "/C040/quadruped_cap_2dp" "6.56"

# ---------------------------------------------------------------------------
# Step 3: Schema validation, per-claim audit log, summary counts, outcome table
# ---------------------------------------------------------------------------
e2e_step "schema_and_outcome_table" "Validate Round-2 records, review log round, and emit outcome table"

if e2e_plant "missing-evidence"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_missing_evidence"
  _stage_claim_plant "missing-evidence" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_missing_evidence" --expect-exit "0,1" -- \
    python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" \
      --round1 "${PLANT_DIR}/round1.jsonl" --round2 "${PLANT_DIR}/round2.jsonl" --json
  e2e_assert_eq "validate_exit:missing-evidence" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "round1-edited"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_round1_edited"
  _stage_claim_plant "round1-edited" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_round1_edited" --expect-exit "0,1" -- \
    python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" \
      --round1 "${PLANT_DIR}/round1.jsonl" --round2 "${PLANT_DIR}/round2.jsonl" --json
  e2e_assert_eq "validate_exit:round1-edited" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "c053-one-byte"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_c053_one_byte"
  _stage_claim_plant "c053-one-byte" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_c053_one_byte" --expect-exit "0,1" -- \
    python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" \
      --round1 "${PLANT_DIR}/round1.jsonl" --round2 "${PLANT_DIR}/round2.jsonl" --json
  e2e_assert_eq "validate_exit:c053-one-byte" "${E2E_LAST_EXIT}" "0"
else
  e2e_cmd --name "validate_round2_json" -- \
    python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "validate_round2_exit" "${E2E_LAST_EXIT}" "0"
  cp "${E2E_LAST_STDOUT}" "${E2E_ARTIFACTS_DIR}/claim_audit_report.json"

  e2e_assert_json "round2_ok" "/ok" "true"
  e2e_assert_json "round2_count_18" "/round2_count" "18"
  e2e_assert_json "counts_sum_18" "/counts_sum" "18"
  e2e_assert_json "remaining_not_audited_0" "/remaining_not_audited" "0"
  e2e_assert_json "round1_sha256_matches" "/round1_sha256_matches" "true"

  CONFIRMED_N="$(e2e_get /counts/confirmed)"
  PARTIAL_N="$(e2e_get /counts/partially-supported)"
  HYP_N="$(e2e_get /counts/hypothesis-grade)"
  REJECTED_N="$(e2e_get /counts/rejected)"
  NONMAT_N="$(e2e_get /counts/non-material)"

  e2e_metric "claims_audited_total" "18" "count" "==" "18"
  e2e_metric "claims_remaining_not_audited" "0" "count" "==" "0"
  e2e_metric "claims_confirmed" "${CONFIRMED_N}" "count" --observe
  e2e_metric "claims_partially_supported" "${PARTIAL_N}" "count" --observe
  e2e_metric "claims_hypothesis_grade" "${HYP_N}" "count" --observe
  e2e_metric "claims_rejected" "${REJECTED_N}" "count" --observe
  e2e_metric "claims_non_material" "${NONMAT_N}" "count" --observe

  e2e_cmd --name "print_outcome_table" -- \
    python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" --print-table
  e2e_assert_eq "print_outcome_table_exit" "${E2E_LAST_EXIT}" "0"
  cat "${E2E_LAST_STDOUT}"
fi

# ---------------------------------------------------------------------------
# Step 4: Negative controls on isolated scratch inputs (e2e_expect_caught)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify all three negative controls are caught on scratch copies"

NC_MISSING="${E2E_WORK_DIR}/nc_missing_evidence"
_stage_claim_plant "missing-evidence" "${NC_MISSING}"
e2e_expect_caught "missing-evidence" -- \
  python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" \
    --round1 "${NC_MISSING}/round1.jsonl" --round2 "${NC_MISSING}/round2.jsonl" --json

NC_ROUND1="${E2E_WORK_DIR}/nc_round1_edited"
_stage_claim_plant "round1-edited" "${NC_ROUND1}"
e2e_expect_caught "round1-edited" -- \
  python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" \
    --round1 "${NC_ROUND1}/round1.jsonl" --round2 "${NC_ROUND1}/round2.jsonl" --json

NC_C053="${E2E_WORK_DIR}/nc_c053_one_byte"
_stage_claim_plant "c053-one-byte" "${NC_C053}"
e2e_expect_caught "c053-one-byte" -- \
  python3 "${VALIDATE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" \
    --round1 "${NC_C053}/round1.jsonl" --round2 "${NC_C053}/round2.jsonl" --json
