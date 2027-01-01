#!/usr/bin/env bash
# e2e: bead=N00-21 milestone=M0 labels=delivery,exit-review gates=GATE-GAUNT-01 seed=0 timeout_s=900 needs=cpu plants=deleted-test,empty-gate,eleven-rows,no-record
#
# The twelve principles and the checks that enforce them (N00-21):
#   1. On the committed registers the exit check prints one row per principle: its status, each
#      enforcer and the last recorded run in which a control of it was caught. It blocks on every
#      unproven principle, and on nothing else.
#   2. On a scratch copy whose control history says that every control was caught, the exit of M0
#      proceeds, and every principle is either enforced or not yet due.
#   3. On that copy an enforcer that names a deleted test, a due gate without a control, a history
#      without a caught control and a register with eleven rows are each caught.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

REGISTER_REL="docs/principles.toml"
CONTROLS_REL="crates/frob-conformance/registry/controls.toml"
HISTORY_REL="crates/frob-conformance/registry/control_history.ndjson"

# A scratch tree with the committed registers, the sources of the two crates whose tests the register
# names, and a history in which every registered control was caught.
principles_tree() {
  local root="$1" part
  mkdir -p "${root}/registries" "${root}/docs" "${root}/crates/frob-conformance/registry"
  cp "${E2E_REPO_ROOT}"/registries/*.toml "${root}/registries/"
  cp "${E2E_REPO_ROOT}/${REGISTER_REL}" "${root}/${REGISTER_REL}"
  cp "${E2E_REPO_ROOT}/${CONTROLS_REL}" "${root}/${CONTROLS_REL}"
  ln -s "${E2E_REPO_ROOT}/crates/xtask" "${root}/crates/xtask"
  for part in Cargo.toml src tests; do
    ln -s "${E2E_REPO_ROOT}/crates/frob-conformance/${part}" "${root}/crates/frob-conformance/${part}"
  done
  python3 -B - "${root}/${CONTROLS_REL}" "${root}/${HISTORY_REL}" <<'PY'
import json
import re
import sys

ids = re.findall(r'^id = "(NC-\d+)"$', open(sys.argv[1], encoding="utf-8").read(), re.M)
run = {"commit": "scratch", "date": "2026-12-24T00:00:00Z", "gate": "scratch", "outcome": "caught",
       "receipt": "scratch", "session": "scratch"}
with open(sys.argv[2], "w", encoding="utf-8") as out:
    for i in ids:
        out.write(json.dumps({**run, "id": i}, sort_keys=True) + "\n")
PY
}

# Plant one defect: principles_edit ROOT deleted-test|empty-gate|eleven-rows|no-record
principles_edit() {
  python3 -B - "$1" "$2" "${REGISTER_REL}" "${HISTORY_REL}" <<'PY'
import pathlib
import sys

root, change = pathlib.Path(sys.argv[1]), sys.argv[2]
register, history = root / sys.argv[3], root / sys.argv[4]
text = register.read_text(encoding="utf-8")


def swap(old, new):
    if text.count(old) != 1:
        sys.exit("%r is in the register %d times" % (old, text.count(old)))
    register.write_text(text.replace(old, new), encoding="utf-8")


if change == "deleted-test":
    swap("::posture_unknown_is_error", "::deleted_test")
elif change == "empty-gate":
    swap("gate:GATE-SPARK-10", "gate:GATE-EMPTY-01")
    gates = root / "registries/gates.toml"
    gates.write_text(gates.read_text(encoding="utf-8")
                     + '\n[[gate]]\nid = "GATE-EMPTY-01"\nmilestone = "M0"\ncontrols = []\n', encoding="utf-8")
elif change == "eleven-rows":
    register.write_text(text[: text.rindex("\n[[principle]]\n")], encoding="utf-8")
elif change == "no-record":
    history.write_text("", encoding="utf-8")
else:
    sys.exit("unknown change %r" % change)
PY
}

# Run the exit check and leave the principles it blocks on in BLOCKED and the three counts in
# ENFORCED, NOT_YET and UNPROVEN.
principles_check() {
  local name="$1" root="$2" exit_ms="$3"
  e2e_cmd --name "${name}" -- "${PRINCIPLES}" check --exit "${exit_ms}" --root "${root}" --json
  read -r ENFORCED NOT_YET UNPROVEN BLOCKED <<<"$(python3 -B - "${E2E_LAST_STDOUT}" <<'PY'
import json
import re
import sys

answer = json.load(open(sys.argv[1], encoding="utf-8"))
counts = re.search(r"(\d+) enforced, (\d+) not yet, (\d+) unproven", answer["section"]).groups()
blocked = list(dict.fromkeys(b["id"].replace("principle-", "") for b in answer["blocks"]))
print(*counts, ",".join(blocked) or "none")
PY
)"
}

# Print the rows of the per-principle table, one per line, as `NUMBER<tab>STATUS<tab>TEXT`.
principles_rows() {
  python3 -B - "$1" <<'PY'
import json
import re
import sys

for line in json.load(open(sys.argv[1], encoding="utf-8"))["section"].splitlines():
    cells = [c.strip() for c in re.split(r"(?<!\\)\|", line)][1:-1]
    if cells and cells[0].isdigit():
        number, title, status, checks = cells
        word = re.match(r"enforced|not yet|unproven", status).group(0)
        print(number, word, "%s: %s; %s" % (title, status, checks.replace("<br>", "; ")), sep="\t")
PY
}

# As the exit runner does: exit 1 while the exit check, given as arguments, blocks on anything.
EXIT_PROCEEDS='
import json, subprocess, sys
answer = subprocess.run(sys.argv[1:], capture_output=True, text=True, check=True).stdout
print(answer, end="")
sys.exit(1 if json.loads(answer)["blocks"] else 0)
'

principles_main() {
  e2e_init "principles" "N00-21" "$@"
  e2e_gate "GATE-GAUNT-01"

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run] principles.sh (committed registers at M0..M8, a scratch copy, 4 controls, 4 plants)\n'
    exit 77
  fi

  PRINCIPLES="${FROB_PRINCIPLES_BIN:-}"
  if [ -z "${PRINCIPLES}" ] || [ ! -x "${PRINCIPLES}" ]; then
    local target
    target="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-principles}}"
    mkdir -p "${target}"
    CARGO_TARGET_DIR="${target}" cargo build --offline -j 1 --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
      -p frob-conformance --example principles >/dev/null
    PRINCIPLES="${target}/debug/examples/principles"
  fi

  local plant root
  for plant in deleted-test empty-gate eleven-rows no-record; do
    if e2e_plant "${plant}"; then
      e2e_step "plant" "Plant ${plant} and expect the exit of M0 to proceed (must fail)"
      root="${E2E_WORK_DIR}/plant"
      principles_tree "${root}"
      principles_edit "${root}" "${plant}"
      e2e_cmd --name "exit_proceeds:${plant}" -- \
        python3 -B -c "${EXIT_PROCEEDS}" "${PRINCIPLES}" check --exit M0 --root "${root}" --json
      exit 0
    fi
  done

  e2e_step "live" "The committed registers at the exit of M0"
  principles_check "check_live" "${E2E_REPO_ROOT}" M0
  e2e_assert_json "contract_check" "/check" "principles"
  e2e_assert_json "contract_milestone" "/milestone" "M0"
  e2e_assert_eq "twelve_principles" "$((ENFORCED + NOT_YET + UNPROVEN))" "12"
  e2e_metric "principles_enforced" "${ENFORCED}" count --observe
  e2e_metric "principles_not_yet" "${NOT_YET}" count --observe
  e2e_metric "principles_unproven" "${UNPROVEN}" count --observe
  local rows number word text unproven=""
  rows="$(principles_rows "${E2E_LAST_STDOUT}")"
  printf '%s\n' "${rows}"
  while IFS="$(printf '\t')" read -r number word text; do
    e2e_step "principle_${number}" "${text}"
    if [ "${word}" = "unproven" ]; then
      unproven="${unproven:+${unproven},}${number}"
    fi
  done <<<"${rows}"
  e2e_assert_eq "only_unproven_principles_block" "${BLOCKED}" "${unproven:-none}" --gate GATE-GAUNT-01

  e2e_step "forecast" "The same registers at the later exits, as information"
  local exit_ms
  for exit_ms in M1 M2 M3 M4 M5 M6 M7 M8; do
    principles_check "check_live_${exit_ms}" "${E2E_REPO_ROOT}" "${exit_ms}"
    e2e_metric "principles_not_yet_${exit_ms}" "${NOT_YET}" count --observe
    e2e_metric "principles_unproven_${exit_ms}" "${UNPROVEN}" count --observe
  done

  e2e_step "proven" "With every control caught on record the exit of M0 proceeds"
  root="${E2E_WORK_DIR}/proven"
  principles_tree "${root}"
  principles_check "check_proven" "${root}" M0
  e2e_assert_eq "exit_proceeds" "${BLOCKED}" "none" --gate GATE-GAUNT-01
  e2e_assert_num "principles_enforced_at_m0" "${ENFORCED}" ">=" 4
  e2e_assert_eq "the_others_come_later" "$((ENFORCED + NOT_YET))" "12"

  e2e_step "controls" "Each defect on that copy stops the exit"
  local control expected
  for control in deleted-test:4 empty-gate:3 no-record:any eleven-rows:refused; do
    plant="${control%%:*}"
    expected="${control#*:}"
    root="${E2E_WORK_DIR}/${plant}"
    principles_tree "${root}"
    principles_edit "${root}" "${plant}"
    case "${expected}" in
      refused) ;;
      any)
        principles_check "check_${plant}" "${root}" M0
        e2e_assert_eq "nothing_is_enforced_${plant}" "${ENFORCED}" "0"
        ;;
      *)
        principles_check "check_${plant}" "${root}" M0
        e2e_assert_eq "blocks_${plant}" "${BLOCKED}" "${expected}"
        ;;
    esac
    if [ "${expected}" = "refused" ]; then
      e2e_expect_caught "${plant}" --gate GATE-GAUNT-01 -- \
        "${PRINCIPLES}" check --exit M0 --root "${root}" --json
    else
      e2e_expect_caught "${plant}" --gate GATE-GAUNT-01 -- \
        python3 -B -c "${EXIT_PROCEEDS}" "${PRINCIPLES}" check --exit M0 --root "${root}" --json
    fi
  done
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  principles_main "$@"
fi
