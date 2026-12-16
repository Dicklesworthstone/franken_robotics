#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/register_known_answers.sh and the N40-KA registry rows
# (KA-850..KA-881, allocations.toml, known_answers.toml, coverage_plan_time.toml,
# docs/derivations/gate-register.md).
#
# Runs locally without invoking cargo. Bash 3.2 compatible; never deletes files.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/register_known_answers.sh"

PASS=0
FAIL=0

ok() {
  PASS=$((PASS + 1))
  printf '  PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf '  FAIL: %s\n' "$1" >&2
}

check() {
  local label="$1"
  shift
  if "$@"; then
    ok "${label}"
  else
    fail "${label}"
  fi
}

check "script exists and is executable" test -x "${E2E_SCRIPT}"
check "bash -n syntax check" bash -n "${E2E_SCRIPT}"
if command -v shellcheck >/dev/null 2>&1; then
  check "shellcheck -x clean" shellcheck -x "${E2E_SCRIPT}"
else
  ok "shellcheck not installed (skipped)"
fi

_hdr="$(sed -n '2p' "${E2E_SCRIPT}")"
check "header names bead=N40-KA" grep -Fq "bead=N40-KA" <<< "${_hdr}"
check "header names GATE-GAUNT-02 and GATE-GAUNT-10" grep -Fq "gates=GATE-GAUNT-02,GATE-GAUNT-10" <<< "${_hdr}"
check "header declares three plants" grep -Fq "plants=off-by-one-278,unbound-m0-row,provisional-tag-leak" <<< "${_hdr}"

for _p in off-by-one-278 unbound-m0-row provisional-tag-leak; do
  check "literal e2e_plant arm for ${_p}" grep -Fq "if e2e_plant \"${_p}\"; then" "${E2E_SCRIPT}"
  check "targeted --name plant_${_p} in script" grep -Fq -- "--name \"plant_${_p}\"" "${E2E_SCRIPT}"
done

check "inline e2e_expect_caught for off-by-one-278" grep -Fq 'e2e_expect_caught "off-by-one-278"' "${E2E_SCRIPT}"
check "no absolute /cargo path in script" bash -c "! grep -Eq '/cargo([[:space:]]|$)' '${E2E_SCRIPT}'"

# Verify --dry-run exits 77 and prints all 4 steps
_dry_rc=0
_dry_out="$(bash "${E2E_SCRIPT}" --milestone M1 --dry-run 2>&1)" || _dry_rc=$?
check "--dry-run exits 77" test "${_dry_rc}" -eq 77
case "${_dry_out}" in
  *"milestone=M1"*) ok "--dry-run honors --milestone M1" ;;
  *) fail "--dry-run missing milestone=M1" ;;
esac
for _tok in "step 1: unit_tests" "step 2: g0_binding_check" "step 3: off_by_one_plant" "step 4: evidence_block"; do
  case "${_dry_out}" in
    *"${_tok}"*) ok "--dry-run lists ${_tok}" ;;
    *) fail "--dry-run missing ${_tok}" ;;
  esac
done

# Verify live N40-KA registry files (allocations, known_answers, coverage_plan_time, derivation)
if python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, re, sys, tomllib
from collections import Counter

root = pathlib.Path(sys.argv[1])
alloc = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text())
ka = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text())["ka"]
cov = tomllib.loads((root / "crates/frob-conformance/registry/coverage_plan_time.toml").read_text())
ctrls = {c["id"] for c in tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text())["control"]}
deriv = (root / "docs/derivations/gate-register.md").read_text()

n40_blks = [b for b in alloc["block"] if b["registry"] == "ka" and b["owner"] == "N40-KA"]
assert len(n40_blks) == 1
blk = n40_blks[0]
assert (blk["first"], blk["last"], blk["count"], blk["status"]) == (850, 881, 32, "filled")
exp_tags = [f"R-{i:02d}" for i in range(1, 33)]
assert blk["tags"] == exp_tags

rows = [r for r in ka if r["id"] in {f"KA-{n}" for n in range(850, 882)}]
assert len(rows) == 32
assert [r["id"] for r in rows] == [f"KA-{n}" for n in range(850, 882)]
assert [r["slug"] for r in rows] == exp_tags
assert Counter(r["due"] for r in rows) == {"M0": 23, "M1": 6, "M2": 2, "M4": 1}
assert Counter("DESIGN" if r["label"] == "DESIGN" else "FACT" for r in rows) == {"DESIGN": 9, "FACT": 23}
for r in rows:
    assert r["owner"] == "GATE-GAUNT-10"
    assert r["fixture"] == "gate-register"
    assert r["tier"] == "G0"
    assert r["sites"] == ["host"]
    assert r["tolerance"] == {"kind": "exact"}
    assert r["derivation"] == "docs/derivations/gate-register.md"
    assert r["control"]["nc"] and all(nc in ctrls for nc in r["control"]["nc"])

# Dated [[change]] in coverage_plan_time.toml covers KA-850..KA-881
added = set()
for ch in cov.get("change", []):
    if ch["bead"] == "N40-KA" and ch["kind"] == "row-appended" and ch["column"] == "ka_rows":
        added.update(ch["rows"])
assert added == {f"KA-{n}" for n in range(850, 882)}

# Rule 5: zero provisional tags outside slug/allocations.toml
tag_re = re.compile(r"(?<![A-Za-z0-9_-])R-(?:0[1-9]|[12][0-9]|3[0-2])(?![A-Za-z0-9_-])")
assert not tag_re.search(deriv), "provisional tag leak in docs/derivations/gate-register.md"
for r in rows:
    for k in ("id", "section", "owner", "fixture", "case", "derivation", "label", "due"):
        assert not tag_re.search(str(r[k])), f"leak in {r['id']}.{k}"
    assert not tag_re.search(str(r["truth"]["value"])), f"leak in {r['id']}.truth"
    assert not tag_re.search(str(r["control"]["text"])), f"leak in {r['id']}.control.text"
PY
then
  ok "live N40-KA registries, derivation, controls, and Rule 5 tags verified"
else
  fail "live N40-KA registry verification failed"
fi

# Verify _plant_output_proves_catch refuses exit 127, compile errors, unrelated/wrong panics, and exit 0
# shellcheck source=scripts/e2e/register_known_answers.sh
source "${E2E_SCRIPT}"
_SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/frob_n40_ka_selftest.XXXXXX")"
: > "${_SCRATCH}/empty.out"
printf 'error[E0432]: unresolved import\n' > "${_SCRATCH}/compile.out"
printf 'test sum_279 ... FAILED\nthread panicked at unexpected IO error\n' > "${_SCRATCH}/unrelated.out"
printf 'test sum_279 ... FAILED\nProvisionalTagPastDue\n' > "${_SCRATCH}/wrong.out"
printf 'test sum_279 ... FAILED\nKA-854 stated convergence sum 278 disagrees with 279\n' > "${_SCRATCH}/auth.out"

_proof_ok=1
if _plant_output_proves_catch 127 "sum_279" "278" "${_SCRATCH}/empty.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "sum_279" "278" "${_SCRATCH}/compile.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "sum_279" "278" "${_SCRATCH}/unrelated.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "sum_279" "278" "${_SCRATCH}/wrong.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 0 "sum_279" "278" "${_SCRATCH}/auth.out"; then _proof_ok=0; fi
if ! _plant_output_proves_catch 101 "sum_279" "278" "${_SCRATCH}/auth.out"; then _proof_ok=0; fi
if [ "${_proof_ok}" -eq 1 ]; then
  ok "_plant_output_proves_catch refuses exit 127, compile errors, unrelated/wrong panics, and exit 0"
else
  fail "_plant_output_proves_catch accepted a bogus failure or rejected an authentic catch"
fi

printf 'register_known_answers_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
