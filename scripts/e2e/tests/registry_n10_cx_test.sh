#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/registry_n10_cx.sh (N10-CX, GATE-GAUNT-01).
# Runs on macOS (Bash 3.2) and Linux without compiling Rust.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/registry_n10_cx.sh"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf '  PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf '  FAIL: %s\n' "$1" >&2
}

if [ -x "${TARGET}" ]; then
  pass "script exists and is executable"
else
  fail "script missing or not executable: ${TARGET}"
fi

if bash -n "${TARGET}"; then
  pass "bash -n syntax check"
else
  fail "bash -n failed"
fi

if command -v shellcheck >/dev/null 2>&1; then
  if shellcheck -x "${TARGET}"; then
    pass "shellcheck -x clean"
  else
    fail "shellcheck -x failed"
  fi
fi

HEADER="$(sed -n '2p' "${TARGET}")"
for tok in \
  "bead=N10-CX" \
  "milestone=M1" \
  "gates=GATE-GAUNT-01" \
  "seed=0" \
  "plants=delete-entry,duplicate-entry,bad-kind,remove-cx072-gate,misspell-gate"
do
  if printf '%s\n' "${HEADER}" | grep -Fq "${tok}"; then
    pass "header contains ${tok}"
  else
    fail "header missing ${tok}: ${HEADER}"
  fi
done

for plant in delete-entry duplicate-entry bad-kind remove-cx072-gate misspell-gate; do
  if grep -Fq "e2e_plant \"${plant}\"" "${TARGET}"; then
    pass "literal e2e_plant arm for ${plant}"
  else
    fail "missing literal e2e_plant arm for ${plant}"
  fi
done

if grep -Fq 'e2e_expect_caught' "${TARGET}"; then
  fail "script must not use generic e2e_expect_caught"
else
  pass "uses targeted _assert_plant_catch (never generic e2e_expect_caught)"
fi

if grep -Eq '/[a-zA-Z0-9._/-]+/cargo([[:space:]]|$)' "${TARGET}"; then
  fail "absolute /cargo path forbidden by AGENTS.md Rule 1"
else
  pass "no absolute /cargo path in script"
fi

if grep -v '^[[:space:]]*#' "${TARGET}" | grep -Fq 'record_gate'; then
  fail "E2E script must never invoke record_gate"
else
  pass "never invokes record_gate"
fi

DRY_OUT="$(mktemp "${TMPDIR:-/tmp}/n10_cx_dry.XXXXXX")"
DRY_RC=0
/bin/bash "${TARGET}" --dry-run >"${DRY_OUT}" 2>&1 || DRY_RC=$?
if [ "${DRY_RC}" = "77" ]; then
  pass "--dry-run exits 77"
else
  fail "--dry-run expected exit 77, got ${DRY_RC}"
fi

for cmd_tok in \
  "g0_laws -- cx_" \
  "--test cx_constructions" \
  "--test seed_controls -- --ignored --exact seed" \
  "--test seed_join"
do
  if grep -Fq -- "${cmd_tok}" "${DRY_OUT}"; then
    pass "--dry-run emits ${cmd_tok}"
  else
    fail "--dry-run missing ${cmd_tok}"
  fi
done

if [ "$(grep -Fc -- '--test seed_controls -- --ignored --exact seed' "${DRY_OUT}")" = "2" ]; then
  pass "--dry-run runs seed_controls twice (idempotency check)"
else
  fail "--dry-run did not run seed_controls twice"
fi

for step in g0_laws unit_tests seed_pass_1 seed_pass_2 seed_join printout_and_obligations planted_negatives evidence_block; do
  if grep -Fq "e2e_step \"${step}\"" "${TARGET}"; then
    pass "defines step ${step}"
  else
    fail "missing e2e_step ${step}"
  fi
done

# Live N10-CX registry, printout, planting-bead, gate, and plant-mutator invariants
if python3 -B - "${REPO_ROOT}" <<'PY'
import json, pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_doc = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))
gates_doc = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))
idmap = json.loads((root / "planning/fable/beads/integration/load_state/main/idmap.json").read_text(encoding="utf-8"))

valid_gates = {g["id"] for g in gates_doc["gate"]}
all_rows = cx_doc["cx"]
nums = [int(r["id"].split("-")[1]) for r in all_rows]
assert nums == sorted(nums) and len(nums) == len(set(nums)), "CX ids not strictly ascending/unique"

ch10 = [r for r in all_rows if 19 <= int(r["id"].split("-")[1]) <= 97]
assert len(ch10) == 79, f"expected 79 ch10 entries, got {len(ch10)}"
assert [r["id"] for r in ch10] == [f"CX-{n:03d}" for n in range(19, 98)]

# Verify no outside entry has Chapter 10 defined_in
for r in all_rows:
    n = int(r["id"].split("-")[1])
    if not (19 <= n <= 97):
        di = r["defined_in"].strip()
        assert not (di.startswith("§10") or re.match(r"^C-(?:0[1-9]|[1-3][0-9]|40)\b", di)), (
            f"outside entry {r['id']} has chapter 10 defined_in={di!r}"
        )

expected_counts = {
    "C-01": 1, "C-02": 1, "C-03": 2, "C-04": 2, "C-05": 1, "C-06": 1, "C-07": 3,
    "C-08": 1, "C-09": 3, "C-10": 2, "C-12": 2, "C-13": 1, "C-14": 1, "C-15": 1,
    "C-16": 3, "C-17": 4, "C-18": 3, "C-19": 4, "C-20": 1, "C-21": 2, "C-22": 2,
    "C-23": 1, "C-24": 1, "C-25": 1, "C-26": 2, "C-27": 2, "C-28": 2, "C-29": 3,
    "C-30": 2, "C-31": 3, "C-32": 4, "C-33": 1, "C-34": 2, "C-35": 2, "C-36": 3,
    "C-37": 1, "C-38": 2, "C-39": 2, "C-40": 4,
}
counts = {}
fact_ids = {"CX-029", "CX-040", "CX-060", "CX-079", "CX-093"}
for r in ch10:
    m = re.match(r"^(C-\d{2})\b", r["defined_in"])
    assert m, f"{r['id']} missing leading C-nn"
    counts[m.group(1)] = counts.get(m.group(1), 0) + 1
    assert r["numeric"] is True and r["plan_case"] == "numbers"
    assert r["control_kind"] in {"mutation", "planted-input", "planted-design", "planted-world", "a-a"}
    plant = r["plant"]
    pid = plant if isinstance(plant, str) else plant[0]["id"]
    bead = pid.split(":", 1)[0]
    assert bead in idmap, f"{r['id']}: planting bead {bead} missing from idmap.json"
    for rid in r["rule_ids"]:
        if rid.startswith("GATE-") or rid.startswith("KILL-") or rid.startswith("INT-"):
            assert rid in valid_gates, f"{r['id']}: unknown gate {rid}"
    if r["id"] in fact_ids:
        assert r["label"].startswith("FACT") and r.get("rerun") is False
    else:
        assert r["label"] == "DESIGN" and "rerun" not in r
    if r["id"] == "CX-034":
        assert r["case_supplied_by"] == "§22.9.2 transverse-instability fixture (CX-237)"
    else:
        assert r["case_supplied_by"] == ""
    if r["id"] == "CX-044":
        assert r["same_as"] == "CX-010"
    else:
        assert r["same_as"] == ""

assert counts == expected_counts

# Check printouts exist and carry all 79 rows + 253 summary
constr_md = (root / "docs/gauntlet/cx_constructions.md").read_text(encoding="utf-8")
for n in range(19, 98):
    assert f"| CX-{n:03d} |" in constr_md, f"cx_constructions.md missing CX-{n:03d}"
cat_md = (root / "docs/registers/COUNTEREXAMPLES.md").read_text(encoding="utf-8")
assert f"Summary: {len(all_rows)} counterexamples." in cat_md
for n in range(19, 98):
    assert f"| CX-{n:03d} |" in cat_md, f"COUNTEREXAMPLES.md missing CX-{n:03d}"
PY
then
  pass "live N10-CX 79 rows, construction counts, beads, gates, FACT obligations, and printouts verified"
else
  fail "live N10-CX invariant check failed"
fi

# Behavioral test of _plant_output_proves_catch, _apply_n10_plant, and _assert_plant_catch
if /bin/bash -c '
  set -euo pipefail
  # shellcheck source=scripts/e2e/registry_n10_cx.sh
  source "'"${TARGET}"'"
  TMPD="$(mktemp -d "${TMPDIR:-/tmp}/n10_cx_beh.XXXXXX")"
  E2E_WORK_DIR="${TMPD}"

  # 1. Verify _apply_n10_plant mutates scratch copies cleanly for all 5 plants
  for p in delete-entry duplicate-entry bad-kind remove-cx072-gate misspell-gate; do
    mkdir -p "${TMPD}/${p}/crates/frob-conformance/registry"
    cp "'"${REPO_ROOT}"'/crates/frob-conformance/registry/counterexamples.toml" \
       "${TMPD}/${p}/crates/frob-conformance/registry/counterexamples.toml"
    _apply_n10_plant "${p}" "${TMPD}/${p}"
  done
  ! grep -Fq "id = \"CX-042\"" "${TMPD}/delete-entry/crates/frob-conformance/registry/counterexamples.toml"
  [ "$(grep -c "id = \"CX-042\"" "${TMPD}/duplicate-entry/crates/frob-conformance/registry/counterexamples.toml")" = "2" ]
  grep -Fq "control_kind = \"mutaton\"" "${TMPD}/bad-kind/crates/frob-conformance/registry/counterexamples.toml"
  ! grep -Fq "GATE-CORTEX-10" "${TMPD}/remove-cx072-gate/crates/frob-conformance/registry/counterexamples.toml"
  grep -Fq "GATE-AUGUR-016" "${TMPD}/misspell-gate/crates/frob-conformance/registry/counterexamples.toml"

  # 2. Verify _plant_output_proves_catch rejects exit 0, exit 127, compile error 101, and wrong test name
  printf "test cx_chapter10_count ... ok\n" > "${TMPD}/ok.log"
  ! _plant_output_proves_catch 0 "${TMPD}/ok.log" "cx_chapter10_count" "78" "79"

  printf "error[E0433]: failed to resolve\n" > "${TMPD}/compile.log"
  ! _plant_output_proves_catch 101 "${TMPD}/compile.log" "cx_chapter10_count" "78" "79"

  printf "cargo: command not found\n" > "${TMPD}/notfound.log"
  ! _plant_output_proves_catch 127 "${TMPD}/notfound.log" "cx_chapter10_count" "78" "79"

  printf "test cx_other_test ... FAILED\n78 vs 79\n" > "${TMPD}/wrongfn.log"
  ! _plant_output_proves_catch 101 "${TMPD}/wrongfn.log" "cx_chapter10_count" "78" "79"

  # 3. Verify authentic libtest catch passes
  printf "test cx_chapter10_count ... FAILED\nchapter 10 count is 78, expected 79\n" > "${TMPD}/good.log"
  _plant_output_proves_catch 101 "${TMPD}/good.log" "cx_chapter10_count" "78" "79"

  printf "test cx_gates_exist ... FAILED\nCX-094: unknown gate identifier GATE-AUGUR-016\n" > "${TMPD}/good_gate.log"
  _plant_output_proves_catch 101 "${TMPD}/good_gate.log" "cx_gates_exist" "GATE-AUGUR-016" "CX-094"
'; then
  pass "behavioral _apply_n10_plant and _plant_output_proves_catch checks (5 plants + negative/positive exit verification)"
else
  fail "behavioral plant/verifier checks failed"
fi

printf 'registry_n10_cx_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
