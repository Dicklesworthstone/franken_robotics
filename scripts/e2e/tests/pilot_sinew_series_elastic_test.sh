#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/pilot_sinew_series_elastic.sh (N15b-19 / PILOT-SINEW-01).
# Never compiles Rust locally and never deletes any file or directory (AGENTS.md Rules 1 & 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/pilot_sinew_series_elastic.sh"
PROTO="${REPO_ROOT}/docs/pilots/sinew-series-elastic.md"
EXPECTED_PROTO_B3="0c179dc5f73bc539ac1b44d57df6a7351e6ef44a7b83c04de5b67898f908ca24"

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

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n15b-19-selftest-$$"
mkdir -p "${SCRATCH_BASE}/logs"

# 1. Syntax check & executable bit
if bash -n "$TARGET"; then
  pass "bash_syntax_ok"
else
  fail "bash_syntax_ok"
fi
if [ -x "$TARGET" ]; then
  pass "script_executable"
else
  fail "script_executable"
fi

# 2. Required E2E header metadata & Convention-15 --observe compliance
HEADER="$(sed -n '2p' "$TARGET")"
case "$HEADER" in
  *"bead=N15b-19"*"milestone=M6"*"gates=GATE-GAUNT-08"*"plants=explicit-euler,unreflected-rotor"*)
    pass "e2e_header_metadata"
    ;;
  *)
    fail "e2e_header_metadata (got: $HEADER)"
    ;;
esac
check_contains "uses_observe_for_falsifier" "$TARGET" "--observe"
check_contains "uses_frob_disk_preflight" "$TARGET" "frob_disk_preflight"
check_contains "uses_frob_target_dir" "$TARGET" "frob_target_dir"
check_contains "round4_note1_compliance_step" "$TARGET" "compliance_card_without_element_emits_compliance_not_modelled_flag"

# 3. Frozen protocol BLAKE3 immutability
ACTUAL_PROTO_B3="$(b3sum --no-names "$PROTO")"
check_eq "frozen_protocol_blake3_intact" "$ACTUAL_PROTO_B3" "$EXPECTED_PROTO_B3"

# 4. --dry-run exits 77 cleanly without invoking cargo
set +e
E2E_LOGS_ROOT="${SCRATCH_BASE}/logs" bash "$TARGET" --dry-run >"${SCRATCH_BASE}/dry.out" 2>"${SCRATCH_BASE}/dry.err"
DRY_RC=$?
set -e
check_eq "dry_run_exits_77" "$DRY_RC" "77"

# 5. --measure-only runs full live stepping, receipt check, --observe metrics, and both negative controls
set +e
E2E_LOGS_ROOT="${SCRATCH_BASE}/logs" bash "$TARGET" --measure-only >"${SCRATCH_BASE}/meas.out" 2>"${SCRATCH_BASE}/meas.err"
MEAS_RC=$?
set -e
check_eq "measure_only_exits_77" "$MEAS_RC" "77"
check_contains "measure_only_verdict" "${SCRATCH_BASE}/meas.out" "verdict=falsifier-rejected"
check_contains "measure_only_remedy" "${SCRATCH_BASE}/meas.out" "remedy=exact_exponential_linear_update_with_substep_bound"
NDJSON_LOG="$(ls -t "${SCRATCH_BASE}/logs/pilot_sinew_series_elastic"/*.ndjson 2>/dev/null | head -n 1 || true)"
if [ -n "$NDJSON_LOG" ] && [ -f "$NDJSON_LOG" ]; then
  pass "ndjson_log_emitted"
  check_contains "ndjson_has_observed_falsifier_metrics" "$NDJSON_LOG" '"asserted":false'
  check_contains "ndjson_has_zero_failed_assertions" "$NDJSON_LOG" '"asserts_failed":0'
  check_contains "ndjson_has_two_caught_controls" "$NDJSON_LOG" '"controls_caught":2'
else
  fail "ndjson_log_emitted"
fi

# 6. Planted negative controls fail non-zero under E2E_PLANT_FAILURE (proving --verify-plants catches both)
for plant in explicit-euler unreflected-rotor; do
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
