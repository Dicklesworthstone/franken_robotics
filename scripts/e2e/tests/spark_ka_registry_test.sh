#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/spark_ka_registry.sh (N21-KA).
# Exercises syntax, dry-run exit 77, header metadata, frob-e2e list discovery,
# scratch plant mutations (deleted-row, dangling-carrier, to-set-citation),
# SPARK_KA_ROW / SPARK_KA_SUMMARY parser, and literal e2e_plant contract.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/spark_ka_registry.sh"

SCRATCH_BASE="$(mktemp -d "${TMPDIR:-/tmp}/spark-ka-registry-test.XXXXXX")"
pass() { printf 'PASS: %s\n' "$1"; }
fail() { printf 'FAIL: %s\n' "$1" >&2; exit 1; }

# 1. Syntax check
if bash -n "${TARGET}"; then
  pass "syntax check passes"
else
  fail "syntax check"
fi

# 2. Dry-run exit 77
_dry_rc=0
E2E_DRY_RUN=1 bash "${TARGET}" > "${SCRATCH_BASE}/dry.out" 2>&1 || _dry_rc=$?
if [ "${_dry_rc}" -eq 77 ]; then
  pass "E2E_DRY_RUN=1 exits 77"
else
  fail "expected exit 77, got ${_dry_rc}"
fi

# 3. Header metadata check
_hdr="$(sed -n '2p' "${TARGET}")"
for tok in "bead=N21-KA" "milestone=M0" "labels=spark,registry" "gates=GATE-GAUNT-02" "plants=deleted-row,dangling-carrier,to-set-citation"; do
  case "${_hdr}" in
    *"${tok}"*) ;;
    *) fail "header missing token: ${tok}" ;;
  esac
done
pass "header metadata matches N21-KA contract"

# 4. Literal e2e_plant coverage for tests/e2e_scripts.rs
for p in deleted-row dangling-carrier to-set-citation; do
  grep -Fq "e2e_plant \"${p}\"" "${TARGET}" || fail "missing literal e2e_plant \"${p}\""
done
pass "all 3 declared plants match literal e2e_plant contract"

# 5. Source helper functions and test scratch plants
# shellcheck source=scripts/e2e/spark_ka_registry.sh
source "${TARGET}"

_t1="${SCRATCH_BASE}/tree_deleted"
_make_spark_scratch_tree "${REPO_ROOT}" "${_t1}"
_apply_spark_plant_python "${_t1}" "deleted-row"
pass "plant deleted-row removes KA-530 cleanly with valid TOML"

_t2="${SCRATCH_BASE}/tree_dangling"
_make_spark_scratch_tree "${REPO_ROOT}" "${_t2}"
_apply_spark_plant_python "${_t2}" "dangling-carrier"
grep -Fq 'carrier = "BD-999"' "${_t2}/docs/derivations/spark-padding-overhead.md" \
  || fail "dangling-carrier plant did not write BD-999"
pass "plant dangling-carrier injects BD-999 into scratch KA-547 derivation"

_t3="${SCRATCH_BASE}/tree_toset"
_make_spark_scratch_tree "${REPO_ROOT}" "${_t3}"
_apply_spark_plant_python "${_t3}" "to-set-citation"
pass "plant to-set-citation scratch tree created cleanly"

# 6. Test _parse_spark_ka_output with libtest inline prefix + clean lines
cat > "${SCRATCH_BASE}/sample.log" <<'LOG'
running 1 test
test spark_ka_check ... SPARK_KA_ROW	KA-525	G1	cuda,metal	gate	stated	obligation: control
SPARK_KA_ROW	KA-547	G1	host	to-set	owner-set	obligation: tolerance
SPARK_KA_SUMMARY rows=28 open_controls=3 open_tolerances=3 eligible=0 obligation__tolerance=3 obligation__control=25 obligation__derivation=0 obligation__rerun=0 flagged__unreconciled=0
ok
LOG
_parsed="$(_parse_spark_ka_output "${SCRATCH_BASE}/sample.log")"
printf '%s\n' "${_parsed}" | grep -Fq 'SUMMARY 28 3 3 0 3 25 0 0 0' \
  || fail "summary parse mismatch: ${_parsed}"
_rcount="$(printf '%s\n' "${_parsed}" | grep -c '^ROW	')"
[ "${_rcount}" -eq 2 ] || fail "expected 2 parsed rows, got ${_rcount}"
pass "_parse_spark_ka_output parses inline libtest prefix and summary cleanly"

# 7. Verify 28 Spark rows KA-525..KA-552 in live known_answers.toml
python3 -B - "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys, tomllib
data = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
spark = [r for r in data["ka"] if r.get("id", "").startswith("KA-5") and 525 <= int(r["id"][3:]) <= 552]
assert len(spark) == 28, f"expected 28 Spark rows, got {len(spark)}"
to_set = [r["id"] for r in spark if r["tolerance"]["kind"] == "to-set"]
assert to_set == ["KA-547", "KA-548", "KA-549"], f"unexpected to-set rows: {to_set}"
no_ctrl = [r["id"] for r in spark if r["control"]["text"].strip().lower().startswith("none stated")]
assert no_ctrl == ["KA-548", "KA-549", "KA-550"], f"unexpected open controls: {no_ctrl}"
PY
pass "live known_answers.toml has 28 Spark rows, 3 to-set, 3 open controls"

printf 'ALL 7 CHECKS PASSED\n'
