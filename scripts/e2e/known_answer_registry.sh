#!/usr/bin/env bash
# e2e: bead=N38a-12 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=1200 needs=cpu plants=renumber,edit-printout
#
# End-to-end verification of the known-answer registry (bead N38a-12, §38.6, Appendix M):
#   1. Validate the live known-answer registry (one-file scan, schema, five rules, carried v0.2
#      list) and verify the 835-row plan-time seed counts (835; 133 to-set; 325 no-control;
#      G0=135, G1=591, G2=16, G3=36, G4=19, G5=38; 14 printed same_as).
#   2. Regenerate and check the printed suite and coverage table byte-for-byte.
#   3. Plant a renumbered row (`renumber`) and a hand-edited printout cell (`edit-printout`),
#      confirming each is caught both in standalone negative-control checks and under `--plant`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "known_answer_registry" "N38a-12" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] known_answer_registry.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
SEED_SRC="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-known-answer-registry-${E2E_RUN_ID}"
# A wrapper lane passes its shared target so the plain run and every plant run reuse one build.
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_ka"
mkdir -p "${SCRATCH}/printout_clean" "${SCRATCH}/printout_edited"

RENUMBER_TOML="${SCRATCH}/seed_renumbered.toml"
HELPER_PY="${SCRATCH}/prepare_plants.py"
PARSE_METRICS_PY="${SCRATCH}/parse_metrics.py"

cat > "${HELPER_PY}" <<'PY'
import sys
from pathlib import Path

seed_path = Path(sys.argv[1])
renum_out = Path(sys.argv[2])
text = seed_path.read_text(encoding="utf-8")
# Plant a renumbered/repurposed KA-012 case against the baseline seed.
target = 'id = "KA-012"'
idx = text.index(target)
head, tail = text[:idx], text[idx:]
case_idx = tail.index('case = "')
line_end = tail.index('\n', case_idx)
mutated = head + tail[:case_idx] + 'case = "PLANTED RENUMBERED CASE FOR KA-012"' + tail[line_end:]
if mutated == text:
    raise SystemExit("failed to plant renumbered row")
renum_out.write_text(mutated, encoding="utf-8")
PY

cat > "${PARSE_METRICS_PY}" <<'PY'
import json, sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
elig = doc["eligibility"]
tiers = doc["tiers"]
sa = doc["same_as"]
print(
    doc["rows"],
    doc["to_set"],
    doc["no_stated_control"],
    elig["eligible"],
    elig["obligation_tolerance"],
    elig["obligation_control"],
    elig["obligation_derivation"],
    elig["obligation_rerun"],
    elig["flagged_unreconciled"],
    elig["conditional"],
    elig["obligations"],
    tiers["G0"],
    tiers["G1"],
    tiers["G2"],
    tiers["G3"],
    tiers["G4"],
    tiers["G5"],
    sa["total"],
    sa["printed"],
    sa["registry_only"],
)
PY

python3 "${HELPER_PY}" "${SEED_SRC}" "${RENUMBER_TOML}"

# ---------------------------------------------------------------------------
# Step 1: Validate live registry, plan-time seed counts, and carried v0.2 list
# ---------------------------------------------------------------------------
e2e_step "validate_and_counts" "Validate live known_answers.toml, 835-row plan-time seed, and carried v0.2 mapping"

SUBJECT_SEED="${SEED_SRC}"
RENUM_PLANT_TAG=""
if e2e_plant "renumber"; then
  SUBJECT_SEED="${RENUMBER_TOML}"
  RENUM_PLANT_TAG="renumber:"
fi

# Validate the live workspace known_answers.toml (including ka-second-file scan).
e2e_cmd --name "validate_live_registry" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    validate --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "live_registry_valid_exit" "${E2E_LAST_EXIT}" "0"

# Validate the subject seed against baseline SEED_SRC (catches `renumber` plant).
e2e_cmd --name "validate_seed_history" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    validate --root "${E2E_REPO_ROOT}" --file "${SUBJECT_SEED}" --prev "${SEED_SRC}" --no-second-file-scan --json
e2e_assert_eq "${RENUM_PLANT_TAG}seed_history_valid_exit" "${E2E_LAST_EXIT}" "0"

# Verify all 10 plan-time counts on the 835-row seed and emit structured metrics.
e2e_cmd --name "plan_time_counts_json" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    counts --root "${E2E_REPO_ROOT}" --file "${SEED_SRC}" --assert-plan-time --json
e2e_assert_eq "plan_time_counts_exit" "${E2E_LAST_EXIT}" "0"

_metrics="$(python3 "${PARSE_METRICS_PY}" "${E2E_LAST_STDOUT}")"
read -r _rows _to_set _no_ctrl _elig _obl_tol _obl_ctrl _obl_deriv _obl_rerun _unrec _cond _obls \
  _g0 _g1 _g2 _g3 _g4 _g5 _sa_tot _sa_pr _sa_ro <<EOF
${_metrics}
EOF

e2e_assert_eq "plan_time_rows" "${_rows}" "835"
e2e_assert_eq "plan_time_to_set" "${_to_set}" "133"
e2e_assert_eq "plan_time_no_control" "${_no_ctrl}" "325"
e2e_assert_eq "plan_time_printed_same_as" "${_sa_pr}" "14"

e2e_metric "ka_rows_total" "${_rows}" "rows"
e2e_metric "ka_eligibility_eligible" "${_elig}" "rows"
e2e_metric "ka_eligibility_obligation_tolerance" "${_obl_tol}" "rows"
e2e_metric "ka_eligibility_obligation_control" "${_obl_ctrl}" "rows"
e2e_metric "ka_eligibility_obligation_derivation" "${_obl_deriv}" "rows"
e2e_metric "ka_eligibility_obligation_rerun" "${_obl_rerun}" "rows"
e2e_metric "ka_eligibility_flagged_unreconciled" "${_unrec}" "rows"
e2e_metric "ka_eligibility_conditional" "${_cond}" "rows"
e2e_metric "ka_obligations_due_by_m3" "${_obls}" "rows" "==" "0" --observe --gate "GATE-GAUNT-02"
e2e_metric "ka_tier_g0" "${_g0}" "rows"
e2e_metric "ka_tier_g1" "${_g1}" "rows"
e2e_metric "ka_tier_g2" "${_g2}" "rows"
e2e_metric "ka_tier_g3" "${_g3}" "rows"
e2e_metric "ka_tier_g4" "${_g4}" "rows"
e2e_metric "ka_tier_g5" "${_g5}" "rows"
e2e_metric "ka_same_as_total" "${_sa_tot}" "rows"
e2e_metric "ka_same_as_printed" "${_sa_pr}" "rows"
e2e_metric "ka_same_as_registry_only" "${_sa_ro}" "rows"

# Carried v0.2 twelve-item audit against the 835-row seed.
e2e_cmd --name "carried_v02_audit" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    carried --root "${E2E_REPO_ROOT}" --file "${SEED_SRC}" --json
e2e_assert_eq "carried_v02_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Regenerate and verify printouts byte-for-byte
# ---------------------------------------------------------------------------
e2e_step "printout_regeneration" "Check committed printouts and regenerate 835-row scratch printouts"

# Check live committed docs/gauntlet/known_answers*.md match live known_answers.toml.
e2e_cmd --name "check_live_printouts" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    printout --check --root "${E2E_REPO_ROOT}"
e2e_assert_eq "live_printouts_match_exit" "${E2E_LAST_EXIT}" "0"

# Regenerate 835-row printouts in scratch, then optionally hand-edit one cell under `--plant edit-printout`.
e2e_cmd --name "write_seed_printouts" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    printout --write --root "${SCRATCH}/printout_clean" --file "${SEED_SRC}"
e2e_assert_eq "write_seed_printouts_exit" "${E2E_LAST_EXIT}" "0"

EDIT_PRINTOUT_PY="${SCRATCH}/edit_printout.py"
cat > "${EDIT_PRINTOUT_PY}" <<'PY'
import shutil, sys
from pathlib import Path

src_root = Path(sys.argv[1])
dst_root = Path(sys.argv[2])
for rel in ("docs/gauntlet/known_answers.md", "docs/gauntlet/known_answers_coverage.md"):
    s = src_root / rel
    d = dst_root / rel
    d.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(s, d)

suite = dst_root / "docs/gauntlet/known_answers.md"
orig = suite.read_text(encoding="utf-8")
edited = orig.replace("| KA-001 |", "| KA-001-HAND-EDITED |", 1)
if edited == orig:
    raise SystemExit("failed to plant edited printout cell")
suite.write_text(edited, encoding="utf-8")
PY

python3 "${EDIT_PRINTOUT_PY}" "${SCRATCH}/printout_clean" "${SCRATCH}/printout_edited"

PRINTOUT_ROOT="${SCRATCH}/printout_clean"
EDIT_PLANT_TAG=""
if e2e_plant "edit-printout"; then
  PRINTOUT_ROOT="${SCRATCH}/printout_edited"
  EDIT_PLANT_TAG="edit-printout:"
fi

e2e_cmd --name "check_seed_printouts" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    printout --check --root "${PRINTOUT_ROOT}" --file "${SEED_SRC}"
e2e_assert_eq "${EDIT_PLANT_TAG}seed_printouts_match_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 3: Negative controls (renumbered row + hand-edited printout cell)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify planted renumbered row and hand-edited printout cell are each caught"

e2e_expect_caught "plant_renumber" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    validate --root "${E2E_REPO_ROOT}" --file "${RENUMBER_TOML}" --prev "${SEED_SRC}" --no-second-file-scan
e2e_assert_eq "renumber_caught_exit" "${E2E_LAST_EXIT}" "101"

e2e_expect_caught "plant_edit_printout" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    printout --check --root "${SCRATCH}/printout_edited" --file "${SEED_SRC}"
e2e_assert_eq "edit_printout_caught_exit" "${E2E_LAST_EXIT}" "101"
