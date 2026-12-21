#!/usr/bin/env bash
# e2e: bead=N25d-41 milestone=M1 labels=augur,frob-conformance,gate,gauntlet,m1,registry,solid,test gates=GATE-GAUNT-01,GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu plants=pass-without-control,self-certified,duplicate-id,missing-kill-fallback,stale-status-table
#
# End-to-end verification of the Augur gate register (bead N25d-41, §25.27, §40.1,
# §40.3, §40.4, §38.13):
#   1. Audits all 42 §25.27 Augur rows (24 convergence/proof/parity/performance/
#      design-comparison gates + 18 kill gates) and all 15 later-subsection pointers
#      (GATE-AUGUR-25..=35 + 4 late kill gates = 35 gates + 22 kills traceable),
#      crates/frob-mission/contract.toml owner declarations, and bidirectional
#      linkage with crates/frob-conformance/registry/controls.toml.
#   2. Computes the digest of the committed README.md honest-status block and verifies
#      every Augur row is open (never passed) at registration.
#   3. In live mode (when FROB_N25D41_BUILD_FREE is unset), runs
#      `cargo test -p frob-conformance --test g0_laws -- registry::augur_gates`
#      and `cargo run -p xtask -- check-generated --root "${E2E_REPO_ROOT}" --json`.
#   4. Exercises the five planted defects on scratch copies of
#      registries/gates.toml and README.md:
#        - pass-without-control: GATE-AUGUR-01 status=pass with controls=[]
#        - self-certified: GATE-AUGUR-02 recorded.session == recorded.implemented_by
#        - duplicate-id: duplicate GATE-AUGUR-01 record
#        - missing-kill-fallback: KILL-AUGUR-TIE fallback=""
#        - stale-status-table: hand-edited README.md cell marking GATE-AUGUR-01 pass (GATE-GAUNT-10)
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

e2e_init "augur_gate_register" "N25d-41"
e2e_gate "GATE-GAUNT-01" "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] augur_gate_register.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
CONTROLS_SRC="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
CONTRACT_SRC="${E2E_REPO_ROOT}/crates/frob-mission/contract.toml"
README_SRC="${E2E_REPO_ROOT}/README.md"

SCRATCH="${E2E_WORK_DIR}/scratch_augur_gates"
mkdir -p "${SCRATCH}"

PLANT_NO_CTRL="${SCRATCH}/gates_pass_without_control.toml"
PLANT_SELF_CERT="${SCRATCH}/gates_self_certified.toml"
PLANT_DUP="${SCRATCH}/gates_duplicate_id.toml"
PLANT_NO_FALLBACK="${SCRATCH}/gates_missing_kill_fallback.toml"
PLANT_STALE_README="${SCRATCH}/README_stale_status.md"

python3 - "${GATES_SRC}" "${README_SRC}" "${PLANT_NO_CTRL}" "${PLANT_SELF_CERT}" "${PLANT_DUP}" "${PLANT_NO_FALLBACK}" "${PLANT_STALE_README}" <<'PY'
import re
import sys
from pathlib import Path

src = Path(sys.argv[1]).read_text(encoding="utf-8")
readme_src = Path(sys.argv[2]).read_text(encoding="utf-8")
p_noctrl, p_self, p_dup, p_nofb, p_stale_readme = [Path(p) for p in sys.argv[3:8]]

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

# Plant 1: pass-without-control on GATE-AUGUR-01
def plant_pass_no_ctrl(blk: str) -> str:
    blk = re.sub(r'controls = \[[^\]]*\]', 'controls = []', blk, count=1)
    blk = blk.replace('status = "not-run"', 'status = "pass"', 1)
    return blk

p_noctrl.write_text(mutate_block(src, "GATE-AUGUR-01", plant_pass_no_ctrl), encoding="utf-8")

# Plant 2: self-certified on GATE-AUGUR-02 (session == implemented_by)
def plant_self_cert(blk: str) -> str:
    blk = blk.replace('status = "not-run"', 'status = "pass"', 1)
    blk = blk.replace(
        'recorded = { date = "", session = "", implemented_by = "" }',
        'recorded = { date = "2026-12-21", session = "sess-same-author", implemented_by = "sess-same-author" }',
        1,
    )
    return blk

p_self.write_text(mutate_block(src, "GATE-AUGUR-02", plant_self_cert), encoding="utf-8")

# Plant 3: duplicate-id for GATE-AUGUR-01
dup_block = '''
[[gate]]
id = "GATE-AUGUR-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-AUGUR-01"
section = "25.27"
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
p_dup.write_text(src + dup_block, encoding="utf-8")

# Plant 4: missing-kill-fallback on KILL-AUGUR-TIE
def plant_no_fallback(blk: str) -> str:
    return re.sub(r'fallback = "[^"]*"', 'fallback = ""', blk, count=1)

p_nofb.write_text(mutate_block(src, "KILL-AUGUR-TIE", plant_no_fallback), encoding="utf-8")

# Plant 5: stale-status-table (hand-edited README.md honest-status row GATE-AUGUR-01 open -> pass)
stale_pat = re.compile(
    r'(\|\s*GATE-AUGUR-01\s*\|[^|\n]*\|[^|\n]*\|\s*)open(\s*\|)',
)
stale_readme, n_sub = stale_pat.subn(r'\1pass\2', readme_src, count=1)
if n_sub != 1:
    raise SystemExit(f"failed to plant stale-status-table in README.md (subs={n_sub})")
p_stale_readme.write_text(stale_readme, encoding="utf-8")
PY

ACTIVE_GATES="${GATES_SRC}"
ACTIVE_README="${README_SRC}"
PLANT_TAG=""
PLANT_GATE="GATE-GAUNT-01"
if e2e_plant "pass-without-control"; then
  ACTIVE_GATES="${PLANT_NO_CTRL}"
  PLANT_TAG="pass-without-control:"
elif e2e_plant "self-certified"; then
  ACTIVE_GATES="${PLANT_SELF_CERT}"
  PLANT_TAG="self-certified:"
elif e2e_plant "duplicate-id"; then
  ACTIVE_GATES="${PLANT_DUP}"
  PLANT_TAG="duplicate-id:"
elif e2e_plant "missing-kill-fallback"; then
  ACTIVE_GATES="${PLANT_NO_FALLBACK}"
  PLANT_TAG="missing-kill-fallback:"
elif e2e_plant "stale-status-table"; then
  ACTIVE_README="${PLANT_STALE_README}"
  PLANT_TAG="stale-status-table:"
  PLANT_GATE="GATE-GAUNT-10"
fi

# ---------------------------------------------------------------------------
# Step 1: Deterministic Augur register, contract, controls & status audit
# ---------------------------------------------------------------------------
e2e_step "augur_register_audit" "Audit 42 §25.27 Augur rows, 15 late pointers, contract declarations, and status digest"

AUDIT_PY="${SCRATCH}/audit_augur.py"
cat > "${AUDIT_PY}" <<'PY'
import hashlib
import re
import sys
import tomllib
from pathlib import Path

gates_path = Path(sys.argv[1])
controls_path = Path(sys.argv[2])
contract_path = Path(sys.argv[3])
readme_path = Path(sys.argv[4])
report_out = Path(sys.argv[5])

gates_doc = tomllib.loads(gates_path.read_text(encoding="utf-8"))
controls_doc = tomllib.loads(controls_path.read_text(encoding="utf-8"))
contract_doc = tomllib.loads(contract_path.read_text(encoding="utf-8"))
readme_text = readme_path.read_text(encoding="utf-8")

augur_gates = [f"GATE-AUGUR-{i:02d}" for i in range(1, 25)]
augur_kills = [
    "KILL-AUGUR-TIE",
    "KILL-AUGUR-FALSECERT",
    "KILL-AUGUR-REGION",
    "KILL-AUGUR-CUTS",
    "KILL-AUGUR-REUSE",
    "KILL-AUGUR-SEPARATE",
    "KILL-AUGUR-ALIAS",
    "KILL-AUGUR-PROBE",
    "KILL-AUGUR-DOMINANCE",
    "KILL-AUGUR-LABELS",
    "KILL-AUGUR-TRANSPORT",
    "KILL-AUGUR-FACILITY",
    "KILL-AUGUR-PHASE",
    "KILL-AUGUR-SYMEVENT",
    "KILL-SYNTH-CODESIGN",
    "KILL-SYNTH-TRAJOPT",
    "KILL-SYNTH-LINKAGE",
    "KILL-SYNTH-CONT",
]
late_gates = [f"GATE-AUGUR-{i:02d}" for i in range(25, 36)]
late_kills = [
    "KILL-COUPLING",
    "KILL-AUGUR-BRACKET",
    "KILL-SYNTH-REGRESSOR",
    "KILL-WEAKVAR",
]
carrier_g1_gates = {
    "GATE-AUGUR-08",
    "GATE-AUGUR-17",
    "GATE-AUGUR-18",
    "GATE-AUGUR-21",
    "GATE-AUGUR-22",
}
expected_claims = {
    "GATE-AUGUR-01": "known-answer",
    "GATE-AUGUR-02": "known-answer",
    "GATE-AUGUR-03": "known-answer",
    "GATE-AUGUR-04": "known-answer",
    "GATE-AUGUR-05": "proof",
    "GATE-AUGUR-06": "proof",
    "GATE-AUGUR-07": "design-comparison",
    "GATE-AUGUR-08": "known-answer",
    "GATE-AUGUR-09": "known-answer",
    "GATE-AUGUR-10": "known-answer",
    "GATE-AUGUR-11": "design-comparison",
    "GATE-AUGUR-12": "known-answer",
    "GATE-AUGUR-13": "design-comparison",
    "GATE-AUGUR-14": "performance",
    "GATE-AUGUR-15": "parity",
    "GATE-AUGUR-16": "design-comparison",
    "GATE-AUGUR-17": "known-answer",
    "GATE-AUGUR-18": "design-comparison",
    "GATE-AUGUR-19": "known-answer",
    "GATE-AUGUR-20": "known-answer",
    "GATE-AUGUR-21": "known-answer",
    "GATE-AUGUR-22": "known-answer",
    "GATE-AUGUR-23": "design-comparison",
    "GATE-AUGUR-24": "design-comparison",
}
expected_parts = {
    "GATE-AUGUR-06": ["M1", "M3"],
    "GATE-AUGUR-09": ["M3", "M4"],
    "GATE-AUGUR-14": ["M3", "M4"],
}
strata_needles = {
    "GATE-AUGUR-02": "stance",
    "GATE-AUGUR-03": "docking",
    "GATE-AUGUR-10": "alias",
}
valid_tier_re = re.compile(r"^G[0-5]:(host|auditor|referee|cuda|metal)$")

all_42 = set(augur_gates) | set(augur_kills)
all_late = set(late_gates) | set(late_kills)

by_id = {}
counts = {}
errors = []
for row in gates_doc.get("gate", []):
    gid = row.get("id", "")
    counts[gid] = counts.get(gid, 0) + 1
    if gid in all_42 or gid in all_late:
        if counts[gid] > 1:
            errors.append(f"duplicate-id: record={gid} field=id count={counts[gid]}")
        else:
            by_id[gid] = row

for gid in augur_gates + augur_kills:
    if gid not in by_id:
        errors.append(f"missing-row: record={gid} field=id absent from gates.toml")

for lid in late_gates + late_kills:
    if lid not in by_id:
        errors.append(f"late-pointer-missing: record={lid} field=id absent from gates.toml")

# Reverse control map from controls.toml
ctrl_by_gate = {}
for ctrl in controls_doc.get("control", []):
    cid = ctrl.get("id", "")
    for gid in ctrl.get("gate", []):
        ctrl_by_gate.setdefault(gid, set()).add(cid)

decl_by_id = {}
for d in contract_doc.get("gate", []):
    if d.get("role") == "owner":
        gid = d.get("id", "")
        if gid in decl_by_id:
            errors.append(f"duplicate-owner-decl: record={gid} field=role")
        decl_by_id[gid] = d

lines = []
for gid in augur_gates:
    row = by_id.get(gid)
    if not row:
        continue
    claim = row.get("claim", "")
    if claim != expected_claims[gid]:
        errors.append(f"claim-mismatch: record={gid} field=claim got={claim} want={expected_claims[gid]}")
    parts = row.get("part", [])
    part_ms = [p.get("milestone", "") for p in parts]
    if gid in expected_parts and part_ms != expected_parts[gid]:
        errors.append(f"milestone-parts-mismatch: record={gid} field=part got={part_ms} want={expected_parts[gid]}")

    ctrls = row.get("controls", [])
    expected_ctrls = ctrl_by_gate.get(gid, set())
    if set(ctrls) != expected_ctrls:
        errors.append(
            f"controls-mismatch: record={gid} field=controls got={sorted(ctrls)} want={sorted(expected_ctrls)}"
        )

    for p in parts:
        st = p.get("status", "not-run")
        rec = p.get("recorded", {}) or {}
        if st == "pass":
            if not ctrls:
                errors.append(f"pass-without-control: record={gid} field=controls status=pass controls=[]")
            sess = (rec.get("session") or "").strip()
            impl = (rec.get("implemented_by") or "").strip()
            if sess and sess == impl:
                errors.append(
                    f"self-certified: record={gid} field=recorded session={sess} equals implemented_by"
                )
        elif st != "not-run":
            errors.append(f"unexpected-initial-status: record={gid} field=part.status got={st}")

    tiers = row.get("tier", [])
    if not tiers or "unassigned" in tiers:
        errors.append(f"unassigned-tier: record={gid} field=tier got={tiers}")
    else:
        for tok in tiers:
            if not valid_tier_re.match(tok):
                errors.append(f"invalid-tier-spec: record={gid} field=tier token={tok}")
            elif gid in carrier_g1_gates and not tok.startswith("G1:"):
                errors.append(f"carrier-tier-not-g1: record={gid} field=tier token={tok}")

    decl = decl_by_id.get(gid)
    carriers = []
    if not decl:
        errors.append(f"missing-owner-decl: record={gid} field=gate")
    else:
        carriers = decl.get("measured_by", [])
        if decl.get("claim") != claim:
            errors.append(f"decl-claim-mismatch: record={gid} field=claim")
        if not (decl.get("criterion") or "").strip():
            errors.append(f"decl-missing-criterion: record={gid} field=criterion")
        if gid == "GATE-AUGUR-07":
            notes = decl.get("notes", "")
            if "Performance" not in notes or "design-comparison" not in notes:
                errors.append(f"missing-reconciliation-note: record={gid} field=notes")
        if gid == "GATE-AUGUR-09":
            notes = decl.get("notes", "")
            if "PILOT-C-32" not in notes or "N25b-11" not in notes:
                errors.append(f"missing-reconciliation-note: record={gid} field=notes")
        if gid in strata_needles:
            sf = (decl.get("strata_fixture") or "").lower()
            if strata_needles[gid] not in sf:
                errors.append(f"missing-strata-fixture: record={gid} field=strata_fixture")

    status_label = parts[0].get("status", "not-run") if parts else "not-run"
    lines.append(
        f"ROW\t{gid}\t{claim}\t{row.get('milestone', '')}\t{status_label}\t{len(ctrls)}\t{','.join(carriers)}"
    )

for kid in augur_kills:
    row = by_id.get(kid)
    if not row:
        continue
    if row.get("kind") != "kill":
        errors.append(f"wrong-kind: record={kid} field=kind got={row.get('kind')}")
    if not (row.get("trigger") or "").strip():
        errors.append(f"missing-kill-trigger: record={kid} field=trigger")
    if not (row.get("fallback") or "").strip():
        errors.append(f"missing-kill-fallback: record={kid} field=fallback empty")
    decided = (row.get("decided") or "").strip()
    if not decided:
        errors.append(f"missing-kill-decided: record={kid} field=decided")
    lines.append(f"ROW\t{kid}\tkill\t{decided}\tnot-fired\t0\tledger")

# Digest the committed honest-status block in README.md and confirm no Augur row is passed.
m = re.search(r"<!-- status:begin -->(.*?)<!-- status:end -->", readme_text, re.S)
if not m:
    errors.append("missing-status-block: record=README.md field=status-markers")
    status_digest = "missing"
else:
    block = m.group(1)
    status_digest = hashlib.sha256(block.encode("utf-8")).hexdigest()
    for gid in augur_gates + augur_kills:
        if re.search(r"\|\s*" + re.escape(gid) + r"(?:\s*✖)?\s*\|[^|\n]*\|[^|\n]*\|\s*pass\s*\|", block):
            errors.append(f"status-table-passed: record={gid} field=README.md")

lines.append(f"META\tstatus_digest\t{status_digest}\t{len(augur_gates) + len(augur_kills)}\t{len(late_gates) + len(late_kills)}\t{len(errors)}")
report_out.write_text("\n".join(lines) + "\n", encoding="utf-8")

if errors:
    for e in errors:
        print(e, file=sys.stderr)
    sys.exit(1)

print(
    f"augur_audit ok: 24 gates + 18 kills = 42 rows, 15 late pointers, status_digest={status_digest[:16]}"
)
PY

REPORT_TSV="${SCRATCH}/augur_report.tsv"
e2e_cmd --name "audit_augur_register" --expect-exit "0,1" -- \
  python3 "${AUDIT_PY}" "${ACTIVE_GATES}" "${CONTROLS_SRC}" "${CONTRACT_SRC}" "${ACTIVE_README}" "${REPORT_TSV}"
AUDIT_EXIT="${E2E_LAST_EXIT}"
if [ "${AUDIT_EXIT}" != "0" ] && [ -f "${E2E_LAST_STDERR}" ]; then
  cat "${E2E_LAST_STDERR}" >&2
fi
e2e_assert_eq "${PLANT_TAG}augur_audit_exit" "${AUDIT_EXIT}" "0" --gate "${PLANT_GATE}"

ROWS_CHECKED=0
LATE_CHECKED=0
STATUS_DIGEST="unknown"
FAILURES=0
if [ "${AUDIT_EXIT}" != "0" ]; then
  FAILURES=1
fi

if [ -f "${REPORT_TSV}" ]; then
  while IFS=$'\t' read -r kind rid f1 f2 f3 f4 f5; do
    if [ "${kind}" = "ROW" ]; then
      ROWS_CHECKED=$((ROWS_CHECKED + 1))
      printf 'augur_row id=%s claim=%s milestone=%s status=%s controls=%s carriers=%s\n' \
        "${rid}" "${f1}" "${f2}" "${f3}" "${f4}" "${f5}"
      e2e_metric "row_${rid}_controls" "${f4}" "controls" --observe
    elif [ "${kind}" = "META" ] && [ "${rid}" = "status_digest" ]; then
      STATUS_DIGEST="${f1}"
      LATE_CHECKED="${f3}"
      printf 'augur_status_table digest=%s rows=%s late_pointers=%s errors=%s\n' \
        "${STATUS_DIGEST}" "${f2}" "${LATE_CHECKED}" "${f4}"
    fi
  done < "${REPORT_TSV}"
fi

# ---------------------------------------------------------------------------
# Step 2: Live Rust G0 suite + cargo xtask check-generated (non-plant live mode)
# ---------------------------------------------------------------------------
if [ -z "${FROB_N25D41_BUILD_FREE:-}" ] && [ -z "${PLANT_TAG}" ]; then
  e2e_step "g0_augur_gates_and_generated" "Run g0_laws registry::augur_gates and xtask check-generated"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n25d-41-${E2E_RUN_ID}"
  CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
  mkdir -p "${CARGO_DIR}"

  e2e_cmd --name "cargo_test_g0_augur_gates" --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test g0_laws -- registry::augur_gates
  e2e_assert_eq "g0_augur_gates_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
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
# Step 3: Five planted defects on scratch copies (normal mode only)
# ---------------------------------------------------------------------------
DEFECTS_CAUGHT=0
if [ -z "${PLANT_TAG}" ]; then
  e2e_step "negative_controls" "Verify all five planted registry and status-table defects are refused with offending record and field"

  _check_augur_plant() {
    local name="$1"
    local gates_file="$2"
    local readme_file="$3"
    local gate_id="$4"
    local code_needle="$5"
    local record_needle="$6"
    local field_needle="$7"

    e2e_expect_caught "${name}" --gate "${gate_id}" -- \
      python3 "${AUDIT_PY}" "${gates_file}" "${CONTROLS_SRC}" "${CONTRACT_SRC}" "${readme_file}" "${SCRATCH}/${name}.tsv"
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

  _check_augur_plant "plant_pass_without_control" "${PLANT_NO_CTRL}" "${README_SRC}" "GATE-GAUNT-01" "pass-without-control" "GATE-AUGUR-01" "field=controls"
  _check_augur_plant "plant_self_certified" "${PLANT_SELF_CERT}" "${README_SRC}" "GATE-GAUNT-01" "self-certified" "GATE-AUGUR-02" "field=recorded"
  _check_augur_plant "plant_duplicate_id" "${PLANT_DUP}" "${README_SRC}" "GATE-GAUNT-01" "duplicate-id" "GATE-AUGUR-01" "field=id"
  _check_augur_plant "plant_missing_kill_fallback" "${PLANT_NO_FALLBACK}" "${README_SRC}" "GATE-GAUNT-01" "missing-kill-fallback" "KILL-AUGUR-TIE" "field=fallback"
  _check_augur_plant "plant_stale_status_table" "${GATES_SRC}" "${PLANT_STALE_README}" "GATE-GAUNT-10" "status-table-passed" "GATE-AUGUR-01" "field=README.md"
fi

if [ -z "${PLANT_TAG}" ]; then
  e2e_metric "rows_checked" "${ROWS_CHECKED}" "rows" "==" "42" --gate "GATE-GAUNT-01"
  e2e_metric "late_pointers_checked" "${LATE_CHECKED}" "rows" "==" "15" --gate "GATE-GAUNT-01"
  e2e_metric "defects_caught" "${DEFECTS_CAUGHT}" "defects" "==" "5" --gate "GATE-GAUNT-01"
  e2e_metric "failures" "${FAILURES}" "failures" "==" "0" --gate "GATE-GAUNT-01"
else
  e2e_metric "rows_checked" "${ROWS_CHECKED}" "rows" --observe
  e2e_metric "late_pointers_checked" "${LATE_CHECKED}" "rows" --observe
  e2e_metric "defects_caught" "${DEFECTS_CAUGHT}" "defects" --observe
  e2e_metric "${PLANT_TAG}failures" "${FAILURES}" "failures" "==" "0" --gate "${PLANT_GATE}"
fi
printf 'summary rows_checked=%d late_pointers=%d defects_caught=%d failures=%d status_digest=%s\n' \
  "${ROWS_CHECKED}" "${LATE_CHECKED}" "${DEFECTS_CAUGHT}" "${FAILURES}" "${STATUS_DIGEST}"
