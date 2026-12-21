#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/pilot_sinew_rotor_hover.sh (N15b-22 / PILOT-SINEW-03).
# Never compiles Rust locally and never deletes any file or directory (AGENTS.md Rules 1 & 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/pilot_sinew_rotor_hover.sh"
PROTO="${REPO_ROOT}/docs/pilots/sinew-rotor-hover.md"
EXPECTED_PROTO_B3="478b9ed0d9d3c05caccb1ba92d062d8c3503b0438e24194bdd628e598206be33"

PASS=0
FAIL=0

pass() { PASS=$((PASS + 1)); printf 'PASS: %s\n' "$1"; }
fail() { FAIL=$((FAIL + 1)); printf 'FAIL: %s\n' "$1" >&2; }

check_eq() {
  local label="$1" actual="$2" expected="$3"
  if [ "$actual" = "$expected" ]; then
    pass "$label"
  else
    fail "$label (got '$actual', expected '$expected')"
  fi
}

check_contains() {
  local label="$1" file="$2" needle="$3"
  if grep -Fq -- "$needle" "$file"; then
    pass "$label"
  else
    fail "$label (missing '$needle' in $file)"
  fi
}

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n15b-22-selftest-$$"
mkdir -p "${SCRATCH_BASE}/logs"

if bash -n "$TARGET"; then pass "bash_syntax_ok"; else fail "bash_syntax_ok"; fi
if [ -x "$TARGET" ]; then pass "script_executable"; else fail "script_executable"; fi

HEADER="$(sed -n '2p' "$TARGET")"
case "$HEADER" in
  *"bead=N15b-22"*"milestone=M6"*"gates=KILL-SINEW-ROTOR,GATE-GAUNT-08"*"plants=no-air-port,hover-only-inflow"*)
    pass "e2e_header_metadata"
    ;;
  *)
    fail "e2e_header_metadata (got: $HEADER)"
    ;;
esac

check_contains "uses_observe_for_falsifier" "$TARGET" "--observe"
check_contains "uses_frob_disk_preflight" "$TARGET" "frob_disk_preflight"
check_contains "uses_frob_target_dir" "$TARGET" "frob_target_dir"

ACTUAL_PROTO_B3="$(b3sum --no-names "$PROTO")"
check_eq "frozen_protocol_blake3_intact" "$ACTUAL_PROTO_B3" "$EXPECTED_PROTO_B3"

set +e
E2E_LOGS_ROOT="${SCRATCH_BASE}/logs" bash "$TARGET" --dry-run >"${SCRATCH_BASE}/dry.out" 2>"${SCRATCH_BASE}/dry.err"
DRY_RC=$?
set -e
check_eq "dry_run_exits_77" "$DRY_RC" "77"

set +e
E2E_LOGS_ROOT="${SCRATCH_BASE}/logs" bash "$TARGET" --measure-only >"${SCRATCH_BASE}/meas.out" 2>"${SCRATCH_BASE}/meas.err"
MEAS_RC=$?
set -e
check_eq "measure_only_exits_77" "$MEAS_RC" "77"
check_contains "measure_only_verdict" "${SCRATCH_BASE}/meas.out" "verdict=falsifier-rejected"
NDJSON_LOG="$(ls -t "${SCRATCH_BASE}/logs/pilot_sinew_rotor_hover"/*.ndjson 2>/dev/null | head -n 1 || true)"
if [ -n "$NDJSON_LOG" ] && [ -f "$NDJSON_LOG" ]; then
  pass "ndjson_log_emitted"
  check_contains "ndjson_has_observed_falsifier_metrics" "$NDJSON_LOG" '"asserted":false'
  check_contains "ndjson_has_zero_failed_assertions" "$NDJSON_LOG" '"asserts_failed":0'
  check_contains "ndjson_has_two_caught_controls" "$NDJSON_LOG" '"controls_caught":2'
  if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
    if "${REPO_ROOT}/target/debug/frob-e2e" lint "$NDJSON_LOG"; then
      pass "frob_e2e_lint_zero_errors"
    else
      fail "frob_e2e_lint_zero_errors"
    fi
  fi
else
  fail "ndjson_log_emitted"
fi

for plant in hover-only-inflow no-air-port; do
  set +e
  E2E_LOGS_ROOT="${SCRATCH_BASE}/logs" E2E_PLANT_FAILURE="$plant" \
    bash "$TARGET" --measure-only >"${SCRATCH_BASE}/plant_${plant}.out" 2>"${SCRATCH_BASE}/plant_${plant}.err"
  PRC=$?
  set -e
  if [ "$PRC" -ne 0 ]; then
    pass "plant_${plant}_fails_nonzero"
  else
    fail "plant_${plant}_fails_nonzero (exited 0)"
  fi
done

printf 'Summary: %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
