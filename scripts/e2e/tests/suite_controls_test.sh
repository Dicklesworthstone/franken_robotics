#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/suite_controls.sh (N33-CX).
# Verifies STD-E2E header/contract, Rule 2/3/6 compliance, dry-run exit 77,
# run-all.sh --label suite selection, thresholded --gate e2e_metric hygiene,
# e2e_expect_caught coverage for both declared gates, live counterexamples.toml /
# allocations.toml / COUNTEREXAMPLES.md invariants, and offline ftx-drape pin-conflict plant.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/suite_controls.sh"
RUN_ALL="${REPO_ROOT}/scripts/e2e/run-all.sh"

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

printf 'suite_controls_test.sh: auditing %s\n' "${TARGET}"

# 1. File exists and is executable
if [ -x "${TARGET}" ]; then
  pass "suite_controls.sh is executable"
else
  fail "suite_controls.sh is missing or not executable"
fi

# 2. STD-E2E header fields
HEADER_LINE="$(sed -n '2p' "${TARGET}")"
for token in \
  "bead=N33-CX" \
  "milestone=M0" \
  "labels=gauntlet,registry,suite" \
  "gates=GATE-WS-06,GATE-WS-09" \
  "seed=0" \
  "needs=cpu" \
  "plants=ftx-drape-pin-conflict,noop-suite-control"; do
  case "${HEADER_LINE}" in
    *"${token}"*) pass "header contains ${token}" ;;
    *) fail "header missing ${token} (got: ${HEADER_LINE})" ;;
  esac
done

# 3. Rules 2, 3, 6 & STD-E2E self-recording ban
if grep -Fq 'frob_target_dir suite-controls' "${TARGET}"; then
  pass "exports isolated CARGO_TARGET_DIR via frob_target_dir (Rule 2)"
else
  fail "missing frob_target_dir isolation (Rule 2)"
fi

if grep -Fq 'frob_disk_preflight' "${TARGET}"; then
  pass "runs frob_disk_preflight before cargo work (Rule 3)"
else
  fail "missing frob_disk_preflight (Rule 3)"
fi

if grep -E '^[[:space:]]*[^#]*\b(rm|rmdir|unlink)\b' "${TARGET}" >/dev/null 2>&1; then
  fail "suite_controls.sh contains a deleting command (violates Rule 6)"
else
  pass "no deleting commands in suite_controls.sh (Rule 6)"
fi

if grep -E '^[[:space:]]*[^#]*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "suite_controls.sh must never invoke record_gate"
else
  pass "never invokes record_gate"
fi

# 4. STD-E2E lint invariants: both gates covered by e2e_expect_caught; every --gate e2e_metric has threshold
if grep -Fq 'e2e_expect_caught "ftx-drape-pin-conflict" --gate "GATE-WS-06"' "${TARGET}" \
  && grep -Fq 'e2e_expect_caught "noop-suite-control" --gate "GATE-WS-09"' "${TARGET}"; then
  pass "both declared gates (GATE-WS-06, GATE-WS-09) covered by e2e_expect_caught"
else
  fail "missing e2e_expect_caught coverage for GATE-WS-06 or GATE-WS-09"
fi

_bad_metrics="$(python3 -B - "${TARGET}" <<'PY'
import pathlib, re, sys
bad = []
for lineno, line in enumerate(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines(), 1):
    s = line.strip()
    if s.startswith("#") or "e2e_metric " not in s or "--gate" not in s:
        continue
    if not re.search(r'"(==|<=|>=|<|>)"', s):
        bad.append(f"{lineno}: {s}")
print("\n".join(bad))
PY
)"
if [ -z "${_bad_metrics}" ]; then
  pass "every --gate e2e_metric carries an explicit threshold operator"
else
  fail "unthresholded --gate e2e_metric found: ${_bad_metrics}"
fi

# 5. Selected by run-all.sh --label suite --milestone M0 --list
_list_out="$("/bin/bash" "${RUN_ALL}" --label suite --milestone M0 --list 2>&1)" || true
if printf '%s\n' "${_list_out}" | grep -Fq "suite_controls.sh"; then
  pass "selected by run-all.sh --label suite --milestone M0 --list"
else
  fail "run-all.sh --label suite --milestone M0 --list did not list suite_controls.sh"
fi

# 6. --dry-run exits 77 and prints all five steps
_dry_rc=0
_dry_out="$("/bin/bash" "${TARGET}" --dry-run 2>&1)" || _dry_rc=$?
if [ "${_dry_rc}" -eq 77 ]; then
  pass "--dry-run exits 77"
else
  fail "--dry-run exited ${_dry_rc}, expected 77"
fi
for step_tok in "step 1 (registry-tests)" "step 2 (landed-and-due-plants)" "step 3 (plant-ftx-drape-pin)" "step 4 (plant-noop-control)" "step 5 (summary)"; do
  if printf '%s\n' "${_dry_out}" | grep -Fq "${step_tok}"; then
    pass "--dry-run reports ${step_tok}"
  else
    fail "--dry-run missing ${step_tok}"
  fi
done

# 7. Verify all 15 N33-CX entries in counterexamples.toml + block 428..=436 in allocations.toml + no slug leaks
_reg_check="$(python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
alloc = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))
cxs = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
by_id = {r["id"]: r for r in cxs}

n33_blocks = [b for b in alloc["block"] if b["owner"] == "N33-CX"]
assert len(n33_blocks) == 1
blk = n33_blocks[0]
assert (blk["first"], blk["last"], blk["count"], blk["status"], blk["milestone"]) == (428, 436, 9, "filled", "M0")

expected_ids = [f"CX-{n}" for n in range(352, 358)] + [f"CX-{n}" for n in range(428, 437)]
for cid in expected_ids:
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["numeric"] is True and row["plan_case"] == "numbers"
    assert len(row["plant"]) == 1, f"{cid} must have exactly one plant"

assert by_id["CX-357"]["same_as"] == "CX-252"
facts = [cid for cid in expected_ids if by_id[cid]["label"].startswith("FACT")]
designs = [cid for cid in expected_ids if by_id[cid]["label"] == "DESIGN"]
assert len(facts) == 7 and len(designs) == 8, f"facts={len(facts)} designs={len(designs)}"

# No provisional slug outside `slug`
slugs = blk["tags"]
assert len(slugs) == 9
for idx, slug in enumerate(slugs):
    assert by_id[f"CX-{428 + idx}"].get("slug") == slug
for row in cxs:
    for k, v in row.items():
        if k == "slug":
            continue
        s = str(v)
        for tag in slugs:
            assert tag not in s, f"provisional tag {tag} leaked into {row['id']}.{k}"
print("REGISTRY_OK")
PY
)"
if [ "${_reg_check}" = "REGISTRY_OK" ]; then
  pass "all 15 N33-CX entries, block 428..=436, FACT/DESIGN split (7/8), and zero slug leaks verified"
else
  fail "registry check failed: ${_reg_check}"
fi

# 8. Exercise the offline ftx-drape optional-feature pin-conflict plant helper live (build-free cargo metadata)
# shellcheck source=scripts/e2e/suite_controls.sh
source "${TARGET}"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/frob_suite_ctrls_selftest.XXXXXX")"
_plant_rc=0
_plant_out="$(_run_ftx_drape_pin_plant "${SCRATCH}" "${REPO_ROOT}/scripts/admission/pin_conflict_probe.sh" 2>&1)" || _plant_rc=$?
if [ "${_plant_rc}" -eq 3 ] \
  && printf '%s\n' "${_plant_out}" | grep -Fq "OFF_OUTCOME=resolves" \
  && printf '%s\n' "${_plant_out}" | grep -Fq "ON_OUTCOME=conflict"; then
  pass "offline ftx-drape pin-conflict plant resolves when off and conflicts when cloth-oracle enabled (exit 3)"
else
  fail "offline ftx-drape pin-conflict plant failed (rc=${_plant_rc}, out=${_plant_out})"
fi

printf 'suite_controls_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
