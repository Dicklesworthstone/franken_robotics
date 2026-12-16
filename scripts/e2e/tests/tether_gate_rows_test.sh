#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/tether_gate_rows.sh (N32b-25).
# Verifies syntax, dry-run exit 77, header metadata, literal e2e_plant arms,
# scratch plant mutations, parser helper, README 16-row check, and live Tether
# gate + control + declaration integrity.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/tether_gate_rows.sh"

pass() { printf 'PASS: %s\n' "$1"; }
fail() { printf 'FAIL: %s\n' "$1" >&2; exit 1; }

bash -n "${TARGET}" || fail "syntax check failed"
pass "syntax check passes"

dry_rc=0
E2E_DRY_RUN=1 bash "${TARGET}" --dry-run >/dev/null 2>&1 || dry_rc=$?
[ "${dry_rc}" -eq 77 ] || fail "expected dry-run exit 77, got ${dry_rc}"
pass "E2E_DRY_RUN=1 exits 77"

header="$(sed -n '2p' "${TARGET}")"
case "${header}" in
  *"bead=N32b-25"*"milestone=M0"*"labels=tether,gate"*"gates= "*"plants=bad-claim-kind,dangling-measured-by"*)
    pass "header metadata matches N32b-25 contract"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in bad-claim-kind dangling-measured-by; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "both declared plants match literal e2e_plant contract"

# Verify self-recording guard: script must never pass record_gate in an e2e_cmd line.
if grep -E 'e2e_cmd.*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "e2e_cmd must never invoke record_gate (STD-E2E self-recording lint)"
fi
pass "no e2e_cmd invokes record_gate"

# Source helpers and test scratch tree + plants + parser + README check
# shellcheck source=scripts/e2e/tether_gate_rows.sh
source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/tether-gate-rows-test.XXXXXX")"

for p in bad-claim-kind dangling-measured-by; do
  tree="${WORK}/tree_${p}"
  _make_tether_scratch_tree "${REPO_ROOT}" "${tree}"
  _apply_tether_plant_python "${tree}" "${p}"
done
grep -F 'claim = "performance-of-the-method"' "${WORK}/tree_bad-claim-kind/registries/gates.toml" >/dev/null \
  || fail "bad-claim-kind plant did not mutate GATE-TETHER-01"
grep -F 'measured_by = ["BD-999999"]' "${WORK}/tree_dangling-measured-by/crates/frob-cli/contract.toml" >/dev/null \
  || fail "dangling-measured-by plant did not mutate GATE-TETHER-03"
pass "both scratch plants apply cleanly"

cat > "${WORK}/sample_out.txt" <<'TXT'
running 1 test
test tether_gate_rows_check ... tether_rows_found=23 tether_gates=16 tether_kills=7 min_controls_per_gate=1 total_controls=29 peerlink=due M4
ok
TXT

parsed="$(_parse_tether_check_output "${WORK}/sample_out.txt")"
[ "${parsed}" = "OK 23 16 7 1 29 due M4" ] || fail "parser mismatch: ${parsed}"
pass "_parse_tether_check_output parses libtest inline output cleanly"

readme_check="$(_verify_readme_tether_rows "${REPO_ROOT}/README.md")"
[ "${readme_check}" = "README_TETHER_ROWS=16" ] || fail "README check failed: ${readme_check}"
pass "README.md contains all 16 open Tether gate rows with registered controls"

# shellcheck disable=SC2016
grep -F 'check-generated --root "${E2E_REPO_ROOT}" --json' "${TARGET}" >/dev/null \
  || fail 'check-generated must pass --root E2E_REPO_ROOT (e2e_init runs inside E2E_WORK_DIR)'
pass "check-generated passes explicit --root E2E_REPO_ROOT"

printf 'ALL 9 CHECKS PASSED\n'
