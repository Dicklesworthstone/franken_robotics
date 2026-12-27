#!/usr/bin/env bash
# Fast offline self-test for scripts/e2e/planted_controls.sh (RC2-43).
# Verifies syntax, shellcheck cleanliness, STD-E2E header, --dry-run exit 77,
# Rule 6 zero-delete hygiene, pure build-free helpers, and frob.e2elog/1 schema.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/planted_controls.sh"
LIB_SH="${REPO_ROOT}/scripts/e2e/lib.sh"

pass=0
fail=0

ok() {
  pass=$((pass + 1))
  printf 'PASS: %s\n' "$1"
}

bad() {
  fail=$((fail + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

if [ -x "${TARGET}" ]; then
  ok "script is executable"
else
  bad "script is not executable: ${TARGET}"
fi

if bash -n "${TARGET}"; then
  ok "bash -n syntax valid"
else
  bad "bash -n syntax failed"
fi

if command -v shellcheck >/dev/null 2>&1; then
  if shellcheck -S warning -x -P "${REPO_ROOT}" "${TARGET}"; then
    ok "shellcheck -S warning clean"
  else
    bad "shellcheck reported warnings/errors"
  fi
else
  ok "shellcheck absent (skipped)"
fi

if grep -q '^# e2e: bead=RC2-43 ' "${TARGET}"; then
  ok "header declares bead=RC2-43"
else
  bad "header missing bead=RC2-43"
fi

if grep -q 'plants=misspelled-id,noop-defect,broken-baseline,product-planted' "${TARGET}"; then
  ok "header declares all 4 required plants"
else
  bad "header missing required plants"
fi

# Rule 6 hygiene: zero destructive commands in target script.
if grep -En '(^|[[:space:];|&])(rm|unlink|rmdir)[[:space:]]' "${TARGET}" >/dev/null 2>&1; then
  bad "target script contains destructive command (Rule 6 violation)"
else
  ok "Rule 6 hygiene: zero destructive commands"
fi

# Verify every e2e_* helper invoked by the script exists in lib.sh.
missing_helpers=""
for fn in $(grep -oE '\be2e_[a-z0-9_]+' "${TARGET}" | sort -u); do
  if ! grep -Eq "^${fn}\(\)" "${LIB_SH}"; then
    missing_helpers="${missing_helpers} ${fn}"
  fi
done
if [ -z "${missing_helpers}" ]; then
  ok "all invoked e2e_* helpers exist in lib.sh"
else
  bad "undefined e2e_* helpers:${missing_helpers}"
fi

# Source build-free helpers and verify catalog enumeration + outcome classification.
# shellcheck disable=SC1090
FROB_E2E_LIB_ONLY=1 source "${TARGET}"

_lie_rows="$(_enumerate_planted_crate_catalog "${REPO_ROOT}" "frob-lie")"
_lie_ids="$(printf '%s\n' "${_lie_rows}" | awk -F'\t' '$1=="id"{n++}END{print n+0}')"
_lie_aliases="$(printf '%s\n' "${_lie_rows}" | awk -F'\t' '$1=="alias"{n++}END{print n+0}')"
if [ "${_lie_ids}" = "28" ] && [ "${_lie_aliases}" = "4" ]; then
  ok "catalog enumerator finds 28 canonical ids and 4 aliases in frob-lie"
else
  bad "catalog enumerator mismatch for frob-lie: ids=${_lie_ids} aliases=${_lie_aliases}"
fi

if [ "$(_classify_planted_outcome 0 0 101 0)" = "caught" ] \
  && [ "$(_classify_planted_outcome 0 0 0 0)" = "missed" ] \
  && [ "$(_classify_planted_outcome 0 0 0 1)" = "stale" ] \
  && [ "$(_classify_planted_outcome 101 0 101 0)" = "baseline-failed" ] \
  && [ "$(_classify_planted_outcome 0 0 97 0)" = "error:invalid-exit-97" ]; then
  ok "outcome classifier covers caught, missed, stale, baseline-failed, and exit-97 error"
else
  bad "outcome classifier mismatch"
fi

# Verify --dry-run exits 77 and prints planned steps.
WORK="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-rc2-43-selftest-$$"
LOGS_ROOT="${WORK}/logs"
SCRATCH_ROOT="${WORK}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

# Rust can concatenate a defect name with unrelated text on either side.
# Exercise the scanner on bytes, including the three real registry names.
printf 'sync-wait-ms\0nc-01oghn\0cx-placeholder\0' >"${WORK}/clean"
chmod +x "${WORK}/clean"
if _check_binary_strings_clean "${WORK}/clean" "${REPO_ROOT}"; then
  ok "incidental substrings are not catalog ids"
else
  bad "clean bytes flagged as planted"
fi
for id in nc-omit-805 nc-key-in-required nc-append-990 nc-0464 cx-019; do
  printf 'prefix%sother_text\0' "${id}" >"${WORK}/${id}"
  chmod +x "${WORK}/${id}"
  rc=0
  hits="$(_check_binary_strings_clean "${WORK}/${id}" "${REPO_ROOT}")" || rc=$?
  if [ "${rc}" = 1 ] && [ "${hits}" = "${id}" ]; then
    ok "find embedded ${id}"
  else
    bad "embedded ${id} returned ${rc}, hits='${hits}'"
  fi
done
if _check_binary_strings_clean "${WORK}/missing" "${REPO_ROOT}"; then
  bad "unreadable binary declared clean"
else
  ok "unreadable binary fails the scan"
fi

rc=0
E2E_LOGS_ROOT="${LOGS_ROOT}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}" \
  /bin/bash "${TARGET}" --dry-run >"${WORK}/dry.out" 2>"${WORK}/dry.err" || rc=$?
if [ "${rc}" -eq 77 ]; then
  ok "--dry-run exited 77"
else
  bad "--dry-run exited ${rc}, expected 77"
fi

if grep -Fq '[dry-run] step 1 (product_hygiene)' "${WORK}/dry.out" \
  && grep -Fq '[dry-run] step 2 (one_build_crate_table)' "${WORK}/dry.out" \
  && grep -Fq '[dry-run] step 3 (outcome_matrix)' "${WORK}/dry.out"; then
  ok "--dry-run prints all three planned steps"
else
  bad "--dry-run missing planned steps"
fi

# Verify all 4 plants satisfy run-all.sh --verify-plants' exact audit_plant_failed_asserts rule:
# exit == 1, >= 1 failed assert, 0 unrelated failed asserts (every failed assert carries the
# exact hyphenated plant name).
STUB_BIN="${WORK}/stub-bin"
mkdir -p "${STUB_BIN}"
cat > "${STUB_BIN}/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
if [ "${FROB_PLANTED:-}" = "frob-lie/nc-0464-typo" ]; then
  printf 'frob-planted: unknown or malformed selection: FROB_PLANTED=frob-lie/nc-0464-typo (crate `frob-lie`; exit 97)\n' >&2
  printf 'Caused by:\n  process exited with (exit status: 97)\n' >&2
  exit 101
fi
printf 'running 1 test\ntest stub_probe ... ok\ntest result: ok. 1 passed; 0 failed;\n'
exit 0
STUB
chmod +x "${STUB_BIN}/cargo"

for _pl in misspelled-id noop-defect broken-baseline product-planted; do
  _plogs="${WORK}/plant-${_pl}-logs"
  _pscratch="${WORK}/plant-${_pl}-scratch"
  mkdir -p "${_plogs}" "${_pscratch}"
  _prc=0
  PATH="${STUB_BIN}:${PATH}" \
    E2E_PLANT_FAILURE="${_pl}" \
    E2E_LOGS_ROOT="${_plogs}" \
    E2E_SCRATCH_ROOT="${_pscratch}" \
    /bin/bash "${TARGET}" >"${WORK}/plant_${_pl}.out" 2>"${WORK}/plant_${_pl}.err" || _prc=$?
  _pndjson="$(find "${_plogs}" -name '*.ndjson' | head -n 1)"
  if [ "${_prc}" -eq 1 ] && [ -n "${_pndjson}" ] && python3 -B - "${_pndjson}" "${_pl}" <<'PY'
import json, sys
total = 0
unrelated = 0
with open(sys.argv[1], encoding="utf-8") as fh:
    for line in fh:
        line = line.strip()
        if not line:
            continue
        obj = json.loads(line)
        if obj.get("event") == "assert" and obj.get("status") == "fail":
            total += 1
            name = obj.get("name", "")
            if sys.argv[2] not in name:
                unrelated += 1
assert total >= 1 and unrelated == 0, f"plant={sys.argv[2]} total={total} unrelated={unrelated}"
PY
  then
    ok "--verify-plants audit passes for plant=${_pl} (exit=1, plant_named=1, unrelated_fails=0)"
  else
    bad "--verify-plants audit failed for plant=${_pl} (rc=${_prc}, log=${_pndjson})"
  fi
done

printf '\nSummary: %d passed, %d failed\n' "${pass}" "${fail}"
[ "${fail}" -eq 0 ]
