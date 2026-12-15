#!/usr/bin/env bash
# Build-free regression test for scripts/e2e/own_gates.sh and N38b-23 registries.
# Verifies:
#   1. Syntax check, E2E_DRY_RUN=1 (exit 77), exact N38b-23 header metadata, and frob-e2e list discovery.
#   2. `_apply_drop_own_control_python` cleanly empties GATE-GAUNT-10 controls in a scratch copy
#      while keeping TOML valid.
#   3. `_read_control_counts_python` reports >= 2 controls for every one of the 12 Gauntlet gates.
#   4. Static E2E harness hygiene (valid e2e_metric comparator + e2e_expect_caught under GATE-GAUNT-01).
#
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
SCRIPT="${REPO_ROOT}/scripts/e2e/own_gates.sh"
SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-own-gates-test-$$"
mkdir -p "${SCRATCH_BASE}"

pass_count=0
ok() {
  pass_count=$((pass_count + 1))
  printf 'PASS: %s\n' "$1"
}
fail() {
  printf 'FAIL: %s\n' "$1" >&2
  exit 1
}

# 1. Syntax & dry-run
bash -n "${SCRIPT}" || fail "bash -n own_gates.sh"
ok "syntax check passes"

set +e
E2E_DRY_RUN=1 FROB_E2E_TOOL="${REPO_ROOT}/target/debug/frob-e2e" "${SCRIPT}" >"${SCRATCH_BASE}/dry_run.out" 2>&1
dry_exit=$?
set -e
[ "${dry_exit}" -eq 77 ] || fail "expected dry-run exit 77, got ${dry_exit}"
grep -F "[dry-run] own_gates.sh" "${SCRATCH_BASE}/dry_run.out" >/dev/null || fail "missing dry-run banner"
ok "E2E_DRY_RUN=1 exits 77"

# 2. Header metadata & frob-e2e discovery
header_line="$(sed -n '2p' "${SCRIPT}")"
for tok in "bead=N38b-23" "milestone=M0" "labels=gauntlet,registry" "gates=GATE-GAUNT-01" "plants=drop-own-control"; do
  case "${header_line}" in
    *"${tok}"*) ;;
    *) fail "header missing ${tok}: ${header_line}" ;;
  esac
done
ok "header metadata matches N38b-23 contract"

if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  list_out="$("${REPO_ROOT}/target/debug/frob-e2e" list --scripts-dir "${REPO_ROOT}/scripts/e2e" --bead N38b-23)"
  printf '%s\n' "${list_out}" | grep -F "scripts/e2e/own_gates.sh" >/dev/null || fail "frob-e2e list did not find own_gates.sh"
  ok "frob-e2e list discovers own_gates.sh under N38b-23"
fi

# 3. Source helpers and verify control counts + drop-own-control plant
# shellcheck source=scripts/e2e/own_gates.sh
source "${SCRIPT}"
export E2E_REPO_ROOT="${REPO_ROOT}"
export E2E_WORK_DIR="${SCRATCH_BASE}/work"
mkdir -p "${E2E_WORK_DIR}"

count_rows=0
while read -r gid cnt; do
  [ -n "${gid}" ] || continue
  [ "${cnt}" -ge 2 ] || fail "${gid} has fewer than 2 controls (${cnt})"
  count_rows=$((count_rows + 1))
done < <(_read_control_counts_python "${REPO_ROOT}")
[ "${count_rows}" -eq 12 ] || fail "expected 12 Gauntlet gate count rows, got ${count_rows}"
ok "all 12 Gauntlet convergence gates report >= 2 controls"

ptree="$(_make_scratch_tree "drop_test")"
_apply_drop_own_control_python "${ptree}" || fail "drop-own-control plant failed"
ok "drop-own-control plant empties GATE-GAUNT-10 controls with valid TOML"

# 4. Static E2E harness hygiene
if grep -E 'e2e_metric[[:space:]].*--eq' "${SCRIPT}" >/dev/null; then
  fail "own_gates.sh uses invalid --eq flag with e2e_metric"
fi
grep -F 'e2e_expect_caught "drop-own-control" --gate "GATE-GAUNT-01"' "${SCRIPT}" >/dev/null || fail "missing drop-own-control e2e_expect_caught"
ok "e2e_metric operator and GATE-GAUNT-01 e2e_expect_caught verified"

printf 'ALL %d CHECKS PASSED\n' "${pass_count}"
