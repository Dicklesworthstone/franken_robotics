#!/usr/bin/env bash
# e2e: bead=N40-25 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu
#
# Close-time verification of the fallback ledger's third group (bead N40-25, §40.4): the seventeen kill gates of
# estimation and control (Reflex, with gaits and shields), learning (Cortex) and tasks and requirements (Arena),
# read from the committed registries/gates.toml.
#   1. N40-03's live mode, `kill_gate_records.sh --live --ids` on this group's list
#      (crates/frob-conformance/tests/fixtures/kill_ledger/mind1.ids): every listed row is in the register with
#      its seeded trigger and fallback.
#   2. The register::ledger::mind1:: unit target (ten tests, including RC-10, RC-11 and RC-40).
#   3. validate_register (N40-01) on the committed register: the whole register loads clean.
#   4. Per identifier: the hash of the committed row (validate_register --print-seed-hashes), equal to the list's;
#      its mode, its decided exit and its scope kind.
#   5. Per exit M0 to M8: the seventeen rows in the kill due list (validate_register --kill-due), beside the bead's
#      step 2 (1, 3, 10, 3 at M2, M3, M4, M8); KILL-ENERGY's exit (M4, not M3).
#   6. Negative controls on scratch copies of the register: one changed character of KILL-INHERIT's seeded fallback
#      fails the live list check naming the row (RC-11); KILL-DISTILL's trigger lowered by an amendment dated after
#      GATE-CORTEX-14's first receipt is refused `amended-after-measurement` (RC-10); per-algorithm entries on
#      KILL-ALTALGO with its `scope_kind` removed are refused `decision-scope-invalid` (RC-68). RC-40 (KILL-FAMILY
#      read as a disjunction) is the unit target's.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "kill_ledger_mind1" "N40-25" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kill_ledger_mind1.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES="${E2E_REPO_ROOT}/registries/gates.toml"
IDS="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/kill_ledger/mind1.ids"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-kill-ledger-mind1-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

# The validate_register example (N40-01) as an argv prefix: e2e_cmd runs argv, not shell functions.
VALIDATE_REGISTER=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -q -p frob-conformance --example validate_register --)

# ---------------------------------------------------------------------------
# Step 1: N40-03's live mode on this group's list
# ---------------------------------------------------------------------------
e2e_step "live_ids" "kill_gate_records.sh --live --ids on the seventeen seeded rows"
e2e_assert_file "seed_list_exists" "${IDS}" --gate "GATE-GAUNT-10"
e2e_cmd --name "kill_gate_records_live" -- \
  env "FROB_E2E_CARGO_TARGET_DIR=${CARGO_DIR}" \
  bash "${SCRIPT_DIR}/kill_gate_records.sh" --live --ids "${IDS}"
e2e_assert_eq "live_ids_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: the group's unit tests
# ---------------------------------------------------------------------------
e2e_step "mind1_unit_suite" "Run the register::ledger::mind1:: unit target"
e2e_cmd --name "cargo_test_ledger_mind1" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::ledger::mind1::
e2e_assert_eq "mind1_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "mind1_unit_tests_passed" "${_passed:-0}" "10"

# ---------------------------------------------------------------------------
# Step 3: the committed register loads clean
# ---------------------------------------------------------------------------
e2e_step "validate_register" "validate_register on the committed registries/gates.toml"
e2e_cmd --name "validate_committed_register" --expect-exit "0,3" -- \
  "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "validate_register_ok" "/ok" "true" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: per identifier, the hash of the committed row, its mode and its decided exit
# ---------------------------------------------------------------------------
e2e_step "seed_hashes" "Hash, mode, decided exit and scope kind of each of the seventeen rows"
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
          g.get("scope_kind", "-"))
PY
)"
_n_rows=0
_modes=""
_scoped=""
while read -r _id _seeded _committed _mode _decided _scope; do
  [ -n "${_id}" ] || continue
  e2e_metric "seed_hash_${_id}" "${_committed}" "blake3"
  e2e_assert_digest_eq "seed_hash_equals_list_${_id}" "${_committed}" "${_seeded}" --gate "GATE-GAUNT-10"
  e2e_metric "mode_${_id}" "${_mode}" "mode"
  e2e_metric "decided_${_id}" "${_decided}" "milestone"
  if [ "${_mode}" != "exit" ]; then
    _modes="${_modes:+${_modes};}${_id}=${_mode}@${_decided}"
  fi
  if [ "${_scope}" != "-" ]; then
    _scoped="${_scoped:+${_scoped};}${_id}=${_scope}"
  fi
  _n_rows=$((_n_rows + 1))
done <<EOF
${_rows}
EOF
e2e_assert_eq "listed_rows" "${_n_rows}" "17"
e2e_assert_eq "non_exit_modes" "${_modes}" \
  "KILL-ALTALGO=pilot-before-funding@M4" \
  --gate "GATE-GAUNT-10"
e2e_assert_eq "scope_kinds" "${_scoped}" \
  "KILL-ALTALGO=algorithm" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 5: the group's rows in the kill due list of each exit
# ---------------------------------------------------------------------------
e2e_step "due_by_exit" "The seventeen rows due per exit, beside the bead's step 2; KILL-ENERGY's exit"
_expected="0 0 1 3 10 0 0 0 3"
_energy_exits=""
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
print(len(mine), "yes" if "KILL-ENERGY" in mine else "no")
PY
)"
  read -r _count _energy <<EOF
${_due}
EOF
  e2e_metric "due_rows_M${_m}" "${_count}" "rows" "==" "${_want}" --gate "GATE-GAUNT-10"
  if [ "${_energy}" = "yes" ]; then
    _energy_exits="${_energy_exits:+${_energy_exits},}M${_m}"
  fi
  _m=$((_m + 1))
done
e2e_assert_eq "energy_due_exits" "${_energy_exits}" "M4" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 6: negative controls on scratch copies of the register
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "A changed seeded fallback, a trigger lowered after its receipt, and per-algorithm entries on an unscoped KILL-ALTALGO, each caught naming the row"
SCRATCH="${E2E_WORK_DIR}/scratch_kill_ledger_mind1"
mkdir -p "${SCRATCH}"
EDITED_FALLBACK_TOML="${SCRATCH}/gates_edited_fallback.toml"
LOWERED_TRIGGER_TOML="${SCRATCH}/gates_lowered_trigger.toml"
RECEIPT_TIMES="${SCRATCH}/receipt_times.txt"
UNSCOPED_TOML="${SCRATCH}/gates_altalgo_unscoped.toml"
python3 - "${GATES}" "${EDITED_FALLBACK_TOML}" "${LOWERED_TRIGGER_TOML}" "${RECEIPT_TIMES}" "${UNSCOPED_TOML}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
rows = {g["id"]: g for g in tomllib.loads(text)["gate"]}

# RC-11: one changed character of KILL-INHERIT's seeded fallback.
seeded = "the mapping table is kept for loading policies"
if text.count(seeded) != 1:
    raise SystemExit("KILL-INHERIT's seeded fallback not found once")
Path(sys.argv[2]).write_text(text.replace(seeded, "the mapping table is kept for loading polices"), encoding="utf-8")

# RC-10: KILL-DISTILL's trigger lowered by an amendment dated an hour after GATE-CORTEX-14's first receipt.
old = rows["KILL-DISTILL"]["trigger"]
new = old.replace("below 70%", "below 60%", 1)
if new == old:
    raise SystemExit("KILL-DISTILL's trigger does not state its threshold")
live = f"trigger = {json.dumps(old, ensure_ascii=False)}"
if text.count(live) != 1:
    raise SystemExit("KILL-DISTILL's trigger not found once")
lowered = text.replace(live, f"trigger = {json.dumps(new, ensure_ascii=False)}") + (
    "\n[[amendment]]\nid = \"AMD-9025\"\ngate = \"KILL-DISTILL\"\nfield = \"trigger\"\n"
    f"old = {json.dumps(old, ensure_ascii=False)}\nnew = {json.dumps(new, ensure_ascii=False)}\n"
    "reason = \"students closer than expected\"\n"
    "date = \"2027-09-01T13:00:00Z\"\ncommit = \"2525252525252525252525252525252525252525\"\n")
Path(sys.argv[3]).write_text(lowered, encoding="utf-8")
Path(sys.argv[4]).write_text("# planted receipt time\nGATE-CORTEX-14 2027-09-01T12:00:00Z\n", encoding="utf-8")

# RC-68: two per-algorithm entries on KILL-ALTALGO with its scope_kind removed.
at = text.index('id = "KILL-ALTALGO"\n')
end = text.index("\n\n", at) + 1
row = text[at:end]
if row.count('scope_kind = "algorithm"\n') != 1:
    raise SystemExit("KILL-ALTALGO does not carry scope_kind = \"algorithm\"")
entries = ",\n".join(
    f'  {{ exit = "M4", scope = "algorithm:{a}", outcome = "{o}", adr = "docs/adr/ADR-KILL-ALTALGO-M4.md", '
    'date = "2027-04-01", session = "s-decide", receipts = ["' + "ef" * 32 + '"] }'
    for a, o in (("sac", "fired"), ("td3", "not-fired")))
row = row.replace('scope_kind = "algorithm"\n', "") + "decision = [\n" + entries + "\n]\n"
Path(sys.argv[5]).write_text(text[:at] + row + text[end:], encoding="utf-8")
PY

e2e_expect_caught "plant_edited_seeded_fallback" --gate "GATE-GAUNT-10" --cx "RC-11" -- \
  "${VALIDATE_REGISTER[@]}" --file "${EDITED_FALLBACK_TOML}" --repo-root "${E2E_REPO_ROOT}" --live-ids "${IDS}" --json
_caught="0"
if grep -qsF "KILL-INHERIT" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "edited_fallback_caught_naming_row" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_trigger_lowered_after_receipt" --gate "GATE-GAUNT-10" --cx "RC-10" -- \
  "${VALIDATE_REGISTER[@]}" --file "${LOWERED_TRIGGER_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --receipt-times "${RECEIPT_TIMES}" --json
_caught="0"
if grep -qsF "amended-after-measurement" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-DISTILL" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "lowered_trigger_refused_naming_kill_distill" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_altalgo_entries_without_scope_kind" --gate "GATE-GAUNT-10" --cx "RC-68" -- \
  "${VALIDATE_REGISTER[@]}" --file "${UNSCOPED_TOML}" --json
_caught="0"
if grep -qsF "decision-scope-invalid" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-ALTALGO" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "unscoped_altalgo_entries_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Evidence block (claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0)
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
