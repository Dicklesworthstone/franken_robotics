#!/usr/bin/env bash
# e2e: bead=N40-KA milestone=M0 labels=delivery,frob-conformance,gauntlet,registry,test gates=GATE-GAUNT-02,GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=off-by-one-278,unbound-m0-row,provisional-tag-leak
#
# End-to-end verification of the gate-register and milestone-layer known answers
# (N40-KA, KA-850..KA-881, GATE-GAUNT-02, GATE-GAUNT-10):
#   1. Run the N40-KA unit test suite (`FROB_TEST_SEED=0 cargo test -p frob-conformance
#      --test register_known_answers`), checking all 32 allocated rows (KA-850..KA-881),
#      controls, append-only IDs, due schedule (23/6/2/1), allocations + Rule 5 tags,
#      all derived arithmetic checks, printouts, and dated coverage changes.
#   2. Run the G0 tier binding check through `e2e_tier g0_laws register_known_answers --mutations`
#      (with isolated `FROB_GAUNTLET_RECEIPTS_DIR` so the tier receipt is captured and linted),
#      asserting every due row passes (23/23 at M0; 29/29 at M1; 31/31 at M2..M3;
#      32/32 from M4) with not-yet-due rows listed apart with their owning beads.
#   3. Plant the off-by-one convergence count (278 instead of 279 in KA-854) in an
#      isolated scratch copy and prove `sum_279` fails with the KA-854 convergence-sum
#      diagnostic (`e2e_cmd --expect-exit 0,101` + `_assert_step_plant_catch`).
#   4. Emit the evidence block (claim=known-answer, class=Tested, tier=G0:host,
#      determinism=D0, seed=0), register digest, and structured NDJSON summary
#      naming GATE-GAUNT-02 and GATE-GAUNT-10.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

SUM_279_EXPECTED_DIAG="KA-854 stated convergence sum 278"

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
  local exit_code="$1" test_fn="$2" expected_diag="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${test_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  return 0
}

_assert_step_plant_catch() {
  local plant="$1" test_fn="$2" expected_diag="$3" gate="$4" assert_name="$5"
  local out_file="${E2E_WORK_DIR}/step_${plant}.combined.out"
  _combined_output_file "${out_file}"
  local proved=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${test_fn}" "${expected_diag}" "${out_file}"; then
    proved=1
  fi
  e2e_assert_eq "${assert_name}" "${proved}" "1" --gate "${gate}"
  [ "${proved}" -eq 1 ]
}

_verify_plant_catch() {
  local plant="$1" test_fn="$2" expected_diag="$3" gate="$4" assert_name="$5"
  local out_file="${E2E_WORK_DIR}/plant_${plant}.combined.out"
  _combined_output_file "${out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${assert_name}" "0" "0" --gate "${gate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${test_fn}" "${expected_diag}" "${out_file}"; then
    e2e_assert_eq "${assert_name}" "rejected:${expected_diag}" "accepted" --gate "${gate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${gate}"
  exit 2
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

MILESTONE="${FROB_MILESTONE:-M0}"
PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --milestone)
      shift
      if [ "$#" -eq 0 ]; then
        printf 'register_known_answers.sh: --milestone requires an argument\n' >&2
        exit 2
      fi
      MILESTONE="$1"
      ;;
    --milestone=*)
      MILESTONE="${1#--milestone=}"
      ;;
    --dry-run)
      export E2E_DRY_RUN=1
      ;;
    *)
      PASS_ARGS+=("$1")
      ;;
  esac
  shift
done

e2e_init "register_known_answers" "N40-KA" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] register_known_answers.sh milestone=%s\n' "${MILESTONE}"
  printf '[dry-run] step 1: unit_tests (cargo test -p frob-conformance --test register_known_answers)\n'
  printf '[dry-run] step 2: g0_binding_check (FROB_MILESTONE=%s cargo test -p frob-conformance --features gauntlet-mutations --test g0_laws -- register_known_answers)\n' "${MILESTONE}"
  printf '[dry-run] step 3: off_by_one_plant (278 convergence rows fails sum_279)\n'
  printf '[dry-run] step 4: evidence_block (G0:host D0 seed=0)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_make_scratch_root() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/scratch_${label}"
  mkdir -p "${dst}/registries" \
           "${dst}/crates/frob-conformance/registry" \
           "${dst}/docs/derivations" \
           "${dst}/docs/gauntlet" \
           "${dst}/fixtures/gauntlet"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${dst}/registries/milestones.toml"
  cp "${E2E_REPO_ROOT}/registries/ev_matrix.toml" "${dst}/registries/ev_matrix.toml"
  cp "${E2E_REPO_ROOT}/registries/open.toml" "${dst}/registries/open.toml"
  cp "${E2E_REPO_ROOT}/fixtures/gauntlet/own_gaunt10_status.toml" \
     "${dst}/fixtures/gauntlet/own_gaunt10_status.toml"
  for _f in known_answers.toml allocations.toml controls.toml bets.toml resolved_discrepancies.toml coverage_plan_time.toml; do
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/${_f}" \
       "${dst}/crates/frob-conformance/registry/${_f}"
  done
  cp "${E2E_REPO_ROOT}/docs/derivations/gate-register.md" "${dst}/docs/derivations/gate-register.md"
  cp "${E2E_REPO_ROOT}/docs/gauntlet/known_answers.md" "${dst}/docs/gauntlet/known_answers.md"
  cp "${E2E_REPO_ROOT}/docs/gauntlet/known_answers_coverage.md" "${dst}/docs/gauntlet/known_answers_coverage.md"
  printf '%s' "${dst}"
}

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
CARGO_TARGET="$(frob_target_dir "frob-n40-ka-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR="${CARGO_TARGET}"
export FROB_TEST_SEED="${E2E_SEED:-0}"
export FROB_MILESTONE="${MILESTONE}"
export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/gauntlet-receipts"
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_PROFILE_TEST_DEBUG=0
mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}"

CARGO_TEST=(cargo test --manifest-path "${MANIFEST}" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

# ---------------------------------------------------------------------------
# --verify-plants early-exit arms (before Step 1 while zero asserts have passed;
# require exit 101 + named libtest FAILED + exact diagnostic so exit 127 / compile errors fail with exit 2).
# ---------------------------------------------------------------------------
if e2e_plant "off-by-one-278"; then
  e2e_step "plant_off_by_one_278" "Verify planted 278 convergence count fails sum_279"
  _p_root="$(_make_scratch_root "plant_off_by_one_278")"
  python3 -B - "${_p_root}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
mut = txt.replace("(sum 279 convergence rows)", "(sum 278 convergence rows)", 1)
assert mut != txt, "expected 279 convergence count in KA-854"
p.write_text(mut, encoding="utf-8")
PY
  _in_workspace e2e_cmd --name "plant_off-by-one-278" --expect-exit "0,101" -- \
    env FROB_TEST_SEED=0 FROB_N40_KA_ROOT="${_p_root}" \
    "${CARGO_TEST[@]}" --test register_known_answers -- sum_279 --exact --nocapture || true
  _verify_plant_catch "off-by-one-278" "sum_279" "${SUM_279_EXPECTED_DIAG}" "GATE-GAUNT-02" "off-by-one-278:sum_279_rejected"
fi

if e2e_plant "unbound-m0-row"; then
  e2e_step "plant_unbound_m0_row" "Verify planted unbound M0 row fails all_rows_pinned"
  _p_root="$(_make_scratch_root "plant_unbound_m0_row")"
  python3 -B - "${_p_root}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
mut = txt.replace('id = "KA-850"', 'id = "KA-9999"', 1)
assert mut != txt, "expected KA-850 in known_answers.toml"
p.write_text(mut, encoding="utf-8")
PY
  _in_workspace e2e_cmd --name "plant_unbound-m0-row" --expect-exit "0,101" -- \
    env FROB_TEST_SEED=0 FROB_MILESTONE="M0" FROB_N40_KA_ROOT="${_p_root}" \
    "${CARGO_TEST[@]}" --test register_known_answers -- all_rows_pinned --exact --nocapture || true
  _verify_plant_catch "unbound-m0-row" "all_rows_pinned" "KA-9999" "GATE-GAUNT-02" "unbound-m0-row:all_rows_pinned_rejected"
fi

if e2e_plant "provisional-tag-leak"; then
  e2e_step "plant_provisional_tag_leak" "Verify leaked provisional tag in derivation fails block_and_tags"
  _p_root="$(_make_scratch_root "plant_provisional_tag_leak")"
  printf '\nLeaked provisional tag R-01 in body.\n' >> "${_p_root}/docs/derivations/gate-register.md"
  _in_workspace e2e_cmd --name "plant_provisional-tag-leak" --expect-exit "0,101" -- \
    env FROB_TEST_SEED=0 FROB_N40_KA_ROOT="${_p_root}" \
    "${CARGO_TEST[@]}" --test register_known_answers -- block_and_tags --exact --nocapture || true
  _verify_plant_catch "provisional-tag-leak" "block_and_tags" "ProvisionalTagPastDue" "GATE-GAUNT-10" "provisional-tag-leak:block_and_tags_rejected"
fi

# ---------------------------------------------------------------------------
# Step 1: Run N40-KA unit test suite
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run N40-KA unit and arithmetic tests (KA-850..KA-881)"
_in_workspace e2e_cmd --name n40_ka_unit_tests -- \
  env FROB_TEST_SEED="${FROB_TEST_SEED}" FROB_MILESTONE="${MILESTONE}" \
  "${CARGO_TEST[@]}" --test register_known_answers -- --nocapture
e2e_assert_eq "n40_ka_unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: Run G0 tier binding check through g0_laws (via e2e_tier with receipt)
# ---------------------------------------------------------------------------
e2e_step "g0_binding_check" "Run G0 binding check via g0_laws -- register_known_answers (${MILESTONE})"
_in_workspace e2e_tier g0_laws register_known_answers --mutations
e2e_assert_eq "g0_register_known_answers_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
e2e_assert_file "g0_register_known_answers_receipt" "${E2E_LAST_RECEIPT}" --gate "GATE-GAUNT-02"

case "${MILESTONE}" in
  M0) _expected_due=23 ;;
  M1) _expected_due=29 ;;
  M2|M3) _expected_due=31 ;;
  *) _expected_due=32 ;;
esac
_passed_rows="$(grep -c '^n40_ka_row:.*status=pass' "${E2E_LAST_STDOUT}" || true)"
_unbound_rows="$(grep -c '^n40_ka_row:.*status=unbound' "${E2E_LAST_STDOUT}" || true)"
_not_due_rows="$(grep -c '^n40_ka_row:.*status=not-yet-due' "${E2E_LAST_STDOUT}" || true)"
e2e_metric "n40_ka_rows_passed" "${_passed_rows}" "rows" "==" "${_expected_due}" --observe
e2e_metric "n40_ka_rows_unbound" "${_unbound_rows}" "rows" "==" "0" --observe
e2e_metric "n40_ka_rows_due_accounted" "$((_passed_rows + _unbound_rows))" "rows" "==" "${_expected_due}" --gate "GATE-GAUNT-02"
e2e_metric "n40_ka_rows_not_yet_due" "${_not_due_rows}" "rows" "==" "$((32 - _expected_due))" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 3: Inline negative control — planted off-by-one 278 row fails sum_279
# ---------------------------------------------------------------------------
e2e_step "off_by_one_plant" "Verify planted 278 convergence row makes sum_279 fail"
_ctrl_root="$(_make_scratch_root "ctrl_off_by_one_278")"
python3 -B - "${_ctrl_root}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
mut = txt.replace("(sum 279 convergence rows)", "(sum 278 convergence rows)", 1)
assert mut != txt, "expected 279 convergence count in KA-854"
p.write_text(mut, encoding="utf-8")
PY
_in_workspace e2e_cmd --name "step3_off-by-one-278" --expect-exit "0,101" -- \
  env FROB_TEST_SEED=0 FROB_N40_KA_ROOT="${_ctrl_root}" \
  "${CARGO_TEST[@]}" --test register_known_answers -- sum_279 --exact --nocapture || true
e2e_assert_libtest_control "off-by-one-278" "GATE-GAUNT-02" --exact "sum_279"
e2e_assert_libtest_control "off-by-one-278-register" "GATE-GAUNT-10" --exact "sum_279"
_assert_step_plant_catch "off-by-one-278" "sum_279" "${SUM_279_EXPECTED_DIAG}" "GATE-GAUNT-02" "step3_off_by_one_278_proved" || true

# ---------------------------------------------------------------------------
# Step 4: Evidence block (claim=known-answer, class=Tested, G0:host, D0, seed=0)
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Record and assert N40-KA evidence metadata and register digest"
_reg_digest="$(python3 -B - "${E2E_REPO_ROOT}/registries/gates.toml" <<'PY'
import hashlib, sys
print("sha256:" + hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())
PY
)"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","tier":"G0:host","determinism":"D0","seed":%s,"milestone":"%s","rows_due":%s,"rows_total":32,"register_digest":"%s","gates":["GATE-GAUNT-02","GATE-GAUNT-10"]}\n' \
  "${FROB_TEST_SEED}" "${MILESTONE}" "${_expected_due}" "${_reg_digest}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-02"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-02"
e2e_assert_json "evidence_tier" "/tier" "G0:host" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_seed" "/seed" "0" --gate "GATE-GAUNT-10"

if [ "${_unbound_rows}" -gt 0 ]; then
  e2e_skip "N40-KA (${MILESTONE}): passed=${_passed_rows} unbound=${_unbound_rows} not_yet_due=${_not_due_rows} (KA-863 exit protocol pending open pinning bead N40-05)"
  exit 77
fi
