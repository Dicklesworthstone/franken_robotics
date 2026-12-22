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
check "plants_log_verifier_cmds" bash -c 'grep -q "plant1_verify_losing_as_winning" "$1" && grep -q "plant3_verify_float_dual" "$1"' _ "$TARGET"

DRY_OUT="$(bash "$TARGET" --dry-run)"
check "dry_run_docking_cli" bash -c 'printf "%s\n" "$1" | grep -q "frob mission new --template docking"' _ "$DRY_OUT"
check "dry_run_stance_cli" bash -c 'printf "%s\n" "$1" | grep -q "frob mission new --template stance"' _ "$DRY_OUT"
check "dry_run_mcp" bash -c 'printf "%s\n" "$1" | grep -q "frob-mcp --stdio-once"' _ "$DRY_OUT"
check "dry_run_verify" bash -c 'printf "%s\n" "$1" | grep -q "frob-verify --json"' _ "$DRY_OUT"
check "no_braced_default_bug" bash -c "! grep -F '\${9:-{}}' '$TARGET'"
if command -v shellcheck >/dev/null 2>&1; then
  check "shellcheck_warning_clean" shellcheck -S warning "$TARGET"
fi

# Regression test: emitted frob.e2elog/1 lifecycle passes both structured-evidence checks AND
# real `frob-e2e lint` with 0 findings (when a pre-built frob-e2e binary is present).
test_e2elog_lifecycle_and_real_lint() (
  set -euo pipefail
  local tmpdir logfile helper_file
  tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/frob-exact-missions-test-XXXXXX")"
  logfile="${tmpdir}/events.ndjson"
  helper_file="${tmpdir}/helpers.sh"
  : > "$logfile"
  LOG_FILE="$logfile"
  RUN_ID="selftest-1"
  E2E_SEED="0"
  VERIFY_PLANTS="1"
  SCRIPT_T0_MS="1000"
  SUMMARY_WRITTEN="0"
  awk '/^_load_avg_1m\(\)/,/^trap _log_finish EXIT$/' "$TARGET" | sed '$d' > "$helper_file"
  # shellcheck disable=SC1090
  source "$helper_file"

  _log_start --verify-plants
  _log_step "cli_docking" "CLI docking selftest"
  local fake_out="${tmpdir}/cmd1.stdout"
  local fake_err="${tmpdir}/cmd1.stderr"
  printf '{"ok":true}\n' > "$fake_out"
  : > "$fake_err"
  local out_sha
  out_sha="$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$fake_out")"
  _log_cmd_event "cli_docking" "k1" 0 0 "in1" "$out_sha" 12 "$fake_out" "$fake_err" '{"ok":true,"cells":{"included":1}}' frob mission check demo.fmission
  _log_cmd_event "cli_docking" "k2" 0 0 "in2" "$out_sha" 5 "$fake_out" "$fake_err" "" frob mission show answer.json
  _log_assert "cli_docking" "check_nonempty_detail" "check" "pass" "ok" "ok"
  _log_assert "cli_docking" "plant1_losing_cell" "negative-control" "pass" "reject" "reject" "true"
  _log_finish

  python3 - "$logfile" <<'PY'
import hashlib, json, re, sys
raw = open(sys.argv[1], "rb").read()
lines = [ln for ln in raw.decode("utf-8").splitlines() if ln.strip()]
assert len(lines) == 8, f"expected 8 lines (start, step, 2 cmd, 2 assert, end, summary), got {len(lines)}"
ts_re = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}Z$")
objs = [json.loads(ln) for ln in lines]
for i, o in enumerate(objs):
    assert o["schema"] == "frob.e2elog/1"
    assert o["seq"] == i, f"seq gap at {i}: {o}"
    assert ts_re.match(o["ts"]), f"bad ts: {o['ts']}"
    assert o["script"] == "exact_missions"
    assert o["bead"] == "RC2-24"
    assert o["seed"] == "0"
assert objs[2]["evidence"]["ok"] is True
assert objs[2]["evidence"]["cells"] == {"included": 1}
assert "raw" not in objs[2]["evidence"], f"corrupted detail JSON: {objs[2]}"
assert objs[3]["evidence"]["key"] == "k2"
# Verify body_sha256 matches all bytes before summary line.
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
assert last_nl > 0
expected_sha = hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert objs[-1]["event"] == "summary"
assert objs[-1]["body_sha256"] == expected_sha
assert objs[-1]["asserts_passed"] == 2
assert objs[-1]["controls_caught"] == 1
PY

  local linter="${FROB_E2E_BIN:-}"
  if [ -z "$linter" ]; then
    for cand in \
      "${REPO_ROOT}/target/debug/frob-e2e" \
      "${REPO_ROOT}/target/release/frob-e2e" \
      "${RCH_TARGET_BASE:-/tmp}/frob-e2e/debug/frob-e2e" \
      "/Users/jemanuel/.local/share/frob-rescue/scratch/vlab-rt/n25a08/debug/frob-e2e"; do
      if [ -x "$cand" ]; then
        linter="$cand"
        break
      fi
    done
  fi
  if [ -n "$linter" ] && [ -x "$linter" ]; then
    "$linter" lint --json "$logfile" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("ok") is True and d.get("findings")==[], f"frob-e2e lint failed: {d}"'
  fi
)
check "e2elog_lifecycle_and_real_lint" test_e2elog_lifecycle_and_real_lint

printf 'exact_missions_test.sh: %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
