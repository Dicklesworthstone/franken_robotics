#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/registry_n39_cx.sh (N39-CX).
# Verifies syntax, dry-run exit 77, header metadata, literal e2e_plant arms,
# scratch plant mutations, summary/gate parsers, and live CX-401..CX-427 + allocations + tf-cx.md.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/registry_n39_cx.sh"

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
  *"bead=N39-CX"*"milestone=M0"*"labels=tenfold,registry"*"plants=drop-plant,unknown-gate,expect-is-truth,stale-tag"*)
    pass "header metadata matches N39-CX contract"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in drop-plant unknown-gate expect-is-truth stale-tag; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "all four declared plants match literal e2e_plant contract"

if grep -E 'e2e_cmd.*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "e2e_cmd must never invoke record_gate"
fi
pass "no e2e_cmd invokes record_gate"

# shellcheck source=scripts/e2e/registry_n39_cx.sh
source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/n39-cx-test.XXXXXX")"
for p in drop-plant unknown-gate expect-is-truth stale-tag; do
  tree="${WORK}/tree_${p}"
  _make_tenfold_scratch_tree "${REPO_ROOT}" "${tree}"
  _apply_tenfold_plant "${tree}" "${p}"
done
grep -F 'plant = []' "${WORK}/tree_drop-plant/crates/frob-conformance/registry/counterexamples.toml" >/dev/null \
  || fail "drop-plant did not clear CX-401 plant"
grep -F 'GATE-TENFOLD-99' "${WORK}/tree_unknown-gate/crates/frob-conformance/registry/counterexamples.toml" >/dev/null \
  || fail "unknown-gate did not plant GATE-TENFOLD-99"
grep -F 'expect = "2.647"' "${WORK}/tree_expect-is-truth/crates/frob-conformance/registry/counterexamples.toml" >/dev/null \
  || fail "expect-is-truth did not plant truth 2.647"
grep -F 'id = "TF-CX-01"' "${WORK}/tree_stale-tag/crates/frob-conformance/registry/counterexamples.toml" >/dev/null \
  || fail "stale-tag did not plant TF-CX-01"
pass "all four scratch plants apply cleanly"

cat > "${WORK}/sample.txt" <<'TXT'
TENFOLD_GATE gate=GATE-TENFOLD-01 controls=1
TENFOLD_GATE gate=GATE-TENFOLD-02 controls=1
TENFOLD_GATE gate=GATE-TENFOLD-03 controls=16
TENFOLD_SUMMARY entries=27 controls_seeded=27 stale=27 gates_covered=13
TXT

parsed="$(_parse_tenfold_summary "${WORK}/sample.txt")"
[ "${parsed}" = "OK 27 27 27 13" ] || fail "summary parser mismatch: ${parsed}"
gate_rows="$(_extract_tenfold_gates "${WORK}/sample.txt" | wc -l | tr -d ' ')"
[ "${gate_rows}" = "3" ] || fail "gate extractor expected 3 rows, got ${gate_rows}"
pass "summary and gate parsers parse output cleanly"

# Verify live counterexamples.toml, allocations.toml, COUNTEREXAMPLES.md, and tf-cx.md
python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text())["cx"]
by_id = {r["id"]: r for r in cx}
for idx in range(27):
    cid = f"CX-{401 + idx}"
    slug = f"TF-CX-{idx + 1:02d}"
    assert cid in by_id, f"missing {cid}"
    assert by_id[cid]["slug"] == slug, f"{cid} slug mismatch"
alloc = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text())["block"]
n39 = [b for b in alloc if b["owner"] == "N39-CX"]
assert len(n39) == 1 and n39[0]["first"] == 401 and n39[0]["last"] == 427 and n39[0]["count"] == 27
deriv = (root / "docs/derivations/tenfold/tf-cx.md").read_text()
assert not re.findall(r"\bTF-CX-\d{2}\b", deriv), "provisional tag leaked into tf-cx.md"
for idx in range(27):
    assert f"CX-{401 + idx}" in deriv
PY
pass "live registries, allocations, and tf-cx.md hold CX-401..CX-427 with zero provisional tags in derivation"

printf 'ALL 8 CHECKS PASSED\n'
