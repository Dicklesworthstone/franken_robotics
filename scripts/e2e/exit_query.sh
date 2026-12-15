#!/usr/bin/env bash
# e2e: bead=N40-04 milestone=M0 labels=delivery,exit-review,gauntlet gates=GATE-GAUNT-01,GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=rc01,rc02,rc03,rc04,rc05,rc13,rc14
#
# End-to-end verification of the milestone exit query, report, and load table
# (N40-04, GATE-GAUNT-01, GATE-GAUNT-10):
#   1. On a scratch copy seeded with the full register (no measurements), generate
#      all nine exit reports (M0..M8) and assert 9 `not-ready` verdicts, 0 rows
#      printed as passed, and all 27 compiled load-table metrics matching expected.
#   2. Record synthetic passing parts for M0 with caught controls and the two M0
#      kill decisions (KILL-FSIM, KILL-MCP) with their ADRs and receipts; assert
#      `exit-ready` for M0 only (M1..M8 remain `not-ready`).
#   3. Plant each of N40-CX RC-01..RC-05, RC-13, and RC-14 in isolated scratch
#      copies of the passing M0 register and assert M0 returns to `not-ready`
#      with the exact expected blocking reason:
#        - rc01: empty `controls` on a passing gate -> `pass-without-control`
#        - rc02: uncaught control on a passing gate -> `control-not-caught`
#        - rc03: `recorded.session` == `implemented_by` -> `self-certified`
#        - rc04: unresolved evidence hash -> `evidence-unresolved`
#        - rc05: `measured` byte-equal to `threshold` -> `target-as-measurement`
#        - rc13: kill decision citing no resolving receipt -> `evidence-unresolved`
#        - rc14: due M0 part edited to M1 with no ADR -> `moved-later-without-adr`
#   4. Emit and verify the evidence block (claim=known-answer, class=Tested,
#      tier=G0:host, determinism=D0, seed=0) and structured NDJSON summary naming
#      GATE-GAUNT-01 and GATE-GAUNT-10 at `target/e2e-logs/exit_query/<utc>.ndjson`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_make_scratch_tree() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/tree_${label}"
  mkdir -p "${dst}/registries" "${dst}/crates/frob-conformance/registry" \
           "${dst}/receipts/gates" "${dst}/docs/adr"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/Cargo.toml" "${dst}/Cargo.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${dst}/registries/milestones.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
     "${dst}/crates/frob-conformance/registry/controls.toml"
  if [ -f "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" ]; then
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" \
       "${dst}/crates/frob-conformance/registry/pilots.toml"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs/pilots" ]; then
    mkdir -p "${dst}/docs"
    if [ ! -e "${dst}/docs/pilots" ]; then
      ln -s "${E2E_REPO_ROOT}/docs/pilots" "${dst}/docs/pilots"
    fi
  fi
  if [ -d "${E2E_REPO_ROOT}/receipts/pilots" ]; then
    if [ ! -e "${dst}/receipts/pilots" ]; then
      ln -s "${E2E_REPO_ROOT}/receipts/pilots" "${dst}/receipts/pilots"
    fi
  fi
  printf '%s' "${dst}"
}

_populate_passing_m0_python() {
  local tree="$1"
  local commit_sha="$2"
  python3 -B - "${tree}" "${commit_sha}" <<'PY'
import hashlib, json, pathlib, re, sys, tomllib

# NOTE: Python stdlib has no blake3, so we write an explicit live receipt file and also
# compute its BLAKE3 via cargo/frob or keep path-referenced receipts (`receipts/gates/m0_pass.json`)
# that resolve cleanly by file path under `root` with `dirty_tree = false`!
root = pathlib.Path(sys.argv[1])
commit_sha = sys.argv[2]

gates_p = root / "registries/gates.toml"
ctrls_p = root / "crates/frob-conformance/registry/controls.toml"
data = tomllib.loads(gates_p.read_text(encoding="utf-8"))

# Write synthetic ADRs for M0 kill decisions (KILL-FSIM, KILL-MCP).
for adr_name in ("ADR-KILL-FSIM-M0.md", "ADR-KILL-MCP-M0.md"):
    (root / "docs/adr" / adr_name).write_text(
        f"# {adr_name}\n\nSynthetic M0 kill-gate decision ADR for exit_query.sh.\n",
        encoding="utf-8",
    )

# Write one valid clean receipt per claim kind under receipts/gates/.
claim_receipts = {}
for cl in ("proof", "known-answer", "parity", "fidelity", "design-comparison", "reality", "performance"):
    rel = f"receipts/gates/m0_{cl}.json"
    body = json.dumps({"schema": "frob.gauntlet.receipt/1", "claim": cl, "dirty": False, "dirty_tree": False}) + "\n"
    (root / rel).write_text(body, encoding="utf-8")
    claim_receipts[cl] = rel

# Also write a kill decision measurement receipt.
kill_rec_rel = "receipts/gates/m0_kill.json"
(root / kill_rec_rel).write_text(
    json.dumps({"schema": "frob.gauntlet.receipt/1", "dirty": False, "dirty_tree": False}) + "\n",
    encoding="utf-8",
)

# Load existing controls so we preserve all IDs and append synthetic caught M0 controls.
ctrls_data = tomllib.loads(ctrls_p.read_text(encoding="utf-8"))
existing_ctrls = ctrls_data.get("control", [])
max_nc = 0
for c in existing_ctrls:
    m = re.match(r"NC-(\d+)$", c["id"])
    if m:
        max_nc = max(max_nc, int(m.group(1)))

# Identify every M0-due measured gate (and M0 kill gates KILL-FSIM, KILL-MCP).
# Rewrite registries/gates.toml cleanly in-place for M0 parts & controls, and update controls.toml.
raw_gates = gates_p.read_text(encoding="utf-8")
blocks = list(re.finditer(r"(?ms)^\[\[gate\]\].*?(?=^\[\[gate\]\]|^\[\[amendment\]\]|\Z)", raw_gates))

new_ctrl_blocks = []
m0_gate_to_nc = {}

def next_nc():
    global max_nc
    max_nc += 1
    return f"NC-{max_nc:04d}"

# First mark every existing control referenced by an M0 gate as caught in sess-m0-reviewer.
m0_existing_ncs = set()
for g in data["gate"]:
    if g.get("kind") == "kill":
        continue
    has_m0 = any(p.get("milestone") == "M0" for p in g.get("part", []))
    is_m0_rec = g.get("recurring") and g.get("milestone") == "M0"
    if has_m0 or is_m0_rec:
        for cid in g.get("controls", []):
            m0_existing_ncs.add(cid)

# Build updated controls.toml text (mark existing M0 controls caught + append new M0 controls for any M0 gate lacking one).
updated_ctrl_text = ctrls_p.read_text(encoding="utf-8")
for cid in sorted(m0_existing_ncs):
    pat = re.compile(rf'(?ms)(^\[\[control\]\]\nid = "{re.escape(cid)}"\n.*?)(?=^\[\[control\]\]|\Z)')
    m = pat.search(updated_ctrl_text)
    if not m:
        continue
    blk = m.group(1)
    if "last_seen =" in blk:
        blk = re.sub(r'(?m)^last_seen = .*$', 'last_seen = { caught = true, session = "sess-m0-reviewer", date = "2026-12-15" }', blk)
    else:
        blk = blk.rstrip() + '\nlast_seen = { caught = true, session = "sess-m0-reviewer", date = "2026-12-15" }\n\n'
    blk = re.sub(r'(?m)^state = "obligation"\n', '', blk)
    updated_ctrl_text = updated_ctrl_text[:m.start()] + blk + updated_ctrl_text[m.end():]

# Rewrite gates.toml blocks for M0 measured parts and M0 kill decisions.
parts_out = []
cursor = 0
for m in blocks:
    parts_out.append(raw_gates[cursor:m.start()])
    blk = m.group(0)
    id_m = re.search(r'(?m)^id = "([^"]+)"', blk)
    gid = id_m.group(1) if id_m else ""
    g_obj = next((x for x in data["gate"] if x["id"] == gid), None)
    if g_obj and g_obj.get("kind") == "kill" and g_obj.get("decided") == "M0":
        adr = "docs/adr/ADR-KILL-FSIM-M0.md" if gid == "KILL-FSIM" else "docs/adr/ADR-KILL-MCP-M0.md"
        dec_block = (
            '\n[[gate.decision]]\n'
            'outcome = "not-fired"\n'
            f'adr = "{adr}"\n'
            'date = "2026-12-15"\n'
            'session = "sess-m0-reviewer"\n'
            f'receipts = ["{kill_rec_rel}"]\n'
            'exit = "M0"\n'
        )
        blk = blk.rstrip() + "\n" + dec_block + "\n"
    elif g_obj and g_obj.get("kind") != "kill":
        has_m0 = any(p.get("milestone") == "M0" for p in g_obj.get("part", []))
        if has_m0:
            cl = g_obj.get("claim", "known-answer")
            rec_rel = claim_receipts.get(cl, kill_rec_rel)
            if not g_obj.get("controls"):
                nc = next_nc()
                m0_gate_to_nc[gid] = nc
                blk = re.sub(r'(?m)^controls = \[\]', f'controls = ["{nc}"]', blk, count=1)
                new_ctrl_blocks.append(
                    f'\n[[control]]\nid = "{nc}"\nseed = "{gid}"\ngate = ["{gid}"]\n'
                    f'kind = "planted-input"\ntarget = "frob-conformance::exit"\n'
                    f'defect = "synthetic M0 control for {gid}"\nexpect = "{gid} fails 1"\n'
                    f'last_seen = {{ caught = true, session = "sess-m0-reviewer", date = "2026-12-15" }}\n'
                    f'fixture = "fixtures/syn_m0.toml"\n'
                )
            # Replace each M0 [[gate.part]] with a valid passing M0 part.
            p_iter = list(re.finditer(r'(?ms)^\[\[gate\.part\]\].*?(?=^\[\[gate\.part\]\]|\Z)', blk))
            rebuilt = blk[:p_iter[0].start()] if p_iter else blk
            for pm in p_iter:
                pblk = pm.group(0)
                if re.search(r'(?m)^milestone = "M0"$', pblk):
                    pblk = re.sub(r'(?m)^status = "[^"]*"$', 'status = "pass"', pblk)
                    pblk = re.sub(r'(?m)^measured = "[^"]*"$', 'measured = "synthetic-m0-measured-ok-1.0"', pblk)
                    pblk = re.sub(r'(?m)^evidence = \[[^\]]*\]$', f'evidence = ["{rec_rel}"]', pblk)
                    pblk = re.sub(
                        r'(?m)^recorded = \{[^\n]*\}$',
                        'recorded = { date = "2026-12-15", session = "sess-m0-reviewer", implemented_by = "sess-m0-impl" }',
                        pblk,
                    )
                    if re.search(r'(?m)^commit = ', pblk):
                        pblk = re.sub(r'(?m)^commit = "[^"]*"$', f'commit = "{commit_sha}"', pblk)
                    else:
                        pblk = pblk.rstrip() + f'\ncommit = "{commit_sha}"\n'
                    if re.search(r'(?m)^receipt = ', pblk):
                        pblk = re.sub(r'(?m)^receipt = "[^"]*"$', f'receipt = "{rec_rel}"', pblk)
                    else:
                        pblk = pblk.rstrip() + f'\nreceipt = "{rec_rel}"\n'
                    pblk = pblk.rstrip() + "\n\n"
                rebuilt += pblk
            blk = rebuilt
    parts_out.append(blk)
    cursor = m.end()
parts_out.append(raw_gates[cursor:])

final_gates = "".join(parts_out)
tomllib.loads(final_gates)
gates_p.write_text(final_gates, encoding="utf-8")

final_ctrls = updated_ctrl_text.rstrip() + "\n" + "".join(new_ctrl_blocks)
tomllib.loads(final_ctrls)
ctrls_p.write_text(final_ctrls, encoding="utf-8")
PY
}

_apply_rc_plant_python() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}" "${plant}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
plant = sys.argv[2]
gates_p = root / "registries/gates.toml"
ctrls_p = root / "crates/frob-conformance/registry/controls.toml"
gtxt = gates_p.read_text(encoding="utf-8")

target_gate = "GATE-WS-01"
pat = re.compile(rf'(?ms)(^\[\[gate\]\]\nid = "{re.escape(target_gate)}"\n.*?)(?=^\[\[gate\]\]|^\[\[amendment\]\]|\Z)')

def replace_gate(text, fn, gid=target_gate):
    p = re.compile(rf'(?ms)(^\[\[gate\]\]\nid = "{re.escape(gid)}"\n.*?)(?=^\[\[gate\]\]|^\[\[amendment\]\]|\Z)')
    m = p.search(text)
    if not m:
        raise SystemExit(f"gate {gid} not found")
    updated = fn(m.group(1))
    return text[:m.start()] + updated + text[m.end():]

if plant == "rc01":
    # Empty controls on passing M0 gate -> pass-without-control
    gtxt = replace_gate(gtxt, lambda b: re.sub(r'(?m)^controls = \[[^\]]*\]$', 'controls = []', b, count=1))
elif plant == "rc02":
    # Uncaught control on passing M0 gate -> control-not-caught
    m = pat.search(gtxt)
    nc_m = re.search(r'(?m)^controls = \["([^"]+)"', m.group(1))
    if not nc_m:
        raise SystemExit("no control on target gate for rc02")
    cid = nc_m.group(1)
    ctxt = ctrls_p.read_text(encoding="utf-8")
    cpat = re.compile(rf'(?ms)(^\[\[control\]\]\nid = "{re.escape(cid)}"\n.*?)(?=^\[\[control\]\]|\Z)')
    cm = cpat.search(ctxt)
    if not cm:
        raise SystemExit(f"control {cid} not found")
    cblk = re.sub(r'caught = true', 'caught = false', cm.group(1))
    ctxt = ctxt[:cm.start()] + cblk + ctxt[cm.end():]
    tomllib.loads(ctxt)
    ctrls_p.write_text(ctxt, encoding="utf-8")
elif plant == "rc03":
    # recorded.session == implemented_by -> self-certified
    # Keep `session = "sess-m0-reviewer"` so controls remain caught in that session and
    # the plant isolates RC-03 (`self-certified`) cleanly.
    gtxt = replace_gate(
        gtxt,
        lambda b: re.sub(
            r'(?m)^recorded = \{[^\n]*\}$',
            'recorded = { date = "2026-12-15", session = "sess-m0-reviewer", implemented_by = "sess-m0-reviewer" }',
            b,
            count=1,
        ),
    )
elif plant == "rc04":
    # Unresolved evidence hash -> evidence-unresolved
    missing = "blake3:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
    gtxt = replace_gate(
        gtxt,
        lambda b: re.sub(
            r'(?m)^receipt = "[^"]*"$',
            f'receipt = "{missing}"',
            re.sub(r'(?m)^evidence = \[[^\]]*\]$', f'evidence = ["{missing}"]', b, count=1),
            count=1,
        ),
    )
elif plant == "rc05":
    # measured byte-equal to threshold -> target-as-measurement
    gdata = tomllib.loads(gtxt)
    th = next(g["threshold"] for g in gdata["gate"] if g["id"] == target_gate)
    esc = th.replace("\\", "\\\\").replace('"', '\\"')
    gtxt = replace_gate(
        gtxt,
        lambda b: re.sub(r'(?m)^measured = "[^"]*"$', f'measured = "{esc}"', b, count=1),
    )
elif plant == "rc13":
    # Kill decision with no receipt -> evidence-unresolved
    gtxt = replace_gate(
        gtxt,
        lambda b: re.sub(r'(?m)^receipts = \[[^\]]*\]$', 'receipts = []', b, count=1),
        gid="KILL-MCP",
    )
elif plant == "rc14":
    # Due M0 part edited to M1 with no ADR -> moved-later-without-adr
    gtxt = replace_gate(
        gtxt,
        lambda b: re.sub(r'(?m)^(\[\[gate\.part\]\]\nmilestone = )"M0"$', r'\1"M1"', b, count=1),
    )
else:
    raise SystemExit(f"unknown rc plant: {plant}")

tomllib.loads(gtxt)
gates_p.write_text(gtxt, encoding="utf-8")
PY
}

_extract_report_line() {
  local log_file="$1"
  local milestone="$2"
  python3 -B - "${log_file}" "${milestone}" <<'PY'
import re, sys
txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
ms = sys.argv[2]
m = re.search(
    rf"exit_report:\s+milestone={re.escape(ms)}\s+verdict=(\S+)\s+due=(\d+)\s+kills=(\d+)\s+passed=(\d+)\s+blocking=(\d+)\s+register_digest=(\S+)\s+json_blake3=(\S+)\s+md_blake3=(\S+)\s+receipt=(\S+)\s+reasons=(\S*)",
    txt,
)
if not m:
    print("missing 0 0 0 1 none none none none missing")
else:
    vals = list(m.groups())
    if not vals[9]:
        vals[9] = "none"
    print(" ".join(vals))
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "exit_query" "N40-04" "$@"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-10"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] exit_query.sh\n'
  exit 77
fi
frob_disk_preflight "${E2E_WORK_DIR}" "1"

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance)
EXIT_COMMIT="e2e-exit-query-fixed-commit"

# ---------------------------------------------------------------------------
# Step 1: Seeded register (no measurements) -> 9 not-ready verdicts, 0 passed,
#         all 27 load-table numbers logged as metrics
# ---------------------------------------------------------------------------
SEEDED_ROOT="$(_make_scratch_tree "seeded")"
e2e_step "seeded_nine_exits" "Generate M0..M8 reports on seeded register and assert 9 not-ready verdicts"
_in_workspace e2e_cmd --name seeded_nine_exits -- \
  env FROB_TEST_SEED=0 FROB_EXIT_ROOT="${SEEDED_ROOT}" FROB_EXIT_ALL=1 FROB_EXIT_COMMIT="${EXIT_COMMIT}" \
  "${CARGO_TEST[@]}" --test exit -- --ignored report --nocapture
e2e_assert_eq "seeded_nine_exits_cmd" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

for _ms in M0 M1 M2 M3 M4 M5 M6 M7 M8; do
  read -r _verdict _due _kills _passed _blocking _reg_dig _json_b3 _md_b3 _rec_path _reasons < <(
    _extract_report_line "${E2E_LAST_STDOUT}" "${_ms}"
  )
  e2e_assert_eq "seeded_${_ms}_not_ready" "${_verdict}" "not-ready" --gate "GATE-GAUNT-10"
  e2e_assert_eq "seeded_${_ms}_zero_passed" "${_passed}" "0" --gate "GATE-GAUNT-10"
done

# Log the 27 load-table numbers (admission, convergence, kill_plan across M0..M8) from M0 JSON report.
_load_lines="$(python3 -B - "${SEEDED_ROOT}/docs/delivery/exits/M0/gate-report.json" <<'PY'
import json, sys
doc = json.loads(open(sys.argv[1], encoding="utf-8").read())
lt = doc["load_table"]
exp = {
    "admission": [23, 4, 2, 6, 0, 4, 2, 0, 0],
    "convergence": [11, 60, 81, 81, 51, 26, 7, 0, 8],
    "kill_plan": [2, 4, 14, 28, 30, 18, 9, 0, 8],
}
for k, ev in exp.items():
    for i in range(9):
        print(f"load_{k}_M{i} {lt[k][i]} {ev[i]}")
PY
)"
while read -r _mname _mval _mexp; do
  [ -n "${_mname}" ] || continue
  e2e_metric "${_mname}" "${_mval}" "parts" "==" "${_mexp}" --gate "GATE-GAUNT-10"
done <<< "${_load_lines}"

# ---------------------------------------------------------------------------
# Step 2: Populate synthetic passing M0 + KILL-FSIM/KILL-MCP ADRs -> M0 exit-ready only
# ---------------------------------------------------------------------------
PASSING_ROOT="$(_make_scratch_tree "passing_m0")"
_populate_passing_m0_python "${PASSING_ROOT}" "${EXIT_COMMIT}"

e2e_step "m0_exit_ready" "Verify synthetic passing M0 register produces exit-ready for M0 only"
_in_workspace e2e_cmd --name m0_exit_ready -- \
  env FROB_TEST_SEED=0 FROB_EXIT_ROOT="${PASSING_ROOT}" FROB_EXIT_ALL=1 FROB_EXIT_COMMIT="${EXIT_COMMIT}" \
  "${CARGO_TEST[@]}" --test exit -- --ignored report --nocapture
e2e_assert_eq "m0_exit_ready_cmd" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _v0 _d0 _k0 _p0 _b0 _rd0 _jb0 _mb0 _rp0 _rs0 < <(
  _extract_report_line "${E2E_LAST_STDOUT}" "M0"
)
e2e_assert_eq "m0_verdict_exit_ready" "${_v0}" "exit-ready" --gate "GATE-GAUNT-01"
for _ms in M1 M2 M3 M4 M5 M6 M7 M8; do
  read -r _vm _dm _km _pm _bm _rdm _jbm _mbm _rpm _rsm < <(
    _extract_report_line "${E2E_LAST_STDOUT}" "${_ms}"
  )
  e2e_assert_eq "passing_m0_${_ms}_still_not_ready" "${_vm}" "not-ready" --gate "GATE-GAUNT-10"
done

# ---------------------------------------------------------------------------
# Step 3: Plant each defect of RC-01..RC-05, RC-13, RC-14 -> M0 returns to not-ready
# ---------------------------------------------------------------------------
_rc_plant_active() {
  case "$1" in
    rc01) e2e_plant "rc01" ;;
    rc02) e2e_plant "rc02" ;;
    rc03) e2e_plant "rc03" ;;
    rc04) e2e_plant "rc04" ;;
    rc05) e2e_plant "rc05" ;;
    rc13) e2e_plant "rc13" ;;
    rc14) e2e_plant "rc14" ;;
    *) return 1 ;;
  esac
}

_run_rc_plant() {
  local plant="$1"
  local expected_reason="$2"
  local gate="$3"
  local scratch="${E2E_WORK_DIR}/tree_plant_${plant}"
  cp -RP "${PASSING_ROOT}" "${scratch}"
  _apply_rc_plant_python "${scratch}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted ${plant} turns M0 not-ready (${expected_reason})"
  _in_workspace e2e_expect_caught "${plant}" --gate "${gate}" -- \
    env FROB_TEST_SEED=0 FROB_EXIT_ROOT="${scratch}" FROB_EXIT_MILESTONE="M0" \
        FROB_EXIT_COMMIT="${EXIT_COMMIT}" \
        FROB_EXIT_BASELINE="${PASSING_ROOT}/registries/gates.toml" \
        FROB_EXIT_REQUIRE_READY=1 \
    "${CARGO_TEST[@]}" --test exit -- --ignored report --nocapture

  read -r _vp _dp _kp _pp _bp _rdp _jbp _mbp _rpp _rsp < <(
    _extract_report_line "${E2E_LAST_STDOUT}" "M0"
  )
  if _rc_plant_active "${plant}"; then
    e2e_assert_eq "${plant}:plant_active" "${_vp}" "exit-ready" --gate "${gate}"
  else
    e2e_assert_eq "plant_${plant}_not_ready" "${_vp}" "not-ready" --gate "${gate}"
    local reason_ok=0
    case ",${_rsp}," in
      *",${expected_reason},"*) reason_ok=1 ;;
    esac
    e2e_assert_eq "plant_${plant}_reason_${expected_reason}" "${reason_ok}" "1" --gate "${gate}"
  fi
}

_run_rc_plant "rc01" "pass-without-control" "GATE-GAUNT-01"
_run_rc_plant "rc02" "control-not-caught" "GATE-GAUNT-01"
_run_rc_plant "rc03" "self-certified" "GATE-GAUNT-10"
_run_rc_plant "rc04" "evidence-unresolved" "GATE-GAUNT-10"
_run_rc_plant "rc05" "target-as-measurement" "GATE-GAUNT-10"
_run_rc_plant "rc13" "evidence-unresolved" "GATE-GAUNT-10"
_run_rc_plant "rc14" "moved-later-without-adr" "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: Evidence block (claim=known-answer, class=Tested, G0:host, D0, seed=0)
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Record and assert N40-04 evidence metadata"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","tier":"G0:host","determinism":"D0","seed":%s,"gates":["GATE-GAUNT-01","GATE-GAUNT-10"]}\n' \
  "${E2E_SEED}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_tier" "/tier" "G0:host" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_seed" "/seed" "0" --gate "GATE-GAUNT-10"
