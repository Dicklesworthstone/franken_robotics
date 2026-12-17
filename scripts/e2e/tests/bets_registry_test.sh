#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/bets_registry.sh (N40-31).
# Verifies STD-E2E header/contract, Rule 2/3/6 compliance, --verify-plants arms,
# --dry-run exit 77, e2e_expect_caught coverage, and live bets.toml due counts.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/bets_registry.sh"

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

printf 'bets_registry_test.sh: auditing %s\n' "${TARGET}"

# 1. File exists and is executable
if [ -x "${TARGET}" ]; then
  pass "bets_registry.sh is executable"
else
  fail "bets_registry.sh is missing or not executable"
fi

# 2. Required STD-E2E header fields
HEADER_LINE="$(sed -n '2p' "${TARGET}")"
for token in \
  "bead=N40-31" \
  "milestone=M1" \
  "labels=gauntlet,registry,exit" \
  "gates=GATE-GAUNT-10" \
  "seed=0" \
  "needs=cpu" \
  "plants=bet-held-on-not-run,bet-decider-not-listed,failed-bet-undecided"; do
  case "${HEADER_LINE}" in
    *"${token}"*) pass "header contains ${token}" ;;
    *) fail "header missing ${token} (got: ${HEADER_LINE})" ;;
  esac
done

# 3. Rule 2 (isolated target dir), Rule 3 (disk preflight), Rule 6 (no deletions), no self-recording
if grep -Fq 'frob_target_dir bets-registry' "${TARGET}"; then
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
  fail "bets_registry.sh contains a deleting command (violates Rule 6)"
else
  pass "no deleting commands in bets_registry.sh (Rule 6)"
fi

if grep -E '^[[:space:]]*[^#]*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "bets_registry.sh must never invoke record_gate (STD-E2E self-recording rule)"
else
  pass "never invokes record_gate"
fi

# 4. --verify-plants arms check all 3 plants literally with plant-named cmd & authentic diagnostic proof
# shellcheck disable=SC2016
if grep -Fq 'e2e_plant "bet-held-on-not-run"' "${TARGET}" \
  && grep -Fq 'e2e_plant "bet-decider-not-listed"' "${TARGET}" \
  && grep -Fq 'e2e_plant "failed-bet-undecided"' "${TARGET}" \
  && grep -Fq -- '--name "plant_${plant}"' "${TARGET}" \
  && grep -Fq '"${plant}:driver_rejected"' "${TARGET}" \
  && grep -Fq '_plant_output_proves_catch' "${TARGET}" \
  && grep -Fq 'harness_driver_execution_error' "${TARGET}"; then
  pass "--verify-plants arms cover all 3 plants literally and require libtest failure + plant diagnostic"
else
  fail "--verify-plants arms incomplete"
fi

# 5. All three negative controls run through e2e_assert_libtest_control (no generic e2e_expect_caught)
#    and emit zero unregistered reason= tokens in source.
if grep -E '^[[:space:]]*[^#]*\be2e_expect_caught\b' "${TARGET}" >/dev/null 2>&1; then
  fail "bets_registry.sh must use e2e_assert_libtest_control instead of generic e2e_expect_caught"
else
  pass "no generic e2e_expect_caught calls (hardened with e2e_assert_libtest_control)"
fi

# shellcheck disable=SC2016
if grep -Fq '_run_bets_plant "bet-held-on-not-run" "RC-46"' "${TARGET}" \
  && grep -Fq '_run_bets_plant "bet-decider-not-listed" "RC-47"' "${TARGET}" \
  && grep -Fq '_run_bets_plant "failed-bet-undecided" "RC-48"' "${TARGET}" \
  && grep -Fq 'e2e_assert_libtest_control "${plant}" "GATE-GAUNT-10" --exact "bets_registry_e2e_driver"' "${TARGET}"; then
  pass "all three plants (RC-46..RC-48) invoke e2e_assert_libtest_control on GATE-GAUNT-10"
else
  fail "missing e2e_assert_libtest_control coverage for RC-46..RC-48"
fi

if grep -E 'reason=[a-z0-9-]+' "${TARGET}" >/dev/null 2>&1; then
  fail "bets_registry.sh contains literal unregistered reason= token"
else
  pass "bets_registry.sh contains zero unregistered reason= literals"
fi

# 6. Every --gate e2e_metric carries an explicit threshold
_bad_metrics="$(python3 -B - "${TARGET}" <<'PY'
import pathlib, re, sys
bad = []
for lineno, line in enumerate(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines(), 1):
    s = line.strip()
    if s.startswith("#") or "e2e_metric " not in s or "--gate" not in s:
        continue
    if not re.search(r'"(==|<=|>=|<|>)"', s):
        bad.append(f"{lineno}: {s}")
print("\n".join(bad))
PY
)"
if [ -z "${_bad_metrics}" ]; then
  pass "every --gate e2e_metric carries an explicit threshold operator"
else
  fail "unthresholded --gate e2e_metric found: ${_bad_metrics}"
fi

# 7. --dry-run exits 77 and prints all 4 steps
_dry_rc=0
_dry_out="$("/bin/bash" "${TARGET}" --dry-run 2>&1)" || _dry_rc=$?
if [ "${_dry_rc}" -eq 77 ]; then
  pass "--dry-run exits 77"
else
  fail "--dry-run exited ${_dry_rc}, expected 77"
fi
for step_tok in "step 1 (unit_tests)" "step 2 (exit_rehearsal)" "step 3 (plants)" "step 4 (evidence_block)"; do
  case "${_dry_out}" in
    *"${step_tok}"*) pass "--dry-run reports ${step_tok}" ;;
    *) fail "--dry-run missing ${step_tok}" ;;
  esac
done

# 8. Source helper and verify live bets.toml due counts equal [2, 3, 7, 20, 14, 3, 1, 2, 1]
# shellcheck source=scripts/e2e/bets_registry.sh
source "${TARGET}"
_counts_out="$(_verify_bets_counts_toml "${REPO_ROOT}/crates/frob-conformance/registry/bets.toml")"
_bad_due="$(printf '%s\n' "${_counts_out}" | awk -F "$(printf '\t')" '$2 != $3 { print $1 ":" $2 "!=" $3 }')"
_n_ms="$(printf '%s\n' "${_counts_out}" | wc -l | tr -d ' ')"
if [ "${_n_ms}" -eq 9 ] && [ -z "${_bad_due}" ]; then
  pass "live bets.toml due counts match M0..M8 = 2,3,7,20,14,3,1,2,1"
else
  fail "due counts mismatch (rows=${_n_ms}, bad=${_bad_due})"
fi

# 9. Verify _plant_output_proves_catch rejects missing cargo (127), compile errors, unrelated/wrong panics, and exit 0
_proof_tmp="$(mktemp -d "${TMPDIR:-/tmp}/bets-plant-proof.XXXXXX")"
_f_empty="${_proof_tmp}/empty.out"
_f_compile="${_proof_tmp}/compile.out"
_f_unrelated="${_proof_tmp}/unrelated.out"
_f_wrong_plant="${_proof_tmp}/wrong_plant.out"
_f_auth="${_proof_tmp}/auth.out"
: > "${_f_empty}"
printf 'error[E0425]: cannot find value in this scope\n' > "${_f_compile}"
printf 'test bets_registry_e2e_driver ... FAILED\nthread panicked at unexpected IO error\n' > "${_f_unrelated}"
printf 'test bets_registry_e2e_driver ... FAILED\nbet-decider-not-listed [BET-09 / GATE-SPARK-01]\n' > "${_f_wrong_plant}"
printf 'test bets_registry_e2e_driver ... FAILED\nbet-held-on-not-run [BET-09 / GATE-SPARK-04]\n' > "${_f_auth}"

_proof_ok=1
if _plant_output_proves_catch 127 "bets_registry_e2e_driver" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]" "${_f_empty}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "bets_registry_e2e_driver" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]" "${_f_compile}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "bets_registry_e2e_driver" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]" "${_f_unrelated}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "bets_registry_e2e_driver" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]" "${_f_wrong_plant}"; then _proof_ok=0; fi
if _plant_output_proves_catch 0 "bets_registry_e2e_driver" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]" "${_f_auth}"; then _proof_ok=0; fi
if ! _plant_output_proves_catch 101 "bets_registry_e2e_driver" "bet-held-on-not-run [BET-09 / GATE-SPARK-04]" "${_f_auth}"; then _proof_ok=0; fi

if [ "${_proof_ok}" -eq 1 ]; then
  pass "_plant_output_proves_catch refuses exit 127, compile failures, wrong/unrelated panics, and exit 0"
else
  fail "_plant_output_proves_catch accepted a bogus failure or rejected an authentic plant catch"
fi

printf 'bets_registry_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
