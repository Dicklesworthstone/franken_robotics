#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/registry_n38_cx.sh (N38-CX).
# Verifies syntax, dry-run exit 77, header metadata, literal e2e_plant arms,
# scratch plant mutations, summary/gate parsers, and live CX-385..CX-400 +
# allocations.toml + COUNTEREXAMPLES.md + KA-836..KA-849 plant alignment.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/registry_n38_cx.sh"

pass() { printf 'PASS: %s\n' "$1"; }
fail() { printf 'FAIL: %s\n' "$1" >&2; exit 1; }

bash -n "${TARGET}" || fail "syntax check failed"
pass "syntax check passes"

dry_rc=0
E2E_DRY_RUN=1 bash "${TARGET}" --dry-run >/dev/null 2>&1 || dry_rc=$?
[ "${dry_rc}" -eq 77 ] || fail "expected dry-run exit 77, got ${dry_rc}"
pass "E2E_DRY_RUN=1 --dry-run exits 77"

header="$(sed -n '2p' "${TARGET}")"
case "${header}" in
  *"bead=N38-CX"*"milestone=M0"*"labels=gauntlet,registry"*"gates=GATE-GAUNT-01,GATE-FID-09,GATE-GAUNT-11"*"plants=drop-plant,unknown-gate,digit-changed,second-control"*)
    pass "header metadata matches N38-CX contract"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in drop-plant unknown-gate digit-changed second-control; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
for g in GATE-GAUNT-01 GATE-FID-09 GATE-GAUNT-11; do
  grep -F "\"${g}\"" "${TARGET}" | grep -F "_run_gauntlet_plant" >/dev/null \
    || fail "missing negative-control plant coverage for ${g}"
done
pass "all four declared plants match literal e2e_plant contract and cover all 3 gates"

if grep -E 'e2e_cmd.*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "e2e_cmd must never invoke record_gate"
fi
pass "no e2e_cmd invokes record_gate"

# shellcheck source=scripts/e2e/registry_n38_cx.sh
FROB_E2E_LIB_ONLY=1 source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/n38-cx-test.XXXXXX")"
for p in drop-plant unknown-gate digit-changed second-control; do
  tree="${WORK}/tree_${p}"
  _make_gauntlet_scratch_tree "${REPO_ROOT}" "${tree}"
  _apply_gauntlet_plant "${tree}" "${p}"
done
grep -F 'plant = []' "${WORK}/tree_drop-plant/crates/frob-conformance/registry/counterexamples.toml" >/dev/null \
  || fail "drop-plant did not clear CX-385 plant"
grep -F 'GATE-GAUNT-99' "${WORK}/tree_unknown-gate/crates/frob-conformance/registry/counterexamples.toml" >/dev/null \
  || fail "unknown-gate did not plant GATE-GAUNT-99"
grep -F '9.17' "${WORK}/tree_digit-changed/crates/frob-conformance/registry/counterexamples.toml" >/dev/null \
  || fail "digit-changed did not mutate CX-386 9.16 -> 9.17"
grep -F 'id = "NC-9840"' "${WORK}/tree_second-control/crates/frob-conformance/registry/controls.toml" >/dev/null \
  || fail "second-control did not plant duplicate KA-840 control NC-9840"
pass "all four scratch plants apply cleanly"

cat > "${WORK}/sample.txt" <<'TXT'
GAUNTLET_CX_GATE gate=GATE-GAUNT-01 controls=2
GAUNTLET_CX_GATE gate=GATE-FID-09 controls=5
GAUNTLET_CX_GATE gate=GATE-GAUNT-11 controls=9
GAUNTLET_CX_SUMMARY entries=16 controls_seeded=16 controls_reused=14 obligations=2 gates_covered=3
TXT

parsed="$(_parse_gauntlet_summary "${WORK}/sample.txt")"
[ "${parsed}" = "OK 16 16 14 2 3" ] || fail "summary parser mismatch: ${parsed}"
gate_rows="$(_extract_gauntlet_gates "${WORK}/sample.txt" | wc -l | tr -d ' ')"
[ "${gate_rows}" = "3" ] || fail "gate extractor expected 3 rows, got ${gate_rows}"
pass "summary and gate parsers parse output cleanly"

# Verify live counterexamples.toml, allocations.toml, known_answers.toml, and COUNTEREXAMPLES.md
python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_rows = tomllib.loads(
    (root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8")
)["cx"]
by_id = {r["id"]: r for r in cx_rows}
ka_rows = tomllib.loads(
    (root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8")
)["ka"]
ka_by_id = {r["id"]: r for r in ka_rows}

expected = [
    ("CX-385", "KA-836", "N38b-40:cx-385", "mutation", "GATE-FID-09", False),
    ("CX-386", "KA-837", "N38b-43:cx-386", "mutation", "GATE-FID-09", False),
    ("CX-387", "KA-838", "N38b-40:cx-387", "mutation", "GATE-FID-09", False),
    ("CX-388", "KA-839", "N38b-45:cx-388", "mutation", "GATE-FID-09", True),
    ("CX-389", "KA-840", "N38b-40:cx-389", "planted-design", "GATE-FID-09", False),
    ("CX-390", "KA-841", "N38b-41:cx-390", "mutation", "GATE-GAUNT-11", True),
    ("CX-391", "KA-842", "N38b-40:cx-391", "planted-input", "GATE-GAUNT-11", False),
    ("CX-392", "KA-843", "N38b-41:cx-392", "planted-input", "GATE-GAUNT-11", False),
    ("CX-393", "KA-844", "N38b-45:cx-393", "mutation", "GATE-GAUNT-11", False),
    ("CX-394", "KA-845", "N38b-39:cx-394", "mutation", "GATE-GAUNT-11", False),
    ("CX-395", "KA-846", "N38b-45:cx-395", "mutation", "GATE-GAUNT-11", False),
    ("CX-396", "KA-847", "N38b-43:cx-396", "mutation", "GATE-GAUNT-11", False),
    ("CX-397", "KA-848", "N38b-44:cx-397", "mutation", "GATE-GAUNT-11", False),
    ("CX-398", "KA-849", "N38b-42:cx-398", "mutation", "GATE-GAUNT-11", False),
    ("CX-399", None, "N38b-04:cx-399", "planted-input", "GATE-GAUNT-01", False),
    ("CX-400", None, "N38b-04:cx-400", "mutation", "GATE-GAUNT-01", False),
]

for cid, ka_id, plant_id, kind, gate, is_fact in expected:
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["numeric"] is True and row["plan_case"] == "numbers", cid
    assert row["same_as"] == "" and row["case_supplied_by"] == "", cid
    assert "slug" not in row or row["slug"] == "", f"{cid} must have no slug"
    assert row["control_kind"] == kind, f"{cid} kind mismatch"
    assert gate in row["rule_ids"], f"{cid} missing gate {gate}"
    assert len(row["plant"]) == 1 and row["plant"][0]["id"] == plant_id, f"{cid} plant mismatch"
    if is_fact:
        assert row["label"].startswith("FACT") and row.get("rerun") is False, cid
    else:
        assert row["label"] == "DESIGN" and "rerun" not in row, cid
    if ka_id is not None:
        assert plant_id in ka_by_id[ka_id]["control"]["text"], f"{ka_id} missing {plant_id}"

assert "9.16" in by_id["CX-386"]["case"] and "9.17" not in by_id["CX-386"]["case"]

alloc = tomllib.loads(
    (root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8")
)["block"]
n38 = [b for b in alloc if b["owner"] == "N38-CX"]
assert len(n38) == 1 and n38[0]["first"] == 385 and n38[0]["last"] == 400 and n38[0]["count"] == 16

md = (root / "docs/registers/COUNTEREXAMPLES.md").read_text(encoding="utf-8")
for idx in range(385, 401):
    assert f"| CX-{idx} |" in md, f"COUNTEREXAMPLES.md missing CX-{idx}"
assert f"Summary: {len(cx_rows)} counterexamples." in md
PY
pass "live registries, allocations, KA-836..KA-849 plant IDs, and COUNTEREXAMPLES.md align for CX-385..CX-400"

printf 'ALL 8 CHECKS PASSED\n'
