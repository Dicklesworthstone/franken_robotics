#!/usr/bin/env bash
# e2e: bead=N19b-25 milestone=M3 labels=frob-scene,frontier,habitat,m3,pilot gates=KILL-FCLEAR seed=0 timeout_s=420 needs=cpu plants=omit-heading-term,omit-cell-error-e
#
# End-to-end verification of PILOT-C-33 (bead N19b-25, KILL-FCLEAR, C-33, KA-448, KA-449,
# KA-451, CX-193, CX-194):
#   1. Verifies PILOT-C-33 registration precedes results and frozen protocol BLAKE3 matches.
#   2. Runs unit tests in tools/pilots/clearance/ (13/13).
#   3. Runs clearance_pilot.py across all 11 cases at both resolutions (including registered
#      rect_jam_1.40m) plus the two-resolution single outer-complex gap-cell planted wall, logs
#      per-fixture false_witnesses, false_cuts, unresolved_share, band_m, compares deterministic
#      digest against the registered receipt (when recorded), emits structured metrics, and
#      verifies falsifier-rejected verdict (failing with plant-named assert under --verify-plants).
#   4. Runs both negative controls via e2e_expect_caught (omit-heading-term on the rotating
#      rectangle corner fixture; omit-cell-error-e on the doorway fixture) so KILL-FCLEAR
#      always carries caught controls on positive runs as well as planted runs.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_clearance" "N19b-25" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_clearance.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "KILL-FCLEAR"

PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/clearance-complexes.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
PILOT_PY="${E2E_REPO_ROOT}/tools/pilots/clearance/clearance_pilot.py"
SCRATCH="${E2E_WORK_DIR}/scratch_clearance"
mkdir -p "${SCRATCH}"

ACTIVE_PLANT=""
ACTIVE_VARIANT="none"
PLANT_TAG=""
if e2e_plant "omit-heading-term"; then
  ACTIVE_PLANT="omit-heading-term"
  ACTIVE_VARIANT="omit_heading_term"
  PLANT_TAG="omit-heading-term:"
elif e2e_plant "omit-cell-error-e"; then
  ACTIVE_PLANT="omit-cell-error-e"
  ACTIVE_VARIANT="omit_cell_error_e"
  PLANT_TAG="omit-cell-error-e:"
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
import tomllib
from pathlib import Path

repo = Path(sys.argv[1])
proto = repo / "docs/pilots/clearance-complexes.md"
with (repo / "crates/frob-conformance/registry/pilots.toml").open("rb") as fh:
    reg = tomllib.load(fh)

actual_b3 = "blake3:" + subprocess.check_output(["b3sum", "--no-names", str(proto)], text=True, timeout=30).strip()
matches = [p for p in reg.get("pilot", []) if p.get("id") == "PILOT-C-33"]
assert len(matches) == 1, f"expected 1 PILOT-C-33 entry in pilots.toml, found {len(matches)}"
entry = matches[0]
ptbl = entry.get("protocol")
assert isinstance(ptbl, dict), "protocol table missing in PILOT-C-33"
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
for key in (
    "schema",
    "pilot_id",
    "bead",
    "variant",
    "protocol_blake3",
    "verdict",
    "total_false_witnesses",
    "total_false_cuts",
    "total_unknown_oracles",
    "total_unverified_cuts",
    "planted_wall_flipped",
    "planted_wall_per_resolution",
    "home_unresolved_share",
):
    assert live.get(key) == ref.get(key), f"cross-platform mismatch on {key}: {live.get(key)!r} vs {ref.get(key)!r}"
live_cases = [(c["name"], c["oracle_status"], c["oracle_exclusion_verified"], [(r["lattice"], r["verdict"]) for r in c["per_resolution"]]) for c in live["cases"]]
ref_cases = [(c["name"], c["oracle_status"], c["oracle_exclusion_verified"], [(r["lattice"], r["verdict"]) for r in c["per_resolution"]]) for c in ref["cases"]]
assert live_cases == ref_cases, f"cross-platform case mismatch: {live_cases} vs {ref_cases}"
print(f"CROSS_ENV live={live.get('environment')!r} ref={ref.get('environment')!r}")
PY
    e2e_cmd --name "compare_clearance_receipt" -- python3 "${COMPARE_REC_PY}" "${OUT_JSON}" "${REG_FILE}"
    e2e_assert_eq "compare_clearance_receipt_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FCLEAR"
    if grep -q '^SAME_ENV$' "${E2E_LAST_STDOUT}"; then
      e2e_assert_eq "receipt_digest_matches_register" "${DIGEST_1}" "${REG_RECEIPT}" --gate "KILL-FCLEAR"
    fi
  fi
fi

METRICS_TSV="${SCRATCH}/clearance_metrics_${ACTIVE_VARIANT}.tsv"
AUDIT_PY="${SCRATCH}/audit_clearance.py"
cat >"${AUDIT_PY}" <<'PY'
import json
import sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
expected_verdict = sys.argv[2]
metrics_tsv = Path(sys.argv[3])

false_w = int(doc["total_false_witnesses"])
false_c = int(doc["total_false_cuts"])
unknown_o = int(doc["total_unknown_oracles"])
unverified_c = int(doc["total_unverified_cuts"])
unresolved = doc["home_unresolved_share"]
unres_default = float(unresolved["default"])
unres_fine = float(unresolved["fine"])

metrics_tsv.write_text(
    f"{false_w}\t{false_c}\t{unknown_o}\t{unverified_c}\t{unres_default:.6f}\t{unres_fine:.6f}\n",
    encoding="utf-8",
)
print(
    f"PILOT_SUMMARY verdict={doc['verdict']} false_witnesses={false_w} "
    f"false_cuts={false_c} unknown_oracles={unknown_o} unverified_cuts={unverified_c} "
    f"unresolved_default={unres_default:.6f} "
    f"unresolved_fine={unres_fine:.6f} planted_wall_flipped={doc['planted_wall_flipped']}"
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

for pw in doc.get("planted_wall_per_resolution", []):
    print(
        f"PLANTED_WALL lattice={pw['lattice']} open={pw['open_verdict']} closed={pw['closed_verdict']} "
        f"changed_se2={pw['changed_se2_cells']} changed_poses={pw['changed_physical_poses']} "
        f"bridge={pw['bridge_cell']} twin={pw['unreachable_twin_cell']} "
        f"single_cell_flipped={pw['single_cell_outer_flipped']} twin_connected={pw['unreachable_twin_stays_connected']}"
    )

assert doc["verdict"] == expected_verdict, f"verdict mismatch: got {doc['verdict']} expected {expected_verdict}"
assert doc["planted_wall_flipped"] is True, "planted wall did not flip outer verdict at both resolutions"
pw_rows = doc.get("planted_wall_per_resolution", [])
assert [r["lattice"] for r in pw_rows] == ["default", "fine"], f"missing planted-wall lattices: {pw_rows}"
for pw in pw_rows:
    assert pw["flipped"] is True, f"planted wall failed at {pw['lattice']}"
    assert pw["changed_se2_cells"] == 2 and pw["changed_physical_poses"] == 1, f"not single-cell pose at {pw['lattice']}"
    assert pw["single_cell_outer_flipped"] is True, f"single-cell flip failed at {pw['lattice']}"
    assert pw["unreachable_twin_stays_connected"] is True, f"twin negative control failed at {pw['lattice']}"
if expected_verdict == "falsifier-rejected":
    assert false_w == 0 and false_c == 0, f"falsifier tripped: fw={false_w} fc={false_c}"
    assert unknown_o == 0 and unverified_c == 0, (
        f"incomplete oracle cannot justify falsifier-rejected: unknown={unknown_o} unverified_cuts={unverified_c}"
    )
    case_names = {c["name"] for c in doc["cases"]}
    assert "rect_jam_1.40m" in case_names, "registered rectangle_fail_len_m=1.40 polygon fixture missing"
    for case in doc["cases"]:
        assert case["oracle_status"] in ("passable", "impassable"), f"unknown oracle for {case['name']}"
        assert case["oracle_budget_exhausted"] is False, f"budget exhausted for {case['name']}"
        if case["brute_force_passable"] is False:
            assert case["oracle_exclusion_verified"] is True, f"unverified exclusion for {case['name']}"
PY

e2e_cmd --name "audit_clearance_report" --expect-exit "0,1" -- \
  python3 "${AUDIT_PY}" "${OUT_JSON}" "falsifier-rejected" "${METRICS_TSV}"
e2e_assert_eq "${PLANT_TAG}audit_clearance_report_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-FCLEAR"

if [ -z "${ACTIVE_PLANT}" ] && [ -f "${METRICS_TSV}" ]; then
  IFS=$'\t' read -r _fw _fc _uo _uc _ud _uf < "${METRICS_TSV}"
  e2e_metric "total_false_witnesses" "${_fw}" "witnesses" "==" "0" --gate "KILL-FCLEAR"
  e2e_metric "total_false_cuts" "${_fc}" "cuts" "==" "0" --gate "KILL-FCLEAR"
  e2e_metric "total_unknown_oracles" "${_uo}" "cases" "==" "0" --gate "KILL-FCLEAR"
  e2e_metric "total_unverified_cuts" "${_uc}" "cuts" "==" "0" --gate "KILL-FCLEAR"
  e2e_metric "home_unresolved_share_default" "${_ud}" "fraction"
  e2e_metric "home_unresolved_share_fine" "${_uf}" "fraction"
fi

# ---------------------------------------------------------------------------
# Step 4: Negative controls (always verified via e2e_expect_caught)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify omit-heading-term and omit-cell-error-e negative controls are caught"

CONTROLS_PY="${SCRATCH}/check_clearance_controls.py"
cat >"${CONTROLS_PY}" <<'PY'
import math
import sys

try:
    import clearance_pilot as cp

    mode = sys.argv[1]
    if mode == "omit_heading_term":
        obs = cp.corner_obstacles(0.90)
        res = cp.classify_fixture(
            bounds=(-1.5, -0.05, 1.0, 1.9),
            delta_m=0.0125,
            headings=32,
            length_m=1.18,
            width_m=0.60,
            obstacles=obs,
            start=(-1.1, 0.45, 0.0),
            goal=(0.45, 1.50, 0.5 * math.pi),
            variant="omit_heading_term",
        )
        fw, cfg = cp.verify_witness_exact_collision_free(res, 1.18, 0.60, obs)
        print(f"CONTROL mode={mode} verdict={res['verdict']} false_witnesses={fw} first_offense={cfg}")
        if fw > 0:
            raise SystemExit(2)
        print(f"UNCAUGHT mode={mode} false_witnesses={fw}", file=sys.stderr)
        raise SystemExit(0)
    if mode == "omit_cell_error_e":
        obs = cp.doorway_obstacles(0.52)
        res = cp.classify_fixture(
            bounds=(-0.75, -0.55, 0.75, 0.55),
            delta_m=0.0125,
            headings=128,
            length_m=0.64,
            width_m=0.48,
            obstacles=obs,
            start=(-0.45, 0.0, 0.0),
            goal=(0.45, 0.0, 0.0),
            variant="omit_cell_error_e",
        )
        fw, cfg = cp.verify_witness_exact_collision_free(res, 0.64, 0.48, obs)
        print(f"CONTROL mode={mode} verdict={res['verdict']} false_witnesses={fw} first_offense={cfg}")
        if fw > 0:
            raise SystemExit(2)
        print(f"UNCAUGHT mode={mode} false_witnesses={fw}", file=sys.stderr)
        raise SystemExit(0)
    print(f"CONTROL_CRASH unknown mode={mode}", file=sys.stderr)
    raise SystemExit(0)
except SystemExit:
    raise
except Exception as exc:
    print(f"CONTROL_CRASH: {exc}", file=sys.stderr)
    raise SystemExit(0)
PY

e2e_expect_caught "plant_omit_heading_term" --gate "KILL-FCLEAR" -- \
  env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/clearance" \
  python3 "${CONTROLS_PY}" "omit_heading_term"
e2e_expect_caught "plant_omit_cell_error_e" --gate "KILL-FCLEAR" -- \
  env "PYTHONPATH=${E2E_REPO_ROOT}/tools/pilots/clearance" \
  python3 "${CONTROLS_PY}" "omit_cell_error_e"
e2e_metric "pilot_clearance_controls_caught" "2" "controls" "==" "2" --gate "KILL-FCLEAR"
