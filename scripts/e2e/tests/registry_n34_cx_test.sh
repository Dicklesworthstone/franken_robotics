#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/registry_n34_cx.sh (N34-CX, CX-358..CX-363, CX-437).
# Runs locally without invoking cargo or modifying any tracked file.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/registry_n34_cx.sh"
CX_TOML="${REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_TOML="${REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CX_MD="${REPO_ROOT}/docs/registers/COUNTEREXAMPLES.md"
GATES_TOML="${REPO_ROOT}/registries/gates.toml"
IDMAP_JSON="${REPO_ROOT}/planning/fable/beads/integration/load_state/main/idmap.json"
TEST_RS="${REPO_ROOT}/crates/frob-conformance/tests/registry_cx_workspace.rs"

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
check_contains "header_bead" "${E2E_SCRIPT}" "bead=N34-CX"
check_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M0"
check_contains "header_labels" "${E2E_SCRIPT}" "labels=workspace,registry"
check_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-WS-01,GATE-WS-02,GATE-WS-03,GATE-WS-05"
check_contains "header_plants" "${E2E_SCRIPT}" "plants=drop-plant,drop-plant-ws03,unknown-gate,boundary-plant,stale-tag"
check_contains "has_independent_ws03_plant" "${E2E_SCRIPT}" "drop-plant-ws03|CX-362|GATE-WS-03|PlantMissing|CX-362"
# shellcheck disable=SC2016
check_not_contains "no_ws03_cross_credit_from_cx363" "${E2E_SCRIPT}" 'if [ "${_pname}" = "drop-plant" ]; then'
check_contains "uses_frob_target_dir" "${E2E_SCRIPT}" "frob_target_dir"
check_contains "uses_disk_preflight" "${E2E_SCRIPT}" "frob_disk_preflight"
check_not_contains "no_record_gate" "${E2E_SCRIPT}" "record_gate"
check_not_contains "no_rm_rf" "${E2E_SCRIPT}" "rm -rf"
check_not_contains "no_abs_cargo" "${E2E_SCRIPT}" "/cargo"
check_not_contains "no_generic_e2e_expect_caught" "${E2E_SCRIPT}" "e2e_expect_caught"

# 2. Dry-run mode exits 77 and prints all 5 planned steps
_dry_out=""
_dry_rc=0
_dry_out="$(/bin/bash "${E2E_SCRIPT}" --dry-run 2>&1)" || _dry_rc=$?
check "dry_run_exits_77" test "${_dry_rc}" -eq 77
check "dry_run_prints_steps" python3 -B - "${_dry_out}" <<'PY'
import sys
out = sys.argv[1]
for tok in (
    "bead=N34-CX",
    "step 1 (registry-tests)",
    "step 2 (seed-and-join)",
    "step 3 (landed-controls)",
    "step 4 (planted-defects)",
    "step 5 (summary)",
):
    if tok not in out:
        raise SystemExit(f"missing {tok!r} in dry-run output:\n{out}")
PY

# 3. Verify isolated early-exit `--verify-plants` arms precede Step 1, check literal e2e_plant "<name>", and require diagnostic proof
check "verify_plants_arms_isolated" python3 -B - "${E2E_SCRIPT}" <<'PY'
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
plant_pos = text.find('_run_plant_arm()')
step1_pos = text.find('e2e_step "registry-tests"')
assert plant_pos != -1 and step1_pos != -1 and plant_pos < step1_pos, "plant arms must precede Step 1"
arm = text[plant_pos:step1_pos]
assert 'e2e_assert_eq "${_pname}:registry_check_rejected"' in arm, "plant assert must carry active plant name"
assert '_plant_output_proves_catch' in arm, "plant arm must require libtest failure + specific diagnostic"
assert 'harness_driver_execution_error' in arm, "plant arm must fail closed on launch/build/unrelated errors"
assert 'exit 0' in arm and 'exit 2' in arm, "plant arm must exit 0 on authentic catch and 2 on harness error"
for p in ("drop-plant", "drop-plant-ws03", "unknown-gate", "boundary-plant", "stale-tag"):
    assert f'e2e_plant "{p}"' in arm, f"missing literal e2e_plant \"{p}\" in early-exit arms"
PY

# 4. Verify helper functions can be sourced without side effects
check "source_kv_field_helper" /bin/bash -c "
  set -euo pipefail
  source '${E2E_SCRIPT}'
  val=\"\$(_kv_field 'WS_CX_SUMMARY entries=7 plants=16 landed=10 stale=6 missed=0' 'plants')\"
  test \"\${val}\" = '16'
"

# 4b. Verify _plant_output_proves_catch refuses exit 127, compile errors, unrelated panics, wrong row, and exit 0
test_plant_catch_proof() (
  set -euo pipefail
  target="$1"
  # shellcheck source=scripts/e2e/registry_n34_cx.sh
  source "${target}"
  tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n34-plant-proof.XXXXXX")"
  f_empty="${tmp_dir}/empty.out"
  f_compile="${tmp_dir}/compile.out"
  f_unrelated="${tmp_dir}/unrelated.out"
  f_wrong_row="${tmp_dir}/wrong_row.out"
  f_auth="${tmp_dir}/auth.out"
  : > "${f_empty}"
  printf 'error[E0425]: cannot find value\n' > "${f_compile}"
  printf 'test coverage_table ... FAILED\nNC-0544 unrelated failure\n' > "${f_unrelated}"
  printf 'test e2e_n34_cx_verify_and_seed ... FAILED\naudit_workspace_rows failed: ["unknown-gate: CX-363 names GATE-WS-001"]\n' > "${f_wrong_row}"
  printf '%s\n' 'test e2e_n34_cx_verify_and_seed ... FAILED' 'audit_workspace_rows failed: ["unknown-gate: CX-363 rule_ids names unknown gate GATE-WS-999"]' > "${f_auth}"

  if _plant_output_proves_catch 127 "e2e_n34_cx_verify_and_seed" "unknown-gate" "GATE-WS-999" "${f_empty}"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n34_cx_verify_and_seed" "unknown-gate" "GATE-WS-999" "${f_compile}"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n34_cx_verify_and_seed" "unknown-gate" "GATE-WS-999" "${f_unrelated}"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n34_cx_verify_and_seed" "unknown-gate" "GATE-WS-999" "${f_wrong_row}"; then exit 1; fi
  if _plant_output_proves_catch 0 "e2e_n34_cx_verify_and_seed" "unknown-gate" "GATE-WS-999" "${f_auth}"; then exit 1; fi
  _plant_output_proves_catch 101 "e2e_n34_cx_verify_and_seed" "unknown-gate" "GATE-WS-999" "${f_auth}"
)
# shellcheck disable=SC2031
check "plant_catch_proves_authentic_libtest_diagnostic" test_plant_catch_proof "${E2E_SCRIPT}"

# 4c. Verify _xtask_test_proves_single_pass refuses exit 0 with 0 tests, skipped/ignored tests, wrong test names, and exit 101
test_xtask_single_pass_proof() (
  set -euo pipefail
  target="$1"
  # shellcheck source=scripts/e2e/registry_n34_cx.sh
  source "${target}"
  tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n34-xtask-pass.XXXXXX")"
  printf 'running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 25 filtered out; finished in 0.00s\n' > "${tmp_dir}/zero.out"
  printf 'running 1 test\ntest any_dependency_fails ... ignored\n\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 24 filtered out; finished in 0.00s\n' > "${tmp_dir}/ignored.out"
  printf 'running 1 test\ntest other_test ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 24 filtered out; finished in 0.00s\n' > "${tmp_dir}/wrong_fn.out"
  printf 'running 1 test\ntest any_dependency_fails ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 24 filtered out; finished in 0.00s\n' > "${tmp_dir}/auth.out"

  if _xtask_test_proves_single_pass 0 "any_dependency_fails" "${tmp_dir}/zero.out"; then exit 1; fi
  if _xtask_test_proves_single_pass 0 "any_dependency_fails" "${tmp_dir}/ignored.out"; then exit 1; fi
  if _xtask_test_proves_single_pass 0 "any_dependency_fails" "${tmp_dir}/wrong_fn.out"; then exit 1; fi
  if _xtask_test_proves_single_pass 101 "any_dependency_fails" "${tmp_dir}/auth.out"; then exit 1; fi
  _xtask_test_proves_single_pass 0 "any_dependency_fails" "${tmp_dir}/auth.out"
)
# shellcheck disable=SC2031
check "xtask_single_pass_refuses_zero_and_skipped" test_xtask_single_pass_proof "${E2E_SCRIPT}"

# 5. Registry structural check: CX-358..CX-363 + CX-437 (16 plants), allocations block, Round-4 notes, live gates & beads, MD parity
check "n34_cx_catalogue_round4_and_printout" python3 -B - "${CX_TOML}" "${CX_MD}" "${GATES_TOML}" "${IDMAP_JSON}" "${ALLOC_TOML}" <<'PY'
import json, pathlib, sys, tomllib

cx_doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
md_text = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
gates_doc = tomllib.loads(pathlib.Path(sys.argv[3]).read_text(encoding="utf-8"))
idmap = json.loads(pathlib.Path(sys.argv[4]).read_text(encoding="utf-8"))
alloc_doc = tomllib.loads(pathlib.Path(sys.argv[5]).read_text(encoding="utf-8"))

n34_blocks = [b for b in alloc_doc["block"] if b["registry"] == "cx" and b["owner"] == "N34-CX"]
assert len(n34_blocks) == 1, f"expected 1 N34-CX block, got {n34_blocks}"
blk = n34_blocks[0]
assert (blk["first"], blk["last"], blk["count"], blk["status"], blk["milestone"], blk["tags"]) == (
    437,
    437,
    1,
    "filled",
    "M0",
    ["ws-json-library-map"],
), f"unexpected N34-CX block: {blk}"

by_id = {r["id"]: r for r in cx_doc["cx"]}
gate_ids = {g["id"] for g in gates_doc["gate"]}

expected = [
    ("CX-358", 4),
    ("CX-359", 1),
    ("CX-360", 2),
    ("CX-361", 4),
    ("CX-362", 3),
    ("CX-363", 1),
    ("CX-437", 1),
]
total_plants = 0
for cid, exp_n in expected:
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["numeric"] is True, f"{cid} numeric"
    assert row["plan_case"] == "numbers", f"{cid} plan_case"
    assert row.get("same_as", "") == "", f"{cid} same_as"
    assert row["label"] == "DESIGN", f"{cid} label"
    assert "rerun" not in row, f"{cid} DESIGN must not set rerun"
    plants = row["plant"]
    assert isinstance(plants, list) and len(plants) == exp_n, f"{cid} expected {exp_n} plants, got {len(plants)}"
    total_plants += len(plants)
    for rid in row["rule_ids"]:
        if rid.startswith("GATE-"):
            assert rid in gate_ids, f"{cid} unknown gate {rid}"
    for p in plants:
        bead, suffix = p["id"].split(":", 1)
        assert bead in idmap, f"{cid} planting bead {bead} missing from idmap"
        assert suffix.strip(), f"{cid} empty plant suffix"
        assert p.get("gates"), f"{cid}/{p['id']} missing gates"
        for g in p["gates"]:
            assert g in gate_ids, f"{cid}/{p['id']} unknown gate {g}"
        kind = p.get("kind", row["control_kind"])
        if kind == "planted-input":
            assert p.get("removed_check", "").strip(), f"{cid}/{p['id']} missing removed_check"
    assert f"| {cid} |" in md_text, f"COUNTEREXAMPLES.md missing {cid}"

assert total_plants == 16, f"expected 16 plants, got {total_plants}"

# Round-4 Review Notes verification:
assert r'{"a":1,"\u0061":2}' in by_id["CX-361"]["plant"][3]["expect"], "Round-4 Note 1 escaped duplicate"
assert "GATE-GAUNT-06" in by_id["CX-361"]["plant"][2]["gates"], "Round-4 Note 2 GATE-GAUNT-06 on dup-last-wins"
assert by_id["CX-363"]["plant"][0]["id"] == "N34p4-01:edge-against-rank", "Round-4 Notes 1&3 N34p4-01 on CX-363"
assert by_id["CX-437"]["slug"] == "ws-json-library-map", "CX-437 slug"
assert by_id["CX-437"]["plant"][0]["id"] == "N34-21:library-map-insertion-order", "Round-4 Note 1 N34-21 on CX-437"
assert f"Summary: {len(cx_doc['cx'])} counterexamples." in md_text
PY

# 6. Verify all 12 named unit tests, 7 CX bindings, and zero provisional-tag fn names in registry_cx_workspace.rs
check "named_tests_bindings_and_no_provisional_tag_fn" python3 -B - "${TEST_RS}" <<'PY'
import pathlib, re, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
required = [
    "fn seven_entries_present(",
    "fn ids_are_358_to_363(",
    "fn every_entry_has_plants_and_gates(",
    "fn plants_per_entry(",
    "fn every_gate_exists(",
    "fn planting_beads_live(",
    "fn mutation_plants_use_the_runner_mechanism(",
    "fn no_product_binary_carries_a_mutant(",
    "fn removing_last_plant_fails_check(",
    "fn boundary_is_not_a_control(",
    "fn key_order_case(",
    "fn block_request_of_one(",
    "fn e2e_n34_cx_verify_and_seed(",
]
for sig in required:
    assert sig in src, f"missing named test {sig}"
for num in (358, 359, 360, 361, 362, 363, 437):
    assert f"fn cx_{num}_" in src, f"missing std_test_lint binding fn cx_{num}_*"
for m in re.finditer(r"\bfn\s+([A-Za-z0-9_]+)\s*\(", src):
    fn_name = m.group(1)
    assert "ws_json_library_map" not in fn_name, f"provisional tag leaked into fn name {fn_name}"
PY

printf '\nregistry_n34_cx_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
test "${FAIL}" -eq 0
