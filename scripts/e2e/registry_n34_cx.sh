#!/usr/bin/env bash
# e2e: bead=N34-CX milestone=M0 labels=workspace,registry gates=GATE-GAUNT-01,GATE-WS-01,GATE-WS-02,GATE-WS-03,GATE-WS-05 seed=0 timeout_s=900 needs=cpu plants=drop-plant,drop-plant-ws03,unknown-gate,boundary-plant,stale-tag
#
# End-to-end verification of the Workspace counterexample registry (N34-CX, CX-358..CX-363
# and appended CX-437 slug `ws-json-library-map`, 16 controls across GATE-WS-01, GATE-WS-02,
# GATE-WS-03, GATE-WS-05, GATE-AUGUR-06, GATE-GAUNT-06, GATE-GAUNT-01):
#
#   1. registry-tests    Run `cargo test -p frob-conformance --test registry_cx_workspace`
#                        covering all 12 named N34-CX unit tests and 7 CX bindings.
#   2. seed-and-join     Seed an isolated scratch copy twice (verifying D0 idempotency by
#                        digest), run PO-GAUNT-03 join and BD-025 validation, verify 16
#                        controls (4, 1, 2, 4, 3, 1, 1), and report landed vs stale controls.
#   3. landed-controls   Exercise all 10 landed Workspace controls live:
#                        - 7 frob-core mutant builds (clean pass, then fail under
#                          `--features gauntlet-mutations,<plant>`): CX-358 (4) & CX-361 (3)
#                        - 2 xtask N34-25 checker-independence planted fixtures (CX-362)
#                        - 1 xtask N34p4-01 intra-layer rank violation (CX-363)
#   4. planted-defects   Verify all five declared registry plants on isolated scratch copies
#                        through `e2e_cmd --expect-exit 0,101` + `_plant_output_proves_catch`:
#                        drop-plant (CX-363/WS-01), drop-plant-ws03 (CX-362/WS-03),
#                        unknown-gate, boundary-plant, and stale-tag.
#   5. summary           Confirm live checkout counterexamples.toml, allocations.toml, and
#                        controls.toml are untouched, emit caught/stale/missed metrics
#                        against 16, and write summary evidence JSON.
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

# Prove a single libtest filter executed the exact named test once and passed
# (refusing exit 0 with `running 0 tests` / `0 passed`, skipped/ignored tests,
# wrong test names, or nonzero exit).
_xtask_test_proves_single_pass() {
  local exit_code="$1" test_fn="$2" out_file="$3"
  [ "${exit_code}" = "0" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "running 1 test" "${out_file}" || return 1
  grep -Fq "test ${test_fn} ... ok" "${out_file}" || return 1
  grep -Fq "test result: ok. 1 passed; 0 failed; 0 ignored;" "${out_file}" || return 1
  return 0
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

e2e_init "registry_n34_cx" "N34-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-WS-01"
e2e_gate "GATE-WS-02"
e2e_gate "GATE-WS-03"
e2e_gate "GATE-WS-05"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
CARGO_CORE=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-core --lib)
CARGO_XTASK=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p xtask)

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N34-CX seed=%s gates=GATE-GAUNT-01,GATE-WS-01,GATE-WS-02,GATE-WS-03,GATE-WS-05\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (registry-tests): %s --test registry_cx_workspace\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-join): %s --test registry_cx_workspace -- --ignored --exact --nocapture e2e_n34_cx_verify_and_seed\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (landed-controls): run 7 frob-core clean-vs-mutant pairs + 3 xtask cert_rules/check_layers checks\n'
  printf '[dry-run] step 4 (planted-defects): drop-plant, drop-plant-ws03, unknown-gate, boundary-plant, stale-tag\n'
  printf '[dry-run] step 5 (summary): verify live registries unchanged and emit caught/stale/missed metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir registry-n34-cx)}"

# Early-exit `--verify-plants` arms (run before Step 1 emits passing asserts so
# `frob-e2e lint` stays 0 and every failed assert's name contains the active plant name;
# requires exit 101 + named libtest failure + specific row & rejection diagnostic so
# missing cargo (127), compile errors, RCH refusals, and unrelated panics fail closed
# with `harness_driver_execution_error` + exit 2, never as a false caught plant).
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  e2e_step "plant-${_pname}" "Verify registry plant ${_pname} is rejected on isolated scratch copy (${_pgate})"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N34_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test registry_cx_workspace -- --ignored --exact --nocapture e2e_n34_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${_pname}:registry_check_exit" "0" "0" --gate "${_pgate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n34_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:registry_check_rejected" "rejected:${_preason}:${_prow}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "drop-plant"; then _run_plant_arm "drop-plant" "GATE-WS-01" "PlantMissing" "CX-363"; fi
if e2e_plant "drop-plant-ws03"; then _run_plant_arm "drop-plant-ws03" "GATE-WS-03" "PlantMissing" "CX-362"; fi
if e2e_plant "unknown-gate"; then _run_plant_arm "unknown-gate" "GATE-GAUNT-01" "unknown-gate" "GATE-WS-999"; fi
if e2e_plant "boundary-plant"; then _run_plant_arm "boundary-plant" "GATE-WS-02" "boundary-not-control" "CX-359"; fi
if e2e_plant "stale-tag"; then _run_plant_arm "stale-tag" "GATE-WS-05" "ProvisionalTagPastDue" "ws-json-library-map"; fi

_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_alloc_digest_start="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: registry-tests — run all 12 named N34-CX unit tests and 7 bindings
# ---------------------------------------------------------------------------
e2e_step "registry-tests" "Run frob-conformance registry_cx_workspace unit tests (CX-358..CX-363, CX-437)"
_in_workspace e2e_cmd --name "registry_cx_workspace_unit" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test registry_cx_workspace -- --nocapture
e2e_assert_eq "registry_cx_workspace_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: seed-and-join — seed scratch copy twice, verify D0 digest & join
# ---------------------------------------------------------------------------
e2e_step "seed-and-join" "Seed scratch copy twice, assert byte-identical controls digest, join, and inventory all 16 controls"
_in_workspace e2e_cmd --name "n34_cx_seed_and_join" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test registry_cx_workspace -- --ignored --exact --nocapture e2e_n34_cx_verify_and_seed
e2e_assert_eq "n34_cx_seed_and_join_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_seed_out="${E2E_WORK_DIR}/n34_cx_seed.out"
cp "${E2E_LAST_STDOUT}" "${_seed_out}"

_ctrl1_blake3=""
_ctrl2_blake3=""
_cx_blake3=""
_stale_count=0
while IFS= read -r _line; do
  case "${_line}" in
    "WS_CX_STALE "*)
      _stale_count=$((_stale_count + 1))
      printf 'stale: %s\n' "${_line#WS_CX_STALE }"
      ;;
    "WS_CX_SUMMARY "*)
      _cx_blake3="$(_kv_field "${_line}" "cx_blake3" || true)"
      _ctrl1_blake3="$(_kv_field "${_line}" "ctrl1_blake3" || true)"
      _ctrl2_blake3="$(_kv_field "${_line}" "ctrl2_blake3" || true)"
      ;;
  esac
done < "${_seed_out}"

e2e_assert_digest_eq "scratch_controls_second_seed_noop" "${_ctrl1_blake3}" "${_ctrl2_blake3}" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: landed-controls — live clean-vs-mutant proofs for all 10 landed plants
# ---------------------------------------------------------------------------
e2e_step "landed-controls" "Execute clean-pass and planted-fail checks for all 10 landed N34-CX controls"
_caught_count=0
_missed_count=0

# 3a. Seven landed frob-core mutation features (CX-358: 4 plants; CX-361: 3 plants).
for _spec in \
  "CX-358|writer-no-key-sort|canon::tests::key_order_identity|GATE-WS-02" \
  "CX-358|identity-on-raw-bytes|canon::tests::view_and_canonical_agree|GATE-WS-05" \
  "CX-358|utf16-sort|canon::tests::supplementary_plane_order|GATE-WS-05" \
  "CX-358|escape-all-non-ascii|canon::tests::minimal_escapes|GATE-WS-05" \
  "CX-361|dup-first-wins|json::tests::dup_plain|GATE-WS-05" \
  "CX-361|dup-last-wins|json::tests::dup_plain|GATE-WS-05" \
  "CX-361|skip-escape-decode|json::tests::dup_after_escape|GATE-WS-05"; do
  IFS='|' read -r _cx _feat _test_fn _gate <<EOF
${_spec}
EOF
  _in_workspace e2e_cmd --name "clean_${_feat}" --expect-exit "0" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
    "${CARGO_CORE[@]}" -- --exact "${_test_fn}"
  _clean_rc="${E2E_LAST_EXIT}"
  _clean_out="${E2E_WORK_DIR}/step3_clean_${_feat}.combined.out"
  _combined_output_file "${_clean_out}"
  _clean_ok=0
  if _xtask_test_proves_single_pass "${_clean_rc}" "${_test_fn}" "${_clean_out}"; then
    _clean_ok=1
  fi
  e2e_assert_eq "clean_${_feat}_single_pass" "${_clean_ok}" "1" --cx "${_cx}" --gate "${_gate}"

  _in_workspace e2e_cmd --name "step3_mutant_${_feat}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_PLANTED="frob-core/${_feat}" \
    "${CARGO_CORE[@]}" --features "planted" -- --exact "${_test_fn}" || true
  e2e_assert_libtest_control "${_feat}" "${_gate}" --exact "${_test_fn}"
  _mut_rc="${E2E_LAST_EXIT}"
  _mut_out="${E2E_WORK_DIR}/step3_${_feat}.combined.out"
  _combined_output_file "${_mut_out}"
  _mut_auth=0
  if _plant_output_proves_catch "${_mut_rc}" "${_test_fn}" "FAILED" "${_test_fn}" "${_mut_out}"; then
    _mut_auth=1
  fi
  e2e_assert_eq "mutant_${_feat}_authentic_catch" "${_mut_auth}" "1" --cx "${_cx}" --gate "${_gate}"
  if [ "${_clean_ok}" -eq 1 ] && [ "${_mut_auth}" -eq 1 ]; then
    _caught_count=$((_caught_count + 1))
  else
    _missed_count=$((_missed_count + 1))
  fi
done

# 3b. Three landed xtask planted-input controls (CX-362 plants 1-2 via N34-25; CX-363 via N34p4-01).
# Each exact filter must prove it ran exactly 1 test and passed (refusing 0-passed or skipped runs).
for _xspec in \
  "CX-362|cert-depends-on-core|cert_rules|any_dependency_fails|GATE-WS-03" \
  "CX-362|cert-pasted-function|cert_rules|shared_40_line_run_detected|GATE-WS-03" \
  "CX-363|edge-against-rank|check_layers|rank_edge_fails|GATE-WS-01"; do
  IFS='|' read -r _cx _plant _target _test_fn _gate <<EOF
${_xspec}
EOF
  _in_workspace e2e_cmd --name "xtask_${_plant}" --expect-exit "0" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
    "${CARGO_XTASK[@]}" --test "${_target}" -- --exact "${_test_fn}"
  _xout="${E2E_WORK_DIR}/step3b_${_plant}.combined.out"
  _combined_output_file "${_xout}"
  _xok=0
  if _xtask_test_proves_single_pass "${E2E_LAST_EXIT}" "${_test_fn}" "${_xout}"; then
    _xok=1
  fi
  if [ "${_xok}" -eq 1 ]; then
    _caught_count=$((_caught_count + 1))
  else
    _missed_count=$((_missed_count + 1))
  fi
  e2e_assert_eq "xtask_${_plant}_single_pass" "${_xok}" "1" --cx "${_cx}" --gate "${_gate}"
done

# ---------------------------------------------------------------------------
# Step 4: planted-defects — verify all 5 registry-level negative controls
# (including independent CX-362 PlantMissing for GATE-WS-03, with no CX-363 cross-credit)
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify drop-plant (CX-363/WS-01), drop-plant-ws03 (CX-362/WS-03), unknown-gate, boundary-plant, and stale-tag are each rejected"
for _pdef in \
  "drop-plant|CX-363|GATE-WS-01|PlantMissing|CX-363" \
  "drop-plant-ws03|CX-362|GATE-WS-03|PlantMissing|CX-362" \
  "unknown-gate|CX-363|GATE-GAUNT-01|unknown-gate|GATE-WS-999" \
  "boundary-plant|CX-359|GATE-WS-02|boundary-not-control|CX-359" \
  "stale-tag|CX-437|GATE-WS-05|ProvisionalTagPastDue|ws-json-library-map"; do
  IFS='|' read -r _pname _pcx _pgate _preason _prow <<EOF
${_pdef}
EOF
  _in_workspace e2e_cmd --name "step4_${_pname}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N34_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test registry_cx_workspace -- --ignored --exact --nocapture e2e_n34_cx_verify_and_seed || true
  e2e_assert_libtest_control "${_pname}" "${_pgate}" --exact "e2e_n34_cx_verify_and_seed"
  _pout="${E2E_WORK_DIR}/step4_${_pname}.combined.out"
  _combined_output_file "${_pout}"
  _pauth=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n34_cx_verify_and_seed" "${_preason}" "${_prow}" "${_pout}"; then
    _pauth=1
  fi
  e2e_assert_eq "plant_${_pname}_authentic_catch" "${_pauth}" "1" --cx "${_pcx}" --gate "${_pgate}"
done

# ---------------------------------------------------------------------------
# Step 5: summary — confirm live registries untouched, emit metrics & evidence
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout registries are unchanged and emit summary metrics and evidence JSON"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_alloc_digest_end="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_end="$(_file_digest "${CONTROLS_LIVE}")"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_digest_start}" "${_cx_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "allocations_toml_unchanged" "${_alloc_digest_start}" "${_alloc_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_toml_unchanged" "${_controls_digest_start}" "${_controls_digest_end}" --gate "GATE-GAUNT-01"

e2e_metric "entries_registered" "7" "entries" "==" "7" --gate "GATE-GAUNT-01"
e2e_metric "plants_registered" "16" "plants" "==" "16" --gate "GATE-GAUNT-01"
e2e_metric "controls_caught" "${_caught_count}" "controls" "==" "10" --gate "GATE-GAUNT-01"
e2e_metric "controls_stale" "${_stale_count}" "controls" "==" "6" --gate "GATE-GAUNT-01"
e2e_metric "controls_missed" "${_missed_count}" "controls" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "controls_accounted" "$((_caught_count + _stale_count + _missed_count))" "controls" "==" "16" --gate "GATE-GAUNT-01"

_evidence_json="${E2E_ARTIFACTS_DIR}/registry_n34_cx_summary.json"
python3 -B - "${_evidence_json}" "${_caught_count}" "${_stale_count}" "${_missed_count}" "${_cx_blake3}" "${_ctrl1_blake3}" "${_ctrl2_blake3}" <<'PY'
import json, pathlib, sys
out_path = pathlib.Path(sys.argv[1])
doc = {
    "bead": "N34-CX",
    "claim": "known-answer",
    "class": "Tested",
    "determinism": "D0",
    "entries": 7,
    "plants": 16,
    "controls_caught": int(sys.argv[2]),
    "controls_stale": int(sys.argv[3]),
    "controls_missed": int(sys.argv[4]),
    "catalogue_blake3": sys.argv[5],
    "controls_seed1_blake3": sys.argv[6],
    "controls_seed2_blake3": sys.argv[7],
    "gates": [
        "GATE-GAUNT-01",
        "GATE-WS-01",
        "GATE-WS-02",
        "GATE-WS-03",
        "GATE-WS-05",
        "GATE-AUGUR-06",
        "GATE-GAUNT-06",
    ],
}
out_path.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "summary_evidence_json" "${_evidence_json}" --gate "GATE-GAUNT-01"
printf 'summary: bead=N34-CX entries=7 plants=16 caught=%s stale=%s missed=%s\n' \
  "${_caught_count}" "${_stale_count}" "${_missed_count}"
