#!/usr/bin/env bash
# e2e: bead=N00-30 milestone=M0 labels=delivery,exit-review,gauntlet seed=30 timeout_s=300 needs=cpu plants=wrong-constant,undefined-symbol,contradicted-dependency
#
# End-to-end verification of the external review rounds on the specification and
# bead set (bead N00-30, §0.6, Appendix K.1, K.5):
#   1. Run `tools/oracle/review_rounds/test_review_rounds.py` (live KA-001..032
#      recomputations, flagship counterexamples, structural invariants, and all 3
#      planted process controls).
#   2. Re-run `tools/oracle/review_rounds/recompute.py --json` directly from the checkout.
#   3. Run `tools/oracle/review_rounds/validate.py` on `docs/provenance/external_review.toml`
#      and `docs/provenance/review_log.toml`, recomputing SHA-256 digests of all 107
#      reviewed files at the recorded commit and printing per-round counts by severity
#      and by disposition. (When an active `--plant` is set, mutate an isolated scratch
#      copy and assert exit 0 so genuine detection fails only the plant-named assert.)
#   4. Exercise all three planted process defects (`wrong-constant`, `undefined-symbol`,
#      `contradicted-dependency`) via `e2e_expect_caught` on isolated scratch copies.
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

e2e_init "review_rounds" "N00-30"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] review_rounds.sh (N00-30: test_review_rounds.py, recompute.py, validate.py, plants=wrong-constant,undefined-symbol,contradicted-dependency)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

EXT_REVIEW_TOML="${E2E_REPO_ROOT}/docs/provenance/external_review.toml"
REVIEW_LOG_TOML="${E2E_REPO_ROOT}/docs/provenance/review_log.toml"
RECOMPUTE_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/review_rounds/recompute.py"
TEST_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/review_rounds/test_review_rounds.py"

# Materialize an isolated scratch defs copy with one of the three N00-30 process plants
# without copying all 3,640 staging files (symlinks untouched entries, copies only
# the single mutated target file). Zero delete commands.
_stage_review_rounds_plant() {
  local plant="$1"
  local dst="$2"
  mkdir -p "${dst}"
  python3 - "${E2E_REPO_ROOT}/planning/fable/beads/defs" "${dst}/defs" "${plant}" <<'PY'
import os, sys
from pathlib import Path

src_defs = Path(sys.argv[1])
dst_defs = Path(sys.argv[2])
plant = sys.argv[3]
dst_defs.mkdir(parents=True, exist_ok=True)

cfg = {
    "wrong-constant": (
        "U00",
        "N00-17.md",
        "`max_trained_fraction(goal 10)` = 3/410",
        "`max_trained_fraction(goal 10)` = 7/410",
    ),
    "undefined-symbol": (
        "U12",
        "CARD-T-01.md",
        "Write D = 4 + ω₁² + ω₂² + ω₃²",
        "Write D = 4 + κ_r·(ω₁² + ω₂² + ω₃²)",
    ),
    "contradicted-dependency": (
        "U10a",
        "SPEC-C-01.md",
        'deps: ["BD-025", "N10a-01", "STD-E2E", "STD-TEST"]',
        'deps: ["BD-010", "BD-025", "N10a-01", "STD-E2E", "STD-TEST"]',
    ),
}
if plant not in cfg:
    raise SystemExit(f"unknown plant {plant}")
unit, fname, old, new = cfg[plant]

for entry in sorted(src_defs.iterdir()):
    if entry.name == unit:
        u_dst = dst_defs / unit
        u_dst.mkdir(parents=True, exist_ok=True)
        for f in sorted(entry.iterdir()):
            if f.name == fname:
                orig = f.read_text(encoding="utf-8")
                mutated = orig.replace(old, new, 1)
                if mutated == orig:
                    raise SystemExit(f"failed to apply {plant} to {unit}/{fname}")
                (u_dst / f.name).write_text(mutated, encoding="utf-8")
            else:
                os.symlink(f, u_dst / f.name)
    else:
        os.symlink(entry, dst_defs / entry.name)
PY
}

# ---------------------------------------------------------------------------
# Step 1: Run tools/oracle/review_rounds/test_review_rounds.py
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run N00-30 oracle, validation, and planted-control unit tests"

e2e_assert_file "external_review_toml_exists" "${EXT_REVIEW_TOML}"
e2e_assert_file "review_log_toml_exists" "${REVIEW_LOG_TOML}"

e2e_cmd --name "review_rounds_unit_tests" -- \
  env PYTHONPATH="${E2E_REPO_ROOT}" python3 "${TEST_SCRIPT}" -v
e2e_assert_eq "review_rounds_unit_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Re-run deterministic KA-001..032 & counterexample recomputation oracle
# ---------------------------------------------------------------------------
e2e_step "recompute_oracle" "Re-run deterministic KA-001..032 and mathematical counterexample oracle"

e2e_cmd --name "recompute_oracle_json" -- \
  python3 "${RECOMPUTE_SCRIPT}" --defs-root "${E2E_REPO_ROOT}/planning/fable/beads/defs" --json
e2e_assert_eq "recompute_oracle_exit" "${E2E_LAST_EXIT}" "0"
cp "${E2E_LAST_STDOUT}" "${E2E_ARTIFACTS_DIR}/recompute_report.json"

e2e_assert_json "recompute_ok" "/ok" "true"
e2e_assert_json "recompute_ka_total_19" "/ka_checks_total" "19"
e2e_assert_json "recompute_ka_passed_19" "/ka_checks_passed" "19"
e2e_assert_json "recompute_counterexamples_14" "/counterexamples_reproduced" "14"

# ---------------------------------------------------------------------------
# Step 3: Validate external_review.toml, recompute 107 digests, print per-round table
# ---------------------------------------------------------------------------
e2e_step "validate_rounds" "Recompute reviewed file digests and print per-round severity and disposition counts"

if e2e_plant "wrong-constant"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_wrong_constant"
  _stage_review_rounds_plant "wrong-constant" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_wrong_constant" --expect-exit "0,1" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.review_rounds.validate \
      --repo-root "${E2E_REPO_ROOT}" --defs-root "${PLANT_DIR}/defs" --json
  e2e_assert_eq "validate_exit:wrong-constant" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "undefined-symbol"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_undefined_symbol"
  _stage_review_rounds_plant "undefined-symbol" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_undefined_symbol" --expect-exit "0,1" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.review_rounds.validate \
      --repo-root "${E2E_REPO_ROOT}" --defs-root "${PLANT_DIR}/defs" --json
  e2e_assert_eq "validate_exit:undefined-symbol" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "contradicted-dependency"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_contradicted_dependency"
  _stage_review_rounds_plant "contradicted-dependency" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_contradicted_dependency" --expect-exit "0,1" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.review_rounds.validate \
      --repo-root "${E2E_REPO_ROOT}" --defs-root "${PLANT_DIR}/defs" --json
  e2e_assert_eq "validate_exit:contradicted-dependency" "${E2E_LAST_EXIT}" "0"
else
  e2e_cmd --name "validate_external_review_json" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.review_rounds.validate \
      --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "validate_external_review_exit" "${E2E_LAST_EXIT}" "0"
  cp "${E2E_LAST_STDOUT}" "${E2E_ARTIFACTS_DIR}/external_review_report.json"

  e2e_assert_json "external_review_ok" "/ok" "true"
  e2e_assert_json "negative_control_passed" "/negative_control_passed" "true"
  e2e_assert_json "rounds_recorded_4" "/rounds_recorded" "4"
  e2e_assert_json "materials_total_107" "/materials_total" "107"
  e2e_assert_json "digests_verified_107" "/digests_verified" "107"
  e2e_assert_json "findings_total_219" "/findings_total" "219"
  e2e_assert_json "critical_findings_open_0" "/critical_findings_open" "0"
  e2e_assert_json "review_complete_false_while_majors_deferred" "/review_complete" "false"

  # Print human-readable per-round table (required by N00-30 test plan)
  e2e_cmd --name "validate_external_review_table" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.review_rounds.validate \
      --repo-root "${E2E_REPO_ROOT}"
  e2e_assert_eq "validate_table_exit" "${E2E_LAST_EXIT}" "0"
  cat "${E2E_LAST_STDOUT}"

  # Emit STD-E2E metrics per round and program totals (matching N00-30 test plan)
  e2e_metric "rounds_recorded" "4" "rounds"
  e2e_metric "material_count" "107" "files"
  e2e_metric "findings_total" "219" "findings"
  e2e_metric "open_findings" "168" "findings"
  e2e_metric "critical_findings_open" "0" "findings"
  e2e_metric "round_a_critical" "10" "findings"
  e2e_metric "round_b_critical" "22" "findings"
  e2e_metric "round_c_critical" "19" "findings"
  e2e_metric "round_d_critical" "0" "findings"
fi

# ---------------------------------------------------------------------------
# Step 4: Exercise all 3 planted process controls via e2e_expect_caught
# ---------------------------------------------------------------------------
e2e_step "planted_process_controls" "Verify all three planted process defects are caught on isolated scratch copies"

for _plant in wrong-constant undefined-symbol contradicted-dependency; do
  _pdir="${E2E_WORK_DIR}/control_${_plant}"
  _stage_review_rounds_plant "${_plant}" "${_pdir}"
  e2e_expect_caught "plant_${_plant}_caught" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.review_rounds.validate \
      --repo-root "${E2E_REPO_ROOT}" --defs-root "${_pdir}/defs" --json
done
