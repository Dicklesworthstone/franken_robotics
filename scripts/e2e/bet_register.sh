#!/usr/bin/env bash
# e2e: bead=N00-28 milestone=M0 labels=bet,frob-conformance,gauntlet,m0,registry,solid,tenfold,test seed=0 timeout_s=600 needs=cpu plants=pass-without-control,empty-bet21-fallback,legged-quadruped,missing-m7-clause,nondeciding-source
#
# End-to-end verification of the FrankenRobotics bet register (`N00-28`, §4, §40.5, §43.12):
#   1. live_register: `bets status --json` and `bets check --json` against live
#      `crates/frob-conformance/registry/bets.toml` and `registries/gates.toml`
#      (37 base bets, 3 thesis bets, 4 no-kill bets, all 37 `Untested` at M0).
#      Planted `empty-bet21-fallback` clears BET-21's fallback text and asserts check exit 0,
#      which fails and proves empty fallback text is rejected.
#   2. scratch_all_open: scratch gate registry with all deciding gates `not-run` -> 37 untested.
#   3. scratch_one_held: scratch gate registry where BET-09's `GATE-SPARK-04` passes with caught
#      control `NC-0001` -> held=1, untested=36 (planted `pass-without-control` strips controls=[]
#      and asserts held=1, which fails and proves a pass without a control is never counted).
#   4. scratch_one_killed: scratch gate registry where `KILL-METAL` is fired -> falsified=1,
#      untested=36, and BET-09 capability prints under its fallback's name.
#   5. negative_controls: plain-mode `e2e_expect_caught` check for empty BET-21 fallback text.
#   6. RC2-53: compare M3 and M7 on the same scratch publication and check the
#      winner and recovery clauses through the real CLI. Never record a live gate.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bet_register" "N00-28" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bet_register.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-bet-register-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"
LIVE_BETS="${E2E_REPO_ROOT}/crates/frob-conformance/registry/bets.toml"
LIVE_GATES="${E2E_REPO_ROOT}/registries/gates.toml"

if [ -n "${FROB_BETS_BIN:-}" ] && [ -x "${FROB_BETS_BIN}" ]; then
  BETS_BIN="${FROB_BETS_BIN}"
elif [ -x "${CARGO_DIR}/debug/examples/bets" ]; then
  BETS_BIN="${CARGO_DIR}/debug/examples/bets"
else
  FROB_ENVELOPE_LOG_FILE="${E2E_WORK_DIR}/build_bets_envelope.ndjson" \
    frob_envelope_run --class E0 -- \
    env RCH_REQUIRE_REMOTE=1 "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --offline -j 1 -q --manifest-path "${MANIFEST}" \
    -p frob-conformance --example bets
  BETS_BIN="${CARGO_DIR}/debug/examples/bets"
fi

# ---------------------------------------------------------------------------
# Step 1: live_register (status --json and check --json against live repo)
# ---------------------------------------------------------------------------
e2e_step "live_register" "Run bets status --json and check --json against live bet and gate registries"

CHECK_BETS_PATH="${LIVE_BETS}"
CHECK_EXIT_ASSERT="live_check_exit"
if e2e_plant "empty-bet21-fallback"; then
  CHECK_BETS_PATH="${E2E_WORK_DIR}/bets_empty_bet21_fallback.toml"
  python3 -c '
import sys
from pathlib import Path
src, dst = Path(sys.argv[1]), Path(sys.argv[2])
text = src.read_text(encoding="utf-8")
old = "fallback = { text = \"Fixed-n exact confirmation with a hard cap on submissions per campaign; nothing is called qualified until the fallback is in force\", kill_gate = \"\" }"
new = "fallback = { text = \"\", kill_gate = \"\" }"
assert old in text, "BET-21 fallback target missing"
dst.write_text(text.replace(old, new, 1), encoding="utf-8")
' "${LIVE_BETS}" "${CHECK_BETS_PATH}"
  CHECK_EXIT_ASSERT="empty-bet21-fallback:live_check_exit"
fi

e2e_cmd --name bets_live_check --expect-exit 0,3 -- \
  "${BETS_BIN}" check --bets "${CHECK_BETS_PATH}" --gates "${LIVE_GATES}" --json
e2e_assert_eq "${CHECK_EXIT_ASSERT}" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name bets_live_status -- \
  "${BETS_BIN}" status --bets "${LIVE_BETS}" --gates "${LIVE_GATES}" --json
e2e_assert_eq "live_status_exit" "${E2E_LAST_EXIT}" "0"

LIVE_JSON="${E2E_WORK_DIR}/live_status.json"
tail -n 1 "${E2E_LAST_STDOUT}" > "${LIVE_JSON}"

LIVE_TOTAL="$(e2e_get --file "${LIVE_JSON}" "/summary/total")"
LIVE_BASE37="$(e2e_get --file "${LIVE_JSON}" "/summary/base_37")"
LIVE_THESIS="$(e2e_get --file "${LIVE_JSON}" "/summary/thesis")"
LIVE_NOKILL="$(e2e_get --file "${LIVE_JSON}" "/summary/no_kill")"
LIVE_UNTESTED="$(e2e_get --file "${LIVE_JSON}" "/summary/untested")"
LIVE_HELD="$(e2e_get --file "${LIVE_JSON}" "/summary/held")"
LIVE_HIP="$(e2e_get --file "${LIVE_JSON}" "/summary/held_in_part")"
LIVE_FALSIFIED="$(e2e_get --file "${LIVE_JSON}" "/summary/falsified")"

e2e_metric "live_base_37" "${LIVE_BASE37}" "bets" "==" "37"
e2e_metric "live_untested" "${LIVE_UNTESTED}" "bets" "==" "${LIVE_TOTAL}"
e2e_metric "live_held" "${LIVE_HELD}" "bets" "==" "0"
e2e_metric "live_held_in_part" "${LIVE_HIP}" "bets" "==" "0"
e2e_metric "live_falsified" "${LIVE_FALSIFIED}" "bets" "==" "0"

e2e_assert_num "live_base_37_exact" "${LIVE_BASE37}" "==" "37"
e2e_assert_num "live_thesis_exact" "${LIVE_THESIS}" "==" "3"
e2e_assert_num "live_no_kill_exact" "${LIVE_NOKILL}" "==" "4"
e2e_assert_num "live_all_untested_at_m0" "${LIVE_UNTESTED}" "==" "${LIVE_TOTAL}"
e2e_assert_num "live_held_zero" "${LIVE_HELD}" "==" "0"
e2e_assert_num "live_falsified_zero" "${LIVE_FALSIFIED}" "==" "0"

# ---------------------------------------------------------------------------
# Step 2: scratch_all_open (all deciding gates explicitly not-run)
# ---------------------------------------------------------------------------
e2e_step "scratch_all_open" "Run bets status --json against scratch gate registry with all gates open"

OPEN_GATES="${E2E_WORK_DIR}/gates_all_open.toml"
printf '%s\n' \
  '# synthetic scratch gate registry (all open)' \
  'schema = "frob.gates/1"' \
  '' \
  '[[gate]]' \
  'id = "GATE-SPARK-04"' \
  'claim = "performance"' \
  'threshold = ">= 0.25 of one RTX 4090"' \
  'milestone = "M2"' \
  'controls = ["NC-0001"]' \
  '' \
  '[[gate.part]]' \
  'milestone = "M2"' \
  'status = "not-run"' \
  'measured = ""' \
  > "${OPEN_GATES}"

e2e_cmd --name bets_scratch_open -- \
  "${BETS_BIN}" status --bets "${LIVE_BETS}" --gates "${OPEN_GATES}" --json
e2e_assert_eq "scratch_open_exit" "${E2E_LAST_EXIT}" "0"

OPEN_JSON="${E2E_WORK_DIR}/open_status.json"
tail -n 1 "${E2E_LAST_STDOUT}" > "${OPEN_JSON}"
OPEN_UNTESTED="$(e2e_get --file "${OPEN_JSON}" "/summary/untested")"
OPEN_HELD="$(e2e_get --file "${OPEN_JSON}" "/summary/held")"
OPEN_FALSIFIED="$(e2e_get --file "${OPEN_JSON}" "/summary/falsified")"

e2e_assert_num "scratch_open_untested_all" "${OPEN_UNTESTED}" "==" "${LIVE_TOTAL}"
e2e_assert_num "scratch_open_held_0" "${OPEN_HELD}" "==" "0"
e2e_assert_num "scratch_open_falsified_0" "${OPEN_FALSIFIED}" "==" "0"

# ---------------------------------------------------------------------------
# Step 3: scratch_one_held (BET-09 GATE-SPARK-04 passed with caught control)
# ---------------------------------------------------------------------------
e2e_step "scratch_one_held" "Run bets status --json with BET-09 GATE-SPARK-04 passed and control caught"

HELD_GATES="${E2E_WORK_DIR}/gates_one_held.toml"
HELD_CONTROLS='["NC-0001"]'
HELD_ASSERT="scratch_held_count_1"
if e2e_plant "pass-without-control"; then
  HELD_CONTROLS='[]'
  HELD_ASSERT="pass-without-control:scratch_held_count_1"
fi

printf '%s\n' \
  '# synthetic scratch gate registry (BET-09 passed)' \
  'schema = "frob.gates/1"' \
  '' \
  '[[gate]]' \
  'id = "GATE-SPARK-04"' \
  'claim = "performance"' \
  'threshold = ">= 0.25 of one RTX 4090"' \
  'milestone = "M2"' \
  "controls = ${HELD_CONTROLS}" \
  '' \
  '[[gate.part]]' \
  'milestone = "M2"' \
  'status = "pass"' \
  'measured = "metal_throughput_ratio_vs_4090=0.38"' \
  'controls_caught = true' \
  'recorded = { date = "2026-12-05", session = "session:fresh-reviewer", implemented_by = "session:builder-a" }' \
  > "${HELD_GATES}"

e2e_cmd --name bets_scratch_held -- \
  "${BETS_BIN}" status --bets "${LIVE_BETS}" --gates "${HELD_GATES}" --json
e2e_assert_eq "scratch_held_exit" "${E2E_LAST_EXIT}" "0"

HELD_JSON="${E2E_WORK_DIR}/held_status.json"
tail -n 1 "${E2E_LAST_STDOUT}" > "${HELD_JSON}"
HELD_COUNT="$(e2e_get --file "${HELD_JSON}" "/summary/held")"
HELD_UNTESTED="$(e2e_get --file "${HELD_JSON}" "/summary/untested")"
HELD_BET09_KIND="$(e2e_get --file "${HELD_JSON}" "/bets/8/verdict_kind")"

e2e_metric "scratch_held_bets" "${HELD_COUNT}" "bets" --observe
e2e_assert_num "${HELD_ASSERT}" "${HELD_COUNT}" "==" "1"
EXPECTED_REMAINING="$((LIVE_TOTAL - 1))"
if ! e2e_plant "pass-without-control"; then
  e2e_assert_num "scratch_held_untested_remaining" "${HELD_UNTESTED}" "==" "${EXPECTED_REMAINING}"
  e2e_assert_eq "scratch_held_bet09_kind" "${HELD_BET09_KIND}" "held"
fi

# ---------------------------------------------------------------------------
# Step 4: scratch_one_killed (KILL-METAL fired -> BET-09 falsified + fallback name)
# ---------------------------------------------------------------------------
e2e_step "scratch_one_killed" "Run bets status --json with KILL-METAL fired and verify fallback capability name"

KILLED_GATES="${E2E_WORK_DIR}/gates_one_killed.toml"
# shellcheck disable=SC2016
printf '%s\n' \
  '# synthetic scratch gate registry (KILL-METAL fired)' \
  'schema = "frob.gates/1"' \
  '' \
  '[[gate]]' \
  'id = "GATE-SPARK-04"' \
  'claim = "performance"' \
  'threshold = ">= 0.25 of one RTX 4090"' \
  'milestone = "M2"' \
  'controls = ["NC-0001"]' \
  '' \
  '[[gate.part]]' \
  'milestone = "M2"' \
  'status = "fail"' \
  'measured = "metal_throughput_ratio_vs_4090=0.21"' \
  'controls_caught = true' \
  'recorded = { date = "2026-12-05", session = "session:fresh-reviewer", implemented_by = "session:builder-a" }' \
  '' \
  '[[gate]]' \
  'id = "KILL-METAL"' \
  'kind = "kill"' \
  'trigger = "Metal below 25% of one RTX 4090 after one pass"' \
  'fallback = "Metal becomes a development and replay tier; CUDA is the training tier; the Mac trains on `batch-cpu`"' \
  'milestone = "M2"' \
  'status = "killed"' \
  > "${KILLED_GATES}"

e2e_cmd --name bets_scratch_killed -- \
  "${BETS_BIN}" status --bets "${LIVE_BETS}" --gates "${KILLED_GATES}" --json
e2e_assert_eq "scratch_killed_exit" "${E2E_LAST_EXIT}" "0"

KILLED_JSON="${E2E_WORK_DIR}/killed_status.json"
tail -n 1 "${E2E_LAST_STDOUT}" > "${KILLED_JSON}"
KILLED_FALSIFIED="$(e2e_get --file "${KILLED_JSON}" "/summary/falsified")"
KILLED_UNTESTED="$(e2e_get --file "${KILLED_JSON}" "/summary/untested")"
KILLED_BET09_KIND="$(e2e_get --file "${KILLED_JSON}" "/bets/8/verdict_kind")"
KILLED_BET09_CAP="$(e2e_get --file "${KILLED_JSON}" "/bets/8/capability_name")"

e2e_metric "scratch_killed_falsified" "${KILLED_FALSIFIED}" "bets" "==" "1"
e2e_assert_num "scratch_killed_falsified_1" "${KILLED_FALSIFIED}" "==" "1"
e2e_assert_num "scratch_killed_untested_remaining" "${KILLED_UNTESTED}" "==" "${EXPECTED_REMAINING}"
e2e_assert_eq "scratch_killed_bet09_kind" "${KILLED_BET09_KIND}" "falsified"
case "${KILLED_BET09_CAP}" in
  *"development and replay tier"*) CAP_HAS_FALLBACK="true" ;;
  *) CAP_HAS_FALLBACK="false" ;;
esac
e2e_assert_eq "scratch_killed_bet09_fallback_name" "${CAP_HAS_FALLBACK}" "true"

# ---------------------------------------------------------------------------
# Step 5: negative_controls (plain-mode check that empty BET-21 fallback is rejected)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify empty BET-21 fallback text is rejected by bets check"

if ! e2e_plant "empty-bet21-fallback" && ! e2e_plant "pass-without-control"; then
  BAD_BETS="${E2E_WORK_DIR}/bets_bad_bet21.toml"
  python3 -c '
import sys
from pathlib import Path
src, dst = Path(sys.argv[1]), Path(sys.argv[2])
text = src.read_text(encoding="utf-8")
old = "fallback = { text = \"Fixed-n exact confirmation with a hard cap on submissions per campaign; nothing is called qualified until the fallback is in force\", kill_gate = \"\" }"
new = "fallback = { text = \"\", kill_gate = \"\" }"
assert old in text
dst.write_text(text.replace(old, new, 1), encoding="utf-8")
' "${LIVE_BETS}" "${BAD_BETS}"

  e2e_expect_caught "empty-bet21-fallback" -- \
    "${BETS_BIN}" check --bets "${BAD_BETS}" --gates "${LIVE_GATES}" --json
fi

e2e_step "tournament" "Read all eleven sealed strata and three real-design class records in scratch"
TOURNAMENT="${E2E_WORK_DIR}/tournament.toml"
SCRATCH_BETS="${E2E_WORK_DIR}/tournament_bets.toml"
python3 - "${LIVE_GATES}" "${LIVE_BETS}" "${TOURNAMENT}" "${SCRATCH_BETS}" "${E2E_PLANT_FAILURE:-}" <<'PY'
import sys
import tomllib
from pathlib import Path

live, bets, dest, scratch = map(Path, sys.argv[1:5])
plant = sys.argv[5]
register = bets.read_text(encoding="utf-8")
rows = {b["id"]: b for b in tomllib.loads(register)["bet"]}
strata = rows["BET-13"]["classes"]
assert strata == rows["BET-14"]["classes"] and len(set(strata)) == len(strata) == 11
assert "legged-quad" in strata and "legged-biped" in strata
if plant == "legged-quadruped":
    register = register.replace('"legged-quad"', '"legged-quadruped"', 1)
elif plant == "nondeciding-source":
    register = register.replace('source = "GATE-CORTEX-12"', 'source = "GATE-CORTEX-21"', 1)
elif plant == "missing-m7-clause":
    start = register.index('[[bet.falsifier]]\nid = "b"\nscope = "bet"', register.index('id = "BET-13"'))
    end = register.index('[[bet]]\nid = "BET-14"', start)
    register = register[:start] + register[end:]
scratch.write_text(register, encoding="utf-8")

rank = {"quadruped": (7, 0), "biped": (8, 0), "humanoid": (8, 1)}
six = 'tenfold_verdict = "measured", measured_values = { tenfold_ratio = "6" }'
records = {
    "GATE-TENFOLD-06": ("M3", dict.fromkeys(strata, six)),
    "GATE-TENFOLD-07": ("M7", dict.fromkeys(strata, six)),
    "GATE-TENFOLD-13": ("M7", {
        s: 'measured_values = { incumbent_recovery_ratio = "' + ("0.80" if s == "legged-biped" else "0.79") + '" }'
        for s in strata
    }),
    "GATE-REFLEX-04": ("M4", {}),
    "GATE-ATEL-07": ("M4", dict.fromkeys(rank, 'measured_values = { kendall_tau_lower_bound = "0.91" }')),
    "GATE-CORTEX-12": ("M4", {
        name: f"measured_values = {{ top10_survivor_count = {n}, winner_discarded_count = {winner} }}"
        for name, (n, winner) in rank.items()
    }),
    "GATE-CORTEX-21": ("M3", {}),
}
blocks = live.read_text(encoding="utf-8").split("[[gate]]")
for i, block in enumerate(blocks):
    gid = block.strip().splitlines()[0].removeprefix('id = "').removesuffix('"')
    if gid not in records:
        continue
    milestone, observations = records.pop(gid)
    header, *parts = block.split("[[gate.part]]")
    header = header.replace("controls = []", 'controls = ["NC-0001"]', 1)
    index, = [j for j, part in enumerate(parts) if part.startswith(f'\nmilestone = "{milestone}"\n')]
    classes = ", ".join(f"{name} = {{ {value} }}" for name, value in observations.items())
    part = parts[index]
    assert 'status = "not-run"\nmeasured = ""' in part, gid
    parts[index] = part.replace('status = "not-run"\nmeasured = ""',
        'status = "pass"\nmeasured = "synthetic RC2-53"\ncontrols_caught = true\nclasses = { ' + classes + ' }', 1)
    blocks[i] = "[[gate.part]]".join([header, *parts])
assert not records, records
data = "[[gate]]".join(blocks)
tomllib.loads(data)
dest.write_text(data, encoding="utf-8")
PY

if e2e_plant "legged-quadruped" || e2e_plant "nondeciding-source"; then
  expected="unknown ten-fold class \`legged-quadruped\`"
  if e2e_plant "nondeciding-source"; then expected="not a deciding gate of BET-17"; fi
  e2e_cmd --name bets_invalid_source_or_class --expect-exit 0,3 -- \
    "${BETS_BIN}" status --bets "${SCRATCH_BETS}" --gates "${TOURNAMENT}" --milestone M7 --json
  if [ "${E2E_LAST_EXIT}" = 3 ]; then
    grep -F -- "${expected}" "${E2E_LAST_STDERR}"
  fi
  e2e_assert_eq "${E2E_PLANT_FAILURE}:register_load" "${E2E_LAST_EXIT}" "0"
else
  for ms in M3 M7; do
    e2e_cmd --name "bets_tournament_${ms}" -- \
      "${BETS_BIN}" status --bets "${SCRATCH_BETS}" --gates "${TOURNAMENT}" --milestone "${ms}" --json
    cp "${E2E_LAST_STDOUT}" "${E2E_WORK_DIR}/tournament_${ms}.json"
  done
  final_kind="$(e2e_get --file "${E2E_WORK_DIR}/tournament_M7.json" "/bets/12/verdict_kind")"
  if e2e_plant "missing-m7-clause"; then
    e2e_assert_eq "missing-m7-clause:whole_bet" "${final_kind}" "falsified"
  else
    e2e_assert_eq "m7_no_confirmations" "${final_kind}" "falsified"
    e2e_cmd --name bets_tournament_readings -- python3 -c '
import json
import sys
import tomllib
from pathlib import Path

root = Path(sys.argv[1])
def readings(ms):
    data = json.loads((root / f"tournament_{ms}.json").read_text(encoding="utf-8"))
    return {b["id"]: b["verdict"] for b in data["bets"]}

pilot = readings("M3")["BET-13"]["classes"]
final = readings("M7")
rows = tomllib.loads((root / "tournament.toml").read_text(encoding="utf-8"))["gate"]
evidence = {g["id"]: g["part"][-1].get("classes", {}) for g in rows if g.get("part")}
def show(bet, name, clause, value, source, verdict):
    print(f"bet={bet} class={name} clause={clause} measured={value} source={source} verdict={verdict}")

def check_fired(bet, name, result, clause, quantity, value, source):
    assert result["kind"] == "falsified", result
    c, = result["clauses"]
    assert (c["clause_id"], c["quantity"], c["measured"], c["source"]) == (clause, quantity, value, source), c
    show(bet, name, clause, c["measured"], c["source"], result["kind"])

assert len(pilot) == 11 and set(pilot) == set(evidence["GATE-TENFOLD-07"])
for name, v in pilot.items():
    assert v["kind"] == "untested" and "6" in v["reason"], v
    for gate in ("GATE-TENFOLD-06", "GATE-TENFOLD-07"):
        obs = evidence[gate][name]
        assert obs["measured_values"]["tenfold_ratio"] == "6" and obs["tenfold_verdict"] == "measured"
        show("BET-13", name, "a" if gate.endswith("06") else "b", "6", gate, v["kind"] if gate.endswith("06") else obs["tenfold_verdict"])
check_fired("BET-13", "all", final["BET-13"], "b", "tenfold_confirmed_strata_count", "0", "GATE-TENFOLD-07")
recovery = final["BET-14"]["classes"]
assert set(recovery) == set(pilot)
for name, v in recovery.items():
    if name == "legged-biped":
        check_fired("BET-14", name, v, "b", "incumbent_recovery_ratio", "0.80", "GATE-TENFOLD-13")
    else:
        assert v["kind"] == "held", v
        show("BET-14", name, "b", evidence["GATE-TENFOLD-13"][name]["measured_values"]["incumbent_recovery_ratio"], "GATE-TENFOLD-13", v["kind"])
rank = final["BET-17"]["classes"]
check_fired("BET-17", "quadruped", rank["quadruped"], "c", "top10_survivor_count", "7", "GATE-CORTEX-12")
check_fired("BET-17", "humanoid", rank["humanoid"], "b", "winner_discarded_count", "1", "GATE-CORTEX-12")
assert rank["biped"]["kind"] == "held", rank
show("BET-17", "biped", "c", evidence["GATE-CORTEX-12"]["biped"]["measured_values"]["top10_survivor_count"], "GATE-CORTEX-12", rank["biped"]["kind"])
' "${E2E_WORK_DIR}"
    cat "${E2E_LAST_STDOUT}"
    e2e_assert_eq "tournament_clause_readings" "${E2E_LAST_EXIT}" "0"
  fi
fi
