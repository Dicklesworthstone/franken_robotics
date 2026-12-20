#!/usr/bin/env bash
# e2e: bead=N10a-05 milestone=M1 labels=frob-conformance,gate,gauntlet,m1,registry,solid,spine,test gates=GATE-GAUNT-01,GATE-GAUNT-03 seed=0 timeout_s=600 needs=cpu plants=conservation-no-relation,uncaught-statement-control,relation-no-mutation,cx-no-control,control-no-gate,forbids-shortcut-no-cx,renumbered-cx,pinned-mr-c01-removed,cx-023-control-removed
#
# End-to-end verification of Doctrine D-4 (statements -> tests & metamorphic relations)
# and D-9 (counterexamples -> permanent negative controls & four exact examples)
# (N10a-05, §9 D-4, §9 D-9, GATE-GAUNT-01, GATE-GAUNT-03):
#
#   1. clean-d4-d9       Run `cargo test -p frob-conformance --test g0_doctrine -- d4 d9`
#                        on the committed tree and log the per-construction coverage report.
#   2. planted-defects   Plant all 7 defects in isolated scratch trees read through
#                        FROB_LINT_ROOT, each made due at/before FROB_MILESTONE so the
#                        grace rule cannot hide it, and verify each fails authentically.
#   3. grace-rule-plants Plant the 2 grace-rule controls (pinned MR-C01 removed; CX-023
#                        control removed) and verify each fails naming its identifier.
#   4. summary           Verify live registries unchanged and emit metrics + evidence JSON
#                        with gates GATE-GAUNT-01 and GATE-GAUNT-03.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_kv_field() {
  local line="$1" key="$2" tok
  for tok in ${line}; do
    case "${tok}" in
      "${key}="*)
        printf '%s' "${tok#*=}"
        return 0
        ;;
    esac
  done
  return 1
}

_combined_output_file() {
  local dest="$1"
  : > "${dest}"
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}" >> "${dest}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}" >> "${dest}"
  fi
}

_plant_output_proves_catch() {
  local exit_code="$1" driver_fn="$2" expected_diag="$3" expected_subject="$4" out_file="$5"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${driver_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  grep -Fq "${expected_subject}" "${out_file}" || return 1
  return 0
}

_make_scratch_tree() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/tree_${label}"
  mkdir -p "${dst}/crates/frob-conformance/registry" \
    "${dst}/crates/frob-core/src" \
    "${dst}/docs/math" \
    "${dst}/registries"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  if [ -f "${E2E_REPO_ROOT}/rust-toolchain.toml" ]; then
    cp "${E2E_REPO_ROOT}/rust-toolchain.toml" "${dst}/rust-toolchain.toml"
  fi
  for _rel in \
    crates/frob-conformance/registry/constructions.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/relations.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/seed_map.toml \
    crates/frob-conformance/registry/seed_findings.toml \
    registries/gates.toml \
    registries/decisions.toml; do
    if [ -f "${E2E_REPO_ROOT}/${_rel}" ]; then
      cp "${E2E_REPO_ROOT}/${_rel}" "${dst}/${_rel}"
    fi
  done
  cp -R "${E2E_REPO_ROOT}/docs/math/." "${dst}/docs/math/"
  printf '%s' "${dst}"
}

_apply_plant_python() {
  local tree="$1" mode="$2"
  python3 -B - "${tree}" "${mode}" <<'PY'
import pathlib, re, sys

root = pathlib.Path(sys.argv[1])
mode = sys.argv[2]

cons_p = root / "crates/frob-conformance/registry/constructions.toml"
ctrl_p = root / "crates/frob-conformance/registry/controls.toml"
rel_p = root / "crates/frob-conformance/registry/relations.toml"
cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
gates_p = root / "registries/gates.toml"
dec_p = root / "registries/decisions.toml"

def replace_table_block(text: str, table: str, key: str, fn):
    hdr = rf"^\[\[{table}\]\]"
    parts = re.split(rf"(?m)(?=^\[\[{table}\]\])", text)
    changed = False
    out = []
    for part in parts:
        if part.startswith(f"[[{table}]]") and re.search(rf'(?m)^id\s*=\s*"{re.escape(key)}"\s*$', part):
            out.append(fn(part))
            changed = True
        else:
            out.append(part)
    if not changed:
        raise SystemExit(f"block [[{table}]] id={key} not found")
    return "".join(out)

def add_m0_gate(gate_id: str):
    gt = gates_p.read_text(encoding="utf-8")
    gt += (
        f'\n[[gate]]\nid = "{gate_id}"\nclaim = "known-answer"\nclaim_id = "{gate_id}"\n'
        f'section = "10"\nthreshold = "synthetic"\nmilestone = "M0"\ntier = ["G0:host"]\n'
        f'controls = ["NC-0465"]\n\n[[gate.part]]\nmilestone = "M0"\nstatus = "not-run"\n'
        f'measured = ""\nevidence = []\nrecorded = {{ date = "", session = "", implemented_by = "" }}\n'
    )
    gates_p.write_text(gt, encoding="utf-8")

def bind_construction_m0(cons_id: str, gate_id: str):
    add_m0_gate(gate_id)
    ct = cons_p.read_text(encoding="utf-8")
    ct = replace_table_block(
        ct, "construction", cons_id,
        lambda blk: re.sub(r'(?m)^gates\s*=\s*\[.*?\]', f'gates = ["{gate_id}"]', blk, count=1),
    )
    cons_p.write_text(ct, encoding="utf-8")

if mode == "conservation-no-relation":
    bind_construction_m0("C-05", "GATE-SYN-D4-C05")
    rt = rel_p.read_text(encoding="utf-8")
    rt = replace_table_block(rt, "relation", "MR-C05", lambda _blk: "")
    rel_p.write_text(rt, encoding="utf-8")
elif mode == "uncaught-statement-control":
    bind_construction_m0("C-01", "GATE-SYN-D4-C01")
    # NC-0465 (C-01.S1) has no caught=true; ensure explicit caught=false.
    txt = ctrl_p.read_text(encoding="utf-8")
    def _uncaught(blk):
        blk = re.sub(r'(?m)^last_seen\s*=.*\n', '', blk)
        return blk.rstrip() + '\nlast_seen = { caught = false, session = "plant", date = "2026-12-19" }\n\n'
    ctrl_p.write_text(replace_table_block(txt, "control", "NC-0465", _uncaught), encoding="utf-8")
elif mode == "relation-no-mutation":
    rt = rel_p.read_text(encoding="utf-8")
    def _drop_mut(blk):
        blk = re.sub(r'(?m)^mutation\s*=.*$', 'mutation = []', blk, count=1)
        blk = re.sub(r'(?m)^due\s*=\s*"M\d+"', 'due = "M0"', blk, count=1)
        return blk
    rel_p.write_text(replace_table_block(rt, "relation", "MR-C01", _drop_mut), encoding="utf-8")
elif mode == "cx-no-control":
    bind_construction_m0("C-04", "GATE-SYN-D9-C04")
elif mode == "control-no-gate":
    txt = ctrl_p.read_text(encoding="utf-8")
    txt += (
        '\n[[control]]\nid = "NC-9999"\nseed = "GATE-GAUNT-01"\ngate = []\n'
        'kind = "planted-input"\ntarget = "frob-conformance::doctrine::d4_d9"\n'
        'defect = "planted control with empty gate"\nexpect = "fails d9.control-without-gate"\n'
        'fixture = "fixtures/gauntlet/v0_empty_controls.toml"\ndue = "M0"\nstate = "runnable"\n'
    )
    ctrl_p.write_text(txt, encoding="utf-8")
elif mode == "forbids-shortcut-no-cx":
    dt = dec_p.read_text(encoding="utf-8")
    dt += (
        '\n[[decision]]\nid = "ADR-PLANT-SHORTCUT"\ndoc = "docs/adr/ADR-PLANT-SHORTCUT.md"\n'
        'status = "accepted"\ntags = ["forbids-shortcut"]\nenforcement = ["GATE-GAUNT-01"]\n'
    )
    dec_p.write_text(dt, encoding="utf-8")
elif mode == "renumbered-cx":
    txt = cx_p.read_text(encoding="utf-8")
    def _repurpose(blk):
        return re.sub(
            r'(?m)^shortcut\s*=\s*".*"$',
            'shortcut = "Planted repurposed shortcut overwriting CX-023"',
            blk,
            count=1,
        )
    cx_p.write_text(replace_table_block(txt, "cx", "CX-023", _repurpose), encoding="utf-8")
elif mode == "pinned-mr-c01-removed":
    rt = rel_p.read_text(encoding="utf-8")
    rt = replace_table_block(rt, "relation", "MR-C01", lambda _blk: "")
    rel_p.write_text(rt, encoding="utf-8")
elif mode == "cx-023-control-removed":
    bind_construction_m0("C-04", "GATE-SYN-D9-CX023")
else:
    raise SystemExit(f"unknown plant mode: {mode}")
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

INIT_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    *)
      INIT_ARGS=("${INIT_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

e2e_init "doctrine_structure" "N10a-05" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-03"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(
  cargo test
  --manifest-path "${E2E_REPO_ROOT}/Cargo.toml"
  --offline
  -j 1
  --config profile.dev.debug=0
  --config profile.test.debug=0
  -p frob-conformance
  --test g0_doctrine
)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N10a-05 milestone=M1 seed=%s gates=GATE-GAUNT-01,GATE-GAUNT-03\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (clean-d4-d9): %s -- d4 d9 --nocapture --test-threads=1\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (planted-defects): 7 scratch-tree defects via FROB_LINT_ROOT\n'
  printf '[dry-run] step 3 (grace-rule-plants): pinned-mr-c01-removed, cx-023-control-removed\n'
  printf '[dry-run] step 4 (summary): verify live registers unchanged and emit coverage metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir doctrine-structure)}"

DRIVER_FN="doctrine_structure_tests::d4_d9_committed_structure_and_coverage"

_invoke_plant_driver() {
  local _pname="$1" _step_prefix="$2" _tree="$3"
  local _ms="M0" _pinned_ov="" _base_cx=""
  case "${_pname}" in
    conservation-no-relation) _ms="M2" ;;
    pinned-mr-c01-removed) _pinned_ov="MR-C01=M0" ;;
    renumbered-cx) _base_cx="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml" ;;
  esac
  local _rdir="${E2E_WORK_DIR}/receipts_${_step_prefix}_${_pname}"
  mkdir -p "${_rdir}"
  _in_workspace e2e_cmd --name "${_step_prefix}_${_pname}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_LINT_ROOT="${_tree}" \
      FROB_MILESTONE="${_ms}" \
      FROB_D4_PINNED_DUE="${_pinned_ov}" \
      FROB_D4_D9_BASELINE_CX="${_base_cx}" \
      FROB_GAUNTLET_RECEIPTS_DIR="${_rdir}" \
    "${CARGO_CONF[@]}" -- --exact --nocapture "${DRIVER_FN}" || true
}

# Early-exit `--verify-plants` arms (run before Step 1 so `frob-e2e lint` stays 0).
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _pdiag="$3" _psubj="$4"
  e2e_step "plant-${_pname}" "Verify D-4/D-9 plant ${_pname} is rejected on scratch copy (${_pgate})"
  local _tree
  _tree="$(_make_scratch_tree "arm_${_pname}")"
  _apply_plant_python "${_tree}" "${_pname}"
  _invoke_plant_driver "${_pname}" "arm" "${_tree}"
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${_pname}:doctrine_check_exit" "0" "0" --gate "${_pgate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${DRIVER_FN}" "${_pdiag}" "${_psubj}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:doctrine_check_rejected" "rejected:${_pdiag}:${_psubj}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "conservation-no-relation"; then _run_plant_arm "conservation-no-relation" "GATE-GAUNT-03" "d4.structure-missing-relation" "C-05"; fi
if e2e_plant "uncaught-statement-control"; then _run_plant_arm "uncaught-statement-control" "GATE-GAUNT-01" "d4.statement-control-uncaught" "C-01.S1"; fi
if e2e_plant "relation-no-mutation"; then _run_plant_arm "relation-no-mutation" "GATE-GAUNT-03" "d4.relation-missing-mutation" "MR-C01"; fi
if e2e_plant "cx-no-control"; then _run_plant_arm "cx-no-control" "GATE-GAUNT-01" "d9.counterexample-without-control" "CX-023"; fi
if e2e_plant "control-no-gate"; then _run_plant_arm "control-no-gate" "GATE-GAUNT-01" "d9.control-without-gate" "NC-9999"; fi
if e2e_plant "forbids-shortcut-no-cx"; then _run_plant_arm "forbids-shortcut-no-cx" "GATE-GAUNT-01" "d9.forbids-shortcut-missing-cx" "ADR-PLANT-SHORTCUT"; fi
if e2e_plant "renumbered-cx"; then _run_plant_arm "renumbered-cx" "GATE-GAUNT-01" "d9.renumbered-cx" "CX-023"; fi
if e2e_plant "pinned-mr-c01-removed"; then _run_plant_arm "pinned-mr-c01-removed" "GATE-GAUNT-03" "d4.pinned-relation-missing" "MR-C01"; fi
if e2e_plant "cx-023-control-removed"; then _run_plant_arm "cx-023-control-removed" "GATE-GAUNT-01" "d9.counterexample-without-control" "CX-023"; fi

CONS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/constructions.toml"
REL_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/relations.toml"
CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CTRL_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
DEC_LIVE="${E2E_REPO_ROOT}/registries/decisions.toml"

_cons_start="$(_file_digest "${CONS_LIVE}")"
_rel_start="$(_file_digest "${REL_LIVE}")"
_cx_start="$(_file_digest "${CX_LIVE}")"
_ctrl_start="$(_file_digest "${CTRL_LIVE}")"
_dec_start="$(_file_digest "${DEC_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: Run `g0_doctrine -- d4 d9` on committed registries
# ---------------------------------------------------------------------------
e2e_step "clean-d4-d9" "Run frob-conformance g0_doctrine -- d4 d9 on committed registries"
RECEIPTS_CLEAN="${E2E_WORK_DIR}/receipts_clean"
mkdir -p "${RECEIPTS_CLEAN}"
_in_workspace e2e_cmd --name "g0_doctrine_d4_d9" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_LINT_ROOT="${E2E_REPO_ROOT}" FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_CLEAN}" \
  "${CARGO_CONF[@]}" -- d4 d9 --nocapture --test-threads=1
e2e_assert_eq "g0_doctrine_d4_d9_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_clean_out="${E2E_WORK_DIR}/clean_d4_d9.combined.out"
_combined_output_file "${_clean_out}"
_summary_seen=0
_d4_fail=0
_d9_fail=0
_tot_stmts=0
_tot_tests=0
_tot_rels=0
_tot_rels_pend=0
_tot_cx=0
_tot_cx_ctrl=0
_row_lines=0
while IFS= read -r _line; do
  case "${_line}" in
    *"D4D9_SUMMARY "*)
      _line="D4D9_SUMMARY ${_line#*D4D9_SUMMARY }"
      _summary_seen=1
      _d4_fail="$(_kv_field "${_line}" "d4_failing" || echo 99)"
      _d9_fail="$(_kv_field "${_line}" "d9_failing" || echo 99)"
      _tot_stmts="$(_kv_field "${_line}" "statements" || echo 0)"
      _tot_tests="$(_kv_field "${_line}" "tests" || echo 0)"
      _tot_rels="$(_kv_field "${_line}" "relations_present" || echo 0)"
      _tot_rels_pend="$(_kv_field "${_line}" "relations_pending" || echo 0)"
      _tot_cx="$(_kv_field "${_line}" "cx_entries" || echo 0)"
      _tot_cx_ctrl="$(_kv_field "${_line}" "cx_controls" || echo 0)"
      ;;
    *"D4D9_ROW "*)
      _row_lines=$((_row_lines + 1))
      ;;
  esac
done < "${_clean_out}"

e2e_assert_eq "d4d9_summary_present" "${_summary_seen}" "1" --gate "GATE-GAUNT-01"
e2e_assert_eq "d4_failing_zero" "${_d4_fail}" "0" --gate "GATE-GAUNT-03"
e2e_assert_eq "d9_failing_zero" "${_d9_fail}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: Seven planted defects in isolated scratch copies (`FROB_LINT_ROOT`)
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify all seven D-4/D-9 planted defects are rejected on scratch trees"
for _pdef in \
  "conservation-no-relation|GATE-GAUNT-03|d4.structure-missing-relation|C-05" \
  "uncaught-statement-control|GATE-GAUNT-01|d4.statement-control-uncaught|C-01.S1" \
  "relation-no-mutation|GATE-GAUNT-03|d4.relation-missing-mutation|MR-C01" \
  "cx-no-control|GATE-GAUNT-01|d9.counterexample-without-control|CX-023" \
  "control-no-gate|GATE-GAUNT-01|d9.control-without-gate|NC-9999" \
  "forbids-shortcut-no-cx|GATE-GAUNT-01|d9.forbids-shortcut-missing-cx|ADR-PLANT-SHORTCUT" \
  "renumbered-cx|GATE-GAUNT-01|d9.renumbered-cx|CX-023"; do
  IFS='|' read -r _pname _pgate _pdiag _psubj <<EOF
${_pdef}
EOF
  _tree="$(_make_scratch_tree "s2_${_pname}")"
  _apply_plant_python "${_tree}" "${_pname}"
  _invoke_plant_driver "${_pname}" "step2" "${_tree}"
  e2e_assert_libtest_control "${_pname}" "${_pgate}" --exact "${DRIVER_FN}"
  _pout="${E2E_WORK_DIR}/step2_${_pname}.combined.out"
  _combined_output_file "${_pout}"
  _pauth=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${DRIVER_FN}" "${_pdiag}" "${_psubj}" "${_pout}"; then
    _pauth=1
  fi
  e2e_assert_eq "plant_${_pname}_authentic_catch" "${_pauth}" "1" --gate "${_pgate}"
done

# ---------------------------------------------------------------------------
# Step 3: Two grace-rule plants (MR-C01 removed; CX-023 control removed)
# ---------------------------------------------------------------------------
e2e_step "grace-rule-plants" "Verify pinned MR-C01 removal and CX-023 control removal are caught"
for _pdef in \
  "pinned-mr-c01-removed|GATE-GAUNT-03|d4.pinned-relation-missing|MR-C01" \
  "cx-023-control-removed|GATE-GAUNT-01|d9.counterexample-without-control|CX-023"; do
  IFS='|' read -r _pname _pgate _pdiag _psubj <<EOF
${_pdef}
EOF
  _tree="$(_make_scratch_tree "s3_${_pname}")"
  _apply_plant_python "${_tree}" "${_pname}"
  _invoke_plant_driver "${_pname}" "step3" "${_tree}"
  e2e_assert_libtest_control "${_pname}" "${_pgate}" --exact "${DRIVER_FN}"
  _pout="${E2E_WORK_DIR}/step3_${_pname}.combined.out"
  _combined_output_file "${_pout}"
  _pauth=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${DRIVER_FN}" "${_pdiag}" "${_psubj}" "${_pout}"; then
    _pauth=1
  fi
  e2e_assert_eq "plant_${_pname}_authentic_catch" "${_pauth}" "1" --gate "${_pgate}"
done

# ---------------------------------------------------------------------------
# Step 4: Verify live registries unchanged and emit coverage metrics + JSON
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify committed registries byte-unchanged and emit D-4/D-9 coverage metrics"
e2e_assert_digest_eq "constructions_toml_unchanged" "${_cons_start}" "$(_file_digest "${CONS_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "relations_toml_unchanged" "${_rel_start}" "$(_file_digest "${REL_LIVE}")" --gate "GATE-GAUNT-03"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_start}" "$(_file_digest "${CX_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_toml_unchanged" "${_ctrl_start}" "$(_file_digest "${CTRL_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "decisions_toml_unchanged" "${_dec_start}" "$(_file_digest "${DEC_LIVE}")" --gate "GATE-GAUNT-01"

e2e_metric "statements" "${_tot_stmts}" "statements" ">=" "1" --gate "GATE-GAUNT-03"
e2e_metric "tests_resolved" "${_tot_tests}" "tests" ">=" "1" --gate "GATE-GAUNT-03"
e2e_metric "relations_present" "${_tot_rels}" "relations" ">=" "0" --gate "GATE-GAUNT-03"
e2e_metric "relations_pending" "${_tot_rels_pend}" "relations" ">=" "0" --gate "GATE-GAUNT-03"
e2e_metric "cx_entries" "${_tot_cx}" "counterexamples" ">=" "1" --gate "GATE-GAUNT-01"
e2e_metric "cx_controls" "${_tot_cx_ctrl}" "controls" ">=" "0" --gate "GATE-GAUNT-01"
e2e_metric "constructions_reported" "${_row_lines}" "constructions" ">=" "1" --gate "GATE-GAUNT-01"

_evidence_json="${E2E_ARTIFACTS_DIR}/doctrine_structure_summary.json"
python3 -B - "${_evidence_json}" "${_tot_stmts}" "${_tot_tests}" "${_tot_rels}" "${_tot_rels_pend}" "${_tot_cx}" "${_tot_cx_ctrl}" "${_row_lines}" <<'PY'
import json, pathlib, sys
doc = {
    "bead": "N10a-05",
    "claim": "known-answer",
    "class": "Tested",
    "tier": "G0:host",
    "determinism": "D0",
    "seed": 0,
    "statements": int(sys.argv[2]),
    "tests_resolved": int(sys.argv[3]),
    "relations_present": int(sys.argv[4]),
    "relations_pending": int(sys.argv[5]),
    "cx_entries": int(sys.argv[6]),
    "cx_controls": int(sys.argv[7]),
    "constructions_reported": int(sys.argv[8]),
    "plants_verified": 9,
    "gates": ["GATE-GAUNT-01", "GATE-GAUNT-03"],
}
pathlib.Path(sys.argv[1]).write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "summary_evidence_json" "${_evidence_json}" --gate "GATE-GAUNT-01"
printf 'summary: bead=N10a-05 statements=%s tests=%s rels=%s rels_pending=%s cx=%s gates=GATE-GAUNT-01,GATE-GAUNT-03\n' \
  "${_tot_stmts}" "${_tot_tests}" "${_tot_rels}" "${_tot_rels_pend}" "${_tot_cx}"
