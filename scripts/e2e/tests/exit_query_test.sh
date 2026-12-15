#!/usr/bin/env bash
# Build-free regression test for scripts/e2e/exit_query.sh (N40-04).
# Verifies:
#   1. Syntax check, E2E_DRY_RUN=1 (exit 77), header metadata, and frob-e2e list discovery.
#   2. `_populate_passing_m0_python` produces valid TOML for gates.toml and controls.toml with
#      M0 parts marked `pass`, M0 kill decisions (KILL-FSIM, KILL-MCP) recorded, and ADRs/receipts created.
#   3. All seven RC plant mutators (`rc01`..`rc05`, `rc13`, `rc14`) produce valid TOML with
#      distinct target mutations.
#   4. `_extract_report_line` accurately parses real exit_report output lines.
#
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
SCRIPT="${REPO_ROOT}/scripts/e2e/exit_query.sh"
SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-exit-query-test-$$"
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
bash -n "${SCRIPT}" || fail "bash -n exit_query.sh"
ok "syntax check passes"

set +e
E2E_DRY_RUN=1 FROB_E2E_TOOL="${REPO_ROOT}/target/debug/frob-e2e" "${SCRIPT}" >"${SCRATCH_BASE}/dry_run.out" 2>&1
dry_exit=$?
set -e
[ "${dry_exit}" -eq 77 ] || fail "expected dry-run exit 77, got ${dry_exit}"
grep -F "[dry-run] exit_query.sh" "${SCRATCH_BASE}/dry_run.out" >/dev/null || fail "missing dry-run banner"
ok "E2E_DRY_RUN=1 exits 77"

# 2. Header metadata & frob-e2e discovery
header_line="$(sed -n '2p' "${SCRIPT}")"
for tok in "bead=N40-04" "milestone=M0" "gates=GATE-GAUNT-01,GATE-GAUNT-10" "plants=rc01,rc02,rc03,rc04,rc05,rc13,rc14"; do
  case "${header_line}" in
    *"${tok}"*) ;;
    *) fail "header missing ${tok}: ${header_line}" ;;
  esac
done
ok "header metadata matches N40-04 contract"

if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  list_out="$("${REPO_ROOT}/target/debug/frob-e2e" list --scripts-dir "${REPO_ROOT}/scripts/e2e" --bead N40-04)"
  printf '%s\n' "${list_out}" | grep -F "scripts/e2e/exit_query.sh" >/dev/null || fail "frob-e2e list did not find exit_query.sh"
  ok "frob-e2e list discovers exit_query.sh under N40-04"
fi

# 3. Source helper functions and test passing M0 generator + all 7 RC plants
# shellcheck source=scripts/e2e/exit_query.sh
source "${SCRIPT}"
export E2E_REPO_ROOT="${REPO_ROOT}"
export E2E_WORK_DIR="${SCRATCH_BASE}/work"
mkdir -p "${E2E_WORK_DIR}"

pass_tree="$(_make_scratch_tree "passing_m0")"
_populate_passing_m0_python "${pass_tree}" "test-commit-001" || fail "_populate_passing_m0_python failed"
ok "_populate_passing_m0_python produces valid TOML, ADRs, and clean receipts"

for p in rc01 rc02 rc03 rc04 rc05 rc13 rc14; do
  ptree="${E2E_WORK_DIR}/tree_${p}"
  cp -RP "${pass_tree}" "${ptree}"
  _apply_rc_plant_python "${ptree}" "${p}" || fail "plant ${p} failed"
  ok "plant ${p} applies cleanly with valid TOML"
done

# 4. Verify metric extractor
printf 'running 1 test\nexit_report: milestone=M0 verdict=not-ready due=42 kills=2 passed=0 blocking=44 register_digest=blake3:aaaa json_blake3=blake3:bbbb md_blake3=blake3:cccc receipt=/tmp/r.json reasons=pass-without-control,self-certified\ntest report ... ok\n' > "${SCRATCH_BASE}/rep.log"
read -r r_v r_d r_k r_p r_b r_rd r_jb r_mb r_rp r_rs < <(_extract_report_line "${SCRATCH_BASE}/rep.log" "M0")
[ "${r_v}" = "not-ready" ] && [ "${r_d}" = "42" ] && [ "${r_k}" = "2" ] && [ "${r_p}" = "0" ] && [ "${r_b}" = "44" ] \
  && [ "${r_rd}" = "blake3:aaaa" ] && [ "${r_jb}" = "blake3:bbbb" ] && [ "${r_mb}" = "blake3:cccc" ] \
  && [ "${r_rp}" = "/tmp/r.json" ] && [ "${r_rs}" = "pass-without-control,self-certified" ] \
  || fail "_extract_report_line mismatch: ${r_v} ${r_d} ${r_k} ${r_p} ${r_b} ${r_rd} ${r_jb} ${r_mb} ${r_rp} ${r_rs}"
ok "_extract_report_line parses exit_report output accurately"

# 5. Static E2E harness hygiene (valid e2e_metric ops + e2e_expect_caught per declared gate)
if grep -E 'e2e_metric[[:space:]].*--eq' "${SCRIPT}" >/dev/null; then
  fail "exit_query.sh uses invalid --eq flag with e2e_metric (must use ==)"
fi
grep -F 'e2e_expect_caught' "${SCRIPT}" >/dev/null || fail "exit_query.sh missing e2e_expect_caught"
grep -F '"GATE-GAUNT-01"' "${SCRIPT}" | grep -F '_run_rc_plant' >/dev/null || fail "missing GATE-GAUNT-01 negative control"
grep -F '"GATE-GAUNT-10"' "${SCRIPT}" | grep -F '_run_rc_plant' >/dev/null || fail "missing GATE-GAUNT-10 negative control"
ok "e2e_metric operator and per-gate e2e_expect_caught coverage verified"

printf 'ALL %d CHECKS PASSED\n' "${pass_count}"
