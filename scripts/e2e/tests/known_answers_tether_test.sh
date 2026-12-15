#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/known_answers_tether.sh (N32-KA).
# Verifies syntax, dry-run exit 77, header metadata (including empty gates=),
# literal e2e_plant arms, all 4 scratch plants with pilot receipts copied,
# output parser handling of libtest inline prefix, and live 12-row integrity.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/known_answers_tether.sh"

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
  *"bead=N32-KA"*"milestone=M0"*"labels=tether,registry"*"gates= "*"plants=wrong-derivation-digit,wrong-mg1-cell,unclaimed-passing-row,renamed-ka-test"*)
    pass "header metadata matches N32-KA contract"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in wrong-derivation-digit wrong-mg1-cell unclaimed-passing-row renamed-ka-test; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "all 4 declared plants match literal e2e_plant contract"

# shellcheck source=scripts/e2e/known_answers_tether.sh
source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/tether-ka-test.XXXXXX")"

for p in wrong-derivation-digit wrong-mg1-cell unclaimed-passing-row renamed-ka-test; do
  tree="${WORK}/tree_${p}"
  _make_tether_ka_scratch_tree "${REPO_ROOT}" "${tree}"
  _apply_tether_ka_plant_python "${tree}" "${p}"
done
grep -F '"0.0193"' "${WORK}/tree_wrong-derivation-digit/docs/derivations/tether-binomial-200.md" >/dev/null \
  || fail "wrong-derivation-digit plant did not mutate tether-binomial-200.md"
grep -F '612' "${WORK}/tree_wrong-mg1-cell/crates/frob-conformance/registry/known_answers.toml" >/dev/null \
  || fail "wrong-mg1-cell plant did not mutate KA-758"
[ -d "${WORK}/tree_wrong-mg1-cell/receipts/pilots" ] \
  || fail "scratch tree missing receipts/pilots"
pass "all 4 scratch plants apply cleanly with pilot receipts present"

cat > "${WORK}/sample_out.txt" <<'TXT'
running 1 test
test tether_ka_check ... TETHER_KA_ROW	KA-755	exact	obligation	b3:aaa	docs/derivations/tether-exit-codes.md	KA-755 ok
TETHER_KA_ROW	KA-762	printed-digits(4)	obligation	b3:bbb	docs/derivations/tether-binomial-200.md	KA-762 ok
TETHER_KA_SUMMARY rows=12 due=5 claimed=8 passing=0 controls_resolved=0/0 reg_blake3=b3:ccc
ok
TXT

parsed="$(_parse_tether_ka_output "${WORK}/sample_out.txt")"
printf '%s\n' "${parsed}" | grep -F "SUMMARY 12 5 8 0 0/0 b3:ccc" >/dev/null \
  || fail "summary parse failed: ${parsed}"
printf '%s\n' "${parsed}" | grep -F $'ROW\tKA-755\texact\tobligation\tb3:aaa' >/dev/null \
  || fail "inline-prefix row parse failed: ${parsed}"
pass "_parse_tether_ka_output parses libtest inline prefix and summary cleanly"

python3 -B - "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys, tomllib
ka = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["ka"]
tether = [r for r in ka if r.get("id", "").startswith("KA-") and 755 <= int(r["id"][3:]) <= 766]
assert len(tether) == 12, f"expected 12 Tether rows, got {len(tether)}"
assert all(r["tolerance"]["kind"] != "to-set" for r in tether), "no Tether row may be to-set"
r758 = next(r for r in tether if r["id"] == "KA-758")
assert r758["tolerance"] == {"kind": "rel", "value": "0.05"}, r758["tolerance"]
r762 = next(r for r in tether if r["id"] == "KA-762")
assert r762["tolerance"] == {"kind": "printed-digits", "digits": 4}, r762["tolerance"]
PY
pass "live known_answers.toml has 12 Tether rows, 0 to-set, KA-758 rel 0.05, KA-762 printed-digits 4"

printf 'ALL 7 CHECKS PASSED\n'
