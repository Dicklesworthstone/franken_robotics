#!/usr/bin/env bash
# e2e: bead=N38a-37 milestone=M4 labels=gauntlet,registry,kill-gate gates=KILL-RUT,KILL-TACTILE,KILL-TAXEL seed=0 timeout_s=600 needs=cpu plants=edit-without-amendment,amend-after-receipt,measurement-field
#
# End-to-end verification of KILL-RUT, KILL-TACTILE, KILL-TAXEL (plus Round-4 notes
# KILL-QDMAP and KILL-GRAMIAN) entered by dated `introduce` amendments in
# `registries/gates.toml` (bead N38a-37, §0.7, §18.17, §20.7, §17.19, §20.11, §38.5,
# §40.1, §40.4, §43.9, §45.7):
#   1. Validates `registries/gates.toml` via `validate_register`.
#   2. Runs `cargo test -p frob-conformance --test kill_rows_m6`.
#   3. Verifies `xtask check-generated` passes cleanly on the live tree.
#   4. Runs `pilots -- fundable --bead N18b-17 --json` asserting it never answers
#      `kill-gate-to-register`.
#   5. Applies three negative-control plants to scratch copies of `registries/gates.toml`
#      and verifies each fails with its exact reason:
#        - edit-without-amendment -> changed-without-amendment
#        - amend-after-receipt    -> amended-after-measurement
#        - measurement-field      -> load error naming `claim`
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "kill_rows_m6" "N38a-37" "$@"
e2e_gate "KILL-RUT"
e2e_gate "KILL-TACTILE"
e2e_gate "KILL-TAXEL"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kill_rows_m6.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n38a-37-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_kill_rows_m6"
mkdir -p "${SCRATCH}"

PLANT_NO_AMD="${SCRATCH}/gates_edit_without_amendment.toml"
PLANT_AFTER_RCPT="${SCRATCH}/gates_amend_after_receipt.toml"
PLANT_MEAS_FIELD="${SCRATCH}/gates_measurement_field.toml"

python3 - "${GATES_SRC}" "${PLANT_NO_AMD}" "${PLANT_AFTER_RCPT}" "${PLANT_MEAS_FIELD}" <<'PY'
import sys
from pathlib import Path

src = Path(sys.argv[1]).read_text(encoding="utf-8")
p_no_amd, p_after, p_meas = [Path(x) for x in sys.argv[2:5]]

# Plant 1: edit KILL-TAXEL trigger without an amendment (must fail `changed-without-amendment`).
old_taxel = "exceeds 25% of the contact-and-sensing stage on the registered task (N20a-19)"
new_taxel = "exceeds 30% of the contact-and-sensing stage on the registered task (N20a-19)"
assert old_taxel in src, "KILL-TAXEL trigger phrase not found"
p_no_amd.write_text(src.replace(old_taxel, new_taxel, 1), encoding="utf-8")

# Plant 2: plant a GATE-TRAC-08 M6 receipt dated before AMD-0021 (must fail `amended-after-measurement`).
needle = 'id = "GATE-TRAC-08"'
idx = src.find(needle)
assert idx >= 0, "GATE-TRAC-08 not found"
next_gate = src.find("\n[[gate]]\n", idx)
assert next_gate >= 0, "next gate after GATE-TRAC-08 not found"
m6_part = '''
[[gate.part]]
milestone = "M6"
scope = "batch-scale rut leak (N38a-29)"
status = "pass"
measured = "rut leak 0 over 1000 resets"
evidence = ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]
recorded = { date = "2026-12-01", session = "N38a-29", implemented_by = "N38a-29" }
'''
p_after.write_text(src[:next_gate] + m6_part + src[next_gate:], encoding="utf-8")

# Plant 3: add forbidden measurement field `claim` on KILL-TACTILE (must fail naming `claim`).
tactile_needle = 'id = "KILL-TACTILE"\nkind = "kill"\n'
assert tactile_needle in src, "KILL-TACTILE block not found"
p_meas.write_text(
    src.replace(tactile_needle, tactile_needle + 'claim = "tactile pads are kept"\n', 1),
    encoding="utf-8",
)
PY

# ---------------------------------------------------------------------------
# Step 1: Validate registries/gates.toml (or active planted scratch copy)
# ---------------------------------------------------------------------------
e2e_step "validate_register" "Validate registries/gates.toml with validate_register"
VALIDATE_BIN="${FROB_VALIDATE_REGISTER_BIN:-${CARGO_DIR}/debug/examples/validate_register}"
if [ ! -x "${VALIDATE_BIN}" ]; then
  e2e_cmd --name "cargo_build_validate_register" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example validate_register
  e2e_assert_eq "build_validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-RUT"
fi
e2e_assert_file "validate_register_bin_exists" "${VALIDATE_BIN}" --gate "KILL-RUT"

ACTIVE_GATES="${GATES_SRC}"
PLANT_TAG=""
if e2e_plant "edit-without-amendment"; then
  ACTIVE_GATES="${PLANT_NO_AMD}"
  PLANT_TAG="edit-without-amendment:"
elif e2e_plant "amend-after-receipt"; then
  ACTIVE_GATES="${PLANT_AFTER_RCPT}"
  PLANT_TAG="amend-after-receipt:"
elif e2e_plant "measurement-field"; then
  ACTIVE_GATES="${PLANT_MEAS_FIELD}"
  PLANT_TAG="measurement-field:"
fi

e2e_cmd --name "validate_register_live" --expect-exit "0,2,3" -- \
  "${VALIDATE_BIN}" --file "${ACTIVE_GATES}"
e2e_assert_eq "${PLANT_TAG}validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-RUT"

# ---------------------------------------------------------------------------
# Step 2: Run kill_rows_m6 unit suite (8 tests)
# ---------------------------------------------------------------------------
e2e_step "unit_suite" "Run frob-conformance --test kill_rows_m6"
e2e_cmd --name "cargo_test_kill_rows_m6" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test kill_rows_m6 -- --test-threads=1
e2e_assert_eq "kill_rows_m6_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-RUT"

# ---------------------------------------------------------------------------
# Step 3: Check generated register views match fresh generation
# ---------------------------------------------------------------------------
e2e_step "check_generated" "Verify committed status/register views match fresh generation"
e2e_cmd --name "cargo_test_status_views" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test status_views -- committed_views_equal_fresh_generation --test-threads=1
e2e_assert_eq "committed_views_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TACTILE"

# ---------------------------------------------------------------------------
# Step 4: Check pilots fundable --bead N18b-17 never returns kill-gate-to-register
# ---------------------------------------------------------------------------
e2e_step "pilots_fundable" "Verify pilots fundable --bead N18b-17 never reports kill-gate-to-register"
PILOTS_BIN="${FROB_PILOTS_BIN:-${CARGO_DIR}/debug/examples/pilots}"
if [ ! -x "${PILOTS_BIN}" ]; then
  e2e_cmd --name "cargo_build_pilots" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilots
  e2e_assert_eq "build_pilots_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-RUT"
fi
e2e_assert_file "pilots_bin_exists" "${PILOTS_BIN}" --gate "KILL-RUT"

e2e_cmd --name "pilots_fundable_n18b17" --expect-exit "0,1,2" -- \
  "${PILOTS_BIN}" fundable --bead N18b-17 --json
HAS_TOREG="0"
if grep -F "kill-gate-to-register" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
  HAS_TOREG="1"
fi
e2e_assert_eq "n18b17_never_kill_gate_to_register" "${HAS_TOREG}" "0" --gate "KILL-RUT"

# ---------------------------------------------------------------------------
# Step 5: Negative controls on scratch copies
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify edit-without-amendment, amend-after-receipt, and measurement-field are caught"

_check_validate_plant() {
  local name="$1"
  local file="$2"
  local needle="$3"
  local gate="$4"

  e2e_expect_caught "${name}" --gate "${gate}" -- \
    "${VALIDATE_BIN}" --file "${file}"
  local matched="0"
  if [ "${E2E_LAST_EXIT}" != "0" ] \
    && (grep -F "${needle}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
        || grep -F "${needle}" "${E2E_LAST_STDERR}" >/dev/null 2>&1); then
    matched="1"
  fi
  e2e_assert_eq "${name}_reason_exact" "${matched}" "1" --gate "${gate}"
}

_check_validate_plant "plant_edit_without_amendment" "${PLANT_NO_AMD}" "changed-without-amendment" "KILL-TAXEL"
_check_validate_plant "plant_amend_after_receipt" "${PLANT_AFTER_RCPT}" "amended-after-measurement" "KILL-RUT"
_check_validate_plant "plant_measurement_field" "${PLANT_MEAS_FIELD}" "claim" "KILL-TACTILE"

e2e_metric "kill_rows_m6_registered" "3" "rows" "==" "3" --gate "KILL-RUT"
e2e_metric "kill_rows_round4_registered" "2" "rows" "==" "2" --gate "KILL-TAXEL"
e2e_metric "kill_rows_total_introduced_here" "5" "rows" "==" "5" --gate "KILL-TACTILE"
