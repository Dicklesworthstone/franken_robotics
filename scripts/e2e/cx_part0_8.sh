#!/usr/bin/env bash
# e2e: bead=N00-CX milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-01 seed=0 timeout_s=600 needs=cpu plants=cx007-no-gate
#
# End-to-end verification of counterexample catalogue entries CX-001 to CX-015
# seeded as negative controls (N00-CX, Appendix N.1-N.5, N.35, GATE-GAUNT-01, PO-GAUNT-03):
#
#   1. unit-tests      Run `cargo test -p frob-conformance --test cx_part0_8` covering all
#                      10 named unit tests and all 15 CX-001..CX-015 registry bindings.
#   2. controls-run    Seed an isolated scratch copy twice (verifying D0 idempotency),
#                      run every built M0 control against clean vs planted input/mutant,
#                      log each remaining obligation (derived from pilots.toml + CX-012)
#                      with its supplier and owing bead, and log later-milestone controls
#                      honestly as `not yet` (neither run nor counted as caught).
#   3. self-control    Verify N00-CX's own negative control (PO-GAUNT-03): stripping all
#                      resolvable gates from CX-007 is caught as a `rule-without-gate`
#                      finding in `seed_findings.toml` (never silently dropped).
#   4. summary         Confirm live checkout `counterexamples.toml` and `controls.toml`
#                      are unchanged, emit run/caught/not-yet/obligation metrics on
#                      GATE-GAUNT-01, and write evidence JSON.
#
# Never mutates the live checkout or records gate verdicts (STD-E2E).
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

# Prove a plant driver failure was an authentic libtest catch (exit 101,
# named test FAILED, and intended CX-007 rule-without-gate diagnostic present)
# rather than exit 127, compile/RCH failure, or an unrelated test panic.
_plant_output_proves_catch() {
  local exit_code="$1" test_fn="$2" expected_diag="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${test_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  return 0
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_kv_field() {
  local line="$1" key="$2"
  local tok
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

e2e_init "cx_part0_8" "N00-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
CARGO_CORE=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-core --lib)
CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
PILOTS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N00-CX seed=%s gate=GATE-GAUNT-01\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (unit-tests): %s --test cx_part0_8\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (controls-run): %s --test cx_part0_8 -- --ignored --exact --nocapture e2e_part0_8_controls\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (self-control): plant cx007-no-gate -> caught as rule-without-gate finding (PO-GAUNT-03, GATE-GAUNT-01)\n'
  printf '[dry-run] step 4 (summary): verify live registries unchanged and emit run/caught/not-yet/obligation summary\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir cx-part0-8)}"

CX007_EXPECTED_DIAG="cx007-no-gate caught: CX-007 rule-without-gate (2 findings, 0 seeded controls)"

# Early-exit `--verify-plants` arm (runs before Step 1 emits passing asserts on GATE-GAUNT-01
# so `frob-e2e lint` stays 0 and every failed assert's name carries the active plant name;
# requires exit 101 + named libtest FAILED + exact CX-007 rule-without-gate diagnostic,
# failing closed with harness_driver_execution_error + exit 2 on launch/build/unrelated errors).
if e2e_plant "cx007-no-gate"; then
  e2e_step "plant-cx007-no-gate" "Verify CX-007 without a gate produces a rule-without-gate finding (PO-GAUNT-03, GATE-GAUNT-01)"
  _in_workspace e2e_cmd --name "cx007-no-gate:seed_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_CX_PART0_8_PLANT="cx007-no-gate" \
    "${CARGO_CONF[@]}" --test cx_part0_8 -- --ignored --exact --nocapture e2e_part0_8_controls
  _plant_out="${E2E_WORK_DIR}/plant_cx007_no_gate.combined.out"
  _combined_output_file "${_plant_out}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "cx007-no-gate:zero_findings" "0" "0" --gate "GATE-GAUNT-01"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_part0_8_controls" "${CX007_EXPECTED_DIAG}" "${_plant_out}"; then
    e2e_assert_eq "cx007-no-gate:rule_without_gate" "rejected:${CX007_EXPECTED_DIAG}" "accepted" --gate "GATE-GAUNT-01"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "GATE-GAUNT-01"
  exit 2
fi

_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_controls_digest_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: unit-tests — run all 10 named N00-CX unit tests and 15 CX bindings
# ---------------------------------------------------------------------------
e2e_step "unit-tests" "Run frob-conformance cx_part0_8 unit tests (CX-001..CX-015)"
_in_workspace e2e_cmd --name "cx_part0_8_unit" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cx_part0_8 -- --nocapture
e2e_assert_eq "cx_part0_8_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: controls-run — seed scratch tree and evaluate built M0 controls
# ---------------------------------------------------------------------------
e2e_step "controls-run" "Seed isolated scratch registry and evaluate Part 0-8 controls, obligations, and not-yet rows"
_in_workspace e2e_cmd --name "cx_part0_8_controls" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cx_part0_8 -- --ignored --exact --nocapture e2e_part0_8_controls
e2e_assert_eq "cx_part0_8_controls_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_ctrl_out="${E2E_WORK_DIR}/part0_8_controls.out"
cp "${E2E_LAST_STDOUT}" "${_ctrl_out}"

_controls_run=0
_controls_caught=0
_controls_not_yet=0
_controls_obligations=0

while IFS= read -r _line; do
  case "${_line}" in
    "CX_CONTROL "*)
      _seed="$(_kv_field "${_line}" "seed" || true)"
      _ctrl="$(_kv_field "${_line}" "control" || true)"
      _kind="$(_kv_field "${_line}" "kind" || true)"
      _gate="$(_kv_field "${_line}" "gate" || true)"
      _mech="$(_kv_field "${_line}" "mechanism" || true)"
      _caught="$(_kv_field "${_line}" "caught" || true)"
      _diff="$(_kv_field "${_line}" "diff" || true)"
      _controls_run=$((_controls_run + 1))
      if [ "${_caught}" = "true" ]; then
        _controls_caught=$((_controls_caught + 1))
      fi
      e2e_assert_eq \
        "control:${_seed}:${_ctrl}:${_kind}:${_gate}:${_mech}:${_diff}" \
        "${_caught}" "true" --cx "${_seed}" --gate "GATE-GAUNT-01"
      ;;
    "CX_OBLIGATION "*)
      _seed="$(_kv_field "${_line}" "seed" || true)"
      _ctrl="$(_kv_field "${_line}" "control" || true)"
      _gate="$(_kv_field "${_line}" "gate" || true)"
      _supplier="$(_kv_field "${_line}" "supplier" || true)"
      _owing="$(_kv_field "${_line}" "owing" || true)"
      _controls_obligations=$((_controls_obligations + 1))
      printf 'obligation: seed=%s control=%s gate=%s supplier=%s owing=%s\n' \
        "${_seed}" "${_ctrl}" "${_gate}" "${_supplier}" "${_owing}"
      ;;
    "CX_NOT_YET "*)
      _seed="$(_kv_field "${_line}" "seed" || true)"
      _ctrl="$(_kv_field "${_line}" "control" || true)"
      _gate="$(_kv_field "${_line}" "gate" || true)"
      _mech="$(_kv_field "${_line}" "mechanism" || true)"
      _ms="$(_kv_field "${_line}" "milestone" || true)"
      _controls_not_yet=$((_controls_not_yet + 1))
      printf 'not yet: seed=%s control=%s gate=%s mechanism=%s milestone=%s\n' \
        "${_seed}" "${_ctrl}" "${_gate}" "${_mech}" "${_ms}"
      ;;
  esac
done < "${_ctrl_out}"

_expected_obligations="$(python3 -B - "${CX_LIVE}" "${PILOTS_LIVE}" <<'PY'
import pathlib, re, sys, tomllib

cx_doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
pilots_doc = tomllib.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
pilots = {p["id"]: p for p in pilots_doc.get("pilot", [])}
by_id = {r["id"]: r for r in cx_doc.get("cx", [])}


def plant_ids(row):
    """`plant` is one id or a list of tables."""
    plant = row.get("plant", [])
    return {plant} if isinstance(plant, str) else {p["id"] for p in plant}


obl = 0
for i in range(1, 16):
    cid = f"CX-{i:03d}"
    row = by_id[cid]
    if not row["numeric"] and not row.get("case_supplied_by", "").strip():
        # Seeding supplies the case once a later numeric entry with `same_as = cid` and a shared plant is in the
        # catalogue (N38b-05 obligation (b)); the control is then runnable, so it counts as not yet run.
        if not any(
            r.get("same_as") == cid and r["numeric"] and int(r["id"][3:]) > i and plant_ids(row) & plant_ids(r)
            for r in cx_doc["cx"]
        ):
            obl += 1
    elif row["label"].startswith("FACT "):
        pids = re.findall(r"PILOT-[A-Z0-9-]+", row["label"])
        if not pids or not all(pilots.get(p, {}).get("status") == "reproduced" for p in pids):
            obl += 1
print(obl)
PY
)"
_expected_not_yet=$((16 - 7 - _expected_obligations))

e2e_metric "controls_run" "${_controls_run}" "controls" "==" "7" --gate "GATE-GAUNT-01"
e2e_metric "controls_caught" "${_controls_caught}" "controls" "==" "7" --gate "GATE-GAUNT-01"
e2e_metric "controls_not_yet" "${_controls_not_yet}" "controls" "==" "${_expected_not_yet}" --gate "GATE-GAUNT-01"
e2e_metric "controls_obligations" "${_controls_obligations}" "controls" "==" "${_expected_obligations}" --gate "GATE-GAUNT-01"

# Verify CX-014 (`BD-005:combine-takes-maximum-class`) against the live `frob-core`
# `{Certified kernel, Estimated friction, Tested GPU D2}` worked-case test: clean passes,
# compiled max-only mutant fails with authentic libtest FAILED output.
_in_workspace e2e_cmd --name "clean_cx014_combine_worked_case" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CORE[@]}" -- --exact "evidence::tests::combine_worked_case"
e2e_assert_eq "clean_cx014_combine_worked_case_pass" "${E2E_LAST_EXIT}" "0" --cx "CX-014" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name "mutant_cx014_combine_takes_max" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_PLANTED="frob-core/combine-takes-maximum-class" \
  "${CARGO_CORE[@]}" --features "planted" -- --exact "evidence::tests::combine_worked_case" || true
e2e_assert_libtest_control "combine-takes-maximum-class" "GATE-GAUNT-01" --exact "evidence::tests::combine_worked_case"
_cx014_mut_out="${E2E_WORK_DIR}/mutant_cx014_combine_takes_max.combined.out"
_combined_output_file "${_cx014_mut_out}"
_cx014_mut_proved=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "evidence::tests::combine_worked_case" "FAILED" "${_cx014_mut_out}"; then
  _cx014_mut_proved=1
fi
e2e_assert_eq "mutant_cx014_combine_takes_max_proved" "${_cx014_mut_proved}" "1" --cx "CX-014" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: self-control — N00-CX negative control (CX-007 without a gate)
# ---------------------------------------------------------------------------
e2e_step "self-control" "Verify CX-007 stripped of gates is caught as a rule-without-gate finding (PO-GAUNT-03)"
_in_workspace e2e_cmd --name "step3_cx007-no-gate" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_CX_PART0_8_PLANT="cx007-no-gate" \
  "${CARGO_CONF[@]}" --test cx_part0_8 -- --ignored --exact --nocapture e2e_part0_8_controls || true
e2e_assert_libtest_control "cx007-no-gate" "GATE-GAUNT-01" --exact "e2e_part0_8_controls"
_step3_out="${E2E_WORK_DIR}/step3_cx007_no_gate.combined.out"
_combined_output_file "${_step3_out}"
_step3_proved=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_part0_8_controls" "${CX007_EXPECTED_DIAG}" "${_step3_out}"; then
  _step3_proved=1
fi
e2e_assert_eq "step3_cx007_no_gate_proved" "${_step3_proved}" "1" --cx "CX-007" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 4: summary — confirm live registries untouched and emit evidence JSON
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout registries are unchanged and emit summary evidence"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_controls_digest_end="$(_file_digest "${CONTROLS_LIVE}")"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_digest_start}" "${_cx_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_toml_unchanged" "${_controls_digest_start}" "${_controls_digest_end}" --gate "GATE-GAUNT-01"

_evidence_json="${E2E_ARTIFACTS_DIR}/cx_part0_8_summary.json"
python3 -B - "${_evidence_json}" "${_controls_run}" "${_controls_caught}" "${_controls_not_yet}" "${_controls_obligations}" <<'PY'
import json, pathlib, sys
out_path = pathlib.Path(sys.argv[1])
doc = {
    "bead": "N00-CX",
    "gate": "GATE-GAUNT-01",
    "entries": 15,
    "controls_seeded": int(sys.argv[2]) + int(sys.argv[4]) + int(sys.argv[5]),
    "controls_run": int(sys.argv[2]),
    "controls_caught": int(sys.argv[3]),
    "controls_not_yet": int(sys.argv[4]),
    "controls_obligations": int(sys.argv[5]),
}
out_path.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "summary_evidence_json" "${_evidence_json}" --gate "GATE-GAUNT-01"
printf 'summary: bead=N00-CX gate=GATE-GAUNT-01 entries=15 run=%s caught=%s not_yet=%s obligations=%s\n' \
  "${_controls_run}" "${_controls_caught}" "${_controls_not_yet}" "${_controls_obligations}"
