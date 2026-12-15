#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/suite_ka_registry.sh (N33-KA).
# Verifies syntax, dry-run exit 77, header metadata (including empty gates=),
# literal e2e_plant arms, all 3 scratch plants, pilot receipts copied into
# scratch trees, parser handling of libtest inline prefix, and live row counts.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/suite_ka_registry.sh"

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
  *"bead=N33-KA"*"milestone=M0"*"labels=suite,registry"*"gates= "*"plants=deleted-control,to-set-tolerance,chapter-file"*)
    pass "header metadata matches N33-KA contract (including empty gates=)"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in deleted-control to-set-tolerance chapter-file; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "all 3 declared plants match literal e2e_plant contract"

# Verify scratch tree copy + all 3 plants + parser helper
# shellcheck source=scripts/e2e/suite_ka_registry.sh
source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/suite-ka-test.XXXXXX")"

for p in deleted-control to-set-tolerance chapter-file; do
  tree="${WORK}/tree_${p}"
  _make_suite_scratch_tree "${REPO_ROOT}" "${tree}"
  _apply_suite_plant_python "${tree}" "${p}"
done
[ -f "${WORK}/tree_chapter-file/crates/frob-conformance/registry/known_answers/suite.toml" ] \
  || fail "chapter-file plant did not create suite.toml"
pass "all 3 scratch plants apply cleanly with pilot receipts present"

cat > "${WORK}/sample_out.txt" <<'TXT'
running 1 test
test suite_ka_check ... SUITE_KA_ROW	KA-767	GATE-WS-01	M0	G5	obligation: control	1
SUITE_KA_ROW	KA-779	INT-TOOLCHAIN-01	M0	G0	conditional (BD-031: escape-hatch)	1
SUITE_KA_SUMMARY rows=14 ka770_tol=rel:1e-12 ka779_cond=BD-031:escape-hatch
ok
TXT

parsed="$(_parse_suite_ka_output "${WORK}/sample_out.txt")"
printf '%s\n' "${parsed}" | grep -F "SUMMARY 14 rel:1e-12 BD-031:escape-hatch" >/dev/null \
  || fail "summary parse failed: ${parsed}"
printf '%s\n' "${parsed}" | grep -F $'ROW\tKA-767\tGATE-WS-01\tM0\tG5\tobligation: control\t1' >/dev/null \
  || fail "inline-prefix row parse failed: ${parsed}"
pass "_parse_suite_ka_output parses inline libtest prefix and summary cleanly"

python3 -B - "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys, tomllib
ka = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["ka"]
suite = [r for r in ka if r.get("id", "").startswith("KA-") and 767 <= int(r["id"][3:]) <= 780]
assert len(suite) == 14, f"expected 14 suite rows, got {len(suite)}"
assert all(r["tolerance"]["kind"] != "to-set" for r in suite), "no suite row may be to-set"
r770 = next(r for r in suite if r["id"] == "KA-770")
assert r770["tolerance"] == {"kind": "rel", "value": "1e-12"}, r770["tolerance"]
PY
pass "live known_answers.toml has 14 suite rows, 0 to-set, KA-770 rel 1e-12"

printf 'ALL 7 CHECKS PASSED\n'
