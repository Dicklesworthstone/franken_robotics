#!/usr/bin/env bash
# e2e: bead=N00-32 milestone=M0 labels=delivery,exit-review,gauntlet seed=0 timeout_s=300 needs=cpu plants=wrong-constant,flipped-sign,gate-two-milestones
#
# End-to-end verification of the independent mathematical and coherence review of the
# sixty-six late-added mechanisms (bead N00-32, Appendix K.5, §45.12):
#   1. Run `tools/oracle/late_review/test_late_review.py` (live 66-mechanism determinism +
#      all 3 planted process controls: wrong-constant, flipped-sign, gate-two-milestones).
#   2. Re-run `tools/oracle/late_review/recompute.py --json` and
#      `tools/oracle/late_review/coherence.py --json` directly from the checkout and assert
#      all 66 mechanisms are covered.
#   3. Run `tools/oracle/late_review/validate.py` against `docs/provenance/late_review.toml`,
#      `docs/provenance/review_log.toml` (Rounds 19 and 20), and `.beads/issues.jsonl`
#      (zero open critical findings on ready beads); emit per-mechanism & mismatch audit
#      records plus the per-subsystem summary table and STD-E2E metrics.
#      (When an active `--plant` is set, mutate an isolated scratch copy and assert exit 0 so
#       genuine detection fails only the plant-named assert with zero hardcoded `exit 1`.)
#   4. Exercise all three planted process defects (`wrong-constant`, `flipped-sign`,
#      `gate-two-milestones`) through `e2e_expect_caught` on isolated scratch copies.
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

e2e_init "late_review" "N00-32"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] late_review.sh (N00-32: test_late_review.py, recompute.py, coherence.py, validate.py, plants=wrong-constant,flipped-sign,gate-two-milestones)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

LATE_REVIEW_TOML="${E2E_REPO_ROOT}/docs/provenance/late_review.toml"
REVIEW_LOG_TOML="${E2E_REPO_ROOT}/docs/provenance/review_log.toml"
RECOMPUTE_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/late_review/recompute.py"
COHERENCE_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/late_review/coherence.py"
TEST_SCRIPT="${E2E_REPO_ROOT}/tools/oracle/late_review/test_late_review.py"

# Materialize an isolated scratch copy for one of the three N00-32 process plants
# without copying all 3,640 staging files (symlinks untouched entries, copies only
# the single mutated target file). Zero delete commands.
_stage_late_review_plant() {
  local plant="$1"
  local dst="$2"
  mkdir -p "${dst}"

  case "${plant}" in
    wrong-constant)
      python3 - "${E2E_REPO_ROOT}/planning/fable/beads/defs" "${dst}/defs" <<'PY'
import os, sys
from pathlib import Path

src_defs = Path(sys.argv[1])
dst_defs = Path(sys.argv[2])
dst_defs.mkdir(parents=True, exist_ok=True)
for entry in sorted(src_defs.iterdir()):
    if entry.name == "U39b":
        u_dst = dst_defs / "U39b"
        u_dst.mkdir(parents=True, exist_ok=True)
        for f in sorted(entry.iterdir()):
            if f.name == "N39b-34.md":
                orig = f.read_text(encoding="utf-8")
                mutated = orig.replace("17 of 24 at 0.05", "15 of 24 at 0.05", 1)
                if mutated == orig:
                    raise SystemExit("failed to apply wrong-constant plant to N39b-34.md")
                (u_dst / f.name).write_text(mutated, encoding="utf-8")
            else:
                os.symlink(f, u_dst / f.name)
    else:
        os.symlink(entry, dst_defs / entry.name)
PY
      ;;
    flipped-sign)
      python3 - "${E2E_REPO_ROOT}/planning/fable/beads/defs" "${dst}/defs" <<'PY'
import os, sys
from pathlib import Path

src_defs = Path(sys.argv[1])
dst_defs = Path(sys.argv[2])
dst_defs.mkdir(parents=True, exist_ok=True)
for entry in sorted(src_defs.iterdir()):
    if entry.name == "U22c":
        u_dst = dst_defs / "U22c"
        u_dst.mkdir(parents=True, exist_ok=True)
        for f in sorted(entry.iterdir()):
            if f.name == "N22c-45.md":
                orig = f.read_text(encoding="utf-8")
                mutated = orig.replace("F·v·h + F²·h²/(2·m_min)", "F·v·h - F²·h²/(2·m_min)", 1)
                if mutated == orig:
                    raise SystemExit("failed to apply flipped-sign plant to N22c-45.md")
                (u_dst / f.name).write_text(mutated, encoding="utf-8")
            else:
                os.symlink(f, u_dst / f.name)
    else:
        os.symlink(entry, dst_defs / entry.name)
PY
      ;;
    gate-two-milestones)
      python3 - "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/gates.toml" <<'PY'
import sys
from pathlib import Path

orig = Path(sys.argv[1]).read_text(encoding="utf-8")
anchor = 'id = "GATE-WS-05"'
idx = orig.index(anchor)
next_gate = orig.index("\n[[gate]]\n", idx)
extra_part = '\n\n[[gate.part]]\nmilestone = "M1"\nstatus = "not-run"\n'
Path(sys.argv[2]).write_text(orig[:next_gate] + extra_part + orig[next_gate:], encoding="utf-8")
PY
      ;;
    *)
      printf 'late_review.sh: unknown plant %s\n' "${plant}" >&2
      return 2
      ;;
  esac
}

# ---------------------------------------------------------------------------
# Step 1: Run tools/oracle/late_review/test_late_review.py
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run N00-32 recomputation, coherence, and planted-control unit tests"

e2e_assert_file "late_review_toml_exists" "${LATE_REVIEW_TOML}"
e2e_assert_file "review_log_toml_exists" "${REVIEW_LOG_TOML}"

e2e_cmd --name "late_review_unit_tests" -- \
  env PYTHONPATH="${E2E_REPO_ROOT}" python3 "${TEST_SCRIPT}" -v
e2e_assert_eq "late_review_unit_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Re-run kept recomputation and coherence scripts directly
# ---------------------------------------------------------------------------
e2e_step "recompute_and_coherence" "Re-run kept mathematical recomputation and gate coherence scripts"

e2e_cmd --name "recompute_oracle_json" -- \
  python3 "${RECOMPUTE_SCRIPT}" --defs-root "${E2E_REPO_ROOT}/planning/fable/beads/defs" --json
e2e_assert_eq "recompute_oracle_exit" "${E2E_LAST_EXIT}" "0"
cp "${E2E_LAST_STDOUT}" "${E2E_ARTIFACTS_DIR}/recompute_report.json"

e2e_assert_json "recompute_mechanisms_66" "/mechanisms_covered" "66"
e2e_assert_json "recompute_checks_108" "/total_recomputed" "108"
e2e_assert_json "recompute_mismatches_30" "/total_mismatches" "30"

e2e_cmd --name "coherence_oracle_json" -- \
  python3 "${COHERENCE_SCRIPT}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "coherence_oracle_exit" "${E2E_LAST_EXIT}" "0"
cp "${E2E_LAST_STDOUT}" "${E2E_ARTIFACTS_DIR}/coherence_report.json"

e2e_assert_json "coherence_mechanisms_66" "/mechanisms_checked" "66"
e2e_assert_json "coherence_disagreements_2" "/disagreement_count" "2"

# ---------------------------------------------------------------------------
# Step 3: Validate late_review.toml + Rounds 19-20 + emit subsystem table
# ---------------------------------------------------------------------------
e2e_step "validate_and_subsystem_summary" "Validate Rounds 19-20 records, ready-bead gate, and subsystem summary"

if e2e_plant "wrong-constant"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_wrong_constant"
  _stage_late_review_plant "wrong-constant" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_wrong_constant" --expect-exit "0,1" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
      --repo-root "${E2E_REPO_ROOT}" --defs-root "${PLANT_DIR}/defs" --json
  e2e_assert_eq "validate_exit:wrong-constant" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "flipped-sign"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_flipped_sign"
  _stage_late_review_plant "flipped-sign" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_flipped_sign" --expect-exit "0,1" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
      --repo-root "${E2E_REPO_ROOT}" --defs-root "${PLANT_DIR}/defs" --json
  e2e_assert_eq "validate_exit:flipped-sign" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "gate-two-milestones"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_gate_two_milestones"
  _stage_late_review_plant "gate-two-milestones" "${PLANT_DIR}"
  e2e_cmd --name "plant_active_gate_two_milestones" --expect-exit "0,1" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
      --repo-root "${E2E_REPO_ROOT}" --gates-toml "${PLANT_DIR}/gates.toml" --json
  e2e_assert_eq "validate_exit:gate-two-milestones" "${E2E_LAST_EXIT}" "0"
else
  e2e_cmd --name "validate_late_review_json" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
      --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "validate_late_review_exit" "${E2E_LAST_EXIT}" "0"
  cp "${E2E_LAST_STDOUT}" "${E2E_ARTIFACTS_DIR}/late_review_report.json"

  e2e_assert_json "late_review_ok" "/ok" "true"
  e2e_assert_json "mechanisms_reviewed_66" "/mechanisms_reviewed" "66"
  e2e_assert_json "records_total_132" "/records_total" "132"
  e2e_assert_json "math_round_19" "/math_round" "19"
  e2e_assert_json "coherence_round_20" "/coherence_round" "20"

  MATH_RECOMP_N="$(e2e_get /math_recomputed_total)"
  MATH_MISM_N="$(e2e_get /math_mismatches_total)"
  COH_CHK_N="$(e2e_get /coherence_checks_total)"
  COH_DIS_N="$(e2e_get /coherence_disagreements_total)"
  CRIT_OPEN_N="$(e2e_get /critical_open_total)"
  MATH_MAJ_N="$(e2e_get /severity_counts/math/major)"
  COH_MAJ_N="$(e2e_get /severity_counts/coherence/major)"
  MATH_MIN_N="$(e2e_get /severity_counts/math/minor)"
  COH_MIN_N="$(e2e_get /severity_counts/coherence/minor)"
  MAJ_OPEN_N=$((MATH_MAJ_N + COH_MAJ_N))
  MIN_OPEN_N=$((MATH_MIN_N + COH_MIN_N))

  e2e_metric "mechanisms_reviewed" "66" "count" "==" "66"
  e2e_metric "mechanisms_expected" "66" "count" "==" "66"
  e2e_metric "math_recomputed_total" "${MATH_RECOMP_N}" "count" --observe
  e2e_metric "math_mismatches_total" "${MATH_MISM_N}" "count" --observe
  e2e_metric "coherence_checks_total" "${COH_CHK_N}" "count" --observe
  e2e_metric "coherence_disagreements_total" "${COH_DIS_N}" "count" --observe
  e2e_metric "critical_findings_open" "${CRIT_OPEN_N}" "count" --observe
  e2e_metric "major_findings_open" "${MAJ_OPEN_N}" "count" --observe
  e2e_metric "minor_findings_open" "${MIN_OPEN_N}" "count" --observe

  # Emit per-mechanism and mismatch NDJSON audit artifact for traceability
  python3 - "${E2E_ARTIFACTS_DIR}/late_review_report.json" "${E2E_ARTIFACTS_DIR}/per_mechanism_audit.ndjson" <<'PY'
import json, sys
from pathlib import Path
report = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
out_lines = []
for row in report["mechanisms"]:
    out_lines.append(json.dumps({"event": "mechanism", **row}, sort_keys=True))
for mis in report["mismatches_detail"]:
    out_lines.append(json.dumps({"event": "mismatch", **mis}, sort_keys=True))
Path(sys.argv[2]).write_text("\n".join(out_lines) + "\n", encoding="utf-8")
PY
  e2e_assert_file "per_mechanism_ndjson_written" "${E2E_ARTIFACTS_DIR}/per_mechanism_audit.ndjson"

  e2e_cmd --name "print_subsystem_summary" -- \
    env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
      --repo-root "${E2E_REPO_ROOT}"
  e2e_assert_eq "print_subsystem_summary_exit" "${E2E_LAST_EXIT}" "0"
  cat "${E2E_LAST_STDOUT}"
fi

# ---------------------------------------------------------------------------
# Step 4: Negative controls of the review process (e2e_expect_caught)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify all three planted process defects are caught on scratch copies"

NC_CONST="${E2E_WORK_DIR}/nc_wrong_constant"
_stage_late_review_plant "wrong-constant" "${NC_CONST}"
e2e_expect_caught "wrong-constant" -- \
  env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
    --repo-root "${E2E_REPO_ROOT}" --defs-root "${NC_CONST}/defs" --json

NC_SIGN="${E2E_WORK_DIR}/nc_flipped_sign"
_stage_late_review_plant "flipped-sign" "${NC_SIGN}"
e2e_expect_caught "flipped-sign" -- \
  env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
    --repo-root "${E2E_REPO_ROOT}" --defs-root "${NC_SIGN}/defs" --json

NC_GATE="${E2E_WORK_DIR}/nc_gate_two_milestones"
_stage_late_review_plant "gate-two-milestones" "${NC_GATE}"
e2e_expect_caught "gate-two-milestones" -- \
  env PYTHONPATH="${E2E_REPO_ROOT}" python3 -m tools.oracle.late_review.validate \
    --repo-root "${E2E_REPO_ROOT}" --gates-toml "${NC_GATE}/gates.toml" --json
