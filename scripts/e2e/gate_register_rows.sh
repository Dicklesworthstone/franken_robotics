#!/usr/bin/env bash
# e2e: bead=N40-02 milestone=M0 labels=delivery,e2e,frob-conformance,gate,gauntlet,m0,registry,solid seed=0 timeout_s=1800 needs=cpu plants=deleted-row,claim-method,later-part,second-record,chapter-field
#
# End-to-end verification of the gate register's entry, registries/gates.toml (bead N40-02, §40.2 to §40.4):
#   1. Run the register::rows:: unit target: the 27 table counts, the seven claim counts, the
#      design-comparison list, the two-claim readings, parts against the exits listing each gate, parts
#      per exit, the pilot parts, printout freshness, the sibling gates, the reserved identifier, owner
#      sections and the planted controls RC-07, RC-08, RC-09 and RC-60.
#   2. Regenerate the printed register into scratch with the print_register example and compare it
#      byte for byte, and by BLAKE3 digest, with the committed docs/delivery/register/REGISTER.md.
#   3. Log the 27 table counts and the seven claim counts as metrics against the counts expected.
#   4. Plant, in scratch copies of gates.toml, (a) a deleted row, (b) claim `performance` changed to
#      `method`, (c) a part moved to a later milestone, (d) a second record for GATE-KIN-04 as a chapter
#      bead would write it and (e) a chapter declaration field (`fixture`) written into a row; each must
#      be caught naming the row, by the check that owns it.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "gate_register_rows" "N40-02" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] gate_register_rows.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
PRINTOUT_SRC="${E2E_REPO_ROOT}/docs/delivery/register/REGISTER.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-gate-register-rows-${E2E_RUN_ID}"
# A wrapper lane passes its shared target so the plain run and every plant run reuse one build.
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

SCRATCH="${E2E_WORK_DIR}/scratch_gate_register_rows"
mkdir -p "${SCRATCH}"

DELETED_ROW_TOML="${SCRATCH}/gates_deleted_row.toml"
CLAIM_METHOD_TOML="${SCRATCH}/gates_claim_method.toml"
LATER_PART_TOML="${SCRATCH}/gates_later_part.toml"
SECOND_RECORD_TOML="${SCRATCH}/gates_second_record.toml"
CHAPTER_FIELD_TOML="${SCRATCH}/gates_chapter_field.toml"

# Prepare the five planted copies in scratch; the repository's files are never touched.
python3 - "${GATES_SRC}" "${DELETED_ROW_TOML}" "${CLAIM_METHOD_TOML}" "${LATER_PART_TOML}" \
  "${SECOND_RECORD_TOML}" "${CHAPTER_FIELD_TOML}" <<'PY'
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")


def block(gate_id):
    """The row's text from its [[gate]] header up to the next [[gate]] header."""
    header = f'[[gate]]\nid = "{gate_id}"\n'
    start = text.index(header)
    body = start + len("[[gate]]")
    end = text.find("\n[[gate]]\n", body)
    return text[start:] if end < 0 else text[start:end + 1]


def write(path, planted, what):
    if planted == text:
        raise SystemExit(f"failed to plant {what}")
    Path(path).write_text(planted, encoding="utf-8")


kin04 = block("GATE-KIN-04")
atel12 = block("GATE-ATEL-12")

# (a) a row silently dropped (RC-09).
write(sys.argv[2], text.replace(kin04, "", 1), "a deleted row")
# (b) claim `performance` changed to `method`, a reading outside the seven.
write(sys.argv[3], text.replace(atel12, atel12.replace('claim = "performance"', 'claim = "method"', 1), 1),
      "claim method")
# (c) the M2 part of GATE-KIN-04 moved to a later milestone (RC-08).
write(sys.argv[4],
      text.replace(kin04, kin04.replace('[[gate.part]]\nmilestone = "M2"', '[[gate.part]]\nmilestone = "M4"', 1), 1),
      "a later part")
# (d) a second record for GATE-KIN-04, as a chapter bead entering its own row would write it.
write(sys.argv[5], text + "\n" + kin04, "a second record")
# (e) a chapter declaration field written into the row.
lines = kin04.split("\n")
at = next(i for i, line in enumerate(lines) if line.startswith("threshold = "))
lines.insert(at + 1, 'fixture = "fixtures/kinesis/transactional_rows.toml"')
write(sys.argv[6], text.replace(kin04, "\n".join(lines), 1), "a chapter field")
PY

# ---------------------------------------------------------------------------
# Step 1: the register::rows:: unit target on the register
# ---------------------------------------------------------------------------
e2e_step "rows_unit_suite" "Run the register::rows:: unit target on registries/gates.toml"

SUBJECT_GATES="${GATES_SRC}"
# The assert that reads a planted subject carries the plant's name, so `run-all.sh --verify-plants`
# can count the plant as caught (every failed assert must name the active plant).
PLANT_TAG=""
if e2e_plant "deleted-row"; then
  SUBJECT_GATES="${DELETED_ROW_TOML}"
  PLANT_TAG="deleted-row:"
elif e2e_plant "claim-method"; then
  SUBJECT_GATES="${CLAIM_METHOD_TOML}"
  PLANT_TAG="claim-method:"
elif e2e_plant "later-part"; then
  SUBJECT_GATES="${LATER_PART_TOML}"
  PLANT_TAG="later-part:"
elif e2e_plant "second-record"; then
  SUBJECT_GATES="${SECOND_RECORD_TOML}"
  PLANT_TAG="second-record:"
elif e2e_plant "chapter-field"; then
  SUBJECT_GATES="${CHAPTER_FIELD_TOML}"
  PLANT_TAG="chapter-field:"
fi

e2e_cmd --name "cargo_test_register_rows" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${SUBJECT_GATES}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::rows::
e2e_assert_eq "${PLANT_TAG}rows_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_rows_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "${PLANT_TAG}rows_unit_tests_passed" "${_rows_passed:-0}" "14"

# ---------------------------------------------------------------------------
# Step 2: regenerate the printout into scratch and compare it with the committed one
# ---------------------------------------------------------------------------
e2e_step "regenerate_printout" "Regenerate the printed register into scratch and diff it against the committed printout"

REGEN_PRINTOUT="${SCRATCH}/REGISTER.md"
e2e_cmd --name "print_register" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example print_register -- \
    --file "${GATES_SRC}" --out "${REGEN_PRINTOUT}" --committed "${PRINTOUT_SRC}"
e2e_assert_eq "print_register_exit" "${E2E_LAST_EXIT}" "0"
# On a mismatch the example's stdout (kept with the log) names the first differing line and both paths.
_printed_b3="$(sed -n 's/^printed_blake3 //p' "${E2E_LAST_STDOUT}")"
_committed_b3="$(sed -n 's/^committed_blake3 //p' "${E2E_LAST_STDOUT}")"
e2e_metric "printout_committed_blake3" "${_committed_b3:-missing}" "blake3"
e2e_metric "printout_regenerated_blake3" "${_printed_b3:-missing}" "blake3"
e2e_assert_digest_eq "printout_blake3_equals_committed" "${_printed_b3:-missing}" "${_committed_b3:-missing}" \
  --gate "GATE-GAUNT-10"

e2e_cmd --name "cmp_printout" --expect-exit "0,1" -- cmp "${PRINTOUT_SRC}" "${REGEN_PRINTOUT}"
e2e_assert_eq "printout_bytes_equal_committed" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 3: the 27 table counts and the seven claim counts, measured against the counts expected
# ---------------------------------------------------------------------------
e2e_step "count_metrics" "Measure the 27 table counts and the seven claim counts against the counts expected"

_counts="$(python3 - "${GATES_SRC}" <<'PY'
import re
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
LATE = {
    "GATE-PROG-SCHEDULE",
    # All 76 late-subsection convergence gates (N40-10, including BD-025's three)
    "GATE-WS-05", "GATE-WS-06", "GATE-WS-07", "GATE-WS-09",
    "GATE-GAUNT-02", "GATE-GAUNT-05", "GATE-GAUNT-08", "GATE-GAUNT-10",
    "GATE-MARROW-06", "GATE-SKEL-11", "GATE-SINEW-10", "GATE-TRAC-12",
    "GATE-AUGUR-31", "GATE-AUGUR-32", "GATE-CHRON-14", "GATE-WS-08",
    "GATE-FID-09", "GATE-GAUNT-04", "GATE-GAUNT-09", "GATE-GAUNT-11",
    "GATE-KIN-08", "GATE-KIN-11", "GATE-KIN-12", "GATE-KIN-13",
    "GATE-PHYLUM-09", "GATE-SENS-15", "GATE-SENS-18", "GATE-SPARK-23",
    "GATE-CORTEX-18", "GATE-CORTEX-19", "GATE-CORTEX-20", "GATE-ARENA-10",
    "GATE-ARENA-14", "GATE-HAB-16", "GATE-GAUNT-03", "GATE-GAUNT-06",
    "GATE-GAUNT-07", "GATE-SKEL-09", "GATE-SENS-16", "GATE-REFLEX-11",
    "GATE-CORTEX-21", "GATE-ARENA-11", "GATE-ARENA-12", "GATE-ARENA-13",
    "GATE-ARENA-15", "GATE-AUGUR-26", "GATE-AUGUR-27", "GATE-AUGUR-33",
    "GATE-AUTOPSY-09", "GATE-ATEL-17", "GATE-ATEL-19", "GATE-FOUNDRY-15",
    "GATE-TETHER-15", "GATE-TETHER-16", "GATE-SKEL-10", "GATE-TRAC-11",
    "GATE-SENS-17", "GATE-SHIELD-06", "GATE-SHIELD-07", "GATE-GAIT-04",
    "GATE-GAIT-05", "GATE-AUGUR-25", "GATE-AUGUR-28", "GATE-AUGUR-29",
    "GATE-AUGUR-30", "GATE-AUGUR-34", "GATE-AUGUR-35", "GATE-ATEL-18",
    "GATE-FOUNDRY-13", "GATE-FOUNDRY-14", "GATE-GROUND-11", "GATE-KIN-10",
    "GATE-HAB-15", "GATE-REFLEX-10", "GATE-CORTEX-22", "GATE-KIN-09",
}
SIBLINGS = {"INT-F3D-01", "INT-FDGR-01", "INT-FJAX-01", "INT-FTUI-01", "INT-FTX-01"}
TABLES = [
    ("admission", [], 32), ("sibling_admission", [], 5), ("lemma", ["LEMMA"], 7),
    ("marrow", ["MARROW"], 5), ("skeleton", ["SKEL"], 8), ("sinew", ["SINEW"], 9),
    ("kinesis_fidelity", ["KIN", "FID"], 15), ("phylum", ["PHYLUM"], 8), ("traction", ["TRAC"], 10),
    ("habitat", ["HAB"], 14), ("sensorium", ["SENS"], 14), ("spark", ["SPARK"], 23),
    ("reflex_gaits_shields", ["REFLEX", "GAIT", "SHIELD"], 17), ("cortex", ["CORTEX"], 17),
    ("arena_qualification", ["ARENA", "QUAL"], 12), ("augur", ["AUGUR"], 24), ("nemesis", ["NEMESIS"], 8),
    ("autopsy", ["AUTOPSY"], 8), ("atelier", ["ATEL"], 16), ("chronicle", ["CHRON"], 13),
    ("ground", ["GROUND"], 10), ("foundry", ["FOUNDRY"], 12), ("tether", ["TETHER"], 14),
    ("safety_security_privacy", ["SAFE"], 10), ("workspace", ["WS"], 4), ("gauntlet", ["GAUNT"], 1),
    ("tenfold", ["TENFOLD"], 13),
]
CLAIMS = [("known_answer", 197), ("design_comparison", 34), ("performance", 16), ("fidelity", 13),
          ("parity", 10), ("proof", 7), ("reality", 2)]

tables = {name: 0 for name, _, _ in TABLES}
claims = {name: 0 for name, _ in CLAIMS}
for row in text.split("\n[[gate]]\n")[1:]:
    head = row.split("[[gate.part]]")[0]
    gid = re.search(r'^id = "([^"]+)"', head, re.M).group(1)
    kind = re.search(r'^kind = "([^"]+)"', head, re.M)
    # The kill rows of the fallback ledger (§40.4) belong to no table of the compiled register.
    if gid in LATE or (kind and kind.group(1) == "kill"):
        continue
    claim = re.search(r'^claim = "([^"]+)"', head, re.M)
    if gid.startswith("INT-"):
        tables["sibling_admission" if gid in SIBLINGS else "admission"] += 1
    else:
        code = gid.split("-")[1]
        for name, codes, _ in TABLES:
            if code in codes:
                tables[name] += 1
    if kind and kind.group(1) == "convergence" and claim:
        key = claim.group(1).replace("-", "_")
        claims[key] = claims.get(key, 0) + 1
for name, _, want in TABLES:
    print(f"table_rows_{name} {tables[name]} {want}")
for name, want in CLAIMS:
    print(f"claim_rows_{name} {claims.get(name, 0)} {want}")
PY
)"
_n_metrics=0
while read -r _name _got _want; do
  [ -n "${_name}" ] || continue
  e2e_metric "${_name}" "${_got}" "rows" "==" "${_want}"
  _n_metrics=$((_n_metrics + 1))
done <<EOF
${_counts}
EOF
e2e_assert_eq "count_metrics_logged" "${_n_metrics}" "34"

# ---------------------------------------------------------------------------
# Step 4: five planted faults, each caught naming the row by the check that owns it
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Plant a deleted row, claim method, a later part, a second record and a chapter field"

# (a) A deleted row: count_by_table fails, and the exit check names the row it no longer finds.
e2e_expect_caught "plant_deleted_row" --gate "GATE-GAUNT-10" --cx "RC-09" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${DELETED_ROW_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::rows::
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "rows::tests::count_by_table ... FAILED" >/dev/null \
  && _combined_output | grep -F "GATE-KIN-04" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "deleted_row_caught_by_count_by_table_naming_row" "${_caught}" "1" --cx "RC-09"

# (b) Claim `method`: the load fails with claim-not-one-of-seven naming the row.
e2e_expect_caught "plant_claim_method" --gate "GATE-GAUNT-10" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${CLAIM_METHOD_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::rows::
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "claim-not-one-of-seven" >/dev/null \
  && _combined_output | grep -F "GATE-ATEL-12" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "claim_method_caught_by_claim_parse_naming_row" "${_caught}" "1"

# (c) A part moved to a later milestone: parts_equal_exits fails naming the row.
e2e_expect_caught "plant_later_part" --gate "GATE-GAUNT-10" --cx "RC-08" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${LATER_PART_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::rows::
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "rows::tests::parts_equal_exits ... FAILED" >/dev/null \
  && _combined_output | grep -F "GATE-KIN-04:" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "later_part_caught_by_parts_equal_exits_naming_row" "${_caught}" "1" --cx "RC-08"

# (d) A second record for GATE-KIN-04: the load fails with duplicate-id naming the row.
e2e_expect_caught "plant_second_record" --gate "GATE-GAUNT-10" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${SECOND_RECORD_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::rows::
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "duplicate-id" >/dev/null \
  && _combined_output | grep -F "GATE-KIN-04" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "second_record_caught_by_duplicate_id_naming_row" "${_caught}" "1"

# (e) A chapter declaration field in a row: the load fails with unknown-field naming the row and field.
e2e_expect_caught "plant_chapter_field" --gate "GATE-GAUNT-10" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${CHAPTER_FIELD_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::rows::
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "unknown-field" >/dev/null \
  && _combined_output | grep -F "GATE-KIN-04" >/dev/null \
  && _combined_output | grep -F "fixture" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "chapter_field_caught_by_unknown_field_naming_row" "${_caught}" "1"

# ---------------------------------------------------------------------------
# Evidence block (claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0)
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
e2e_gate "GATE-GAUNT-10"
