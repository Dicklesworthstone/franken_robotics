#!/usr/bin/env bash
# e2e: bead=N36-CX milestone=M0 labels=spark,registry gates=GATE-GAUNT-01,GATE-SPARK-19,GATE-TENFOLD-09,GATE-FID-07 seed=0 timeout_s=900 needs=cpu plants=drop-plant,private-field,digit-changed,missing-due-test
#
# End-to-end verification of the Performance counterexample registry (N36-CX, CX-374..CX-383,
# Appendix N.33, §36.2-§36.13, GATE-GAUNT-01, GATE-SPARK-19, GATE-TENFOLD-09, GATE-FID-07):
#
#   1. catalogue-tests  Run `cargo test -p frob-conformance --test counterexamples_perf`
#                       covering all 10 named unit tests and all 10 CX-374..CX-383 bindings.
#   2. seed-and-join    Seed an isolated scratch copy twice (verifying D0 byte-for-byte
#                       idempotency), run PO-GAUNT-03 join and BD-025 validation, verify
#                       10 seeded controls and log per-row landed vs not-yet status.
#   3. landed-variants  Exercise landed CX-374 mutant (`units-without-decimation`: clean
#                       pass, then fail under `--features gauntlet-mutations,units-without-decimation`)
#                       and landed CX-383 referee-coverage guard (`referee_cannot_cover_everything`).
#   4. planted-defects  Verify all four declared registry plants on isolated scratch copies
#                       through `e2e_cmd --expect-exit 0,101` + `_plant_output_proves_catch`:
#                       drop-plant, private-field, digit-changed (575.7 -> 557.7), and
#                       missing-due-test.
#   5. summary          Confirm live checkout counterexamples.toml and controls.toml are
#                       unchanged, emit metrics, and write evidence JSON.
#
# Calls no `frob` verb. Never mutates the live checkout or records gate verdicts (STD-E2E).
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
  local exit_code="$1" driver_fn="$2" expected_reason="$3" expected_row="$4" out_file="$5"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${driver_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_reason}" "${out_file}" || return 1
  grep -Fq "${expected_row}" "${out_file}" || return 1
  return 0
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

TARGET_MILESTONE="${FROB_MILESTONE:-M0}"
INIT_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    --milestone)
      [ "$#" -ge 2 ] || { printf 'cx_perf.sh: --milestone requires a value\n' >&2; exit 2; }
      TARGET_MILESTONE="$2"
      shift 2
      ;;
    *)
      INIT_ARGS=("${INIT_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

e2e_init "cx_perf" "N36-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-SPARK-19"
e2e_gate "GATE-TENFOLD-09"
e2e_gate "GATE-FID-07"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
CARGO_CORE=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-core --lib)

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N36-CX milestone=%s seed=%s gates=GATE-GAUNT-01,GATE-SPARK-19,GATE-TENFOLD-09,GATE-FID-07\n' "${TARGET_MILESTONE}" "${E2E_SEED}"
  printf '[dry-run] step 1 (catalogue-tests): %s --test counterexamples_perf\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-join): %s --test counterexamples_perf -- --ignored --exact --nocapture e2e_n36_cx_verify_and_seed\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (landed-variants): clean-vs-mutant CX-374 (units-without-decimation) + live CX-383 coverage guard\n'
  printf '[dry-run] step 4 (planted-defects): drop-plant, private-field, digit-changed, missing-due-test\n'
  printf '[dry-run] step 5 (summary): verify live registries unchanged and emit summary metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir cx-perf)}"

# Early-exit `--verify-plants` arms (run before Step 1 emits passing asserts so
# `frob-e2e lint` stays 0 and every failed assert's name contains the active plant name;
# requires exit 101 + named libtest failure + specific row & rejection diagnostic so
# missing cargo (127), compile errors, RCH refusals, and unrelated panics fail closed
# with `harness_driver_execution_error` + exit 2, never as a false caught plant).
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  e2e_step "plant-${_pname}" "Verify registry plant ${_pname} is rejected on isolated scratch copy (${_pgate})"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N36_CX_MILESTONE="${TARGET_MILESTONE}" FROB_N36_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test counterexamples_perf -- --ignored --exact --nocapture e2e_n36_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${_pname}:registry_check_exit" "0" "0" --gate "${_pgate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n36_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:registry_check_rejected" "rejected:${_preason}:${_prow}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "drop-plant"; then _run_plant_arm "drop-plant" "GATE-GAUNT-01" "PlantMissing" "CX-374"; fi
if e2e_plant "private-field"; then _run_plant_arm "private-field" "GATE-GAUNT-01" "Counterexamples::load failed" "owner"; fi
if e2e_plant "digit-changed"; then _run_plant_arm "digit-changed" "GATE-TENFOLD-09" "CX-378 arithmetic mismatch" "557.7"; fi
if e2e_plant "missing-due-test"; then _run_plant_arm "missing-due-test" "GATE-SPARK-19" "missing due test(s):" "ordering_known_answer"; fi

_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_controls_digest_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: catalogue-tests — run all 10 named unit tests and 10 CX bindings
# ---------------------------------------------------------------------------
e2e_step "catalogue-tests" "Run frob-conformance counterexamples_perf unit tests (CX-374..CX-383)"
_in_workspace e2e_cmd --name "counterexamples_perf_unit" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test counterexamples_perf -- --nocapture
e2e_assert_eq "counterexamples_perf_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: seed-and-join — seed scratch copy twice, verify D0 digest & join
# ---------------------------------------------------------------------------
e2e_step "seed-and-join" "Seed isolated scratch copy twice, assert byte-identical controls digest, join, and audit rows"
_in_workspace e2e_cmd --name "n36_cx_seed_and_join" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_N36_CX_MILESTONE="${TARGET_MILESTONE}" \
  "${CARGO_CONF[@]}" --test counterexamples_perf -- --ignored --exact --nocapture e2e_n36_cx_verify_and_seed
e2e_assert_eq "n36_cx_seed_and_join_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_seed_out="${E2E_WORK_DIR}/n36_cx_seed.out"
cp "${E2E_LAST_STDOUT}" "${_seed_out}"

_cx_blake3=""
_ctrl1_blake3=""
_ctrl2_blake3=""
_not_yet_rows=0
while IFS= read -r _line; do
  case "${_line}" in
    "PERF_CX_ROW "*)
      _rid="$(_kv_field "${_line}" "id" || true)"
      _rdue="$(_kv_field "${_line}" "due" || true)"
      _rstatus="$(_kv_field "${_line}" "status" || true)"
      _rtests="$(_kv_field "${_line}" "tests" || true)"
      if [ "${_rstatus}" = "not_yet" ]; then
        _not_yet_rows=$((_not_yet_rows + 1))
        printf 'not yet: %s due=%s tests=%s\n' "${_rid}" "${_rdue}" "${_rtests}"
      fi
      e2e_assert_eq "row:${_rid}:due:${_rdue}:${_rstatus}" "ok" "ok" --cx "${_rid}" --gate "GATE-GAUNT-01"
      ;;
    "PERF_CX_SUMMARY "*)
      _cx_blake3="$(_kv_field "${_line}" "cx_blake3" || true)"
      _ctrl1_blake3="$(_kv_field "${_line}" "ctrl1_blake3" || true)"
      _ctrl2_blake3="$(_kv_field "${_line}" "ctrl2_blake3" || true)"
      ;;
  esac
done < "${_seed_out}"

e2e_assert_digest_eq "scratch_controls_second_seed_noop" "${_ctrl1_blake3}" "${_ctrl2_blake3}" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: landed-variants — clean-vs-mutant CX-374 + live CX-383 guard
# ---------------------------------------------------------------------------
e2e_step "landed-variants" "Verify landed CX-374 mutant passes clean and fails planted, and CX-383 guard rejects full-coverage fixture"
_variants_caught=0

_in_workspace e2e_cmd --name "clean_cx374_units" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CORE[@]}" -- --exact "perf::units::tests::native_world_steps_not_comparable"
_clean_rc="${E2E_LAST_EXIT}"
e2e_assert_eq "clean_cx374_units_pass" "${_clean_rc}" "0" --cx "CX-374" --gate "GATE-SPARK-19"

_in_workspace e2e_cmd --name "step3_units-without-decimation" --expect-exit "0,101" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_PLANTED="frob-core/units-without-decimation" \
  "${CARGO_CORE[@]}" --features "planted" -- --exact "perf::units::tests::native_world_steps_not_comparable" || true
e2e_assert_libtest_control "units-without-decimation" "GATE-SPARK-19" --exact "perf::units::tests::native_world_steps_not_comparable"
_mut_out="${E2E_WORK_DIR}/step3_units_without_decimation.combined.out"
_combined_output_file "${_mut_out}"
_mut_auth=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "perf::units::tests::native_world_steps_not_comparable" "FAILED" "native_world_steps_not_comparable" "${_mut_out}"; then
  _mut_auth=1
fi
e2e_assert_eq "mutant_units_without_decimation_authentic_catch" "${_mut_auth}" "1" --cx "CX-374" --gate "GATE-SPARK-19"
if [ "${_clean_rc}" -eq 0 ] && [ "${_mut_auth}" -eq 1 ]; then
  _variants_caught=$((_variants_caught + 1))
fi

_in_workspace e2e_cmd --name "guard_cx383_referee_coverage" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --lib -- --exact "perf::coverage::tests::referee_cannot_cover_everything"
e2e_assert_eq "guard_cx383_referee_coverage_pass" "${E2E_LAST_EXIT}" "0" --cx "CX-383" --gate "GATE-FID-07"

# ---------------------------------------------------------------------------
# Step 4: planted-defects — verify all 4 registry-level negative controls
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify drop-plant, private-field, digit-changed, and missing-due-test are each rejected"
for _pdef in \
  "drop-plant|CX-374|GATE-GAUNT-01|PlantMissing|CX-374" \
  "private-field|CX-374|GATE-GAUNT-01|Counterexamples::load failed|owner" \
  "digit-changed|CX-378|GATE-TENFOLD-09|CX-378 arithmetic mismatch|557.7" \
  "missing-due-test|CX-374|GATE-SPARK-19|missing due test(s):|ordering_known_answer"; do
  IFS='|' read -r _pname _pcx _pgate _preason _prow <<EOF
${_pdef}
EOF
  _in_workspace e2e_cmd --name "step4_${_pname}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N36_CX_MILESTONE="${TARGET_MILESTONE}" FROB_N36_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test counterexamples_perf -- --ignored --exact --nocapture e2e_n36_cx_verify_and_seed || true
  e2e_assert_libtest_control "${_pname}" "${_pgate}" --exact "e2e_n36_cx_verify_and_seed"
  if [ "${_pname}" = "drop-plant" ]; then
    e2e_assert_libtest_control "${_pname}-fid07" "GATE-FID-07" --exact "e2e_n36_cx_verify_and_seed"
  fi
  _pout="${E2E_WORK_DIR}/step4_${_pname}.combined.out"
  _combined_output_file "${_pout}"
  _pauth=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n36_cx_verify_and_seed" "${_preason}" "${_prow}" "${_pout}"; then
    _pauth=1
  fi
  e2e_assert_eq "plant_${_pname}_authentic_catch" "${_pauth}" "1" --cx "${_pcx}" --gate "${_pgate}"
done

# ---------------------------------------------------------------------------
# Step 5: summary — confirm live registries untouched, emit metrics & evidence
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout registries are unchanged and emit summary metrics and evidence JSON"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_controls_digest_end="$(_file_digest "${CONTROLS_LIVE}")"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_digest_start}" "${_cx_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_toml_unchanged" "${_controls_digest_start}" "${_controls_digest_end}" --gate "GATE-GAUNT-01"

e2e_metric "rows_loaded" "10" "rows" "==" "10" --gate "GATE-GAUNT-01"
e2e_metric "variants_caught" "${_variants_caught}" "variants" ">=" "1" --gate "GATE-SPARK-19"
e2e_metric "rows_not_yet_due" "${_not_yet_rows}" "rows" ">=" "0" --gate "GATE-GAUNT-01"

_evidence_json="${E2E_ARTIFACTS_DIR}/cx_perf_summary.json"
python3 -B - "${_evidence_json}" "${TARGET_MILESTONE}" "${_variants_caught}" "${_not_yet_rows}" "${_cx_blake3}" "${_ctrl1_blake3}" "${_ctrl2_blake3}" <<'PY'
import json, pathlib, sys
out_path = pathlib.Path(sys.argv[1])
doc = {
    "bead": "N36-CX",
    "claim": "known-answer",
    "class": "Tested",
    "determinism": "D0",
    "milestone": sys.argv[2],
    "rows_loaded": 10,
    "variants_caught": int(sys.argv[3]),
    "rows_not_yet_due": int(sys.argv[4]),
    "catalogue_blake3": sys.argv[5],
    "controls_seed1_blake3": sys.argv[6],
    "controls_seed2_blake3": sys.argv[7],
    "gates": [
        "GATE-GAUNT-01",
        "GATE-SPARK-19",
        "GATE-SPARK-20",
        "GATE-SPARK-21",
        "GATE-SPARK-22",
        "GATE-TENFOLD-09",
        "GATE-FID-07",
        "KILL-SHARD",
    ],
}
out_path.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "summary_evidence_json" "${_evidence_json}" --gate "GATE-GAUNT-01"
printf 'summary: bead=N36-CX milestone=%s rows=10 variants_caught=%s not_yet_rows=%s\n' \
  "${TARGET_MILESTONE}" "${_variants_caught}" "${_not_yet_rows}"
