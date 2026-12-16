#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/origin_labels.sh (N38b-07).
# Verifies syntax, dry-run exit 77, header metadata, --features test-support on
# frob-core, e2e_tier usage for g1_known_answers, both e2e_expect_caught gates
# (GATE-GAUNT-01 and GATE-GAUNT-05), literal e2e_plant arms, and helper functions
# without compiling Rust.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/origin_labels.sh"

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
  *"bead=N38b-07"*"milestone=M0"*"gates=GATE-GAUNT-01,GATE-GAUNT-05"*"plants=strip-label,headerless-fixture"*)
    pass "header metadata matches N38b-07 contract"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

grep -F -- '-p frob-core --features test-support' "${TARGET}" >/dev/null \
  || fail "CARGO_CORE must pass --features test-support for claim_product_origin"
pass "CARGO_CORE passes --features test-support"

grep -F 'e2e_tier "g1_known_answers" "ka:KA-610@host"' "${TARGET}" >/dev/null \
  || fail "g1_known_answers must be invoked via e2e_tier (tier-without-receipt lint)"
pass "g1_known_answers uses e2e_tier"

grep -F 'e2e_expect_caught "strip-label" --gate "GATE-GAUNT-01"' "${TARGET}" >/dev/null \
  || fail "GATE-GAUNT-01 must have an e2e_expect_caught control (no-control lint)"
grep -F 'e2e_expect_caught "headerless-fixture" --gate "GATE-GAUNT-05"' "${TARGET}" >/dev/null \
  || fail "GATE-GAUNT-05 must have an e2e_expect_caught control (no-control lint)"
pass "both GATE-GAUNT-01 and GATE-GAUNT-05 have e2e_expect_caught controls"

for p in strip-label headerless-fixture; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "both declared plants match literal e2e_plant contract"

# Source helpers and verify strip-label and headerless-fixture builders.
# shellcheck source=scripts/e2e/origin_labels.sh
source "${TARGET}"
E2E_REPO_ROOT="${REPO_ROOT}"
E2E_WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/origin-labels-test.XXXXXX")"

printf '{"entries":[{"synthetic":true}],"origin":["synthetic"]}\n' > "${E2E_WORK_DIR}/in.json"
_strip_origin_from_receipt "${E2E_WORK_DIR}/in.json" "${E2E_WORK_DIR}/stripped.json"
_write_origin_checker "${E2E_WORK_DIR}/check.py"
python3 -B "${E2E_WORK_DIR}/check.py" "${E2E_WORK_DIR}/in.json" || fail "checker should accept valid origin receipt"
strip_rc=0
python3 -B "${E2E_WORK_DIR}/check.py" "${E2E_WORK_DIR}/stripped.json" 2>/dev/null || strip_rc=$?
[ "${strip_rc}" -ne 0 ] || fail "checker must reject stripped-origin receipt"
pass "_strip_origin_from_receipt + _write_origin_checker catch stripped origin"

hdr_root="$(_make_headerless_scratch)"
[ -f "${hdr_root}/fixtures/gauntlet/planted_headerless.toml" ] \
  || fail "_make_headerless_scratch missing planted_headerless.toml"
pass "_make_headerless_scratch builds headerless fixture scratch tree"

printf 'ALL 9 CHECKS PASSED\n'
