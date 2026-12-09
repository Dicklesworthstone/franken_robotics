#!/usr/bin/env bash
# e2e: bead=N22c-35 milestone=M3 labels=frob-gait,frontier,m3,pilot,reflex gates=KILL-FREEPERIOD seed=0 timeout_s=600 needs=cpu plants=omit-saltation
#
# End-to-end verification of PILOT-FREEPERIOD-01 (bead N22c-35, KILL-FREEPERIOD, C-16, KA-560):
#   1. Verifies PILOT-FREEPERIOD-01 pre-registration order and frozen protocol BLAKE3 digest.
#   2. Runs unit test suite in tools/pilots/free_period/ and `cargo test -p frob-conformance
#      --test pilot_register` on the positive path.
#   3. Runs free_period_pilot.py across planar loop (mu in {0.1, 0.5, 1, 2}), 8-spoke rimless
#      wheel, and 3-deg compass gait (with 48-digit Decimal extended-precision reference),
#      logs per-system metrics, compares deterministic receipt, and fails with a plant-named
#      assertion under --verify-plants (`omit-saltation`).
#   4. Exercises both negative controls via e2e_expect_caught (`omit-saltation` on the hybrid
#      rimless wheel; `clock-forced-fold` on the autonomous planar loop) so KILL-FREEPERIOD
#      always carries caught controls on positive runs as well as planted runs.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_free_period" "N22c-35" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_free_period.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "KILL-FREEPERIOD"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/free-period-orbits.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
PILOT_PY="${E2E_REPO_ROOT}/tools/pilots/free_period/free_period_pilot.py"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n22c-35-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"
SCRATCH="${E2E_WORK_DIR}/scratch_free_period"
mkdir -p "${SCRATCH}"

ACTIVE_PLANT=""
ACTIVE_VARIANT="none"
PLANT_TAG=""
if e2e_plant "omit-saltation"; then
  ACTIVE_PLANT="omit-saltation"
  ACTIVE_VARIANT="omit_saltation"
  PLANT_TAG="omit-saltation:"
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
import tomllib
from pathlib import Path

repo = Path(sys.argv[1])
proto = repo / "docs/pilots/free-period-orbits.md"
with (repo / "crates/frob-conformance/registry/pilots.toml").open("rb") as fh:
    reg = tomllib.load(fh)

actual_b3 = "blake3:" + subprocess.check_output(["b3sum", "--no-names", str(proto)], text=True, timeout=30).strip()
matches = [p for p in reg.get("pilot", []) if p.get("id") == "PILOT-FREEPERIOD-01"]
assert len(matches) == 1, f"expected 1 PILOT-FREEPERIOD-01 entry in pilots.toml, found {len(matches)}"
entry = matches[0]
ptbl = entry.get("protocol")
assert isinstance(ptbl, dict), "protocol table missing in PILOT-FREEPERIOD-01"
assert ptbl.get("blake3") == actual_b3, f"protocol blake3 mismatch: {ptbl.get('blake3')} vs {actual_b3}"
frozen = str(ptbl.get("frozen", ""))
reg_seq = str(ptbl.get("ledger_seq", ""))
assert frozen and reg_seq == "0001", f"registration frozen={frozen!r} ledger_seq={reg_seq!r} invalid"

results = entry.get("result", [])
if results:
    prev_seq = int(reg_seq)
    latest_rec = None
    for idx, res in enumerate(results):
        assert res.get("protocol_blake3") == actual_b3, f"result[{idx}] protocol_blake3 mismatch"
        r_date = str(res.get("date", ""))
        assert r_date >= frozen, f"result[{idx}] predates registration frozen date"
        r_seq = int(str(res.get("ledger_seq", "")))
        assert r_seq > prev_seq, f"result[{idx}] ledger_seq does not increase strictly"
        r_rec_m = re.fullmatch(r"blake3:([0-9a-f]{64})", str(res.get("receipt", "")))
        assert r_rec_m, f"result[{idx}] committed receipt hash missing or malformed in pilot.result"
        rec_hex = r_rec_m.group(1)
        rec_file = repo / "receipts/pilots" / f"{rec_hex}.json"
        assert rec_file.is_file(), f"result[{idx}] missing receipt file {rec_file}"
        actual_rec = subprocess.check_output(["b3sum", "--no-names", str(rec_file)], text=True, timeout=30).strip()
        assert actual_rec == rec_hex, f"result[{idx}] receipt digest mismatch on disk"
        prev_seq = r_seq
        latest_rec = rec_hex
    print(f"STATUS=WITH_RESULT RESULTS={len(results)} RECEIPT={latest_rec} PROTO={actual_b3}")
else:
    print(f"STATUS=REGISTERED_ONLY RECEIPT=none PROTO={actual_b3}")
PY
e2e_cmd --name "check_registration" -- python3 "${CHECK_REG_PY}" "${E2E_REPO_ROOT}"
e2e_assert_eq "check_registration_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"

REG_RECEIPT="$(sed -n 's/.*RECEIPT=\([^ ]*\).*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"

# ---------------------------------------------------------------------------
# Step 2: Unit tests & pilot_register schema suite (only when ACTIVE_VARIANT == none)
# ---------------------------------------------------------------------------
if [ "${ACTIVE_VARIANT}" = "none" ]; then
  e2e_step "unit_tests" "Run PILOT-FREEPERIOD-01 unit test suite and pilot_register schema check"
  e2e_cmd --name "free_period_unittests" -- \
    env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/free_period" \
    python3 -m unittest discover -s "${E2E_REPO_ROOT}/tools/pilots/free_period" -v
  e2e_assert_eq "free_period_unittests_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"

  e2e_cmd --name "cargo_test_pilot_register" --expect-exit "0" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 4 -p frob-conformance --test pilot_register -- --test-threads=1
  e2e_assert_eq "pilot_register_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"
fi

# ---------------------------------------------------------------------------
# Step 3: Execute autonomous orbit pilot and audit metrics + receipt digest
# ---------------------------------------------------------------------------
e2e_step "run_prototype" "Execute PILOT-FREEPERIOD-01 prototype (variant=${ACTIVE_VARIANT})"
OUT_JSON="${SCRATCH}/free_period_${ACTIVE_VARIANT}.json"
e2e_cmd --name "run_free_period_pilot" -- \
  python3 "${PILOT_PY}" --variant "${ACTIVE_VARIANT}" --out-json "${OUT_JSON}"
e2e_assert_eq "run_free_period_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"

if [ "${ACTIVE_VARIANT}" = "none" ] && [ -f "${OUT_JSON}" ]; then
  DIGEST_1="$(b3sum --no-names "${OUT_JSON}")"
  if [ -n "${REG_RECEIPT}" ] && [ "${REG_RECEIPT}" != "none" ]; then
    REG_FILE="${E2E_REPO_ROOT}/receipts/pilots/${REG_RECEIPT}.json"
    COMPARE_REC_PY="${SCRATCH}/compare_receipt.py"
    cat >"${COMPARE_REC_PY}" <<'PY'
import json
import sys
from pathlib import Path

live = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
ref = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
if live.get("environment") == ref.get("environment"):
    print("SAME_ENV")
    sys.exit(0)
for key in ("schema", "pilot_id", "bead", "variant", "protocol_blake3", "verdict"):
    assert live.get(key) == ref.get(key), f"cross-platform mismatch on {key}: {live.get(key)!r} vs {ref.get(key)!r}"
assert live["summary"]["controls_passed"] == ref["summary"]["controls_passed"]
for l_row, r_row in zip(live["planar_loop"], ref["planar_loop"], strict=True):
    assert l_row["name"] == r_row["name"]
    assert abs(l_row["period_bordered"] - r_row["period_bordered"]) <= 1e-11
    assert abs(l_row["multiplier_section"][0]["re"] - r_row["multiplier_section"][0]["re"]) <= 1e-11
assert abs(live["rimless_wheel"]["period_bordered"] - ref["rimless_wheel"]["period_bordered"]) <= 1e-11
assert abs(live["rimless_wheel"]["multiplier_section"][0]["re"] - ref["rimless_wheel"]["multiplier_section"][0]["re"]) <= 1e-11
assert abs(live["compass_gait"]["period_bordered"] - ref["compass_gait"]["period_bordered"]) <= 1e-11
for lm, rm in zip(live["compass_gait"]["multiplier_section"], ref["compass_gait"]["multiplier_section"], strict=True):
    assert abs(complex(lm["re"], lm["im"]) - complex(rm["re"], rm["im"])) <= 1e-11
print(f"CROSS_ENV live={live.get('environment')!r} ref={ref.get('environment')!r}")
PY
    e2e_cmd --name "compare_free_period_receipt" -- python3 "${COMPARE_REC_PY}" "${OUT_JSON}" "${REG_FILE}"
    e2e_assert_eq "compare_free_period_receipt_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"
    if grep -q '^SAME_ENV$' "${E2E_LAST_STDOUT}"; then
      e2e_assert_eq "receipt_digest_matches_register" "${DIGEST_1}" "${REG_RECEIPT}" --gate "KILL-FREEPERIOD"
    fi
  fi
fi

METRICS_TSV="${SCRATCH}/free_period_metrics_${ACTIVE_VARIANT}.tsv"
AUDIT_PY="${SCRATCH}/audit_free_period.py"
cat >"${AUDIT_PY}" <<'PY'
import json
import sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
expected_verdict = sys.argv[2]
metrics_tsv = Path(sys.argv[3])
s = doc["summary"]

metrics_tsv.write_text(
    "\t".join(
        [
            f"{s['max_form_disagreement']:.12e}",
            f"{s['max_planar_closed_form_error']:.12e}",
            f"{s['max_planar_param_sens_error']:.12e}",
            f"{s['max_planar_clock_forced_det']:.12e}",
            f"{s['rimless_closed_form_error']:.12e}",
            f"{s['compass_max_ref_disagreement']:.12e}",
        ]
    )
    + "\n",
    encoding="utf-8",
)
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

e2e_cmd --name "audit_free_period_report" --expect-exit "0,1" -- \
  python3 "${AUDIT_PY}" "${OUT_JSON}" "falsifier-rejected" "${METRICS_TSV}"
e2e_assert_eq "${PLANT_TAG}audit_free_period_report_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FREEPERIOD"

if [ -z "${ACTIVE_PLANT}" ] && [ -f "${METRICS_TSV}" ]; then
  IFS=$'\t' read -r _mfd _mpcf _mpps _mpcd _rcf _cmr < "${METRICS_TSV}"
  e2e_metric "max_form_disagreement" "${_mfd}" "multiplier_diff" "<=" "1e-6" --gate "KILL-FREEPERIOD"
  e2e_metric "max_planar_closed_form_error" "${_mpcf}" "multiplier_diff" "<=" "1e-9" --gate "KILL-FREEPERIOD"
  e2e_metric "max_planar_param_sens_error" "${_mpps}" "sensitivity_diff" "<=" "1e-9" --gate "KILL-FREEPERIOD"
  e2e_metric "max_planar_clock_forced_det" "${_mpcd}" "determinant" "<=" "1e-12" --gate "KILL-FREEPERIOD"
  e2e_metric "rimless_closed_form_error" "${_rcf}" "multiplier_diff" "<=" "1e-9" --gate "KILL-FREEPERIOD"
  e2e_metric "compass_max_ref_disagreement" "${_cmr}" "multiplier_diff" "<=" "1e-6" --gate "KILL-FREEPERIOD"
fi

# ---------------------------------------------------------------------------
# Step 4: Negative controls (always verified via e2e_expect_caught)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify omit-saltation and clock-forced-fold negative controls are caught"

CONTROLS_PY="${SCRATCH}/check_free_period_controls.py"
cat >"${CONTROLS_PY}" <<'PY'
import sys

try:
    import free_period_pilot as fp

    mode = sys.argv[1]
    if mode == "omit_saltation":
        rw = fp.run_rimless_wheel(omit_saltation=True)
        dis = float(rw["form_disagreement"])
        print(f"CONTROL mode={mode} form_disagreement={dis:.6e}")
        if dis > 1e-6:
            raise SystemExit(2)
        print(f"UNCAUGHT mode={mode} form_disagreement={dis:.6e}", file=sys.stderr)
        raise SystemExit(0)
    if mode == "clock_forced_fold":
        pl = fp.run_planar_case(1.0)
        det_val = abs(float(pl["clock_forced_det_I_minus_M"]))
        print(f"CONTROL mode={mode} abs_det_I_minus_M={det_val:.6e}")
        if det_val <= 1e-6:
            raise SystemExit(2)
        print(f"UNCAUGHT mode={mode} abs_det_I_minus_M={det_val:.6e}", file=sys.stderr)
        raise SystemExit(0)
    print(f"CONTROL_CRASH unknown mode={mode}", file=sys.stderr)
    raise SystemExit(0)
except SystemExit:
    raise
except Exception as exc:
    print(f"CONTROL_CRASH: {exc}", file=sys.stderr)
    raise SystemExit(0)
PY

e2e_expect_caught "plant_omit_saltation" --gate "KILL-FREEPERIOD" -- \
  env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/free_period" \
  python3 "${CONTROLS_PY}" "omit_saltation"
e2e_expect_caught "plant_clock_forced_fold" --gate "KILL-FREEPERIOD" -- \
  env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/free_period" \
  python3 "${CONTROLS_PY}" "clock_forced_fold"
e2e_metric "pilot_free_period_controls_caught" "2" "controls" "==" "2" --gate "KILL-FREEPERIOD"
