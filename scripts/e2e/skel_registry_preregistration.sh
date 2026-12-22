#!/usr/bin/env bash
# e2e: bead=N14b-26 milestone=M1 labels=e2e,frob-conformance,gate,m1,registry,skeleton,solid seed=0 timeout_s=1800 needs=cpu plants=pass-without-control,late-amendment,empty-kill-fallback
#
# End-to-end verification of Skeleton pre-registration (bead N14b-26, §14.15–§14.17, §38.5, §40, §42):
#   1. Run the register validator (`validate_register --file registries/gates.toml`, N40-01).
#   2. Run the pilot register check (`pilots complete --json` and `pilots printout --check`, N38a-09).
#   3. Run `skel_gate_status` to audit and log all 26 Skeleton rows (11 gates, 5 kill gates,
#      6 pilots, 4 open questions) with identifier, kind, status, earliest milestone,
#      carrier (single recorder first), and control count.
#   4. Run `cargo test -p frob-conformance --test skel_preregistration`.
#   5. Copy registries into scratch (`e2e_registries_scratch`, marking registries=override so this
#      run can never be cited for a gate) and verify three planted violations are rejected:
#        (a) pass-without-control (GATE-SKEL-01 status=pass with controls=[])
#        (b) late-amendment (KILL-SKEL-SUBST amendment dated after GATE-SKEL-06 measurement)
#        (c) empty-kill-fallback (KILL-SKEL-SUBST with empty fallback)
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "skel_registry_preregistration" "N14b-26" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] skel_registry_preregistration.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-skel-prereg-e2e}}"
mkdir -p "${TARGET_DIR}"

VALIDATE_BIN="${FROB_VALIDATE_REGISTER_BIN:-${TARGET_DIR}/debug/examples/validate_register}"
PILOTS_BIN="${FROB_PILOTS_BIN:-${TARGET_DIR}/debug/examples/pilots}"
SKEL_STATUS_BIN="${FROB_SKEL_STATUS_BIN:-${TARGET_DIR}/debug/examples/skel_gate_status}"

# Mark registries=override via scratch copy so this pre-registration audit run
# (which plants register violations in scratch) can never be cited for a gate.
e2e_registries_scratch

PLANT_PASS_NO_CTRL="${FROB_REGISTRIES_ROOT}/gates_pass_without_control.toml"
PLANT_LATE_AMD="${FROB_REGISTRIES_ROOT}/gates_late_amendment.toml"
PLANT_LATE_RECEIPTS="${FROB_REGISTRIES_ROOT}/receipt_times_late_amendment.txt"
PLANT_EMPTY_FB="${FROB_REGISTRIES_ROOT}/gates_empty_kill_fallback.toml"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

python3 - "${GATES_SRC}" "${PLANT_PASS_NO_CTRL}" "${PLANT_LATE_AMD}" \
  "${PLANT_LATE_RECEIPTS}" "${PLANT_EMPTY_FB}" <<'PY'
import sys
from pathlib import Path

gates_text = Path(sys.argv[1]).read_text(encoding="utf-8")


def gate_block(text: str, gate_id: str) -> str:
    header = f'[[gate]]\nid = "{gate_id}"\n'
    start = text.index(header)
    nxt = text.find("\n[[gate]]\n", start + len(header))
    return text[start:] if nxt == -1 else text[start:nxt + 1]


# Plant 1: GATE-SKEL-01 status=pass with empty controls=[].
b1 = gate_block(gates_text, "GATE-SKEL-01")
b1_bad = b1.replace('status = "not-run"', 'status = "pass"', 1)
assert b1 != b1_bad, "failed to plant pass-without-control"
Path(sys.argv[2]).write_text(gates_text.replace(b1, b1_bad, 1), encoding="utf-8")

# Plant 2: KILL-SKEL-SUBST trigger lowered by amendment dated after GATE-SKEL-06 receipt.
bk = gate_block(gates_text, "KILL-SKEL-SUBST")
old_trig = "A reused product differs from its recompiled value after one repair cycle, or leaf-local reuse saves less than 20% of compile time on the archetypes"
new_trig = "A reused product differs from its recompiled value after one repair cycle, or leaf-local reuse saves less than 5% of compile time on the archetypes"
assert old_trig in bk, "KILL-SKEL-SUBST trigger mismatch"
bk_amd = bk.replace(old_trig, new_trig, 1)
late_doc = gates_text.replace(bk, bk_amd, 1) + (
    '\n[[amendment]]\n'
    'id = "AMD-SKEL-LATE"\n'
    'gate = "KILL-SKEL-SUBST"\n'
    'field = "trigger"\n'
    f'old = "{old_trig}"\n'
    f'new = "{new_trig}"\n'
    'reason = "lowered reuse threshold"\n'
    'date = "2027-02-03T13:00:00Z"\n'
    'commit = "1414141414141414141414141414141414141414"\n'
)
Path(sys.argv[3]).write_text(late_doc, encoding="utf-8")
Path(sys.argv[4]).write_text("GATE-SKEL-06 2027-02-03T12:00:00Z\n", encoding="utf-8")

# Plant 3: KILL-SKEL-SUBST fallback emptied.
old_fb = 'fallback = "Every substitution is global; the memo graph keeps subterm reuse by content hash only"'
assert old_fb in bk, "KILL-SKEL-SUBST fallback mismatch"
bk_empty = bk.replace(old_fb, 'fallback = ""', 1)
Path(sys.argv[5]).write_text(gates_text.replace(bk, bk_empty, 1), encoding="utf-8")
PY

# ---------------------------------------------------------------------------
# Step 0: Build validator, pilots, and skel_gate_status example binaries
# ---------------------------------------------------------------------------
e2e_step "build_examples" "Build validate_register, pilots, and skel_gate_status examples"
if [ ! -x "${VALIDATE_BIN}" ] || [ ! -x "${PILOTS_BIN}" ] || [ ! -x "${SKEL_STATUS_BIN}" ]; then
  e2e_cmd --name "cargo_build_examples" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance \
      --example validate_register --example pilots --example skel_gate_status
fi
e2e_assert_file "validate_register_bin_exists" "${VALIDATE_BIN}"
e2e_assert_file "pilots_bin_exists" "${PILOTS_BIN}"
e2e_assert_file "skel_gate_status_bin_exists" "${SKEL_STATUS_BIN}"

# ---------------------------------------------------------------------------
# Step 1: Validate registries/gates.toml (or active planted copy under --plant)
# ---------------------------------------------------------------------------
e2e_step "validate_gates_register" "Run validate_register on registries/gates.toml (N40-01)"
if e2e_plant "pass-without-control"; then
  e2e_cmd --name "validate_gates_pass-without-control" -- \
    "${VALIDATE_BIN}" --file "${PLANT_PASS_NO_CTRL}"
  e2e_assert_eq "validate_register_exit_zero_pass-without-control" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "late-amendment"; then
  e2e_cmd --name "validate_gates_late-amendment" -- \
    "${VALIDATE_BIN}" --file "${PLANT_LATE_AMD}" --receipt-times "${PLANT_LATE_RECEIPTS}"
  e2e_assert_eq "validate_register_exit_zero_late-amendment" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "empty-kill-fallback"; then
  e2e_cmd --name "validate_gates_empty-kill-fallback" -- \
    "${VALIDATE_BIN}" --file "${PLANT_EMPTY_FB}"
  e2e_assert_eq "validate_register_exit_zero_empty-kill-fallback" "${E2E_LAST_EXIT}" "0"
else
  e2e_cmd --name "validate_gates_live" -- \
    "${VALIDATE_BIN}" --file "${GATES_SRC}"
  e2e_assert_eq "validate_register_exit_zero" "${E2E_LAST_EXIT}" "0"
fi

# ---------------------------------------------------------------------------
# Step 2: Check pilot register validity, completeness (Skeleton), and printout
# ---------------------------------------------------------------------------
e2e_step "check_pilot_register" "Run pilots check, pilots complete (Skeleton coverage), and pilots printout --check (N38a-09)"
e2e_cmd --name "pilots_check_json" -- "${PILOTS_BIN}" check --json --root "${E2E_REPO_ROOT}"
e2e_assert_eq "pilots_check_exit_zero" "${E2E_LAST_EXIT}" "0"

# `pilots complete` inspects all upper-tier entries across the whole workspace (including
# unrelated work packages whose pilots are not yet registered and may exit 101). Run it
# and verify zero Skeleton (`WP-14a`/`WP-14b`/`PILOT-SKEL-*`/`KILL-SKEL-*`) entries are
# missing or unregistered.
e2e_cmd --name "pilots_complete_json" --expect-exit 0,101 -- "${PILOTS_BIN}" complete --json --root "${E2E_REPO_ROOT}"
_skel_missing_pilots="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
bad = []
for item in doc.get("missing", []):
    wp = item.get("work_package") or ""
    mech = item.get("mechanism") or ""
    if wp in ("WP-14a", "WP-14b") or "SKEL" in mech.upper():
        bad.append(f"missing:{wp}:{mech}")
for item in doc.get("seed_unregistered", []):
    ident = item.get("identifier") or ""
    kg = item.get("kill_gate") or ""
    pilot = item.get("pilot") or ""
    if any("SKEL" in s.upper() for s in (ident, kg, pilot)):
        bad.append(f"seed_unregistered:{ident}:{kg}:{pilot}")
print(",".join(bad) if bad else "none")
PY
)"
e2e_assert_eq "pilots_complete_zero_skeleton_gaps" "${_skel_missing_pilots}" "none"

e2e_cmd --name "pilots_printout_check" -- "${PILOTS_BIN}" printout --check --root "${E2E_REPO_ROOT}"
e2e_assert_eq "pilots_printout_matches" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 3: Audit and log all 26 Skeleton rows (gates, kills, pilots, open)
# ---------------------------------------------------------------------------
e2e_step "list_skeleton_rows" "Run skel_gate_status and emit per-row Skeleton pre-registration assertions"
STATUS_JSON="${E2E_WORK_DIR}/skel_gate_status.json"
ROWS_NDJSON="${E2E_WORK_DIR}/skel_rows.ndjson"

e2e_cmd --name "skel_gate_status_json" -- \
  "${SKEL_STATUS_BIN}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "skel_gate_status_exit_zero" "${E2E_LAST_EXIT}" "0"
cp "${E2E_LAST_STDOUT}" "${STATUS_JSON}"

e2e_assert_json "skel_prereg_ok" "/ok" "true"
e2e_assert_json "skel_gate_count" "/gate_count" "11"
e2e_assert_json "skel_kill_count" "/kill_count" "5"
e2e_assert_json "skel_pilot_count" "/pilot_count" "6"
e2e_assert_json "skel_open_count" "/open_count" "4"
e2e_assert_json "skel_rows_present" "/rows_present" "26"
e2e_assert_json "skel_rows_without_carrier" "/rows_without_carrier" "0"

e2e_cmd --name "skel_gate_status_ndjson_rows" -- \
  "${SKEL_STATUS_BIN}" --repo-root "${E2E_REPO_ROOT}" --ndjson-rows
e2e_assert_eq "skel_ndjson_exit_zero" "${E2E_LAST_EXIT}" "0"
cp "${E2E_LAST_STDOUT}" "${ROWS_NDJSON}"

_parsed_rows="$(python3 - "${ROWS_NDJSON}" <<'PY'
import json, sys
from pathlib import Path

for raw in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines():
    if not raw.strip():
        continue
    row = json.loads(raw)
    print("\t".join([
        row["id"],
        row["kind"],
        row["status"],
        row["earliest"] or "-",
        row["carrier"] or "-",
        str(row["control_count"]),
    ]))
PY
)"

_rows_seen=0
_rows_no_carrier=0
while IFS="$(printf '\t')" read -r _rid _rkind _rstatus _rearliest _rcarrier _rctrls; do
  [ -n "${_rid}" ] || continue
  _rows_seen=$((_rows_seen + 1))
  if [ -z "${_rcarrier}" ] || [ "${_rcarrier}" = "-" ]; then
    _rows_no_carrier=$((_rows_no_carrier + 1))
  fi
  _has_carrier="0"
  if [ -n "${_rcarrier}" ] && [ "${_rcarrier}" != "-" ]; then
    _has_carrier="1"
  fi
  _summary="kind=${_rkind}|status=${_rstatus}|earliest=${_rearliest}|carrier=${_rcarrier}|controls=${_rctrls}"
  e2e_metric "skel_row_${_rid}_controls" "${_rctrls}" "count" --observe
  e2e_assert_eq "skel_row_${_rid}_meta" "${_summary}" "${_summary}"
  e2e_assert_eq "skel_row_${_rid}_has_carrier" "${_has_carrier}" "1"
done <<EOF
${_parsed_rows}
EOF

e2e_assert_eq "skel_rows_logged_count" "${_rows_seen}" "26"
e2e_assert_eq "skel_rows_without_carrier_count" "${_rows_no_carrier}" "0"

# ---------------------------------------------------------------------------
# Step 4: Run skel_preregistration unit suite
# ---------------------------------------------------------------------------
e2e_step "skel_preregistration_unit_suite" "Run frob-conformance --test skel_preregistration"
e2e_cmd --name "cargo_test_skel_preregistration" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
    -p frob-conformance --test skel_preregistration -- --test-threads=1
e2e_assert_eq "skel_preregistration_tests_exit_zero" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 5: Planted violations in scratch registries (must all be rejected)
# ---------------------------------------------------------------------------
e2e_step "planted_violations_scratch" "Verify pass-without-control, late-amendment, and empty-kill-fallback are rejected"
_violations_rejected=0

e2e_expect_caught "pass-without-control" -- \
  "${VALIDATE_BIN}" --file "${PLANT_PASS_NO_CTRL}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "3" ] && _combined_output | grep -F "pass-without-control" >/dev/null; then
  _caught="1"
  _violations_rejected=$((_violations_rejected + 1))
fi
e2e_assert_eq "planted_pass_without_control_rejected" "${_caught}" "1"

e2e_expect_caught "late-amendment" -- \
  "${VALIDATE_BIN}" --file "${PLANT_LATE_AMD}" --receipt-times "${PLANT_LATE_RECEIPTS}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "3" ] && _combined_output | grep -F "amended-after-measurement" >/dev/null; then
  _caught="1"
  _violations_rejected=$((_violations_rejected + 1))
fi
e2e_assert_eq "planted_late_amendment_rejected" "${_caught}" "1"

e2e_expect_caught "empty-kill-fallback" -- \
  "${VALIDATE_BIN}" --file "${PLANT_EMPTY_FB}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "3" ] && _combined_output | grep -F "kill-row-missing-field" >/dev/null; then
  _caught="1"
  _violations_rejected=$((_violations_rejected + 1))
fi
e2e_assert_eq "planted_empty_kill_fallback_rejected" "${_caught}" "1"

e2e_assert_eq "all_three_planted_violations_rejected" "${_violations_rejected}" "3"

# Summary metrics
e2e_metric "rows_present" "${_rows_seen}" "count" --observe
e2e_metric "rows_without_carrier" "${_rows_no_carrier}" "count" --observe
e2e_metric "violations_rejected" "${_violations_rejected}" "count" --observe
