#!/usr/bin/env bash
# e2e: bead=N19c-29 milestone=M2 labels=frob-scene,gate,habitat,m2,registry,solid,test gates=GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=deleted-gate-hab-16,copied-threshold-pass,decided-kill-no-adr
#
# End-to-end verification of the Habitat gate register (bead N19c-29, §19.19, §40.2, §40.4,
# §40.6, §40.8, §40.9):
#   1. Validates `registries/gates.toml` with `validate_register`.
#   2. Runs `cargo test -p frob-conformance --test habitat_gates -- habitat_gates_consistent --nocapture`
#      on the live register (or active planted scratch copy via FROB_GATES_FILE), logging each
#      of the 27 Habitat rows (16 gates + 11 kill gates) with status, due milestone, beads,
#      script, controls, and tiers.
#   3. Runs the full `habitat_gates` unit suite (8 tests).
#   4. Exercises three negative-control plants on scratch copies of `registries/gates.toml`:
#        - deleted-gate-hab-16: removing GATE-HAB-16 fails naming GATE-HAB-16
#        - copied-threshold-pass: PASS copying threshold verbatim with empty evidence fails
#        - decided-kill-no-adr: KILL-POOL marked decided with missing ADR fails
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "habitat_gates_status" "N19c-29" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] habitat_gates_status.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n19c-29-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_habitat_gates"
mkdir -p "${SCRATCH}"

PLANT_DELETED_16="${SCRATCH}/gates_deleted_hab_16.toml"
PLANT_COPIED_PASS="${SCRATCH}/gates_copied_threshold_pass.toml"
PLANT_NO_ADR="${SCRATCH}/gates_decided_kill_no_adr.toml"

python3 - "${GATES_SRC}" "${PLANT_DELETED_16}" "${PLANT_COPIED_PASS}" "${PLANT_NO_ADR}" <<'PY'
import sys
from pathlib import Path

src_text = Path(sys.argv[1]).read_text(encoding="utf-8")
p_del, p_copy, p_adr = [Path(x) for x in sys.argv[2:5]]

# 1. Delete the [[gate]] block for GATE-HAB-16 (including its [[gate.part]] block).
blocks = src_text.split("\n[[gate]]\n")
kept = [blocks[0]]
removed = 0
for b in blocks[1:]:
    if b.startswith('id = "GATE-HAB-16"'):
        removed += 1
        continue
    kept.append(b)
assert removed == 1, f"expected 1 GATE-HAB-16 block, removed {removed}"
p_del.write_text("\n[[gate]]\n".join(kept), encoding="utf-8")

# 2. Plant a PASS row on GATE-HAB-01 copying its threshold verbatim with no receipt.
target = '''[[gate.part]]
milestone = "M2"
scope = "host and `batch-cpu`; recorded by N19a-42"
status = "not-run"
measured = ""
evidence = []'''
replacement = '''[[gate.part]]
milestone = "M2"
scope = "host and `batch-cpu`; recorded by N19a-42"
status = "pass"
measured = "Compiled field against source geometry: error at most half a fine voxel at 10⁶ surface samples and never above the brick bound; analytic shapes exact to the interpolation bound and overlays to round-off; quantization ripple on a resting 10 kg block at most 1% of weight on every tier."
evidence = []'''
assert target in src_text, "GATE-HAB-01 M2 part block not found"
p_copy.write_text(src_text.replace(target, replacement, 1), encoding="utf-8")

# 3. Plant a decided KILL-POOL entry citing a missing ADR file.
kill_needle = 'id = "KILL-POOL"'
idx = src_text.find(kill_needle)
assert idx >= 0, "KILL-POOL not found"
next_gate = src_text.find("\n[[gate]]\n", idx)
insert_at = next_gate if next_gate >= 0 else len(src_text)
decision_block = '''
[[gate.decision]]
outcome = "not-fired"
adr = "docs/adr/ADR-KILL-POOL-M2-MISSING-PLANT.md"
date = "2026-12-03"
session = "N19c-18"
exit = "M2"
'''
p_adr.write_text(src_text[:insert_at] + decision_block + src_text[insert_at:], encoding="utf-8")
PY

# ---------------------------------------------------------------------------
# Step 1: Validate registries/gates.toml with validate_register
# ---------------------------------------------------------------------------
e2e_step "validate_register" "Validate registries/gates.toml with frob-conformance validate_register"
VALIDATE_BIN="${FROB_VALIDATE_REGISTER_BIN:-${CARGO_DIR}/debug/examples/validate_register}"
if [ ! -x "${VALIDATE_BIN}" ]; then
  e2e_cmd --name "cargo_build_validate_register" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example validate_register
  e2e_assert_eq "build_validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
fi
e2e_assert_file "validate_register_bin_exists" "${VALIDATE_BIN}" --gate "GATE-GAUNT-10"

ACTIVE_GATES="${GATES_SRC}"
PLANT_TAG=""
if e2e_plant "deleted-gate-hab-16"; then
  ACTIVE_GATES="${PLANT_DELETED_16}"
  PLANT_TAG="deleted-gate-hab-16:"
elif e2e_plant "copied-threshold-pass"; then
  ACTIVE_GATES="${PLANT_COPIED_PASS}"
  PLANT_TAG="copied-threshold-pass:"
elif e2e_plant "decided-kill-no-adr"; then
  ACTIVE_GATES="${PLANT_NO_ADR}"
  PLANT_TAG="decided-kill-no-adr:"
fi

e2e_cmd --name "validate_register_live" --expect-exit "0,2,3" -- \
  "${VALIDATE_BIN}" --file "${ACTIVE_GATES}"
e2e_assert_eq "${PLANT_TAG}validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: Run habitat_gates_consistent --nocapture and full habitat_gates suite
# ---------------------------------------------------------------------------
e2e_step "habitat_gates_consistent" "Run habitat_gates_consistent --nocapture and verify all 27 Habitat rows"
e2e_cmd --name "cargo_test_habitat_consistent" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_GATES_FILE=${ACTIVE_GATES}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test habitat_gates -- habitat_gates_consistent --nocapture --test-threads=1
e2e_assert_eq "${PLANT_TAG}habitat_gates_consistent_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

CONSISTENT_OUT="${E2E_LAST_STDOUT}"
for row_id in \
  GATE-HAB-01 GATE-HAB-02 GATE-HAB-03 GATE-HAB-04 GATE-HAB-05 GATE-HAB-06 \
  GATE-HAB-07 GATE-HAB-08 GATE-HAB-09 GATE-HAB-10 GATE-HAB-11 GATE-HAB-12 \
  GATE-HAB-13 GATE-HAB-14 GATE-HAB-15 GATE-HAB-16 \
  KILL-LIVING KILL-ADVECT KILL-SLOSH KILL-PROXY KILL-DRESSING KILL-INGEST \
  KILL-FCLEAR KILL-RETROFIT KILL-POOL KILL-BANK-BREADTH KILL-FARFIELD; do
  present="0"
  if grep -F "${row_id} |" "${CONSISTENT_OUT}" >/dev/null 2>&1; then
    present="1"
  fi
  e2e_assert_eq "${PLANT_TAG}habitat_row_${row_id}_printed" "${present}" "1" --gate "GATE-GAUNT-10"
done

e2e_step "habitat_gates_unit_suite" "Run all 8 habitat_gates unit tests"
e2e_cmd --name "cargo_test_habitat_all" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test habitat_gates -- --test-threads=1
e2e_assert_eq "habitat_gates_all_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 3: Negative controls on planted scratch registers via FROB_GATES_FILE
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify deleted GATE-HAB-16, copied-threshold PASS, and decided kill without ADR all fail"

_check_habitat_plant() {
  local name="$1"
  local file="$2"
  local needle="$3"

  e2e_expect_caught "${name}" --gate "GATE-GAUNT-10" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_GATES_FILE=${file}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test habitat_gates -- habitat_gates_consistent --nocapture --test-threads=1
  local matched="0"
  if [ "${E2E_LAST_EXIT}" != "0" ] \
    && (grep -F "${needle}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
        || grep -F "${needle}" "${E2E_LAST_STDERR}" >/dev/null 2>&1); then
    matched="1"
  fi
  e2e_assert_eq "${name}_caught_exact" "${matched}" "1" --gate "GATE-GAUNT-10"
}

_check_habitat_plant "plant_deleted_gate_hab_16" "${PLANT_DELETED_16}" "GATE-HAB-16"
_check_habitat_plant "plant_copied_threshold_pass" "${PLANT_COPIED_PASS}" "pass-copied-threshold"
_check_habitat_plant "plant_decided_kill_no_adr" "${PLANT_NO_ADR}" "kill-decision-missing-adr"

e2e_metric "habitat_gates_total" "16" "gates" "==" "16" --gate "GATE-GAUNT-10"
e2e_metric "habitat_kills_total" "11" "kills" "==" "11" --gate "GATE-GAUNT-10"
e2e_metric "habitat_rows_verified" "27" "rows" "==" "27" --gate "GATE-GAUNT-10"
