#!/usr/bin/env bash
# e2e: bead=N15b-21 milestone=M6 labels=sinew,pilot,moonshot gates=GATE-GAUNT-08 seed=0 timeout_s=600 needs=cpu plants=explicit-pressure,reverse-sign,supply-pressure-loss,laminar-orifice
#
# End-to-end verification of PILOT-SINEW-02 (bead N15b-21, epic N15b-20, KA-336, GATE-GAUNT-08):
#   1. Verifies PILOT-SINEW-02 pre-registration order, frozen protocol BLAKE3 digest,
#      committed receipt digest, and D0 byte-identical repeatability.
#   2. Runs unit tests for tools/pilots/sinew_hydraulic.py.
#   3. Steps Set 1 at h = 2 ms and h = 0.2 ms, Set 2 nominal and double load at h = 0.1 ms,
#      logs structured metrics for settled speed (0.5%), energies, per-step residual (1e-9),
#      accumulated residual (1e-6), and continuity (1e-9), using Convention 15 `--observe`
#      for falsifier metrics so the pilot's verdict is data.
#   4. Runs all four planted negative controls (`explicit-pressure`, `reverse-sign`,
#      `supply-pressure-loss`, `laminar-orifice`) via `e2e_expect_caught`; under
#      `--verify-plants` (`E2E_PLANT_FAILURE=<plant>`), emits a failing plant-named assertion.
#   5. Runs `cargo test -p frob-conformance --test pilot_register -- sinew_hydraulic` and
#      `ka_336_expression_and_tolerance_set` (deferred with exit 77 under `--measure-only`).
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
e2e_init "pilot_sinew_hydraulic" "N15b-21" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_sinew_hydraulic.sh (bead=N15b-21 gate=GATE-GAUNT-08 plants=explicit-pressure,reverse-sign,supply-pressure-loss,laminar-orifice)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "GATE-GAUNT-08"

PILOT_PY="${E2E_REPO_ROOT}/tools/pilots/sinew_hydraulic.py"
PILOT_TEST_PY="${E2E_REPO_ROOT}/tools/pilots/test_sinew_hydraulic.py"
PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/sinew-hydraulic.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
SCRATCH="${E2E_WORK_DIR}/scratch_sinew_hydraulic"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Early-exit `--verify-plants` arms
# ---------------------------------------------------------------------------
for plant in explicit-pressure reverse-sign supply-pressure-loss laminar-orifice; do
  if e2e_plant "${plant}"; then
    e2e_step "plant_${plant//-/_}" "Run planted negative control ${plant}; invariant check must reject it"
    e2e_cmd --name "plant_${plant}" -- python3 -I -B "${PILOT_PY}" --plant "${plant}"
    e2e_assert_eq "${plant}:invariant_held" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
    exit 0
  fi
done

if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  _e2e_harness_error "unknown plant ${E2E_PLANT_FAILURE}"
fi

# ---------------------------------------------------------------------------
# Step 1: hand_values & registration order check
# ---------------------------------------------------------------------------
e2e_step "hand_values" "Verify PILOT-SINEW-02 pre-registration, frozen protocol BLAKE3, committed receipt, and Python unit tests"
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
proto = repo / "docs/pilots/sinew-hydraulic.md"
with (repo / "crates/frob-conformance/registry/pilots.toml").open("rb") as fh:
    reg = tomllib.load(fh)

actual_b3 = "blake3:" + subprocess.check_output(
    ["b3sum", "--no-names", str(proto)], text=True, timeout=30
).strip()
matches = [p for p in reg.get("pilot", []) if p.get("id") == "PILOT-SINEW-02"]
assert len(matches) == 1, f"expected 1 PILOT-SINEW-02 entry, found {len(matches)}"
entry = matches[0]
ptbl = entry.get("protocol", {})
assert ptbl.get("blake3") == actual_b3, f"protocol blake3 mismatch: {ptbl.get('blake3')} vs {actual_b3}"
frozen = str(ptbl.get("frozen", ""))
reg_seq = str(ptbl.get("ledger_seq", ""))
assert frozen and reg_seq == "0001", f"invalid registration frozen={frozen!r} ledger_seq={reg_seq!r}"
assert entry.get("tier") == "M" and entry.get("work_package") == "N15b-20"
assert entry.get("fallback", {}).get("kill_gate") == "to-register"

results = entry.get("result", [])
assert results, "PILOT-SINEW-02 must carry at least one [[pilot.result]]"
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

print(f"STATUS=OK RECEIPT={latest_rec} PROTO={actual_b3}")
PY

e2e_cmd --name "check_registration" -- python3 -I -B "${CHECK_REG_PY}" "${E2E_REPO_ROOT}"
e2e_assert_eq "check_registration_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
REG_RECEIPT="$(sed -n 's/.*RECEIPT=\([^ ]*\).*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"

e2e_cmd --name "sinew_hydraulic_py_unit" -- python3 -I -B "${PILOT_TEST_PY}" -v
e2e_assert_eq "sinew_hydraulic_py_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 2: Run full pilot (set1_h2ms, set1_h0p2ms, set2_h0p1ms, double_load) + D0 check
# ---------------------------------------------------------------------------
REPORT_JSON="${SCRATCH}/sinew_hydraulic_report.json"
REPORT_JSON_2="${SCRATCH}/sinew_hydraulic_report_2.json"
e2e_cmd --name "sinew_hydraulic_measure_1" -- python3 -I -B "${PILOT_PY}" --out "${REPORT_JSON}"
e2e_assert_eq "sinew_hydraulic_measure_1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
e2e_cmd --name "sinew_hydraulic_measure_2" -- python3 -I -B "${PILOT_PY}" --out "${REPORT_JSON_2}"
e2e_assert_eq "sinew_hydraulic_measure_2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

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

s = r["summary"]
lines = [
    "\t".join(
        [
            "SUMMARY",
            str(s["verdict"]),
            f"{s['max_rel_step_residual_settled']:.6e}",
            f"{s['max_accum_rel_residual']:.6e}",
            f"{s['max_speed_rel_err']:.6e}",
            "true" if s["all_balance_close"] else "false",
            "true" if s["all_speeds_within_0p5pct"] else "false",
            "true" if s["all_negative_controls_caught"] else "false",
        ]
    )
]

for key, step_name in (
    ("set1_h2ms", "set1_h2ms"),
    ("set1_h0p2ms", "set1_h0p2ms"),
    ("set2_h0p1ms", "set2_h0p1ms"),
    ("set2_double_load_h0p1ms", "double_load"),
):
    run = r["runs"][key]
    lines.append(
        "\t".join(
            [
                "RUN",
                step_name,
                f"{run['h_s']:.6f}",
                f"{run['final_v_m_s']:.9f}",
                f"{run['closed_form_v_m_s']:.9f}",
                f"{run['speed_rel_err']:.6e}",
                f"{run['total_E_in_j']:.6f}",
                f"{run['total_E_mech_j']:.6f}",
                f"{run['total_E_orifice_j']:.6f}",
                f"{run['max_rel_step_residual_settled']:.6e}",
                f"{run['accum_rel_residual']:.6e}",
                f"{run['continuity_rel_err']:.6e}",
            ]
        )
    )

with open(sys.argv[2], "w", encoding="utf-8") as out:
    out.write("\n".join(lines) + "\n")
PY

e2e_cmd --name "extract_metrics" -- python3 -I -B "${EXTRACT_PY}" "${REPORT_JSON}" "${METRICS_TSV}"
e2e_assert_eq "extract_metrics_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

VERDICT=""
MAX_STEP=""
MAX_ACCUM=""
MAX_SPEED=""
CTRLS_OK="false"

while IFS=$'\t' read -r kind f1 f2 f3 f4 f5 f6 f7 f8 f9 f10 f11; do
  case "$kind" in
    SUMMARY)
      VERDICT="$f1"
      MAX_STEP="$f2"
      MAX_ACCUM="$f3"
      MAX_SPEED="$f4"
      CTRLS_OK="$f7"
      ;;
    RUN)
      e2e_step "${f1}" "Log settled speed, energy accounts, continuity, and port balance for ${f1}"
      e2e_metric "${f1}_h_s" "$f2" "s"
      e2e_metric "${f1}_settled_v_m_s" "$f3" "m/s"
      e2e_metric "${f1}_closed_form_v_m_s" "$f4" "m/s"
      e2e_metric "${f1}_speed_rel_err" "$f5" "fraction" "<=" "0.005" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_E_in_j" "$f6" "J"
      e2e_metric "${f1}_E_mech_j" "$f7" "J"
      e2e_metric "${f1}_E_orifice_j" "$f8" "J"
      e2e_metric "${f1}_max_step_residual" "$f9" "fraction" "<=" "1e-9" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_accum_residual" "$f10" "fraction" "<=" "1e-6" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_continuity_rel_err" "$f11" "fraction" "<=" "1e-9" --observe --gate "GATE-GAUNT-08"
      ;;
  esac
done < "${METRICS_TSV}"

e2e_assert_eq "all_negative_controls_caught" "${CTRLS_OK}" "true" --gate "GATE-GAUNT-08"
case "${VERDICT}" in
  falsifier-rejected|falsifier-holds)
    e2e_assert_eq "verdict_recorded" "valid" "valid" --gate "GATE-GAUNT-08"
    ;;
  *)
    e2e_assert_eq "verdict_recorded" "${VERDICT}" "falsifier-rejected|falsifier-holds" --gate "GATE-GAUNT-08"
    ;;
esac

printf 'PILOT-SINEW-02 verdict=%s max_step_res=%s max_accum_res=%s max_speed_err=%s receipt=%s\n' \
  "${VERDICT}" "${MAX_STEP}" "${MAX_ACCUM}" "${MAX_SPEED}" "${LIVE_RECEIPT_1}"

# ---------------------------------------------------------------------------
# Step 3: Four planted negative controls (one step per control)
# ---------------------------------------------------------------------------
for plant in explicit-pressure reverse-sign supply-pressure-loss laminar-orifice; do
  e2e_step "control_${plant//-/_}" "Verify planted negative control ${plant} is caught"
  e2e_expect_caught "control_${plant}" --gate "GATE-GAUNT-08" -- \
    python3 -I -B "${PILOT_PY}" --plant "${plant}"
  caught="false"
  if grep -Fq "PLANT CAUGHT ${plant}:" "${E2E_LAST_STDERR}"; then
    caught="true"
  fi
  e2e_assert_eq "control_${plant}_stderr" "${caught}" "true" --gate "GATE-GAUNT-08"
done

if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native frob-conformance pilot_register tests deferred (--measure-only)"
  exit 77
fi

# ---------------------------------------------------------------------------
# Step 4: register_row (pilot_register tests)
# ---------------------------------------------------------------------------
TARGET_DIR="$(frob_target_dir "pilot-sinew-hydraulic-${E2E_RUN_ID}")"
mkdir -p "${TARGET_DIR}"

e2e_step "register_row" "Verify PILOT-SINEW-02 row, freeze order, hand values, and KA-336 in frob-conformance"
e2e_cmd --name "conformance_pilot_register" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 2 -p frob-conformance --test pilot_register -- sinew_hydraulic
e2e_assert_eq "conformance_pilot_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_cmd --name "conformance_ka_336" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 2 -p frob-conformance --test pilot_register -- ka_336_expression_and_tolerance_set --exact
e2e_assert_eq "conformance_ka_336_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
