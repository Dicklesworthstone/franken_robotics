#!/usr/bin/env bash
# e2e: bead=N22c-35 milestone=M3 labels=frob-gait,frontier,m3,pilot,reflex gates=KILL-FREEPERIOD seed=0 timeout_s=300 needs=cpu plants=omit-saltation
#
# End-to-end verification of PILOT-FREEPERIOD-01 (bead N22c-35, KILL-FREEPERIOD, C-16, KA-560):
#   1. Verifies PILOT-FREEPERIOD-01 pre-registration order and frozen protocol BLAKE3 digest.
#   2. Runs unit test suite in tools/pilots/free_period/.
#   3. Runs free_period_pilot.py across planar loop (mu in {0.1, 0.5, 1, 2}), 8-spoke rimless
#      wheel, and 3-deg compass gait (with 48-digit Decimal extended-precision reference).
#   4. Logs per-system multiplier_section, multiplier_bordered, form_disagreement,
#      closed_form_error, dr_dmu, dT_dmu, bordered_condition, Newton iterations, and verdict.
#   5. Exercises the omit-saltation negative control via --plant omit-saltation.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_free_period" "N22c-35" "$@"
e2e_gate "KILL-FREEPERIOD"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_free_period.sh\n'
  exit 77
fi

PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/free-period-orbits.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
PILOT_PY="${E2E_REPO_ROOT}/tools/pilots/free_period/free_period_pilot.py"
SCRATCH="${E2E_WORK_DIR}/scratch_free_period"
mkdir -p "${SCRATCH}"

ACTIVE_VARIANT="none"
if e2e_plant "omit-saltation"; then
  ACTIVE_VARIANT="omit_saltation"
fi

# ---------------------------------------------------------------------------
# Step 1: Verify PILOT-FREEPERIOD-01 registration order & protocol BLAKE3
# ---------------------------------------------------------------------------
e2e_step "registration_order" "Verify PILOT-FREEPERIOD-01 registration, protocol BLAKE3, and ledger ordering"
e2e_assert_file "protocol_file_exists" "${PROTO_PATH}" --gate "KILL-FREEPERIOD"
e2e_assert_file "pilots_toml_exists" "${PILOTS_TOML}" --gate "KILL-FREEPERIOD"
e2e_assert_file "pilot_program_exists" "${PILOT_PY}" --gate "KILL-FREEPERIOD"

CHECK_REG_PY="${SCRATCH}/check_reg.py"
cat >"${CHECK_REG_PY}" <<'PY'
import re
import subprocess
import sys
from pathlib import Path

repo = Path(sys.argv[1])
proto = repo / "docs/pilots/free-period-orbits.md"
pilots = (repo / "crates/frob-conformance/registry/pilots.toml").read_text(encoding="utf-8")

actual_b3 = "blake3:" + subprocess.check_output(["b3sum", "--no-names", str(proto)], text=True).strip()
m = re.search(r'\[\[pilot\]\]\s*\nid\s*=\s*"PILOT-FREEPERIOD-01"(.*?)(?=\n\[\[pilot\]\]\s*$|\Z)', pilots, re.S)
assert m, "PILOT-FREEPERIOD-01 entry missing from pilots.toml"
block = m.group(1)
proto_m = re.search(r'protocol\s*=\s*\{([^}]*)\}', block)
assert proto_m, "protocol inline table missing in PILOT-FREEPERIOD-01"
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
e2e_assert_eq "check_registration_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"

REG_RECEIPT="$(sed -n 's/.*RECEIPT=\([^ ]*\).*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"

# ---------------------------------------------------------------------------
# Step 2: Unit tests (only when ACTIVE_VARIANT == none)
# ---------------------------------------------------------------------------
if [ "${ACTIVE_VARIANT}" = "none" ]; then
  e2e_step "unit_tests" "Run PILOT-FREEPERIOD-01 unit test suite"
  e2e_cmd --name "free_period_unittests" -- \
    env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/free_period" \
    python3 -m unittest discover -s "${E2E_REPO_ROOT}/tools/pilots/free_period" -v
  e2e_assert_eq "free_period_unittests_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"
fi

# ---------------------------------------------------------------------------
# Step 3: Execute autonomous orbit pilot and audit metrics + receipt digest
# ---------------------------------------------------------------------------
e2e_step "run_prototype" "Execute PILOT-FREEPERIOD-01 prototype (variant=${ACTIVE_VARIANT})"
OUT_JSON="${SCRATCH}/free_period_${ACTIVE_VARIANT}.json"
e2e_cmd --name "run_free_period_pilot" -- \
  python3 "${PILOT_PY}" --variant "${ACTIVE_VARIANT}" --out-json "${OUT_JSON}"
e2e_assert_eq "run_free_period_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"

if [ "${ACTIVE_VARIANT}" = "none" ]; then
  DIGEST_1="$(b3sum --no-names "${OUT_JSON}")"
  if [ "${REG_RECEIPT}" != "none" ]; then
    e2e_assert_eq "receipt_digest_matches_register" "${DIGEST_1}" "${REG_RECEIPT}" --gate "KILL-FREEPERIOD"
  fi
fi

AUDIT_PY="${SCRATCH}/audit_free_period.py"
cat >"${AUDIT_PY}" <<'PY'
import json
import sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
expected_verdict = sys.argv[2]
s = doc["summary"]
print(
    f"PILOT_SUMMARY verdict={doc['verdict']} max_form_disagreement={s['max_form_disagreement']:.3e} "
    f"max_planar_closed_form_error={s['max_planar_closed_form_error']:.3e} "
    f"max_planar_param_sens_error={s['max_planar_param_sens_error']:.3e} "
    f"max_planar_clock_forced_det={s['max_planar_clock_forced_det']:.3e} "
    f"rimless_closed_form_error={s['rimless_closed_form_error']:.3e} "
    f"compass_max_ref_disagreement={s['compass_max_ref_disagreement']:.3e} "
    f"controls_passed={s['controls_passed']}"
)
for row in doc["planar_loop"]:
    print(
        f"SYSTEM name={row['name']} multiplier_section={row['multiplier_section']} "
        f"multiplier_bordered={row['multiplier_bordered']} form_disagreement={row['form_disagreement']:.3e} "
        f"closed_form_error={row['closed_form_error']:.3e} dr_dmu={row['dr_dmu']:.12f} "
        f"dT_dmu={row['dT_dmu']:.12e} bordered_condition={row['bordered_condition']:.4f} "
        f"iters_sec={row['newton_iters_section']} iters_brd={row['newton_iters_bordered']}"
    )
rw = doc["rimless_wheel"]
print(
    f"SYSTEM name={rw['name']} multiplier_section={rw['multiplier_section']} "
    f"multiplier_bordered={rw['multiplier_bordered']} form_disagreement={rw['form_disagreement']:.3e} "
    f"closed_form_error={rw['closed_form_error']:.3e} bordered_condition={rw['bordered_condition']:.4f} "
    f"iters_sec={rw['newton_iters_section']} iters_brd={rw['newton_iters_bordered']}"
)
cg = doc["compass_gait"]
print(
    f"SYSTEM name={cg['name']} multiplier_section={cg['multiplier_section']} "
    f"multiplier_bordered={cg['multiplier_bordered']} form_disagreement={cg['form_disagreement']:.3e} "
    f"ref_err_sec={cg['ref_disagreement_section']:.3e} ref_err_brd={cg['ref_disagreement_bordered']:.3e} "
    f"bordered_condition={cg['bordered_condition']:.4f} "
    f"iters_sec={cg['newton_iters_section']} iters_brd={cg['newton_iters_bordered']}"
)

assert doc["verdict"] == expected_verdict, f"verdict mismatch: got {doc['verdict']} expected {expected_verdict}"
if expected_verdict == "falsifier-rejected":
    assert s["max_form_disagreement"] <= 1e-6, f"form disagreement too large: {s['max_form_disagreement']}"
    assert s["max_planar_closed_form_error"] <= 1e-9
    assert s["max_planar_param_sens_error"] <= 1e-9
    assert s["max_planar_clock_forced_det"] <= 1e-12
    assert s["rimless_closed_form_error"] <= 1e-9
    assert s["compass_max_ref_disagreement"] <= 1e-6
    assert s["controls_passed"] is True
PY

if [ "${ACTIVE_VARIANT}" = "omit_saltation" ]; then
  e2e_expect_caught --name "audit_omit_saltation" --gate "KILL-FREEPERIOD" -- \
    python3 "${AUDIT_PY}" "${OUT_JSON}" "falsifier-rejected"
else
  e2e_cmd --name "audit_free_period_report" -- python3 "${AUDIT_PY}" "${OUT_JSON}" "falsifier-rejected"
  e2e_assert_eq "audit_free_period_report_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"
fi
