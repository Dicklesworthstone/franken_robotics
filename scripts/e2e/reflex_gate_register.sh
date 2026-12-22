#!/usr/bin/env bash
# e2e: bead=N22c-49 milestone=M1 labels=reflex,registry gates=GATE-GAUNT-01,GATE-GAUNT-10 seed=1 needs=cpu plants=no-control,pass-with-targets,threshold-edit,duplicate-id,stale-status-table
#
# End-to-end verification of the Reflex chapter gate and kill-gate register (N22c-49,
# §22.18, §22.20-§22.25, §40.1, §40.3, §40.4, §40.7, §40.8):
#   1. Audits all 23 Reflex convergence gates (GATE-REFLEX-01..11, GATE-GAIT-01..05,
#      GATE-SHIELD-01..07) and 12 Reflex kill gates (KILL-BASELINE, KILL-RESIDUAL,
#      KILL-MPC, KILL-GAIT, KILL-SKILL, KILL-ENERGY, KILL-SHIELD, KILL-TUBE,
#      KILL-SOILLIFT, KILL-MPCRECORD, KILL-FREEPERIOD, KILL-STRIDESEQ), bidirectional
#      controls.toml + seed_map.toml links (21 CX-234..245, CX-513..521 + 6 gate
#      obligations), owner declarations across frob-control / frob-gait / frob-shield,
#      KILL-SHIELD scope_kind="morphology", README/STATUS honest status tables (no
#      Reflex gate printed as passed without a receipt), and deterministic canonical digest.
#   2. Unless FROB_N22C49_BUILD_FREE=1 (fast self-test mode), runs live cargo checks:
#        - cargo test -p frob-conformance --test gates_reflex
#        - cargo run -p frob-conformance --example validate_register -- --file <gates.toml>
#        - env -u FROB_MILESTONE cargo run -p xtask -- check-generated --root "${E2E_REPO_ROOT}" --json
#   3. Exercises all 5 planted negative controls on isolated scratch copies (never touching
#      the live checkout):
#        - no-control          (GATE-GAUNT-01): strip controls from GATE-REFLEX-01
#        - pass-with-targets   (GATE-GAUNT-01): GATE-REFLEX-02 pass with "at least" target text
#        - threshold-edit      (GATE-GAUNT-01): edit GATE-REFLEX-03 criterion after measurement
#        - duplicate-id        (GATE-GAUNT-01): duplicate GATE-REFLEX-01 record
#        - stale-status-table  (GATE-GAUNT-10): corrupt GATE-REFLEX-01 README status cell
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

e2e_init "reflex_gate_register" "N22c-49"
e2e_gate "GATE-GAUNT-01" "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] reflex_gate_register.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

SCRATCH="${E2E_WORK_DIR}/reflex_scratch"
mkdir -p "${SCRATCH}"

AUDIT_PY="${SCRATCH}/reflex_audit.py"
cat > "${AUDIT_PY}" <<'PY'
import hashlib, json, pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
gates_path = pathlib.Path(sys.argv[2])
live_root = pathlib.Path(sys.argv[3])
report_tsv = pathlib.Path(sys.argv[4])

REFLEX_GATES = [
    *(f"GATE-REFLEX-{i:02d}" for i in range(1, 12)),
    *(f"GATE-GAIT-{i:02d}" for i in range(1, 6)),
    *(f"GATE-SHIELD-{i:02d}" for i in range(1, 8)),
]
REFLEX_KILLS = [
    "KILL-BASELINE", "KILL-RESIDUAL", "KILL-MPC", "KILL-GAIT",
    "KILL-SKILL", "KILL-ENERGY", "KILL-SHIELD", "KILL-TUBE",
    "KILL-SOILLIFT", "KILL-MPCRECORD", "KILL-FREEPERIOD", "KILL-STRIDESEQ",
]
REFLEX_CXS = [
    *(f"CX-{i}" for i in range(234, 246)),
    *(f"CX-{i}" for i in range(513, 522)),
]
OWNER_CRATES = {
    **{f"GATE-REFLEX-{i:02d}": "frob-control" for i in range(1, 12)},
    **{f"GATE-GAIT-{i:02d}": "frob-gait" for i in range(1, 6)},
    **{f"GATE-SHIELD-{i:02d}": "frob-shield" for i in range(1, 8)},
}
TARGET_WORDS = ("at least", "at most", "target", "not-run", "not run", "tbd", "todo")

gates_doc = tomllib.loads(gates_path.read_text(encoding="utf-8"))
gate_rows = gates_doc.get("gate", [])
amendments = gates_doc.get("amendment", [])

controls = tomllib.loads(
    (root / "crates/frob-conformance/registry/controls.toml").read_text(encoding="utf-8")
).get("control", [])
seed_map = tomllib.loads(
    (root / "crates/frob-conformance/registry/seed_map.toml").read_text(encoding="utf-8")
).get("entry", [])

owner_decls = {}
for crate in ("frob-control", "frob-gait", "frob-shield"):
    cdoc = tomllib.loads((root / "crates" / crate / "contract.toml").read_text(encoding="utf-8"))
    for d in cdoc.get("gate", []):
        if d.get("role") == "owner":
            owner_decls.setdefault(d["id"], []).append((crate, d))

baseline_criteria = {}
for crate in ("frob-control", "frob-gait", "frob-shield"):
    cdoc = tomllib.loads((live_root / "crates" / crate / "contract.toml").read_text(encoding="utf-8"))
    for d in cdoc.get("gate", []):
        if d.get("role") == "owner":
            baseline_criteria[d["id"]] = (d.get("criterion") or "").strip()

errors = []
id_counts = {}
rows_by_id = {}
for g in gate_rows:
    gid = g.get("id", "")
    id_counts[gid] = id_counts.get(gid, 0) + 1
    rows_by_id.setdefault(gid, []).append(g)

for ident in REFLEX_GATES + REFLEX_KILLS:
    cnt = id_counts.get(ident, 0)
    if cnt == 0:
        errors.append(f"missing-row record={ident} field=id detail=absent")
    elif cnt > 1:
        errors.append(f"duplicate-id record={ident} field=id detail=count={cnt}")

ctrls_by_gate = {}
for c in controls:
    for gid in c.get("gate", []):
        ctrls_by_gate.setdefault(gid, set()).add(c["id"])

tsv_lines = []
status_counts = {}
for gid in REFLEX_GATES:
    if gid not in rows_by_id:
        continue
    row = rows_by_id[gid][0]
    if row.get("kind") != "convergence":
        errors.append(f"wrong-kind record={gid} field=kind detail={row.get('kind')}")
    if not row.get("claim"):
        errors.append(f"missing-claim record={gid} field=claim detail=empty")
    row_ctrls = set(row.get("controls", []))
    reg_ctrls = ctrls_by_gate.get(gid, set())
    if not row_ctrls:
        errors.append(f"missing-controls record={gid} field=controls detail=empty")
    elif row_ctrls != reg_ctrls:
        errors.append(f"controls-mismatch record={gid} field=controls detail=row={sorted(row_ctrls)},reg={sorted(reg_ctrls)}")
    tiers = row.get("tier", [])
    if not tiers or any(t == "unassigned" for t in tiers):
        errors.append(f"unassigned-tier record={gid} field=tier detail={tiers}")

    parts = row.get("part", [])
    if not parts:
        errors.append(f"missing-part record={gid} field=part detail=empty")
    measured_parts = []
    for pidx, p in enumerate(parts):
        st = p.get("status", "not-run")
        status_counts[st] = status_counts.get(st, 0) + 1
        if st != "not-run":
            measured_parts.append(p)
        if st == "pass":
            meas = (p.get("measured") or "").strip()
            if not meas:
                errors.append(f"pass-without-measured record={gid} field=measured detail=part[{pidx}]")
            elif any(w in meas.lower() for w in TARGET_WORDS):
                errors.append(f"pass-with-targets record={gid} field=measured detail={meas}")
            if not (p.get("receipt") or "").strip() and not p.get("evidence"):
                errors.append(f"pass-without-receipt record={gid} field=receipt detail=part[{pidx}]")

    decls = owner_decls.get(gid, [])
    if len(decls) != 1:
        errors.append(f"owner-declaration-count record={gid} field=contract detail=owners={len(decls)}")
    else:
        crate, decl = decls[0]
        if crate != OWNER_CRATES[gid]:
            errors.append(f"owner-crate-mismatch record={gid} field=contract detail={crate}!={OWNER_CRATES[gid]}")
        crit = (decl.get("criterion") or "").strip()
        if not crit:
            errors.append(f"decl-missing-criterion record={gid} field=criterion detail=empty")
        if measured_parts and crit != baseline_criteria.get(gid, ""):
            ok_amend = False
            for a in amendments:
                if a.get("gate") == gid and a.get("field") == "threshold" and (a.get("date") or "").strip():
                    ad = a["date"].strip()
                    if all(((mp.get("recorded") or {}).get("date") or "").strip() and ad <= (mp.get("recorded") or {}).get("date", "").strip() for mp in measured_parts):
                        ok_amend = True
                        break
            if not ok_amend:
                errors.append(f"threshold-edit-without-amendment record={gid} field=criterion detail=edited_after_measurement")

    p0_status = parts[0].get("status", "not-run") if parts else "missing"
    tsv_lines.append(f"ROW\t{gid}\t{row.get('claim','')}\t{row.get('milestone','')}\t{p0_status}\t{len(row_ctrls)}")

for kid in REFLEX_KILLS:
    if kid not in rows_by_id:
        continue
    row = rows_by_id[kid][0]
    if row.get("kind") != "kill":
        errors.append(f"wrong-kind record={kid} field=kind detail={row.get('kind')}")
    if not (row.get("trigger") or "").strip():
        errors.append(f"missing-kill-trigger record={kid} field=trigger detail=empty")
    if not (row.get("fallback") or "").strip():
        errors.append(f"missing-kill-fallback record={kid} field=fallback detail=empty")
    if not (row.get("decided") or "").strip():
        errors.append(f"missing-kill-decided record={kid} field=decided detail=empty")
    if kid == "KILL-SHIELD" and row.get("scope_kind") != "morphology":
        errors.append(f"kill-scope-kind-mismatch record={kid} field=scope_kind detail={row.get('scope_kind')}")
    tsv_lines.append(f"ROW\t{kid}\tkill\t{row.get('decided','')}\tnot-fired\t0")

mapped_seeds = {e.get("seed") for e in seed_map}
for cx in REFLEX_CXS:
    if cx not in mapped_seeds:
        errors.append(f"missing-seed-map record={cx} field=seed_map detail=absent")

readme_text = (root / "README.md").read_text(encoding="utf-8")
status_text = (root / "docs/release/STATUS.md").read_text(encoding="utf-8")
for doc_name, doc_text, cols_pat in (
    ("README.md", readme_text, r"^\|\s*{gid}\s*\|[^|\n]*\|[^|\n]*\|\s*([^|\n]+?)\s*\|[^|\n]*\|\s*([^|\n]+?)\s*\|"),
    ("STATUS.md", status_text, r"^\|\s*{gid}\s*\|[^|\n]*\|\s*([^|\n]+?)\s*\|[^|\n]*\|\s*([^|\n]+?)\s*\|"),
):
    for gid in REFLEX_GATES:
        matches = list(re.finditer(cols_pat.format(gid=re.escape(gid)), doc_text, re.MULTILINE))
        if not matches:
            errors.append(f"stale-status-table record={gid} field={doc_name} detail=missing_row")
            continue
        row = rows_by_id.get(gid, [{}])[0]
        parts = row.get("part", [])
        all_not_run = all(p.get("status", "not-run") == "not-run" for p in parts)
        for m in matches:
            col_status = m.group(1).strip()
            col_ctrls = m.group(2).strip()
            if all_not_run and col_status != "open":
                errors.append(f"stale-status-table record={gid} field={doc_name} detail=status={col_status}")
            if col_status == "pass" and not any((p.get("receipt") or "").strip() for p in parts):
                errors.append(f"stale-status-table record={gid} field={doc_name} detail=pass_without_receipt")
            if "none registered" in col_ctrls:
                errors.append(f"stale-status-table record={gid} field={doc_name} detail=none_registered")

counts_str = ",".join(f"{k}:{v}" for k, v in sorted(status_counts.items()))
digest = hashlib.sha256("\n".join(tsv_lines).encode("utf-8")).hexdigest()
tsv_lines.append(f"META\tstatus_digest\t{digest}\t{len(REFLEX_GATES)}\t{len(REFLEX_KILLS)}\t{counts_str}\t{len(errors)}")
report_tsv.write_text("\n".join(tsv_lines) + "\n", encoding="utf-8")

if errors:
    for e in errors:
        print(e, file=sys.stderr)
    sys.exit(1)

print(
    f"reflex_audit ok: 23 gates + 12 kills = 35 rows, status_counts=({counts_str}), status_digest={digest[:16]}"
)
PY

PLANT_HELPER="${SCRATCH}/apply_plant.py"
cat > "${PLANT_HELPER}" <<'PY'
import pathlib, re, sys

plant = sys.argv[1]
scratch = pathlib.Path(sys.argv[2])
gates_p = scratch / "registries/gates.toml"
txt = gates_p.read_text(encoding="utf-8")

if plant == "no-control":
    old = 'id = "GATE-REFLEX-01"\n'
    idx = txt.index(old)
    end = txt.index("\n[[gate]]", idx + len(old))
    block = txt[idx:end]
    new_block = re.sub(r'controls = \[[^\]]*\]', 'controls = []', block, count=1)
    assert new_block != block
    gates_p.write_text(txt[:idx] + new_block + txt[end:], encoding="utf-8")
elif plant == "pass-with-targets":
    old = 'id = "GATE-REFLEX-02"\n'
    idx = txt.index(old)
    end = txt.index("\n[[gate]]", idx + len(old))
    block = txt[idx:end]
    new_block = block.replace('status = "not-run"', 'status = "pass"', 1).replace(
        'measured = ""',
        'measured = "at least 80% of corpus designs traverse 5 m"',
        1,
    )
    assert new_block != block
    gates_p.write_text(txt[:idx] + new_block + txt[end:], encoding="utf-8")
elif plant == "threshold-edit":
    old = 'id = "GATE-REFLEX-03"\n'
    idx = txt.index(old)
    end = txt.index("\n[[gate]]", idx + len(old))
    block = txt[idx:end]
    new_block = block.replace('status = "not-run"', 'status = "pass"', 1).replace(
        'measured = ""',
        'measured = "chi2 p=0.42; flat-trot drift 1.3% (gauge); null-space dim 4"',
        1,
    ).replace(
        'recorded = { date = "", session = "", implemented_by = "" }',
        'commit = "01234567"\ncommand = "scripts/e2e/control_estimate.sh"\nreceipt = "blake3:0123456789abcdef"\nrecorded = { date = "2026-12-20", session = "verifier-s", implemented_by = "author-s" }',
        1,
    )
    assert new_block != block
    gates_p.write_text(txt[:idx] + new_block + txt[end:], encoding="utf-8")
    cpath = scratch / "crates/frob-control/contract.toml"
    ct = cpath.read_text(encoding="utf-8")
    target = "position drift under 2% of distance on a flat trot"
    assert target in ct
    cpath.write_text(ct.replace(target, "position drift under 5% of distance on a flat trot", 1), encoding="utf-8")
elif plant == "duplicate-id":
    dup = (
        '\n[[gate]]\nid = "GATE-REFLEX-01"\nkind = "convergence"\nclaim = "known-answer"\n'
        'claim_id = "GATE-REFLEX-01"\nsection = "22.18"\nthreshold = "Planted duplicate"\n'
        'milestone = "M1"\ntier = ["G1:referee"]\ncontrols = ["NC-2597"]\n\n'
        '[[gate.part]]\nmilestone = "M1"\nscope = "referee"\nstatus = "not-run"\n'
        'measured = ""\nevidence = []\nrecorded = { date = "", session = "", implemented_by = "" }\n'
    )
    gates_p.write_text(txt + dup, encoding="utf-8")
elif plant == "stale-status-table":
    rp = scratch / "README.md"
    rt = rp.read_text(encoding="utf-8")
    pat = r'(\|\s*GATE-REFLEX-01\s*\|[^|\n]*\|[^|\n]*\|\s*)open(\s*\|)'
    new_rt, n = re.subn(pat, r'\1pass\2', rt, count=1)
    assert n == 1, "failed to mutate GATE-REFLEX-01 status cell in README.md"
    rp.write_text(new_rt, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant {plant}")
PY

stage_scratch() {
  local dest="$1"
  local reg_src="${FROB_REGISTRIES_ROOT:-${E2E_REPO_ROOT}/registries}"
  mkdir -p "${dest}/registries" "${dest}/crates/frob-conformance/registry" \
           "${dest}/crates/frob-control" "${dest}/crates/frob-gait" "${dest}/crates/frob-shield" \
           "${dest}/docs/release" "${dest}/docs/delivery/register" "${dest}/docs/registers"
  cp "${reg_src}/gates.toml" "${dest}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" "${dest}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/seed_map.toml" "${dest}/crates/frob-conformance/registry/seed_map.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-control/contract.toml" "${dest}/crates/frob-control/contract.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-gait/contract.toml" "${dest}/crates/frob-gait/contract.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-shield/contract.toml" "${dest}/crates/frob-shield/contract.toml"
  cp "${E2E_REPO_ROOT}/README.md" "${dest}/README.md"
  cp "${E2E_REPO_ROOT}/docs/release/STATUS.md" "${dest}/docs/release/STATUS.md"
  cp "${E2E_REPO_ROOT}/docs/delivery/register/REGISTER.md" "${dest}/docs/delivery/register/REGISTER.md"
  cp "${E2E_REPO_ROOT}/docs/registers/CONTROLS.md" "${dest}/docs/registers/CONTROLS.md"
}

ACTIVE_ROOT="${E2E_REPO_ROOT}"
PLANT_TAG=""
PLANT_GATE="GATE-GAUNT-01"
if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  e2e_registries_scratch
  PLANT_TAG="${E2E_PLANT_FAILURE}:"
  if [ "${E2E_PLANT_FAILURE}" = "stale-status-table" ]; then
    PLANT_GATE="GATE-GAUNT-10"
  fi
  ACTIVE_ROOT="${SCRATCH}/plant_${E2E_PLANT_FAILURE}"
  stage_scratch "${ACTIVE_ROOT}"
  python3 -I -B "${PLANT_HELPER}" "${E2E_PLANT_FAILURE}" "${ACTIVE_ROOT}"
fi

# ---------------------------------------------------------------------------
# Step 1: Audit 23 Reflex gates, 12 kill gates, 27 controls, 3 crate contracts,
#         and honest status tables (determinism checked on happy path)
# ---------------------------------------------------------------------------
e2e_step "audit_reflex_register" "Audit 23 Reflex gates, 12 kill gates, controls, contracts, and status tables"
REPORT_TSV="${SCRATCH}/reflex_report.tsv"
e2e_cmd --name "audit_reflex_register" --expect-exit "0,1" -- \
  python3 -I -B "${AUDIT_PY}" \
  "${ACTIVE_ROOT}" "${ACTIVE_ROOT}/registries/gates.toml" "${E2E_REPO_ROOT}" "${REPORT_TSV}"
AUDIT_EXIT="${E2E_LAST_EXIT}"
if [ "${AUDIT_EXIT}" != "0" ] && [ -f "${E2E_LAST_STDERR}" ]; then
  cat "${E2E_LAST_STDERR}" >&2
fi
e2e_assert_eq "${PLANT_TAG}reflex_audit_exit" "${AUDIT_EXIT}" "0" --gate "${PLANT_GATE}"

if [ -z "${PLANT_TAG}" ]; then
  AUDIT_OUT_OK="0"
  if [ -s "${E2E_LAST_STDOUT}" ] && grep -F "reflex_audit ok:" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
    AUDIT_OUT_OK="1"
  fi
  e2e_assert_eq "reflex_audit_verified_output" "${AUDIT_OUT_OK}" "1" --gate "GATE-GAUNT-01"

  # Determinism check: second pass produces byte-identical TSV report.
  REPORT_TSV_2="${SCRATCH}/reflex_report_2.tsv"
  e2e_cmd --name "audit_reflex_determinism" --expect-exit "0" -- \
    python3 -I -B "${AUDIT_PY}" \
    "${ACTIVE_ROOT}" "${ACTIVE_ROOT}/registries/gates.toml" "${E2E_REPO_ROOT}" "${REPORT_TSV_2}"
  DET_EQ="0"
  if cmp -s "${REPORT_TSV}" "${REPORT_TSV_2}"; then
    DET_EQ="1"
  fi
  e2e_assert_eq "reflex_audit_deterministic" "${DET_EQ}" "1" --gate "GATE-GAUNT-01"
fi

GATES_CHECKED=0
KILLS_CHECKED=0
STATUS_DIGEST="unknown"
STATUS_COUNTS="unknown"
FAILURES=0
if [ "${AUDIT_EXIT}" != "0" ]; then
  FAILURES=1
fi

if [ -f "${REPORT_TSV}" ]; then
  while IFS=$'\t' read -r kind rid f1 f2 f3 f4 f5; do
    if [ "${kind}" = "ROW" ]; then
      if [ "${f1}" = "kill" ]; then
        KILLS_CHECKED=$((KILLS_CHECKED + 1))
      else
        GATES_CHECKED=$((GATES_CHECKED + 1))
      fi
      printf 'reflex_row gate=%s claim=%s milestone=%s status=%s controls=%s\n' \
        "${rid}" "${f1}" "${f2}" "${f3}" "${f4}"
      e2e_metric "row_${rid}_controls" "${f4}" "controls" --observe
    elif [ "${kind}" = "META" ] && [ "${rid}" = "status_digest" ]; then
      STATUS_DIGEST="${f1}"
      STATUS_COUNTS="${f4}"
      printf 'reflex_status_summary digest=%s gates=%s kills=%s counts=%s errors=%s\n' \
        "${STATUS_DIGEST}" "${f2}" "${f3}" "${STATUS_COUNTS}" "${f5}"
    fi
  done < "${REPORT_TSV}"
fi

# ---------------------------------------------------------------------------
# Step 2: Live Rust gates_reflex suite, validate_register, xtask check-generated
# ---------------------------------------------------------------------------
if [ -z "${FROB_N22C49_BUILD_FREE:-}" ] && [ -z "${PLANT_TAG}" ]; then
  e2e_step "cargo_gates_reflex_and_generated" "Run gates_reflex, validate_register, and xtask check-generated"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n22c-49-${E2E_RUN_ID}"
  CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
  mkdir -p "${CARGO_DIR}"

  e2e_cmd --name "cargo_test_gates_reflex" --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test gates_reflex
  e2e_assert_eq "cargo_test_gates_reflex_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  if [ "${E2E_LAST_EXIT}" != "0" ]; then
    FAILURES=$((FAILURES + 1))
  fi

  e2e_cmd --name "cargo_validate_register" --expect-exit "0,3,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example validate_register -- \
    --file "${E2E_REPO_ROOT}/registries/gates.toml" --repo-root "${E2E_REPO_ROOT}"
  e2e_assert_eq "cargo_validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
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
# Step 3: Five planted defects on isolated scratch copies (normal mode only)
# ---------------------------------------------------------------------------
DEFECTS_CAUGHT=0
if [ -z "${PLANT_TAG}" ]; then
  e2e_step "negative_controls" "Verify all five planted Reflex register and status-table defects are caught"

  _check_reflex_plant() {
    local name="$1"
    local plant_id="$2"
    local gate_id="$3"
    local code_needle="$4"
    local record_needle="$5"
    local field_needle="$6"

    local pdir="${SCRATCH}/ctrl_${plant_id}"
    stage_scratch "${pdir}"
    python3 -I -B "${PLANT_HELPER}" "${plant_id}" "${pdir}"

    e2e_expect_caught "${name}" --gate "${gate_id}" -- \
      python3 -I -B "${AUDIT_PY}" \
      "${pdir}" "${pdir}/registries/gates.toml" "${E2E_REPO_ROOT}" "${SCRATCH}/${name}.tsv"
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

  _check_reflex_plant "plant_no_control" "no-control" "GATE-GAUNT-01" "missing-controls" "GATE-REFLEX-01" "field=controls"
  _check_reflex_plant "plant_pass_with_targets" "pass-with-targets" "GATE-GAUNT-01" "pass-with-targets" "GATE-REFLEX-02" "field=measured"
  _check_reflex_plant "plant_threshold_edit" "threshold-edit" "GATE-GAUNT-01" "threshold-edit-without-amendment" "GATE-REFLEX-03" "field=criterion"
  _check_reflex_plant "plant_duplicate_id" "duplicate-id" "GATE-GAUNT-01" "duplicate-id" "GATE-REFLEX-01" "field=id"
  _check_reflex_plant "plant_stale_status_table" "stale-status-table" "GATE-GAUNT-10" "stale-status-table" "GATE-REFLEX-01" "field=README.md"
fi

if [ -z "${PLANT_TAG}" ]; then
  e2e_metric "gates_checked" "${GATES_CHECKED}" "rows" "==" "23" --gate "GATE-GAUNT-01"
  e2e_metric "kills_checked" "${KILLS_CHECKED}" "rows" "==" "12" --gate "GATE-GAUNT-01"
  e2e_metric "defects_caught" "${DEFECTS_CAUGHT}" "defects" "==" "5" --gate "GATE-GAUNT-01"
  e2e_metric "failures" "${FAILURES}" "failures" "==" "0" --gate "GATE-GAUNT-01"
else
  e2e_metric "gates_checked" "${GATES_CHECKED}" "rows" --observe
  e2e_metric "kills_checked" "${KILLS_CHECKED}" "rows" --observe
  e2e_metric "defects_caught" "${DEFECTS_CAUGHT}" "defects" --observe
  e2e_metric "${PLANT_TAG}failures" "${FAILURES}" "failures" "==" "0" --gate "${PLANT_GATE}"
fi
printf 'summary gates_checked=%d kills_checked=%d defects_caught=%d failures=%d counts=%s status_digest=%s\n' \
  "${GATES_CHECKED}" "${KILLS_CHECKED}" "${DEFECTS_CAUGHT}" "${FAILURES}" "${STATUS_COUNTS}" "${STATUS_DIGEST}"
