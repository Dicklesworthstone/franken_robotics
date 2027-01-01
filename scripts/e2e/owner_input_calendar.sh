#!/usr/bin/env bash
# e2e: bead=N40-35 milestone=M0 labels=delivery,exit-review,gate gates=GATE-GAUNT-01,GATE-GAUNT-10 seed=0 timeout_s=900 needs=cpu plants=decided-by-silence,device-claim-under-default,default-adds-claim,tombstone-reused
#
# The owner-input calendar (N40-35) over a scratch copy of the committed question and gate registers,
# with every question left unanswered:
#   1. At each exit M0..M7 the check `owner-calendar` blocks on every silent due question; once each
#      has its default ADR it blocks on nothing, names the capabilities removed and asks the questions
#      of the next milestone.
#   2. At M3 the partial ten-fold gate is `not-run`: the report names OPEN-TENFOLD-4 behind it, and
#      stops doing so once the gate has a record with the strata that fit the default compute class.
#   3. The product with every default in force has the seven limits of N40-32.
#   4. An exit with silent questions does not proceed (RC-52). A device Performance claim under the
#      default of OPEN-SPARK-1 is refused, and the register does not load with a default that adds a
#      claim (RC-53), a reused retired identifier (RC-54), a calendar row with its own copy of a
#      default (RC-59) or an owner's question that no calendar row asks (RC-63).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

# A scratch tree with the committed registers and decision records.
calendar_tree() {
  local root="$1"
  mkdir -p "${root}/registries" "${root}/docs/adr"
  cp "${E2E_REPO_ROOT}"/registries/*.toml "${E2E_REPO_ROOT}/registries/open.lock" "${root}/registries/"
  cp -R "${E2E_REPO_ROOT}/docs/adr/." "${root}/docs/adr/"
}

# Print the ids of one list of a JSON answer, separated by spaces: calendar_ids FILE LIST [FIELD VALUE].
calendar_ids() {
  python3 -B - "$@" <<'PY'
import json
import sys

path, name, *only = sys.argv[1:]
rows = json.load(open(path, encoding="utf-8"))[name]
print(" ".join(r["id"] for r in rows if not only or r[only[0]] == only[1]))
PY
}

# Change one scratch register: calendar_edit ROOT record|device-claim|adds-claim|reuse|copies-default|never-asked
calendar_edit() {
  python3 -B - "$@" <<'PY'
import pathlib
import re
import sys

root, change = pathlib.Path(sys.argv[1]), sys.argv[2]


def edit(name, row_id, old, new):
    """Replace `old` once inside the first row that carries `row_id`."""
    path = root / "registries" / name
    text = path.read_text(encoding="utf-8")
    at = text.index('id = "%s"\n' % row_id)
    end = re.search(r"\n\[\[(gate|open|owner_input)\]\]\n", text[at:])
    end = at + end.start() if end else len(text)
    row = text[at:end]
    if old not in row:
        sys.exit("%s of %s has no %r" % (row_id, name, old))
    path.write_text(text[:at] + row.replace(old, new, 1) + text[end:], encoding="utf-8")


if change == "record":
    # The CPU strata were measured, and the device strata say why they were not run.
    edit("gates.toml", "GATE-TENFOLD-06", 'status = "not-run"\nmeasured = ""\n',
         'scope = "cpu strata"\nstatus = "no-claim"\nmeasured = "pooled ratio 1.4, interval 1.1 to 1.8"\n')
    edit("gates.toml", "GATE-TENFOLD-06", "\n[[gate.part]]\n",
         '\n[[gate.part]]\nmilestone = "M3"\nscope = "device strata"\nstatus = "not-run"\nmeasured = ""\n'
         'detail = "above the default compute class"\nevidence = []\n'
         'recorded = { date = "", session = "", implemented_by = "" }\n\n[[gate.part]]\n')
elif change == "device-claim":
    edit("gates.toml", "GATE-TENFOLD-06", 'status = "not-run"\nmeasured = ""\n',
         'scope = "cuda"\nstatus = "pass"\nmeasured = "ratio 3.4 on two devices, exploratory"\n')
elif change == "adds-claim":
    text = (root / "registries/open.toml").read_text(encoding="utf-8")
    row = text[text.index('id = "OPEN-HAB-4"\n'):]
    edit("open.toml", "OPEN-HAB-4", re.search(r"default = .*", row).group(0), 'default = "Assume the catalogue price"')
elif change == "reuse":
    path = root / "registries/open.toml"
    path.write_text(path.read_text(encoding="utf-8") + '''
[[open]]
id = "OPEN-SKEL-1"
question = "A second question under a retired identifier"
owner = "Skeleton lead"
default = "Refuse"
default_effect = "refuses"
decided_by = { kind = "adr", ref = "ADR-NEW" }
blocks = ["nothing"]
deadline = "none"
status = "open"
''', encoding="utf-8")
elif change in ("copies-default", "never-asked"):
    path = root / "registries/open.toml"
    head, *rows = path.read_text(encoding="utf-8").split("\n[[owner_input]]\n")
    question = "OPEN-SPARK-1" if change == "copies-default" else "OPEN-SPARK-5"
    hits = [i for i, row in enumerate(rows) if 'question = "%s"\n' % question in row]
    if not hits:
        sys.exit("no calendar row asks %s" % question)
    if change == "copies-default":
        rows[hits[0]] += 'default = "GPU results count in full"\n'
    else:
        rows = [row for i, row in enumerate(rows) if i not in hits]
    path.write_text("\n[[owner_input]]\n".join([head, *rows]), encoding="utf-8")
else:
    sys.exit("unknown change %r" % change)
PY
}

# Print whether an id is in a list of ids.
listed() {
  case " $2 " in
    *" $1 "*) printf 'listed' ;;
    *) printf 'not listed' ;;
  esac
}

# Run the exit check and leave its blocks and warnings in CAL_BLOCKS and CAL_WARNINGS.
calendar_check() {
  local name="$1" root="$2" exit_ms="$3"
  e2e_cmd --name "${name}" -- "${OPEN_QUESTIONS}" calendar "${exit_ms}" --root "${root}" --json
  CAL_BLOCKS="$(calendar_ids "${E2E_LAST_STDOUT}" blocks)"
  CAL_WARNINGS="$(calendar_ids "${E2E_LAST_STDOUT}" warnings)"
}

# As the exit runner does: exit 1 while the exit check, given as arguments, blocks on anything.
EXIT_PROCEEDS='
import json, subprocess, sys
answer = subprocess.run(sys.argv[1:], capture_output=True, text=True, check=True).stdout
print(answer, end="")
sys.exit(1 if json.loads(answer)["blocks"] else 0)
'

# Record the default of every silent question due at one exit.
take_defaults() {
  local root="$1" exit_ms="$2" id
  shift 2
  for id in "$@"; do
    e2e_cmd --name "default_${exit_ms}_${id}" -- \
      "${OPEN_QUESTIONS}" default "${id}" --exit "${exit_ms}" --root "${root}" --json
  done
}

owner_input_calendar_main() {
  e2e_init "owner_input_calendar" "N40-35" "$@"
  e2e_gate "GATE-GAUNT-01"
  e2e_gate "GATE-GAUNT-10"

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run] owner_input_calendar.sh (exits M0..M7 with every question unanswered, 6 refusals, 4 plants)\n'
    exit 77
  fi

  OPEN_QUESTIONS="${FROB_OPEN_QUESTIONS_BIN:-}"
  if [ -z "${OPEN_QUESTIONS}" ] || [ ! -x "${OPEN_QUESTIONS}" ]; then
    local target
    target="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-owner-calendar}}"
    mkdir -p "${target}"
    CARGO_TARGET_DIR="${target}" cargo build --offline -j 1 --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
      -p frob-conformance --example open_questions >/dev/null
    OPEN_QUESTIONS="${target}/debug/examples/open_questions"
  fi

  local root="${E2E_WORK_DIR}/tree" exit_ms silent next asked removed defaulted
  calendar_tree "${root}"

  if e2e_plant "decided-by-silence"; then
    e2e_step "plant_silence" "Leave the questions due at M0 undecided and expect the exit to proceed (must fail)"
    calendar_check "calendar_plant_silence" "${root}" M0
    e2e_assert_eq "decided-by-silence:no_question_blocks_m0" "${CAL_BLOCKS}" ""
    exit 0
  fi
  if e2e_plant "device-claim-under-default"; then
    e2e_step "plant_device_claim" "Record a device Performance pass under OPEN-SPARK-1's default (must fail)"
    e2e_cmd --name "default_spark_1" -- "${OPEN_QUESTIONS}" default OPEN-SPARK-1 --exit M0 --root "${root}" --json
    calendar_edit "${root}" device-claim
    calendar_check "calendar_plant_claim" "${root}" M3
    e2e_assert_eq "device-claim-under-default:device_claim_stands" "$(listed GATE-TENFOLD-06 "${CAL_BLOCKS}")" "not listed" --gate GATE-GAUNT-01
    exit 0
  fi
  if e2e_plant "default-adds-claim"; then
    e2e_step "plant_adds_claim" "Give a question a default that adds a claim and load the register (must fail)"
    calendar_edit "${root}" adds-claim
    e2e_cmd --name "default-adds-claim" -- "${OPEN_QUESTIONS}" check --root "${root}" --json
    exit 0
  fi
  if e2e_plant "tombstone-reused"; then
    e2e_step "plant_reuse" "Enter a second question under a retired identifier (must fail)"
    calendar_edit "${root}" reuse
    e2e_cmd --name "tombstone-reused" -- "${OPEN_QUESTIONS}" check --root "${root}" --json
    exit 0
  fi

  e2e_step "load" "The committed calendar loads, and its exit check answers in the runner's contract"
  e2e_cmd --name "check_register" -- "${OPEN_QUESTIONS}" check --root "${root}" --json
  calendar_check "calendar_contract" "${root}" M0
  e2e_assert_json "contract_check" "/check" "owner-calendar" --gate GATE-GAUNT-10
  e2e_assert_json "contract_milestone" "/milestone" "M0" --gate GATE-GAUNT-10

  for exit_ms in M0 M1 M2 M3 M4 M5 M6 M7; do
    e2e_step "exit_${exit_ms}" "Exit ${exit_ms}: every silent question blocks, and none after its default is recorded"
    e2e_cmd --name "due_before_${exit_ms}" -- "${OPEN_QUESTIONS}" due --exit "${exit_ms}" --root "${root}" --json
    silent="$(calendar_ids "${E2E_LAST_STDOUT}" entries reading silent)"
    calendar_check "calendar_before_${exit_ms}" "${root}" "${exit_ms}"
    e2e_assert_eq "silent_questions_block_${exit_ms}" "${CAL_BLOCKS}" "${silent}" --gate GATE-GAUNT-10
    case "${exit_ms}" in
      M0 | M1 | M2 | M3) e2e_assert_num "questions_due_${exit_ms}" "$(printf '%s' "${silent}" | wc -w | tr -d ' ')" ">=" 1 ;;
    esac

    # shellcheck disable=SC2086 # one argument per identifier
    take_defaults "${root}" "${exit_ms}" ${silent}
    e2e_cmd --name "due_after_${exit_ms}" -- "${OPEN_QUESTIONS}" due --exit "${exit_ms}" --root "${root}" --json
    e2e_assert_json "none_silent_${exit_ms}" "/silent" "0"
    e2e_metric "questions_answered_${exit_ms}" "$(e2e_get /answered)" count --observe
    defaulted="$(e2e_get /defaulted)"
    e2e_metric "questions_defaulted_${exit_ms}" "${defaulted}" count --observe

    calendar_check "calendar_after_${exit_ms}" "${root}" "${exit_ms}"
    e2e_assert_eq "exit_proceeds_${exit_ms}" "${CAL_BLOCKS}" "" --gate GATE-GAUNT-10
    removed="$(grep -c 'removed capability: ' <<<"$(e2e_get /section)" || true)"
    e2e_assert_eq "each_default_names_what_it_removed_${exit_ms}" "${removed}" "${defaulted}"
    next="M$((${exit_ms#M} + 1))"
    asked="$(grep -c "^Asked now (owner input of ${next}):" <<<"$(e2e_get /section)" || true)"
    e2e_assert_eq "asks_the_questions_of_${next}" "${asked}" "1"
    e2e_assert_file "register_after_${exit_ms}" "${root}/registries/open.toml"

    if [ "${exit_ms}" = "M3" ]; then
      e2e_assert_eq "default_behind_the_partial_tenfold_gate" \
        "$(listed OPEN-TENFOLD-4 "${CAL_WARNINGS}")" "listed" --gate GATE-GAUNT-10
      calendar_edit "${root}" record
      calendar_check "calendar_with_record_M3" "${root}" M3
      e2e_assert_eq "a_record_clears_the_default" \
        "$(listed OPEN-TENFOLD-4 "${CAL_WARNINGS}")" "not listed" --gate GATE-GAUNT-10
      e2e_assert_eq "exit_proceeds_with_record" "${CAL_BLOCKS}" ""
    fi
  done

  e2e_step "product" "The product with every default in force has the seven limits"
  e2e_cmd --name "defaults_product" -- "${OPEN_QUESTIONS}" defaults-product --root "${root}" --json
  e2e_assert_eq "seven_limits" "$(python3 -B -c 'import json, sys; print(len(json.load(open(sys.argv[1]))["seven_limits"]))' "${E2E_LAST_STDOUT}")" "7"

  e2e_step "refusals" "Silence, a claim that a default removed, and the four broken registers are refused"
  calendar_tree "${E2E_WORK_DIR}/claim"
  e2e_cmd --name "default_spark_1" -- "${OPEN_QUESTIONS}" default OPEN-SPARK-1 --exit M0 --root "${E2E_WORK_DIR}/claim" --json
  calendar_edit "${E2E_WORK_DIR}/claim" device-claim
  calendar_check "calendar_device_claim" "${E2E_WORK_DIR}/claim" M3
  e2e_assert_eq "device_claim_under_default" "$(listed GATE-TENFOLD-06 "${CAL_BLOCKS}")" "listed" --gate GATE-GAUNT-01
  local change control
  calendar_tree "${E2E_WORK_DIR}/silent"
  e2e_expect_caught "rc52_decided_by_silence" --gate GATE-GAUNT-10 -- \
    python3 -B -c "${EXIT_PROCEEDS}" "${OPEN_QUESTIONS}" calendar M0 --root "${E2E_WORK_DIR}/silent" --json
  for control in rc53_adds-claim rc54_reuse rc59_copies-default rc63_never-asked; do
    change="${control#*_}"
    calendar_tree "${E2E_WORK_DIR}/${change}"
    calendar_edit "${E2E_WORK_DIR}/${change}" "${change}"
    e2e_expect_caught "${control}" --gate GATE-GAUNT-01 -- \
      "${OPEN_QUESTIONS}" check --root "${E2E_WORK_DIR}/${change}" --json
  done
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  owner_input_calendar_main "$@"
fi
