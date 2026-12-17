#!/usr/bin/env bash
# e2e: bead=N40-31 milestone=M1 labels=gauntlet,registry,exit gates=GATE-GAUNT-10 seed=0 timeout_s=900 needs=cpu plants=bet-held-on-not-run,bet-decider-not-listed,failed-bet-undecided
#
# End-to-end verification of the gate-register side of the 37 bets, reverse index, exit states,
# README bets table check, ExitReport "Bets" section, and three negative controls (N40-31,
# GATE-GAUNT-10, N40-CX RC-46..RC-48):
#   1. Run the `register::bets::` unit test suite (all 12 required unit tests) and the
#      `bets_register` integration suite.
#   2. Run `bets_registry_e2e_driver` to print per-exit status vectors across M0..M8 (unmeasured
#      plus synthetic decisions including BET-18 failed-short at 0.62 `open` before its ADR and
#      `failed-short` after), regenerate the README bets table and exit report "Bets" sections
#      in scratch artifacts, assert all nine due counts (2, 3, 7, 20, 14, 3, 1, 2, 1), and log
#      the digest of `crates/frob-conformance/registry/bets.toml`.
#   3. Plant the three negative controls via `e2e_assert_libtest_control` +
#      `_plant_output_proves_catch` (and verify each under `--verify-plants` via
#      early-exit plant-named arms):
#        - `bet-held-on-not-run` (RC-46): BET-09 declared `held` while decider is `not-run`.
#        - `bet-decider-not-listed` (RC-47): citation of a gate not listed on the bet's row.
#        - `failed-bet-undecided` (RC-48): BET-06 failed decider with no decision blocks M3 report.
#   4. Confirm `bets.toml` and `registries/gates.toml` digests are unchanged and emit D0 evidence
#      JSON (`{claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0}`).
#
# Never mutates the live checkout or invokes the gate-recorder CLI.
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

_plant_output_proves_catch() {
  local exit_code="$1" driver_fn="$2" expected_diag="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${driver_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  return 0
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_verify_bets_counts_toml() {
  local bets_file="$1"
  python3 -B - "${bets_file}" <<'PY'
import pathlib, sys, tomllib
bs = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["bet"]
base = [b for b in bs if b["id"].startswith("BET-") and b["id"][4:].isdigit()]
expected = [("M0", 2), ("M1", 3), ("M2", 7), ("M3", 20), ("M4", 14), ("M5", 3), ("M6", 1), ("M7", 2), ("M8", 1)]
for ms, exp in expected:
    obs = sum(1 for b in base if ms in b["milestones"])
    print(f"{ms}\t{obs}\t{exp}")
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "bets_registry" "N40-31" "$@"
e2e_gate "GATE-GAUNT-10"

BETS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/bets.toml"
GATES_LIVE="${E2E_REPO_ROOT}/registries/gates.toml"
CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] step 1 (unit_tests): %s --lib register::bets:: && %s --test bets_register\n' "${CARGO_CONF[*]}" "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (exit_rehearsal): FROB_BETS_E2E_OUT_DIR=<artifacts>/reports %s --test bets_register -- --ignored --exact bets_registry_e2e_driver\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (plants): bet-held-on-not-run (RC-46), bet-decider-not-listed (RC-47), failed-bet-undecided (RC-48)\n'
  printf '[dry-run] step 4 (evidence_block): verify digests unchanged and emit D0 evidence JSON\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir bets-registry)}"

_verify_single_plant() {
  local plant="$1"
  local expected_diag="$2"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} is refused by bets_registry_e2e_driver"
  _in_workspace e2e_cmd --name "plant_${plant}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_BETS_E2E_PLANT="${plant}" \
    "${CARGO_CONF[@]}" --test bets_register -- --ignored --exact --nocapture bets_registry_e2e_driver
  local out_file="${E2E_WORK_DIR}/plant_${plant}.combined.out"
  _combined_output_file "${out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${plant}:driver_exit" "0" "0" --gate "GATE-GAUNT-10"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "bets_registry_e2e_driver" "${expected_diag}" "${out_file}"; then
    e2e_assert_eq "${plant}:driver_rejected" "rejected:${expected_diag}" "accepted" --gate "GATE-GAUNT-10"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "GATE-GAUNT-10"
  exit 2
}

# ---------------------------------------------------------------------------
# Planted defects (`--verify-plants`): run before Step 1 while zero asserts
# have passed so each arm runs only its targeted plant under a plant-named
# command and assert. Requires exit 101 + named libtest failure + exact
# rejection diagnostic so missing cargo (127), compile failures, and unrelated
# panics fail with `harness_driver_execution_error` + exit 2, never as a false
# caught plant.
# ---------------------------------------------------------------------------
if e2e_plant "bet-held-on-not-run"; then
  _verify_single_plant "bet-held-on-not-run" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]"
fi
if e2e_plant "bet-decider-not-listed"; then
  _verify_single_plant "bet-decider-not-listed" "bet-decider-not-listed [BET-09 / GATE-SPARK-01]"
fi
if e2e_plant "failed-bet-undecided"; then
  _verify_single_plant "failed-bet-undecided" "failed-bet-undecided BET-06"
fi

_bets_digest_start="$(_file_digest "${BETS_LIVE}")"
_gates_digest_start="$(_file_digest "${GATES_LIVE}")"
OUT_DIR="${E2E_ARTIFACTS_DIR}/reports"
mkdir -p "${OUT_DIR}"

# ---------------------------------------------------------------------------
# Step 1: Run register::bets:: unit tests and bets_register integration tests
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run frob-conformance register::bets:: unit tests and bets_register integration tests"
_in_workspace e2e_cmd --name register_bets_unit_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --lib register::bets::
e2e_assert_eq "register_bets_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

_in_workspace e2e_cmd --name bets_register_integration_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test bets_register
e2e_assert_eq "bets_register_integration_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: Rehearse M0..M8 exits, BET-18 failed-short transition, README table
# ---------------------------------------------------------------------------
e2e_step "exit_rehearsal" "Run M0..M8 bet status vectors, BET-18 open->failed-short, README table, and due counts"
_in_workspace e2e_cmd --name bets_registry_e2e_driver -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_BETS_E2E_OUT_DIR="${OUT_DIR}" \
  "${CARGO_CONF[@]}" --test bets_register -- --ignored --exact --nocapture bets_registry_e2e_driver
e2e_assert_eq "bets_registry_e2e_driver_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

_driver_out="${E2E_WORK_DIR}/driver.combined.out"
_combined_output_file "${_driver_out}"

_driver_ok=0
if grep -Fq "BETS_REGISTRY_E2E_OK=1" "${_driver_out}"; then
  _driver_ok=1
fi
e2e_assert_eq "driver_marker_ok" "${_driver_ok}" "1" --gate "GATE-GAUNT-10"

_b18_before=0
if grep -Fq "BET18_BEFORE=open" "${_driver_out}"; then
  _b18_before=1
fi
e2e_assert_eq "bet18_failed_short_open_before_adr" "${_b18_before}" "1" --gate "GATE-GAUNT-10"

_b18_after=0
if grep -Fq "BET18_AFTER=failed-short" "${_driver_out}"; then
  _b18_after=1
fi
e2e_assert_eq "bet18_failed_short_resolved_after_adr" "${_b18_after}" "1" --gate "GATE-GAUNT-10"

e2e_assert_file "readme_bets_m2_written" "${OUT_DIR}/readme_bets_M2.md" --gate "GATE-GAUNT-10"
e2e_assert_file "exit_m3_json_written" "${OUT_DIR}/exit_M3.json" --gate "GATE-GAUNT-10"

_due_tsv="${E2E_WORK_DIR}/due_counts.tsv"
_verify_bets_counts_toml "${BETS_LIVE}" > "${_due_tsv}"
while IFS="$(printf '\t')" read -r _ms _obs _exp; do
  [ -n "${_ms}" ] || continue
  e2e_metric "bets_due_${_ms}" "${_obs}" "bets" "==" "${_exp}" --gate "GATE-GAUNT-10"
done < "${_due_tsv}"

# ---------------------------------------------------------------------------
# Step 3: Negative controls RC-46, RC-47, RC-48 verified via e2e_assert_libtest_control
# ---------------------------------------------------------------------------
_run_bets_plant() {
  local plant="$1"
  local cx="$2"
  local expected_diag="$3"

  e2e_step "plant_${plant}" "Verify planted defect rejected (${cx}): ${plant}"
  _in_workspace e2e_cmd --name "step3_${plant}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_BETS_E2E_PLANT="${plant}" \
    "${CARGO_CONF[@]}" --test bets_register -- --ignored --exact --nocapture bets_registry_e2e_driver || true
  e2e_assert_libtest_control "${plant}" "GATE-GAUNT-10" --exact "bets_registry_e2e_driver"

  local out_file="${E2E_WORK_DIR}/step3_${plant}.combined.out"
  _combined_output_file "${out_file}"
  local matched=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "bets_registry_e2e_driver" "${expected_diag}" "${out_file}"; then
    matched=1
  fi
  e2e_assert_eq "plant_${plant}_diagnostic" "${matched}" "1" --gate "GATE-GAUNT-10"
}

_run_bets_plant "bet-held-on-not-run" "RC-46" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]"
_run_bets_plant "bet-decider-not-listed" "RC-47" "bet-decider-not-listed [BET-09 / GATE-SPARK-01]"
_run_bets_plant "failed-bet-undecided" "RC-48" "failed-bet-undecided BET-06"

# ---------------------------------------------------------------------------
# Step 4: Confirm registries unchanged & emit D0 evidence JSON
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Confirm bets.toml and registries/gates.toml unchanged and emit D0 evidence"
_bets_digest_end="$(_file_digest "${BETS_LIVE}")"
_gates_digest_end="$(_file_digest "${GATES_LIVE}")"
e2e_assert_digest_eq "bets_toml_unchanged" "${_bets_digest_start}" "${_bets_digest_end}" --gate "GATE-GAUNT-10"
e2e_assert_digest_eq "gates_toml_unchanged" "${_gates_digest_start}" "${_gates_digest_end}" --gate "GATE-GAUNT-10"

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","tier":"G0:host","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-10","base_bets":37,"no_kill_bets":4,"due_counts":[2,3,7,20,14,3,1,2,1],"bets_toml_sha256":"%s","gates_toml_sha256":"%s"}\n' \
  "${E2E_SEED}" "${_bets_digest_end}" "${_gates_digest_end}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_tier" "/tier" "G0:host" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_base_bets" "/base_bets" "37" --gate "GATE-GAUNT-10"
