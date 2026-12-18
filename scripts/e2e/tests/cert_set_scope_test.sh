#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/cert_set_scope.sh (frob-cert-set-scope-24ghi / N12-03).
# Runs locally without invoking cargo or modifying any tracked file.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/cert_set_scope.sh"
LIB_RS="${REPO_ROOT}/crates/frob-cert/src/lib.rs"
BIN_RS="${REPO_ROOT}/crates/frob-cert/src/bin/frob-verify.rs"
SCHEMA_RS="${REPO_ROOT}/crates/frob-cert/src/schema.rs"
SCHEMA_TEST="${REPO_ROOT}/crates/frob-cert/tests/schema.rs"
CLI_TEST="${REPO_ROOT}/crates/frob-cert/tests/independence_and_cli.rs"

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
check_contains "header_bead" "${E2E_SCRIPT}" "bead=N12-03"
check_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M1"
check_contains "header_plants" "${E2E_SCRIPT}" "plants=append-empty-to-dup,append-empty-to-mismatch,canonical-only-with-query"
check_contains "uses_frob_target_dir" "${E2E_SCRIPT}" "frob_target_dir"
check_contains "uses_disk_preflight" "${E2E_SCRIPT}" "frob_disk_preflight"
check_not_contains "no_record_gate" "${E2E_SCRIPT}" "record_gate"
check_not_contains "no_rm_rf" "${E2E_SCRIPT}" "rm -rf"
check_not_contains "no_abs_cargo" "${E2E_SCRIPT}" "/cargo"

# 2. Dry-run mode exits 77 and prints all 5 planned steps
_dry_out=""
_dry_rc=0
_dry_out="$(/bin/bash "${E2E_SCRIPT}" --dry-run 2>&1)" || _dry_rc=$?
check "dry_run_exits_77" test "${_dry_rc}" -eq 77
check "dry_run_prints_steps" python3 -B - "${_dry_out}" <<'PY'
import sys
out = sys.argv[1]
for tok in (
    "frob-cert-set-scope-24ghi",
    "step 1 (build-auditor)",
    "step 2 (generate-fixtures)",
    "step 3 (reproduction-matrix)",
    "step 4 (library-tests)",
    "step 5 (verify-immutability)",
):
    if tok not in out:
        raise SystemExit(f"missing {tok!r} in dry-run output:\n{out}")
PY

# 3. Verify early-exit --verify-plants arms precede Step 1, open an e2e_step, fail-closed on driver error, and match header plants
check "verify_plants_arms_isolated" python3 -B - "${E2E_SCRIPT}" <<'PY'
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
plant_pos = text.find('_run_plant_arm()')
step1_pos = text.find('e2e_step "build-auditor"')
assert plant_pos != -1 and step1_pos != -1 and plant_pos < step1_pos, "plant arms must precede Step 1"
arm = text[plant_pos:step1_pos]
assert 'e2e_step "plant-${pname}"' in arm, "plant arm must open an e2e_step"
assert 'e2e_assert_eq "${pname}:auditor_rejected_plant" "rejected:${pname}" "accepted"' in arm, "plant catch must emit failing assert with plant name"
assert 'harness_driver_execution_error' in arm and 'exit 2' in arm, "plant arm must fail closed with exit 2 on driver error"
for p in ("append-empty-to-dup", "append-empty-to-mismatch", "canonical-only-with-query"):
    assert f'e2e_plant "{p}"' in arm, f'missing literal e2e_plant "{p}"'
PY

# 4. Source helper without side effects and run pure-Python BLAKE3 self-check + fixture generator
_tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/cert-set-scope-selftest.XXXXXX")"
check "python_blake3_and_fixture_oracle" /bin/bash -c "
  set -euo pipefail
  source '${E2E_SCRIPT}'
  _write_helper_py '${_tmp_dir}/helper.py'
  python3 -B '${_tmp_dir}/helper.py' self-check
  python3 -B '${_tmp_dir}/helper.py' generate '${_tmp_dir}/inputs' '${_tmp_dir}/manifest.json'
  python3 -B - '${_tmp_dir}/inputs' '${_tmp_dir}/manifest.json' <<'PY'
import json, pathlib, sys
inputs = pathlib.Path(sys.argv[1])
manifest = json.loads(pathlib.Path(sys.argv[2]).read_text(encoding='utf-8'))
assert manifest['six_widths'] == [6, 3, 2, 1], manifest['six_widths']
assert len(manifest['six_root']) == 64
assert manifest['pair_root'] != manifest['b1_root']
assert (inputs / 'b1.frobcert').read_bytes() == (inputs / 'b1_copy.frobcert').read_bytes()
assert (inputs / 'empty.json').read_bytes() == b'{}'
PY
"

# 5. Verify source/test contracts exist in frob-cert
check_contains "lib_shared_set_finalizer" "${LIB_RS}" "pub fn finalize_bundle_set_reports("
check_contains "lib_audit_set_with_query" "${LIB_RS}" "pub fn audit_set_with_query("
check_contains "schema_set_with_query" "${SCHEMA_RS}" "pub fn verify_bundle_set_bytes_with_query("
check_contains "cli_refuses_canonical_only_query" "${BIN_RS}" "--canonical-only cannot be combined with --query"
check_contains "schema_test_six_leaf" "${SCHEMA_TEST}" "fn set_scope_six_leaf_accepting_tree_odd_carry_weakest_tested_and_order_invariance("
check_contains "schema_test_mixed_positions" "${SCHEMA_TEST}" "fn set_scope_rejects_duplicates_mismatched_roots_unknown_schema_and_schemaless_in_every_position("
check_contains "schema_test_query_contract" "${SCHEMA_TEST}" "fn offered_query_and_canonical_only_scope_contract("
check_contains "cli_test_matrix" "${CLI_TEST}" "fn cli_bundle_set_and_offered_query_scope_invariants("

printf '\nResults: %d passed, %d failed\n' "${PASS}" "${FAIL}"
if [ "${FAIL}" -ne 0 ]; then
  exit 1
fi
