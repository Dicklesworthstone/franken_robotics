#!/usr/bin/env bash
# e2e: bead=N40-06 milestone=M0 labels=delivery,e2e,m0,registry,solid,workspace seed=0 timeout_s=1200 needs=cpu plants=tenth-row,duplicate-id,hand-typed-exited,threshold-cites-weeks
#
# End-to-end verification of registries/milestones.toml (bead N40-06, §43.1):
#   1. Load registries/milestones.toml through frob-conformance's register::milestones
#      test suite, compute and assert derived quantities (9 rows, critical path = 33w,
#      M0+M1 = 7w, schedule-gate threshold = 10.5w) and SHA-256/content digest.
#   2. Negative controls in scratch:
#      - Planted tenth row (M9) rejected by MilestoneRegistry::parse_bytes.
#      - Planted duplicate identifier (M1) rejected by MilestoneRegistry::parse_bytes.
#      - Planted hand-typed `exited` against synthetic event fixture rejected with
#        `exit-time-unsupported` (RC-21).
#      - Planted gate row citing "5 weeks" rejected by `validate_register` with
#        `threshold-cites-weeks` naming the row (RC-20).
#   3. Where a built `frob` binary (BD-022) exists, run `frob capabilities --json`
#      and assert every capability's `first_milestone` is in M0..M8; otherwise log
#      `skipped: capability absent` (never as passed).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "milestone_registry" "N40-06" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] milestone_registry.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
MILESTONES_SRC="${E2E_REPO_ROOT}/registries/milestones.toml"
GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-milestone-registry-${E2E_RUN_ID}"
# A wrapper lane passes its shared target so the plain run and every plant run reuse one build.
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

SCRATCH="${E2E_WORK_DIR}/scratch_milestones"
mkdir -p "${SCRATCH}"

# Prepare planted fixtures in scratch without touching repository files.
TENTH_ROW_TOML="${SCRATCH}/milestones_tenth_row.toml"
DUP_ID_TOML="${SCRATCH}/milestones_duplicate_id.toml"
HAND_TYPED_EXITED_TOML="${SCRATCH}/milestones_hand_typed_exited.toml"
GATES_FIVE_WEEKS_TOML="${SCRATCH}/gates_five_weeks.toml"

python3 - "${MILESTONES_SRC}" "${TENTH_ROW_TOML}" "${DUP_ID_TOML}" "${HAND_TYPED_EXITED_TOML}" "${GATES_SRC}" "${GATES_FIVE_WEEKS_TOML}" <<'PY'
import sys
from pathlib import Path

ms_txt = Path(sys.argv[1]).read_text(encoding="utf-8")
tenth = ms_txt + (
    '\n[[milestone]]\n'
    'id = "M9"\n'
    'name = "Planted tenth milestone"\n'
    'critical_path = false\n'
    'estimate_weeks = 1\n'
    'exit_observable = "planted"\n'
    'demonstrates = []\n'
    'work_packages = []\n'
    'needs = ["M8"]\n'
    'stop_rule = "planted"\n'
    'started = ""\n'
    'exited = ""\n'
    'exit_record = ""\n'
)
Path(sys.argv[2]).write_text(tenth, encoding="utf-8")

dup = ms_txt.replace('id = "M2"', 'id = "M1"', 1)
if dup == ms_txt:
    raise SystemExit("failed to plant duplicate milestone id")
Path(sys.argv[3]).write_text(dup, encoding="utf-8")

# Plant hand-typed M1 exited timestamp (2027-02-15T00:00Z vs event 2027-02-22T00:00Z, RC-21).
m1_marker = 'id = "M1"'
m1_pos = ms_txt.index(m1_marker)
head, tail = ms_txt[:m1_pos], ms_txt[m1_pos:]
tail = tail.replace('started = ""', 'started = "1111111 2027-01-04T00:00Z"', 1)
tail = tail.replace('exited = ""', 'exited = "3333333 2027-02-15T00:00Z"', 1)
tail = tail.replace('exit_record = ""', 'exit_record = "docs/delivery/exits/M1/EXIT.md"', 1)
Path(sys.argv[4]).write_text(head + tail, encoding="utf-8")

gates_txt = Path(sys.argv[5]).read_text(encoding="utf-8")
planted_gate = gates_txt + (
    '\n[[gate]]\n'
    'id = "GATE-PLANT-WEEKS-01"\n'
    'claim = "known-answer"\n'
    'claim_id = "GATE-PLANT-WEEKS-01"\n'
    'section = "43.1"\n'
    'threshold = "Planted threshold delivered within 5 weeks"\n'
    'milestone = "M1"\n'
    'tier = ["G0:host"]\n'
    'controls = ["NC-0001"]\n'
)
Path(sys.argv[6]).write_text(planted_gate, encoding="utf-8")
PY

# ---------------------------------------------------------------------------
# Step 1: Load registries/milestones.toml and verify derived quantities
# ---------------------------------------------------------------------------
e2e_step "load_and_derived_quantities" "Run register::milestones unit suite and check 9 rows, 33w, 7w, 10.5w"

SUBJECT_MILESTONES="${MILESTONES_SRC}"
SUBJECT_GATES="${GATES_SRC}"
# The assert that reads a planted subject carries the plant's name, so `run-all.sh --verify-plants`
# can count the plant as caught (every failed assert must name the active plant).
MS_PLANT_TAG=""
GATES_PLANT_TAG=""
if e2e_plant "tenth-row"; then
  SUBJECT_MILESTONES="${TENTH_ROW_TOML}"
  MS_PLANT_TAG="tenth-row:"
elif e2e_plant "duplicate-id"; then
  SUBJECT_MILESTONES="${DUP_ID_TOML}"
  MS_PLANT_TAG="duplicate-id:"
elif e2e_plant "threshold-cites-weeks"; then
  SUBJECT_GATES="${GATES_FIVE_WEEKS_TOML}"
  GATES_PLANT_TAG="threshold-cites-weeks:"
elif e2e_plant "hand-typed-exited"; then
  SUBJECT_MILESTONES="${HAND_TYPED_EXITED_TOML}"
  MS_PLANT_TAG="hand-typed-exited:"
fi

e2e_cmd --name "cargo_test_milestones" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_MILESTONES_FILE=${SUBJECT_MILESTONES}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::milestones::
e2e_assert_eq "${MS_PLANT_TAG}milestones_unit_suite_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "validate_gates_no_weeks" --expect-exit "0,3" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example validate_register -- \
    --file "${SUBJECT_GATES}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "${GATES_PLANT_TAG}validate_gates_no_weeks_exit" "${E2E_LAST_EXIT}" "0"

# Compute derived metrics directly from registries/milestones.toml and assert known answers.
_derived="$(python3 - "${MILESTONES_SRC}" <<'PY'
import hashlib, re, sys
from pathlib import Path
txt = Path(sys.argv[1]).read_text(encoding="utf-8")
blocks = txt.split("[[milestone]]")[1:]
rows = len(blocks)
cp_sum = 0
m01_sum = 0
for b in blocks:
    mid = re.search(r'^id\s*=\s*"([^"]+)"', b, re.M).group(1)
    cp = re.search(r'^critical_path\s*=\s*(true|false)', b, re.M).group(1) == "true"
    em = re.search(r'^estimate_weeks\s*=\s*(\d+|"per-epic")', b, re.M).group(1)
    if em.isdigit():
        w = int(em)
        if cp:
            cp_sum += w
        if mid in ("M0", "M1"):
            m01_sum += w
thresh_num = m01_sum * 3
thresh = f"{thresh_num // 2}.5" if thresh_num % 2 else f"{thresh_num // 2}.0"
digest = hashlib.sha256(txt.encode("utf-8")).hexdigest()[:16]
print(f"{rows} {cp_sum} {m01_sum} {thresh} {digest}")
PY
)"
read -r _rows _cp_weeks _m01_weeks _sched_thresh _digest <<EOF
${_derived}
EOF

e2e_assert_eq "milestone_row_count" "${_rows}" "9"
e2e_assert_eq "critical_path_weeks" "${_cp_weeks}" "33"
e2e_assert_eq "m0_plus_m1_weeks" "${_m01_weeks}" "7"
e2e_assert_eq "schedule_gate_threshold_weeks" "${_sched_thresh}" "10.5"

e2e_metric "milestone_rows" "${_rows}" "rows"
e2e_metric "critical_path_estimate" "${_cp_weeks}" "weeks"
e2e_metric "m0_m1_estimate" "${_m01_weeks}" "weeks"
e2e_metric "schedule_threshold" "${_sched_thresh}" "weeks"
e2e_metric "milestones_file_sha256_prefix" "16" "hex"

# ---------------------------------------------------------------------------
# Step 2: Negative controls (tenth row, duplicate id, RC-21, RC-20)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify tenth row, duplicate id, exit-time-unsupported (RC-21), and threshold-cites-weeks (RC-20)"

e2e_expect_caught "plant_tenth_row" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_MILESTONES_FILE=${TENTH_ROW_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- \
    register::milestones::tests::nine_rows_in_order --exact
e2e_assert_eq "tenth_row_rejected_exit" "${E2E_LAST_EXIT}" "101"

e2e_expect_caught "plant_duplicate_id" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_MILESTONES_FILE=${DUP_ID_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- \
    register::milestones::tests::nine_rows_in_order --exact
e2e_assert_eq "duplicate_id_rejected_exit" "${E2E_LAST_EXIT}" "101"

e2e_expect_caught "plant_hand_typed_exited" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_MILESTONES_FILE=${HAND_TYPED_EXITED_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- \
    register::milestones::tests::exit_time_unsupported --exact --nocapture

_rc21_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "exit-time-unsupported" >/dev/null \
  && _combined_output | grep -F "exited" >/dev/null; then
  _rc21_caught="1"
fi
e2e_assert_eq "rc21_exit_time_unsupported_caught" "${_rc21_caught}" "1"

e2e_expect_caught "plant_threshold_cites_weeks" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example validate_register -- \
    --file "${GATES_FIVE_WEEKS_TOML}" --repo-root "${E2E_REPO_ROOT}" --json

_rc20_caught="0"
if [ "${E2E_LAST_EXIT}" = "3" ] \
  && _combined_output | grep -F "threshold-cites-weeks" >/dev/null \
  && _combined_output | grep -F "GATE-PLANT-WEEKS-01" >/dev/null; then
  _rc20_caught="1"
fi
e2e_assert_eq "rc20_threshold_cites_weeks_caught" "${_rc20_caught}" "1"

# ---------------------------------------------------------------------------
# Step 3: Optional BD-022 `frob capabilities --json` cross-check
# ---------------------------------------------------------------------------
e2e_step "frob_capabilities_milestones" "Cross-check frob capabilities first_milestone if frob binary is built"

FROB_BIN=""
CAND_DEBUG="${E2E_REPO_ROOT}/target/debug/frob"
CAND_REL="${E2E_REPO_ROOT}/target/release/frob"
CAND_WORK="${CARGO_DIR}/debug/frob"
if [ -x "${CAND_DEBUG}" ]; then
  FROB_BIN="${CAND_DEBUG}"
elif [ -x "${CAND_REL}" ]; then
  FROB_BIN="${CAND_REL}"
elif [ -x "${CAND_WORK}" ]; then
  FROB_BIN="${CAND_WORK}"
fi

if [ -n "${FROB_BIN}" ]; then
  e2e_cmd --name "frob_capabilities_json" -- "${FROB_BIN}" capabilities --json
  e2e_assert_eq "frob_capabilities_exit" "${E2E_LAST_EXIT}" "0"
  _cap_ok="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
from pathlib import Path
allowed = {f"M{i}" for i in range(9)}
doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
caps = doc.get("capabilities") or doc.get("data", {}).get("capabilities") or []
bad = [c for c in caps if isinstance(c, dict) and c.get("first_milestone") not in allowed]
print("1" if not bad else "0")
PY
  )"
  e2e_assert_eq "frob_capabilities_first_milestone_valid" "${_cap_ok}" "1"
else
  e2e_skip "skipped: capability absent"
fi
