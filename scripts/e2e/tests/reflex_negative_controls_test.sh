#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/reflex_negative_controls.sh (N22-CX, CX-234..CX-245, CX-513..CX-521).
# Runs locally without invoking cargo or modifying any tracked file.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/reflex_negative_controls.sh"
CX_TOML="${REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_TOML="${REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CX_MD="${REPO_ROOT}/docs/registers/COUNTEREXAMPLES.md"
GATES_TOML="${REPO_ROOT}/registries/gates.toml"
IDMAP_JSON="${REPO_ROOT}/planning/fable/beads/integration/load_state/main/idmap.json"
TEST_RS="${REPO_ROOT}/crates/frob-conformance/tests/cx_reflex.rs"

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
check_contains "header_bead" "${E2E_SCRIPT}" "bead=N22-CX"
check_contains "header_milestone" "${E2E_SCRIPT}" "milestone=M1"
check_contains "header_labels" "${E2E_SCRIPT}" "labels=reflex,registry,frob-conformance"
check_contains "header_plants" "${E2E_SCRIPT}" "plants=drop-plant,missing-bead,later-same-as,unknown-gate,unallocated-number,missed-history"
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
    "bead=N22-CX",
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
for p in ("drop-plant", "missing-bead", "later-same-as", "unknown-gate", "unallocated-number", "missed-history"):
    assert f'e2e_plant "{p}"' in arm, f'missing literal e2e_plant "{p}" in early-exit arms'
PY

# 4. Verify helper functions can be sourced without side effects and prove authentic catches
check "source_kv_field_helper" /bin/bash -c "
  set -euo pipefail
  source '${E2E_SCRIPT}'
  val=\"\$(_kv_field 'REFLEX_CX_SUMMARY entries=21 plants=21 caught=0 missed=0 never_run=21 pending=21' 'plants')\"
  test \"\${val}\" = '21'
"

test_plant_catch_proof() (
  set -euo pipefail
  target="$1"
  # shellcheck source=scripts/e2e/reflex_negative_controls.sh
  source "${target}"
  tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n22-plant-proof.XXXXXX")"
  : > "${tmp_dir}/empty.out"
  printf 'error[E0425]: cannot find value\n' > "${tmp_dir}/compile.out"
  printf 'test other_test ... FAILED\ncontrol-missed CX-234\n' > "${tmp_dir}/unrelated.out"
  printf '%s\n' 'test e2e_n22_cx_verify_and_seed ... FAILED' 'control-missed: Reflex control history reported missed control(s): CX-234:NC-0999 (missed)' > "${tmp_dir}/auth.out"

  if _plant_output_proves_catch 127 "e2e_n22_cx_verify_and_seed" "control-missed" "CX-234" "${tmp_dir}/empty.out"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n22_cx_verify_and_seed" "control-missed" "CX-234" "${tmp_dir}/compile.out"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n22_cx_verify_and_seed" "control-missed" "CX-234" "${tmp_dir}/unrelated.out"; then exit 1; fi
  if _plant_output_proves_catch 0 "e2e_n22_cx_verify_and_seed" "control-missed" "CX-234" "${tmp_dir}/auth.out"; then exit 1; fi
  _plant_output_proves_catch 101 "e2e_n22_cx_verify_and_seed" "control-missed" "CX-234" "${tmp_dir}/auth.out"
)
# shellcheck disable=SC2031
check "plant_catch_proves_authentic_libtest_diagnostic" test_plant_catch_proof "${E2E_SCRIPT}"

# Synthetic output for the reader only. Keep the real plant and gate identities
# from the catalogue. These are not seeding results or mutation receipts.
test_driver_output() (
  # shellcheck source=scripts/e2e/reflex_negative_controls.sh
  source "${REPO_ROOT}/scripts/e2e/reflex_negative_controls.sh"
  local work bad rc=0 logfile
  work="$(mktemp -d "${BIG_SCRATCH:-${TMPDIR:-/tmp}}/n22-cx-reader.XXXXXX")" || return 1
  python3 -B - "${work}" "${CX_TOML}" <<'PY' || return 1
import json, pathlib, shutil, subprocess, sys, tomllib
work, catalogue = map(pathlib.Path, sys.argv[1:])
shutil.copyfile(catalogue, work / "counterexamples.toml")
ids = {f"CX-{i}" for i in (*range(234,246), *range(513,522))}
controls, rows, gates = [], [], set()
for r in tomllib.loads(catalogue.read_text())["cx"]:
    if r["id"] not in ids:
        continue
    p, = r["plant"]
    nc = f"NC-{9000+len(rows)}"
    controls.append(f'[[control]]\nid = "{nc}"\nseed = "{r["id"]}"\ngate = {json.dumps(p["gates"])}\n')
    gates.update(p["gates"])
    state = "runnable" if len(rows) < 2 else "stale"
    latest = ("caught", "missed")[len(rows)] if len(rows) < 2 else "never-run"
    rows.append(f"REFLEX_CX_CONTROL seed={r['id']} slug={r.get('slug') or '-'} control={nc} "
                f"plant={p['id']} bead={p['id'].split(':')[0]} milestone=M1 "
                f"state={state} latest={latest} gates={','.join(p['gates'])}")
(work / "controls.toml").write_text("\n".join(controls))
(work / "control_history.ndjson").write_text("".join(json.dumps(dict(id=nc, outcome=outcome))+"\n"
    for nc, outcome in [("NC-9000", "missed"), ("NC-9000", "caught"), ("NC-9001", "missed")]))
def digest(name):
    return subprocess.check_output(["b3sum", "--no-names", work / name], text=True).strip()
ctrl = digest("controls.toml")
summary = (f"REFLEX_CX_SUMMARY entries=21 plants=21 caught=1 missed=1 never_run=19 pending=19 "
           f"gates={','.join(sorted(gates))} cx_blake3={digest('counterexamples.toml')} "
           f"ctrl1_blake3={ctrl} ctrl2_blake3={ctrl}")
text = "test e2e_n22_cx_verify_and_seed ... " + "\n".join([*rows, summary]) + "\n"
(work / "complete").write_text(text)
for label, broken in [
    ("empty", ""), ("missing", text.replace(rows[1], "")),
    ("duplicate", text.replace(rows[1], rows[0])), ("extra", text + summary),
    ("wrong-control", text.replace("control=NC-9000", "control=NC-9001")),
    ("wrong-owner", text.replace("bead=N22a-02", "bead=other")),
    ("wrong-gate", text.replace("gates=GATE-REFLEX-03", "gates=GATE-SHIELD-02", 1)),
    ("old-history", text.replace("latest=caught", "latest=missed")),
    ("wrong-total", text.replace("missed=1", "missed=0")),
    ("wrong-digest", text.replace(ctrl, "0"*64)),
]:
    assert broken != text
    (work / label).write_text(broken)
PY
  _read_reflex_controls "${work}" "${work}/complete" "${work}/summary.json" >"${work}/rows" || return 1
  python3 -B - "${work}" <<'PY' || return 1
import json, pathlib, sys
work = pathlib.Path(sys.argv[1])
summary = json.loads((work / "summary.json").read_text())
assert summary["entries"] == len(summary["controls"]) == len((work / "rows").read_text().splitlines()) == 21
assert summary["caught"] == summary["missed"] == 1
assert summary["never_run"] == summary["pending"] == 19
assert summary["controls"][0]["latest"] == "caught"
assert summary["controls"][1]["latest"] == "missed"
PY
  for bad in empty missing duplicate extra wrong-control wrong-owner wrong-gate old-history wrong-total wrong-digest; do
    if _read_reflex_controls "${work}" "${work}/${bad}" "${work}/${bad}.json" >"${work}/${bad}.out" 2>&1; then
      printf 'Incorrectly accepted %s\n' "${bad}" >&2
      return 1
    fi
    grep -Fq "${work}/${bad}:" "${work}/${bad}.out" || { cat "${work}/${bad}.out" >&2; return 1; }
  done

  # A history miss must fail the real log reducer even with a successful
  # parser. Use a separate run name and keep its logs and registry in scratch.
  _e2e_ensure_tool
  (
    export E2E_LOGS_ROOT="${work}/logs" E2E_SCRATCH_ROOT="${work}/scratch"
    e2e_init synthetic_reflex_history N22-CX
    e2e_registries_scratch
    e2e_step history "Synthetic reader test with one missed control"
    _emit_reflex_controls "${work}/rows" "${work}/summary.json"
  ) || rc=$?
  [ "${rc}" = 1 ] || { echo "expected missed history exit 1, got ${rc}" >&2; return 1; }
  logfile="${work}/logs/synthetic_reflex_history/$(cat "${work}/logs/synthetic_reflex_history/LATEST").ndjson"
  "${FROB_E2E_TOOL}" lint "${logfile}" || return 1
  python3 -B - "${logfile}" <<'PY'
import json, pathlib, sys
log = [json.loads(s) for s in pathlib.Path(sys.argv[1]).read_text().splitlines()]
events = [e for e in log if e.get("cx") and e.get("nc")]
assert len(events) == 21 and sum(e["status"] == "skip" for e in events) == 19
assert events[0]["status"] == "pass" and events[0]["observed"] == "caught"
assert events[1]["status"] == "fail" and events[1]["first_diff"]["path"] == "CX-235/NC-9001/latest"
assert log[-1]["exit"] == 1 and not log[-1]["gates_claimable"]
PY
)
check "driver_reconciles_21_controls_and_rejects_10_defects" test_driver_output

# 5. Registry structural check: CX-234..CX-245 + CX-513..CX-521 (21 plants), allocations block,
#    Round-4 Review Note #1002, CX-243 fixture 16, CX-012 same_as/plant linkage, zero CX-R22, MD parity
check "n22_cx_catalogue_allocations_and_printout" python3 -B - "${CX_TOML}" "${CX_MD}" "${GATES_TOML}" "${IDMAP_JSON}" "${ALLOC_TOML}" <<'PY'
import json, pathlib, sys, tomllib

cx_text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
md_text = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
gates_text = pathlib.Path(sys.argv[3]).read_text(encoding="utf-8")
idmap = json.loads(pathlib.Path(sys.argv[4]).read_text(encoding="utf-8"))
alloc_text = pathlib.Path(sys.argv[5]).read_text(encoding="utf-8")

cx_doc = tomllib.loads(cx_text)
gates_doc = tomllib.loads(gates_text)
alloc_doc = tomllib.loads(alloc_text)

# AC9: zero CX-R22-a..g anywhere in registries or printout
for ch in "abcdefg":
    tag = f"CX-R22-{ch}"
    assert tag not in cx_text, f"{tag} in counterexamples.toml"
    assert tag not in alloc_text, f"{tag} in allocations.toml"
    assert tag not in md_text, f"{tag} in COUNTEREXAMPLES.md"

expected_slugs = [
    "reflex-lift-resid",
    "reflex-untimely",
    "reflex-intersample",
    "reflex-privileged",
    "reflex-free-period",
    "reflex-mode-seq",
    "reflex-damp-gain",
    "reflex-held-work",
    "reflex-delay-kappa",
]

n22_blocks = [b for b in alloc_doc["block"] if b["registry"] == "cx" and b["owner"] == "N22-CX"]
assert len(n22_blocks) == 1, f"expected 1 N22-CX block, got {n22_blocks}"
blk = n22_blocks[0]
assert (blk["first"], blk["last"], blk["count"], blk["status"], blk["milestone"], blk["section"], blk["tags"]) == (
    513,
    521,
    9,
    "filled",
    "M1",
    "§22.20 to §22.25",
    expected_slugs,
), f"unexpected N22-CX block: {blk}"

by_id = {r["id"]: r for r in cx_doc["cx"]}
gate_ids = {g["id"] for g in gates_doc["gate"]}

expected_entries = [
    ("CX-234", None, "N22a-02:score_with_similarity_fit", "numbers", "", "", ["GATE-REFLEX-03"]),
    ("CX-235", None, "N22c-02:unconverged_reported_infeasible", "numbers", "", "", ["GATE-REFLEX-05"]),
    ("CX-236", None, "N22b-02:space_frame_rows_as_point_jacobian", "numbers", "", "", ["GATE-REFLEX-08"]),
    ("CX-237", None, "N22a-32:monodromy_on_fixed_subspace", "numbers", "", "", ["GATE-GAIT-01"]),
    ("CX-238", None, "N22a-34:forced_impact_order", "numbers", "", "", ["GATE-GAIT-02"]),
    ("CX-239", None, "N22b-11:payload_only_kinetic_term", "numbers", "", "", ["GATE-SHIELD-01"]),
    ("CX-240", None, "N22b-22:project_then_clip", "numbers", "", "", ["GATE-SHIELD-02"]),
    ("CX-241", None, "N22b-26:self_labelled_miss_rate", "numbers", "", "", ["GATE-SHIELD-03", "GATE-SHIELD-04"]),
    ("CX-242", None, "N22b-04:refine_by_selecting_branch", "numbers", "", "", ["GATE-REFLEX-08"]),
    ("CX-243", None, "N22b-05:fixed_base_pullback_on_floating_base", "words", "N22c-04 fixture 16", "", ["GATE-REFLEX-08"]),
    ("CX-244", None, "N22b-37:tie_under_gamma_mech", "numbers", "", "", ["GATE-REFLEX-07"]),
    ("CX-245", None, "N22a-26:planted_acceptance_request", "numbers", "", "", ["GATE-REFLEX-06"]),
    ("CX-513", "reflex-lift-resid", "N22c-23:admit_on_training_residual", "numbers", "", "", ["GATE-REFLEX-10"]),
    ("CX-514", "reflex-untimely", "N22c-27:list_untimely_assumption_as_monitored", "numbers", "", "CX-012", ["GATE-SHIELD-06"]),
    ("CX-515", "reflex-intersample", "N22c-27:drop_intersample_term", "numbers", "", "CX-012", ["GATE-SHIELD-06"]),
    ("CX-516", "reflex-privileged", "N22c-32:privileged_run_offered", "numbers", "", "", ["GATE-REFLEX-11"]),
    ("CX-517", "reflex-free-period", "N22c-36:stroboscopic_on_autonomous_loop", "numbers", "", "", ["GATE-GAIT-04"]),
    ("CX-518", "reflex-mode-seq", "N22c-41:per_mode_multiplier_test", "numbers", "", "", ["GATE-GAIT-05"]),
    ("CX-519", "reflex-damp-gain", "N22c-44:damping_gain_above_bound", "numbers", "", "", ["GATE-SHIELD-07"]),
    ("CX-520", "reflex-held-work", "N22c-45:work_as_initial_power", "numbers", "", "", ["GATE-SHIELD-07"]),
    ("CX-521", "reflex-delay-kappa", "N22c-44:undelayed_bound_on_delayed_loop", "numbers", "", "", ["GATE-SHIELD-07"]),
]

for cid, exp_slug, exp_plant, exp_plan_case, exp_supplied, exp_same_as, exp_gates in expected_entries:
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["numeric"] is True, f"{cid} numeric"
    assert row["plan_case"] == exp_plan_case, f"{cid} plan_case"
    assert row.get("case_supplied_by", "") == exp_supplied, f"{cid} case_supplied_by"
    assert row.get("same_as", "") == exp_same_as, f"{cid} same_as"
    assert row.get("slug") == exp_slug, f"{cid} slug"
    assert "rerun" not in row, f"{cid} DESIGN must not set rerun"
    plants = row["plant"]
    assert isinstance(plants, list) and len(plants) == 1, f"{cid} single plant"
    p = plants[0]
    assert p["id"] == exp_plant, f"{cid} plant id {p['id']} != {exp_plant}"
    bead, suffix = p["id"].split(":", 1)
    assert bead in idmap and suffix.strip(), f"{cid} bad plant {p['id']}"
    for g in exp_gates:
        assert g in row["rule_ids"], f"{cid} missing gate {g} in rule_ids"
        assert g in p.get("gates", []), f"{cid} missing gate {g} in plant.gates"
    for rid in row["rule_ids"]:
        if rid.startswith("GATE-") or rid.startswith("KILL-"):
            assert rid in gate_ids, f"{cid} unknown gate {rid}"
    assert f"| {cid} |" in md_text, f"COUNTEREXAMPLES.md missing {cid}"

assert by_id["CX-243"]["label"] == "DESIGN (N22c-04 fixture 16)"
assert by_id["CX-012"]["plant"] == "N22c-27:list_untimely_assumption_as_monitored"
assert by_id["CX-012"]["numeric"] is False
assert f"Summary: {len(cx_doc['cx'])} counterexamples." in md_text
PY

# 6. Verify all named unit tests, 21 CX bindings, zero CX-R22, and zero provisional-tag fn names in cx_reflex.rs
check "named_tests_bindings_and_no_provisional_tag_fn" python3 -B - "${TEST_RS}" <<'PY'
import pathlib, re, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
for ch in "abcdefg":
    assert f"CX-R22-{ch}" not in src, f"draft name CX-R22-{ch} leaked into cx_reflex.rs"
required = [
    "fn cx234_scale_fit_scores_zero(",
    "fn cx235_certificate_exact(",
    "fn cx236_point_vs_space_rows(",
    "fn cx237_restricted_vs_full(",
    "fn cx238_bar(",
    "fn cx239_reflected_mass(",
    "fn cx240_projection(",
    "fn cx243_floor_reaction(",
    "fn cx245_episode_count(",
    "fn cx_513_abs_lift(",
    "fn cx_514_untimely_cart(",
    "fn cx_515_intersample_cart(",
    "fn cx_516_privileged_cart(",
    "fn cx_517_free_period_trivial_multiplier(",
    "fn cx_518_mode_seq_product(",
    "fn cx_519_damp_gain_slider(",
    "fn cx_520_held_work_slider(",
    "fn cx_521_delay_kappa_radius(",
    "fn registry_entries_complete(",
    "fn e2e_n22_cx_verify_and_seed(",
]
for sig in required:
    assert sig in src, f"missing named test {sig}"
for num in (*range(234, 246), *range(513, 522)):
    assert f"fn cx_{num}_" in src, f"missing std_test_lint binding fn cx_{num}_*"
tags = [
    "reflex_lift_resid",
    "reflex_untimely",
    "reflex_intersample",
    "reflex_privileged",
    "reflex_free_period",
    "reflex_mode_seq",
    "reflex_damp_gain",
    "reflex_held_work",
    "reflex_delay_kappa",
]
for m in re.finditer(r"\bfn\s+([A-Za-z0-9_]+)\s*\(", src):
    fn_name = m.group(1).lower()
    for t in tags:
        assert t not in fn_name, f"provisional tag {t} leaked into fn name {fn_name}"
PY

printf '\nreflex_negative_controls_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
test "${FAIL}" -eq 0
