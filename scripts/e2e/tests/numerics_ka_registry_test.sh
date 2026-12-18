#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/numerics_ka_registry.sh (N35-KA).
# Verifies syntax, dry-run exit 77, header metadata (including empty gates=),
# literal e2e_plant arms, all 3 scratch plants, parser handling of libtest inline
# prefix, behavioral catch verifier (_plant_output_proves_catch), and live 21 rows.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/numerics_ka_registry.sh"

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
  *"bead=N35-KA"*"milestone=M1"*"labels=spark,registry"*"gates= "*"plants=ka786-pad-zero,ka791-drop-control,ka789-n-300"*)
    pass "header metadata matches N35-KA contract (including empty gates=)"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in ka786-pad-zero ka791-drop-control ka789-n-300; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "all 3 declared plants match literal e2e_plant contract"

# Verify scratch tree staging, all 3 scratch plants, parser helper, and catch verifier.
# shellcheck source=scripts/e2e/numerics_ka_registry.sh
source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/numerics-ka-test.XXXXXX")"

for p in ka786-pad-zero ka791-drop-control ka789-n-300; do
  tree="${WORK}/tree_${p}"
  _make_numerics_scratch_tree "${REPO_ROOT}" "${tree}"
  _apply_numerics_plant_python "${tree}" "${p}"
done
pass "all 3 scratch plants stage and mutate isolated copies cleanly"

cat > "${WORK}/sample_out.txt" <<'TXT'
running 1 test
test numerics_ka_check ... NUMERICS_KA_ROW	KA-785	GATE-SPARK-15	M2	G5	obligation: control	1	not due
NUMERICS_KA_ROW	KA-800	-	M2	G5	obligation: control	1	bound
NUMERICS_KA_SUMMARY rows=21 stated=12 open_controls=9 bound=2 not_due=19 unbound=0
ok
TXT

parsed="$(_parse_numerics_ka_output "${WORK}/sample_out.txt")"
printf '%s\n' "${parsed}" | grep -F "SUMMARY 21 12 9 2 19 0" >/dev/null \
  || fail "summary parse failed: ${parsed}"
printf '%s\n' "${parsed}" | grep -F $'ROW\tKA-785\tGATE-SPARK-15\tM2\tG5\tobligation: control\t1\tnot due' >/dev/null \
  || fail "inline-prefix row parse failed: ${parsed}"
printf '%s\n' "${parsed}" | grep -F $'ROW\tKA-800\t-\tM2\tG5\tobligation: control\t1\tbound' >/dev/null \
  || fail "KA-800 row parse failed: ${parsed}"
pass "_parse_numerics_ka_output parses inline libtest prefix and summary cleanly"

cat > "${WORK}/good_catch.log" <<'TXT'
test numerics_ka_check ... FAILED
thread 'numerics_ka_check' panicked at 'numerics_ka_check literal mismatch: KA-786: truth.value.sum_bits mismatch: actual=Str("0x00000000") expected=Str("0x80000000")'
TXT
_plant_output_proves_catch "101" "${WORK}/good_catch.log" "numerics_ka_check" "KA-786" "0x80000000" \
  || fail "_plant_output_proves_catch rejected valid catch log"

cat > "${WORK}/compile_err.log" <<'TXT'
error[E0425]: cannot find value `KA-786` (`0x80000000`)
TXT
if _plant_output_proves_catch "101" "${WORK}/compile_err.log" "numerics_ka_check" "KA-786" "0x80000000"; then
  fail "_plant_output_proves_catch accepted compile error without libtest FAILED line"
fi
if _plant_output_proves_catch "0" "${WORK}/good_catch.log" "numerics_ka_check" "KA-786" "0x80000000"; then
  fail "_plant_output_proves_catch accepted exit 0"
fi
pass "_plant_output_proves_catch requires exit 101, libtest FAILED line, and diagnostic tokens"

python3 -B - "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys, tomllib
ka = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["ka"]
nums = [r for r in ka if r.get("id", "").startswith("KA-") and 785 <= int(r["id"][3:]) <= 805]
assert len(nums) == 21, f"expected 21 numerics rows, got {len(nums)}"
assert all(r["tolerance"]["kind"] != "to-set" for r in nums), "no numerics row may be to-set"
r786 = next(r for r in nums if r["id"] == "KA-786")
assert r786["truth"]["value"]["sum_bits"] == "0x80000000"
r789 = next(r for r in nums if r["id"] == "KA-789")
assert r789["truth"]["value"]["min_admissible_n"] == 299
r791 = next(r for r in nums if r["id"] == "KA-791")
assert "GATE-SPARK-05" in r791["control"]["text"] and not r791["control"]["text"].lower().startswith("none stated")
for eid in ("KA-800", "KA-803", "KA-805"):
    r = next(x for x in nums if x["id"] == eid)
    assert r["owner"] == "", f"{eid} must have empty owner"
PY
pass "live known_answers.toml has 21 numerics rows, 0 to-set, and exact KA-786/789/791/empty-owner invariants"

printf 'ALL 8 CHECKS PASSED\n'
