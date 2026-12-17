#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/cx_part0_8.sh (N00-CX, CX-001..CX-015, GATE-GAUNT-01).
# Runs locally without invoking cargo or modifying any tracked file.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/cx_part0_8.sh"
CX_TOML="${REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CX_MD="${REPO_ROOT}/docs/registers/COUNTEREXAMPLES.md"
PILOTS_TOML="${REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
TEST_RS="${REPO_ROOT}/crates/frob-conformance/tests/cx_part0_8.rs"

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
check_contains "header_bead" "${E2E_SCRIPT}" "bead=N00-CX"
check_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M0"
check_contains "header_gate" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01"
check_contains "header_plants" "${E2E_SCRIPT}" "plants=cx007-no-gate"
check_contains "uses_frob_target_dir" "${E2E_SCRIPT}" "frob_target_dir"
check_contains "uses_disk_preflight" "${E2E_SCRIPT}" "frob_disk_preflight"
check_not_contains "no_record_gate" "${E2E_SCRIPT}" "record_gate"
check_not_contains "no_rm_rf" "${E2E_SCRIPT}" "rm -rf"
check_not_contains "no_abs_cargo" "${E2E_SCRIPT}" "/cargo"
check_not_contains "no_generic_e2e_expect_caught" "${E2E_SCRIPT}" "e2e_expect_caught"
check_contains "has_cx014_mutant_check" "${E2E_SCRIPT}" "combine-takes-maximum-class"

# 2. Dry-run mode exits 77 and prints all 4 planned steps
_dry_out=""
_dry_rc=0
_dry_out="$(/bin/bash "${E2E_SCRIPT}" --dry-run 2>&1)" || _dry_rc=$?
check "dry_run_exits_77" test "${_dry_rc}" -eq 77
check "dry_run_prints_steps" python3 -B - "${_dry_out}" <<'PY'
import sys
out = sys.argv[1]
for tok in ("bead=N00-CX", "gate=GATE-GAUNT-01", "step 1 (unit-tests)", "step 2 (controls-run)", "step 3 (self-control)", "step 4 (summary)"):
    if tok not in out:
        raise SystemExit(f"missing {tok!r} in dry-run output:\n{out}")
PY

# 3. Verify early-exit `--verify-plants` arm appears before Step 1 and uses plant-named assert + exit 0
check "verify_plants_arm_isolated" python3 -B - "${E2E_SCRIPT}" <<'PY'
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
plant_pos = text.find('if e2e_plant "cx007-no-gate"; then')
step1_pos = text.find('e2e_step "unit-tests"')
assert plant_pos != -1 and step1_pos != -1 and plant_pos < step1_pos, "cx007-no-gate arm must precede Step 1"
arm = text[plant_pos:step1_pos]
assert 'e2e_assert_eq "cx007-no-gate:' in arm, "plant assert must include active plant name"
assert 'exit 0' in arm, "plant arm must exit 0 so _e2e_finish records exit 1 cleanly"
PY

# 4. Verify helper functions can be sourced without side effects and fail closed on bogus catches
check "source_kv_field_helper" /bin/bash -c "
  set -euo pipefail
  source '${E2E_SCRIPT}'
  val=\"\$(_kv_field 'CX_CONTROL seed=CX-002 control=NC-0010 kind=a-a caught=true' 'seed')\"
  test \"\${val}\" = 'CX-002'
  val2=\"\$(_kv_field 'CX_OBLIGATION seed=CX-012 supplier=reflex-untimely owing=N22-CX/N22c-27' 'supplier')\"
  test \"\${val2}\" = 'reflex-untimely'
"

test_plant_output_proves_catch_fail_closed() (
  set -euo pipefail
  target="$1"
  # shellcheck source=scripts/e2e/cx_part0_8.sh
  source "${target}"
  diag='cx007-no-gate caught: CX-007 rule-without-gate (2 findings, 0 seeded controls)'
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/frob_cx_part0_8_proof.XXXXXX")"
  : > "${tmp}/empty.out"
  printf 'error[E0432]: unresolved import\n' > "${tmp}/compile.out"
  printf 'test all_controls_runner_surfaces_obligations_error_and_enforces_m3 ... FAILED\nStaleControl("NC-0544")\n' > "${tmp}/unrelated_nc0544.out"
  printf 'test e2e_part0_8_controls ... FAILED\ncx007-no-gate unexpected non-CX-007 finding(s)\n' > "${tmp}/wrong_finding.out"
  printf 'test e2e_part0_8_controls ... FAILED\n%s\n' "${diag}" > "${tmp}/authentic.out"

  if _plant_output_proves_catch 127 'e2e_part0_8_controls' "${diag}" "${tmp}/empty.out"; then exit 1; fi
  if _plant_output_proves_catch 101 'e2e_part0_8_controls' "${diag}" "${tmp}/compile.out"; then exit 1; fi
  if _plant_output_proves_catch 101 'e2e_part0_8_controls' "${diag}" "${tmp}/unrelated_nc0544.out"; then exit 1; fi
  if _plant_output_proves_catch 101 'e2e_part0_8_controls' "${diag}" "${tmp}/wrong_finding.out"; then exit 1; fi
  if _plant_output_proves_catch 0 'e2e_part0_8_controls' "${diag}" "${tmp}/authentic.out"; then exit 1; fi
  _plant_output_proves_catch 101 'e2e_part0_8_controls' "${diag}" "${tmp}/authentic.out"
)
# shellcheck disable=SC2031
check "plant_output_proves_catch_fail_closed" test_plant_output_proves_catch_fail_closed "${E2E_SCRIPT}"

# 5. Registry structural validation for CX-001..CX-015 & byte-exact COUNTEREXAMPLES.md parity
check "cx_001_to_015_registry_and_printout" python3 -B - "${CX_TOML}" "${CX_MD}" "${PILOTS_TOML}" <<'PY'
import pathlib, re, sys, tomllib

toml_path = pathlib.Path(sys.argv[1])
md_path = pathlib.Path(sys.argv[2])
pilots_path = pathlib.Path(sys.argv[3])
doc = tomllib.loads(toml_path.read_text(encoding="utf-8"))
pilots_doc = tomllib.loads(pilots_path.read_text(encoding="utf-8"))
pilots = {p["id"]: p for p in pilots_doc.get("pilot", [])}
assert doc.get("schema") == "frob.gauntlet.counterexamples/1"

by_id = {row["id"]: row for row in doc["cx"]}
expected_ids = [f"CX-{i:03d}" for i in range(1, 16)]
for cid in expected_ids:
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["plan_case"] == "numbers", f"{cid} plan_case"
    assert row.get("same_as", "") == "", f"{cid} same_as"
    if cid == "CX-012":
        assert row["numeric"] is False, "CX-012 numeric must be false"
        assert row.get("case_supplied_by", "") == "", "CX-012 case_supplied_by must be empty"
        assert row["plant"] == "N22c-27:list_untimely_assumption_as_monitored"
        assert "BET-25" in row["rule_ids"] and "GATE-SHIELD-06" in row["rule_ids"]
    else:
        assert row["numeric"] is True, f"{cid} numeric must be true"
    if cid in ("CX-001", "CX-003", "CX-013"):
        assert row["label"].startswith("FACT "), f"{cid} must be FACT"
        pids = re.findall(r"PILOT-[A-Z0-9-]+", row["label"])
        assert pids, f"{cid} FACT label must cite PILOT-*"
        exp_rerun = all(pilots.get(p, {}).get("status") == "reproduced" for p in pids)
        assert row.get("rerun") is exp_rerun, f"{cid} rerun must be {exp_rerun} (pilots {pids})"
        assert bool(row.get("rerun_receipt", "").strip()) is exp_rerun, (
            f"{cid} rerun_receipt presence must match rerun={exp_rerun}"
        )
    else:
        assert row["label"] == "DESIGN", f"{cid} must be DESIGN"
        assert "rerun" not in row, f"{cid} DESIGN must not set rerun"
    # Verify planted-input entries carry removed_check (BD-025 boundary-not-control).
    plants = row["plant"] if isinstance(row["plant"], list) else [{"id": row["plant"]}]
    for p in plants:
        kind = p.get("kind", row["control_kind"])
        if kind == "planted-input":
            assert p.get("removed_check", "").strip(), f"{cid} planted-input missing removed_check"

assert "GATE-TENFOLD-03" in by_id["CX-003"]["rule_ids"]
assert "GATE-TENFOLD-03" in by_id["CX-008"]["rule_ids"]
assert len(by_id["CX-007"]["plant"]) == 2

# Verify all 5 thesis fixtures present by name.
for cid, name in [
    ("CX-010", "midpoint counterexample"),
    ("CX-011", "coupled-bus fixture"),
    ("CX-012", "pre-slip aliasing fixture"),
    ("CX-013", "omitted-law fixture"),
    ("CX-015", "quantifier-order fixture"),
]:
    assert name in by_id[cid]["shortcut"].lower(), f"{cid} missing fixture name {name}"

# Verify docs/registers/COUNTEREXAMPLES.md includes CX-001..CX-015 and exact summary count.
md = md_path.read_text(encoding="utf-8")
for cid in expected_ids:
    assert f"| {cid} |" in md, f"COUNTEREXAMPLES.md missing {cid}"
assert f"Summary: {len(doc['cx'])} counterexamples." in md
PY

# 6. Verify all 10 named N00-CX unit tests and 15 per-row std_test_lint bindings exist in cx_part0_8.rs
check "named_tests_and_bindings_present" python3 -B - "${TEST_RS}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
required_named = [
    "fn catalogue_has_cx_001_to_015(",
    "fn every_registered_cx_has_a_control(",
    "fn cx012_resolves_when_instance_loads(",
    "fn cx012_plant_matches_instance(",
    "fn cx012_fixture_arithmetic(",
    "fn midpoint_arithmetic(",
    "fn late_packet_prefix_is_inconsistent(",
    "fn pruning_times_speedup_is_20_not_50(",
    "fn cx003_cx008_carry_tenfold_03(",
    "fn control_without_gate_is_a_finding(",
    "fn e2e_part0_8_controls(",
]
for sig in required_named:
    assert sig in src, f"missing named test {sig}"
for n in range(1, 16):
    prefix = f"fn cx_{n:03d}_"
    assert prefix in src, f"missing std_test_lint binding {prefix}*"
assert "issue_tested_leaf" in src, "cx_part0_8.rs must build a real Tested leaf via harness doorway"
assert "check_gate_lemma_06_weakest_input" in src, "cx_part0_8.rs must invoke GATE-LEMMA-06 check"
assert "allow(deprecated)" not in src, "cx_part0_8.rs must observe N34-07 doorway restrictions"
PY

# 7. Verify N34-07 doorway hygiene on crates/frob-conformance/src/harness.rs
check "n34_07_harness_doorway_hygiene" python3 -B - "${REPO_ROOT}/crates/frob-conformance/src/harness.rs" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
assert "ClaimProduct::tested" in src, "harness.rs must invoke ClaimProduct::tested"
assert "#![allow(deprecated)]" not in src, "harness.rs must not use inner crate-level allow(deprecated)"
for forbidden in ("proof_certified", "proof_proved", "doorway_certified", "doorway_proved"):
    assert forbidden not in src, f"harness.rs must not mention forbidden proof doorway {forbidden}"
PY

printf '\ncx_part0_8_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
test "${FAIL}" -eq 0
