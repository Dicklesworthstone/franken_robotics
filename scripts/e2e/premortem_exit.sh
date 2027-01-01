#!/usr/bin/env bash
# e2e: bead=N41-PM milestone=M0 labels=delivery,registry seed=0 timeout_s=900 needs=cpu plants=answer-not-required
#
# The outcome-level reading at an exit (N41-PM), on a scratch copy of the registers. No register of
# record is changed and no gate is claimed.
#   1. No incumbent phase measurement on record and no written answer: the check runs, reason 1 is
#      adverse, and it blocks with `premortem-warning-unanswered`.
#   2. With a written answer in the scratch exit: a warning and no block.
#   3. With the measurement in the scratch gate register: neither.
#   4. scripts/exit/review.sh on the tree of step 1: `premortem` runs after `risk-review`, its section
#      is in the exit record, and the verdict is `not exited` and names the check.
#   5. A risk review in which RISK-02 fired: story 25 is printed as fired.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

SIGNAL="No incumbent phase measurement on record at the M0 exit"

# A scratch root with the committed registers and an empty M0 exit directory.
premortem_tree() {
  local root="$1"
  mkdir -p "${root}/registries" "${root}/scripts/exit" "${root}/docs/delivery/exits/M0"
  cp "${E2E_REPO_ROOT}"/registries/*.toml "${root}/registries/"
}

# Record a measurement in the first part of GATE-SPARK-21 of a scratch gate register.
premortem_record() {
  python3 -B - "$1/registries/gates.toml" <<'PY'
import sys

path = sys.argv[1]
text = open(path, encoding="utf-8").read()
empty = 'status = "not-run"\nmeasured = ""\n'
at = text.index(empty, text.index('id = "GATE-SPARK-21"\n'))
filled = 'status = "no-claim"\nmeasured = "410 s to threshold on one card (scratch)"\n'
open(path, "w", encoding="utf-8").write(text[:at] + filled + text[at + len(empty):])
PY
}

# Write the reviewer's file of the scratch M0 exit: premortem_readings ROOT ROWS
premortem_readings() {
  printf 'schema = "frob.premortemreadings/1"\n%s' "$2" >"$1/docs/delivery/exits/M0/premortem-readings.toml"
}

# Digest of the registers of record that this script reads.
premortem_digest() {
  python3 -B -c 'import hashlib, sys
h = hashlib.sha256()
for p in sys.argv[1:]:
    h.update(open(p, "rb").read())
print(h.hexdigest())' "${E2E_REPO_ROOT}"/registries/{premortem,risks,gates}.toml
}

# Run the check on a scratch tree. BLOCKS and WARNINGS get the ids, WHY the first block's reason, and
# REASON_1, REASON_2 and STORY_25 the rows of the section.
premortem_check() {
  local name="$1" root="$2"
  e2e_cmd --name "${name}" -- "${PREMORTEM}" read M0 --root "${root}" --json
  python3 -B - "${E2E_LAST_STDOUT}" >"${E2E_WORK_DIR}/${name}.rows" <<'PY'
import json
import sys

answer = json.load(open(sys.argv[1], encoding="utf-8"))
print(" ".join(b["id"] for b in answer["blocks"]) or "none")
print(" ".join(w["id"] for w in answer["warnings"] if w["id"] != "risk-review") or "none")
print(answer["blocks"][0]["reason"] if answer["blocks"] else "none")
reasons, stories = answer["section"].split("**Failure stories:**")
print(next(line for line in reasons.splitlines() if line.startswith("| 1 | ")))
print(next(line for line in reasons.splitlines() if line.startswith("| 2 | ")))
print(next(line for line in stories.splitlines() if line.startswith("| 25 | ")))
PY
  {
    IFS= read -r BLOCKS
    IFS= read -r WARNINGS
    IFS= read -r WHY
    IFS= read -r REASON_1
    IFS= read -r REASON_2
    IFS= read -r STORY_25
  } <"${E2E_WORK_DIR}/${name}.rows"
}

# The first whole number in TEXT.
first_number() {
  printf '%s\n' "$1" | sed -E 's/^[^0-9]*([0-9]+).*$/\1/'
}

# Say whether TEXT holds PART.
holds() {
  case "$1" in
    *"$2"*) printf 'yes' ;;
    *) printf 'no' ;;
  esac
}

premortem_exit_main() {
  e2e_init "premortem_exit" "N41-PM" "$@"

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run] premortem_exit.sh (5 steps on scratch registers, 1 plant)\n'
    exit 77
  fi

  PREMORTEM="${FROB_PREMORTEM_BIN:-}"
  EXIT_REVIEW="${FROB_EXIT_REVIEW_BIN:-}"
  local target
  target="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-premortem}}"
  if [ -z "${PREMORTEM}" ] || [ ! -x "${PREMORTEM}" ] || [ -z "${EXIT_REVIEW}" ] || [ ! -x "${EXIT_REVIEW}" ]; then
    mkdir -p "${target}"
    CARGO_TARGET_DIR="${target}" cargo build --offline -j 1 --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
      -p frob-conformance --example premortem --example exit_review >/dev/null
    PREMORTEM="${target}/debug/examples/premortem"
    EXIT_REVIEW="${target}/debug/examples/exit_review"
  fi

  local before root answer share
  before="$(premortem_digest)"
  root="${E2E_WORK_DIR}/tree"
  premortem_tree "${root}"
  answer='
[[reading]]
rank = 1
answer = "The trj session is booked for week 2 of M1"
'
  share='
[[reading]]
rank = 2
observed = "training is 95% of the measured cycle"
artifact = "GATE-SPARK-21"
adverse = false
'

  e2e_step "unanswered" "No measurement and no answer: reason 1 blocks"
  if e2e_plant "answer-not-required"; then
    # A reading that lets an unanswered adverse reason pass as a warning.
    local lenient="${E2E_WORK_DIR}/lenient"
    printf '%s\n' '#!/usr/bin/env python3' 'import json, subprocess, sys' \
      "a = json.loads(subprocess.run(['${PREMORTEM}', *sys.argv[1:]], capture_output=True, text=True, check=True).stdout)" \
      "a['warnings'] += [{'id': b['id'], 'text': b['reason']} for b in a['blocks']]" \
      "a['blocks'] = []" 'print(json.dumps(a))' >"${lenient}"
    chmod +x "${lenient}"
    PREMORTEM="${lenient}"
    premortem_check "read_unanswered" "${root}"
    e2e_assert_eq "one_block:answer-not-required" "${BLOCKS}" "reason-1"
    exit 0
  fi
  premortem_check "read_unanswered" "${root}"
  e2e_assert_eq "one_block" "${BLOCKS}" "reason-1"
  e2e_assert_eq "no_warning" "${WARNINGS}" "none"
  e2e_assert_eq "names_the_reason_and_rank" "$(holds "${WHY}" "premortem-warning-unanswered: reason 1")" "yes"
  e2e_assert_eq "names_the_signal" "$(holds "${WHY}" "${SIGNAL}")" "yes"
  e2e_assert_eq "names_the_repair" "$(holds "${WHY}" "Answer it in docs/delivery/exits/M0/premortem-readings.toml")" "yes"
  e2e_assert_eq "reason_1_is_adverse" "$(holds "${REASON_1}" "| adverse: no measurement on record in GATE-SPARK-21 |")" "yes"
  e2e_assert_eq "reason_2_waits" "$(holds "${REASON_2}" "| waits for reason 1 |")" "yes"
  if [ "${BLOCKS}" != "none" ]; then
    # The block is no exit code, so the log line is written from the answer that was read.
    "${FROB_E2E_TOOL}" emit --log "${E2E_LOG_FILE}" --transcript "${E2E_TRANSCRIPT_FILE}" --event refusal \
      --run-id "${E2E_RUN_ID}" --script "${E2E_SCRIPT}" --bead "${E2E_BEAD}" --step "${E2E_CURRENT_STEP}" \
      --seed "${E2E_SEED}" --reason "${WHY%%:*}" --pointer "outcome_reason/${BLOCKS#reason-}" --exit 0 \
      --expected true --message "${WHY}" --repairs "${WHY##*. }" >/dev/null
  fi

  e2e_step "answered" "The same with a written answer: a warning and no block"
  root="${E2E_WORK_DIR}/answered"
  premortem_tree "${root}"
  premortem_readings "${root}" "${answer}"
  premortem_check "read_answered" "${root}"
  e2e_assert_eq "no_block" "${BLOCKS}" "none"
  e2e_assert_eq "one_warning" "${WARNINGS}" "reason-1"
  e2e_assert_eq "prints_the_answer" "$(holds "${REASON_1}" "The trj session is booked for week 2 of M1")" "yes"

  e2e_step "measured" "The same with the measurement on record: neither"
  root="${E2E_WORK_DIR}/measured"
  premortem_tree "${root}"
  premortem_record "${root}"
  premortem_readings "${root}" "${share}"
  premortem_check "read_measured" "${root}"
  e2e_assert_eq "no_block_measured" "${BLOCKS}" "none"
  e2e_assert_eq "no_warning_measured" "${WARNINGS}" "none"
  e2e_assert_eq "prints_the_measurement" \
    "$(holds "${REASON_1}" "| clear: GATE-SPARK-21: 410 s to threshold on one card (scratch) | GATE-SPARK-21 in registries/gates.toml |")" "yes"
  e2e_assert_eq "prints_the_training_share" \
    "$(holds "${REASON_2}" "| clear: training is 95% of the measured cycle | GATE-SPARK-21 |")" "yes"
  # Scratch values, read back from the printed rows; their artifact is the row's next cell.
  e2e_metric "reason_1_incumbent_time_to_threshold" "$(first_number "${REASON_1##*GATE-SPARK-21: }")" s --observe
  e2e_metric "reason_2_training_share" "$(first_number "${REASON_2##*| clear: }")" percent --observe

  e2e_step "runner" "The exit runner runs premortem after risk-review and does not exit"
  root="${E2E_WORK_DIR}/tree"
  local checks="${root}/scripts/exit/checks.toml"
  # The live rows of the two checks. `risk-review` is a stand-in that writes the review of step 5, so
  # the pre-mortem can only print a fired story when it runs second.
  printf '%s\n' '#!/usr/bin/env bash' 'set -euo pipefail' \
    'printf "%s" "${REVIEW}" >docs/delivery/exits/M0/risk-review.json' \
    "printf '%s\\n' '{\"blocks\":[],\"check\":\"risk-review\",\"milestone\":\"M0\",\"section\":\"\",\"warnings\":[]}'" \
    >"${root}/scripts/exit/risk-review.sh"
  cp "${E2E_REPO_ROOT}/scripts/exit/premortem.sh" "${root}/scripts/exit/premortem.sh"
  chmod +x "${root}/scripts/exit/risk-review.sh" "${root}/scripts/exit/premortem.sh"
  python3 -B - "${E2E_REPO_ROOT}/scripts/exit/checks.toml" "${checks}" <<'PY'
import sys

head, *rows = open(sys.argv[1], encoding="utf-8").read().split("\n[[check]]\n")
keep = [r for r in rows if 'id = "risk-review"' in r or 'id = "premortem"' in r]
if len(keep) != 2:
    sys.exit("checks.toml has %d of the two rows" % len(keep))
open(sys.argv[2], "w", encoding="utf-8").write("\n[[check]]\n".join([head, *reversed(keep)]))
PY
  export REVIEW='{"entries":[{"fired":"yes","id":"RISK-02"},{"fired":"no","id":"RISK-03"}],"schema":"frob.riskreview/1"}'
  FROB_PREMORTEM_BIN="${PREMORTEM}"
  export FROB_PREMORTEM_BIN
  FROB_EXIT_REVIEW_BIN="${EXIT_REVIEW}"
  export FROB_EXIT_REVIEW_BIN
  e2e_cmd --name "exit_review" --expect-exit 3 -- "${E2E_REPO_ROOT}/scripts/exit/review.sh" M0 --root "${root}" \
    --checks "${checks}" --reviewer session:reviewer --implementers session:implementer \
    --out-dir "${root}/exit" --json
  python3 -B - "${E2E_LAST_STDOUT}" >"${E2E_WORK_DIR}/runner.rows" <<'PY'
import json
import sys

record = json.load(open(sys.argv[1], encoding="utf-8"))
print(" ".join(record["checks_run"]))
print(record["verdict"])
PY
  local order verdict section
  {
    IFS= read -r order
    IFS= read -r verdict
  } <"${E2E_WORK_DIR}/runner.rows"
  section="$(cat "${root}/exit/EXIT.md")"
  e2e_assert_eq "runs_after_risk_review" "$(holds " ${order} " " risk-review premortem ")" "yes"
  e2e_assert_eq "verdict_is_not_exited" "$(holds "${verdict}" "not exited: ")" "yes"
  e2e_assert_eq "verdict_names_the_check" "$(holds "${verdict}" "premortem[N41-PM]/reason-1: premortem-warning-unanswered")" "yes"
  e2e_assert_eq "section_is_in_the_record" "$(holds "${section}" "**Outcome-level warnings:** 1 adverse, 1 without a written answer.")" "yes"
  e2e_assert_eq "story_is_read_after_the_review" "$(holds "${section}" "| fired: RISK-02 |")" "yes"

  e2e_step "fired" "A risk review in which RISK-02 fired: story 25 is printed as fired"
  root="${E2E_WORK_DIR}/fired"
  premortem_tree "${root}"
  printf '%s' "${REVIEW}" >"${root}/docs/delivery/exits/M0/risk-review.json"
  premortem_check "read_fired" "${root}"
  e2e_assert_eq "story_25_fired" "$(holds "${STORY_25}" "| fired: RISK-02 |")" "yes"

  e2e_step "of_record" "The registers of record are as they were"
  e2e_assert_digest_eq "registers_unchanged" "$(premortem_digest)" "${before}"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  premortem_exit_main "$@"
fi
