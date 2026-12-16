#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/ka_adopted_registry.sh (N38-KA).
# Verifies syntax, dry-run exit 77, header metadata, literal e2e_plant arms,
# scratch plant mutations, summary/row parsers, and live KA-836..KA-849 rows.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/ka_adopted_registry.sh"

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
  *"bead=N38-KA"*"milestone=M0"*"gates=GATE-GAUNT-02"*"plants=bad-plant-id,drop-printed-837,second-fixture-838"*)
    pass "header metadata matches N38-KA contract"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in bad-plant-id drop-printed-837 second-fixture-838; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "all three declared plants match literal e2e_plant contract"

if grep -E 'e2e_cmd.*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "e2e_cmd must never invoke record_gate"
fi
pass "no e2e_cmd invokes record_gate"

# shellcheck source=scripts/e2e/ka_adopted_registry.sh
source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/ka-adopted-test.XXXXXX")"
for p in bad-plant-id drop-printed-837 second-fixture-838; do
  tree="${WORK}/tree_${p}"
  _make_adopted_scratch_tree "${REPO_ROOT}" "${tree}"
  _apply_adopted_plant "${tree}" "${p}"
done
grep -F 'N38b-40:cx-999' "${WORK}/tree_bad-plant-id/crates/frob-conformance/registry/known_answers.toml" >/dev/null \
  || fail "bad-plant-id did not mutate KA-836"
if grep -F '9.17, 19.01 and 11.71 cm' "${WORK}/tree_drop-printed-837/crates/frob-conformance/registry/known_answers.toml" >/dev/null 2>&1; then
  fail "drop-printed-837 did not clear KA-837 printed field"
fi
grep -F 'fixture = "contact-strata-planted"' "${WORK}/tree_second-fixture-838/crates/frob-conformance/registry/known_answers.toml" >/dev/null \
  || fail "second-fixture-838 did not mutate KA-838 fixture"
pass "all three scratch plants apply cleanly"

cat > "${WORK}/sample.txt" <<'TXT'
ADOPTED_ROW id=KA-836 owner=GATE-FID-09 due=M1 eligibility=eligible plant=N38b-40:cx-385 computed=t_lim=33.49s truth=t_lim=33.49s tol=abs_0.1s ctrl=ref25=34.08s dist=+0.59s printed=-
ADOPTED_ROW id=KA-837 owner=GATE-FID-09 due=M4 eligibility=flagged: unreconciled plant=N38b-43:cx-386 computed=0.035234m truth=0.035234m tol=abs_1e-5m ctrl=0.091646m dist=+0.056412m printed=9.17, 19.01 and 11.71 cm
ADOPTED_ROW id=KA-839 owner=GATE-FID-09 due=M8 eligibility=obligation: control plant=N38b-45:cx-388 computed=40/40 truth=40/40 tol=exact ctrl=im_tol=2real dist=false_real=2 printed=-
ADOPTED_SUMMARY rows=14 reproduced=14 eligible=11 obligation_control=2 flagged_unreconciled=1 controls_separated=14
TXT

parsed="$(_parse_adopted_summary "${WORK}/sample.txt")"
[ "${parsed}" = "OK 14 14 11 2 1 14" ] || fail "summary parser mismatch: ${parsed}"
row_count="$(_extract_adopted_rows "${WORK}/sample.txt" | wc -l | tr -d ' ')"
[ "${row_count}" = "3" ] || fail "row extractor expected 3 rows, got ${row_count}"
pass "summary and row parsers parse output cleanly"

# Verify live known_answers.toml contains all 14 KA-836..KA-849 rows and their derivation files exist.
python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
ka = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text())["ka"]
by_id = {r["id"]: r for r in ka if r.get("id")}
for n in range(836, 850):
    kid = f"KA-{n}"
    assert kid in by_id, f"missing {kid}"
    dpath = root / by_id[kid]["derivation"]
    assert dpath.is_file(), f"missing derivation {dpath}"
assert by_id["KA-837"]["printed"] == "9.17, 19.01 and 11.71 cm"
assert by_id["KA-838"]["fixture"] == "contact-strata"
PY
pass "live known_answers.toml holds KA-836..KA-849 and all 14 derivation files"

printf 'ALL 8 CHECKS PASSED\n'
