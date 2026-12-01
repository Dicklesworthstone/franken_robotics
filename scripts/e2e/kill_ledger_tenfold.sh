#!/usr/bin/env bash
# e2e: bead=N40-28 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu
#
# Close-time verification of the ten-fold test's fallback ledger (bead N40-28, §40.5): its seven kill gates, read
# from the committed registries/gates.toml.
#   1. N40-03's live mode, `kill_gate_records.sh --live --ids` on this group's list
#      (crates/frob-conformance/tests/fixtures/kill_ledger/tenfold.ids): every listed row is in the register with
#      its seeded trigger and fallback.
#   2. The register::ledger::tenfold:: unit target (twelve tests, including RC-10, RC-11 and the test's own
#      controls: a planted false certificate, a canary in a transcript, a leak "repaired" by excluding runs).
#   3. validate_register (N40-01) on the committed register: the whole register loads clean.
#   4. Per identifier: the hash of the committed row (validate_register --print-seed-hashes), equal to the list's;
#      its mode, its decided exit, its reread exits and its scope kind.
#   5. Per exit M0 to M8: the seven rows in the kill due list (validate_register --kill-due) beside step 2 and 5
#      (KILL-TENFOLD-LEVER at M1 and M2; the four per-cell rows at M3 and M7; the two standing rows at every exit
#      from M3).
#   6. Negative controls on scratch copies of the register: one changed word of KILL-TENFOLD-LEAK's seeded fallback
#      fails the live list check naming the row (RC-11); KILL-TENFOLD-SPEED's threshold changed by an amendment
#      dated after GATE-TENFOLD-06's first receipt is refused `amended-after-measurement` (RC-10); a cell-scoped
#      entry on KILL-TENFOLD-LEVER is refused `decision-scope-invalid` (RC-68).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "kill_ledger_tenfold" "N40-28" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kill_ledger_tenfold.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES="${E2E_REPO_ROOT}/registries/gates.toml"
IDS="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/kill_ledger/tenfold.ids"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-kill-ledger-tenfold-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

# The validate_register example (N40-01) as an argv prefix: e2e_cmd runs argv, not shell functions.
VALIDATE_REGISTER=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -q -p frob-conformance --example validate_register --)

# ---------------------------------------------------------------------------
# Step 1: N40-03's live mode on this group's list
# ---------------------------------------------------------------------------
e2e_step "live_ids" "kill_gate_records.sh --live --ids on the seven rows"
e2e_assert_file "seed_list_exists" "${IDS}" --gate "GATE-GAUNT-10"
e2e_cmd --name "kill_gate_records_live" -- \
  env "FROB_E2E_CARGO_TARGET_DIR=${CARGO_DIR}" \
  bash "${SCRIPT_DIR}/kill_gate_records.sh" --live --ids "${IDS}"
e2e_assert_eq "live_ids_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: the group's unit tests
# ---------------------------------------------------------------------------
e2e_step "tenfold_unit_suite" "Run the register::ledger::tenfold:: unit target"
e2e_cmd --name "cargo_test_ledger_tenfold" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::ledger::tenfold::
e2e_assert_eq "tenfold_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "tenfold_unit_tests_passed" "${_passed:-0}" "12"

# ---------------------------------------------------------------------------
# Step 3: the committed register loads clean
# ---------------------------------------------------------------------------
e2e_step "validate_register" "validate_register on the committed registries/gates.toml"
e2e_cmd --name "validate_committed_register" --expect-exit "0,3" -- \
  "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "validate_register_ok" "/ok" "true" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: per identifier, the hash of the committed row, its mode, decided exit and scope kind
# ---------------------------------------------------------------------------
e2e_step "seed_hashes" "Hash, mode, decided exit, reread exits and scope kind of each of the seven rows"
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
    print(gid, seeded, printed.get(gid, "missing"), g.get("mode", "missing"), g.get("decided", "missing"),
          g.get("scope_kind", "-"), ",".join(g.get("reread", [])) or "-")
PY
)"
_n_rows=0
_modes=""
_scoped=""
_reread=""
while read -r _id _seeded _committed _mode _decided _scope _rr; do
  [ -n "${_id}" ] || continue
  e2e_metric "seed_hash_${_id}" "${_committed}" "blake3"
  e2e_assert_digest_eq "seed_hash_equals_list_${_id}" "${_committed}" "${_seeded}" --gate "GATE-GAUNT-10"
  e2e_metric "mode_${_id}" "${_mode}" "mode"
  e2e_metric "decided_${_id}" "${_decided}" "milestone"
  e2e_metric "reread_${_id}" "${_rr}" "milestones"
  if [ "${_mode}" != "exit" ]; then
    _modes="${_modes:+${_modes};}${_id}=${_mode}@${_decided}"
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
e2e_assert_eq "listed_rows" "${_n_rows}" "7"
e2e_assert_eq "non_exit_modes" "${_modes}" \
  "KILL-TENFOLD-CERT=standing@M3;KILL-TENFOLD-LEAK=standing@M3" --gate "GATE-GAUNT-10"
e2e_assert_eq "scope_kinds" "${_scoped}" \
  "KILL-TENFOLD-SPEED=cell;KILL-TENFOLD-TIE=cell;KILL-TENFOLD-ADJ=cell;KILL-TENFOLD-REACH=cell" \
  --gate "GATE-GAUNT-10"
e2e_assert_eq "rereads" "${_reread}" \
  "KILL-TENFOLD-SPEED=M7;KILL-TENFOLD-TIE=M7;KILL-TENFOLD-LEVER=M2;KILL-TENFOLD-ADJ=M7;KILL-TENFOLD-REACH=M7" \
  --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 5: the group's rows in the kill due list of each exit
# ---------------------------------------------------------------------------
e2e_step "due_by_exit" "The seven rows due per exit, beside steps 2 and 5"
_expected="0 1 1 6 2 2 2 6 2"
_lever_exits=""
_cert_exits=""
_leak_exits=""
_cell_exits=""
_m=0
for _want in ${_expected}; do
  e2e_cmd --name "kill_due_M${_m}" --expect-exit "0,3" -- \
    "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --kill-due "M${_m}" --json
  _due="$(python3 - "${IDS}" "${E2E_LAST_STDOUT}" <<'PY'
import json
import sys
from pathlib import Path

listed = {l.split()[0] for l in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
          if l.strip() and not l.startswith("#")}
due = [i["gate_id"] for i in json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")).get("kill_due", [])]
mine = [g for g in due if g in listed]
per_cell = ["KILL-TENFOLD-SPEED", "KILL-TENFOLD-TIE", "KILL-TENFOLD-ADJ", "KILL-TENFOLD-REACH"]
flag = lambda gid: "yes" if gid in mine else "no"
cells = sum(1 for g in per_cell if g in mine)
print(len(mine), flag("KILL-TENFOLD-LEVER"), flag("KILL-TENFOLD-CERT"), flag("KILL-TENFOLD-LEAK"), cells)
PY
)"
  read -r _count _lever _cert _leak _cells <<EOF
${_due}
EOF
  e2e_metric "due_rows_M${_m}" "${_count}" "rows" "==" "${_want}" --gate "GATE-GAUNT-10"
  if [ "${_lever}" = "yes" ]; then
    _lever_exits="${_lever_exits:+${_lever_exits},}M${_m}"
  fi
  if [ "${_cert}" = "yes" ]; then
    _cert_exits="${_cert_exits:+${_cert_exits},}M${_m}"
  fi
  if [ "${_leak}" = "yes" ]; then
    _leak_exits="${_leak_exits:+${_leak_exits},}M${_m}"
  fi
  if [ "${_cells}" != "0" ]; then
    _cell_exits="${_cell_exits:+${_cell_exits},}M${_m}=${_cells}"
  fi
  _m=$((_m + 1))
done
e2e_assert_eq "lever_due_exits" "${_lever_exits}" "M1,M2" --gate "GATE-GAUNT-10"
e2e_assert_eq "cert_due_exits" "${_cert_exits}" "M3,M4,M5,M6,M7,M8" --gate "GATE-GAUNT-10"
e2e_assert_eq "leak_due_exits" "${_leak_exits}" "M3,M4,M5,M6,M7,M8" --gate "GATE-GAUNT-10"
e2e_assert_eq "per_cell_due_exits" "${_cell_exits}" "M3=4,M7=4" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 6: negative controls on scratch copies of the register
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "A changed seeded fallback, a threshold changed after its receipt, and a cell-scoped entry on KILL-TENFOLD-LEVER, each caught naming the row"
SCRATCH="${E2E_WORK_DIR}/scratch_kill_ledger_tenfold"
mkdir -p "${SCRATCH}"
EDITED_FALLBACK_TOML="${SCRATCH}/gates_edited_fallback.toml"
LOWERED_TRIGGER_TOML="${SCRATCH}/gates_lowered_trigger.toml"
RECEIPT_TIMES="${SCRATCH}/receipt_times.txt"
CELL_ON_LEVER_TOML="${SCRATCH}/gates_cell_scope_on_lever.toml"
python3 - "${GATES}" "${EDITED_FALLBACK_TOML}" "${LOWERED_TRIGGER_TOML}" "${RECEIPT_TIMES}" "${CELL_ON_LEVER_TOML}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
rows = {g["id"]: g for g in tomllib.loads(text)["gate"]}

# RC-11: one changed word of KILL-TENFOLD-LEAK's seeded fallback.
seeded = "A leak is never repaired by excluding the affected runs"
if text.count(seeded) != 1:
    raise SystemExit("KILL-TENFOLD-LEAK's seeded fallback not found once")
Path(sys.argv[2]).write_text(text.replace(seeded, "A leak is rarely repaired by excluding the affected runs"), encoding="utf-8")

# RC-10: KILL-TENFOLD-SPEED's threshold changed by an amendment dated an hour after GATE-TENFOLD-06's first receipt.
old = rows["KILL-TENFOLD-SPEED"]["trigger"]
new = old.replace("below 3", "below 2", 1)
if new == old:
    raise SystemExit("KILL-TENFOLD-SPEED's trigger does not state its threshold")
live = f"trigger = {json.dumps(old, ensure_ascii=False)}"
if text.count(live) != 1:
    raise SystemExit("KILL-TENFOLD-SPEED's trigger not found once")
lowered = text.replace(live, f"trigger = {json.dumps(new, ensure_ascii=False)}") + (
    "\n[[amendment]]\nid = \"AMD-9028\"\ngate = \"KILL-TENFOLD-SPEED\"\nfield = \"trigger\"\n"
    f"old = {json.dumps(old, ensure_ascii=False)}\nnew = {json.dumps(new, ensure_ascii=False)}\n"
    "reason = \"ratio threshold eased\"\n"
    "date = \"2027-08-01T13:00:00Z\"\ncommit = \"2828282828282828282828282828282828282828\"\n")
Path(sys.argv[3]).write_text(lowered, encoding="utf-8")
Path(sys.argv[4]).write_text("# planted receipt time\nGATE-TENFOLD-06 2027-08-01T12:00:00Z\n", encoding="utf-8")

# RC-68: a cell-scoped entry on KILL-TENFOLD-LEVER, a row decided whole.
at = text.index('id = "KILL-TENFOLD-LEVER"\n')
end = text.index("\n\n", at) + 1
row = text[at:end]
if "scope_kind" in row:
    raise SystemExit("KILL-TENFOLD-LEVER carries a scope_kind")
entry = ('  { exit = "M1", scope = "cell:quadruped", outcome = "not-fired", '
         'adr = "docs/adr/ADR-KILL-TENFOLD-LEVER-M1.md", date = "2027-03-01", session = "s-decide", '
         'receipts = ["' + "1d" * 32 + '"] }')
row = row + "decision = [\n" + entry + "\n]\n"
Path(sys.argv[5]).write_text(text[:at] + row + text[end:], encoding="utf-8")
PY

e2e_expect_caught "plant_edited_seeded_fallback" --gate "GATE-GAUNT-10" --cx "RC-11" -- \
  "${VALIDATE_REGISTER[@]}" --file "${EDITED_FALLBACK_TOML}" --repo-root "${E2E_REPO_ROOT}" --live-ids "${IDS}" --json
_caught="0"
if grep -qsF "KILL-TENFOLD-LEAK" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "edited_fallback_caught_naming_row" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_trigger_lowered_after_receipt" --gate "GATE-GAUNT-10" --cx "RC-10" -- \
  "${VALIDATE_REGISTER[@]}" --file "${LOWERED_TRIGGER_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --receipt-times "${RECEIPT_TIMES}" --json
_caught="0"
if grep -qsF "amended-after-measurement" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-TENFOLD-SPEED" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "changed_threshold_refused_naming_kill_tenfold_speed" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_cell_scope_on_kill_tenfold_lever" --gate "GATE-GAUNT-10" --cx "RC-68" -- \
  "${VALIDATE_REGISTER[@]}" --file "${CELL_ON_LEVER_TOML}" --json
_caught="0"
if grep -qsF "decision-scope-invalid" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-TENFOLD-LEVER" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "cell_scope_on_lever_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Evidence block (claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0)
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
