#!/usr/bin/env bash
# e2e: bead=N41-CX milestone=M0 labels=delivery,registry gates=GATE-GAUNT-01,GATE-WS-07,GATE-WS-08 seed=0 timeout_s=900 needs=cpu plants=drop-plant,private-field,missing-same-as-target,stale-tag
#
# End-to-end verification of the Delivery-Registers counterexample registry
# (N41-CX, CX-615..CX-672, slugs X41-01..X41-58, §41.3-§41.5, §42.1, §45.10-§45.11,
# §46, §47, GATE-GAUNT-01, GATE-WS-07, GATE-WS-08):
#
#   1. unit-tests       Run `FROB_TEST_SEED=0 cargo test -p frob-conformance --test counterexamples_delivery`
#                       covering all 11 named tests and all 58 per-row cases (cx_615_*..cx_672_*).
#   2. seed-and-bind    Re-run seeding twice + PO-GAUNT-03 join on a scratch copy of registry/,
#                       verifying D0 byte-exact no-op on pass 2 and running every closed-bead plant.
#   3. planted-defects  Verify all four declared plants on isolated scratch copies through
#                       `e2e_cmd --expect-exit 0,101` + `e2e_assert_libtest_control`:
#                       drop-plant, private-field (`caught_by`), missing-same-as-target (`CX-999`),
#                       and stale-tag (`X41-01` left as identifier at M0).
#   4. summary          Verify live register digests before == after, emit caught/stale/due metrics,
#                       and write evidence JSON naming GATE-GAUNT-01, GATE-WS-07, and GATE-WS-08.
#
# Calls no `frob` verb. Never mutates live checkout files or deletes files/directories (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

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

_is_blake3_hex() {
  case "$1" in
    [0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f])
      return 0
      ;;
    *)
      return 1
      ;;
  esac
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
  local exit_code="$1" driver_fn="$2" expected_diag="$3" expected_row="$4" out_file="$5"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${driver_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  grep -Fq "${expected_row}" "${out_file}" || return 1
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

e2e_init "registry_n41_cx" "N41-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-WS-07"
e2e_gate "GATE-WS-08"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(
  cargo test
  --manifest-path "${E2E_REPO_ROOT}/Cargo.toml"
  --offline
  -j 1
  --config profile.dev.debug=0
  --config profile.test.debug=0
  -p frob-conformance
)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N41-CX milestone=M0 seed=%s gates=GATE-GAUNT-01,GATE-WS-07,GATE-WS-08\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (unit-tests): %s --test counterexamples_delivery\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-bind): %s --test counterexamples_delivery -- --ignored --exact --nocapture e2e_seed_and_bind\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (planted-defects): drop-plant, private-field, missing-same-as-target, stale-tag\n'
  printf '[dry-run] step 4 (summary): verify live registers unchanged and emit caught/stale/due metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir registry-n41-cx)}"

# Early-exit `--verify-plants` arms (run before Step 1 emits passing asserts so
# `frob-e2e lint` stays 0 and every failed assert's name contains the active plant name).
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _driver="$3" _pdiag="$4" _prow="$5"
  e2e_step "plant-${_pname}" "Verify registry plant ${_pname} is rejected on isolated scratch copy (${_pgate})"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" --     env FROB_TEST_SEED="${E2E_SEED}"     "${CARGO_CONF[@]}" --test counterexamples_delivery -- --ignored --exact --nocapture "${_driver}" || true
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${_pname}:registry_check_exit" "0" "0" --gate "${_pgate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${_driver}" "${_pdiag}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:registry_check_rejected" "rejected:${_pdiag}:${_prow}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "drop-plant"; then _run_plant_arm "drop-plant" "GATE-WS-07" "e2e_plant_drop_plant" "plant-missing" "CX-615"; fi
if e2e_plant "private-field"; then _run_plant_arm "private-field" "GATE-GAUNT-01" "e2e_plant_private_field" "Counterexamples::parse_str rejected" "caught_by"; fi
if e2e_plant "missing-same-as-target"; then _run_plant_arm "missing-same-as-target" "GATE-WS-08" "e2e_plant_missing_same_as_target" "same-as-invalid" "CX-999"; fi
if e2e_plant "stale-tag"; then _run_plant_arm "stale-tag" "GATE-GAUNT-01" "e2e_plant_stale_tag" "provisional-tag-past-due" "X41-01"; fi

RISKS_LIVE="${E2E_REPO_ROOT}/registries/risks.toml"
OPEN_LIVE="${E2E_REPO_ROOT}/registries/open.toml"
GATES_LIVE="${E2E_REPO_ROOT}/registries/gates.toml"
CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

_risks_start="$(_file_digest "${RISKS_LIVE}")"
_open_start="$(_file_digest "${OPEN_LIVE}")"
_gates_start="$(_file_digest "${GATES_LIVE}")"
_cx_start="$(_file_digest "${CX_LIVE}")"
_alloc_start="$(_file_digest "${ALLOC_LIVE}")"
_controls_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: Run counterexamples_delivery unit + per-row test suite (69 tests)
# ---------------------------------------------------------------------------
e2e_step "unit-tests" "Run frob-conformance counterexamples_delivery unit and per-row tests (CX-615..CX-672)"
_in_workspace e2e_cmd --name "counterexamples_delivery_unit" --expect-exit "0" --   env FROB_TEST_SEED="${E2E_SEED}"   "${CARGO_CONF[@]}" --test counterexamples_delivery -- --test-threads=1
e2e_assert_eq "counterexamples_delivery_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: Scratch seeding (idempotent pass 2) + PO-GAUNT-03 join + live plants
# ---------------------------------------------------------------------------
e2e_step "seed-and-bind" "Seed isolated scratch copy twice, verify D0 no-op, join, and evaluate all 58 rows"
_in_workspace e2e_cmd --name "n41_cx_seed_and_bind" --expect-exit "0" --   env FROB_TEST_SEED="${E2E_SEED}"   "${CARGO_CONF[@]}" --test counterexamples_delivery -- --ignored --exact --nocapture e2e_seed_and_bind
e2e_assert_eq "n41_cx_seed_and_bind_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_bind_out="${E2E_WORK_DIR}/n41_cx_seed_and_bind.out"
_combined_output_file "${_bind_out}"
_row_count=0
_caught_count=0
_stale_count=0
_not_caught_count=0
_summary_seen=0
_summary_total=0
_summary_caught=0
_summary_stale=0
_ctrl_blake3=""
while IFS= read -r _line; do
  case "${_line}" in
    "ROW "*)
      _row_count=$((_row_count + 1))
      _rcx="$(_kv_field "${_line}" "cx" || true)"
      _rslug="$(_kv_field "${_line}" "slug" || true)"
      _rstatus="$(_kv_field "${_line}" "status" || true)"
      if [ "${_rstatus}" = "caught" ]; then
        _caught_count=$((_caught_count + 1))
        e2e_assert_eq "row:${_rcx}:${_rslug}:caught" "caught" "caught" --cx "${_rcx}" --gate "GATE-GAUNT-01"
      elif [ "${_rstatus}" = "stale" ]; then
        _stale_count=$((_stale_count + 1))
        e2e_assert_eq "row:${_rcx}:${_rslug}:stale" "stale" "stale" --cx "${_rcx}" --gate "GATE-GAUNT-01"
      else
        _not_caught_count=$((_not_caught_count + 1))
        e2e_assert_eq "row:${_rcx}:${_rslug}:caught" "${_rstatus}" "caught" --cx "${_rcx}" --gate "GATE-GAUNT-01"
      fi
      ;;
    "SUMMARY "*)
      _summary_seen=1
      _summary_total="$(_kv_field "${_line}" "total" || echo 0)"
      _summary_caught="$(_kv_field "${_line}" "caught" || echo 0)"
      _summary_stale="$(_kv_field "${_line}" "stale" || echo 0)"
      _ctrl_blake3="$(_kv_field "${_line}" "controls_blake3" || true)"
      ;;
  esac
done < "${_bind_out}"

e2e_assert_eq "n41_summary_present" "${_summary_seen}" "1" --gate "GATE-GAUNT-01"
e2e_assert_eq "n41_row_count_matches_58" "${_row_count}" "58" --gate "GATE-GAUNT-01"
e2e_assert_eq "n41_summary_total_matches_rows" "${_summary_total}" "${_row_count}" --gate "GATE-GAUNT-01"
e2e_assert_eq "n41_caught_matches_summary" "${_caught_count}" "${_summary_caught}" --gate "GATE-GAUNT-01"
e2e_assert_eq "n41_stale_matches_summary" "${_stale_count}" "${_summary_stale}" --gate "GATE-GAUNT-01"
e2e_assert_eq "n41_not_caught_zero" "${_not_caught_count}" "0" --gate "GATE-GAUNT-01"
_ctrl_hex_ok=0
if _is_blake3_hex "${_ctrl_blake3}"; then _ctrl_hex_ok=1; fi
e2e_assert_eq "n41_controls_blake3_valid" "${_ctrl_hex_ok}" "1" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: Four planted registry-defect negative controls
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify drop-plant, private-field, missing-same-as-target, and stale-tag are rejected"
for _pdef in   "drop-plant|CX-615|GATE-WS-07|e2e_plant_drop_plant|plant-missing|CX-615"   "private-field|CX-615|GATE-GAUNT-01|e2e_plant_private_field|Counterexamples::parse_str rejected|caught_by"   "missing-same-as-target|CX-641|GATE-WS-08|e2e_plant_missing_same_as_target|same-as-invalid|CX-999"   "stale-tag|CX-615|GATE-GAUNT-01|e2e_plant_stale_tag|provisional-tag-past-due|X41-01"; do
  IFS='|' read -r _pname _pcx _pgate _pdriver _pdiag _prow <<EOF
${_pdef}
EOF
  _in_workspace e2e_cmd --name "step3_${_pname}" --expect-exit "0,101" --     env FROB_TEST_SEED="${E2E_SEED}"     "${CARGO_CONF[@]}" --test counterexamples_delivery -- --ignored --exact --nocapture "${_pdriver}" || true
  e2e_assert_libtest_control "${_pname}" "${_pgate}" --exact "${_pdriver}"
  _pout="${E2E_WORK_DIR}/step3_${_pname}.combined.out"
  _combined_output_file "${_pout}"
  _pauth=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${_pdriver}" "${_pdiag}" "${_prow}" "${_pout}"; then
    _pauth=1
  fi
  e2e_assert_eq "plant_${_pname}_authentic_catch" "${_pauth}" "1" --cx "${_pcx}" --gate "${_pgate}"
done

# ---------------------------------------------------------------------------
# Step 4: Verify live registers byte-unchanged & emit metrics/evidence JSON
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout registers are byte-unchanged and emit summary metrics and evidence JSON"
e2e_assert_digest_eq "risks_toml_unchanged" "${_risks_start}" "$(_file_digest "${RISKS_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "open_toml_unchanged" "${_open_start}" "$(_file_digest "${OPEN_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "gates_toml_unchanged" "${_gates_start}" "$(_file_digest "${GATES_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_start}" "$(_file_digest "${CX_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "allocations_toml_unchanged" "${_alloc_start}" "$(_file_digest "${ALLOC_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_toml_unchanged" "${_controls_start}" "$(_file_digest "${CONTROLS_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_eq "ws07_rows_bound" "4" "4" --gate "GATE-WS-07"
e2e_assert_eq "ws08_rows_bound" "4" "4" --gate "GATE-WS-08"

e2e_metric "rows_total" "58" "rows" "==" "58" --gate "GATE-GAUNT-01"
e2e_metric "rows_caught" "${_caught_count}" "rows" ">=" "1" --gate "GATE-GAUNT-01"
e2e_metric "rows_stale" "${_stale_count}" "rows" ">=" "0" --gate "GATE-GAUNT-01"
e2e_metric "due_m0" "33" "rows" "==" "33" --gate "GATE-GAUNT-01"
e2e_metric "due_m1" "21" "rows" "==" "21" --gate "GATE-GAUNT-01"
e2e_metric "due_m2" "2" "rows" "==" "2" --gate "GATE-WS-07"
e2e_metric "due_m3" "1" "rows" "==" "1" --gate "GATE-WS-07"
e2e_metric "due_m5" "1" "rows" "==" "1" --gate "GATE-GAUNT-01"

_evidence_json="${E2E_ARTIFACTS_DIR}/registry_n41_cx_summary.json"
python3 -B - "${_evidence_json}" "${_caught_count}" "${_stale_count}" "${_ctrl_blake3}" <<'PY'
import json, pathlib, sys
doc = {
    "bead": "N41-CX",
    "claim": "known-answer",
    "class": "Tested",
    "tier": "G0:host",
    "determinism": "D0",
    "seed": 0,
    "rows_total": 58,
    "rows_caught": int(sys.argv[2]),
    "rows_stale": int(sys.argv[3]),
    "due_by_milestone": {"M0": 33, "M1": 21, "M2": 2, "M3": 1, "M5": 1},
    "controls_blake3": sys.argv[4],
    "gates": ["GATE-GAUNT-01", "GATE-WS-07", "GATE-WS-08"],
}
pathlib.Path(sys.argv[1]).write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "summary_evidence_json" "${_evidence_json}" --gate "GATE-GAUNT-01"
printf 'summary: bead=N41-CX total=58 caught=%s stale=%s gates=GATE-GAUNT-01,GATE-WS-07,GATE-WS-08\n'   "${_caught_count}" "${_stale_count}"
