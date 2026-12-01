#!/usr/bin/env bash
# e2e: bead=N40-26 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu
#
# Close-time verification of the fallback ledger's fourth group (bead N40-26, §40.4): the twenty-eight kill gates of
# mission queries and synthesis (Augur), adversarial worlds (Nemesis), counterfactual debugging (Autopsy) and the
# studio loop (Atelier), KILL-AUGUR-PROBE's added trigger, and the two rows entered by `introduce` amendment
# (KILL-AUGUR-SOS, KILL-AUGUR-FAMILYKERNEL), read from the committed registries/gates.toml.
#   1. N40-03's live mode, `kill_gate_records.sh --live --ids` on this group's list
#      (crates/frob-conformance/tests/fixtures/kill_ledger/mind2.ids): every listed row is in the register with
#      its current trigger and fallback.
#   2. The register::ledger::mind2:: unit target (fifteen tests, including RC-10, RC-11, RC-41 and RC-70).
#   3. validate_register (N40-01) on the committed register: the whole register loads clean.
#   4. Per identifier: the hash of the committed row (validate_register --print-seed-hashes), equal to the list's;
#      its mode and its decided exit.
#   5. Per exit M0 to M8: the twenty-eight seeded rows in the kill due list (validate_register --kill-due), beside
#      the bead's step 2 with the standing rows at every later exit and KILL-AUGUR-REGION's re-reading at M4
#      (0, 1, 1, 12, 14, 2, 4, 2, 5); the standing rows' due exits; the exit of the introduced rows.
#   6. Negative controls on scratch copies of the register: one changed character of KILL-AUTOPSY's seeded fallback
#      fails the live list check naming the row (RC-11); KILL-RARE's trigger lowered by an amendment dated after
#      GATE-NEMESIS-05's first receipt is refused `amended-after-measurement` (RC-10); KILL-AUGUR-SOS with its
#      `introduce` amendment removed, every other kill row seeded, is refused `changed-without-amendment` (RC-70).
#      RC-41 (a false certificate found and its proof kind left in service) is the unit target's.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "kill_ledger_mind2" "N40-26" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kill_ledger_mind2.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES="${E2E_REPO_ROOT}/registries/gates.toml"
IDS="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/kill_ledger/mind2.ids"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-kill-ledger-mind2-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

# The validate_register example (N40-01) as an argv prefix: e2e_cmd runs argv, not shell functions.
VALIDATE_REGISTER=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -q -p frob-conformance --example validate_register --)

INTRODUCED="KILL-AUGUR-SOS KILL-AUGUR-FAMILYKERNEL"

# ---------------------------------------------------------------------------
# Step 1: N40-03's live mode on this group's list
# ---------------------------------------------------------------------------
e2e_step "live_ids" "kill_gate_records.sh --live --ids on the twenty-eight seeded and two introduced rows"
e2e_assert_file "seed_list_exists" "${IDS}" --gate "GATE-GAUNT-10"
e2e_cmd --name "kill_gate_records_live" -- \
  env "FROB_E2E_CARGO_TARGET_DIR=${CARGO_DIR}" \
  bash "${SCRIPT_DIR}/kill_gate_records.sh" --live --ids "${IDS}"
e2e_assert_eq "live_ids_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: the group's unit tests
# ---------------------------------------------------------------------------
e2e_step "mind2_unit_suite" "Run the register::ledger::mind2:: unit target"
e2e_cmd --name "cargo_test_ledger_mind2" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::ledger::mind2::
e2e_assert_eq "mind2_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "mind2_unit_tests_passed" "${_passed:-0}" "15"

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
e2e_step "seed_hashes" "Hash, mode and decided exit of each of the thirty rows"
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
e2e_assert_eq "listed_rows" "${_n_rows}" "30"
e2e_assert_eq "non_exit_modes" "${_modes}" \
  "KILL-AUGUR-FALSECERT=standing@M1;KILL-AUGUR-REUSE=standing@M3;KILL-AUGUR-SOS=pilot-before-funding@M4;KILL-AUGUR-FAMILYKERNEL=pilot-before-funding@M4" \
  --gate "GATE-GAUNT-10"
e2e_assert_eq "scope_kinds" "${_scoped}" \
  "KILL-AUGUR-CUTS=half;KILL-AUGUR-FALSECERT=proofkind;KILL-AUGUR-TIE=cell" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 5: the group's rows in the kill due list of each exit
# ---------------------------------------------------------------------------
e2e_step "due_by_exit" "The twenty-eight seeded rows due per exit, beside the bead's step 2; standing and introduced rows' exits"
_expected="0 1 1 12 14 2 4 2 5"
_falsecert_exits=""
_reuse_exits=""
_intro_exits=""
_m=0
for _want in ${_expected}; do
  e2e_cmd --name "kill_due_M${_m}" --expect-exit "0,3" -- \
    "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --kill-due "M${_m}" --json
  _due="$(python3 - "${IDS}" "${E2E_LAST_STDOUT}" "${INTRODUCED}" <<'PY'
import json
import sys
from pathlib import Path

listed = {l.split()[0] for l in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
          if l.strip() and not l.startswith("#")}
introduced = set(sys.argv[3].split())
seeded = listed - introduced
due = [i["gate_id"] for i in json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")).get("kill_due", [])]
mine = [g for g in due if g in seeded]
intro = sorted(g for g in due if g in introduced)
print(len(mine), "yes" if "KILL-AUGUR-FALSECERT" in mine else "no", "yes" if "KILL-AUGUR-REUSE" in mine else "no",
      ",".join(intro) or "-")
PY
)"
  read -r _count _fc _ru _intro <<EOF
${_due}
EOF
  e2e_metric "due_rows_M${_m}" "${_count}" "rows" "==" "${_want}" --gate "GATE-GAUNT-10"
  if [ "${_fc}" = "yes" ]; then
    _falsecert_exits="${_falsecert_exits:+${_falsecert_exits},}M${_m}"
  fi
  if [ "${_ru}" = "yes" ]; then
    _reuse_exits="${_reuse_exits:+${_reuse_exits},}M${_m}"
  fi
  if [ "${_intro}" != "-" ]; then
    _intro_exits="${_intro_exits:+${_intro_exits};}M${_m}=${_intro}"
  fi
  _m=$((_m + 1))
done
e2e_assert_eq "falsecert_due_exits" "${_falsecert_exits}" "M1,M2,M3,M4,M5,M6,M7,M8" --gate "GATE-GAUNT-10"
e2e_assert_eq "augur_reuse_due_exits" "${_reuse_exits}" "M3,M4,M5,M6,M7,M8" --gate "GATE-GAUNT-10"
e2e_assert_eq "introduced_due_exits" "${_intro_exits}" "M4=KILL-AUGUR-FAMILYKERNEL,KILL-AUGUR-SOS" \
  --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 6: negative controls on scratch copies of the register
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "A changed seeded fallback, a trigger lowered after its receipt, and an introduced row without its amendment, each caught naming the row"
SCRATCH="${E2E_WORK_DIR}/scratch_kill_ledger_mind2"
mkdir -p "${SCRATCH}"
EDITED_FALLBACK_TOML="${SCRATCH}/gates_edited_fallback.toml"
LOWERED_TRIGGER_TOML="${SCRATCH}/gates_lowered_trigger.toml"
RECEIPT_TIMES="${SCRATCH}/receipt_times.txt"
NO_INTRODUCE_TOML="${SCRATCH}/gates_sos_without_amendment.toml"
OTHER_SEEDS_TOML="${SCRATCH}/seeds_without_sos.toml"
python3 - "${GATES}" "${EDITED_FALLBACK_TOML}" "${LOWERED_TRIGGER_TOML}" "${RECEIPT_TIMES}" \
  "${NO_INTRODUCE_TOML}" "${OTHER_SEEDS_TOML}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")

# RC-11: one changed character of KILL-AUTOPSY's seeded fallback.
seeded = "coalitions and Shapley summaries are removed"
if text.count(seeded) != 1:
    raise SystemExit("KILL-AUTOPSY's seeded fallback not found once")
Path(sys.argv[2]).write_text(text.replace(seeded, "coalitions and Shapley summaries are removes"), encoding="utf-8")

# RC-10: KILL-RARE's trigger lowered by an amendment dated an hour after GATE-NEMESIS-05's first receipt.
doc = tomllib.loads(text)
rare = next(g for g in doc["gate"] if g["id"] == "KILL-RARE")
old = rare["trigger"]
new = old.replace("below 10 times", "below 5 times", 1)
if new == old:
    raise SystemExit("KILL-RARE's trigger does not state its gain threshold")
live = f"trigger = {json.dumps(old, ensure_ascii=False)}"
if text.count(live) != 1:
    raise SystemExit("KILL-RARE's trigger not found once")
lowered = text.replace(live, f"trigger = {json.dumps(new, ensure_ascii=False)}") + (
    "\n[[amendment]]\nid = \"AMD-9026\"\ngate = \"KILL-RARE\"\nfield = \"trigger\"\n"
    f"old = {json.dumps(old, ensure_ascii=False)}\nnew = {json.dumps(new, ensure_ascii=False)}\n"
    "reason = \"gain threshold lowered\"\n"
    "date = \"2028-03-01T13:00:00Z\"\ncommit = \"2626262626262626262626262626262626262626\"\n")
Path(sys.argv[3]).write_text(lowered, encoding="utf-8")
Path(sys.argv[4]).write_text("# planted receipt time\nGATE-NEMESIS-05 2028-03-01T12:00:00Z\n", encoding="utf-8")

# RC-70: KILL-AUGUR-SOS's `introduce` amendment removed. The seeds are the replay base of every other kill row:
# its current text, or for an amended field the amendment's `old`; rows entered by `introduce` replay from it.
marker = "\n[[amendment]]\n"
starts = [i + 1 for i in range(len(text)) if text.startswith(marker, i)] + [len(text)]
cut = None
for a, b in zip(starts, starts[1:]):
    block = text[a:b]
    if 'gate = "KILL-AUGUR-SOS"\n' in block and 'field = "introduce"\n' in block:
        cut = (a, b)
if cut is None:
    raise SystemExit("KILL-AUGUR-SOS's introduce amendment not found")
Path(sys.argv[5]).write_text(text[:cut[0]] + text[cut[1]:], encoding="utf-8")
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
Path(sys.argv[6]).write_text("\n".join(seeds), encoding="utf-8")
PY

e2e_expect_caught "plant_edited_seeded_fallback" --gate "GATE-GAUNT-10" --cx "RC-11" -- \
  "${VALIDATE_REGISTER[@]}" --file "${EDITED_FALLBACK_TOML}" --repo-root "${E2E_REPO_ROOT}" --live-ids "${IDS}" --json
_caught="0"
if grep -qsF "KILL-AUTOPSY" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "edited_fallback_caught_naming_row" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_trigger_lowered_after_receipt" --gate "GATE-GAUNT-10" --cx "RC-10" -- \
  "${VALIDATE_REGISTER[@]}" --file "${LOWERED_TRIGGER_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --receipt-times "${RECEIPT_TIMES}" --json
_caught="0"
if grep -qsF "amended-after-measurement" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-RARE" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "lowered_trigger_refused_naming_kill_rare" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_introduced_row_without_amendment" --gate "GATE-GAUNT-10" --cx "RC-70" -- \
  "${VALIDATE_REGISTER[@]}" --file "${NO_INTRODUCE_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --seeds "${OTHER_SEEDS_TOML}" --json
_caught="0"
if grep -qsF "changed-without-amendment" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-AUGUR-SOS" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "sos_without_amendment_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Evidence block (claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0)
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
