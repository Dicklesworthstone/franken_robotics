#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/ka_delivery_registry.sh (N41-KA).
# Verifies STD-E2E header/contract, Rule 2/3/6 compliance, dry-run exit 77,
# run-all.sh selection & milestone propagation, live 40-row integrity (KA-882..=KA-921),
# and all three scratch plant mutators without running cargo.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/ka_delivery_registry.sh"
RUN_ALL="${REPO_ROOT}/scripts/e2e/run-all.sh"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf '  PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf '  FAIL: %s\n' "$1" >&2
}

printf 'ka_delivery_registry_test.sh: auditing %s\n' "${TARGET}"

# 1. File exists and is executable
if [ -x "${TARGET}" ]; then
  pass "ka_delivery_registry.sh is executable"
else
  fail "ka_delivery_registry.sh is missing or not executable"
fi

# 2. Required STD-E2E header fields
HEADER_LINE="$(sed -n '2p' "${TARGET}")"
for token in \
  "bead=N41-KA" \
  "milestone=M0" \
  "labels=gauntlet,registry" \
  "gates=GATE-GAUNT-02,GATE-WS-07,GATE-WS-08" \
  "seed=0" \
  "needs=cpu" \
  "plants=edited-row-value,private-delivery-file,tag-past-due"; do
  case "${HEADER_LINE}" in
    *"${token}"*) pass "header contains ${token}" ;;
    *) fail "header missing ${token} (got: ${HEADER_LINE})" ;;
  esac
done

# 3. Dedicated --verify-plants arms and e2e_expect_caught coverage across all 3 gates
for plant in "edited-row-value" "private-delivery-file" "tag-past-due"; do
  if grep -Fq -- "e2e_plant \"${plant}\"" "${TARGET}" \
    && grep -Fq -- "--name \"plant_${plant}\"" "${TARGET}" \
    && grep -Fq -- "\"${plant}:" "${TARGET}"; then
    pass "--verify-plants arm for ${plant} uses plant-named cmd and assert"
  else
    fail "--verify-plants arm for ${plant} missing plant-named cmd or assert"
  fi
done

if grep -Fq 'e2e_expect_caught "edited-row-value" --gate "GATE-GAUNT-02"' "${TARGET}" \
  && grep -Fq 'e2e_expect_caught "private-delivery-file" --gate "GATE-WS-07"' "${TARGET}" \
  && grep -Fq 'e2e_expect_caught "tag-past-due" --gate "GATE-WS-08"' "${TARGET}"; then
  pass "all three plants call e2e_expect_caught covering GATE-GAUNT-02, GATE-WS-07, GATE-WS-08"
else
  fail "missing e2e_expect_caught coverage for declared gates"
fi

# 4. Rule 2 (isolated target dir), Rule 3 (disk preflight), Rule 6 (no deletions), no record_gate
if grep -Fq 'frob_target_dir ka-delivery-registry' "${TARGET}"; then
  pass "exports isolated CARGO_TARGET_DIR via frob_target_dir (Rule 2)"
else
  fail "missing frob_target_dir isolation (Rule 2)"
fi

if grep -Fq 'frob_disk_preflight' "${TARGET}"; then
  pass "runs frob_disk_preflight before cargo work (Rule 3)"
else
  fail "missing frob_disk_preflight (Rule 3)"
fi

if grep -E '^[[:space:]]*[^#]*\b(rm|rmdir|unlink)\b' "${TARGET}" >/dev/null 2>&1; then
  fail "ka_delivery_registry.sh contains a deleting command (violates Rule 6)"
else
  pass "no deleting commands in ka_delivery_registry.sh (Rule 6)"
fi

if grep -E '^[[:space:]]*[^#]*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "ka_delivery_registry.sh must never invoke record_gate"
else
  pass "never invokes record_gate"
fi

# 5. Selected by run-all.sh and dry-run exits 77 with milestone propagation
_list_out="$("/bin/bash" "${RUN_ALL}" --script ka_delivery_registry --label registry --milestone M0 --list 2>&1)" || true
case "${_list_out}" in
  *"ka_delivery_registry.sh"*)
    pass "selected by run-all.sh --script ka_delivery_registry --label registry --milestone M0 --list"
    ;;
  *)
    fail "run-all.sh did not select ka_delivery_registry.sh (${_list_out})"
    ;;
esac

_dry_rc=0
_dry_out="$(env -u FROB_MILESTONE -u E2E_THROUGH_MILESTONE -u E2E_MILESTONE "/bin/bash" "${TARGET}" --dry-run 2>&1)" || _dry_rc=$?
if [ "${_dry_rc}" -eq 77 ]; then
  pass "--dry-run exits 77"
else
  fail "--dry-run exited ${_dry_rc}, expected 77"
fi
for tok in "milestone=M0" "step 1 (unit_tests)" "step 2 (printouts)" "step 3 (plants)"; do
  case "${_dry_out}" in
    *"${tok}"*) pass "--dry-run reports ${tok}" ;;
    *) fail "--dry-run missing ${tok}" ;;
  esac
done

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/frob_ka_delivery_selftest.XXXXXX")"

_through_out="$(env -u FROB_MILESTONE -u E2E_THROUGH_MILESTONE -u E2E_MILESTONE E2E_DRY_RUN=1 \
  "/bin/bash" "${RUN_ALL}" --script ka_delivery_registry --label registry --through M1 --logs-dir "${SCRATCH}/logs_m1" 2>&1)" || true
case "${_through_out}" in
  *"[dry-run] milestone=M1"*"exit=77 lint=0"*|*"exit=77 lint=0"*"[dry-run] milestone=M1"*)
    pass "run-all.sh --through M1 propagates milestone=M1 with lint=0"
    ;;
  *)
    fail "run-all.sh --through M1 mismatch (${_through_out})"
    ;;
esac

# 6. Source library helpers and test row dump + all three scratch mutators
# shellcheck source=scripts/e2e/ka_delivery_registry.sh
source "${TARGET}"

_tsv_m0="$(_dump_delivery_rows_tsv "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" "M0")"
_exp_m0="$(printf 'SUMMARY\t40\t27\t13')"
case "${_tsv_m0}" in
  *"${_exp_m0}"*)
    pass "live known_answers.toml has 40 N41-KA rows (27 due at M0, 13 not yet due)"
    ;;
  *)
    fail "live M0 summary mismatch (got: $(printf '%s\n' "${_tsv_m0}" | tail -n 1))"
    ;;
esac

_tsv_m5="$(_dump_delivery_rows_tsv "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" "M5")"
_exp_m5="$(printf 'SUMMARY\t40\t40\t0')"
case "${_tsv_m5}" in
  *"${_exp_m5}"*)
    pass "all 40 N41-KA rows due by M5 (0 not yet due)"
    ;;
  *)
    fail "live M5 summary mismatch (got: $(printf '%s\n' "${_tsv_m5}" | tail -n 1))"
    ;;
esac

cp "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" "${SCRATCH}/ka.toml"
_plant_edited_row_value "${SCRATCH}/ka.toml"
_ka884_block="$(grep -A 8 'id = "KA-884"' "${SCRATCH}/ka.toml" || true)"
case "${_ka884_block}" in
  *"58 rows"*)
    pass "_plant_edited_row_value mutates KA-884 from 59 to 58 rows in scratch"
    ;;
  *)
    fail "_plant_edited_row_value did not mutate KA-884"
    ;;
esac

_plant_private_delivery_file "${SCRATCH}/priv"
if [ -f "${SCRATCH}/priv/crates/frob-conformance/registry/known_answers/delivery.toml" ]; then
  pass "_plant_private_delivery_file creates rogue delivery.toml in scratch"
else
  fail "_plant_private_delivery_file failed"
fi

_plant_tag_past_due "${SCRATCH}/tag"
if grep -Fq "check_k41_19_seed_graph" "${SCRATCH}/tag/crates/frob-conformance/tests/planted_tag_leak.rs"; then
  pass "_plant_tag_past_due writes planted tag leak test in scratch"
else
  fail "_plant_tag_past_due failed"
fi

_f_empty="${SCRATCH}/plant_empty.out"
_f_compile="${SCRATCH}/plant_compile.out"
_f_unrelated="${SCRATCH}/plant_unrelated.out"
_f_wrong="${SCRATCH}/plant_wrong.out"
_f_auth="${SCRATCH}/plant_auth.out"
: > "${_f_empty}"
printf 'error[E0432]: unresolved import\n' > "${_f_compile}"
printf 'test forty_rows_load ... FAILED\nthread panicked at unexpected IO error\n' > "${_f_unrelated}"
printf 'test forty_rows_load ... FAILED\nProvisionalTagPastDue\n' > "${_f_wrong}"
printf 'test forty_rows_load ... FAILED\nKaError { reason: Some(KaSecondFile) }\n' > "${_f_auth}"

_proof_ok=1
if _plant_output_proves_catch 127 "forty_rows_load" "KaSecondFile" "${_f_empty}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "forty_rows_load" "KaSecondFile" "${_f_compile}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "forty_rows_load" "KaSecondFile" "${_f_unrelated}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "forty_rows_load" "KaSecondFile" "${_f_wrong}"; then _proof_ok=0; fi
if _plant_output_proves_catch 0 "forty_rows_load" "KaSecondFile" "${_f_auth}"; then _proof_ok=0; fi
if ! _plant_output_proves_catch 101 "forty_rows_load" "KaSecondFile" "${_f_auth}"; then _proof_ok=0; fi
if [ "${_proof_ok}" -eq 1 ]; then
  pass "_plant_output_proves_catch refuses exit 127, compile errors, unrelated/wrong panics, and exit 0"
else
  fail "_plant_output_proves_catch accepted a bogus failure or rejected an authentic catch"
fi

printf 'ka_delivery_registry_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
