#!/usr/bin/env bash
# scripts/e2e/tests/sensorium_controls_test.sh — Build-free self-test for scripts/e2e/sensorium_controls.sh (N20-CX).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
TARGET="$ROOT/scripts/e2e/sensorium_controls.sh"

PASS=0
FAIL=0
TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/frob-n20-cx-test.XXXXXX")"
trap 'rm -rf "$TMP_ROOT"' EXIT

ok() {
  PASS=$((PASS + 1))
  printf '  PASS: %s\n' "$1"
}

bad() {
  FAIL=$((FAIL + 1))
  printf '  FAIL: %s\n' "$1" >&2
}

check_eq() {
  local label="$1" want="$2" got="$3"
  if [[ "$want" == "$got" ]]; then
    ok "$label ($got)"
  else
    bad "$label (got='$got', expected='$want')"
  fi
}

# 1. Dry-run exits 77.
LOG_DRY="$TMP_ROOT/logs-dry"
dry_rc=0
E2E_LOGS_ROOT="$LOG_DRY" /bin/bash "$TARGET" --dry-run >"$TMP_ROOT/dry.out" 2>"$TMP_ROOT/dry.err" || dry_rc=$?
check_eq "dry_run_exits_77" "77" "$dry_rc"

# 2. Build-free happy path exits 0 and passes frob-e2e lint cleanly (0 findings).
LOG_CLEAN="$TMP_ROOT/logs-clean"
clean_rc=0
E2E_LOGS_ROOT="$LOG_CLEAN" FROB_N20_CX_BUILD_FREE=1 /bin/bash "$TARGET" >"$TMP_ROOT/clean.out" 2>"$TMP_ROOT/clean.err" || clean_rc=$?
check_eq "happy_exit_0" "0" "$clean_rc"

LATEST_FILE="$LOG_CLEAN/sensorium_controls/LATEST"
if [[ -f "$LATEST_FILE" ]]; then
  ok "latest_pointer_exists"
else
  bad "latest_pointer_missing"
fi

NDJSON_PATH="$LOG_CLEAN/sensorium_controls/$(cat "$LATEST_FILE").ndjson"
if [[ -f "$NDJSON_PATH" ]]; then
  ok "ndjson_exists"
else
  bad "ndjson_missing ($NDJSON_PATH)"
fi

E2E_BIN="${FROB_E2E_TOOL:-}"
if [[ -z "$E2E_BIN" ]] && [[ -x "$ROOT/target/debug/frob-e2e" ]]; then
  E2E_BIN="$ROOT/target/debug/frob-e2e"
fi
if [[ -n "$E2E_BIN" ]] && [[ -x "$E2E_BIN" ]]; then
  lint_rc=0
  "$E2E_BIN" lint "$NDJSON_PATH" >"$TMP_ROOT/lint.out" 2>&1 || lint_rc=$?
  check_eq "frob_e2e_lint_clean" "0" "$lint_rc"
fi

sum_check="$(python3 -B - "$NDJSON_PATH" <<'PY'
import json, pathlib, sys
rows = [json.loads(l) for l in pathlib.Path(sys.argv[1]).read_text("utf-8").splitlines() if l.strip()]
summaries = [r for r in rows if r.get("event") == "summary"]
assert len(summaries) == 1, summaries
s = summaries[0]
assert s.get("exit") == 0, s
assert s.get("controls_caught", 0) >= 4, s
print("ok")
PY
)"
check_eq "summary_pass_and_controls_caught" "ok" "$sum_check"

# 3. Planted negative controls exit 1 and pass frob-e2e lint.
for plant in missing-entry missed-history; do
  LOG_P="$TMP_ROOT/logs-${plant}"
  p_rc=0
  E2E_LOGS_ROOT="$LOG_P" FROB_N20_CX_BUILD_FREE=1 /bin/bash "$TARGET" --plant "$plant" >"$TMP_ROOT/${plant}.out" 2>"$TMP_ROOT/${plant}.err" || p_rc=$?
  check_eq "plant_${plant}_exits_1" "1" "$p_rc"
  P_NDJSON="$LOG_P/sensorium_controls/$(cat "$LOG_P/sensorium_controls/LATEST").ndjson"
  if [[ -n "$E2E_BIN" ]] && [[ -x "$E2E_BIN" ]]; then
    plint_rc=0
    "$E2E_BIN" lint "$P_NDJSON" >"$TMP_ROOT/lint_${plant}.out" 2>&1 || plint_rc=$?
    check_eq "frob_e2e_lint_${plant}" "0" "$plint_rc"
  fi
done

printf 'sensorium_controls_test.sh: %d passed, %d failed\n' "$PASS" "$FAIL"
[[ "$FAIL" -eq 0 ]]
