#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/cortex_controls.sh (N23-CX, CX-246..CX-258, CX-508..CX-512).
# Runs locally without invoking cargo or modifying any tracked file.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/cortex_controls.sh"
CX_TOML="${REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_TOML="${REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CX_MD="${REPO_ROOT}/docs/registers/COUNTEREXAMPLES.md"
GATES_TOML="${REPO_ROOT}/registries/gates.toml"
IDMAP_JSON="${REPO_ROOT}/planning/fable/beads/integration/load_state/main/idmap.json"
TEST_RS="${REPO_ROOT}/crates/frob-conformance/tests/cortex_controls.rs"

PASS=0
FAIL=0

check() {
  local name="$1"
  shift
  if "$@"; then
    printf 'PASS: %s\n' "${name}"
    PASS=$((PASS + 1))
  else
    printf 'FAIL: %s\n' "${name}" >&2
    FAIL=$((FAIL + 1))
  fi
}

check_contains() {
  local name="$1" file="$2" needle="$3"
  check "${name}" grep -Fq -- "${needle}" "${file}"
}

check_not_contains() {
  local name="$1" file="$2" needle="$3"
  if grep -Fq -- "${needle}" "${file}"; then
    printf 'FAIL: %s (unexpected match: %s)\n' "${name}" "${needle}" >&2
    FAIL=$((FAIL + 1))
  else
    printf 'PASS: %s\n' "${name}"
    PASS=$((PASS + 1))
  fi
}

# 1. Script syntax, executable bit, header metadata, and standing-rule guards
check "script_executable" test -x "${E2E_SCRIPT}"
check "bash_syntax" /bin/bash -n "${E2E_SCRIPT}"
check_contains "header_bead" "${E2E_SCRIPT}" "bead=N23-CX"
check_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M2"
check_contains "header_labels" "${E2E_SCRIPT}" "labels=cortex,registry,frob-conformance"
check_contains "header_plants" "${E2E_SCRIPT}" "plants=drop-plant,unknown-gate,boundary-plant,stale-tag,bad-expect-never-caught"
check_contains "uses_frob_target_dir" "${E2E_SCRIPT}" "frob_target_dir"
check_contains "uses_disk_preflight" "${E2E_SCRIPT}" "frob_disk_preflight"
check_not_contains "no_record_gate" "${E2E_SCRIPT}" "record_gate"
check_not_contains "no_rm_rf" "${E2E_SCRIPT}" "rm -rf"
check_not_contains "no_abs_cargo" "${E2E_SCRIPT}" "/cargo"
check_not_contains "no_generic_e2e_expect_caught" "${E2E_SCRIPT}" "e2e_expect_caught"

# 2. Dry-run mode exits 77 and prints all 4 planned steps
_dry_out=""
_dry_rc=0
_dry_out="$(/bin/bash "${E2E_SCRIPT}" --dry-run 2>&1)" || _dry_rc=$?
check "dry_run_exits_77" test "${_dry_rc}" -eq 77
check "dry_run_prints_steps" python3 -B - "${_dry_out}" <<'PY'
import sys
out = sys.argv[1]
for tok in (
    "bead=N23-CX",
    "step 1 (unit-tests)",
    "step 2 (seed-and-join)",
    "step 3 (planted-defects)",
    "step 4 (summary)",
):
    if tok not in out:
        raise SystemExit(f"missing {tok!r} in dry-run output:\n{out}")
PY

# 3. Verify isolated early-exit `--verify-plants` arms precede Step 1, check literal e2e_plant "<name>", and require diagnostic proof
check "verify_plants_arms_isolated" python3 -B - "${E2E_SCRIPT}" <<'PY'
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
plant_pos = text.find('_run_plant_arm()')
step1_pos = text.find('e2e_step "unit-tests"')
assert plant_pos != -1 and step1_pos != -1 and plant_pos < step1_pos, "plant arms must precede Step 1"
arm = text[plant_pos:step1_pos]
assert 'e2e_assert_eq "${_pname}:registry_check_rejected"' in arm, "plant assert must carry active plant name"
assert '_plant_output_proves_catch' in arm, "plant arm must require libtest failure + specific diagnostic"
assert 'harness_driver_execution_error' in arm, "plant arm must fail closed on launch/build/unrelated errors"
assert 'exit 0' in arm and 'exit 2' in arm, "plant arm must exit 0 on authentic catch and 2 on harness error"
for p in ("drop-plant", "unknown-gate", "boundary-plant", "stale-tag", "bad-expect-never-caught"):
    assert f'e2e_plant "{p}"' in arm, f'missing literal e2e_plant "{p}" in early-exit arms'
PY

# 4. Verify helper functions can be sourced without side effects and prove authentic catches
check "source_kv_field_helper" /bin/bash -c "
  set -euo pipefail
  source '${E2E_SCRIPT}'
  val=\"\$(_kv_field 'CORTEX_CX_SUMMARY entries=18 plants=21 caught=0 missed=0 never_run=21 stale=17' 'plants')\"
  test \"\${val}\" = '21'
"

test_plant_catch_proof() (
  set -euo pipefail
  target="$1"
  # shellcheck source=scripts/e2e/cortex_controls.sh
  source "${target}"
  tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n23-plant-proof.XXXXXX")"
  : > "${tmp_dir}/empty.out"
  printf 'error[E0425]: cannot find value\n' > "${tmp_dir}/compile.out"
  printf 'test other_test ... FAILED\nnever-caught CX-253\n' > "${tmp_dir}/unrelated.out"
  printf '%s\n' 'test e2e_n23_cx_verify_and_seed ... FAILED' 'never-caught: CX-253 planted expect=0.75 flagged by review query' > "${tmp_dir}/auth.out"

  if _plant_output_proves_catch 127 "e2e_n23_cx_verify_and_seed" "never-caught" "CX-253" "${tmp_dir}/empty.out"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n23_cx_verify_and_seed" "never-caught" "CX-253" "${tmp_dir}/compile.out"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n23_cx_verify_and_seed" "never-caught" "CX-253" "${tmp_dir}/unrelated.out"; then exit 1; fi
  if _plant_output_proves_catch 0 "e2e_n23_cx_verify_and_seed" "never-caught" "CX-253" "${tmp_dir}/auth.out"; then exit 1; fi
  _plant_output_proves_catch 101 "e2e_n23_cx_verify_and_seed" "never-caught" "CX-253" "${tmp_dir}/auth.out"
)
# shellcheck disable=SC2031
check "plant_catch_proves_authentic_libtest_diagnostic" test_plant_catch_proof "${E2E_SCRIPT}"

# 5. Registry structural check: CX-246..CX-258 + CX-508..CX-512 (21 plants), allocations block, FACT rerun=false, live gates & beads, MD parity
check "n23_cx_catalogue_allocations_and_printout" python3 -B - "${CX_TOML}" "${CX_MD}" "${GATES_TOML}" "${IDMAP_JSON}" "${ALLOC_TOML}" <<'PY'
import json, pathlib, sys, tomllib

cx_doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
md_text = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
gates_doc = tomllib.loads(pathlib.Path(sys.argv[3]).read_text(encoding="utf-8"))
idmap = json.loads(pathlib.Path(sys.argv[4]).read_text(encoding="utf-8"))
alloc_doc = tomllib.loads(pathlib.Path(sys.argv[5]).read_text(encoding="utf-8"))

n23_blocks = [b for b in alloc_doc["block"] if b["registry"] == "cx" and b["owner"] == "N23-CX"]
assert len(n23_blocks) == 1, f"expected 1 N23-CX block, got {n23_blocks}"
blk = n23_blocks[0]
assert (blk["first"], blk["last"], blk["count"], blk["status"], blk["milestone"], blk["section"], blk["tags"]) == (
    508,
    512,
    5,
    "filled",
    "M2",
    "§23.25 to §23.29",
    ["CX-23-L1", "CX-23-L2", "CX-23-L3", "CX-23-L4", "CX-23-L5"],
), f"unexpected N23-CX block: {blk}"

by_id = {r["id"]: r for r in cx_doc["cx"]}
gate_ids = {g["id"] for g in gates_doc["gate"]}

expected = [
    ("CX-246", 1, False, None),
    ("CX-247", 1, False, None),
    ("CX-248", 1, False, None),
    ("CX-249", 1, False, None),
    ("CX-250", 1, True, None),
    ("CX-251", 1, True, None),
    ("CX-252", 1, True, None),
    ("CX-253", 1, False, None),
    ("CX-254", 1, False, None),
    ("CX-255", 1, False, None),
    ("CX-256", 1, False, None),
    ("CX-257", 1, False, None),
    ("CX-258", 1, False, None),
    ("CX-508", 1, True, "CX-23-L1"),
    ("CX-509", 4, False, "CX-23-L2"),
    ("CX-510", 1, False, "CX-23-L3"),
    ("CX-511", 1, False, "CX-23-L4"),
    ("CX-512", 1, False, "CX-23-L5"),
]

total_plants = 0
for cid, exp_n, is_fact, exp_slug in expected:
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["numeric"] is True, f"{cid} numeric"
    assert row["plan_case"] == "numbers", f"{cid} plan_case"
    assert row.get("same_as", "") == "", f"{cid} same_as"
    assert row.get("due") == "M2", f"{cid} due"
    if exp_slug is not None:
        assert row.get("slug") == exp_slug, f"{cid} slug"
    if is_fact:
        assert row["label"].startswith("FACT:"), f"{cid} FACT label"
        assert row.get("rerun") is False, f"{cid} FACT rerun=false"
    else:
        assert row["label"] == "DESIGN", f"{cid} DESIGN label"
        assert "rerun" not in row, f"{cid} DESIGN must not set rerun"
    plants = row["plant"]
    assert isinstance(plants, list) and len(plants) == exp_n, f"{cid} expected {exp_n} plants, got {len(plants)}"
    total_plants += len(plants)
    for rid in row["rule_ids"]:
        if rid.startswith("GATE-") or rid.startswith("KILL-"):
            assert rid in gate_ids, f"{cid} unknown gate {rid}"
    for p in plants:
        bead, suffix = p["id"].split(":", 1)
        assert bead in idmap, f"{cid} building bead {bead} missing from idmap"
        assert suffix.strip(), f"{cid} empty plant suffix"
        assert p.get("gates"), f"{cid}/{p['id']} missing gates"
        for g in p["gates"]:
            assert g in gate_ids, f"{cid}/{p['id']} unknown gate {g}"
    assert f"| {cid} |" in md_text, f"COUNTEREXAMPLES.md missing {cid}"

assert total_plants == 21, f"expected 21 plants, got {total_plants}"
assert "12 K" in by_id["CX-256"]["case"] and "10 K" in by_id["CX-256"]["case"], "CX-256 must use kelvin"
assert f"Summary: {len(cx_doc['cx'])} counterexamples." in md_text
PY

# 6. Verify all 6 named unit tests, 18 CX bindings, and zero provisional-tag fn names in cortex_controls.rs
check "named_tests_bindings_and_no_provisional_tag_fn" python3 -B - "${TEST_RS}" <<'PY'
import pathlib, re, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
required = [
    "fn cx_cortex_all_present(",
    "fn cx_cortex_block_request_of_five(",
    "fn cx_values_recomputed(",
    "fn cx_cortex_plants_and_labels(",
    "fn control_is_defect_not_boundary(",
    "fn gate_without_control_cannot_pass(",
    "fn e2e_n23_cx_verify_and_seed(",
]
for sig in required:
    assert sig in src, f"missing named test {sig}"
for num in (*range(246, 259), *range(508, 513)):
    assert f"fn cx_{num}_" in src, f"missing std_test_lint binding fn cx_{num}_*"
for m in re.finditer(r"\bfn\s+([A-Za-z0-9_]+)\s*\(", src):
    fn_name = m.group(1)
    for idx in range(1, 6):
        assert f"cx_23_l{idx}" not in fn_name.lower(), f"provisional tag leaked into fn name {fn_name}"
PY

printf '\ncortex_controls_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
test "${FAIL}" -eq 0
