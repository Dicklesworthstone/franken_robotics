#!/usr/bin/env bash
# e2e: bead=N19b-25 milestone=M3 labels=frob-scene,frontier,habitat,m3,pilot gates=KILL-FCLEAR seed=0 timeout_s=300 needs=cpu plants=omit-heading-term,omit-cell-error-e
#
# End-to-end verification of PILOT-C-33 (bead N19b-25, KILL-FCLEAR, C-33, KA-448, KA-449,
# KA-451, CX-193, CX-194):
#   1. Verifies PILOT-C-33 registration precedes results and frozen protocol BLAKE3 matches.
#   2. Runs unit tests in tools/pilots/clearance/ (8/8).
#   3. Runs clearance_pilot.py across all 5 fixtures at both resolutions, logs per-fixture
#      false_witnesses, false_cuts, unresolved_share, band_m, compares deterministic digest
#      against the registered receipt (when recorded), and verifies falsifier-rejected verdict.
#   4. Exercises both negative controls via --verify-plants (omit-heading-term, omit-cell-error-e).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_clearance" "N19b-25" "$@"
e2e_gate "KILL-FCLEAR"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_clearance.sh\n'
  exit 77
fi

PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/clearance-complexes.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
PILOT_PY="${E2E_REPO_ROOT}/tools/pilots/clearance/clearance_pilot.py"
SCRATCH="${E2E_WORK_DIR}/scratch_clearance"
mkdir -p "${SCRATCH}"

ACTIVE_VARIANT="none"
if e2e_plant "omit-heading-term"; then
  ACTIVE_VARIANT="omit_heading_term"
elif e2e_plant "omit-cell-error-e"; then
  ACTIVE_VARIANT="omit_cell_error_e"
fi

# ---------------------------------------------------------------------------
# Step 1: Verify PILOT-C-33 registration precedes results and protocol hash
# ---------------------------------------------------------------------------
e2e_step "registration_order" "Verify PILOT-C-33 registration, protocol BLAKE3, and ledger ordering"
e2e_assert_file "protocol_file_exists" "${PROTO_PATH}" --gate "KILL-FCLEAR"
e2e_assert_file "pilots_toml_exists" "${PILOTS_TOML}" --gate "KILL-FCLEAR"
e2e_assert_file "pilot_program_exists" "${PILOT_PY}" --gate "KILL-FCLEAR"

CHECK_REG_PY="${SCRATCH}/check_reg.py"
cat >"${CHECK_REG_PY}" <<'PY'
import re
import subprocess
import sys
from pathlib import Path

repo = Path(sys.argv[1])
proto = repo / "docs/pilots/clearance-complexes.md"
pilots = (repo / "crates/frob-conformance/registry/pilots.toml").read_text(encoding="utf-8")

actual_b3 = "blake3:" + subprocess.check_output(["b3sum", "--no-names", str(proto)], text=True).strip()
m = re.search(r'\[\[pilot\]\]\s*\nid\s*=\s*"PILOT-C-33"(.*?)(?=\n\[\[pilot\]\]\s*$|\Z)', pilots, re.S)
assert m, "PILOT-C-33 entry missing from pilots.toml"
block = m.group(1)
proto_m = re.search(r'protocol\s*=\s*\{([^}]*)\}', block)
assert proto_m, "protocol inline table missing in PILOT-C-33"
ptxt = proto_m.group(1)
b3_m = re.search(r'blake3\s*=\s*"([^"]+)"', ptxt)
assert b3_m and b3_m.group(1) == actual_b3, f"protocol blake3 mismatch: {b3_m.group(1) if b3_m else None} vs {actual_b3}"
frozen_m = re.search(r'frozen\s*=\s*"([^"]+)"', ptxt)
seq_m = re.search(r'ledger_seq\s*=\s*"([^"]+)"', ptxt)
assert frozen_m and seq_m and seq_m.group(1) == "0001", "registration ledger_seq must be 0001"

res_blocks = re.split(r'\n\[\[pilot\.result\]\]\s*\n', block)[1:]
if res_blocks:
    prev_seq = seq_m.group(1)
    latest_rec = None
    for idx, rtxt in enumerate(res_blocks):
        r_b3 = re.search(r'protocol_blake3\s*=\s*"([^"]+)"', rtxt)
        r_date = re.search(r'date\s*=\s*"([^"]+)"', rtxt)
        r_seq = re.search(r'ledger_seq\s*=\s*"([^"]+)"', rtxt)
        r_rec = re.search(r'receipt\s*=\s*"blake3:([0-9a-f]{64})"', rtxt)
        assert r_b3 and r_b3.group(1) == actual_b3, f"result[{idx}] protocol_blake3 mismatch"
        assert r_date and r_date.group(1) >= frozen_m.group(1), f"result[{idx}] predates registration frozen date"
        assert r_seq and int(r_seq.group(1)) > int(prev_seq), f"result[{idx}] ledger_seq does not increase strictly"
        assert r_rec, f"result[{idx}] committed receipt hash missing in pilot.result"
        rec_file = repo / "receipts/pilots" / f"{r_rec.group(1)}.json"
        assert rec_file.is_file(), f"result[{idx}] missing receipt file {rec_file}"
        actual_rec = subprocess.check_output(["b3sum", "--no-names", str(rec_file)], text=True).strip()
        assert actual_rec == r_rec.group(1), f"result[{idx}] receipt digest mismatch on disk"
        prev_seq = r_seq.group(1)
        latest_rec = r_rec.group(1)
    print(f"STATUS=WITH_RESULT RESULTS={len(res_blocks)} RECEIPT={latest_rec} PROTO={actual_b3}")
else:
    print(f"STATUS=REGISTERED_ONLY RECEIPT=none PROTO={actual_b3}")
PY
e2e_cmd --name "check_registration" -- python3 "${CHECK_REG_PY}" "${E2E_REPO_ROOT}"
e2e_assert_eq "check_registration_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FCLEAR"

REG_RECEIPT="$(sed -n 's/.*RECEIPT=\([^ ]*\).*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"

# ---------------------------------------------------------------------------
# Step 2: Unit tests (only when ACTIVE_VARIANT == none)
# ---------------------------------------------------------------------------
if [ "${ACTIVE_VARIANT}" = "none" ]; then
  e2e_step "unit_tests" "Run PILOT-C-33 unit test suite"
  e2e_cmd --name "clearance_unittests" -- \
    env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/clearance" \
    python3 -m unittest discover -s "${E2E_REPO_ROOT}/tools/pilots/clearance" -v
  e2e_assert_eq "clearance_unittests_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FCLEAR"
fi

# ---------------------------------------------------------------------------
# Step 3: Run clearance prototype and audit fixtures + receipt digest
# ---------------------------------------------------------------------------
e2e_step "run_prototype" "Execute PILOT-C-33 clearance complexes prototype (variant=${ACTIVE_VARIANT})"
OUT_JSON="${SCRATCH}/clearance_${ACTIVE_VARIANT}.json"
e2e_cmd --name "run_clearance_pilot" -- \
  python3 "${PILOT_PY}" --variant "${ACTIVE_VARIANT}" --out-json "${OUT_JSON}"
e2e_assert_eq "run_clearance_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FCLEAR"

if [ "${ACTIVE_VARIANT}" = "none" ]; then
  DIGEST_1="$(b3sum --no-names "${OUT_JSON}")"
  if [ "${REG_RECEIPT}" != "none" ]; then
    e2e_assert_eq "receipt_digest_matches_register" "${DIGEST_1}" "${REG_RECEIPT}" --gate "KILL-FCLEAR"
  fi
fi

AUDIT_PY="${SCRATCH}/audit_clearance.py"
cat >"${AUDIT_PY}" <<'PY'
import json
import sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
expected_verdict = sys.argv[2]

false_w = int(doc["total_false_witnesses"])
false_c = int(doc["total_false_cuts"])
unknown_o = int(doc["total_unknown_oracles"])
unverified_c = int(doc["total_unverified_cuts"])
unresolved = doc["home_unresolved_share"]
print(
    f"PILOT_SUMMARY verdict={doc['verdict']} false_witnesses={false_w} "
    f"false_cuts={false_c} unknown_oracles={unknown_o} unverified_cuts={unverified_c} "
    f"unresolved_default={unresolved.get('default')} "
    f"unresolved_fine={unresolved.get('fine')} planted_wall_flipped={doc['planted_wall_flipped']}"
)
for case in doc["cases"]:
    for pr in case["per_resolution"]:
        print(
            f"FIXTURE name={case['name']} lattice={pr['lattice']} band_m={pr['band_e_m']} "
            f"verdict={pr['verdict']} bf_passable={case['brute_force_passable']} "
            f"oracle_status={case['oracle_status']} oracle_method={case['oracle_method']} "
            f"false_witnesses={pr['false_witnesses']} false_cuts={pr['false_cuts']} "
            f"unverified_cuts={pr['unverified_cuts']} offense={case.get('first_offense')}"
        )

assert doc["planted_wall_flipped"] is True, "planted wall did not flip outer verdict"
assert doc["verdict"] == expected_verdict, f"verdict mismatch: got {doc['verdict']} expected {expected_verdict}"
if expected_verdict == "falsifier-rejected":
    assert false_w == 0 and false_c == 0, f"falsifier tripped: fw={false_w} fc={false_c}"
    assert unknown_o == 0 and unverified_c == 0, (
        f"incomplete oracle cannot justify falsifier-rejected: unknown={unknown_o} unverified_cuts={unverified_c}"
    )
    for case in doc["cases"]:
        assert case["oracle_status"] in ("passable", "impassable"), f"unknown oracle for {case['name']}"
        assert case["oracle_budget_exhausted"] is False, f"budget exhausted for {case['name']}"
        if case["brute_force_passable"] is False:
            assert case["oracle_exclusion_verified"] is True, f"unverified exclusion for {case['name']}"
PY

if [ "${ACTIVE_VARIANT}" = "omit_cell_error_e" ]; then
  # Negative control must fail falsifier (trigger non-zero false witnesses)
  e2e_expect_caught --name "audit_omit_cell_error_e" --gate "KILL-FCLEAR" -- \
    python3 "${AUDIT_PY}" "${OUT_JSON}" "falsifier-rejected"
elif [ "${ACTIVE_VARIANT}" = "omit_heading_term" ]; then
  e2e_expect_caught --name "audit_omit_heading_term" --gate "KILL-FCLEAR" -- \
    env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/clearance" \
    python3 -c "import math, clearance_pilot as cp
obs = cp.corner_obstacles(0.90)
r = cp.classify_fixture(bounds=(-1.5,-0.05,1.0,1.9), delta_m=0.0125, headings=32, length_m=1.18, width_m=0.60, obstacles=obs, start=(-1.1,0.45,0.0), goal=(0.45,1.50,0.5*math.pi), variant='omit_heading_term')
fw, cfg = cp.verify_witness_exact_collision_free(r, 1.18, 0.60, obs)
assert fw == 0, f'caught false witness {cfg}'"
else
  e2e_cmd --name "audit_clearance_report" -- python3 "${AUDIT_PY}" "${OUT_JSON}" "falsifier-rejected"
  e2e_assert_eq "audit_clearance_report_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FCLEAR"
fi
