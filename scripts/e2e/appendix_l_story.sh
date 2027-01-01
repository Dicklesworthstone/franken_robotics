#!/usr/bin/env bash
# e2e: bead=NJL-07 milestone=M1 labels=gauntlet,golden,appendix-l seed=1 timeout_s=3600 needs=cpu plants=specimen-byte,story-fact
#
# The nine artifacts of Appendix L as one story (NJL-07). It claims no gate.
#   1. The tool on a scratch copy of the synthetic test tree: the files are those of the manifest and
#      the eight facts hold. The two plants break that copy.
#   2. The end-to-end scripts of the artifacts, in story order and in one scratch root, so that an
#      identity which one of them obtains is the input of the next. FROB_STORY_ROOT names that root.
#      What each reports as `identity:<abbreviation>` is compared with the identity map once blessed.
#   3. The golden files of record and the facts of the story that they already allow.
#   4. scripts/exit/review.sh at M1 on a scratch tree with a broken fact: the exit record is blocked by
#      `appendix-l-story` with the fact and with every artifact that is due and missing.
#
# FROB_STORY_EXIT=Mn, set by scripts/exit/appendix-l-story.sh, runs steps 2 and 3 alone for the exit of
# Mn. An artifact that is due and missing then fails. Without it such an artifact is a skip.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

GOLDEN_REL="fixtures/golden/appendix-l"
TEST_TREE_REL="crates/frob-conformance/tests/data/golden_appendix_l"
# Artifact, the milestone at which its script is due, and the script, in story order.
STORY="L4 M1 art_l4_fmission.sh
L1 M1 art_l1_fbot.sh
L2 M1 art_l2_fmodule.sh
L3 M3 art_l3_ftask.sh
L6 M3 art_l6_fmcw.sh
L9 M3 art_l9_mcp_session.sh
L8 M3 art_l8_plan.sh
L5 M4 art_l5_fenergy.sh
L7 M3 art_l7_frobcert.sh"
# Until the script of L.3 is due, this test of its crate stands for it from M1.
TASK_TEST_REL="crates/frob-spec/tests/golden_l3.rs"

# Print one value per line of a JSON report of `frob-golden check`: story_report FILE QUESTION [ARG]
story_report() {
  python3 -B - "$@" <<'PY'
import json
import sys

report, question, args = json.load(open(sys.argv[1], encoding="utf-8")), sys.argv[2], sys.argv[3:]
facts = report.get("facts", [])
if question == "findings":
    print("; ".join("%s: %s" % (f["file"], f["reason"]) for f in report["findings"]) or "none")
elif question == "failed":
    print(" ".join(str(f["fact"]) for f in facts if f["outcome"] == "fail") or "none")
elif question == "passed":
    print(sum(f["outcome"] == "pass" for f in facts))
elif question == "artifacts":
    print(" ".join(report["artifacts"]))
elif question == "facts":
    for f in facts:
        print("\t".join([str(f["fact"]), f["outcome"], f["since"], ",".join(f["missing"]) or "-", f["title"]]))
elif question == "checks":
    for f in facts:
        for c in f["checks"] if str(f["fact"]) == args[0] else []:
            print("\t".join([c["name"], c["observed"] or "(none)", c["expected"] or "(none)"]))
elif question == "identities":
    # What the log in args[0] reports, with the blessed value: abbreviation, observed, blessed or "-".
    known = {i["abbrev"]: i["full"] for i in report["identities"]}
    for line in open(args[0], encoding="utf-8"):
        e = json.loads(line)
        name = e.get("name", "") if e["event"] == "assert" and e["status"] == "pass" else ""
        if name.startswith("identity:"):
            abbrev = name[len("identity:"):]
            print("\t".join([abbrev, e["observed"], known.get(abbrev, "unknown") or "-"]))
PY
}

# Change one text of a scratch golden file; with `enter`, also its hash in the manifest.
story_change() {
  python3 -B - "$@" <<'PY'
import hashlib
import sys

how, root, rel, old, new = sys.argv[1:]
path, manifest = "%s/%s" % (root, rel), "%s/MANIFEST.toml" % root
before = open(path, "rb").read()
after = before.replace(old.encode(), new.encode())
if before.count(old.encode()) != 1:
    sys.exit("%s holds %r %d times" % (rel, old, before.count(old.encode())))
open(path, "wb").write(after)
if how == "enter":
    rows = open(manifest, encoding="utf-8").read()
    digests = [hashlib.sha256(b).hexdigest() for b in (before, after)]
    open(manifest, "w", encoding="utf-8").write(rows.replace(*digests))
PY
}

# Whether milestone $1 is not later than milestone $2.
due() {
  [ "${1#M}" -le "${2#M}" ]
}

# The tool's report on a golden directory, in ${E2E_WORK_DIR}/NAME.json. Findings and failed facts are
# read from the report, so exit 1 is no failure of this call.
story_check() {
  e2e_cmd --name "check_$1" --expect-exit 0,1 -- "${GOLDEN}" check --story --json --dir "$2"
  cp "${E2E_LAST_STDOUT}" "${E2E_WORK_DIR}/$1.json"
}

story_tool_step() {
  local tree="${E2E_WORK_DIR}/test_tree"
  e2e_step "tool" "The tool on a scratch copy of the synthetic test tree"
  cp -R "${E2E_REPO_ROOT}/${TEST_TREE_REL}" "${tree}"
  if e2e_plant "specimen-byte"; then
    story_change edit "${tree}" "L8/plan.specimen.json" '"n": 64' '"n": 65'
  fi
  if e2e_plant "story-fact"; then
    story_change enter "${tree}" "L1/quad-tray.resolved.fbot.json" '"1/7 m"' '"1/6 m"'
  fi
  story_check "test_tree" "${tree}"
  e2e_assert_eq "specimen-byte" "$(story_report "${E2E_WORK_DIR}/test_tree.json" findings)" "none"
  if e2e_plant "specimen-byte"; then
    exit 0
  fi
  e2e_assert_eq "story-fact" "$(story_report "${E2E_WORK_DIR}/test_tree.json" failed)" "none"
  if e2e_plant "story-fact"; then
    exit 0
  fi
  e2e_assert_eq "facts_evaluated" "$(story_report "${E2E_WORK_DIR}/test_tree.json" passed)" "8"
}

# One artifact: run its script if it is due and there, and compare the identities that it reports.
story_artifact() {
  local artifact="$1" since="$2" script="$3" log latest abbrev observed blessed
  e2e_step "${artifact}" "${script}, due from ${since}"
  if [ "${artifact}" = "L3" ] && due M1 "${MILESTONE}" && ! due "${since}" "${MILESTONE}"; then
    if [ -f "${E2E_REPO_ROOT}/${TASK_TEST_REL}" ]; then
      e2e_cmd --name "L3_golden_test" -- cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
        -p frob-spec --test golden_l3
      e2e_assert_eq "golden_l3_exit" "${E2E_LAST_EXIT}" "0"
    else
      story_missing "${TASK_TEST_REL} is due from M1"
    fi
    return 0
  fi
  if ! due "${since}" "${MILESTONE}"; then
    e2e_skip "${script} is due from ${since}"
    return 0
  fi
  if [ ! -f "${E2E_REPO_ROOT}/scripts/e2e/${script}" ]; then
    story_missing "${script} is due from ${since}"
    return 0
  fi
  e2e_cmd --name "${artifact}_script" --expect-exit 0,1,2,77 -- env -u E2E_PLANT_FAILURE -u FROB_STORY_EXIT \
    FROB_STORY_ROOT="${STORY_ROOT}" bash "${E2E_REPO_ROOT}/scripts/e2e/${script}"
  e2e_assert_eq "script_exit" "${E2E_LAST_EXIT}" "0"
  log="${E2E_LOGS_ROOT:-${E2E_REPO_ROOT}/target/e2e-logs}/${script%.sh}"
  latest="$(cat "${log}/LATEST" 2>/dev/null || true)"
  if [ "${E2E_LAST_EXIT}" != "0" ] || [ -z "${latest}" ]; then
    return 0
  fi
  while IFS="$(printf '\t')" read -r abbrev observed blessed; do
    if [ -z "${abbrev}" ]; then
      continue
    elif [ "${blessed}" = "-" ]; then
      e2e_skip "identity:${abbrev} = ${observed} is not blessed yet"
    else
      e2e_assert_digest_eq "identity:${abbrev}" "${observed}" "${blessed}"
    fi
  done <<EOF
$(story_report "${E2E_WORK_DIR}/record.json" identities "${log}/${latest}.ndjson")
EOF
}

# Something due is not there: a failure at an exit, else a skip.
story_missing() {
  if [ -n "${FROB_STORY_EXIT:-}" ]; then
    e2e_assert_eq "is_there" "$1 and is missing" "present"
  else
    e2e_skip "$1 and not written yet"
  fi
}

story_facts() {
  local number outcome since missing title name observed expected
  while IFS="$(printf '\t')" read -r number outcome since missing title; do
    e2e_step "fact_${number}" "${title}"
    if [ "${outcome}" = "not-due" ]; then
      if [ -n "${FROB_STORY_EXIT:-}" ] && due "${since}" "${MILESTONE}"; then
        e2e_assert_eq "is_evaluable" "due from ${since}, and no golden file of ${missing} is entered" "yes"
      else
        e2e_skip "not evaluable before ${missing} is entered, due from ${since}"
      fi
      continue
    fi
    while IFS="$(printf '\t')" read -r name observed expected; do
      e2e_assert_eq "$(printf '%s' "${name}" | tr -cs 'A-Za-z0-9\n' '_')" "${observed}" "${expected}"
    done <<EOF
$(story_report "${E2E_WORK_DIR}/record.json" checks "${number}")
EOF
  done <<EOF
$(story_report "${E2E_WORK_DIR}/record.json" facts)
EOF
}

# A scratch repository for the exit runner: the test tree as the golden files of record, with a broken
# fact, no artifact scripts, and the row of the check that is under test.
story_exit_step() {
  local root="${E2E_WORK_DIR}/exit" part
  e2e_step "exit" "The exit of M1 is blocked by a failed fact and by every missing artifact"
  mkdir -p "${root}/scripts/e2e" "${root}/scripts/exit" "${root}/fixtures/golden" "${root}/docs/delivery/exits"
  cp -R "${E2E_REPO_ROOT}/registries" "${root}/registries"
  cp -R "${E2E_REPO_ROOT}/${TEST_TREE_REL}" "${root}/${GOLDEN_REL}"
  story_change enter "${root}/${GOLDEN_REL}" "L1/quad-tray.resolved.fbot.json" '"1/7 m"' '"1/6 m"'
  for part in e2e/lib.sh e2e/appendix_l_story.sh exit/appendix-l-story.sh; do
    cp "${E2E_REPO_ROOT}/scripts/${part}" "${root}/scripts/${part}"
  done
  python3 -B - "${E2E_REPO_ROOT}/scripts/exit/checks.toml" "${root}/scripts/exit/checks.toml" <<'PY'
import sys

head, *rows = open(sys.argv[1], encoding="utf-8").read().split("\n[[check]]\n")
keep = [r for r in rows if 'id = "appendix-l-story"' in r]
if len(keep) != 1:
    sys.exit("checks.toml has %d rows of appendix-l-story" % len(keep))
open(sys.argv[2], "w", encoding="utf-8").write("\n[[check]]\n".join([head, *keep]))
PY
  e2e_cmd --name "attached_check" -- env -u E2E_PLANT_FAILURE FROB_GOLDEN_BIN="${GOLDEN}" \
    bash "${root}/scripts/exit/appendix-l-story.sh" M1 --root "${root}" --json
  python3 -B - "${E2E_LAST_STDOUT}" >"${E2E_WORK_DIR}/blocks" <<'PY'
import json
import sys

answer = json.load(open(sys.argv[1], encoding="utf-8"))
print(" ".join(b["id"] for b in answer["blocks"]))
print(next((b["reason"] for b in answer["blocks"] if b["id"] == "fact-1"), "none"))
PY
  {
    IFS= read -r BLOCKS
    IFS= read -r WHY
  } <"${E2E_WORK_DIR}/blocks"
  e2e_assert_eq "blocks" "${BLOCKS}" "L4 L1 L2 L3 fact-1"
  e2e_assert_eq "names_both_values" "${WHY}" "v_is_the_centre_of_the_cell: 6, expected 7"
  e2e_cmd --name "exit_review" --expect-exit 3 -- env -u E2E_PLANT_FAILURE FROB_GOLDEN_BIN="${GOLDEN}" \
    FROB_EXIT_REVIEW_BIN="${EXIT_REVIEW}" "${E2E_REPO_ROOT}/scripts/exit/review.sh" M1 --root "${root}" \
    --checks "${root}/scripts/exit/checks.toml" --reviewer session:reviewer \
    --implementers session:implementer --out-dir "${root}/exit-record" --json
  e2e_assert_eq "record_names_the_fact" "$(python3 -B -c 'import json, sys
verdict = json.load(open(sys.argv[1], encoding="utf-8"))["verdict"]
print("yes" if "appendix-l-story[NJL-07]/fact-1" in verdict else verdict)' "${E2E_LAST_STDOUT}")" "yes"
}

appendix_l_story_main() {
  e2e_init "appendix_l_story" "NJL-07" "$@"
  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run] appendix_l_story.sh (tool, 9 artifacts, 8 facts, exit runner, 2 plants)\n'
    exit 77
  fi

  MILESTONE="${FROB_STORY_EXIT:-M1}"
  GOLDEN="${FROB_GOLDEN_BIN:-}"
  EXIT_REVIEW="${FROB_EXIT_REVIEW_BIN:-}"
  local target line
  target="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-golden}}"
  if [ ! -x "${GOLDEN}" ] || { [ -z "${FROB_STORY_EXIT:-}" ] && [ ! -x "${EXIT_REVIEW}" ]; }; then
    mkdir -p "${target}"
    CARGO_TARGET_DIR="${target}" cargo build --offline -j 1 --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
      -p frob-conformance --bin frob-golden --example exit_review >/dev/null
    GOLDEN="${target}/debug/frob-golden"
    EXIT_REVIEW="${target}/debug/examples/exit_review"
  fi

  if [ -z "${FROB_STORY_EXIT:-}" ]; then
    story_tool_step
  fi

  STORY_ROOT="${E2E_WORK_DIR}/story"
  mkdir -p "${STORY_ROOT}"
  e2e_step "golden_files" "The golden files of record"
  story_check "record" "${E2E_REPO_ROOT}/${GOLDEN_REL}"
  e2e_assert_eq "findings" "$(story_report "${E2E_WORK_DIR}/record.json" findings)" "none"
  while read -r line; do
    # shellcheck disable=SC2086 # three words
    story_artifact ${line}
  done <<EOF
${STORY}
EOF
  story_facts

  if [ -z "${FROB_STORY_EXIT:-}" ]; then
    story_exit_step
  fi
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  appendix_l_story_main "$@"
fi
