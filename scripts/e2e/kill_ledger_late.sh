#!/usr/bin/env bash
# e2e: bead=N40-29 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu
#
# Close-time verification of the fallback ledger of the 25 late-subsection kill gates (bead N40-29, §40.8, §40.9):
#   1. N40-03's live mode, `kill_gate_records.sh --live --ids` on this group's list
#      (crates/frob-conformance/tests/fixtures/kill_ledger/late.ids): every listed row is in the register with
#      its current trigger and fallback (the defining-subsection text, and for KILL-LOOPELIM the pilot clause
#      added by dated amendment AMD-0018).
#   2. The register::ledger::late:: unit target (14 tests, covering all 12 named tests plus Round-4 S-10/S-18
#      and all known-answer thresholds).
#   3. validate_register (N40-01) on the committed register: the whole register loads clean.
#   4. Per identifier: the hash of the committed row (validate_register --print-seed-hashes), equal to the list's;
#      its mode, decided exit, reread exits, scope kind, and neighbour (`beside`) gate + milestone.
#   5. Per exit M0 to M8: the 25 rows in the kill due list (validate_register --kill-due) beside step 2
#      (26 decisions: 0, 1, 4, 6, 9, 0, 4, 0, 2; plus KILL-LOOPELIM and KILL-LIMBKERNEL re-read at M3 -> 8 due
#      at M3, leaving step 2 unchanged).
#   6. Negative controls on scratch copies of the register:
#      - RC-11: one changed word of KILL-REPLAYPACK's fallback caught by --live-ids naming KILL-REPLAYPACK.
#      - RC-35: KILL-EXPODOMAIN assigned Sensorium's section 20.21 refused `kill-name-collision`.
#      - RC-43: KILL-FOIL stripped of `decided` refused `kill-missing-decided`.
#      - RC-68: unscoped decision on KILL-ENSEMBLE (`scope_kind = "backend"`) and scoped decision on
#        KILL-SYNTH-REGRESSOR stripped of `scope_kind` both refused `decision-scope-invalid`.
#      - Amendment replay: KILL-LOOPELIM with AMD-0018 removed refused `changed-without-amendment`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "kill_ledger_late" "N40-29" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kill_ledger_late.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES="${E2E_REPO_ROOT}/registries/gates.toml"
IDS="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/kill_ledger/late.ids"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-kill-ledger-late-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

# The validate_register example (N40-01) as an argv prefix: e2e_cmd runs argv, not shell functions.
VALIDATE_REGISTER=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" cargo run --manifest-path "${MANIFEST}" --offline -j 1 -q -p frob-conformance --example validate_register --)

# ---------------------------------------------------------------------------
# Step 1: N40-03's live mode on this group's list
# ---------------------------------------------------------------------------
e2e_step "live_ids" "kill_gate_records.sh --live --ids on the twenty-five late kill rows"
e2e_assert_file "seed_list_exists" "${IDS}" --gate "GATE-GAUNT-10"
e2e_cmd --name "kill_gate_records_live" -- \
  env "FROB_E2E_CARGO_TARGET_DIR=${CARGO_DIR}" \
  bash "${SCRIPT_DIR}/kill_gate_records.sh" --live --ids "${IDS}"
e2e_assert_eq "live_ids_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: the group's unit tests
# ---------------------------------------------------------------------------
e2e_step "late_unit_suite" "Run the register::ledger::late:: unit target"
e2e_cmd --name "cargo_test_ledger_late" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::ledger::late::
e2e_assert_eq "late_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "late_unit_tests_passed" "${_passed:-0}" "14"

# ---------------------------------------------------------------------------
# Step 3: the committed register loads clean
# ---------------------------------------------------------------------------
e2e_step "validate_register" "validate_register on the committed registries/gates.toml"
e2e_cmd --name "validate_committed_register" --expect-exit "0,3" -- \
  "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "validate_register_ok" "/ok" "true" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: per identifier, seed hash, mode, decided exit, reread, scope kind, neighbour gate & milestone
# ---------------------------------------------------------------------------
e2e_step "seed_hashes" "Hash, mode, decided exit, reread, scope kind and neighbour gate of each of the 25 rows"
e2e_cmd --name "print_seed_hashes" -- "${VALIDATE_REGISTER[@]}" --file "${GATES}" --print-seed-hashes
_rows="$(python3 - "${IDS}" "${E2E_LAST_STDOUT}" "${GATES}" <<'PY'
import sys
import tomllib
from pathlib import Path

listed = [l.split() for l in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
          if l.strip() and not l.startswith("#")]
printed = dict(l.split() for l in Path(sys.argv[2]).read_text(encoding="utf-8").splitlines() if l.strip())
rows = {g["id"]: g for g in tomllib.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))["gate"]}

for gid, seeded in listed:
    g = rows.get(gid, {})
    beside = [r for r in g.get("reads", []) if r.startswith("GATE-")]
    b_milestones = []
    for bg in beside:
        b = rows.get(bg, {})
        parts = [p.get("milestone", "") for p in b.get("part", []) if p.get("milestone")]
        if parts:
            b_milestones.append("/".join(dict.fromkeys(parts)))
        elif b.get("milestone"):
            b_milestones.append(b["milestone"])
    print(
        gid,
        seeded,
        printed.get(gid, "missing"),
        g.get("mode", "missing"),
        g.get("decided", "missing"),
        g.get("scope_kind", "-"),
        ",".join(g.get("reread", [])) or "-",
        ",".join(beside) or "-",
        ",".join(b_milestones) or "-",
    )
PY
)"
_n_rows=0
_pilot_count=0
_scoped=""
_reread=""
while read -r _id _seeded _committed _mode _decided _scope _rr _beside _bm; do
  [ -n "${_id}" ] || continue
  e2e_metric "seed_hash_${_id}" "${_committed}" "blake3"
  e2e_assert_digest_eq "seed_hash_equals_list_${_id}" "${_committed}" "${_seeded}" --gate "GATE-GAUNT-10"
  e2e_metric "mode_${_id}" "${_mode}" "mode"
  e2e_metric "decided_${_id}" "${_decided}" "milestone"
  e2e_metric "beside_${_id}" "${_beside}:${_bm}" "neighbour"
  if [ "${_mode}" = "pilot-before-funding" ]; then
    _pilot_count=$((_pilot_count + 1))
  fi
  if [ "${_scope}" != "-" ]; then
    _scoped="${_scoped:+${_scoped};}${_id}=${_scope}"
  fi
  if [ "${_rr}" != "-" ]; then
    _reread="${_reread:+${_reread};}${_id}=${_rr}"
  fi
  _n_rows=$((_n_rows + 1))
done <<EOF
${_rows}
EOF
e2e_assert_eq "listed_rows" "${_n_rows}" "25" --gate "GATE-GAUNT-10"
e2e_assert_eq "pilot_before_funding_rows" "${_pilot_count}" "10" --gate "GATE-GAUNT-10"
e2e_assert_eq "scope_kinds" "${_scoped}" \
  "KILL-ENSEMBLE=backend;KILL-SYNTH-REGRESSOR=clause;KILL-COUPLING=clause" --gate "GATE-GAUNT-10"
e2e_assert_eq "rereads" "${_reread}" \
  "KILL-LOOPELIM=M3;KILL-LIMBKERNEL=M3;KILL-COUPLING=M8" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 5: the group's rows in the kill due list of each exit (beside step 2: 26 decisions)
# ---------------------------------------------------------------------------
e2e_step "due_by_exit" "The 25 rows due per exit beside step 2 (26 decisions; +2 M3 reread entries)"
_expected_due="0 1 4 8 9 0 4 0 2"
_expected_step2="0 1 4 6 9 0 4 0 2"
_loopelim_exits=""
_limbkernel_exits=""
_coupling_exits=""
_step2_total=0
_m=0
for _want_due in ${_expected_due}; do
  _want_s2="$(printf '%s\n' "${_expected_step2}" | awk -v idx="$((_m + 1))" '{print $idx}')"
  e2e_cmd --name "kill_due_M${_m}" --expect-exit "0,3" -- \
    "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --kill-due "M${_m}" --json
  _due="$(python3 - "${IDS}" "${E2E_LAST_STDOUT}" "${GATES}" "M${_m}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

listed = {l.split()[0] for l in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
          if l.strip() and not l.startswith("#")}
due = [i["gate_id"] for i in json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")).get("kill_due", [])]
rows = {g["id"]: g for g in tomllib.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))["gate"]}
exit_m = sys.argv[4]

mine = [g for g in due if g in listed]
# Step 2 decision count at this exit: decided == exit_m, plus clause-scoped reread == exit_m.
step2 = 0
for gid in listed:
    g = rows[gid]
    if g.get("decided") == exit_m:
        step2 += 1
    if g.get("scope_kind") == "clause" and exit_m in g.get("reread", []):
        step2 += 1

flag = lambda gid: "yes" if gid in mine else "no"
print(len(mine), step2, flag("KILL-LOOPELIM"), flag("KILL-LIMBKERNEL"), flag("KILL-COUPLING"))
PY
)"
  read -r _count _s2 _loop _limb _coup <<EOF
${_due}
EOF
  e2e_metric "due_rows_M${_m}" "${_count}" "rows" "==" "${_want_due}" --gate "GATE-GAUNT-10"
  e2e_metric "step2_decisions_M${_m}" "${_s2}" "decisions" "==" "${_want_s2}" --gate "GATE-GAUNT-10"
  _step2_total=$((_step2_total + _s2))
  if [ "${_loop}" = "yes" ]; then
    _loopelim_exits="${_loopelim_exits:+${_loopelim_exits},}M${_m}"
  fi
  if [ "${_limb}" = "yes" ]; then
    _limbkernel_exits="${_limbkernel_exits:+${_limbkernel_exits},}M${_m}"
  fi
  if [ "${_coup}" = "yes" ]; then
    _coupling_exits="${_coupling_exits:+${_coupling_exits},}M${_m}"
  fi
  _m=$((_m + 1))
done
e2e_assert_eq "step2_decisions_total" "${_step2_total}" "26" --gate "GATE-GAUNT-10"
e2e_assert_eq "loopelim_due_exits" "${_loopelim_exits}" "M2,M3" --gate "GATE-GAUNT-10"
e2e_assert_eq "limbkernel_due_exits" "${_limbkernel_exits}" "M2,M3" --gate "GATE-GAUNT-10"
e2e_assert_eq "coupling_due_exits" "${_coupling_exits}" "M4,M8" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 6: negative controls on scratch copies of the register
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "RC-11, RC-35, RC-43, decision-scope-invalid (S-18 & regressor), and changed-without-amendment"
SCRATCH="${E2E_WORK_DIR}/scratch_kill_ledger_late"
mkdir -p "${SCRATCH}"
EDITED_FALLBACK_TOML="${SCRATCH}/gates_edited_fallback.toml"
EXPO_COLLISION_TOML="${SCRATCH}/gates_expodomain_collision.toml"
MISSING_DECIDED_TOML="${SCRATCH}/gates_foil_missing_decided.toml"
ENSEMBLE_UNSCOPED_TOML="${SCRATCH}/gates_ensemble_unscoped.toml"
REGRESSOR_NOSCOPE_TOML="${SCRATCH}/gates_regressor_noscope.toml"
LOOPELIM_NOAMD_TOML="${SCRATCH}/gates_loopelim_no_amd.toml"
SEEDS_TOML="${SCRATCH}/seeds_late.toml"

python3 - "${GATES}" "${EDITED_FALLBACK_TOML}" "${EXPO_COLLISION_TOML}" "${MISSING_DECIDED_TOML}" \
  "${ENSEMBLE_UNSCOPED_TOML}" "${REGRESSOR_NOSCOPE_TOML}" "${LOOPELIM_NOAMD_TOML}" "${SEEDS_TOML}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
doc = tomllib.loads(text)

# 1. RC-11: one changed word in KILL-REPLAYPACK's fallback.
anchor = "no single-file packet"
if text.count(anchor) != 1:
    raise SystemExit("KILL-REPLAYPACK fallback anchor not found once")
Path(sys.argv[2]).write_text(text.replace(anchor, "no single-file archive", 1), encoding="utf-8")

# 2. RC-35: KILL-EXPODOMAIN assigned Sensorium's section 20.21.
at = text.index('id = "KILL-EXPODOMAIN"\n')
end = text.index("\n\n", at) + 1
bad_expo = text[at:end].replace('section = "24.22"', 'section = "20.21"', 1)
if bad_expo == text[at:end]:
    raise SystemExit("KILL-EXPODOMAIN section not replaced")
Path(sys.argv[3]).write_text(text[:at] + bad_expo + text[end:], encoding="utf-8")

# 3. RC-43: KILL-FOIL stripped of `decided`.
at = text.index('id = "KILL-FOIL"\n')
end = text.index("\n\n", at) + 1
foil_lines = [l for l in text[at:end].splitlines(keepends=True) if not l.startswith("decided = ")]
Path(sys.argv[4]).write_text(text[:at] + "".join(foil_lines) + text[end:], encoding="utf-8")

# 4. RC-68 (S-18): unscoped decision entry on KILL-ENSEMBLE (`scope_kind = "backend"`).
at = text.index('id = "KILL-ENSEMBLE"\n')
end = text.index("\n\n", at) + 1
entry = ('  { exit = "M3", outcome = "not-fired", adr = "docs/adr/ADR-KILL-ENSEMBLE-M3.md", '
         'date = "2027-04-01", session = "s-decide", receipts = ["' + "29" * 32 + '"] }')
Path(sys.argv[5]).write_text(text[:end] + "decision = [\n" + entry + "\n]\n" + text[end:], encoding="utf-8")

# 5. RC-68: scoped entries on KILL-SYNTH-REGRESSOR stripped of `scope_kind`.
at = text.index('id = "KILL-SYNTH-REGRESSOR"\n')
end = text.index("\n\n", at) + 1
reg_row = "".join(l for l in text[at:end].splitlines(keepends=True) if not l.startswith("scope_kind = "))
reg_entries = (
    '  { exit = "M4", scope = "clause:screening", outcome = "fired", adr = "docs/adr/ADR-KILL-SYNTH-REGRESSOR-M4.md", '
    'date = "2027-04-01", session = "s-decide", receipts = ["' + "29" * 32 + '"] },\n'
    '  { exit = "M4", scope = "clause:comparison", outcome = "not-fired", adr = "docs/adr/ADR-KILL-SYNTH-REGRESSOR-M4.md", '
    'date = "2027-04-01", session = "s-decide", receipts = ["' + "29" * 32 + '"] }'
)
Path(sys.argv[6]).write_text(text[:at] + reg_row + "decision = [\n" + reg_entries + "\n]\n" + text[end:], encoding="utf-8")

# 6. KILL-LOOPELIM with AMD-0018 removed while keeping the 3-clause trigger; seeds hold the defining 2-clause trigger.
marker = "\n[[amendment]]\n"
starts = [i + 1 for i in range(len(text)) if text.startswith(marker, i)] + [len(text)]
cut = None
for a, b in zip(starts, starts[1:]):
    block = text[a:b]
    if 'gate = "KILL-LOOPELIM"\n' in block and 'field = "trigger"\n' in block:
        cut = (a, b)
if cut is None:
    raise SystemExit("KILL-LOOPELIM trigger amendment not found")
Path(sys.argv[7]).write_text(text[:cut[0]] + text[cut[1]:], encoding="utf-8")

amds = doc.get("amendment", [])
introduced = {a["gate"] for a in amds if a["field"] == "introduce"}
first_old = {}
for a in amds:
    if a["field"] != "introduce":
        first_old.setdefault((a["gate"], a["field"]), a["old"])
seeds = []
for g in doc["gate"]:
    if g.get("kind") != "kill" or g["id"] in introduced:
        continue
    seeds.append("[[seed]]")
    seeds.append(f"id = {json.dumps(g['id'], ensure_ascii=False)}")
    for key in ("trigger", "fallback", "decided", "mode"):
        seeds.append(f"{key} = {json.dumps(first_old.get((g['id'], key), g[key]), ensure_ascii=False)}")
    seeds.append("reads = [" + ", ".join(json.dumps(r, ensure_ascii=False) for r in g.get("reads", [])) + "]")
    seeds.append("")
Path(sys.argv[8]).write_text("\n".join(seeds), encoding="utf-8")
PY

e2e_expect_caught "plant_edited_seeded_fallback" --gate "GATE-GAUNT-10" --cx "RC-11" -- \
  "${VALIDATE_REGISTER[@]}" --file "${EDITED_FALLBACK_TOML}" --repo-root "${E2E_REPO_ROOT}" --live-ids "${IDS}" --json
_caught="0"
if grep -qsF "KILL-REPLAYPACK" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "edited_fallback_caught_naming_row" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_expodomain_name_collision" --gate "GATE-GAUNT-10" --cx "RC-35" -- \
  "${VALIDATE_REGISTER[@]}" --file "${EXPO_COLLISION_TOML}" --json
_caught="0"
if grep -qsF "kill-name-collision" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-EXPODOMAIN" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "expodomain_collision_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_late_kill_missing_decided" --gate "GATE-GAUNT-10" --cx "RC-43" -- \
  "${VALIDATE_REGISTER[@]}" --file "${MISSING_DECIDED_TOML}" --json
_caught="0"
if grep -qsF "kill-missing-decided" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-FOIL" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "missing_decided_refused_naming_foil" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_unscoped_ensemble" --gate "GATE-GAUNT-10" --cx "RC-68" -- \
  "${VALIDATE_REGISTER[@]}" --file "${ENSEMBLE_UNSCOPED_TOML}" --json
_caught="0"
if grep -qsF "decision-scope-invalid" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-ENSEMBLE" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "unscoped_ensemble_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_regressor_without_scope_kind" --gate "GATE-GAUNT-10" --cx "RC-68" -- \
  "${VALIDATE_REGISTER[@]}" --file "${REGRESSOR_NOSCOPE_TOML}" --json
_caught="0"
if grep -qsF "decision-scope-invalid" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-SYNTH-REGRESSOR" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "regressor_without_scope_kind_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_loopelim_without_amendment" --gate "GATE-GAUNT-10" --cx "RC-11" -- \
  "${VALIDATE_REGISTER[@]}" --file "${LOOPELIM_NOAMD_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --seeds "${SEEDS_TOML}" --json
_caught="0"
if grep -qsF "changed-without-amendment" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-LOOPELIM" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "loopelim_without_amendment_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Evidence block (claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0)
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
