#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/gauntlet_controls.sh (N38b-09, GATE-GAUNT-01).
#
# Verifies syntax, header metadata, dry-run exit 77 across milestones, invalid
# milestone rejection, STD-E2E rules (e2e_tier usage, no record_gate, no milestone
# word after `--`, literal e2e_plant arms), checkpoint/resume helpers, stdout
# parsers, and the scratch `detach-control` plant mutator.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/gauntlet_controls.sh"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

# 1. File exists, executable, valid bash syntax
if [ -x "${TARGET}" ] && bash -n "${TARGET}"; then
  pass "executable and bash -n clean"
else
  fail "gauntlet_controls.sh must be executable and pass bash -n"
fi

# 2. Required `# e2e:` header fields
HDR="$(sed -n '2p' "${TARGET}")"
for tok in "bead=N38b-09" "milestone=M0" "labels=gauntlet,gate,exit" "gates=GATE-GAUNT-01" "seed=0" "needs=cpu" "plants=detach-control,noop-control"; do
  if [[ "${HDR}" == *"${tok}"* ]]; then
    pass "header contains ${tok}"
  else
    fail "header missing ${tok}: ${HDR}"
  fi
done

# 3. Literal e2e_plant arms for both declared plants
for plant in detach-control noop-control; do
  if grep -Fq "e2e_plant \"${plant}\"" "${TARGET}"; then
    pass "literal e2e_plant \"${plant}\" arm present"
  else
    fail "missing literal e2e_plant \"${plant}\" arm"
  fi
done

# 4. STD-E2E self-recording guard: never invokes record_gate
if grep -E '^[[:space:]]*[^#]*\brecord_gate\b' "${TARGET}" >/dev/null 2>&1; then
  fail "script must never invoke record_gate (STD-E2E self-recording)"
else
  pass "no record_gate invocation (self-recording guard)"
fi

# 5. STD-E2E tier-without-receipt guard: g1_known_answers invoked via e2e_tier, never raw e2e_cmd
if grep -Fq 'e2e_tier "g1_known_answers" "GATE-GAUNT-01" --mutations' "${TARGET}"; then
  pass "step 7 invokes g1_known_answers via e2e_tier --mutations"
else
  fail "step 7 must invoke g1_known_answers via e2e_tier --mutations"
fi
if grep -E 'e2e_cmd.*--test[[:space:]]+g[0-5]_' "${TARGET}" >/dev/null 2>&1; then
  fail "must never invoke tier binary via raw e2e_cmd (tier-without-receipt)"
else
  pass "no raw e2e_cmd tier binary invocation"
fi
if grep -E 'e2e_metric.*--nc\b' "${TARGET}" >/dev/null 2>&1; then
  fail "e2e_metric does not accept --nc (causes harness exit 2)"
else
  pass "no invalid --nc option passed to e2e_metric"
fi
if grep -Fq 'e2e_expect_caught "detach-control" --gate "GATE-GAUNT-01" --nc "NC-0001"' "${TARGET}" \
  && grep -Fq 'e2e_expect_caught "noop-control" --gate "GATE-GAUNT-01" --nc "NC-0543"' "${TARGET}"; then
  pass "both self-check plants emit e2e_expect_caught for GATE-GAUNT-01"
else
  fail "both detach-control and noop-control must invoke e2e_expect_caught for GATE-GAUNT-01"
fi

# 6. Never deletes files or directories (AGENTS.md Rule 6)
if grep -E '^[[:space:]]*[^#]*\b(rm|rmdir|unlink)\b' "${TARGET}" >/dev/null 2>&1; then
  fail "script must never invoke rm/rmdir/unlink (AGENTS.md Rule 6)"
else
  pass "no file/directory deletion commands"
fi

# 7. Milestone passed via FROB_MILESTONE env var, never after `--` on control_review
if grep -E 'control_review.*--[[:space:]]+M[0-8]' "${TARGET}" >/dev/null 2>&1; then
  fail "control_review must read milestone from FROB_MILESTONE, never after --"
else
  pass "control_review passes milestone via FROB_MILESTONE only"
fi

# 8. Dry-run exits 77 for default M0 and explicit M1..M5 arguments
for arg in "" "M0" "M1" "M5"; do
  rc=0
  if [ -z "${arg}" ]; then
    out="$("${TARGET}" --dry-run 2>&1)" || rc=$?
  else
    out="$("${TARGET}" "${arg}" --dry-run 2>&1)" || rc=$?
  fi
  # grep -q can close a pipe before Bash 3 finishes printing the preview.
  if [ "${rc}" -eq 77 ] && [[ "${out}" == *"step 7 (gate-entry): FROB_TEST_SEED="*" FROB_MILESTONE=${arg:-M0} FROB_CONTROL_MATRIX_REQUIRE=1 e2e_tier g1_known_answers GATE-GAUNT-01 --mutations"* ]]; then
    pass "dry-run exits 77 (arg='${arg:-default}')"
  else
    fail "dry-run failed for arg='${arg:-default}' (rc=${rc}): ${out}"
  fi
done

# 9. Invalid milestone rejected with exit 2
rc=0
"${TARGET}" M9 --dry-run >/dev/null 2>&1 || rc=$?
if [ "${rc}" -eq 2 ]; then
  pass "invalid milestone M9 rejected with exit 2"
else
  fail "expected exit 2 for invalid milestone M9, got ${rc}"
fi

# 10. Source helper functions and test checkpoint, parsers, and detach-control scratch mutator
# shellcheck source=scripts/e2e/gauntlet_controls.sh
source "${TARGET}"

WORK_DIR="${TMPDIR:-/tmp}/frob-gauntlet-controls-selftest-$$"
mkdir -p "${WORK_DIR}"

# Test checkpoint helpers
CP="${WORK_DIR}/cp.tsv"
if ! _checkpoint_has_group "${CP}" "frob-core"; then
  pass "empty checkpoint has no completed group"
else
  fail "empty checkpoint unexpectedly matched frob-core"
fi
GROUP_FILE="${WORK_DIR}/groups"
PLAN="${WORK_DIR}/plan"
printf '%s\n' frob-core frob-lie > "${GROUP_FILE}"
printf 'frob-core\tg0_laws\tGATE-CORE-01\t0\t1\n' > "${PLAN}"
_checkpoint_open "${CP}" M0 13 2 "${GROUP_FILE}" "${PLAN}"
_checkpoint_record_group "${CP}" "frob-core"
_checkpoint_open "${CP}" M0 13 2 "${GROUP_FILE}" "${PLAN}"
if _checkpoint_has_group "${CP}" frob-core && ! _checkpoint_has_group "${CP}" frob-lie; then
  pass "same plan and seed resume only finished groups"
else
  fail "partial coverage lost on resume"
fi
if _checkpoint_open "${CP}" M1 13 2 "${GROUP_FILE}" "${PLAN}" ||
    _checkpoint_open "${CP}" M0 14 2 "${GROUP_FILE}" "${PLAN}" ||
    _checkpoint_open "${CP}" M0 13 0 /dev/null /dev/null; then
  fail "wrong milestone, wrong seed, or absent group selection was accepted"
else
  pass "cannot resume at another milestone, another seed, or with no groups"
fi
if _checkpoint_open "${CP}" M0 13 2 "${GROUP_FILE}" /dev/null; then
  fail "changed plan reused finished groups"
else
  pass "changed plan is rejected even with the same group count"
fi
_checkpoint_record_group "${CP}" "frob-lie"
_checkpoint_record_group "${CP}" "frob-core"
_checkpoint_record_receipt "${CP}" "target/gauntlet/receipts/aaaa.json"
_checkpoint_record_receipt "${CP}" "target/gauntlet/receipts/bbbb.json"
_checkpoint_record_receipt "${CP}" "target/gauntlet/receipts/aaaa.json"

cnt="$(_checkpoint_count_done "${CP}")"
if [ "${cnt}" = "2" ] && _checkpoint_has_group "${CP}" "frob-lie"; then
  pass "checkpoint deduplicates completed groups (count=2)"
else
  fail "checkpoint count mismatch: got ${cnt}"
fi
RLIST="${WORK_DIR}/receipts.txt"
_checkpoint_extract_receipts "${CP}" "${RLIST}"
rlines="$(wc -l < "${RLIST}" | tr -d ' ')"
if [ "${rlines}" = "2" ]; then
  pass "checkpoint deduplicates receipt paths (count=2)"
else
  fail "receipt extraction expected 2 lines, got ${rlines}"
fi

# Test parsers
MEASURED="${WORK_DIR}/measured.out"
printf 'TRIPLE\t3\t4\t1\nCOVERAGE\t2/3\n' > "${MEASURED}"
if [ "$(_matrix_measurement "${MEASURED}" "2/3")" = "3 4 1 2/3" ]; then
  pass "interrupted run keeps measured count and partial coverage"
else
  fail "interrupted matrix count or coverage was changed"
fi
if _matrix_measurement /dev/null "2/3" || _matrix_measurement "${MEASURED}" "3/3"; then
  fail "missing matrix or invented full coverage was accepted"
else
  pass "missing and inconsistent builder output cannot satisfy coverage"
fi
printf 'TRIPLE\t4\t4\t0\n' >> "${MEASURED}"
if _matrix_measurement "${MEASURED}" "2/3"; then
  fail "conflicting measurements were accepted"
else
  pass "multiple triples cannot replace a measured failure"
fi
SAMPLE_OUT="${WORK_DIR}/sample.out"
cat > "${SAMPLE_OUT}" <<'EOF'
GATES_SELECTED=47
PASS_GATES_ZERO_CONTROLS=0
control_review milestone=M0 due_gates=12 due_controls=24 suspects=3 undisposed=2
EOF
if [ "$(_parse_kv_stdout "${SAMPLE_OUT}" "GATES_SELECTED")" = "47" ] \
  && [ "$(_parse_suspects_undisposed "${SAMPLE_OUT}" M0)" = "2" ] \
  && [ "$(_extract_receipt_hash "target/gauntlet/receipts/abcdef0123.json")" = "abcdef0123" ]; then
  pass "stdout and receipt-hash parsers extract expected fields"
else
  fail "stdout/receipt-hash parser mismatch"
fi
if _parse_suspects_undisposed /dev/null M0 || _parse_suspects_undisposed "${SAMPLE_OUT}" M1; then
  fail "absent or wrong-milestone report counted as evidence"
else
  pass "empty output and another milestone cannot clear suspects"
fi
printf 'test control_review_workspace ... control_review milestone=M0 due_gates=12 due_controls=24 suspects=3 undisposed=0\n' >> "${SAMPLE_OUT}"
if _parse_suspects_undisposed "${SAMPLE_OUT}" M0; then
  fail "contradictory reports must not clear suspects"
else
  pass "contradictory libtest reports are rejected"
fi

# Test scratch detach-control plant mutator on a copy of live registries/gates.toml
SCRATCH_TREE="${WORK_DIR}/scratch_tree"
_make_registry_scratch_tree "${REPO_ROOT}" "${SCRATCH_TREE}"
_apply_detach_control_plant "${SCRATCH_TREE}" "M0"
if python3 -B - "${SCRATCH_TREE}/registries/gates.toml" <<'PY'
import pathlib, sys, tomllib
doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
hits = [
    g["id"]
    for g in doc["gate"]
    if g.get("controls") == []
    and any(p.get("status") == "pass" for p in g.get("part", []))
]
assert hits, "expected at least one pass gate with empty controls after detach-control plant"
PY
then
  pass "detach-control scratch mutator produces a valid gates.toml with a pass row lacking controls"
else
  fail "detach-control scratch mutator failed to detach a pass gate's controls"
fi

printf 'Summary: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
