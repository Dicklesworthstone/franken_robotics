#!/usr/bin/env bash
# e2e: bead=N40-CX milestone=M0 labels=delivery,registry gates=GATE-GAUNT-01,GATE-GAUNT-10 seed=0 timeout_s=900 needs=cpu plants=inert-plant,drop-plant,private-field,stale-tag
#
# End-to-end verification of the Gate-Register and Milestone-Layer negative-control
# registry (N40-CX, CX-438..CX-507, slugs RC-01..RC-70, §40.1, §40.7, §43.2, §38.11,
# GATE-GAUNT-01, GATE-GAUNT-10):
#
#   1. unit-tests       Run `FROB_TEST_SEED=0 cargo test -p frob-conformance --test register_controls`
#                       covering all 7 named tests and all 70 per-row cases (cx_438_*..cx_507_*).
#   2. seed-and-bite    Seed an isolated scratch copy twice (verifying D0 byte-for-byte
#                       idempotency), run PO-GAUNT-03 join and BD-025 validation, apply each
#                       due closed-bead plant on a fresh scratch copy, assert caught/pending/stale
#                       accounting at TARGET_MILESTONE, and confirm live gates.toml unchanged.
#   3. planted-defects  Verify all four declared plants on isolated scratch copies through
#                       `e2e_cmd --expect-exit 0,101` + `_plant_output_proves_catch`: inert-plant
#                       (no-op edit script must be reported not caught), drop-plant,
#                       private-field (`caught_by`), and stale-tag.
#   4. summary          Confirm live checkout registries are byte-unchanged, emit metrics
#                       (caught/due/pending/stale), and write evidence JSON.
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

_is_blake3_hex() {
  local val="$1"
  [ "${#val}" -eq 64 ] || return 1
  case "${val}" in
    *[!0-9a-f]*) return 1 ;;
  esac
  return 0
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
      [ "$#" -ge 2 ] || { printf 'register_controls.sh: --milestone requires a value\n' >&2; exit 2; }
      TARGET_MILESTONE="$2"
      shift 2
      ;;
    --milestone=*)
      TARGET_MILESTONE="${1#--milestone=}"
      shift
      ;;
    *)
      INIT_ARGS=("${INIT_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

e2e_init "register_controls" "N40-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-10"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

GATES_LIVE="${E2E_REPO_ROOT}/registries/gates.toml"
CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N40-CX milestone=%s seed=%s gates=GATE-GAUNT-01,GATE-GAUNT-10\n' "${TARGET_MILESTONE}" "${E2E_SEED}"
  printf '[dry-run] step 1 (unit-tests): %s --test register_controls\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-bite): %s --test register_controls -- --ignored --exact --nocapture e2e_n40_cx_verify_and_seed\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (planted-defects): inert-plant, drop-plant, private-field, stale-tag\n'
  printf '[dry-run] step 4 (summary): verify live registries unchanged and emit caught/due/pending/stale metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir register-controls)}"

# Early-exit `--verify-plants` arms (run before Step 1 emits passing asserts so
# `frob-e2e lint` stays 0 and every failed assert's name contains the active plant name;
# requires exit 101 + named libtest failure + plant-specific rejection diagnostic so
# missing cargo (127), compile errors, and unrelated panics fail as harness errors, never
# as a false "caught").
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  e2e_step "plant-${_pname}" "Verify registry plant ${_pname} is rejected on isolated scratch copy (${_pgate})"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N40_CX_MILESTONE="${TARGET_MILESTONE}" FROB_N40_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test register_controls -- --ignored --exact --nocapture e2e_n40_cx_verify_and_seed || true
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${_pname}:registry_check_exit" "0" "0" --gate "${_pgate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n40_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:registry_check_rejected" "rejected:${_preason}:${_prow}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "inert-plant"; then _run_plant_arm "inert-plant" "GATE-GAUNT-01" "N40-CX binding check not caught" "CX-438"; fi
if e2e_plant "drop-plant"; then _run_plant_arm "drop-plant" "GATE-GAUNT-01" "PlantMissing" "CX-438"; fi
if e2e_plant "private-field"; then _run_plant_arm "private-field" "GATE-GAUNT-10" "Counterexamples::load failed" "caught_by"; fi
if e2e_plant "stale-tag"; then _run_plant_arm "stale-tag" "GATE-GAUNT-10" "ProvisionalTagPastDue" "RC-01"; fi

_gates_digest_start="$(_file_digest "${GATES_LIVE}")"
_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_alloc_digest_start="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: unit-tests — run all 7 named tests and 70 per-row cases
# ---------------------------------------------------------------------------
e2e_step "unit-tests" "Run frob-conformance register_controls unit tests (CX-438..CX-507)"
_in_workspace e2e_cmd --name "register_controls_unit" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_N40_CX_MILESTONE="${TARGET_MILESTONE}" \
  "${CARGO_CONF[@]}" --test register_controls -- --nocapture
e2e_assert_eq "register_controls_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: seed-and-bite — seed scratch copy twice, join, and exercise all 70 rows
# ---------------------------------------------------------------------------
e2e_step "seed-and-bite" "Seed isolated scratch copy twice, verify D0 digest idempotency, join, and evaluate all 70 rows"
_in_workspace e2e_cmd --name "n40_cx_seed_and_bite" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_N40_CX_MILESTONE="${TARGET_MILESTONE}" \
  "${CARGO_CONF[@]}" --test register_controls -- --ignored --exact --nocapture e2e_n40_cx_verify_and_seed
e2e_assert_eq "n40_cx_seed_and_bite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

_seed_out="${E2E_WORK_DIR}/n40_cx_seed.out"
cp "${E2E_LAST_STDOUT}" "${_seed_out}"

_row_count=0
_row_caught=0
_row_pending=0
_row_stale=0
_row_not_caught=0
_summary_seen=0
_summary_total=0
_due_count=0
_caught_count=0
_pending_count=0
_stale_count=0
_gates_blake3=""
_ctrl1_blake3=""
_ctrl2_blake3=""
while IFS= read -r _line; do
  case "${_line}" in
    "RC_ROW "*)
      _row_count=$((_row_count + 1))
      _rcx="$(_kv_field "${_line}" "cx" || true)"
      _rslug="$(_kv_field "${_line}" "slug" || true)"
      _rstatus="$(_kv_field "${_line}" "status" || true)"
      _rbeads="$(_kv_field "${_line}" "beads" || true)"
      case "${_rstatus}" in
        caught)
          _row_caught=$((_row_caught + 1))
          e2e_assert_eq "row:${_rcx}:${_rslug}:caught" "caught" "caught" --cx "${_rcx}" --gate "GATE-GAUNT-10"
          ;;
        pending)
          _row_pending=$((_row_pending + 1))
          printf 'pending: %s (%s %s)\n' "${_rbeads}" "${_rcx}" "${_rslug}"
          e2e_assert_eq "row:${_rcx}:${_rslug}:pending" "pending" "pending" --cx "${_rcx}" --gate "GATE-GAUNT-10"
          ;;
        stale)
          _row_stale=$((_row_stale + 1))
          printf 'stale: %s (%s %s)\n' "${_rbeads}" "${_rcx}" "${_rslug}"
          e2e_assert_eq "row:${_rcx}:${_rslug}:stale" "stale" "stale" --cx "${_rcx}" --gate "GATE-GAUNT-10"
          ;;
        *)
          _row_not_caught=$((_row_not_caught + 1))
          e2e_assert_eq "row:${_rcx}:${_rslug}:caught" "${_rstatus}" "caught" --cx "${_rcx}" --gate "GATE-GAUNT-10"
          ;;
      esac
      ;;
    "RC_SUMMARY "*)
      _summary_seen=1
      _summary_total="$(_kv_field "${_line}" "total" || echo 0)"
      _due_count="$(_kv_field "${_line}" "due" || echo 0)"
      _caught_count="$(_kv_field "${_line}" "caught" || echo 0)"
      _pending_count="$(_kv_field "${_line}" "pending" || echo 0)"
      _stale_count="$(_kv_field "${_line}" "stale" || echo 0)"
      _gates_blake3="$(_kv_field "${_line}" "gates_blake3" || true)"
      _ctrl1_blake3="$(_kv_field "${_line}" "ctrl1_blake3" || true)"
      _ctrl2_blake3="$(_kv_field "${_line}" "ctrl2_blake3" || true)"
      ;;
  esac
done < "${_seed_out}"

e2e_assert_eq "rc_summary_present" "${_summary_seen}" "1" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_row_count_matches_70" "${_row_count}" "70" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_summary_total_matches_rows" "${_summary_total}" "${_row_count}" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_caught_matches_summary" "${_row_caught}" "${_caught_count}" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_pending_matches_summary" "${_row_pending}" "${_pending_count}" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_stale_matches_summary" "${_row_stale}" "${_stale_count}" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_not_caught_zero" "${_row_not_caught}" "0" --gate "GATE-GAUNT-01"
e2e_assert_eq "rc_due_equals_caught_plus_stale" "$((_caught_count + _stale_count))" "${_due_count}" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_due_plus_pending_equals_rows" "$((_due_count + _pending_count))" "${_row_count}" --gate "GATE-GAUNT-10"

_gates_hex_ok=0
_ctrl1_hex_ok=0
_ctrl2_hex_ok=0
if _is_blake3_hex "${_gates_blake3}"; then _gates_hex_ok=1; fi
if _is_blake3_hex "${_ctrl1_blake3}"; then _ctrl1_hex_ok=1; fi
if _is_blake3_hex "${_ctrl2_blake3}"; then _ctrl2_hex_ok=1; fi
e2e_assert_eq "rc_gates_blake3_valid" "${_gates_hex_ok}" "1" --gate "GATE-GAUNT-10"
e2e_assert_eq "rc_ctrl1_blake3_valid" "${_ctrl1_hex_ok}" "1" --gate "GATE-GAUNT-01"
e2e_assert_eq "rc_ctrl2_blake3_valid" "${_ctrl2_hex_ok}" "1" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "scratch_controls_second_seed_noop" "${_ctrl1_blake3}" "${_ctrl2_blake3}" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: planted-defects — verify all 4 negative controls on scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify inert-plant, drop-plant, private-field, and stale-tag are each rejected"
for _pdef in \
  "inert-plant|CX-438|GATE-GAUNT-01|N40-CX binding check not caught|CX-438" \
  "drop-plant|CX-438|GATE-GAUNT-01|PlantMissing|CX-438" \
  "private-field|CX-438|GATE-GAUNT-10|Counterexamples::load failed|caught_by" \
  "stale-tag|CX-438|GATE-GAUNT-10|ProvisionalTagPastDue|RC-01"; do
  IFS='|' read -r _pname _pcx _pgate _preason _prow <<EOF
${_pdef}
EOF
  _in_workspace e2e_cmd --name "step3_${_pname}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N40_CX_MILESTONE="${TARGET_MILESTONE}" FROB_N40_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test register_controls -- --ignored --exact --nocapture e2e_n40_cx_verify_and_seed || true
  e2e_assert_libtest_control "${_pname}" "${_pgate}" --exact "e2e_n40_cx_verify_and_seed"
  _pout="${E2E_WORK_DIR}/step3_${_pname}.combined.out"
  _combined_output_file "${_pout}"
  _pauth=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n40_cx_verify_and_seed" "${_preason}" "${_prow}" "${_pout}"; then
    _pauth=1
  fi
  e2e_assert_eq "plant_${_pname}_authentic_catch" "${_pauth}" "1" --cx "${_pcx}" --gate "${_pgate}"
done

# ---------------------------------------------------------------------------
# Step 4: summary — confirm live registries untouched, emit metrics & evidence
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout registries are byte-unchanged and emit summary metrics and evidence JSON"
_gates_digest_end="$(_file_digest "${GATES_LIVE}")"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_alloc_digest_end="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_end="$(_file_digest "${CONTROLS_LIVE}")"

e2e_assert_digest_eq "gates_toml_unchanged" "${_gates_digest_start}" "${_gates_digest_end}" --gate "GATE-GAUNT-10"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_digest_start}" "${_cx_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "allocations_toml_unchanged" "${_alloc_digest_start}" "${_alloc_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_toml_unchanged" "${_controls_digest_start}" "${_controls_digest_end}" --gate "GATE-GAUNT-01"

e2e_metric "rows_total" "${_row_count}" "rows" "==" "70" --gate "GATE-GAUNT-10"
e2e_metric "rows_due" "${_due_count}" "rows" ">=" "45" --gate "GATE-GAUNT-10"
e2e_metric "rows_caught" "${_caught_count}" "rows" ">=" "30" --gate "GATE-GAUNT-01"
e2e_metric "rows_pending" "${_pending_count}" "rows" ">=" "0" --gate "GATE-GAUNT-10"
e2e_metric "rows_stale" "${_stale_count}" "rows" ">=" "0" --gate "GATE-GAUNT-10"

_evidence_json="${E2E_ARTIFACTS_DIR}/register_controls_summary.json"
python3 -B - "${_evidence_json}" "${TARGET_MILESTONE}" "${_due_count}" "${_caught_count}" "${_pending_count}" "${_stale_count}" "${_gates_blake3}" "${_ctrl1_blake3}" "${_ctrl2_blake3}" "${_row_count}" <<'PY'
import json, pathlib, sys
out_path = pathlib.Path(sys.argv[1])
doc = {
    "bead": "N40-CX",
    "claim": "known-answer",
    "class": "Tested",
    "tier": "G0:host",
    "determinism": "D0",
    "seed": 0,
    "milestone": sys.argv[2],
    "rows_total": int(sys.argv[10]),
    "rows_due": int(sys.argv[3]),
    "rows_caught": int(sys.argv[4]),
    "rows_pending": int(sys.argv[5]),
    "rows_stale": int(sys.argv[6]),
    "gates_blake3": sys.argv[7],
    "controls_seed1_blake3": sys.argv[8],
    "controls_seed2_blake3": sys.argv[9],
    "gates": ["GATE-GAUNT-01", "GATE-GAUNT-10"],
}
out_path.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "summary_evidence_json" "${_evidence_json}" --gate "GATE-GAUNT-10"
printf 'summary: bead=N40-CX milestone=%s total=%s due=%s caught=%s pending=%s stale=%s gates=GATE-GAUNT-01,GATE-GAUNT-10\n' \
  "${TARGET_MILESTONE}" "${_row_count}" "${_due_count}" "${_caught_count}" "${_pending_count}" "${_stale_count}"
