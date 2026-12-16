#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/cx_perf.sh (N36-CX, CX-374..CX-383).
# Runs locally without invoking cargo or modifying any tracked file.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/cx_perf.sh"
CX_TOML="${REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CX_MD="${REPO_ROOT}/docs/registers/COUNTEREXAMPLES.md"
GATES_TOML="${REPO_ROOT}/registries/gates.toml"
IDMAP_JSON="${REPO_ROOT}/planning/fable/beads/integration/load_state/main/idmap.json"
TEST_RS="${REPO_ROOT}/crates/frob-conformance/tests/counterexamples_perf.rs"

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
check_contains "header_bead" "${E2E_SCRIPT}" "bead=N36-CX"
check_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M0"
check_contains "header_labels" "${E2E_SCRIPT}" "labels=spark,registry"
check_contains "header_gates" "${E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-SPARK-19,GATE-TENFOLD-09,GATE-FID-07"
check_contains "header_plants" "${E2E_SCRIPT}" "plants=drop-plant,private-field,digit-changed,missing-due-test"
check_contains "uses_frob_target_dir" "${E2E_SCRIPT}" "frob_target_dir"
check_contains "uses_disk_preflight" "${E2E_SCRIPT}" "frob_disk_preflight"
check_not_contains "no_record_gate" "${E2E_SCRIPT}" "record_gate"
check_not_contains "no_rm_rf" "${E2E_SCRIPT}" "rm -rf"
check_not_contains "no_abs_cargo" "${E2E_SCRIPT}" "/cargo"
check "no_private_perf_toml" test ! -e "${REPO_ROOT}/crates/frob-conformance/registry/counterexamples/perf.toml"

# 2. Dry-run mode exits 77 and supports --milestone <m>
_dry_out=""
_dry_rc=0
_dry_out="$(/bin/bash "${E2E_SCRIPT}" --milestone M2 --dry-run 2>&1)" || _dry_rc=$?
check "dry_run_exits_77" test "${_dry_rc}" -eq 77
check "dry_run_prints_steps_and_milestone" python3 -B - "${_dry_out}" <<'PY'
import sys
out = sys.argv[1]
for tok in (
    "bead=N36-CX",
    "milestone=M2",
    "step 1 (catalogue-tests)",
    "step 2 (seed-and-join)",
    "step 3 (landed-variants)",
    "step 4 (planted-defects)",
    "step 5 (summary)",
):
    if tok not in out:
        raise SystemExit(f"missing {tok!r} in dry-run output:\n{out}")
PY

# 3. Verify isolated early-exit `--verify-plants` arms precede Step 1, check literal e2e_plant "<name>", and exit 0
check "verify_plants_arms_isolated" python3 -B - "${E2E_SCRIPT}" <<'PY'
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
plant_pos = text.find('_run_plant_arm()')
step1_pos = text.find('e2e_step "catalogue-tests"')
assert plant_pos != -1 and step1_pos != -1 and plant_pos < step1_pos, "plant arms must precede Step 1"
arm = text[plant_pos:step1_pos]
assert 'e2e_assert_eq "${_pname}:registry_check_exit"' in arm, "plant assert must carry active plant name"
assert 'exit 0' in arm, "plant arm must exit 0 cleanly for _e2e_finish"
for p in ("drop-plant", "private-field", "digit-changed", "missing-due-test"):
    assert f'e2e_plant "{p}"' in arm, f"missing literal e2e_plant \"{p}\" in early-exit arms"
PY

# 4. Verify helper functions can be sourced without side effects
check "source_kv_field_helper" /bin/bash -c "
  set -euo pipefail
  source '${E2E_SCRIPT}'
  val=\"\$(_kv_field 'PERF_CX_SUMMARY rows=10 landed=2 not_yet=8' 'rows')\"
  test \"\${val}\" = '10'
"

# 5. Registry structural check: CX-374..CX-383 schema, plants, gates, kill gate, beads, MD parity
check "n36_cx_catalogue_and_printout" python3 -B - "${CX_TOML}" "${CX_MD}" "${GATES_TOML}" "${IDMAP_JSON}" <<'PY'
import json, pathlib, sys, tomllib

cx_doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
md_text = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
gates_doc = tomllib.loads(pathlib.Path(sys.argv[3]).read_text(encoding="utf-8"))
idmap = json.loads(pathlib.Path(sys.argv[4]).read_text(encoding="utf-8"))

by_id = {r["id"]: r for r in cx_doc["cx"]}
gate_ids = {g["id"] for g in gates_doc["gate"] if g.get("kind") != "kill"}
kill_ids = {g["id"] for g in gates_doc["gate"] if g.get("kind") == "kill"}

expected_plants = {
    "CX-374": ("N36-03:units-without-decimation", "mutation"),
    "CX-375": ("N36-05:phase-ceiling-below-goal", "planted-input"),
    "CX-376": ("N36-05:pruning-times-speedup", "mutation"),
    "CX-377": ("N36-05:family-batch-no-switch-cost", "planted-input"),
    "CX-378": ("N36-05:ceiling-recorded-after", "mutation"),
    "CX-379": ("N36-09:late-two-card-prediction", "planted-input"),
    "CX-380": ("N36-08:mean-of-shard-means", "mutation"),
    "CX-381": ("BD-219:per-world-bytes-only", "mutation"),
    "CX-382": ("N36-18:unmeasured-bandwidth-ceiling", "planted-input"),
    "CX-383": ("N36p1-02:full-referee-coverage-claim", "planted-input"),
}

for cid, (pid, kind) in expected_plants.items():
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["numeric"] is True
    assert row["plan_case"] == "numbers"
    assert row.get("same_as", "") == ""
    assert row["label"] == "DESIGN"
    assert "rerun" not in row
    assert row["control_kind"] == kind
    plants = row["plant"]
    assert isinstance(plants, list) and len(plants) == 1
    p = plants[0]
    assert p["id"] == pid, f"{cid} expected {pid}, got {p['id']}"
    bead = pid.split(":", 1)[0]
    assert bead in idmap, f"{cid} planting bead {bead} missing from idmap"
    for g in p["gates"]:
        assert g in gate_ids, f"{cid} unknown gate {g}"
    for rid in row["rule_ids"]:
        if rid.startswith("GATE-"):
            assert rid in gate_ids, f"{cid} unknown rule gate {rid}"
        elif rid.startswith("KILL-"):
            assert rid in kill_ids, f"{cid} unknown kill gate {rid}"
    if kind == "planted-input":
        assert p.get("removed_check", "").strip(), f"{cid} planted-input missing removed_check"
    assert f"| {cid} |" in md_text, f"COUNTEREXAMPLES.md missing {cid}"

assert "KILL-SHARD" in by_id["CX-379"]["rule_ids"]
assert "575.7" in by_id["CX-378"]["case"] and "842.8" in by_id["CX-378"]["case"]
assert f"Summary: {len(cx_doc['cx'])} counterexamples." in md_text
PY

# 6. Verify all 10 named unit tests, 10 CX bindings, and no duplicate general_bound in counterexamples_perf.rs
check "named_tests_and_bindings_present" python3 -B - "${TEST_RS}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
required = [
    "fn rows_374_to_383_present(",
    "fn every_entry_has_plant_and_gate(",
    "fn every_row_has_test_owner_and_due(",
    "fn named_tests_exist(",
    "fn not_yet_listed_until_due(",
    "fn schema_fields_only(",
    "fn gates_resolve(",
    "fn numbers_reproduce(",
    "fn planted_variants_are_rejected(",
    "fn argument_guards(",
    "fn e2e_n36_cx_verify_and_seed(",
]
for sig in required:
    assert sig in src, f"missing named test {sig}"
for num in range(374, 384):
    assert f"fn cx_{num}_" in src, f"missing std_test_lint binding fn cx_{num}_*"
assert "fn general_bound(" not in src, "must not duplicate general_bound"
PY

printf '\ncx_perf_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
test "${FAIL}" -eq 0
