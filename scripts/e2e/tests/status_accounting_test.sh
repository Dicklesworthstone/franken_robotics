#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/status_accounting.sh (N38b-21, GATE-GAUNT-10).
#
# Verifies syntax, header metadata, dry-run exit 77, literal e2e_plant arms,
# e2e_tier usage (no raw g0_laws invocation under e2e_cmd), Rule 6 (no deletions),
# scratch-clone setup + row reset + hand-written pass + README edit mutators,
# and the vacuous-assertion negative control (comparing README with itself must
# be flagged as vacuous).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/status_accounting.sh"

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

# 1. File exists, executable, bash -n clean
if [ -x "${TARGET}" ] && bash -n "${TARGET}"; then
  pass "executable and bash -n clean"
else
  fail "status_accounting.sh must be executable and pass bash -n"
fi

# 2. Required `# e2e:` header fields
HDR="$(sed -n '2p' "${TARGET}")"
for tok in "bead=N38b-21" "milestone=M0" "labels=gauntlet,gate" "gates=GATE-GAUNT-10" "seed=0" "needs=cpu" "plants=self-certify,uncaught-control,edit-readme"; do
  if printf '%s\n' "${HDR}" | grep -Fq "${tok}"; then
    pass "header contains ${tok}"
  else
    fail "header missing ${tok}: ${HDR}"
  fi
done

# 3. Literal e2e_plant arms for all three declared plants
for plant in self-certify uncaught-control edit-readme; do
  if grep -Fq "e2e_plant \"${plant}\"" "${TARGET}"; then
    pass "literal e2e_plant \"${plant}\" arm present"
  else
    fail "missing literal e2e_plant \"${plant}\" arm"
  fi
done

# 4. STD-E2E tier-without-receipt guard: g0_laws invoked via e2e_tier, never raw e2e_cmd
if grep -Fq 'e2e_tier "g0_laws" "GATE-TEST-ACCT" --mutations' "${TARGET}" \
  && grep -Fq 'e2e_tier "g0_laws" "GATE-GAUNT-10" --mutations' "${TARGET}" \
  && grep -Fq -- '--features gauntlet-mutations --test status_accounting' "${TARGET}" \
  && grep -Fq -- '--bead "N38b-21"' "${TARGET}"; then
  pass "step 2, step 3 (--bead), step 6 (--features gauntlet-mutations), and step 8 configured cleanly"
else
  fail "missing required e2e_tier / --bead / --features gauntlet-mutations flags"
fi
if grep -E 'e2e_cmd.*--test[[:space:]]+g[0-5]_' "${TARGET}" >/dev/null 2>&1; then
  fail "must never invoke tier binary via raw e2e_cmd (tier-without-receipt)"
else
  pass "no raw e2e_cmd tier binary invocation"
fi

# 5. Never deletes files or directories (AGENTS.md Rule 6)
if grep -E '^[[:space:]]*[^#]*\b(rm|rmdir|unlink)\b' "${TARGET}" >/dev/null 2>&1; then
  fail "script must never invoke rm/rmdir/unlink (AGENTS.md Rule 6)"
else
  pass "no file/directory deletion commands"
fi

# 6. Committed registries/gates.toml never contains test fixture gate GATE-TEST-ACCT
if grep -Fq 'GATE-TEST-ACCT' "${REPO_ROOT}/registries/gates.toml"; then
  fail "committed registries/gates.toml must never contain GATE-TEST-ACCT"
else
  pass "committed registries/gates.toml contains no GATE-TEST-ACCT"
fi

# 7. Dry-run exits 77
rc=0
out="$("${TARGET}" --dry-run 2>&1)" || rc=$?
if [ "${rc}" -eq 77 ] && printf '%s\n' "${out}" | grep -Fq "step 8 (gate-entry)"; then
  pass "dry-run exits 77"
else
  fail "dry-run failed (rc=${rc}): ${out}"
fi

# 8. Source helpers and exercise scratch mutators + vacuous-assertion negative control
# shellcheck source=scripts/e2e/status_accounting.sh
source "${TARGET}"

WORK_DIR="${TMPDIR:-/tmp}/frob-status-accounting-selftest-$$"
mkdir -p "${WORK_DIR}"

# 8a. Non-vacuous README assertion check passes on real script
if _check_non_vacuous_views_assertion "${TARGET}" >/dev/null 2>&1; then
  pass "real status_accounting.sh passes non-vacuous README assertion check"
else
  fail "real status_accounting.sh failed non-vacuous check"
fi

# 8b. Negative control (N38b-21 test plan): deliberately broken script comparing README with itself
# must be flagged as vacuous!
VACUOUS_SCRIPT="${WORK_DIR}/vacuous_readme_check.sh"
cat > "${VACUOUS_SCRIPT}" <<'EOF'
#!/usr/bin/env bash
diff -u "${CLONE}/README.md" "${CLONE}/README.md"
EOF
vrc=0
vout="$(_check_non_vacuous_views_assertion "${VACUOUS_SCRIPT}" 2>&1)" || vrc=$?
if [ "${vrc}" -ne 0 ] && printf '%s\n' "${vout}" | grep -Fq "vacuous-assertion"; then
  pass "vacuous self-comparing README variant flagged as vacuous-assertion"
else
  fail "vacuous self-comparing README variant was not flagged (rc=${vrc}, out=${vout})"
fi

# 8c. Exercise scratch clone creation, reset, hand-written pass, and README edit mutator
CLONE="${WORK_DIR}/clone"
_prepare_scratch_clone "${REPO_ROOT}" "${CLONE}" "session:e2e-impl"
if git -C "${CLONE}" status --porcelain | grep -q .; then
  fail "scratch clone must start with a clean Git tree"
else
  pass "scratch clone initialized with clean Git commit under session:e2e-impl"
fi

_apply_handwritten_pass_plant "${CLONE}/registries/gates.toml" "session:e2e-fresh" "session:e2e-impl"
if _verify_recorded_row_in_gates "${CLONE}/registries/gates.toml" "GATE-TEST-ACCT" "session:e2e-fresh" >/dev/null 2>&1; then
  pass "handwritten pass mutator updates GATE-TEST-ACCT row cleanly"
else
  fail "handwritten pass mutator did not produce valid row"
fi

_reset_gate_test_acct_row "${CLONE}/registries/gates.toml"
if _verify_recorded_row_in_gates "${CLONE}/registries/gates.toml" "GATE-TEST-ACCT" "session:e2e-fresh" >/dev/null 2>&1; then
  fail "reset helper failed to revert GATE-TEST-ACCT back to not-run"
else
  pass "reset helper reverts GATE-TEST-ACCT back to not-run"
fi

ED_LINE="$(_apply_edit_readme_plant "${CLONE}/README.md")"
case "${ED_LINE}" in
  ''|*[!0-9]*)
    fail "README edit mutator did not emit numeric line number: ${ED_LINE}"
    ;;
  *)
    pass "README edit mutator changed open -> pass at line ${ED_LINE}"
    ;;
esac

# Regression 1: _reset_gate_test_acct_row and _apply_handwritten_pass_plant must NOT strip
# `commit` or corrupt trailing [[amendment]] blocks when GATE-TEST-ACCT is the last [[gate]].
AMEND_GATES="${WORK_DIR}/reordered_gates.toml"
cat > "${AMEND_GATES}" <<'EOF'
schema = "frob.gates/1"

[[gate]]
id = "GATE-TEST-ACCT"
kind = "convergence"
claim = "known-answer"
claim_id = "clm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
section = "38.15"
threshold = "weakest-input class never raised above Estimated"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-9901", "NC-9902"]

[[gate.part]]
milestone = "M0"
status = "pass"
measured = "weakest-input meet = Estimated"
evidence = ["receipts/gates/abcd.json"]
receipt = "abcd"
commit = "11111111"
recorded = { date = "2026-11-25", session = "session:e2e-fresh", implemented_by = "session:e2e-impl" }

[[amendment]]
id = "AMD-0001"
date = "2026-11-24"
commit = "deadbeef"
reason = "preserve trailing amendment fields"
EOF

_reset_gate_test_acct_row "${AMEND_GATES}"
_amend_ok="$(python3 -B - "${AMEND_GATES}" <<'PY'
import pathlib, sys, tomllib
doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
g = doc["gate"][0]
p = g["part"][0]
a = doc["amendment"][0]
assert p["status"] == "not-run" and p["measured"] == "" and "commit" not in p and "receipt" not in p
assert a["id"] == "AMD-0001" and a["commit"] == "deadbeef", f"amendment corrupted: {a}"
print("OK")
PY
)"
if [ "${_amend_ok}" = "OK" ]; then
  pass "_reset_gate_test_acct_row preserves trailing [[amendment]] commit field"
else
  fail "_reset_gate_test_acct_row corrupted trailing [[amendment]]: ${_amend_ok}"
fi

_apply_handwritten_pass_plant "${AMEND_GATES}" "session:e2e-fresh" "session:e2e-impl"
_amend_ok2="$(python3 -B - "${AMEND_GATES}" <<'PY'
import pathlib, sys, tomllib
doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
p = doc["gate"][0]["part"][0]
a = doc["amendment"][0]
assert p["status"] == "pass" and p["measured"] == "hand-written-pass"
assert a["id"] == "AMD-0001" and a["commit"] == "deadbeef", f"amendment corrupted: {a}"
print("OK")
PY
)"
if [ "${_amend_ok2}" = "OK" ]; then
  pass "_apply_handwritten_pass_plant preserves trailing [[amendment]] commit field"
else
  fail "_apply_handwritten_pass_plant corrupted trailing [[amendment]]: ${_amend_ok2}"
fi

# Regression 2: every --gate e2e_metric must carry a threshold operator (prevents [metric-no-threshold])
_bad_metrics="$(python3 -B - "${TARGET}" <<'PY'
import pathlib, re, sys
bad = []
for lineno, line in enumerate(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines(), 1):
    s = line.strip()
    if s.startswith("#") or "e2e_metric " not in s or "--gate" not in s:
        continue
    if not re.search(r'"(==|<=|>=|<|>)"', s):
        bad.append(f"{lineno}: {s}")
print("\n".join(bad))
PY
)"
if [ -z "${_bad_metrics}" ]; then
  pass "every --gate e2e_metric carries an explicit threshold operator"
else
  fail "unthresholded --gate e2e_metric found: ${_bad_metrics}"
fi

# Regression 3: check-generated invocations unset FROB_MILESTONE (avoids unrelated N13-REF M0 failure)
_xtask_count="$(grep -Fc 'CARGO_RUN_XTASK[@]}" check-generated --root' "${TARGET}" || true)"
_unset_count="$(grep -F -B 1 'CARGO_RUN_XTASK[@]}" check-generated --root' "${TARGET}" | grep -Fc 'env -u FROB_MILESTONE' || true)"
if [ "${_xtask_count}" -ge 3 ] && [ "${_xtask_count}" -eq "${_unset_count}" ]; then
  pass "all ${_xtask_count} check-generated invocations unset FROB_MILESTONE"
else
  fail "expected all check-generated invocations to use env -u FROB_MILESTONE (xtask=${_xtask_count}, unset=${_unset_count})"
fi

printf 'Summary: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
