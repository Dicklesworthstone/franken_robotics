#!/usr/bin/env bash
# e2e: bead=N40-24 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu
#
# Close-time verification of the fallback ledger's second group (bead N40-24, §40.4): the thirty-five kill gates of
# the body (Kinesis, Phylum, Traction, Habitat, Sensorium, Spark and the performance program) and the eight rows
# entered by `introduce` amendment (KILL-HULL, KILL-STRIBECK, KILL-TYRE, KILL-GRANULAR, KILL-SEGMENT,
# KILL-RUNTIMECLOSURE, KILL-CONTINUUM, KILL-CLOSUREROW), read from the committed registries/gates.toml.
#   1. N40-03's live mode, `kill_gate_records.sh --live --ids` on this group's list
#      (crates/frob-conformance/tests/fixtures/kill_ledger/body.ids): every listed row is in the register with its
#      seeded trigger and fallback.
#   2. The register::ledger::body:: unit target (twelve tests, including RC-10, RC-11 and RC-39).
#   3. validate_register (N40-01) on the committed register: the whole register loads clean.
#   4. Per identifier: the hash of the committed row (validate_register --print-seed-hashes), equal to the list's;
#      its mode, its decided exit and its scope kind; KILL-PARITY's three bands as the committed text states them.
#   5. Per exit M0 to M8: the thirty-five seeded rows by decided exit beside the bead's step 2
#      (11, 7, 7, 5, 4, 1 at M2, M3, M4, M5, M6, M8) and in the kill due list (validate_register --kill-due), which
#      adds the re-readings (KILL-POOL at M3, KILL-HARDCONTACT and KILL-DRESSING at M6); the exit of each
#      introduced row.
#   6. Negative controls on scratch copies of the register: one changed character of KILL-FLEET's seeded fallback
#      fails the live list check naming the row (RC-11); KILL-CONTACT's trigger narrowed by an amendment dated after
#      GATE-FID-01's first receipt is refused `amended-after-measurement` (RC-10); Habitat's advected-film trigger
#      entered under the name KILL-FILM is refused `changed-without-amendment` (RC-39); KILL-CLOSUREROW with its
#      `introduce` amendment removed is refused `changed-without-amendment` (RC-70).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "kill_ledger_body" "N40-24" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kill_ledger_body.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES="${E2E_REPO_ROOT}/registries/gates.toml"
IDS="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/kill_ledger/body.ids"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-kill-ledger-body-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

# The validate_register example (N40-01) as an argv prefix: e2e_cmd runs argv, not shell functions.
VALIDATE_REGISTER=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -q -p frob-conformance --example validate_register --)

INTRODUCED="KILL-HULL KILL-STRIBECK KILL-TYRE KILL-GRANULAR KILL-SEGMENT KILL-RUNTIMECLOSURE KILL-CONTINUUM KILL-CLOSUREROW"

# ---------------------------------------------------------------------------
# Step 1: N40-03's live mode on this group's list
# ---------------------------------------------------------------------------
e2e_step "live_ids" "kill_gate_records.sh --live --ids on the thirty-five seeded and eight introduced rows"
e2e_assert_file "seed_list_exists" "${IDS}" --gate "GATE-GAUNT-10"
e2e_cmd --name "kill_gate_records_live" -- \
  env "FROB_E2E_CARGO_TARGET_DIR=${CARGO_DIR}" \
  bash "${SCRIPT_DIR}/kill_gate_records.sh" --live --ids "${IDS}"
e2e_assert_eq "live_ids_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: the group's unit tests
# ---------------------------------------------------------------------------
e2e_step "body_unit_suite" "Run the register::ledger::body:: unit target"
e2e_cmd --name "cargo_test_ledger_body" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::ledger::body::
e2e_assert_eq "body_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "body_unit_tests_passed" "${_passed:-0}" "12"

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
e2e_step "seed_hashes" "Hash, mode, decided exit and scope kind of each of the forty-three rows"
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
_pilot_rows=""
_scoped=""
_reread=""
while read -r _id _seeded _committed _mode _decided _scope _rr; do
  [ -n "${_id}" ] || continue
  e2e_metric "seed_hash_${_id}" "${_committed}" "blake3"
  e2e_assert_digest_eq "seed_hash_equals_list_${_id}" "${_committed}" "${_seeded}" --gate "GATE-GAUNT-10"
  e2e_metric "mode_${_id}" "${_mode}" "mode"
  e2e_metric "decided_${_id}" "${_decided}" "milestone"
  case "${_mode}" in
    exit) ;;
    pilot-before-funding) _pilot_rows="${_pilot_rows:+${_pilot_rows},}${_id}" ;;
    *) _pilot_rows="${_pilot_rows:+${_pilot_rows},}${_id}=${_mode}" ;;
  esac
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
e2e_assert_eq "listed_rows" "${_n_rows}" "43"
e2e_assert_eq "pilot_before_funding_rows" "${_pilot_rows}" \
  "KILL-FAMILYLANE,KILL-FDGRAD,KILL-MESHGPU,KILL-LIVING,KILL-PROXY,KILL-FLEET,KILL-MEGA,KILL-SPECIALIZE,KILL-HULL,KILL-STRIBECK,KILL-TYRE,KILL-GRANULAR,KILL-SEGMENT,KILL-RUNTIMECLOSURE,KILL-CONTINUUM,KILL-CLOSUREROW" \
  --gate "GATE-GAUNT-10"
e2e_assert_eq "scope_kinds" "${_scoped}" \
  "KILL-SHADOW=backend;KILL-HARDCONTACT=backend;KILL-RESPONSE=family;KILL-DRESSING=item;KILL-LIVING=kind;KILL-PROXY=mechanism;KILL-D1=backend" \
  --gate "GATE-GAUNT-10"
e2e_assert_eq "rereads" "${_reread}" "KILL-HARDCONTACT=M6;KILL-DRESSING=M6;KILL-POOL=M3" --gate "GATE-GAUNT-10"

# KILL-PARITY's three bands as the committed text states them.
_bands="$(python3 - "${GATES}" <<'PY'
import sys
import tomllib
from pathlib import Path

g = next(r for r in tomllib.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))["gate"] if r["id"] == "KILL-PARITY")
fires = "below 0.33" in g["trigger"]
defect = "Between 0.33 and 0.67: a recorded defect, one further pass, a disclosure on every Performance claim" in g["fallback"]
print("1" if fires else "0", "1" if defect else "0")
PY
)"
read -r _band_fires _band_defect <<EOF
${_bands}
EOF
e2e_metric "parity_band_fires_below" "0.33" "ratio" --observe
e2e_metric "parity_band_recorded_defect_from" "0.33" "ratio" --observe
e2e_metric "parity_band_inside_tolerance_from" "0.67" "ratio" --observe
e2e_assert_eq "parity_fires_band_stated" "${_band_fires}" "1" --gate "GATE-GAUNT-10"
e2e_assert_eq "parity_defect_band_stated" "${_band_defect}" "1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 5: the group's rows by decided exit and in the kill due list of each exit
# ---------------------------------------------------------------------------
e2e_step "due_by_exit" "The thirty-five seeded rows by decided exit (step 2) and due per exit; the introduced rows' exits"
_decided_counts="$(python3 - "${GATES}" "${IDS}" "${INTRODUCED}" <<'PY'
import sys
import tomllib
from pathlib import Path

listed = {l.split()[0] for l in Path(sys.argv[2]).read_text(encoding="utf-8").splitlines()
          if l.strip() and not l.startswith("#")}
seeded = listed - set(sys.argv[3].split())
rows = tomllib.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))["gate"]
counts = [0] * 9
for g in rows:
    if g["id"] in seeded:
        counts[int(g["decided"][1:])] += 1
print(" ".join(str(c) for c in counts))
PY
)"
_m=0
for _c in ${_decided_counts}; do
  e2e_metric "decided_rows_M${_m}" "${_c}" "rows" --observe
  _m=$((_m + 1))
done
e2e_assert_eq "decided_counts_equal_step_2" "${_decided_counts}" "0 0 11 7 7 5 4 0 1" --gate "GATE-GAUNT-10"

_expected="0 0 11 8 7 5 6 0 1"
_pool_exits=""
_hard_exits=""
_dress_exits=""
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
flag = lambda gid: "yes" if gid in mine else "no"
print(len(mine), flag("KILL-POOL"), flag("KILL-HARDCONTACT"), flag("KILL-DRESSING"), ",".join(intro) or "-")
PY
)"
  read -r _count _pool _hard _dress _intro <<EOF
${_due}
EOF
  e2e_metric "due_rows_M${_m}" "${_count}" "rows" "==" "${_want}" --gate "GATE-GAUNT-10"
  if [ "${_pool}" = "yes" ]; then
    _pool_exits="${_pool_exits:+${_pool_exits},}M${_m}"
  fi
  if [ "${_hard}" = "yes" ]; then
    _hard_exits="${_hard_exits:+${_hard_exits},}M${_m}"
  fi
  if [ "${_dress}" = "yes" ]; then
    _dress_exits="${_dress_exits:+${_dress_exits},}M${_m}"
  fi
  if [ "${_intro}" != "-" ]; then
    _intro_exits="${_intro_exits:+${_intro_exits};}M${_m}=${_intro}"
  fi
  _m=$((_m + 1))
done
e2e_assert_eq "pool_due_exits" "${_pool_exits}" "M2,M3" --gate "GATE-GAUNT-10"
e2e_assert_eq "hardcontact_due_exits" "${_hard_exits}" "M5,M6" --gate "GATE-GAUNT-10"
e2e_assert_eq "dressing_due_exits" "${_dress_exits}" "M5,M6" --gate "GATE-GAUNT-10"
e2e_assert_eq "introduced_due_exits" "${_intro_exits}" \
  "M2=KILL-CLOSUREROW;M3=KILL-SEGMENT;M4=KILL-TYRE;M6=KILL-GRANULAR,KILL-HULL,KILL-RUNTIMECLOSURE,KILL-STRIBECK;M8=KILL-CONTINUUM" \
  --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 6: negative controls on scratch copies of the register
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "A changed seeded fallback, a trigger narrowed after its receipt, the advected-film trigger under KILL-FILM, and an introduced row without its amendment, each caught naming the row"
SCRATCH="${E2E_WORK_DIR}/scratch_kill_ledger_body"
mkdir -p "${SCRATCH}"
EDITED_FALLBACK_TOML="${SCRATCH}/gates_edited_fallback.toml"
NARROWED_TRIGGER_TOML="${SCRATCH}/gates_narrowed_trigger.toml"
RECEIPT_TIMES="${SCRATCH}/receipt_times.txt"
FILM_AS_ADVECT_TOML="${SCRATCH}/gates_film_as_advect.toml"
NO_INTRODUCE_TOML="${SCRATCH}/gates_closurerow_without_amendment.toml"
SEEDS_TOML="${SCRATCH}/seeds.toml"
python3 - "${GATES}" "${EDITED_FALLBACK_TOML}" "${NARROWED_TRIGGER_TOML}" "${RECEIPT_TIMES}" \
  "${FILM_AS_ADVECT_TOML}" "${NO_INTRODUCE_TOML}" "${SEEDS_TOML}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
doc = tomllib.loads(text)
rows = {g["id"]: g for g in doc["gate"]}


def live(gid, key):
    s = f"{key} = {json.dumps(rows[gid][key], ensure_ascii=False)}"
    if text.count(s) != 1:
        raise SystemExit(f"{gid}'s {key} not found once")
    return s


# RC-11: one changed character of KILL-FLEET's seeded fallback.
seeded = "the seeds-only rule stays"
if text.count(seeded) != 1:
    raise SystemExit("KILL-FLEET's seeded fallback not found once")
Path(sys.argv[2]).write_text(text.replace(seeded, "the seeds-only rule stay"), encoding="utf-8")

# RC-10: KILL-CONTACT's trigger narrowed by an amendment dated an hour after GATE-FID-01's first receipt.
old = rows["KILL-CONTACT"]["trigger"]
new = old.replace("on slip or creep", "on slip", 1)
if new == old:
    raise SystemExit("KILL-CONTACT's trigger does not state its creep clause")
narrowed = text.replace(live("KILL-CONTACT", "trigger"), f"trigger = {json.dumps(new, ensure_ascii=False)}") + (
    "\n[[amendment]]\nid = \"AMD-9024\"\ngate = \"KILL-CONTACT\"\nfield = \"trigger\"\n"
    f"old = {json.dumps(old, ensure_ascii=False)}\nnew = {json.dumps(new, ensure_ascii=False)}\n"
    "reason = \"creep clause dropped\"\n"
    "date = \"2027-06-01T13:00:00Z\"\ncommit = \"2424242424242424242424242424242424242424\"\n")
Path(sys.argv[3]).write_text(narrowed, encoding="utf-8")
Path(sys.argv[4]).write_text("# planted receipt time\nGATE-FID-01 2027-06-01T12:00:00Z\n", encoding="utf-8")

# RC-39: Habitat's advected-film trigger entered under the name KILL-FILM, with no amendment.
advect = rows["KILL-ADVECT"]["trigger"]
Path(sys.argv[5]).write_text(
    text.replace(live("KILL-FILM", "trigger"), f"trigger = {json.dumps(advect, ensure_ascii=False)}"),
    encoding="utf-8")

# RC-70: KILL-CLOSUREROW's `introduce` amendment removed.
marker = "\n[[amendment]]\n"
starts = [i + 1 for i in range(len(text)) if text.startswith(marker, i)] + [len(text)]
cut = None
for a, b in zip(starts, starts[1:]):
    block = text[a:b]
    if 'gate = "KILL-CLOSUREROW"\n' in block and 'field = "introduce"\n' in block:
        cut = (a, b)
if cut is None:
    raise SystemExit("KILL-CLOSUREROW's introduce amendment not found")
Path(sys.argv[6]).write_text(text[:cut[0]] + text[cut[1]:], encoding="utf-8")

# The seeds: the replay base of every kill row (its current text, or for an amended field the amendment's `old`);
# rows entered by `introduce` replay from it and are not seeded.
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
Path(sys.argv[7]).write_text("\n".join(seeds), encoding="utf-8")
PY

e2e_expect_caught "plant_edited_seeded_fallback" --gate "GATE-GAUNT-10" --cx "RC-11" -- \
  "${VALIDATE_REGISTER[@]}" --file "${EDITED_FALLBACK_TOML}" --repo-root "${E2E_REPO_ROOT}" --live-ids "${IDS}" --json
_caught="0"
if grep -qsF "KILL-FLEET" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "edited_fallback_caught_naming_row" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_trigger_narrowed_after_receipt" --gate "GATE-GAUNT-10" --cx "RC-10" -- \
  "${VALIDATE_REGISTER[@]}" --file "${NARROWED_TRIGGER_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --receipt-times "${RECEIPT_TIMES}" --json
_caught="0"
if grep -qsF "amended-after-measurement" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-CONTACT" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "narrowed_trigger_refused_naming_kill_contact" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_advect_trigger_under_kill_film" --gate "GATE-GAUNT-10" --cx "RC-39" -- \
  "${VALIDATE_REGISTER[@]}" --file "${FILM_AS_ADVECT_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --seeds "${SEEDS_TOML}" --json
_caught="0"
if grep -qsF "changed-without-amendment" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-FILM" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "advect_trigger_under_kill_film_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_introduced_row_without_amendment" --gate "GATE-GAUNT-10" --cx "RC-70" -- \
  "${VALIDATE_REGISTER[@]}" --file "${NO_INTRODUCE_TOML}" --repo-root "${E2E_REPO_ROOT}" \
  --seeds "${SEEDS_TOML}" --json
_caught="0"
if grep -qsF "changed-without-amendment" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-CLOSUREROW" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "closurerow_without_amendment_refused" "${_caught}" "1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Evidence block (claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0)
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
