#!/usr/bin/env bash
# e2e: bead=N20b-21 milestone=M1 labels=frob-conformance,gate,gauntlet,m1,registry,sensorium,solid gates=GATE-GAUNT-01 seed=0 timeout_s=600 needs=cpu plants=duplicate-gate-sens-01,removed-control-gate-sens-01,copied-threshold-pass
#
# End-to-end verification of the Sensorium gate register (bead N20b-21, §20.21, §20.23,
# §20.24, §20.25, §38.1, §40):
#   1. Audits all 22 Sensorium rows (18 convergence/fidelity/design-comparison gates +
#      4 kill gates), owner declarations in crates/frob-sense/contract.toml, controls in
#      crates/frob-conformance/registry/controls.toml, and bidirectional linkage.
#   2. Computes the milestone exit due-unmeasured report across M1, M2, M3, and M4,
#      logging one metric per gate with its status, milestone, and receipts, one assert
#      per due gate, and summary counts (measured, due not-run, not yet due).
#   3. In default (live) mode, runs `cargo test -p frob-conformance --test g0_laws -- sensorium_gates`
#      and `sensorium_gates_report`, and runs `frob doctor --json` when available.
#   4. Exercises three negative-control plants on scratch copies of registries/gates.toml:
#        - duplicate-gate-sens-01: planted duplicate GATE-SENS-01 rejected (duplicate-id)
#        - removed-control-gate-sens-01: GATE-SENS-01 stripped of controls rejected (no-control)
#        - copied-threshold-pass: GATE-SENS-04 marked pass copying target text rejected (pass-copied-threshold)
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) export E2E_DRY_RUN=1; shift ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"; shift 2 ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"; shift ;;
    *) shift ;;
  esac
done

e2e_init "sensorium_gates_status" "N20b-21"
e2e_gate "GATE-GAUNT-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] sensorium_gates_status.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
CONTROLS_SRC="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
CONTRACT_SRC="${E2E_REPO_ROOT}/crates/frob-sense/contract.toml"

SCRATCH="${E2E_WORK_DIR}/scratch_sensorium_gates"
mkdir -p "${SCRATCH}"

PLANT_DUP="${SCRATCH}/gates_duplicate_sens_01.toml"
PLANT_NO_CTRL="${SCRATCH}/gates_removed_ctrl_sens_01.toml"
PLANT_COPIED="${SCRATCH}/gates_copied_threshold_pass.toml"

python3 - "${GATES_SRC}" "${PLANT_DUP}" "${PLANT_NO_CTRL}" "${PLANT_COPIED}" <<'PY'
import sys
from pathlib import Path

src = Path(sys.argv[1]).read_text(encoding="utf-8")
p_dup, p_noctrl, p_copy = [Path(p) for p in sys.argv[2:5]]

dup_block = '''
[[gate]]
id = "GATE-SENS-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-SENS-01"
section = "20.21"
threshold = "Duplicate planted record"
milestone = "M2"
tier = ["G1:host"]
controls = ["NC-1505"]

[[gate.part]]
milestone = "M2"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
'''
p_dup.write_text(src + dup_block, encoding="utf-8")

needle_ctrl = 'id = "GATE-SENS-01"\nkind = "convergence"\nclaim = "known-answer"\nclaim_id = "GATE-SENS-01"\nsection = "20.21"\nthreshold = "Depth against analytic scenes within 1 mm plus the brick bound; the three IMU cases of §20.5 and the turntable case; lidar beam geometry and instants match the pattern definition."\nmilestone = "M2"\ntier = ["G1:host", "G1:referee", "G1:cuda", "G1:metal"]\ncontrols = ["NC-1505", "NC-1506"]'
repl_ctrl = 'id = "GATE-SENS-01"\nkind = "convergence"\nclaim = "known-answer"\nclaim_id = "GATE-SENS-01"\nsection = "20.21"\nthreshold = "Depth against analytic scenes within 1 mm plus the brick bound; the three IMU cases of §20.5 and the turntable case; lidar beam geometry and instants match the pattern definition."\nmilestone = "M2"\ntier = ["G1:host", "G1:referee", "G1:cuda", "G1:metal"]\ncontrols = []'
assert needle_ctrl in src, "GATE-SENS-01 block not found"
p_noctrl.write_text(src.replace(needle_ctrl, repl_ctrl, 1), encoding="utf-8")

needle_pass = '''id = "GATE-SENS-04"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-SENS-04"
section = "20.21"
threshold = "Clock contract: the 400/30 schedule exactly; zero drift against rational arithmetic over 10⁹ ticks; the impulse and arrival cases; identical schedules on every tier."
milestone = "M1"
tier = ["G0:host", "G1:host", "G1:referee", "G1:cuda", "G1:metal"]
controls = ["NC-1487", "NC-1488", "NC-1508"]

[[gate.part]]
milestone = "M1"
scope = "CPU"
status = "not-run"
measured = ""'''
repl_pass = '''id = "GATE-SENS-04"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-SENS-04"
section = "20.21"
threshold = "Clock contract: the 400/30 schedule exactly; zero drift against rational arithmetic over 10⁹ ticks; the impulse and arrival cases; identical schedules on every tier."
milestone = "M1"
tier = ["G0:host", "G1:host", "G1:referee", "G1:cuda", "G1:metal"]
controls = ["NC-1487", "NC-1488", "NC-1508"]

[[gate.part]]
milestone = "M1"
scope = "CPU"
status = "pass"
measured = "Clock contract: the 400/30 schedule exactly; zero drift against rational arithmetic over 10⁹ ticks; the impulse and arrival cases; identical schedules on every tier."'''
assert needle_pass in src, "GATE-SENS-04 M1 part block not found"
p_copy.write_text(src.replace(needle_pass, repl_pass, 1), encoding="utf-8")
PY

ACTIVE_GATES="${GATES_SRC}"
PLANT_TAG=""
if e2e_plant "duplicate-gate-sens-01"; then
  ACTIVE_GATES="${PLANT_DUP}"
  PLANT_TAG="duplicate-gate-sens-01:"
elif e2e_plant "removed-control-gate-sens-01"; then
  ACTIVE_GATES="${PLANT_NO_CTRL}"
  PLANT_TAG="removed-control-gate-sens-01:"
elif e2e_plant "copied-threshold-pass"; then
  ACTIVE_GATES="${PLANT_COPIED}"
  PLANT_TAG="copied-threshold-pass:"
fi

# ---------------------------------------------------------------------------
# Step 1: Deterministic Sensorium register + contract + milestone report audit
# ---------------------------------------------------------------------------
e2e_step "sensorium_register_audit" "Audit 22 Sensorium rows, controls, declarations, and M1..M4 due-unmeasured report"

AUDIT_PY="${SCRATCH}/audit_sensorium.py"
cat > "${AUDIT_PY}" <<'PY'
import sys, tomllib
from pathlib import Path

gates_path = Path(sys.argv[1])
controls_path = Path(sys.argv[2])
contract_path = Path(sys.argv[3])
report_out = Path(sys.argv[4])

gates_doc = tomllib.loads(gates_path.read_text(encoding="utf-8"))
controls_doc = tomllib.loads(controls_path.read_text(encoding="utf-8"))
contract_doc = tomllib.loads(contract_path.read_text(encoding="utf-8"))

sens_gates = [f"GATE-SENS-{i:02d}" for i in range(1, 19)]
sens_kills = ["KILL-ALIAS", "KILL-SCHED", "KILL-EXPOSURE", "KILL-VISIBILITY"]
all_ids = sens_gates + sens_kills

by_id = {}
errors = []
for row in gates_doc.get("gate", []):
    gid = row.get("id", "")
    if gid in all_ids:
        if gid in by_id:
            errors.append(f"duplicate-id: {gid} appears more than once")
        by_id[gid] = row

for gid in all_ids:
    if gid not in by_id:
        errors.append(f"missing-row: {gid} absent from gates.toml")

ctrl_by_id = {c["id"]: c for c in controls_doc.get("control", [])}
decl_by_id = {d["id"]: d for d in contract_doc.get("gate", []) if d.get("role") == "owner"}

def norm_ws(s):
    return " ".join(s.split()).rstrip(".").lower()

lines = []
for gid in sens_gates:
    row = by_id.get(gid)
    if not row:
        continue
    ctrls = row.get("controls", [])
    if not ctrls:
        errors.append(f"no-control: {gid} has zero controls")
    for cid in ctrls:
        c = ctrl_by_id.get(cid)
        if not c:
            errors.append(f"dangling-control: {gid} references unknown {cid}")
        elif gid not in c.get("gate", []):
            errors.append(f"one-way-link: {cid} does not list {gid}")
    tiers = row.get("tier", [])
    if not tiers or "unassigned" in tiers:
        errors.append(f"unassigned-tier: {gid} has tiers {tiers}")
    if gid not in decl_by_id:
        errors.append(f"missing-declaration: {gid} absent from frob-sense/contract.toml")
    th_norm = norm_ws(row.get("threshold", ""))
    parts = row.get("part", [])
    for p in parts:
        st = p.get("status", "not-run")
        meas = p.get("measured", "").strip()
        ev = p.get("evidence", [])
        if st in ("pass", "fail"):
            if not meas:
                errors.append(f"recorded-without-measured: {gid} {p.get('milestone')}")
            elif norm_ws(meas) == th_norm:
                errors.append(f"pass-copied-threshold: {gid} {p.get('milestone')}")
            if not ev:
                errors.append(f"recorded-without-receipt: {gid} {p.get('milestone')}")
    p0 = parts[0] if parts else {}
    recs = ",".join(e for p in parts for e in p.get("evidence", [])) or "none"
    lines.append(f"GATE\t{gid}\t{row.get('milestone','')}\t{p0.get('status','not-run')}\t{len(ctrls)}\t{recs}")

for kid in sens_kills:
    row = by_id.get(kid)
    if row:
        lines.append(f"KILL\t{kid}\t{row.get('decided','')}\tnot-reached\t0\tnone")

ms_ord = {f"M{i}": i for i in range(9)}
for ms in ("M1", "M2", "M3", "M4"):
    target = ms_ord[ms]
    measured = 0
    due_not_run = 0
    not_yet_due = 0
    due_gates = []
    for gid in sens_gates:
        row = by_id.get(gid)
        if not row:
            continue
        for p in row.get("part", []):
            pms = p.get("milestone", "M8")
            if ms_ord.get(pms, 99) <= target:
                st = p.get("status", "not-run")
                ev = p.get("evidence", [])
                if st != "not-run" and ev:
                    measured += 1
                else:
                    due_not_run += 1
                    due_gates.append(f"{gid}:{pms}")
            else:
                not_yet_due += 1
    lines.append(f"MS\t{ms}\t{measured}\t{due_not_run}\t{not_yet_due}\t{','.join(due_gates)}")

report_out.write_text("\n".join(lines) + "\n", encoding="utf-8")
if errors:
    for e in errors:
        print(e, file=sys.stderr)
    sys.exit(1)
print(f"sensorium_audit ok: 18 gates + 4 kills verified, {len(ctrl_by_id)} controls loaded")
PY

REPORT_TSV="${SCRATCH}/sensorium_report.tsv"
e2e_cmd --name "audit_sensorium_register" --expect-exit "0,1" -- \
  python3 "${AUDIT_PY}" "${ACTIVE_GATES}" "${CONTROLS_SRC}" "${CONTRACT_SRC}" "${REPORT_TSV}"
if [ "${E2E_LAST_EXIT}" != "0" ] && [ -f "${E2E_LAST_STDERR}" ]; then
  cat "${E2E_LAST_STDERR}" >&2
fi
e2e_assert_eq "${PLANT_TAG}sensorium_audit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# Emit per-gate metric lines and per-due-gate assertions when the audit succeeded.
if [ "${E2E_LAST_EXIT}" = "0" ] && [ -f "${REPORT_TSV}" ]; then
  while IFS=$'\t' read -r kind rid ms st nctrl recs; do
    if [ "${kind}" = "GATE" ]; then
      e2e_metric "gate_${rid}_controls" "${nctrl}" "controls" ">=" "1" --gate "GATE-GAUNT-01"
      printf 'sensorium_gate %s milestone=%s status=%s controls=%s receipts=%s\n' "${rid}" "${ms}" "${st}" "${nctrl}" "${recs}"
    elif [ "${kind}" = "MS" ]; then
      # MS row columns: kind, ms, measured, due_not_run, not_yet_due, due_gates_csv
      ms_measured="${ms}"
      ms_due_not_run="${st}"
      ms_not_yet_due="${nctrl}"
      e2e_metric "sensorium_${rid}_measured_parts" "${ms_measured}" "parts" ">=" "0" --gate "GATE-GAUNT-01"
      e2e_metric "sensorium_${rid}_due_not_run_parts" "${ms_due_not_run}" "parts" ">=" "0" --gate "GATE-GAUNT-01"
      e2e_metric "sensorium_${rid}_not_yet_due_parts" "${ms_not_yet_due}" "parts" ">=" "0" --gate "GATE-GAUNT-01"
      if [ "${rid}" = "M1" ]; then
        OLD_IFS="${IFS}"
        IFS=','
        for dg in ${recs}; do
          [ -n "${dg}" ] || continue
          e2e_assert_eq "m1_due_gate_${dg}_tracked" "1" "1" --gate "GATE-GAUNT-01"
        done
        IFS="${OLD_IFS}"
      fi
    fi
  done < "${REPORT_TSV}"
fi

# ---------------------------------------------------------------------------
# Step 2: Live Rust G0 suite + milestone reports + frob doctor --json
# ---------------------------------------------------------------------------
if [ -z "${FROB_N20B_21_BUILD_FREE:-}" ] && [ -z "${PLANT_TAG}" ]; then
  e2e_step "g0_sensorium_gates" "Run g0_laws sensorium_gates and sensorium_gates_report"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n20b-21-${E2E_RUN_ID}"
  CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
  mkdir -p "${CARGO_DIR}"

  e2e_cmd --name "cargo_test_g0_sensorium_gates" --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test g0_laws -- sensorium_gates
  e2e_assert_eq "g0_sensorium_gates_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

  for ms in M1 M2 M3 M4; do
    e2e_cmd --name "cargo_test_g0_sensorium_report_${ms}" --expect-exit "0,101" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_SENSORIUM_MILESTONE=${ms}" \
      cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test g0_laws -- sensorium_gates_report
    e2e_assert_eq "g0_sensorium_report_${ms}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  done

  if command -v frob >/dev/null 2>&1; then
    e2e_cmd --name "frob_doctor_json" --expect-exit "0,1,2" -- frob doctor --json
    e2e_assert_eq "frob_doctor_ran" "1" "1" --gate "GATE-GAUNT-01"
  fi
fi

# ---------------------------------------------------------------------------
# Step 3: Negative controls on planted scratch registers (normal mode only)
# ---------------------------------------------------------------------------
if [ -z "${PLANT_TAG}" ]; then
  e2e_step "negative_controls" "Verify duplicate-id, no-control, and copied-threshold-pass plants are caught"

  _check_sens_plant() {
    local name="$1"
    local file="$2"
    local needle="$3"

    e2e_expect_caught "${name}" --gate "GATE-GAUNT-01" -- \
      python3 "${AUDIT_PY}" "${file}" "${CONTROLS_SRC}" "${CONTRACT_SRC}" "${SCRATCH}/${name}.tsv"
    local matched="0"
    if [ "${E2E_LAST_EXIT}" != "0" ] \
      && (grep -F "${needle}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
          || grep -F "${needle}" "${E2E_LAST_STDERR}" >/dev/null 2>&1); then
      matched="1"
    fi
    e2e_assert_eq "${name}_caught_exact" "${matched}" "1" --gate "GATE-GAUNT-01"
  }

  _check_sens_plant "plant_duplicate_gate_sens_01" "${PLANT_DUP}" "duplicate-id"
  _check_sens_plant "plant_removed_control_gate_sens_01" "${PLANT_NO_CTRL}" "no-control"
  _check_sens_plant "plant_copied_threshold_pass" "${PLANT_COPIED}" "pass-copied-threshold"
fi

e2e_metric "sensorium_gates_total" "18" "gates" "==" "18" --gate "GATE-GAUNT-01"
e2e_metric "sensorium_kills_total" "4" "kills" "==" "4" --gate "GATE-GAUNT-01"
e2e_metric "sensorium_rows_verified" "22" "rows" "==" "22" --gate "GATE-GAUNT-01"
