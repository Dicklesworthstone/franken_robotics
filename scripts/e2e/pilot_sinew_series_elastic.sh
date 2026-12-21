#!/usr/bin/env bash
# e2e: bead=N15b-19 milestone=M6 labels=sinew,pilot,frontier gates=GATE-GAUNT-08 seed=0 timeout_s=600 needs=cpu plants=explicit-euler,unreflected-rotor
#
# End-to-end verification of PILOT-SINEW-01 (bead N15b-19, KA-335, KILL-SINEW-SEA, GATE-GAUNT-08):
#   1. Verifies PILOT-SINEW-01 pre-registration order, frozen protocol BLAKE3 digest,
#      committed receipt digest, and KILL-SINEW-SEA reads binding (AMD-0026).
#   2. Runs unit tests for tools/pilots/sinew_series_elastic.py.
#   3. Executes the 200-period two-mass resonance stepping pilot at h = 2 ms and h = 1/480 s
#      (plus h/2 and 2*h) across cases A..E and remedies (plain midpoint, sub-stepping x2/x4,
#      exact exponential), logs per-case/per-step falsifier metrics with `--observe`
#      (Convention 15 / Round-4 Note #2: pilot verdict is data, so the script exits 0 once
#      measurements, conservation invariants, negative controls, and registry checks pass),
#      and asserts energy/momentum conservation (< 1e-12) and method agreement (< 1e-4).
#   4. Runs both planted negative controls (`explicit-euler`, `unreflected-rotor`) and verifies
#      each is caught; under `--verify-plants` (`E2E_PLANT_FAILURE=<plant>`), emits a failing
#      plant-named assertion so `run-all.sh --verify-plants` records the plant as caught.
#   5. Runs Round-4 Lead Ruling Note #1 check (`frob-actuate` descriptive `series_stiffness`
#      emitting `compliance not modelled` when N15b-18 is absent) and `frob-conformance`
#      `pilot_register -- sinew_series_elastic` (deferred with exit 77 under `--measure-only`).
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
e2e_init "pilot_sinew_series_elastic" "N15b-19" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_sinew_series_elastic.sh (bead=N15b-19 gate=GATE-GAUNT-08 plants=explicit-euler,unreflected-rotor)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "GATE-GAUNT-08"

PILOT_PY="${E2E_REPO_ROOT}/tools/pilots/sinew_series_elastic.py"
PILOT_TEST_PY="${E2E_REPO_ROOT}/tools/pilots/test_sinew_series_elastic.py"
PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/sinew-series-elastic.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
GATES_TOML="${E2E_REPO_ROOT}/registries/gates.toml"
SCRATCH="${E2E_WORK_DIR}/scratch_sinew_sea"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Early-exit `--verify-plants` arms (run before Step 1 so every plant emits a
# clean plant-named failure when `E2E_PLANT_FAILURE` is set).
# ---------------------------------------------------------------------------
if e2e_plant "explicit-euler"; then
  e2e_step "plant_explicit_euler" "Run planted explicit-Euler negative control; conservation check must reject it"
  e2e_cmd --name "plant_explicit-euler" -- python3 -I -B "${PILOT_PY}" --plant explicit-euler
  e2e_assert_eq "explicit-euler:conserved" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  exit 0
fi

if e2e_plant "unreflected-rotor"; then
  e2e_step "plant_unreflected_rotor" "Run planted unreflected-rotor negative control; Case D frequency check must reject it"
  e2e_cmd --name "plant_unreflected-rotor" -- python3 -I -B "${PILOT_PY}" --plant unreflected-rotor
  e2e_assert_eq "unreflected-rotor:frequency_match" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  exit 0
fi

if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  _e2e_harness_error "unknown plant ${E2E_PLANT_FAILURE}"
fi

# ---------------------------------------------------------------------------
# Step 1: Verify PILOT-SINEW-01 registration order, protocol BLAKE3 & AMD-0026
# ---------------------------------------------------------------------------
e2e_step "registration_order" "Verify PILOT-SINEW-01 pre-registration, frozen protocol BLAKE3, committed receipt, and AMD-0026"
e2e_assert_file "protocol_file_exists" "${PROTO_PATH}" --gate "GATE-GAUNT-08"
e2e_assert_file "pilots_toml_exists" "${PILOTS_TOML}" --gate "GATE-GAUNT-08"
e2e_assert_file "gates_toml_exists" "${GATES_TOML}" --gate "GATE-GAUNT-08"
e2e_assert_file "pilot_script_exists" "${PILOT_PY}" --gate "GATE-GAUNT-08"

CHECK_REG_PY="${SCRATCH}/check_reg.py"
cat >"${CHECK_REG_PY}" <<'PY'
import re
import subprocess
import sys
import tomllib
from pathlib import Path

repo = Path(sys.argv[1])
proto = repo / "docs/pilots/sinew-series-elastic.md"
with (repo / "crates/frob-conformance/registry/pilots.toml").open("rb") as fh:
    reg = tomllib.load(fh)

actual_b3 = "blake3:" + subprocess.check_output(
    ["b3sum", "--no-names", str(proto)], text=True, timeout=30
).strip()
matches = [p for p in reg.get("pilot", []) if p.get("id") == "PILOT-SINEW-01"]
assert len(matches) == 1, f"expected 1 PILOT-SINEW-01 entry, found {len(matches)}"
entry = matches[0]
ptbl = entry.get("protocol", {})
assert ptbl.get("blake3") == actual_b3, f"protocol blake3 mismatch: {ptbl.get('blake3')} vs {actual_b3}"
frozen = str(ptbl.get("frozen", ""))
reg_seq = str(ptbl.get("ledger_seq", ""))
assert frozen and reg_seq == "0001", f"invalid registration frozen={frozen!r} ledger_seq={reg_seq!r}"
assert entry.get("gated_beads") == ["N15b-18"], f"unexpected gated_beads: {entry.get('gated_beads')}"
assert entry.get("fallback", {}).get("kill_gate") == "KILL-SINEW-SEA"

results = entry.get("result", [])
assert results, "PILOT-SINEW-01 must carry at least one [[pilot.result]]"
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
assert 'id = "AMD-0026"' in gates_text and 'gate = "KILL-SINEW-SEA"' in gates_text and "PILOT-SINEW-01" in gates_text

print(f"STATUS=OK RECEIPT={latest_rec} PROTO={actual_b3}")
PY

e2e_cmd --name "check_registration" -- python3 -I -B "${CHECK_REG_PY}" "${E2E_REPO_ROOT}"
e2e_assert_eq "check_registration_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
REG_RECEIPT="$(sed -n 's/.*RECEIPT=\([^ ]*\).*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"

# ---------------------------------------------------------------------------
# Step 2: Run Python unit tests for tools/pilots/sinew_series_elastic.py
# ---------------------------------------------------------------------------
e2e_step "python_unit" "Run pure-Python unit tests for tools/pilots/sinew_series_elastic.py"
e2e_cmd --name "sinew_sea_py_unit" -- python3 -I -B "${PILOT_TEST_PY}" -v
e2e_assert_eq "sinew_sea_py_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 3: Run 200-period two-mass resonance pilot and log structured metrics
# ---------------------------------------------------------------------------
e2e_step "measure" "Run 200-period two-mass resonance stepping across cases A..E, steps, and remedies"
REPORT_JSON="${SCRATCH}/sinew_sea_report.json"
e2e_cmd --name "sinew_sea_measure" -- python3 -I -B "${PILOT_PY}" --out "${REPORT_JSON}"
e2e_assert_eq "sinew_sea_measure_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
e2e_assert_file "sinew_sea_report_exists" "${REPORT_JSON}" --gate "GATE-GAUNT-08"

LIVE_RECEIPT="$(b3sum --no-names "${REPORT_JSON}")"
e2e_assert_eq "receipt_matches_committed" "${LIVE_RECEIPT}" "${REG_RECEIPT}" --gate "GATE-GAUNT-08"

EXTRACT_PY="${SCRATCH}/extract_metrics.py"
METRICS_TSV="${SCRATCH}/metrics.tsv"
cat >"${EXTRACT_PY}" <<'PY'
import json
import sys

with open(sys.argv[1], "r", encoding="utf-8") as fh:
    r = json.load(fh)

summary = r["summary"]
energy_ok = float(summary["max_energy_drift_rel"]) < 1e-12
momentum_ok = float(summary["max_momentum_drift_abs"]) < 1e-12
agree_ok = float(summary["max_method_agree_rel"]) < 1e-4

lines = [
    "\t".join(
        [
            "SUMMARY",
            str(summary["verdict"]),
            str(summary["remedy_chosen"]),
            f"{summary['max_energy_drift_rel']:.6e}",
            f"{summary['max_momentum_drift_abs']:.6e}",
            f"{summary['max_method_agree_rel']:.6e}",
            "true" if (energy_ok and momentum_ok) else "false",
            "true" if agree_ok else "false",
            "true" if summary["both_negative_controls_caught"] else "false",
        ]
    )
]

for row in r["midpoint_runs"]:
    cid = row["case"].lower()
    step = f"{row['base_step']}_{row['step_scale']}"
    lines.append(
        "\t".join(
            [
                "RUN",
                f"midpoint_{cid}_{step}",
                f"{row['h_ms']:.6f}",
                f"{row['omega_exact']:.6f}",
                f"{row['omega_stepped']:.6f}",
                f"{row['ratio']:.6f}",
                f"{row['rel_error']:.6f}",
                f"{row['energy_drift_rel']:.6e}",
                f"{row['method_agree_rel']:.6e}",
            ]
        )
    )

for row in r["remedy_runs"]:
    cid = row["case"].lower()
    step = row["base_step"]
    rem = row["remedy"]
    lines.append(
        "\t".join(
            [
                "REMEDY",
                f"{rem}_{cid}_{step}",
                f"{row['h_ms']:.6f}",
                f"{row['omega_exact']:.6f}",
                f"{row['omega_stepped']:.6f}",
                f"{row['ratio']:.6f}",
                f"{row['rel_error']:.6f}",
                f"{row['energy_drift_rel']:.6e}",
                f"{row['method_agree_rel']:.6e}",
            ]
        )
    )

with open(sys.argv[2], "w", encoding="utf-8") as out:
    out.write("\n".join(lines) + "\n")
PY

e2e_cmd --name "extract_metrics" -- python3 -I -B "${EXTRACT_PY}" "${REPORT_JSON}" "${METRICS_TSV}"
e2e_assert_eq "extract_metrics_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

VERDICT=""
REMEDY=""
MAX_EDRIFT=""
MAX_MDRIFT=""
MAX_AGREE=""
ENERGY_OK="false"
AGREE_OK="false"
CTRLS_OK="false"

while IFS=$'\t' read -r kind f1 f2 f3 f4 f5 f6 f7 f8; do
  case "$kind" in
    SUMMARY)
      VERDICT="$f1"
      REMEDY="$f2"
      MAX_EDRIFT="$f3"
      MAX_MDRIFT="$f4"
      MAX_AGREE="$f5"
      ENERGY_OK="$f6"
      AGREE_OK="$f7"
      CTRLS_OK="$f8"
      ;;
    RUN)
      # Convention 15 / Round-4 Note #2: log falsifier values with `--observe` (data, never fail exit).
      e2e_metric "${f1}_h_ms" "$f2" "ms" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_omega_hand" "$f3" "rad/s" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_omega_stepped" "$f4" "rad/s" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_ratio" "$f5" "ratio" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_rel_error" "$f6" "fraction" "<=" "0.01" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_energy_drift_rel" "$f7" "fraction" "<" "1e-12" --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_method_agreement_rel" "$f8" "fraction" "<" "1e-4" --gate "GATE-GAUNT-08"
      ;;
    REMEDY)
      e2e_metric "${f1}_omega_stepped" "$f4" "rad/s" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_ratio" "$f5" "ratio" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_rel_error" "$f6" "fraction" "<=" "0.01" --observe --gate "GATE-GAUNT-08"
      e2e_metric "${f1}_energy_drift_rel" "$f7" "fraction" "<" "1e-12" --gate "GATE-GAUNT-08"
      ;;
  esac
done < "${METRICS_TSV}"

e2e_metric "max_energy_drift_rel" "${MAX_EDRIFT}" "fraction" "<" "1e-12" --gate "GATE-GAUNT-08"
e2e_metric "max_momentum_drift_abs" "${MAX_MDRIFT}" "kg*m2/s" "<" "1e-12" --gate "GATE-GAUNT-08"
e2e_metric "max_method_agreement_rel" "${MAX_AGREE}" "fraction" "<" "1e-4" --gate "GATE-GAUNT-08"
e2e_assert_eq "all_energy_drift_under_1e12" "${ENERGY_OK}" "true" --gate "GATE-GAUNT-08"
e2e_assert_eq "all_method_agreement_under_1e4" "${AGREE_OK}" "true" --gate "GATE-GAUNT-08"
e2e_assert_eq "all_negative_controls_caught" "${CTRLS_OK}" "true" --gate "GATE-GAUNT-08"

case "${VERDICT}" in
  falsifier-rejected|falsifier-holds)
    e2e_assert_eq "verdict_recorded" "valid" "valid" --gate "GATE-GAUNT-08"
    ;;
  *)
    e2e_assert_eq "verdict_recorded" "${VERDICT}" "falsifier-rejected|falsifier-holds" --gate "GATE-GAUNT-08"
    ;;
esac

printf 'PILOT-SINEW-01 verdict=%s remedy=%s max_energy_drift=%s max_method_agree=%s receipt=%s\n' \
  "${VERDICT}" "${REMEDY}" "${MAX_EDRIFT}" "${MAX_AGREE}" "${LIVE_RECEIPT}"

# ---------------------------------------------------------------------------
# Step 4: Verify both planted negative controls are caught on the positive path
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify explicit-euler and unreflected-rotor negative controls are caught"
for plant in explicit-euler unreflected-rotor; do
  e2e_expect_caught "control_${plant}" --gate "GATE-GAUNT-08" -- \
    python3 -I -B "${PILOT_PY}" --plant "${plant}"
  caught="false"
  if grep -Fq "PLANT CAUGHT ${plant}:" "${E2E_LAST_STDERR}"; then
    caught="true"
  fi
  e2e_assert_eq "control_${plant}_stderr" "${caught}" "true" --gate "GATE-GAUNT-08"
done

if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native frob-actuate compliance-flag and frob-conformance pilot_register tests deferred (--measure-only)"
  exit 77
fi

# ---------------------------------------------------------------------------
# Step 5: Round-4 Note #1 compliance-not-modelled flag & pilot_register tests
# ---------------------------------------------------------------------------
TARGET_DIR="$(frob_target_dir "pilot-sinew-sea-${E2E_RUN_ID}")"
mkdir -p "${TARGET_DIR}"

e2e_step "compliance_flag" "Verify descriptive series_stiffness emits compliance not modelled when N15b-18 is absent (Round-4 Note #1)"
e2e_cmd --name "actuate_compliance_flag" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 2 -p frob-actuate --test thermal_envelope -- \
  compliance_card_without_element_emits_compliance_not_modelled_flag --exact
e2e_assert_eq "actuate_compliance_flag_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_step "pilot_register" "Verify PILOT-SINEW-01 row, freeze order, hand values, and KA-335 in frob-conformance"
e2e_cmd --name "conformance_pilot_register" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 2 -p frob-conformance --test pilot_register -- sinew_series_elastic
e2e_assert_eq "conformance_pilot_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
