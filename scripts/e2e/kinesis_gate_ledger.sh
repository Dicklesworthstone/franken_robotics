#!/usr/bin/env bash
# e2e: bead=N16c-05 milestone=M1 labels=frob-conformance,gate,gauntlet,kinesis,m1,registry,solid,test gates=GATE-GAUNT-01,GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu plants=gate-without-control,pass-without-receipt,duplicate-id,stale-status-table
#
# End-to-end verification of the Kinesis gate ledger (bead N16c-05, §16.17,
# §16.19-§16.24, §40.2, §40.8, §40.9):
#   1. Audits all 21 Kinesis gates (GATE-KIN-01..=13, GATE-FID-01..=08) and all
#      10 Kinesis kill gates (KILL-DR, KILL-RANK, KILL-SHADOW, KILL-VARIATIONAL,
#      KILL-TREEOP, KILL-ROWQUEUE, KILL-INTERACT, KILL-STEPADJOINT, KILL-LOOPELIM,
#      KILL-ANCESTOR), controls.toml bidirectional links, seed_map.toml rows,
#      crates/frob-dyn/contract.toml (21 owner declarations with machine-readable
#      criteria[] + 2 consumer-only kill declarations for KILL-DR/KILL-RANK),
#      confirmed claim readings on GATE-KIN-08/-10/-11/-12, REGISTER.md main-table
#      placement for late rows, and carrier bead existence in .beads/issues.jsonl.
#   2. Regenerates the Kinesis status-table rows from registries/gates.toml to a
#      temporary file, diffs against the committed README.md honest-status block,
#      and prints per-gate status, receipt, controls, and carrier plus status counts
#      and the list of M1-due gates not yet `pass`.
#   3. In live mode (when FROB_N16C05_BUILD_FREE is unset), runs
#      `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- registry::kinesis_gates`
#      and `env -u FROB_MILESTONE cargo run -p xtask -- check-generated --root "${E2E_REPO_ROOT}" --json`.
#   4. Exercises the four planted defects on scratch copies:
#        - gate-without-control: GATE-KIN-02 controls=[] (GATE-GAUNT-01)
#        - pass-without-receipt: GATE-KIN-01 status=pass with empty measured/evidence (GATE-GAUNT-01)
#        - duplicate-id: duplicate GATE-KIN-01 record (GATE-GAUNT-01)
#        - stale-status-table: hand-edited README.md cell marking GATE-KIN-01 pass (GATE-GAUNT-10)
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

e2e_init "kinesis_gate_ledger" "N16c-05"
e2e_gate "GATE-GAUNT-01" "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kinesis_gate_ledger.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
CONTROLS_SRC="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
SEED_MAP_SRC="${E2E_REPO_ROOT}/crates/frob-conformance/registry/seed_map.toml"
CONTRACT_SRC="${E2E_REPO_ROOT}/crates/frob-dyn/contract.toml"
README_SRC="${E2E_REPO_ROOT}/README.md"
REGISTER_MD_SRC="${E2E_REPO_ROOT}/docs/delivery/register/REGISTER.md"
BEADS_JSONL="${E2E_REPO_ROOT}/.beads/issues.jsonl"

SCRATCH="${E2E_WORK_DIR}/scratch_kinesis_gates"
mkdir -p "${SCRATCH}"

PLANT_NO_CTRL="${SCRATCH}/gates_without_control.toml"
PLANT_PASS_NO_RCPT="${SCRATCH}/gates_pass_without_receipt.toml"
PLANT_DUP="${SCRATCH}/gates_duplicate_id.toml"
PLANT_STALE_README="${SCRATCH}/README_stale_status.md"

MAKE_PLANTS_PY="${SCRATCH}/make_plants.py"
cat > "${MAKE_PLANTS_PY}" <<'PY'
import re
import sys
from pathlib import Path

gates_src = Path(sys.argv[1]).read_text(encoding="utf-8")
readme_src = Path(sys.argv[2]).read_text(encoding="utf-8")
p_noctrl, p_pass_norcpt, p_dup, p_stale_readme = [Path(p) for p in sys.argv[3:7]]

def mutate_block(text: str, gate_id: str, transform) -> str:
    pat = re.compile(
        r'(\[\[gate\]\]\nid = "' + re.escape(gate_id) + r'".*?)(?=\n\[\[gate\]\]\n|\Z)',
        re.S,
    )
    m = pat.search(text)
    if not m:
        raise SystemExit(f"failed to locate block for {gate_id}")
    updated = transform(m.group(1))
    if updated == m.group(1):
        raise SystemExit(f"mutation produced no change for {gate_id}")
    return text[:m.start()] + updated + text[m.end():]

# Plant 1: gate-without-control on GATE-KIN-02
p_noctrl.write_text(
    mutate_block(
        gates_src,
        "GATE-KIN-02",
        lambda b: re.sub(r'controls = \[[^\]]*\]', 'controls = []', b, count=1),
    ),
    encoding="utf-8",
)

# Plant 2: pass-without-receipt on GATE-KIN-01
p_pass_norcpt.write_text(
    mutate_block(
        gates_src,
        "GATE-KIN-01",
        lambda b: b.replace('status = "not-run"', 'status = "pass"', 1),
    ),
    encoding="utf-8",
)

# Plant 3: duplicate-id for GATE-KIN-01
dup_block = '''
[[gate]]
id = "GATE-KIN-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-KIN-01"
section = "16.17"
threshold = "Duplicate planted record"
milestone = "M1"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
'''
p_dup.write_text(gates_src + dup_block, encoding="utf-8")

# Plant 4: stale-status-table (hand-edited README.md GATE-KIN-01 open -> pass)
stale_pat = re.compile(
    r'(\|\s*GATE-KIN-01\s*\|[^|\n]*\|[^|\n]*\|\s*)open(\s*\|)',
)
stale_readme, n_sub = stale_pat.subn(r'\1pass\2', readme_src, count=1)
if n_sub != 1:
    raise SystemExit(f"failed to plant stale-status-table in README.md (subs={n_sub})")
p_stale_readme.write_text(stale_readme, encoding="utf-8")
PY

python3 -I -B "${MAKE_PLANTS_PY}" \
  "${GATES_SRC}" "${README_SRC}" \
  "${PLANT_NO_CTRL}" "${PLANT_PASS_NO_RCPT}" "${PLANT_DUP}" "${PLANT_STALE_README}"

ACTIVE_GATES="${GATES_SRC}"
ACTIVE_README="${README_SRC}"
PLANT_TAG=""
PLANT_GATE="GATE-GAUNT-01"
if e2e_plant "gate-without-control"; then
  ACTIVE_GATES="${PLANT_NO_CTRL}"
  PLANT_TAG="gate-without-control:"
elif e2e_plant "pass-without-receipt"; then
  ACTIVE_GATES="${PLANT_PASS_NO_RCPT}"
  PLANT_TAG="pass-without-receipt:"
elif e2e_plant "duplicate-id"; then
  ACTIVE_GATES="${PLANT_DUP}"
  PLANT_TAG="duplicate-id:"
elif e2e_plant "stale-status-table"; then
  ACTIVE_README="${PLANT_STALE_README}"
  PLANT_TAG="stale-status-table:"
  PLANT_GATE="GATE-GAUNT-10"
fi

# ---------------------------------------------------------------------------
# Step 1: Deterministic Kinesis gate-ledger, contract, controls & status diff
# ---------------------------------------------------------------------------
e2e_step "kinesis_ledger_audit" "Audit 21 Kinesis gates, 10 kills, frob-dyn contract, controls, beads, and README status diff"

AUDIT_PY="${SCRATCH}/audit_kinesis.py"
cat > "${AUDIT_PY}" <<'PY'
import hashlib
import json
import re
import sys
import tomllib
from pathlib import Path

gates_path = Path(sys.argv[1])
controls_path = Path(sys.argv[2])
seed_map_path = Path(sys.argv[3])
contract_path = Path(sys.argv[4])
readme_path = Path(sys.argv[5])
register_md_path = Path(sys.argv[6])
beads_path = Path(sys.argv[7])
report_out = Path(sys.argv[8])
regen_status_out = Path(sys.argv[9])

gates_doc = tomllib.loads(gates_path.read_text(encoding="utf-8"))
controls_doc = tomllib.loads(controls_path.read_text(encoding="utf-8"))
seed_map_doc = tomllib.loads(seed_map_path.read_text(encoding="utf-8"))
contract_doc = tomllib.loads(contract_path.read_text(encoding="utf-8"))
readme_text = readme_path.read_text(encoding="utf-8")
register_md_text = register_md_path.read_text(encoding="utf-8")

kin_gates = [f"GATE-KIN-{i:02d}" for i in range(1, 14)] + [f"GATE-FID-{i:02d}" for i in range(1, 9)]
late_gates = [f"GATE-KIN-{i:02d}" for i in range(8, 14)]
kin_kills = [
    "KILL-DR",
    "KILL-RANK",
    "KILL-SHADOW",
    "KILL-VARIATIONAL",
    "KILL-TREEOP",
    "KILL-ROWQUEUE",
    "KILL-INTERACT",
    "KILL-STEPADJOINT",
    "KILL-LOOPELIM",
    "KILL-ANCESTOR",
]
late_kills = [
    "KILL-ROWQUEUE",
    "KILL-INTERACT",
    "KILL-STEPADJOINT",
    "KILL-LOOPELIM",
    "KILL-ANCESTOR",
]
consumer_kills = {"KILL-DR", "KILL-RANK"}
confirmed_two_claim = {
    "GATE-KIN-08": "performance",
    "GATE-KIN-10": "design-comparison",
    "GATE-KIN-11": "parity",
    "GATE-KIN-12": "performance",
}
valid_tier_re = re.compile(r"^G[0-5]:(host|auditor|referee|cuda|metal)$")

all_31 = set(kin_gates) | set(kin_kills)
by_id = {}
counts = {}
errors = []

for row in gates_doc.get("gate", []):
    gid = row.get("id", "")
    counts[gid] = counts.get(gid, 0) + 1
    if gid in all_31:
        if counts[gid] > 1:
            errors.append(f"duplicate-id: record={gid} field=id count={counts[gid]}")
        else:
            by_id[gid] = row

for gid in kin_gates + kin_kills:
    if gid not in by_id:
        errors.append(f"missing-row: record={gid} field=id absent from gates.toml")

# Controls reverse map
ctrl_by_gate = {}
for c in controls_doc.get("control", []):
    cid = c.get("id", "")
    for gid in c.get("gate", []):
        ctrl_by_gate.setdefault(gid, set()).add(cid)

# Seed map check for the 22 newly seeded Kinesis CX entries
sm_seeds = {e.get("seed", "") for e in seed_map_doc.get("entry", [])}
for cx in (
    "CX-145", "CX-146", "CX-147", "CX-148", "CX-149", "CX-150", "CX-151", "CX-152", "CX-383",
    "CX-530", "CX-531", "CX-532", "CX-533", "CX-536", "CX-537", "CX-538", "CX-539", "CX-540",
    "CX-541", "CX-542", "CX-543", "CX-544",
):
    if cx not in sm_seeds:
        errors.append(f"missing-seed-map: record={cx} field=seed absent from seed_map.toml")

# Bead graph carrier existence
known_beads = set()
if beads_path.is_file():
    for line in beads_path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        obj = json.loads(line)
        t = obj.get("title", "")
        if t.startswith("[") and "]" in t:
            known_beads.add(t[1:t.index("]")])

# Contract declarations
owner_decls = {}
consumer_decls = {}
for d in contract_doc.get("gate", []):
    gid = d.get("id", "")
    role = d.get("role", "")
    if role == "owner":
        if gid in owner_decls:
            errors.append(f"duplicate-owner-decl: record={gid} field=role")
        owner_decls[gid] = d
    elif role == "consumer":
        consumer_decls[gid] = d

# Check REGISTER.md main tables for late rows
for lid in late_gates + late_kills:
    if f"| {lid} |" not in register_md_text:
        errors.append(f"missing-in-register-md: record={lid} field=REGISTER.md")

status_counts = {}
m1_due_not_pass = []
lines = []
regen_rows = []

for gid in kin_gates:
    row = by_id.get(gid)
    if not row:
        continue
    claim = row.get("claim", "")
    ms = row.get("milestone", "")
    parts = row.get("part", [])
    ctrls = row.get("controls", [])
    tiers = row.get("tier", [])

    if not ctrls:
        errors.append(f"gate-without-control: record={gid} field=controls controls=[]")
    elif set(ctrls) != ctrl_by_gate.get(gid, set()):
        errors.append(
            f"controls-mismatch: record={gid} field=controls got={sorted(ctrls)} want={sorted(ctrl_by_gate.get(gid, set()))}"
        )

    if not tiers or "unassigned" in tiers:
        errors.append(f"unassigned-tier: record={gid} field=tier got={tiers}")
    else:
        for tok in tiers:
            if not valid_tier_re.match(tok):
                errors.append(f"invalid-tier-spec: record={gid} field=tier token={tok}")

    first_rcpt = "none"
    part_status = parts[0].get("status", "not-run") if parts else "not-run"
    for p in parts:
        st = p.get("status", "not-run")
        if gid in confirmed_two_claim:
            if claim != confirmed_two_claim[gid]:
                errors.append(f"claim-mismatch: record={gid} field=claim got={claim}")
            if st == "blocked":
                errors.append(f"claim-reading-blocked: record={gid} field=part.status")
        if st == "pass":
            if not ctrls:
                errors.append(f"pass-without-control: record={gid} field=controls")
            if not (p.get("measured") or "").strip() or (not (p.get("receipt") or "").strip() and not p.get("evidence")):
                errors.append(f"pass-without-receipt: record={gid} field=receipt")
        if first_rcpt == "none":
            rc = (p.get("receipt") or "").strip()
            if rc:
                first_rcpt = rc
            elif p.get("evidence"):
                first_rcpt = p["evidence"][0]
        if p.get("milestone") == "M1" and st != "pass":
            m1_due_not_pass.append(gid)

    decl = owner_decls.get(gid)
    carriers = []
    if not decl:
        errors.append(f"missing-owner-decl: record={gid} field=gate")
    else:
        carriers = decl.get("measured_by", [])
        if not carriers:
            errors.append(f"missing-carrier: record={gid} field=measured_by")
        if known_beads:
            for c in carriers:
                if c not in known_beads:
                    errors.append(f"unknown-carrier: record={gid} field=measured_by carrier={c}")
        crits = decl.get("criteria", [])
        if not crits:
            errors.append(f"missing-criteria: record={gid} field=criteria")
        elif [x.get("value") for x in crits] != decl.get("threshold_numbers", []):
            errors.append(f"criteria-mismatch: record={gid} field=threshold_numbers")

    status_label = "open" if part_status == "not-run" else part_status
    status_counts[status_label] = status_counts.get(status_label, 0) + 1
    ctrl_col = f"0 of {len(ctrls)} caught" if ctrls else "**none registered**"
    regen_rows.append((gid, claim, status_label, ctrl_col))
    lines.append(
        f"ROW\t{gid}\t{claim}\t{ms}\t{status_label}\t{len(ctrls)}\t{first_rcpt}\t{','.join(carriers)}"
    )

for kid in kin_kills:
    row = by_id.get(kid)
    if not row:
        continue
    if row.get("kind") != "kill":
        errors.append(f"wrong-kind: record={kid} field=kind")
    if not (row.get("trigger") or "").strip():
        errors.append(f"missing-kill-trigger: record={kid} field=trigger")
    if not (row.get("fallback") or "").strip():
        errors.append(f"missing-kill-fallback: record={kid} field=fallback")
    if kid in consumer_kills:
        if kid in owner_decls:
            errors.append(f"consumer-declared-owner: record={kid} field=role")
        cdecl = consumer_decls.get(kid)
        if not cdecl:
            errors.append(f"missing-consumer-decl: record={kid} field=role")
        else:
            notes = cdecl.get("notes", "")
            if "Governing register reading" not in notes or "Chapter reading" not in notes:
                errors.append(f"missing-both-readings: record={kid} field=notes")
    lines.append(f"ROW\t{kid}\tkill\t{row.get('decided', '')}\topen\t0\tnone\tledger")

# Regenerate Kinesis status projection to a temp file and diff against README.md status block
m = re.search(r"<!-- status:begin -->(.*?)<!-- status:end -->", readme_text, re.S)
if not m:
    errors.append("missing-status-block: record=README.md field=status-markers")
    status_digest = "missing"
else:
    block = m.group(1)
    status_digest = hashlib.sha256(block.encode("utf-8")).hexdigest()
    readme_by_id = {}
    for b_line in block.splitlines():
        if not b_line.startswith("|"):
            continue
        cols = [c.strip() for c in b_line.strip().strip("|").split("|")]
        if len(cols) >= 6:
            row_id = cols[0].replace(" ✖", "").strip()
            readme_by_id[row_id] = cols
    regen_lines = []
    committed_lines = []
    for gid, claim, st_lbl, ctrl_col in sorted(regen_rows, key=lambda x: x[0]):
        regen_lines.append(f"{gid} | {claim} | {st_lbl} | {ctrl_col}")
        rcols = readme_by_id.get(gid)
        if not rcols:
            errors.append(f"status-row-missing: record={gid} field=README.md")
            committed_lines.append(f"{gid} | MISSING")
        else:
            committed_lines.append(f"{gid} | {rcols[1]} | {rcols[3]} | {rcols[5]}")
            if rcols[3] == "pass" and st_lbl != "pass":
                errors.append(f"status-table-passed: record={gid} field=README.md")
            elif (rcols[1], rcols[3], rcols[5]) != (claim, st_lbl, ctrl_col):
                errors.append(
                    f"status-table-differs: record={gid} field=README.md got={(rcols[1], rcols[3], rcols[5])} want={(claim, st_lbl, ctrl_col)}"
                )
    regen_status_out.write_text("\n".join(regen_lines) + "\n", encoding="utf-8")

counts_str = ",".join(f"{k}={v}" for k, v in sorted(status_counts.items()))
m1_due_str = ",".join(sorted(set(m1_due_not_pass)))
lines.append(f"META\tstatus_digest\t{status_digest}\t{len(kin_gates)}\t{len(kin_kills)}\t{counts_str}\t{m1_due_str}\t{len(errors)}")
report_out.write_text("\n".join(lines) + "\n", encoding="utf-8")

if errors:
    for e in errors:
        print(e, file=sys.stderr)
    sys.exit(1)

print(
    f"kinesis_audit ok: 21 gates + 10 kills = 31 rows, status_counts=({counts_str}), m1_due_not_pass=({m1_due_str}), status_digest={status_digest[:16]}"
)
PY

REPORT_TSV="${SCRATCH}/kinesis_report.tsv"
REGEN_STATUS_MD="${SCRATCH}/kinesis_status_regen.md"
e2e_cmd --name "audit_kinesis_ledger" --expect-exit "0,1" -- \
  python3 -I -B "${AUDIT_PY}" \
  "${ACTIVE_GATES}" "${CONTROLS_SRC}" "${SEED_MAP_SRC}" "${CONTRACT_SRC}" \
  "${ACTIVE_README}" "${REGISTER_MD_SRC}" "${BEADS_JSONL}" "${REPORT_TSV}" "${REGEN_STATUS_MD}"
AUDIT_EXIT="${E2E_LAST_EXIT}"
if [ "${AUDIT_EXIT}" != "0" ] && [ -f "${E2E_LAST_STDERR}" ]; then
  cat "${E2E_LAST_STDERR}" >&2
fi
e2e_assert_eq "${PLANT_TAG}kinesis_audit_exit" "${AUDIT_EXIT}" "0" --gate "${PLANT_GATE}"

if [ -z "${PLANT_TAG}" ]; then
  AUDIT_OUT_OK="0"
  if [ -s "${E2E_LAST_STDOUT}" ] && grep -F "kinesis_audit ok:" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
    AUDIT_OUT_OK="1"
  fi
  e2e_assert_eq "kinesis_audit_verified_output" "${AUDIT_OUT_OK}" "1" --gate "GATE-GAUNT-01"
fi

GATES_CHECKED=0
KILLS_CHECKED=0
STATUS_DIGEST="unknown"
STATUS_COUNTS="unknown"
M1_DUE_OPEN=""
FAILURES=0
if [ "${AUDIT_EXIT}" != "0" ]; then
  FAILURES=1
fi

if [ -f "${REPORT_TSV}" ]; then
  while IFS=$'\t' read -r kind rid f1 f2 f3 f4 f5 f6; do
    if [ "${kind}" = "ROW" ]; then
      if [ "${f1}" = "kill" ]; then
        KILLS_CHECKED=$((KILLS_CHECKED + 1))
      else
        GATES_CHECKED=$((GATES_CHECKED + 1))
      fi
      printf 'kinesis_row gate=%s claim=%s milestone=%s status=%s controls=%s receipt=%s carrier=%s\n' \
        "${rid}" "${f1}" "${f2}" "${f3}" "${f4}" "${f5}" "${f6}"
      e2e_metric "row_${rid}_controls" "${f4}" "controls" --observe
    elif [ "${kind}" = "META" ] && [ "${rid}" = "status_digest" ]; then
      STATUS_DIGEST="${f1}"
      STATUS_COUNTS="${f4}"
      M1_DUE_OPEN="${f5}"
      printf 'kinesis_status_summary digest=%s gates=%s kills=%s counts=%s m1_due_not_pass=%s errors=%s\n' \
        "${STATUS_DIGEST}" "${f2}" "${f3}" "${STATUS_COUNTS}" "${M1_DUE_OPEN}" "${f6}"
    fi
  done < "${REPORT_TSV}"
fi

# ---------------------------------------------------------------------------
# Step 2: Live Rust G0 suite + xtask check-generated (non-plant live mode)
# ---------------------------------------------------------------------------
if [ -z "${FROB_N16C05_BUILD_FREE:-}" ] && [ -z "${PLANT_TAG}" ]; then
  e2e_step "g0_kinesis_gates_and_generated" "Run g0_laws registry::kinesis_gates and xtask check-generated"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n16c-05-${E2E_RUN_ID}"
  CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
  mkdir -p "${CARGO_DIR}"

  e2e_cmd --name "cargo_test_g0_kinesis_gates" --expect-exit "0,101" -- \
    env "FROB_TEST_SEED=0" "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test g0_laws -- registry::kinesis_gates
  e2e_assert_eq "g0_kinesis_gates_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  if [ "${E2E_LAST_EXIT}" != "0" ]; then
    FAILURES=$((FAILURES + 1))
  fi

  e2e_cmd --name "cargo_xtask_check_generated" --expect-exit "0,1,2,101" -- \
    env -u FROB_MILESTONE "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p xtask -- check-generated --root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "xtask_check_generated_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
  if [ "${E2E_LAST_EXIT}" != "0" ]; then
    FAILURES=$((FAILURES + 1))
  fi
fi

# ---------------------------------------------------------------------------
# Step 3: Four planted defects on scratch copies (normal mode only)
# ---------------------------------------------------------------------------
DEFECTS_CAUGHT=0
if [ -z "${PLANT_TAG}" ]; then
  e2e_step "negative_controls" "Verify all four planted registry and status-table defects are caught"

  _check_kinesis_plant() {
    local name="$1"
    local gates_file="$2"
    local readme_file="$3"
    local gate_id="$4"
    local code_needle="$5"
    local record_needle="$6"
    local field_needle="$7"

    e2e_expect_caught "${name}" --gate "${gate_id}" -- \
      python3 -I -B "${AUDIT_PY}" \
      "${gates_file}" "${CONTROLS_SRC}" "${SEED_MAP_SRC}" "${CONTRACT_SRC}" \
      "${readme_file}" "${REGISTER_MD_SRC}" "${BEADS_JSONL}" \
      "${SCRATCH}/${name}.tsv" "${SCRATCH}/${name}.md"
    local matched="0"
    if [ "${E2E_LAST_EXIT}" != "0" ] \
      && grep -F "${code_needle}" "${E2E_LAST_STDERR}" >/dev/null 2>&1 \
      && grep -F "${record_needle}" "${E2E_LAST_STDERR}" >/dev/null 2>&1 \
      && grep -F "${field_needle}" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
      matched="1"
      DEFECTS_CAUGHT=$((DEFECTS_CAUGHT + 1))
    else
      FAILURES=$((FAILURES + 1))
    fi
    e2e_assert_eq "${name}_caught_exact" "${matched}" "1" --gate "${gate_id}"
  }

  _check_kinesis_plant "plant_gate_without_control" "${PLANT_NO_CTRL}" "${README_SRC}" "GATE-GAUNT-01" "gate-without-control" "GATE-KIN-02" "field=controls"
  _check_kinesis_plant "plant_pass_without_receipt" "${PLANT_PASS_NO_RCPT}" "${README_SRC}" "GATE-GAUNT-01" "pass-without-receipt" "GATE-KIN-01" "field=receipt"
  _check_kinesis_plant "plant_duplicate_id" "${PLANT_DUP}" "${README_SRC}" "GATE-GAUNT-01" "duplicate-id" "GATE-KIN-01" "field=id"
  _check_kinesis_plant "plant_stale_status_table" "${GATES_SRC}" "${PLANT_STALE_README}" "GATE-GAUNT-10" "status-table-passed" "GATE-KIN-01" "field=README.md"
fi

if [ -z "${PLANT_TAG}" ]; then
  e2e_metric "gates_checked" "${GATES_CHECKED}" "rows" "==" "21" --gate "GATE-GAUNT-01"
  e2e_metric "kills_checked" "${KILLS_CHECKED}" "rows" "==" "10" --gate "GATE-GAUNT-01"
  e2e_metric "defects_caught" "${DEFECTS_CAUGHT}" "defects" "==" "4" --gate "GATE-GAUNT-01"
  e2e_metric "failures" "${FAILURES}" "failures" "==" "0" --gate "GATE-GAUNT-01"
else
  e2e_metric "gates_checked" "${GATES_CHECKED}" "rows" --observe
  e2e_metric "kills_checked" "${KILLS_CHECKED}" "rows" --observe
  e2e_metric "defects_caught" "${DEFECTS_CAUGHT}" "defects" --observe
  e2e_metric "${PLANT_TAG}failures" "${FAILURES}" "failures" "==" "0" --gate "${PLANT_GATE}"
fi
printf 'summary gates_checked=%d kills_checked=%d defects_caught=%d failures=%d counts=%s m1_due_not_pass=%s status_digest=%s\n' \
  "${GATES_CHECKED}" "${KILLS_CHECKED}" "${DEFECTS_CAUGHT}" "${FAILURES}" "${STATUS_COUNTS}" "${M1_DUE_OPEN}" "${STATUS_DIGEST}"
