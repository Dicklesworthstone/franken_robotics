#!/usr/bin/env bash
# e2e: bead=N15b-22 milestone=M6 labels=sinew,pilot,moonshot gates=KILL-SINEW-ROTOR,GATE-GAUNT-08 seed=0 timeout_s=600 needs=cpu plants=no-air-port,hover-only-inflow
#
# End-to-end verification of PILOT-SINEW-03 (bead N15b-22, epic BD-419, KA-334, KILL-SINEW-ROTOR, GATE-GAUNT-08):
#   1. hand_values: verifies epic plan docs/epics/rotor-port.md, PILOT-SINEW-03 pre-registration order,
#      frozen protocol BLAKE3 digest, AMD-0027 gate reads binding, committed receipt digest, Python unit
#      tests, and logs hand hover values (Omega, v_i, P_i, P_shaft, Q_aero).
#   2. axial_flow_run: runs the 10 s stepped hover-and-climb model twice (D0 byte-equal check), logs
#      settled thrust (<= 1e-6), settled induced and shaft power (<= 1e-5), and accumulated ledger
#      residual (<= 1e-6 of shaft energy) with Convention 15 `--observe` (Round-4 Note #1).
#   3. hover_only_control: verifies planted `hover-only-inflow` control fails ledger (~ -3.924 J).
#   4. no_air_port_control: verifies planted `no-air-port` control fails ledger (~ +2236.11 J).
#   5. register_row: runs `cargo test -p frob-conformance --test pilot_register -- sinew_rotor` and
#      `ka_334_tolerances_set` (deferred with exit 77 under `--measure-only`).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

MEASURE_ONLY="0"
PASS_ARGS=()
for arg in "$@"; do
  if [ "$arg" = "--measure-only" ]; then
    MEASURE_ONLY="1"
  else
    PASS_ARGS=(${PASS_ARGS[@]+"${PASS_ARGS[@]}"} "$arg")
  fi
done

cd "${E2E_REPO_ROOT}" || exit 2
e2e_init "pilot_sinew_rotor_hover" "N15b-22" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_sinew_rotor_hover.sh (bead=N15b-22 gates=KILL-SINEW-ROTOR,GATE-GAUNT-08 plants=no-air-port,hover-only-inflow)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "KILL-SINEW-ROTOR"
e2e_gate "GATE-GAUNT-08"

PILOT_PY="${E2E_REPO_ROOT}/tools/pilots/sinew_rotor_hover.py"
PILOT_TEST_PY="${E2E_REPO_ROOT}/tools/pilots/test_sinew_rotor_hover.py"
PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/sinew-rotor-hover.md"
EPIC_PLAN="${E2E_REPO_ROOT}/docs/epics/rotor-port.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
GATES_TOML="${E2E_REPO_ROOT}/registries/gates.toml"
SCRATCH="${E2E_WORK_DIR}/scratch_sinew_rotor_hover"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Early-exit `--verify-plants` arms
# ---------------------------------------------------------------------------
for plant in hover-only-inflow no-air-port; do
  if e2e_plant "${plant}"; then
    e2e_step "plant_${plant//-/_}" "Run planted negative control ${plant}; invariant check must reject it"
    e2e_cmd --name "plant_${plant}" -- python3 -I -B "${PILOT_PY}" --plant "${plant}"
    e2e_assert_eq "${plant}:invariant_held" "${E2E_LAST_EXIT}" "0" --gate "KILL-SINEW-ROTOR"
    exit 0
  fi
done

if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  _e2e_harness_error "unknown plant ${E2E_PLANT_FAILURE}"
fi

# ---------------------------------------------------------------------------
# Step 1: hand_values (registration order, frozen BLAKE3, AMD-0027, hand values)
# ---------------------------------------------------------------------------
e2e_step "hand_values" "Verify BD-419 plan, PILOT-SINEW-03 pre-registration, frozen BLAKE3, AMD-0027, and hand hover values"
e2e_assert_file "epic_plan_exists" "${EPIC_PLAN}" --gate "GATE-GAUNT-08"
e2e_assert_file "protocol_file_exists" "${PROTO_PATH}" --gate "GATE-GAUNT-08"
e2e_assert_file "pilots_toml_exists" "${PILOTS_TOML}" --gate "GATE-GAUNT-08"
e2e_assert_file "pilot_script_exists" "${PILOT_PY}" --gate "GATE-GAUNT-08"

CHECK_REG_PY="${SCRATCH}/check_reg.py"
cat >"${CHECK_REG_PY}" <<'PY'
import re
import subprocess
import sys
import tomllib
from pathlib import Path

repo = Path(sys.argv[1])
proto = repo / "docs/pilots/sinew-rotor-hover.md"
with (repo / "crates/frob-conformance/registry/pilots.toml").open("rb") as fh:
    reg = tomllib.load(fh)

actual_b3 = "blake3:" + subprocess.check_output(
    ["b3sum", "--no-names", str(proto)], text=True, timeout=30
).strip()
matches = [p for p in reg.get("pilot", []) if p.get("id") == "PILOT-SINEW-03"]
assert len(matches) == 1, f"expected 1 PILOT-SINEW-03 entry, found {len(matches)}"
entry = matches[0]
ptbl = entry.get("protocol", {})
assert ptbl.get("blake3") == actual_b3, f"protocol blake3 mismatch: {ptbl.get('blake3')} vs {actual_b3}"
frozen = str(ptbl.get("frozen", ""))
reg_seq = str(ptbl.get("ledger_seq", ""))
assert frozen and reg_seq == "0001", f"invalid registration frozen={frozen!r} ledger_seq={reg_seq!r}"
assert entry.get("tier") == "M" and entry.get("work_package") == "BD-419"
assert entry.get("fallback", {}).get("kill_gate") == "KILL-SINEW-ROTOR"

results = entry.get("result", [])
assert results, "PILOT-SINEW-03 must carry at least one [[pilot.result]]"
prev_seq = int(reg_seq)
latest_rec = ""
for idx, res in enumerate(results):
    assert res.get("protocol_blake3") == actual_b3, f"result[{idx}] protocol_blake3 mismatch"
    assert str(res.get("date", "")) >= frozen, f"result[{idx}] predates frozen date"
    r_seq = int(str(res.get("ledger_seq", "")))
    assert r_seq > prev_seq, f"result[{idx}] ledger_seq {r_seq} <= {prev_seq}"
    m = re.fullmatch(r"blake3:([0-9a-f]{64})", str(res.get("receipt", "")))
    assert m, f"result[{idx}] malformed receipt digest"
    rec_hex = m.group(1)
    rec_file = repo / "receipts/pilots" / f"{rec_hex}.json"
    assert rec_file.is_file(), f"missing receipt file {rec_file}"
    actual_rec = subprocess.check_output(
        ["b3sum", "--no-names", str(rec_file)], text=True, timeout=30
    ).strip()
    assert actual_rec == rec_hex, f"receipt hash mismatch on disk for {rec_file}"
    prev_seq = r_seq
    latest_rec = rec_hex

gates_text = (repo / "registries/gates.toml").read_text(encoding="utf-8")
assert 'id = "AMD-0027"' in gates_text and 'gate = "KILL-SINEW-ROTOR"' in gates_text and "PILOT-SINEW-03" in gates_text, (
    "registries/gates.toml must carry AMD-0027 binding KILL-SINEW-ROTOR reads to PILOT-SINEW-03"
)

print(f"STATUS=OK RECEIPT={latest_rec} PROTO={actual_b3}")
PY

e2e_cmd --name "check_registration" -- python3 -I -B "${CHECK_REG_PY}" "${E2E_REPO_ROOT}"
e2e_assert_eq "check_registration_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
REG_RECEIPT="$(sed -n 's/.*RECEIPT=\([^ ]*\).*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"

e2e_cmd --name "sinew_rotor_py_unit" -- python3 -I -B "${PILOT_TEST_PY}" -v
e2e_assert_eq "sinew_rotor_py_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 2: axial_flow_run (10 s hover-and-climb stepped model + D0 repeatability)
# ---------------------------------------------------------------------------
e2e_step "axial_flow_run" "Run 10 s stepped axial-flow hover-and-climb model twice (D0) and log Convention-15 falsifier metrics"
REPORT_JSON="${SCRATCH}/sinew_rotor_report.json"
REPORT_JSON_2="${SCRATCH}/sinew_rotor_report_2.json"
e2e_cmd --name "sinew_rotor_measure_1" -- python3 -I -B "${PILOT_PY}" --out "${REPORT_JSON}"
e2e_assert_eq "sinew_rotor_measure_1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
e2e_cmd --name "sinew_rotor_measure_2" -- python3 -I -B "${PILOT_PY}" --out "${REPORT_JSON_2}"
e2e_assert_eq "sinew_rotor_measure_2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

LIVE_RECEIPT_1="$(b3sum --no-names "${REPORT_JSON}")"
LIVE_RECEIPT_2="$(b3sum --no-names "${REPORT_JSON_2}")"
e2e_assert_eq "d0_byte_equal_repeatability" "${LIVE_RECEIPT_1}" "${LIVE_RECEIPT_2}" --gate "GATE-GAUNT-08"
e2e_assert_eq "receipt_matches_committed" "${LIVE_RECEIPT_1}" "${REG_RECEIPT}" --gate "GATE-GAUNT-08"

EXTRACT_PY="${SCRATCH}/extract_metrics.py"
METRICS_TSV="${SCRATCH}/metrics.tsv"
cat >"${EXTRACT_PY}" <<'PY'
import json
import sys

with open(sys.argv[1], "r", encoding="utf-8") as fh:
    r = json.load(fh)

h = r["hand_values"]
a = r["axial_flow_run"]
c1 = r["hover_only_control_run"]
c2 = r["no_air_port_control_run"]
s = r["summary"]

lines = [
    "\t".join(
        [
            "HAND",
            f"{h['omega_rad_s']:.6f}",
            f"{h['v_i_m_s']:.6f}",
            f"{h['P_i_per_rotor_w']:.6f}",
            f"{h['P_shaft_per_rotor_w']:.6f}",
            f"{h['Q_aero_per_rotor_nm']:.8f}",
        ]
    ),
    "\t".join(
        [
            "AXIAL",
            str(s["verdict"]),
            f"{a['max_settled_thrust_rel_err']:.6e}",
            f"{a['max_settled_P_i_rel_err']:.6e}",
            f"{a['max_settled_P_shaft_rel_err']:.6e}",
            f"{a['accum_residual_j']:.6e}",
            f"{a['accum_residual_rel']:.6e}",
            f"{a['total_shaft_energy_j']:.6f}",
            "true" if s["both_negative_controls_caught"] else "false",
        ]
    ),
    "\t".join(
        [
            "CONTROLS",
            f"{c1['accum_residual_j']:.6f}",
            f"{c1['accum_residual_rel']:.6e}",
            f"{c2['accum_residual_j']:.6f}",
            f"{c2['accum_residual_rel']:.6e}",
        ]
    ),
]

with open(sys.argv[2], "w", encoding="utf-8") as out:
    out.write("\n".join(lines) + "\n")
PY

e2e_cmd --name "extract_metrics" -- python3 -I -B "${EXTRACT_PY}" "${REPORT_JSON}" "${METRICS_TSV}"
e2e_assert_eq "extract_metrics_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

VERDICT=""
AX_THRUST=""
AX_PI=""
AX_PSHAFT=""
AX_RES_J=""
AX_RES_REL=""
CTRLS_OK="false"
C1_RES_J=""
C1_RES_REL=""
C2_RES_J=""
C2_RES_REL=""

while IFS=$'\t' read -r kind f1 f2 f3 f4 f5 f6 f7 f8; do
  case "$kind" in
    HAND)
      e2e_metric "hand_omega_rad_s" "$f1" "rad/s"
      e2e_metric "hand_v_i_m_s" "$f2" "m/s"
      e2e_metric "hand_P_i_per_rotor_w" "$f3" "W"
      e2e_metric "hand_P_shaft_per_rotor_w" "$f4" "W"
      e2e_metric "hand_Q_aero_per_rotor_nm" "$f5" "N*m"
      ;;
    AXIAL)
      VERDICT="$f1"
      AX_THRUST="$f2"
      AX_PI="$f3"
      AX_PSHAFT="$f4"
      AX_RES_J="$f5"
      AX_RES_REL="$f6"
      CTRLS_OK="$f8"
      e2e_metric "axial_settled_thrust_rel_err" "$f2" "fraction" "<=" "1e-6" --observe --gate "KILL-SINEW-ROTOR"
      e2e_metric "axial_settled_P_i_rel_err" "$f3" "fraction" "<=" "1e-5" --observe --gate "KILL-SINEW-ROTOR"
      e2e_metric "axial_settled_P_shaft_rel_err" "$f4" "fraction" "<=" "1e-5" --observe --gate "KILL-SINEW-ROTOR"
      e2e_metric "axial_accum_residual_j" "$f5" "J"
      e2e_metric "axial_accum_residual_rel" "$f6" "fraction" "<=" "1e-6" --observe --gate "KILL-SINEW-ROTOR"
      e2e_metric "axial_total_shaft_energy_j" "$f7" "J"
      ;;
    CONTROLS)
      C1_RES_J="$f1"
      C1_RES_REL="$f2"
      C2_RES_J="$f3"
      C2_RES_REL="$f4"
      ;;
  esac
done < "${METRICS_TSV}"

e2e_assert_eq "both_negative_controls_caught" "${CTRLS_OK}" "true" --gate "KILL-SINEW-ROTOR"
case "${VERDICT}" in
  falsifier-rejected|falsifier-holds)
    e2e_assert_eq "verdict_recorded" "valid" "valid" --gate "GATE-GAUNT-08"
    ;;
  *)
    e2e_assert_eq "verdict_recorded" "${VERDICT}" "falsifier-rejected|falsifier-holds" --gate "GATE-GAUNT-08"
    ;;
esac

printf 'PILOT-SINEW-03 verdict=%s thrust_err=%s P_i_err=%s P_shaft_err=%s accum_res_j=%s accum_res_rel=%s receipt=%s\n' \
  "${VERDICT}" "${AX_THRUST}" "${AX_PI}" "${AX_PSHAFT}" "${AX_RES_J}" "${AX_RES_REL}" "${LIVE_RECEIPT_1}"

# ---------------------------------------------------------------------------
# Step 3: hover_only_control
# ---------------------------------------------------------------------------
e2e_step "hover_only_control" "Verify planted hover-only-inflow control fails ledger during climb (~ -3.924 J)"
e2e_metric "hover_only_accum_residual_j" "${C1_RES_J}" "J"
e2e_metric "hover_only_accum_residual_rel" "${C1_RES_REL}" "fraction" ">" "1e-6" --gate "KILL-SINEW-ROTOR"
e2e_expect_caught "control_hover_only_inflow" --gate "KILL-SINEW-ROTOR" --ka "KA-334" -- \
  python3 -I -B "${PILOT_PY}" --plant "hover-only-inflow"
c1_ok="false"
if grep -Fq "PLANT CAUGHT hover-only-inflow:" "${E2E_LAST_STDERR}"; then
  c1_ok="true"
fi
e2e_assert_eq "control_hover_only_inflow_stderr" "${c1_ok}" "true" --gate "KILL-SINEW-ROTOR"

# ---------------------------------------------------------------------------
# Step 4: no_air_port_control
# ---------------------------------------------------------------------------
e2e_step "no_air_port_control" "Verify planted no-air-port control fails ledger (~ +2236.11 J exported air deficit)"
e2e_metric "no_air_port_accum_residual_j" "${C2_RES_J}" "J"
e2e_metric "no_air_port_accum_residual_rel" "${C2_RES_REL}" "fraction" ">" "1e-6" --gate "KILL-SINEW-ROTOR"
e2e_expect_caught "control_no_air_port" --gate "GATE-GAUNT-08" --ka "KA-334" -- \
  python3 -I -B "${PILOT_PY}" --plant "no-air-port"
c2_ok="false"
if grep -Fq "PLANT CAUGHT no-air-port:" "${E2E_LAST_STDERR}"; then
  c2_ok="true"
fi
e2e_assert_eq "control_no_air_port_stderr" "${c2_ok}" "true" --gate "KILL-SINEW-ROTOR"

if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native frob-conformance pilot_register tests deferred (--measure-only)"
  exit 77
fi

# ---------------------------------------------------------------------------
# Step 5: register_row (pilot_register tests)
# ---------------------------------------------------------------------------
TARGET_DIR="$(frob_target_dir "pilot-sinew-rotor-hover-${E2E_RUN_ID}")"
mkdir -p "${TARGET_DIR}"

e2e_step "register_row" "Verify PILOT-SINEW-03 row, freeze order, hand values, and KA-334 in frob-conformance"
e2e_cmd --name "conformance_pilot_register" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 2 -p frob-conformance --test pilot_register -- sinew_rotor
e2e_assert_eq "conformance_pilot_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_cmd --name "conformance_ka_334" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 2 -p frob-conformance --test pilot_register -- ka_334_tolerances_set --exact
e2e_assert_eq "conformance_ka_334_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
