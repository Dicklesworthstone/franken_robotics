#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/exact_missions.sh (RC2-24).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/exact_missions.sh"

PASS=0
FAIL=0

check() {
  local name="$1"
  shift
  if "$@"; then
    printf 'PASS: %s\n' "$name"
    PASS=$((PASS + 1))
  else
    printf 'FAIL: %s\n' "$name" >&2
    FAIL=$((FAIL + 1))
  fi
}

check "script_exists_and_executable" test -x "$TARGET"
check "bash_syntax" bash -n "$TARGET"
check "header_metadata" grep -q '^# e2e: bead=RC2-24 ' "$TARGET"
check "builds_nothing" bash -c "! grep -E '(^|[[:space:]])cargo[[:space:]]' '$TARGET'"
check "no_rm_outside_scratch" bash -c "! grep -E '(^|[[:space:]])(rm|rmdir|unlink)[[:space:]]' '$TARGET'"
check "logs_e2elog_schema" grep -q 'frob\.e2elog/1' "$TARGET"
check "supports_verify_plants" grep -q -- '--verify-plants' "$TARGET"
check "mentions_20_mutations" grep -q 'assert len(mutations) == 20' "$TARGET"

DRY_OUT="$(bash "$TARGET" --dry-run)"
check "dry_run_docking_cli" bash -c 'printf "%s\n" "$1" | grep -q "frob mission new --template docking"' _ "$DRY_OUT"
check "dry_run_stance_cli" bash -c 'printf "%s\n" "$1" | grep -q "frob mission new --template stance"' _ "$DRY_OUT"
check "dry_run_mcp" bash -c 'printf "%s\n" "$1" | grep -q "frob-mcp --stdio-once"' _ "$DRY_OUT"
check "dry_run_verify" bash -c 'printf "%s\n" "$1" | grep -q "frob-verify --json"' _ "$DRY_OUT"
check "no_braced_default_bug" bash -c "! grep -F '\${9:-{}}' '$TARGET'"
if command -v shellcheck >/dev/null 2>&1; then
  check "shellcheck_warning_clean" shellcheck -S warning "$TARGET"
fi

# Regression test: _log_event must preserve nonempty JSON detail without trailing '}'.
test_log_event_nonempty_detail_json() (
  set -euo pipefail
  local tmpdir logfile
  tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/frob-exact-missions-test-XXXXXX")"
  logfile="${tmpdir}/events.jsonl"
  LOG_FILE="$logfile"
  RUN_ID="selftest-1"
  eval "$(awk '/^_load_avg_1m\(\)/,/^}$/' "$TARGET")"
  eval "$(awk '/^_log_event\(\)/{p=1} p{print} p && /^PY$/{saw_py=1; next} p && saw_py && /^}$/{exit}' "$TARGET")"
  _log_event "s1" "k1" "frob mission check" 0 "in1" "out1" 12 "pass" '{"ok":true,"cells":{"included":1}}'
  _log_event "s2" "k2" "frob mission show" 0 "in2" "out2" 5 "pass"
  python3 - "$logfile" <<'PY'
import json, sys
lines = [json.loads(line) for line in open(sys.argv[1], encoding="utf-8")]
assert len(lines) == 2, f"expected 2 records, got {len(lines)}"
assert lines[0]["schema"] == "frob.e2elog/1"
assert lines[0]["detail"] == {"ok": True, "cells": {"included": 1}}, f"corrupted detail: {lines[0]}"
assert lines[1]["detail"] == {}, f"expected empty object default: {lines[1]}"
PY
)
check "log_event_nonempty_detail_json" test_log_event_nonempty_detail_json

printf 'exact_missions_test.sh: %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
