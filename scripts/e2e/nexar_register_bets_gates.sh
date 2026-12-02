#!/usr/bin/env bash
# e2e: bead=UWM-11 milestone=M0 labels=bet,gate seed=1 needs=cpu plants=late-amendment,edited-existing-row
#
# End-to-end verification of UWM-11 (Nexar M0 dated registration of BET-WM-01, BET-WSP-01,
# GATE-WM-01..03, GATE-WSP-01..03, KILL-WM-NATIVE, KILL-WSP-BRICK, and NC-0430).
#
# Steps (per UWM-11 Test Plan):
#   1. load-bets: parse bets.toml, assert BET-WM-01 & BET-WSP-01 alongside base 37
#   2. load-gates: validate registries/gates.toml under N40-01 validator
#   3. check-preregistered: run N00-28 preregistered + Nexar unit checks
#   4. check-gates-exist: run `bets status --json` and verify all deciding/kill gates resolve
#   5. check-amendment-order: verify AMD-0019/AMD-0020 introduce order and date checks
#   6. plant-late-amendment: negative control expecting `amended-after-measurement` refusal
#   7. plant-edited-row: negative control expecting byte-identity check failure on edited row
#   8. counts: verify gate_counts.toml latest revision (572) and bets summary (37 base, 39 total)
#
# Bash 3.2 compatible; never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "nexar_register_bets_gates" "UWM-11" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] nexar_register_bets_gates.sh\n'
  exit 77
fi

BETS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/bets.toml"
GATES_TOML="${E2E_REPO_ROOT}/registries/gates.toml"
CONTROLS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
COUNTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/gate_counts.toml"
MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"

TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-uwm11-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

_sha256() {
  "${FROB_E2E_TOOL}" cmp sha256 "$1"
}

BETS_DIGEST="$(_sha256 "${BETS_TOML}")"
GATES_DIGEST="$(_sha256 "${GATES_TOML}")"
CONTROLS_DIGEST="$(_sha256 "${CONTROLS_TOML}")"
COUNTS_DIGEST="$(_sha256 "${COUNTS_TOML}")"

BETS_BIN="${TARGET_DIR}/debug/examples/bets"
VALIDATE_BIN="${TARGET_DIR}/debug/examples/validate_register"
BASE_CHECK_BIN="${TARGET_DIR}/debug/examples/gate_base_check"

if [ ! -x "${BETS_BIN}" ] || [ ! -x "${VALIDATE_BIN}" ] || [ ! -x "${BASE_CHECK_BIN}" ]; then
  e2e_cmd --name build_conformance_examples -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance \
      --example bets --example validate_register --example gate_base_check
  e2e_assert_eq "build_conformance_examples_exit" "${E2E_LAST_EXIT}" "0"
fi

# ---------------------------------------------------------------------------
# Step 1: load-bets
# ---------------------------------------------------------------------------
e2e_step "load-bets" "Load bets.toml (sha256=${BETS_DIGEST}) and verify BET-WM-01 & BET-WSP-01"
e2e_assert_file "bets_toml_exists" "${BETS_TOML}"
e2e_cmd --name bets_check_live -- \
  "${BETS_BIN}" check --bets "${BETS_TOML}" --gates "${GATES_TOML}" --json
e2e_assert_eq "load_bets_check_exit" "${E2E_LAST_EXIT}" "0"
e2e_cmd --name bets_status_live -- \
  "${BETS_BIN}" status --bets "${BETS_TOML}" --gates "${GATES_TOML}" --json
e2e_assert_eq "load_bets_exit" "${E2E_LAST_EXIT}" "0"
LIVE_BETS_JSON="${E2E_WORK_DIR}/live_bets_status.json"
tail -n 1 "${E2E_LAST_STDOUT}" > "${LIVE_BETS_JSON}"
_nexar_present="$(python3 - "${LIVE_BETS_JSON}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
ids = {r.get("id") for r in doc.get("bets", [])}
print("ok" if {"BET-WM-01", "BET-WSP-01"}.issubset(ids) else "missing")
PY
)"
e2e_assert_eq "nexar_bets_present" "${_nexar_present}" "ok"

# ---------------------------------------------------------------------------
# Step 2: load-gates
# ---------------------------------------------------------------------------
e2e_step "load-gates" "Validate registries/gates.toml (sha256=${GATES_DIGEST}) under N40-01 validator"
e2e_assert_file "gates_toml_exists" "${GATES_TOML}"
e2e_cmd --name validate_gates_live -- \
  "${VALIDATE_BIN}" --file "${GATES_TOML}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "load_gates_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "load_gates_ok" "/ok" "true"

# ---------------------------------------------------------------------------
# Step 3: check-preregistered
# ---------------------------------------------------------------------------
e2e_step "check-preregistered" "Verify N00-28 preregistration, Nexar gate not-run status, and NC-0430 (controls=${CONTROLS_DIGEST})"
e2e_cmd --name bets_prereg_check -- \
  "${BETS_BIN}" check --bets "${BETS_TOML}" --gates "${GATES_TOML}" --json
e2e_assert_eq "check_preregistered_exit" "${E2E_LAST_EXIT}" "0"
_prereg_ok="$(python3 - "${BETS_TOML}" "${GATES_TOML}" "${CONTROLS_TOML}" <<'PY'
import pathlib, sys, tomllib
bets = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
gates = tomllib.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
controls = tomllib.loads(pathlib.Path(sys.argv[3]).read_text(encoding="utf-8"))

bmap = {b["id"]: b for b in bets["bet"]}
for bid, ms, arms, nfals in [("BET-WM-01", "M6", 5, 7), ("BET-WSP-01", "M3", 2, 6)]:
    b = bmap[bid]
    assert b["milestones"] == [ms], (bid, b["milestones"])
    assert len(b["arms"]) == arms, (bid, len(b["arms"]))
    assert len(b["falsifier"]) == nfals, (bid, len(b["falsifier"]))
    assert b.get("potency_controls") == ["to-register"], (bid, b.get("potency_controls"))

gmap = {g["id"]: g for g in gates["gate"]}
for gid in ["GATE-WM-01", "GATE-WM-02", "GATE-WM-03", "GATE-WSP-01", "GATE-WSP-02", "GATE-WSP-03"]:
    g = gmap[gid]
    assert g["kind"] == "convergence", gid
    assert all(p["status"] == "not-run" for p in g["part"]), gid

cmap = {c["id"]: c for c in controls["control"]}
nc = cmap["NC-0430"]
assert nc["gate"] == ["GATE-WM-01"] and nc["due"] == "M0" and nc["permanent"] is True
print("ok")
PY
)"
e2e_assert_eq "nexar_prereg_and_not_run_ok" "${_prereg_ok}" "ok"

# ---------------------------------------------------------------------------
# Step 4: check-gates-exist
# ---------------------------------------------------------------------------
e2e_step "check-gates-exist" "Verify every deciding and kill gate of BET-WM-01 & BET-WSP-01 exists in registries/gates.toml"
_gates_exist="$(python3 - "${BETS_TOML}" "${GATES_TOML}" <<'PY'
import pathlib, sys, tomllib
bets = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
gates = tomllib.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
gids = {g["id"] for g in gates["gate"]}
bmap = {b["id"]: b for b in bets["bet"]}
for bid in ["BET-WM-01", "BET-WSP-01"]:
    b = bmap[bid]
    for gid in b["deciding_gates"]:
        assert gid in gids, f"{bid}: missing deciding gate {gid}"
    kg = b["fallback"]["kill_gate"]
    assert kg in gids, f"{bid}: missing kill gate {kg}"
print("ok")
PY
)"
e2e_assert_eq "check_gates_exist_ok" "${_gates_exist}" "ok"

# ---------------------------------------------------------------------------
# Step 5: check-amendment-order
# ---------------------------------------------------------------------------
e2e_step "check-amendment-order" "Verify KILL-WM-NATIVE & KILL-WSP-BRICK exist only via introduce amendments"
NO_INTRO_TOML="${E2E_WORK_DIR}/gates_without_nexar_introduce.toml"
SEEDS_TOML="${E2E_WORK_DIR}/seeds_non_nexar.toml"
python3 - "${GATES_TOML}" "${NO_INTRO_TOML}" "${SEEDS_TOML}" <<'PY'
import pathlib, sys, tomllib

raw = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
doc = tomllib.loads(raw)

# 1. Confirm AMD-0019 / AMD-0020 exist with field = "introduce" for KILL-WM-NATIVE / KILL-WSP-BRICK.
amds = {a["gate"]: a for a in doc.get("amendment", []) if a.get("field") == "introduce"}
assert amds["KILL-WM-NATIVE"]["id"] == "AMD-0019"
assert amds["KILL-WSP-BRICK"]["id"] == "AMD-0020"

# 2. Strip AMD-0019 and AMD-0020 blocks from a scratch copy of gates.toml.
cut = raw.index('[[amendment]]\nid = "AMD-0019"')
pathlib.Path(sys.argv[2]).write_text(raw[:cut], encoding="utf-8")

# 3. Emit a seeds file containing every non-introduced kill row (so KILL-WM-NATIVE/KILL-WSP-BRICK are unseeded).
intro_gates = {a["gate"] for a in doc.get("amendment", []) if a.get("field") == "introduce"}
def q(s: str) -> str:
    return '"' + s.replace('\\', '\\\\').replace('"', '\\"') + '"'
lines = []
for g in doc["gate"]:
    if g.get("kind") != "kill" or g["id"] in intro_gates:
        continue
    lines.append("[[seed]]")
    lines.append(f'id = {q(g["id"])}')
    lines.append(f'trigger = {q(g["trigger"])}')
    lines.append(f'fallback = {q(g["fallback"])}')
    if g.get("decided"):
        lines.append(f'decided = {q(g["decided"])}')
    if g.get("mode"):
        lines.append(f'mode = {q(g["mode"])}')
    reads = ", ".join(q(r) for r in g.get("reads", []))
    lines.append(f'reads = [{reads}]')
    lines.append("")
pathlib.Path(sys.argv[3]).write_text("\n".join(lines), encoding="utf-8")
PY
e2e_cmd --name validate_without_nexar_introduce --expect-exit 3 -- \
  "${VALIDATE_BIN}" --file "${NO_INTRO_TOML}" --repo-root "${E2E_REPO_ROOT}" --seeds "${SEEDS_TOML}" --json
e2e_assert_eq "without_introduce_refused_exit" "${E2E_LAST_EXIT}" "3"
_no_intro_reason="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
vs = doc.get("violations", [])
wm = any(v.get("gate_id") == "KILL-WM-NATIVE" and v.get("reason") == "changed-without-amendment" for v in vs)
wsp = any(v.get("gate_id") == "KILL-WSP-BRICK" and v.get("reason") == "changed-without-amendment" for v in vs)
print("caught" if (wm and wsp) else "missed")
PY
)"
e2e_assert_eq "without_introduce_reason" "${_no_intro_reason}" "caught"

# ---------------------------------------------------------------------------
# Step 6: plant-late-amendment (negative control)
# ---------------------------------------------------------------------------
e2e_step "plant-late-amendment" "Negative control: receipt dated before AMD-0019/AMD-0020 fails amended-after-measurement"
LATE_RECEIPTS="${E2E_WORK_DIR}/late_receipt_times.txt"
printf 'GATE-WM-03 2026-12-01T00:00:00Z\nGATE-WSP-03 2026-12-01T00:00:00Z\n' > "${LATE_RECEIPTS}"
EMPTY_RECEIPTS="${E2E_WORK_DIR}/empty_receipt_times.txt"
: > "${EMPTY_RECEIPTS}"

if e2e_plant "late-amendment"; then
  # Planted defect: drop receipt timestamps so the late-amendment guard is bypassed.
  RECEIPT_TARGET="${EMPTY_RECEIPTS}"
else
  RECEIPT_TARGET="${LATE_RECEIPTS}"
fi

e2e_expect_caught "late-amendment:refused" --nc "NC-UWM-11-late-amendment" -- \
  "${VALIDATE_BIN}" --file "${GATES_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --receipt-times "${RECEIPT_TARGET}" --json
_late_has_reason="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
try:
    doc = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception:
    print("parse-error")
    sys.exit(0)
vs = doc.get("violations", [])
wm_ok = any(v.get("gate_id") == "KILL-WM-NATIVE" and v.get("reason") == "amended-after-measurement" for v in vs)
wsp_ok = any(v.get("gate_id") == "KILL-WSP-BRICK" and v.get("reason") == "amended-after-measurement" for v in vs)
print("caught" if (wm_ok and wsp_ok) else "missed")
PY
)"
e2e_assert_eq "late-amendment:reason" "${_late_has_reason}" "caught"

# ---------------------------------------------------------------------------
# Step 7: plant-edited-row (negative control)
# ---------------------------------------------------------------------------
e2e_step "plant-edited-row" "Negative control: planted edit to an existing non-Nexar gate row fails byte-identity check"
EDITED_TOML="${E2E_WORK_DIR}/gates_edited_existing.toml"
python3 - "${GATES_TOML}" "${EDITED_TOML}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
anchor = 'id = "GATE-GAUNT-01"\nkind = "convergence"'
assert src.count(anchor) == 1
out = src.replace(anchor, 'id = "GATE-GAUNT-01"\n# planted edit\nkind = "convergence"', 1)
pathlib.Path(sys.argv[2]).write_text(out, encoding="utf-8")
PY

CHECK_IDENT_PY="${E2E_WORK_DIR}/check_non_nexar_ident.py"
cat > "${CHECK_IDENT_PY}" <<'PY'
import pathlib, sys
excl = {
    "GATE-WM-01", "GATE-WM-02", "GATE-WM-03",
    "GATE-WSP-01", "GATE-WSP-02", "GATE-WSP-03",
    "KILL-WM-NATIVE", "KILL-WSP-BRICK",
}
def blocks(path):
    out, cid, buf, ing = {}, None, [], False
    for line in pathlib.Path(path).read_text(encoding="utf-8").splitlines():
        if line == "[[gate]]":
            if ing and cid and cid not in excl:
                out[cid] = "\n".join(buf).rstrip()
            ing, cid, buf = True, None, [line]
        elif line == "[[amendment]]":
            if ing and cid and cid not in excl:
                out[cid] = "\n".join(buf).rstrip()
            ing, cid, buf = False, None, []
        elif ing:
            if cid is None and line.startswith('id = "') and line.endswith('"'):
                cid = line[6:-1]
            buf.append(line)
    if ing and cid and cid not in excl:
        out[cid] = "\n".join(buf).rstrip()
    return out
a, b = blocks(sys.argv[1]), blocks(sys.argv[2])
for k, v in a.items():
    if b.get(k) != v:
        print(f"MODIFIED:{k}")
        sys.exit(2)
print("IDENTICAL")
sys.exit(0)
PY

if e2e_plant "edited-existing-row"; then
  EDITED_TARGET="${GATES_TOML}"
else
  EDITED_TARGET="${EDITED_TOML}"
fi

e2e_expect_caught "edited-existing-row:refused" --nc "NC-UWM-11-edited-row" -- \
  python3 "${CHECK_IDENT_PY}" "${GATES_TOML}" "${EDITED_TARGET}"
_edit_out="$(tr -d '\r\n' < "${E2E_LAST_STDOUT}")"
e2e_assert_eq "edited-existing-row:caught" "${_edit_out}" "MODIFIED:GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 8: counts
# ---------------------------------------------------------------------------
e2e_step "counts" "Verify gate_counts.toml (sha256=${COUNTS_DIGEST}) and bets summary counts"
e2e_cmd --name gate_base_check_counts -- \
  "${BASE_CHECK_BIN}" --file "${GATES_TOML}" --counts "${COUNTS_TOML}" --json
e2e_assert_eq "gate_counts_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "gate_counts_ok" "/ok" "true"
e2e_assert_json "gate_counts_total" "/by_kind/total" "572"
e2e_assert_json "gate_counts_convergence" "/by_kind/convergence" "361"
e2e_assert_json "gate_counts_kill" "/by_kind/kill" "160"

LIVE_BASE37="$(e2e_get --file "${LIVE_BETS_JSON}" "/summary/base_37")"
LIVE_TOTAL="$(e2e_get --file "${LIVE_BETS_JSON}" "/summary/total")"
LIVE_UNTESTED="$(e2e_get --file "${LIVE_BETS_JSON}" "/summary/untested")"

e2e_metric "nexar_bets_base_37" "${LIVE_BASE37}" "bets" "==" "37"
e2e_metric "nexar_bets_total" "${LIVE_TOTAL}" "bets" "==" "39"
e2e_metric "nexar_bets_untested" "${LIVE_UNTESTED}" "bets" "==" "39"
e2e_assert_num "base_37_preserved" "${LIVE_BASE37}" "==" "37"
e2e_assert_num "total_bets_39" "${LIVE_TOTAL}" "==" "39"
