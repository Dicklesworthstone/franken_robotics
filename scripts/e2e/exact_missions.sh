#!/usr/bin/env bash
# e2e: bead=RC2-24 milestone=M1 labels=mission,exact,docking,stance,solid gates=GATE-AUGUR-07 plants=losing-as-winning,merged-observations,float-rounded-dual seed=0 timeout_s=600 needs=cpu
# End-to-end driver for exact docking (NS-22) and rectangular stance (NS-13) missions
# through both CLI (`FROB_BIN`) and MCP (`FROB_MCP_BIN`), with independent offline
# verification (`FROB_VERIFY_BIN`) in a clean process, 20 single-field certificate
# mutations, and `--verify-plants` for all three negative controls.
# Emits `frob.e2elog/1` NDJSON compliant with `schemas/e2e-log.schema.json` and `frob-e2e lint`.
# Builds nothing. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

DRY_RUN=0
VERIFY_PLANTS=0
LOG_FILE=""
WORK_DIR=""
E2E_SEED="${E2E_SEED:-0}"
RAW_ARGV=("$@")

usage() {
  cat <<'EOF'
usage: scripts/e2e/exact_missions.sh [--dry-run] [--verify-plants] [--log FILE] [--work-dir DIR]
Environment:
  FROB_BIN         Path to pre-built `frob` CLI binary (required unless --dry-run)
  FROB_VERIFY_BIN  Path to pre-built `frob-verify` auditor binary (required unless --dry-run)
  FROB_MCP_BIN     Path to pre-built `frob-mcp` binary (optional; auto-sibling of FROB_BIN)
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1; shift ;;
    --verify-plants) VERIFY_PLANTS=1; shift ;;
    --log) LOG_FILE="${2:-}"; shift 2 ;;
    --work-dir) WORK_DIR="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) printf 'exact_missions.sh: unknown option: %s\n' "$1" >&2; exit 2 ;;
  esac
done

if [ "$DRY_RUN" = "1" ]; then
  cat <<'EOF'
frob mission new --template docking --set command_bound=3/4 --set reading_error=1/4 --out <work>/dock_inc.fmission --json --no-daemon
frob mission check <work>/dock_inc.fmission --json --no-daemon
frob mission synthesize <work>/dock_inc.fmission --out-dir <work>/store --key rc24-dock-inc --json --no-daemon
frob mission show <answer_path> --json --no-daemon
frob mission separate <answer_path> --json --no-daemon
frob mission new --template docking --set gains=1,33/32,2 --set reading_error=1/64 --out <work>/dock_ka026.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka026.fmission --out-dir <work>/store --key rc24-dock-ka026 --json --no-daemon
frob mission refute <answer_path> --json --no-daemon
frob mission new --template docking --set command_bound=3/4 --set reading_error=5/16 --out <work>/dock_ka099.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka099.fmission --out-dir <work>/store --key rc24-dock-ka099 --json --no-daemon
frob mission new --template docking --set packet_arrival=3 --out <work>/dock_ka025.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka025.fmission --out-dir <work>/store --key rc24-dock-ka025 --json --no-daemon
frob mission new --template docking --set packet_arrival=3 --set quantifiers=forall-worlds-exists-policy --out <work>/dock_ka098_rev.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka098_rev.fmission --out-dir <work>/store --key rc24-dock-ka098-rev --json --no-daemon
frob mission new --template docking --set command_bound=3/4 --set reading_error=0 --set merge_observations=true --out <work>/dock_merged.fmission --json --no-daemon
frob mission synthesize <work>/dock_merged.fmission --out-dir <work>/store --key rc24-dock-merged --json --no-daemon
frob mission new --template stance --set half_width=1/6..3/10 --out <work>/stance_ns13.fmission --json --no-daemon
frob mission check <work>/stance_ns13.fmission --json --no-daemon
frob mission synthesize <work>/stance_ns13.fmission --out-dir <work>/store --key rc24-stance-ns13 --json --no-daemon
Replay docking and stance with their original keys and verify both replay flags and the audited evidence.
Retry a CLI docking request through MCP and an MCP stance request through the CLI.
frob mission synthesize <work>/stance_ns13.fmission --budget-steps 0 --out-dir <work>/store --key rc24-empty --json --no-daemon (twice)
Retry after changing the mission or a proof in an isolated store (FROB-REF-803 and FROB-REF-819).
Retry with the independently accepted lower proof and query in the upper endpoint slot (FROB-REF-819).
frob mission new --template stance --set half_width=1/20..1/4 --set capacity=250,50,250,50 --set px=-10..10 --set py=15..45 --set quantifiers=forall-loads-exists-stance --out <work>/stance_per_load.fmission --json --no-daemon
Retain all 4 distinct per-load stance witnesses across synthesize/show/separate/replay (CLI and MCP) and refuse a matching-receipt witness tamper (FROB-REF-819).
frob mission show <answer_path> --json --no-daemon
frob mission refute <answer_path> --json --no-daemon
frob mission separate <answer_path> --json --no-daemon
frob-mcp --stdio-once <mission_new/mission_synthesize/mission_show/mission_refute JSON-RPC>
Synthesize KA-099 fresh via MCP, verify audited lower bound 0, reseal stored answer to 1/3, and confirm MCP replay refusal (FROB-REF-819).
frob-verify --json --query <query.json> <bundle.frobcert> (all emitted certificates + 20 altered mutations)
--verify-plants: (1) losing cell claimed winning rejected, (2) merged observations flips docking to impossible, (3) float-rounded dual rejected
EOF
  exit 0
fi

# Resolve pre-built binaries (builds nothing!).
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
if [ -z "${FROB_BIN:-}" ]; then
  if command -v frob >/dev/null 2>&1; then
    FROB_BIN="$(command -v frob)"
  elif [ -x "${REPO_ROOT}/target/release/frob" ]; then
    FROB_BIN="${REPO_ROOT}/target/release/frob"
  elif [ -x "${REPO_ROOT}/target/debug/frob" ]; then
    FROB_BIN="${REPO_ROOT}/target/debug/frob"
  fi
fi
: "${FROB_BIN:?FROB_BIN must point to a pre-built frob CLI binary (this script builds nothing)}"
if [ ! -x "$FROB_BIN" ]; then
  printf 'exact_missions.sh: FROB_BIN is not executable: %s\n' "$FROB_BIN" >&2
  exit 2
fi
BIN_DIR="$(cd "$(dirname "$FROB_BIN")" && pwd -P)"
FROB_VERIFY_BIN="${FROB_VERIFY_BIN:-${BIN_DIR}/frob-verify}"
FROB_MCP_BIN="${FROB_MCP_BIN:-${BIN_DIR}/frob-mcp}"
if [ ! -x "$FROB_VERIFY_BIN" ]; then
  printf 'exact_missions.sh: FROB_VERIFY_BIN is not executable: %s\n' "$FROB_VERIFY_BIN" >&2
  exit 2
fi
if [ ! -x "$FROB_MCP_BIN" ]; then
  printf 'exact_missions.sh: FROB_MCP_BIN is not executable: %s\n' "$FROB_MCP_BIN" >&2
  exit 2
fi

RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)-$$"
if [ -z "$WORK_DIR" ]; then
  WORK_DIR="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-exact-missions-${RUN_ID}"
fi
mkdir -p "${WORK_DIR}/store" "${WORK_DIR}/out" "${WORK_DIR}/mutants"
if [ -z "$LOG_FILE" ]; then
  if [ -n "${E2E_LOGS_ROOT:-}" ]; then
    mkdir -p "${E2E_LOGS_ROOT}/exact_missions"
    LOG_FILE="${E2E_LOGS_ROOT}/exact_missions/${RUN_ID}.ndjson"
    printf '%s\n' "${RUN_ID}" > "${E2E_LOGS_ROOT}/exact_missions/LATEST"
  else
    LOG_FILE="${WORK_DIR}/exact_missions.ndjson"
  fi
fi
mkdir -p "$(dirname "$LOG_FILE")"
: > "$LOG_FILE"

export FROB_MISSION_STORE="${WORK_DIR}/store"
export FROB_STORE="${FROB_STORE:-${WORK_DIR}/ledger.db}"
CMD_SEQ=0
FAILURES=0
SCRIPT_T0_MS="$(python3 -c 'import time; print(int(time.time()*1000))')"
SUMMARY_WRITTEN=0
SUMMARY_EXIT=0

_sha256_file() {
  local f="$1"
  if [ ! -f "$f" ]; then
    printf ''
    return 0
  fi
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$f" | awk '{print $1}'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$f" | awk '{print $1}'
  else
    python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$f"
  fi
}

_load_avg_1m() {
  uptime | awk -F'load average[s]*:' '{gsub(/^[[:space:]]+/,"",$2); split($2,a,"[ ,]+"); print a[1]}'
}

# Emit script-level start event (line 0, seq 0, schema frob.e2elog/1).
_log_start() {
  local commit="unknown" dirty="false" toolchain="unknown"
  if command -v git >/dev/null 2>&1 && git rev-parse HEAD >/dev/null 2>&1; then
    commit="$(git rev-parse HEAD 2>/dev/null || printf 'unknown')"
    local porcelain
    porcelain="$(git status --porcelain 2>/dev/null || true)"
    if [ -n "$porcelain" ]; then
      dirty="true"
    fi
  fi
  if [ -f "rust-toolchain.toml" ]; then
    toolchain="$(awk -F'"' '/^[[:space:]]*channel[[:space:]]*=/{print $2; exit}' rust-toolchain.toml)"
    [ -n "$toolchain" ] || toolchain="unknown"
  fi
  local plant_tag=""
  if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
    plant_tag="${E2E_PLANT_FAILURE}"
  elif [ "${VERIFY_PLANTS:-0}" = "1" ]; then
    plant_tag="verify-plants"
  fi
  python3 - "$LOG_FILE" "$RUN_ID" "${E2E_SEED:-0}" "$commit" "$dirty" "$toolchain" "$plant_tag" "$@" <<'PY'
import datetime, hashlib, json, os, platform, sys
log_path, run_id, seed, commit, dirty, toolchain, plant_tag = sys.argv[1:8]
argv = sys.argv[8:]
ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
os_name = platform.system() or "unknown"
arch = platform.machine() or "unknown"
fp = hashlib.sha256(f"{os_name}:{arch}".encode("utf-8")).hexdigest()[:16]
rec = {
    "schema": "frob.e2elog/1",
    "ts": ts,
    "seq": 0,
    "run_id": run_id,
    "script": "exact_missions",
    "bead": "RC2-24",
    "step": "",
    "event": "start",
    "seed": str(seed),
    "commit": commit,
    "dirty": dirty == "true",
    "toolchain": toolchain,
    "frob_version": "0.1.0",
    "host": {"os": os_name, "arch": arch, "fingerprint": fp},
    "scale": "small" if os.getenv("E2E_SMALL") == "1" or os.getenv("E2E_QUICK") == "1" else "full",
    "devices": ["cpu"],
    "plant": plant_tag,
    "argv": argv,
}
with open(log_path, "a", encoding="utf-8") as fh:
    fh.write(json.dumps(rec, sort_keys=True, separators=(",", ":")) + "\n")
PY
}

# Emit step start event.
_log_step() {
  local step="$1" title="$2"
  python3 - "$LOG_FILE" "$RUN_ID" "${E2E_SEED:-0}" "$step" "$title" <<'PY'
import datetime, json, sys
log_path, run_id, seed, step, title = sys.argv[1:6]
with open(log_path, "r", encoding="utf-8") as fh:
    seq = sum(1 for line in fh if line.strip())
ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
rec = {
    "schema": "frob.e2elog/1",
    "ts": ts,
    "seq": seq,
    "run_id": run_id,
    "script": "exact_missions",
    "bead": "RC2-24",
    "step": step,
    "event": "start",
    "seed": str(seed),
    "title": title,
}
with open(log_path, "a", encoding="utf-8") as fh:
    fh.write(json.dumps(rec, sort_keys=True, separators=(",", ":")) + "\n")
PY
}

# Emit a schema-valid frob.e2elog/1 `cmd` event with structured mission evidence.
_log_cmd_event() {
  local step="$1" key="$2" exit_code="$3" expected_exit="$4" in_dig="$5" out_dig="$6" wall_ms="$7" out_path="$8" err_path="$9" detail_json="${10:-}"
  shift 10
  [ -n "$detail_json" ] || detail_json='{}'
  local load_avg
  load_avg="$(_load_avg_1m)"
  python3 - "$LOG_FILE" "$RUN_ID" "${E2E_SEED:-0}" "$step" "$key" "$exit_code" "$expected_exit" "$in_dig" "$out_dig" "$wall_ms" "$load_avg" "$out_path" "$err_path" "$detail_json" "$@" <<'PY'
import datetime, json, os, shlex, sys
(
    log_path, run_id, seed, step, key, exit_code, expected_exit,
    in_dig, out_dig, wall_ms, load_avg, out_path, err_path, detail_raw,
) = sys.argv[1:15]
argv = sys.argv[15:]
try:
    detail = json.loads(detail_raw)
    if not isinstance(detail, dict):
        detail = {"value": detail}
except Exception:
    detail = {"raw": detail_raw}
with open(log_path, "r", encoding="utf-8") as fh:
    seq = sum(1 for line in fh if line.strip())
ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
evidence = dict(detail)
evidence["key"] = key
if in_dig:
    evidence["input_digest"] = in_dig
evidence["load_avg_1m"] = load_avg
rec = {
    "schema": "frob.e2elog/1",
    "ts": ts,
    "seq": seq,
    "run_id": run_id,
    "script": "exact_missions",
    "bead": "RC2-24",
    "step": step,
    "event": "cmd",
    "seed": str(seed),
    "argv": argv,
    "cmdline": " ".join(shlex.quote(a) for a in argv),
    "cwd": os.getcwd(),
    "exit": int(exit_code),
    "wall_ms": max(0, int(wall_ms)),
    "evidence": evidence,
}
if expected_exit != "any":
    rec["expected_exit"] = [int(expected_exit)]
if out_path:
    rec["stdout_path"] = out_path
if err_path:
    rec["stderr_path"] = err_path
if out_dig and len(out_dig) == 64:
    rec["stdout_sha256"] = out_dig
with open(log_path, "a", encoding="utf-8") as fh:
    fh.write(json.dumps(rec, sort_keys=True, separators=(",", ":")) + "\n")
PY
}

# Emit a schema-valid frob.e2elog/1 `assert` event.
_log_assert() {
  local step="$1" name="$2" kind="$3" status="$4" observed="$5" expected="$6" caught="${7:-}"
  python3 - "$LOG_FILE" "$RUN_ID" "${E2E_SEED:-0}" "$step" "$name" "$kind" "$status" "$observed" "$expected" "$caught" <<'PY'
import datetime, json, sys
log_path, run_id, seed, step, name, kind, status, observed, expected, caught = sys.argv[1:11]
with open(log_path, "r", encoding="utf-8") as fh:
    lines = [line for line in fh if line.strip()]
seq = len(lines)
ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
rec = {
    "schema": "frob.e2elog/1",
    "ts": ts,
    "seq": seq,
    "run_id": run_id,
    "script": "exact_missions",
    "bead": "RC2-24",
    "step": step,
    "event": "assert",
    "seed": str(seed),
    "name": name,
    "kind": kind,
    "status": status,
    "observed": observed,
    "expected": expected,
}
if kind == "negative-control":
    rec["caught"] = caught == "true"
if status == "fail":
    last_cmd_seq = 0
    for idx, raw in enumerate(lines):
        try:
            if json.loads(raw).get("event") == "cmd":
                last_cmd_seq = idx
        except Exception:
            pass
    rec["first_diff"] = {"path": f"/{name}", "observed": observed, "expected": expected}
    rec["repro"] = {"cmd_seq": last_cmd_seq, "artifacts": []}
with open(log_path, "a", encoding="utf-8") as fh:
    fh.write(json.dumps(rec, sort_keys=True, separators=(",", ":")) + "\n")
PY
}

# Normalize a raw shell status to match scripts/e2e/lib.sh summary/process exits:
#   0 -> 0; 2 or 77 -> preserved; 124 (timeout) or >=128 (signal) -> 2; other nonzero -> 1.
_normalize_exit_code() {
  local raw_rc="$1"
  if [ "$raw_rc" -eq 0 ]; then
    printf '0'
  elif [ "$raw_rc" -eq 2 ] || [ "$raw_rc" -eq 77 ]; then
    printf '%s' "$raw_rc"
  elif [ "$raw_rc" -eq 124 ] || [ "$raw_rc" -ge 128 ]; then
    printf '2'
  else
    printf '1'
  fi
}

# Emit final `end` and `summary` events with exact body_sha256, exit code, and recounts.
# Usage: _log_finish [complete|incomplete] [exit_code]
# Records the summary exit code in SUMMARY_EXIT so process exit always agrees with the log.
_log_finish() {
  local raw_rc=$?
  local completion="${1:-incomplete}"
  local requested_exit="${2:-}"
  if [ "${SUMMARY_WRITTEN:-0}" = "1" ] || [ -z "${LOG_FILE:-}" ] || [ ! -s "${LOG_FILE}" ]; then
    return 0
  fi
  local exit_code
  if [ -n "$requested_exit" ]; then
    exit_code="$(_normalize_exit_code "$requested_exit")"
  elif [ "$completion" = "complete" ] && [ "${FAILURES:-0}" -eq 0 ] && [ "$raw_rc" -eq 0 ]; then
    exit_code=0
  elif [ "$raw_rc" -ne 0 ]; then
    exit_code="$(_normalize_exit_code "$raw_rc")"
  elif [ "${FAILURES:-0}" -ne 0 ]; then
    exit_code=1
  else
    # An incomplete exit with raw_rc=0 (premature exit or direct `_log_finish`
    # before completion) must not report exit 0 or claim gates.
    exit_code=2
  fi
  SUMMARY_WRITTEN=1
  local t1 wall_ms
  t1="$(python3 -c 'import time; print(int(time.time()*1000))')"
  wall_ms=$((t1 - ${SCRIPT_T0_MS:-0}))
  [ "$wall_ms" -ge 0 ] || wall_ms=0
  SUMMARY_EXIT="$(python3 - "$LOG_FILE" "$RUN_ID" "${E2E_SEED:-0}" "$wall_ms" "$completion" "$exit_code" <<'PY'
import datetime, hashlib, json, sys
log_path, run_id, seed, wall_ms, completion, req_exit = sys.argv[1:7]
exit_code = int(req_exit)
raw = open(log_path, "rb").read()
lines = [ln for ln in raw.decode("utf-8").splitlines() if ln.strip()]
ap = af = ask = cc = cm = re = ru = 0
for ln in lines:
    rec = json.loads(ln)
    ev = rec.get("event")
    if ev == "assert":
        st = rec.get("status")
        if st == "pass":
            ap += 1
        elif st == "fail":
            af += 1
        elif st == "skip":
            ask += 1
        if rec.get("kind") == "negative-control":
            if rec.get("caught") is True:
                cc += 1
            elif rec.get("caught") is False:
                cm += 1
    elif ev == "refusal":
        if rec.get("expected") is True:
            re += 1
        else:
            ru += 1

if exit_code == 0 and (af > 0 or cm > 0 or ru > 0):
    exit_code = 1

ts_end = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
end_rec = {
    "schema": "frob.e2elog/1",
    "ts": ts_end,
    "seq": len(lines),
    "run_id": run_id,
    "script": "exact_missions",
    "bead": "RC2-24",
    "step": "",
    "event": "end",
    "seed": str(seed),
    "wall_ms": int(wall_ms),
    "asserts_passed": ap,
    "asserts_failed": af,
}
with open(log_path, "ab") as fh:
    fh.write((json.dumps(end_rec, sort_keys=True, separators=(",", ":")) + "\n").encode("utf-8"))

body_bytes = open(log_path, "rb").read()
body_sha = hashlib.sha256(body_bytes).hexdigest()
ts_sum = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
# EXIT can fire on malformed output or signal after several controls have passed.
first = json.loads(lines[0]) if lines else {}
full_run = first.get("scale") == "full"
planted_run = bool(first.get("plant")) and first.get("plant") != "verify-plants"
measured_ok = (
    full_run
    and not planted_run
    and completion == "complete"
    and exit_code == 0
    and ap > 0
    and af == 0
    and cc > 0
    and cm == 0
    and ru == 0
)
gates = (
    [{"id": "GATE-AUGUR-07", "measured_ok": measured_ok, "controls_caught": cc}]
    if cc > 0
    else []
)
sum_rec = {
    "schema": "frob.e2elog/1",
    "ts": ts_sum,
    "seq": len(lines) + 1,
    "run_id": run_id,
    "script": "exact_missions",
    "bead": "RC2-24",
    "step": "",
    "event": "summary",
    "seed": str(seed),
    "asserts_passed": ap,
    "asserts_failed": af,
    "asserts_skipped": ask,
    "controls_caught": cc,
    "controls_missed": cm,
    "refusals_expected": re,
    "refusals_unexpected": ru,
    "gates": gates,
    "gates_claimable": measured_ok,
    "registries": "of-record",
    "exit": exit_code,
    "wall_ms": int(wall_ms),
    "body_sha256": body_sha,
}
with open(log_path, "ab") as fh:
    fh.write((json.dumps(sum_rec, sort_keys=True, separators=(",", ":")) + "\n").encode("utf-8"))
print(exit_code)
PY
)"
}

_log_on_exit() {
  local raw_rc=$?
  if [ "${SUMMARY_WRITTEN:-0}" = "1" ]; then
    exit "${SUMMARY_EXIT:-$raw_rc}"
  fi
  local exit_code
  exit_code="$(_normalize_exit_code "$raw_rc")"
  if [ "$exit_code" -eq 0 ]; then
    # Reached EXIT without calling `_log_finish complete` (e.g. premature exit 0).
    exit_code=2
  fi
  _log_finish incomplete "$exit_code"
  exit "${SUMMARY_EXIT:-$exit_code}"
}

# On a fatal signal, Bash can pass the last successful command's status
# to EXIT. Give the summary and process an explicit harness failure instead.
trap 'exit 2' HUP INT TERM
trap _log_on_exit EXIT

# Run a command, capture stdout/stderr, measure wall ms, and emit a frob.e2elog/1 cmd + assert.
run_logged() {
  local step="$1" key="$2" in_file="$3" expected_exit="$4"
  shift 4
  CMD_SEQ=$((CMD_SEQ + 1))
  local out_file="${WORK_DIR}/out/${CMD_SEQ}_${step}.stdout"
  local err_file="${WORK_DIR}/out/${CMD_SEQ}_${step}.stderr"
  local t0 t1 wall_ms rc=0
  t0="$(python3 -c 'import time; print(int(time.time()*1000))')"
  "$@" >"$out_file" 2>"$err_file" || rc=$?
  t1="$(python3 -c 'import time; print(int(time.time()*1000))')"
  wall_ms=$((t1 - t0))
  local in_dig out_dig verdict="pass"
  in_dig="$(_sha256_file "$in_file")"
  out_dig="$(_sha256_file "$out_file")"
  if [ "$rc" -eq 124 ] || [ "$rc" -ge 128 ]; then
    verdict="fail"
    FAILURES=$((FAILURES + 1))
  elif [ "$expected_exit" != "any" ] && [ "$rc" -ne "$expected_exit" ]; then
    verdict="fail"
    FAILURES=$((FAILURES + 1))
  fi
  local detail="{}"
  if [ -s "$out_file" ]; then
    detail="$(python3 - "$out_file" <<'PY'
import json, sys
try:
    doc = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception:
    print("{}")
    raise SystemExit(0)
out = {}
if isinstance(doc, dict):
    if "ok" in doc:
        out["ok"] = doc["ok"]
    res = doc.get("result") if isinstance(doc.get("result"), dict) else {}
    if "structuredContent" in res and isinstance(res["structuredContent"], dict):
        sc = res["structuredContent"]
        if "ok" in sc:
            out["ok"] = sc["ok"]
        res = sc.get("result", {})
    if isinstance(res, dict):
        if "included" in res and "excluded" in res and "undecided" in res:
            out["cells"] = {
                "included": len(res.get("included", [])),
                "excluded": len(res.get("excluded", [])),
                "undecided": len(res.get("undecided", [])),
            }
        if "exact_boundary_m" in res and res["exact_boundary_m"] is not None:
            out["exact_boundary_m"] = res["exact_boundary_m"]
        if "certificates" in res and isinstance(res["certificates"], list):
            out["certificate_digests"] = [
                {
                    "cell_id": c.get("cell_id"),
                    "kind": c.get("kind"),
                    "bundle_digest": c.get("bundle_digest"),
                    "verdict": c.get("verdict"),
                }
                for c in res["certificates"]
            ]
    if "overall" in doc:
        out["auditor_verdict"] = doc["overall"]
print(json.dumps(out, sort_keys=True, separators=(",", ":")))
PY
)"
  fi
  _log_cmd_event "$step" "$key" "$rc" "$expected_exit" "$in_dig" "$out_dig" "$wall_ms" "$out_file" "$err_file" "$detail" "$@"
  if [ "$expected_exit" != "any" ]; then
    _log_assert "$step" "exit_${step}" "exit" "$verdict" "$rc" "$expected_exit"
  elif [ "$verdict" = "fail" ]; then
    _log_assert "$step" "exit_${step}" "exit" "fail" "$rc" "no-signal"
  fi
  LAST_OUT="$out_file"
  if [ "$verdict" = "fail" ]; then
    printf 'FAIL [%s]: expected exit %s, got %s (stderr: %s)\n' "$step" "$expected_exit" "$rc" "$(head -n 3 "$err_file" | tr '\n' ' ')" >&2
    if [ "$rc" -eq 124 ] || [ "$rc" -ge 128 ]; then
      return 2
    fi
    return 1
  fi
  return 0
}

verify_certs_from_envelope() {
  local env_file="$1" tag="$2" expected_lb="${3:-}" expected_reason="${4:-}"
  local rows
  rows="$(python3 - "$env_file" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
if doc.get("jsonrpc") == "2.0":
    if "error" in doc or doc.get("result", {}).get("isError"):
        raise SystemExit("MCP call returned an error")
    doc = doc["result"]["structuredContent"]
res = doc.get("result", {})
certs = res.get("certificates", [])
if not certs:
    raise SystemExit("no certificates found in envelope")
for c in certs:
    print(f"{c['cell_id']}\t{c['kind']}\t{c['bundle_path']}\t{c['query_path']}")
PY
)"
  while IFS=$'\t' read -r cid kind bpath qpath; do
    [ -n "$cid" ] || continue
    run_logged "verify_${tag}_${cid}" "verify-${cid}" "$bpath" 0 \
      "$FROB_VERIFY_BIN" --json --query "$qpath" "$bpath"
    local v
    v="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("overall",""))' "$LAST_OUT")"
    if [ "$v" = "accept" ]; then
      _log_assert "verify_${tag}_${cid}" "auditor_accept_${tag}_${cid}" "eq" "pass" "$v" "accept"
    else
      _log_assert "verify_${tag}_${cid}" "auditor_accept_${tag}_${cid}" "eq" "fail" "$v" "accept"
      FAILURES=$((FAILURES + 1))
      return 1
    fi
    printf '%s\t%s\t%s\t%s\n' "$cid" "$kind" "$bpath" "$qpath" >> "${WORK_DIR}/emitted_certs.tsv"
  done <<< "$rows"
  # Each fixed docking exclusion has one independently audited alias-pair proof.
  if [ -n "$expected_lb" ]; then
    local measured
    measured="$(python3 - "$env_file" "$LAST_OUT" "$expected_reason" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as f:
    doc = json.load(f)
if doc.get("jsonrpc") == "2.0":
    if "error" in doc or doc.get("result", {}).get("isError"):
        raise SystemExit("MCP call returned an error")
    doc = doc["result"]["structuredContent"]
if doc.get("ok") is not True:
    raise SystemExit(f"expected ok=true envelope, got {doc.get('ok')!r}")
answer = doc["result"]
with open(sys.argv[2], encoding="utf-8") as f:
    report, = json.load(f)["reports"]
expected_reason = sys.argv[3]
cell, = answer["excluded"]
cert, = answer["certificates"]
if cert["kind"] != "alias-pair" or report["verdict"] != "accept":
    raise SystemExit("expected an accepted alias-pair certificate")
claimed = cell["refutation"]["worst_case_position_error_lb_m"]
audited = report["recomputed_values"]["worst_case_position_error_lb"]
embedded = cert.get("recomputed", {}).get("worst_case_position_error_lb")
if claimed != audited or embedded != audited or not isinstance(claimed, str):
    raise SystemExit(f"docking answer {claimed!r} / embedded {embedded!r} disagrees with auditor {audited!r}")
if expected_reason:
    claimed_reason = cell["refutation"].get("reason")
    audited_reason = report["recomputed_values"].get("reason")
    if claimed_reason != expected_reason or audited_reason != expected_reason:
        raise SystemExit(
            f"docking reason {claimed_reason!r} / auditor {audited_reason!r} != {expected_reason!r}"
        )
print(claimed)
PY
)" || exit 1
    if [ "$measured" != "$expected_lb" ]; then
      _log_assert "$tag" error_lower_bound_m eq fail "$measured" "$expected_lb"
      FAILURES=$((FAILURES + 1))
      return 1
    fi
    _log_assert "$tag" error_lower_bound_m eq pass "$measured" "$expected_lb"
  fi
}

check_synthesis_replay() {
  local tag="$1" first="$2" mission="$3" key="$4" class="$5"
  shift 5
  run_logged "retry_$tag" "$key" "$mission" 0 \
    "$FROB_BIN" mission synthesize "$mission" --out-dir "${WORK_DIR}/store" --key "$key" "$@" --json --no-daemon
  check_retry_result "$tag" "$first" "$class"
}

check_retry_result() {
  local tag="$1" first="$2" class="$3" outcome
  outcome="$(python3 - "$first" "$LAST_OUT" "$class" "$tag" <<'PY'
import json, sys
def envelope(path):
    with open(path, encoding="utf-8") as f:
        doc = json.load(f)
    if doc.get("jsonrpc") == "2.0":
        if "error" in doc or doc["result"].get("isError"):
            raise SystemExit(f"MCP synthesis failed in {path}")
        return doc["result"]["structuredContent"]
    return doc
first, retry = map(envelope, sys.argv[1:3])
expected, tag = sys.argv[3:5]
a, b = first["result"], retry["result"]
checks = {
    "first request": first["ok"] and not first.get("idempotent_replay") and a.pop("replayed_idempotent", None) is False,
    "retry": retry["ok"] and retry.get("idempotent_replay") is True and b.pop("replayed_idempotent", None) is True,
    "original answer": a == b,
    "evidence": first["evidence"]["class"] == expected and first["evidence"] == retry["evidence"],
    "verification": a["all_certificates_verified"] is (expected == "Certified") and bool(a["certificates"]) == (expected == "Certified"),
    "charge": all(retry["cost"][k] == 0 for k in ("cpu_core_s", "gpu_s", "wall_ms")),
}
if expected == "Estimated":
    if tag == "empty":
        checks["budget"] = a["budget_exhausted"] and a["steps_used"] == 0 and bool(a["undecided"])
    elif tag in ("per_load", "per_load_cli_to_mcp"):
        steps = a.get("steps_used")
        checks["per_load_meta"] = (
            a.get("quantifiers") == "forall-loads-exists-stance"
            and (a.get("quantifier_echo") or "").startswith("REVERSED quantifiers (per-payload stance):")
            and a.get("budget_exhausted") is False
            and isinstance(steps, int)
            and not isinstance(steps, bool)
            and 4 <= steps <= 2048
        )
print(next((name for name, passed in checks.items() if not passed), expected))
PY
)" || exit 1
  if [ "$outcome" != "$class" ]; then
    _log_assert replay "retry_$tag" eq fail "$outcome" "$class"
    FAILURES=$((FAILURES + 1))
    return 1
  fi
  _log_assert replay "retry_$tag" eq pass "$outcome" "$class"
}

check_replay_refusal() {
  local tag="$1" expected="$2" reason_name="${3:-}" expected_reason="${4:-}" parsed observed reason
  parsed="$(python3 - "$LAST_OUT" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
if doc.get("jsonrpc") == "2.0":
    if "error" in doc:
        print("jsonrpc-error\t")
        raise SystemExit(0)
    res = doc.get("result", {})
    if res.get("isError") is not True:
        print(f"mcp-isError={res.get('isError')!r}\t")
        raise SystemExit(0)
    doc = res.get("structuredContent", {})
if doc.get("ok") is not False or not isinstance(doc.get("refusal"), dict):
    print(f"ok={doc.get('ok')!r}\t")
    raise SystemExit(0)
ref = doc["refusal"]
code = str(ref.get("code", "")).replace("\n", " ").replace("\t", " ")
obs = str(ref.get("observed", "")).replace("\n", " ").replace("\t", " ")
print(f"{code}\t{obs}")
PY
)" || exit 1
  observed="${parsed%%$'\t'*}"
  reason="${parsed#*$'\t'}"
  if [ "$observed" != "$expected" ]; then
    _log_assert replay "$tag" negative-control fail "$observed" "$expected" false
    FAILURES=$((FAILURES + 1))
    return 1
  fi
  _log_assert replay "$tag" negative-control pass "$observed" "$expected" true
  if [ -n "$reason_name" ]; then
    if [ "$reason" != "$expected_reason" ]; then
      _log_assert replay "$reason_name" eq fail "$reason" "$expected_reason"
      FAILURES=$((FAILURES + 1))
      return 1
    fi
    _log_assert replay "$reason_name" eq pass "$reason" "$expected_reason"
  fi
}

rewrite_stored_answer_and_receipt() {
  local synth_out="$1" store_root="$2" mode="$3"
  python3 -IB - "$synth_out" "$store_root" "$REPO_ROOT" "$mode" <<'PY' || return 1
import json, sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[3]) / "tools/oracle/design_canon"))
from blake3_ref import hash_hex

def encode(doc):
    return json.dumps(doc, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode()

root = Path(sys.argv[2]).resolve()
mode = sys.argv[4]
doc = json.loads(Path(sys.argv[1]).read_bytes())
if doc.get("jsonrpc") == "2.0":
    if "error" in doc or doc.get("result", {}).get("isError"):
        raise SystemExit("MCP synthesis failed")
    doc = doc["result"]["structuredContent"]
answer = Path(doc["result"]["answer_path"]).resolve()
receipt, = (root / "keys").glob("*.json")
if answer.parent.parent != root or receipt.resolve().parent != root / "keys":
    raise SystemExit(f"unexpected store under {root}")
before = answer.read_bytes()
record = json.loads(receipt.read_bytes())
stored = json.loads(before)
if encode(stored) != before or record["answer_digest"] != hash_hex(before):
    raise SystemExit("original answer or receipt digest changed")

if mode == "endpoint":
    lo, hi = stored["certificates"][:2]
    if not (lo["cell_id"].endswith("-lp-primal-lo") and hi["cell_id"].endswith("-lp-primal-hi")
            and lo["query_digest"] != hi["query_digest"]):
        raise SystemExit("expected two distinct primal endpoints")
    for field in ("bundle", "query"):
        src, dst = (Path(item[field + "_path"]).resolve() for item in (lo, hi))
        if src == dst or src.parent != answer.parent or dst.parent != answer.parent:
            raise SystemExit("unexpected endpoint proof paths")
        data = src.read_bytes()
        if hash_hex(data) != lo[field + "_digest"]:
            raise SystemExit("lower endpoint digest changed")
        dst.write_bytes(data)
        print(dst)
    for field in ("bundle_digest", "query_digest", "merkle_root", "recomputed"):
        hi[field] = lo[field]
elif mode == "strict_bound":
    cell, = stored["excluded"]
    refutation = cell["refutation"]
    if refutation["worst_case_position_error_lb_m"] != "0":
        raise SystemExit("expected the strict-boundary infimum before mutation")
    refutation["worst_case_position_error_lb_m"] = "1/3"
elif mode == "per_load_width":
    ws = stored["included"][0]["per_load_witnesses"]
    if len(ws) != 4 or ws[0]["chosen_half_width_m"] == ws[1]["chosen_half_width_m"]:
        raise SystemExit("expected 4 distinct per-load witnesses")
    ws[1]["chosen_half_width_m"] = ws[0]["chosen_half_width_m"]
else:
    raise SystemExit(f"unknown rewrite mode {mode}")

after = encode(stored)
if after == before:
    raise SystemExit(f"rewrite mode {mode} produced identical answer bytes")
record["answer_digest"] = hash_hex(after)
answer.write_bytes(after)
receipt.write_bytes(encode(record))
PY
}

_log_start "${RAW_ARGV[@]+"${RAW_ARGV[@]}"}"
: > "${WORK_DIR}/emitted_certs.tsv"

# ============================================================================
# 0. Planted-failure mode (invoked by `run-all.sh --verify-plants`)
# ============================================================================
if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  case "${E2E_PLANT_FAILURE}" in
    losing-as-winning)
      _log_step "plant_losing_as_winning" "Planted failure: claim losing docking cell (eps=5/16) as winning"
      run_logged "plant_dock_new" "none" "/dev/null" 0 \
        "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=1/4 --out "${WORK_DIR}/dock_inc.fmission" --json --no-daemon
      run_logged "plant_dock_synth" "rc24-plant-dock-inc" "${WORK_DIR}/dock_inc.fmission" 0 \
        "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_inc.fmission" --out-dir "${WORK_DIR}/store" --key rc24-plant-dock-inc --json --no-daemon
      verify_certs_from_envelope "$LAST_OUT" "plant_dock_inc"
      python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" <<'PY'
import os, sys
tsv_path, mut_dir = sys.argv[1:3]
fg_bp, fg_qp = None, None
for line in open(tsv_path, encoding="utf-8"):
    cid, kind, bp, qp = line.rstrip("\n").split("\t")
    if kind == "finite-game":
        fg_bp, fg_qp = bp, qp
        break
assert fg_bp and fg_qp, "missing finite-game cert for losing-as-winning plant"
raw_b = open(fg_bp, encoding="utf-8").read().replace('"reading_error":"1/4"', '"reading_error":"5/16"')
raw_q = open(fg_qp, encoding="utf-8").read().replace('"reading_error":"1/4"', '"reading_error":"5/16"')
open(os.path.join(mut_dir, "plant1_losing_as_winning.frobcert"), "w", encoding="utf-8").write(raw_b)
open(os.path.join(mut_dir, "plant1_losing_as_winning.query.json"), "w", encoding="utf-8").write(raw_q)
PY
      run_logged "plant_losing_as_winning_verify" "plant-losing-as-winning" \
        "${WORK_DIR}/mutants/plant1_losing_as_winning.frobcert" "any" \
        "$FROB_VERIFY_BIN" --json --query "${WORK_DIR}/mutants/plant1_losing_as_winning.query.json" \
        "${WORK_DIR}/mutants/plant1_losing_as_winning.frobcert"
      PLANT_V="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("overall",""))' "$LAST_OUT")"
      if [ "$PLANT_V" = "accept" ]; then
        _log_assert "plant_losing_as_winning" "losing-as-winning:auditor_accept" "eq" "pass" "$PLANT_V" "accept"
      else
        _log_assert "plant_losing_as_winning" "losing-as-winning:auditor_accept" "eq" "fail" "$PLANT_V" "accept"
        FAILURES=$((FAILURES + 1))
      fi
      ;;
    merged-observations)
      _log_step "plant_merged_observations" "Planted failure: merge separating observations on docking"
      run_logged "plant_merged_obs_new" "none" "/dev/null" 0 \
        "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=0 --set merge_observations=true --out "${WORK_DIR}/plant2_merged.fmission" --json --no-daemon
      run_logged "plant_merged_obs_synth" "rc24-plant-merged" "${WORK_DIR}/plant2_merged.fmission" 0 \
        "$FROB_BIN" mission synthesize "${WORK_DIR}/plant2_merged.fmission" --out-dir "${WORK_DIR}/store" --key rc24-plant-merged --json --no-daemon
      PLANT_INC="$(python3 - "$LAST_OUT" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))["result"]
print("included" if len(r["included"]) == 1 and len(r["excluded"]) == 0 else "excluded")
PY
)"
      if [ "$PLANT_INC" = "included" ]; then
        _log_assert "plant_merged_observations" "merged-observations:docking_included" "eq" "pass" "$PLANT_INC" "included"
      else
        _log_assert "plant_merged_observations" "merged-observations:docking_included" "eq" "fail" "$PLANT_INC" "included"
        FAILURES=$((FAILURES + 1))
      fi
      ;;
    float-rounded-dual)
      _log_step "plant_float_rounded_dual" "Planted failure: round Farkas dual multiplier to a float"
      run_logged "plant_stance_new" "none" "/dev/null" 0 \
        "$FROB_BIN" mission new --template stance --set half_width=1/6..3/10 --out "${WORK_DIR}/stance_ns13.fmission" --json --no-daemon
      run_logged "plant_stance_synth" "rc24-plant-stance" "${WORK_DIR}/stance_ns13.fmission" 0 \
        "$FROB_BIN" mission synthesize "${WORK_DIR}/stance_ns13.fmission" --out-dir "${WORK_DIR}/store" --key rc24-plant-stance --json --no-daemon
      verify_certs_from_envelope "$LAST_OUT" "plant_stance"
      PLANT_QP="$(python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" <<'PY'
import os, sys
tsv_path, mut_dir = sys.argv[1:3]
fk_bp, fk_qp = None, None
for line in open(tsv_path, encoding="utf-8"):
    cid, kind, bp, qp = line.rstrip("\n").split("\t")
    if kind == "lp-farkas":
        fk_bp, fk_qp = bp, qp
        break
assert fk_bp and fk_qp, "missing lp-farkas cert for float-rounded-dual plant"
raw = open(fk_bp, encoding="utf-8").read().replace('"multipliers":["0","1/2","1/2"]', '"multipliers":["0",0.5,"1/2"]', 1)
open(os.path.join(mut_dir, "plant3_float_dual.frobcert"), "w", encoding="utf-8").write(raw)
print(fk_qp)
PY
)"
      run_logged "plant_float_rounded_dual_verify" "plant-float-rounded-dual" \
        "${WORK_DIR}/mutants/plant3_float_dual.frobcert" "any" \
        "$FROB_VERIFY_BIN" --json --query "$PLANT_QP" \
        "${WORK_DIR}/mutants/plant3_float_dual.frobcert"
      PLANT_V="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("overall",""))' "$LAST_OUT")"
      if [ "$PLANT_V" = "accept" ]; then
        _log_assert "plant_float_rounded_dual" "float-rounded-dual:auditor_accept" "eq" "pass" "$PLANT_V" "accept"
      else
        _log_assert "plant_float_rounded_dual" "float-rounded-dual:auditor_accept" "eq" "fail" "$PLANT_V" "accept"
        FAILURES=$((FAILURES + 1))
      fi
      ;;
    *)
      printf 'exact_missions.sh: unknown E2E_PLANT_FAILURE: %s\n' "${E2E_PLANT_FAILURE}" >&2
      exit 2
      ;;
  esac
  if [ "$FAILURES" -ne 0 ]; then
    _log_finish incomplete 1
    exit "${SUMMARY_EXIT:-1}"
  fi
  _log_finish incomplete 0
  exit "${SUMMARY_EXIT:-0}"
fi

# ============================================================================
# 1. CLI: Docking template (KA-023/103 included, KA-025 late, KA-026 33/32, KA-099 strict, KA-098 reversed)
# ============================================================================
_log_step "cli_docking" "CLI docking missions (KA-023, 025, 026, 036, 098, 099, 103, 105, 205)"
run_logged "cli_dock_inc_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=1/4 --out "${WORK_DIR}/dock_inc.fmission" --json --no-daemon
run_logged "cli_dock_inc_check" "none" "${WORK_DIR}/dock_inc.fmission" 0 \
  "$FROB_BIN" mission check "${WORK_DIR}/dock_inc.fmission" --json --no-daemon
run_logged "cli_dock_inc_synth" "rc24-dock-inc" "${WORK_DIR}/dock_inc.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_inc.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-inc --json --no-daemon
DOCK_INC_ENV="$LAST_OUT"
verify_certs_from_envelope "$DOCK_INC_ENV" "dock_inc"
DOCK_INC_ANS="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["result"]["answer_path"])' "$DOCK_INC_ENV")"
run_logged "cli_dock_inc_show" "none" "$DOCK_INC_ANS" 0 \
  "$FROB_BIN" mission show "$DOCK_INC_ANS" --json --no-daemon
run_logged "cli_dock_inc_separate" "none" "$DOCK_INC_ANS" 0 \
  "$FROB_BIN" mission separate "$DOCK_INC_ANS" --json --no-daemon

# KA-099 strict boundary eps=5/16 -> excluded
run_logged "cli_dock_ka099_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=5/16 --out "${WORK_DIR}/dock_ka099.fmission" --json --no-daemon
run_logged "cli_dock_ka099_synth" "rc24-dock-ka099" "${WORK_DIR}/dock_ka099.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka099.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka099 --json --no-daemon
DOCK_99_ENV="$LAST_OUT"
verify_certs_from_envelope "$DOCK_99_ENV" "dock_ka099" "0" "observation-overlap"
DOCK_99_ANS="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["result"]["answer_path"])' "$DOCK_99_ENV")"
run_logged "cli_dock_ka099_refute" "none" "$DOCK_99_ANS" 0 \
  "$FROB_BIN" mission refute "$DOCK_99_ANS" --json --no-daemon

# KA-026 third gain 33/32 -> excluded with 1/65 m lower bound
run_logged "cli_dock_ka026_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set gains=1,33/32,2 --set reading_error=1/64 --out "${WORK_DIR}/dock_ka026.fmission" --json --no-daemon
run_logged "cli_dock_ka026_synth" "rc24-dock-ka026" "${WORK_DIR}/dock_ka026.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka026.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka026 --json --no-daemon
DOCK_26_ENV="$LAST_OUT"
verify_certs_from_envelope "$DOCK_26_ENV" "dock_ka026" "1/65" "observation-overlap"

# KA-025 late packet vs KA-098 reversed quantifiers
run_logged "cli_dock_ka025_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set packet_arrival=3 --out "${WORK_DIR}/dock_ka025.fmission" --json --no-daemon
run_logged "cli_dock_ka025_synth" "rc24-dock-ka025" "${WORK_DIR}/dock_ka025.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka025.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka025 --json --no-daemon
DOCK_25_ENV="$LAST_OUT"
verify_certs_from_envelope "$DOCK_25_ENV" "dock_ka025" "1/3" "late-packet"

run_logged "cli_dock_ka098_rev_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set packet_arrival=3 --set quantifiers=forall-worlds-exists-policy --out "${WORK_DIR}/dock_ka098_rev.fmission" --json --no-daemon
run_logged "cli_dock_ka098_rev_synth" "rc24-dock-ka098-rev" "${WORK_DIR}/dock_ka098_rev.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka098_rev.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka098-rev --json --no-daemon
DOCK_98_ENV="$LAST_OUT"
python3 - "$DOCK_25_ENV" "$DOCK_98_ENV" <<'PY'
import json, sys
j = json.load(open(sys.argv[1]))["result"]
r = json.load(open(sys.argv[2]))["result"]
assert len(j["included"]) == 0 and len(j["excluded"]) == 1, f"expected late-packet joint excluded: {j}"
assert len(r["included"]) == 1 and len(r["excluded"]) == 0, f"expected late-packet reversed included: {r}"
assert j["quantifier_echo"] != r["quantifier_echo"], "quantifier echo must differ when reversed"
PY
_log_assert "cli_docking" "quantifier_reversal_flips_docking" "check" "pass" "flipped" "flipped"

# Merged observations -> excluded with 1/3 m lower bound
run_logged "cli_dock_merged_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=0 --set merge_observations=true --out "${WORK_DIR}/dock_merged.fmission" --json --no-daemon
run_logged "cli_dock_merged_synth" "rc24-dock-merged" "${WORK_DIR}/dock_merged.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_merged.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-merged --json --no-daemon
verify_certs_from_envelope "$LAST_OUT" "dock_merged" "1/3" "merged-observations"

# ============================================================================
# 2. CLI: Stance template (NS-13 exact boundary 3/14 m)
# ============================================================================
_log_step "cli_stance" "CLI stance mission (NS-13 exact 3/14 m boundary)"
run_logged "cli_stance_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template stance --set half_width=1/6..3/10 --out "${WORK_DIR}/stance_ns13.fmission" --json --no-daemon
run_logged "cli_stance_check" "none" "${WORK_DIR}/stance_ns13.fmission" 0 \
  "$FROB_BIN" mission check "${WORK_DIR}/stance_ns13.fmission" --json --no-daemon
run_logged "cli_stance_synth" "rc24-stance-ns13" "${WORK_DIR}/stance_ns13.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/stance_ns13.fmission" --out-dir "${WORK_DIR}/store" --key rc24-stance-ns13 --json --no-daemon
STANCE_ENV="$LAST_OUT"
verify_certs_from_envelope "$STANCE_ENV" "stance_ns13"
python3 - "$STANCE_ENV" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))["result"]
assert r["exact_boundary_m"] == "3/14", f"expected 3/14, got {r['exact_boundary_m']}"
assert r["boundary_included"] is True, "3/14 boundary must be closed on included side"
PY
_log_assert "cli_stance" "stance_exact_boundary_3_14" "rational" "pass" "3/14" "3/14"
STANCE_ANS="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["result"]["answer_path"])' "$STANCE_ENV")"
run_logged "cli_stance_show" "none" "$STANCE_ANS" 0 \
  "$FROB_BIN" mission show "$STANCE_ANS" --json --no-daemon
run_logged "cli_stance_refute" "none" "$STANCE_ANS" 0 \
  "$FROB_BIN" mission refute "$STANCE_ANS" --json --no-daemon
run_logged "cli_stance_separate" "none" "$STANCE_ANS" 0 \
  "$FROB_BIN" mission separate "$STANCE_ANS" --json --no-daemon

_log_step replay "Exact mission retries preserve the recorded answer and audited evidence"
check_synthesis_replay dock "$DOCK_INC_ENV" "$WORK_DIR/dock_inc.fmission" rc24-dock-inc Certified
bound_dir="$WORK_DIR/mutants/strict_bound"
bound_cmd=("$FROB_BIN" mission synthesize "$WORK_DIR/dock_ka099.fmission" \
  --out-dir "$bound_dir" --key rc24-strict-bound --json --no-daemon)
run_logged strict_bound_first rc24-strict-bound "$WORK_DIR/dock_ka099.fmission" 0 "${bound_cmd[@]}"
bound_first="$LAST_OUT"
run_logged strict_bound_retry rc24-strict-bound "$WORK_DIR/dock_ka099.fmission" 0 "${bound_cmd[@]}"
check_retry_result strict_bound "$bound_first" Certified
rewrite_stored_answer_and_receipt "$bound_first" "$bound_dir" strict_bound || exit 1
run_logged strict_bound_changed rc24-strict-bound "$WORK_DIR/dock_ka099.fmission" 3 "${bound_cmd[@]}"
check_replay_refusal strict_bound_changed FROB-REF-819
bound_reason="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["refusal"]["observed"])' "$LAST_OUT")" || exit 1
expected_bound_reason="audited proof does not cover the recorded mission cell"
if [ "$bound_reason" != "$expected_bound_reason" ]; then
  _log_assert replay strict_bound_reason eq fail "$bound_reason" "$expected_bound_reason"
  FAILURES=$((FAILURES + 1))
  exit 1
fi
_log_assert replay strict_bound_reason eq pass "$bound_reason" "$expected_bound_reason"
check_synthesis_replay stance "$STANCE_ENV" "$WORK_DIR/stance_ns13.fmission" rc24-stance-ns13 Certified
run_logged cli_empty rc24-empty "$WORK_DIR/stance_ns13.fmission" 0 \
  "$FROB_BIN" mission synthesize "$WORK_DIR/stance_ns13.fmission" --out-dir "$WORK_DIR/store" \
  --key rc24-empty --budget-steps 0 --json --no-daemon
check_synthesis_replay empty "$LAST_OUT" "$WORK_DIR/stance_ns13.fmission" rc24-empty Estimated --budget-steps 0
run_logged retry_conflict rc24-dock-inc "$WORK_DIR/stance_ns13.fmission" 7 \
  "$FROB_BIN" mission synthesize "$WORK_DIR/stance_ns13.fmission" --out-dir "$WORK_DIR/store" \
  --key rc24-dock-inc --json --no-daemon
check_replay_refusal changed_request FROB-REF-803

# Corrupt only an isolated run. Keep every proof used by the offline
# auditor and its twenty mutations intact.
replay_control=("$FROB_BIN" mission synthesize "$WORK_DIR/dock_inc.fmission" \
  --out-dir "$WORK_DIR/mutants/replay" --key rc24-replay-control --json --no-daemon)
run_logged replay_control rc24-replay-control "$WORK_DIR/dock_inc.fmission" 0 "${replay_control[@]}"
python3 - "$LAST_OUT" "$WORK_DIR/mutants/replay" <<'PY'
import json, sys
from pathlib import Path
record = json.loads(Path(sys.argv[1]).read_text())["result"]["certificates"][0]
bundle = Path(record["bundle_path"]).resolve()
if bundle.parent.parent != Path(sys.argv[2]).resolve():
    raise SystemExit("unexpected proof directory")
original = bundle.read_bytes()
changed = original.replace(b'"probe":"5/8"', b'"probe":"1/2"', 1)
if changed == original:
    raise SystemExit("expected docking probe was absent")
bundle.write_bytes(changed)
PY
run_logged retry_changed_proof rc24-replay-control "$WORK_DIR/dock_inc.fmission" 3 "${replay_control[@]}"
check_replay_refusal changed_proof FROB-REF-819

# This time the substituted pair audits successfully and all digests match.
# Only comparison with the requested upper endpoint can catch the substitution.
endpoint_dir="$WORK_DIR/mutants/endpoint"
endpoint_cmd=("$FROB_BIN" mission synthesize "$WORK_DIR/stance_ns13.fmission" \
  --out-dir "$endpoint_dir" --key rc24-endpoints --json --no-daemon)
run_logged endpoint_control rc24-endpoints "$WORK_DIR/stance_ns13.fmission" 0 "${endpoint_cmd[@]}"
endpoint_paths="$(rewrite_stored_answer_and_receipt "$LAST_OUT" "$endpoint_dir" endpoint)" || exit 1
endpoint_bundle="${endpoint_paths%%$'\n'*}"
endpoint_query="${endpoint_paths#*$'\n'}"
run_logged verify_substitution verify-endpoint "$endpoint_bundle" 0 \
  "$FROB_VERIFY_BIN" --json --query "$endpoint_query" "$endpoint_bundle"
run_logged retry_wrong_endpoint rc24-endpoints "$WORK_DIR/stance_ns13.fmission" 3 "${endpoint_cmd[@]}"
check_replay_refusal wrong_endpoint FROB-REF-819
reason="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["refusal"]["observed"])' "$LAST_OUT")" || exit 1
expected_reason="audited proof does not cover the recorded mission cell"
if [ "$reason" != "$expected_reason" ]; then
  _log_assert replay wrong_endpoint_reason eq fail "$reason" "$expected_reason"
  FAILURES=$((FAILURES + 1))
  exit 1
fi
_log_assert replay wrong_endpoint_reason eq pass "$reason" "$expected_reason"

_log_step "cli_stance_per_load" "CLI reversed-quantifier stance retains 4 distinct per-load witnesses across show, separate, and replay"
run_logged "cli_stance_per_load_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template stance \
  --set half_length=1/3 --set half_width=1/20..1/4 --set weight=400 \
  --set capacity=250,50,250,50 --set floor=0 --set px=-10..10 --set py=15..45 \
  --set quantifiers=forall-loads-exists-stance \
  --out "${WORK_DIR}/stance_per_load.fmission" --json --no-daemon
run_logged "cli_stance_per_load_synth" "rc24-stance-per-load" "${WORK_DIR}/stance_per_load.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/stance_per_load.fmission" \
  --out-dir "${WORK_DIR}/store" --key rc24-stance-per-load --json --no-daemon
STANCE_PER_LOAD_ENV="$LAST_OUT"
STANCE_PER_LOAD_ANS="$(python3 - "$STANCE_PER_LOAD_ENV" <<'PY'
import json, sys
env = json.load(open(sys.argv[1], encoding="utf-8"))
assert env["ok"] is True
assert env["evidence"]["class"] == "Estimated", env["evidence"]
r = env["result"]
assert r["quantifiers"] == "forall-loads-exists-stance", r.get("quantifiers")
assert r["quantifier_echo"].startswith("REVERSED quantifiers (per-payload stance):"), r.get("quantifier_echo")
assert r["all_certificates_verified"] is False and r["certificates"] == []
assert r["exact_boundary_m"] is None and r["boundary_included"] is None
assert r["budget_exhausted"] is False
assert isinstance(r["steps_used"], int) and not isinstance(r["steps_used"], bool) and 4 <= r["steps_used"] <= 2048
assert len(r["included"]) == 1 and not r["excluded"] and not r["undecided"]
cell = r["included"][0]
assert cell["id"] == "stance-per-load-included", cell.get("id")
for bad in ("witness_half_width_m", "witness_center_shift_x_m", "vertices"):
    assert bad not in cell, f"unexpected flattened field {bad}"
ws = cell["per_load_witnesses"]
assert len(ws) == 4, len(ws)
assert len({tuple(w["first_moment"]) for w in ws}) == 4
assert ws[0]["chosen_half_width_m"] != ws[1]["chosen_half_width_m"], ws
print(r["answer_path"])
PY
)" || exit 1
_log_assert "cli_stance_per_load" "per_load_four_witnesses" "check" "pass" "4" "4"
run_logged "cli_stance_per_load_show" "none" "$STANCE_PER_LOAD_ANS" 0 \
  "$FROB_BIN" mission show "$STANCE_PER_LOAD_ANS" --json --no-daemon
STANCE_PER_LOAD_SHOW="$LAST_OUT"
run_logged "cli_stance_per_load_separate" "none" "$STANCE_PER_LOAD_ANS" 0 \
  "$FROB_BIN" mission separate "$STANCE_PER_LOAD_ANS" --json --no-daemon
python3 - "$STANCE_PER_LOAD_ENV" "$STANCE_PER_LOAD_SHOW" "$LAST_OUT" <<'PY' || exit 1
import json, sys
synth_r = json.load(open(sys.argv[1], encoding="utf-8"))["result"]
show_r = json.load(open(sys.argv[2], encoding="utf-8"))["result"]
sep_r = json.load(open(sys.argv[3], encoding="utf-8"))["result"]
for name, doc in (("show", show_r), ("separate", sep_r)):
    assert doc["quantifiers"] == "forall-loads-exists-stance", f"{name} quantifiers: {doc.get('quantifiers')}"
    assert doc["quantifier_echo"].startswith("REVERSED quantifiers (per-payload stance):"), f"{name} echo: {doc.get('quantifier_echo')}"
synth = synth_r["included"][0]["per_load_witnesses"]
show = show_r["included"][0]["per_load_witnesses"]
sep_cell = sep_r["separable_cells"][0]
assert show == synth, "mission.show altered per_load_witnesses"
assert sep_cell["per_load_witnesses"] == synth, "mission.separate altered per_load_witnesses"
assert "witness_half_width_m" not in sep_cell, sep_cell
PY
_log_assert "cli_stance_per_load" "per_load_show_separate_parity" "eq" "pass" "4" "4"
check_synthesis_replay per_load "$STANCE_PER_LOAD_ENV" "${WORK_DIR}/stance_per_load.fmission" rc24-stance-per-load Estimated

# Mutate one per-load witness width to match corner 0 while updating the
# receipt digest. Replay must check exact per-load equilibrium and refuse.
per_load_dir="$WORK_DIR/mutants/per_load"
per_load_cmd=("$FROB_BIN" mission synthesize "${WORK_DIR}/stance_per_load.fmission" \
  --out-dir "$per_load_dir" --key rc24-per-load-tamper --json --no-daemon)
run_logged per_load_tamper_control rc24-per-load-tamper "${WORK_DIR}/stance_per_load.fmission" 0 "${per_load_cmd[@]}"
rewrite_stored_answer_and_receipt "$LAST_OUT" "$per_load_dir" per_load_width || exit 1
run_logged retry_tampered_per_load rc24-per-load-tamper "${WORK_DIR}/stance_per_load.fmission" 3 "${per_load_cmd[@]}"
check_replay_refusal tampered_per_load FROB-REF-819
per_load_reason="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["refusal"]["observed"])' "$LAST_OUT")" || exit 1
expected_per_load_reason="inconsistent cells or certificate references"
if [ "$per_load_reason" != "$expected_per_load_reason" ]; then
  _log_assert replay tampered_per_load_reason eq fail "$per_load_reason" "$expected_per_load_reason"
  FAILURES=$((FAILURES + 1))
  exit 1
fi
_log_assert replay tampered_per_load_reason eq pass "$per_load_reason" "$expected_per_load_reason"

# ============================================================================
# 3. MCP: Both templates through frob-mcp --stdio-once
# ============================================================================
_log_step "mcp_missions" "MCP mission_synthesize for docking and stance"
mcp_synthesize() {
  local step="$1" mission="$2" key="$3" store="${4:-$WORK_DIR/store}" request
  request="$(python3 - "$step" "$mission" "$store" "$key" <<'PY'
import json, sys
step, mission, store, key = sys.argv[1:]
args = {"mission": mission, "out_dir": store, "idempotency_key": key}
print(json.dumps({"jsonrpc": "2.0", "id": step, "method": "tools/call",
                  "params": {"name": "mission_synthesize", "arguments": args}}))
PY
)"
  run_logged "$step" "$key" "$mission" 0 "$FROB_MCP_BIN" --clusters all --stdio-once "$request"
}

mcp_synthesize mcp_dock_synth "$WORK_DIR/dock_inc.fmission" rc24-mcp-dock
verify_certs_from_envelope "$LAST_OUT" "mcp_dock"

mcp_bound_dir="$WORK_DIR/mutants/mcp_strict_bound"
mcp_synthesize mcp_strict_bound_first "$WORK_DIR/dock_ka099.fmission" rc24-mcp-strict-bound "$mcp_bound_dir"
mcp_bound_first="$LAST_OUT"
verify_certs_from_envelope "$mcp_bound_first" "mcp_strict_bound" "0" "observation-overlap"
mcp_synthesize mcp_strict_bound_retry "$WORK_DIR/dock_ka099.fmission" rc24-mcp-strict-bound "$mcp_bound_dir"
check_retry_result mcp_strict_bound "$mcp_bound_first" Certified
rewrite_stored_answer_and_receipt "$mcp_bound_first" "$mcp_bound_dir" strict_bound || exit 1
mcp_synthesize mcp_strict_bound_changed "$WORK_DIR/dock_ka099.fmission" rc24-mcp-strict-bound "$mcp_bound_dir"
check_replay_refusal mcp_strict_bound_changed FROB-REF-819 \
  mcp_strict_bound_reason "audited proof does not cover the recorded mission cell"

mcp_synthesize mcp_stance_synth "$WORK_DIR/stance_ns13.fmission" rc24-mcp-stance
MCP_STANCE_ENV="$LAST_OUT"
verify_certs_from_envelope "$MCP_STANCE_ENV" "mcp_stance"

mcp_synthesize retry_cli_to_mcp "$WORK_DIR/dock_inc.fmission" rc24-dock-inc
check_retry_result cli_to_mcp "$DOCK_INC_ENV" Certified
mcp_synthesize retry_ka099 "$WORK_DIR/dock_ka099.fmission" rc24-dock-ka099
check_retry_result ka099 "$DOCK_99_ENV" Certified
mcp_synthesize retry_ka026 "$WORK_DIR/dock_ka026.fmission" rc24-dock-ka026
check_retry_result ka026 "$DOCK_26_ENV" Certified
mcp_synthesize retry_ka025 "$WORK_DIR/dock_ka025.fmission" rc24-dock-ka025
check_retry_result ka025 "$DOCK_25_ENV" Certified
check_synthesis_replay mcp_to_cli "$MCP_STANCE_ENV" "$WORK_DIR/stance_ns13.fmission" rc24-mcp-stance Certified
mcp_synthesize retry_per_load_cli_to_mcp "$WORK_DIR/stance_per_load.fmission" rc24-stance-per-load
check_retry_result per_load_cli_to_mcp "$STANCE_PER_LOAD_ENV" Estimated

# ============================================================================
# 4. 20 single-field altered certificates -> frob-verify MUST reject all 20
# ============================================================================
_log_step "cert_mutations" "20 single-field certificate mutations rejected by frob-verify"
python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" "$FROB_VERIFY_BIN" "$LOG_FILE" "$RUN_ID" "${E2E_SEED:-0}" <<'PY'
import datetime, hashlib, json, os, shlex, subprocess, sys, time

tsv_path, mut_dir, verify_bin, log_path, run_id, seed = sys.argv[1:7]
by_kind = {}
with open(tsv_path, encoding="utf-8") as fh:
    for line in fh:
        cid, kind, bp, qp = line.rstrip("\n").split("\t")
        if kind not in by_kind:
            by_kind[kind] = (bp, qp)

for req in ("finite-game", "alias-pair", "lp-primal", "lp-farkas"):
    if req not in by_kind:
        raise SystemExit(f"missing emitted certificate kind `{req}` for mutation suite")

mutations = [
    ("fg_probe", "finite-game", '"probe":"5/8"', '"probe":"1/2"'),
    ("fg_threshold", "finite-game", '"threshold":"15/16"', '"threshold":"0"'),
    ("fg_bound", "finite-game", '"command_bound":"3/4"', '"command_bound":"1/2"'),
    ("fg_auth", "finite-game", '"execution_authorized":false', '"execution_authorized":true'),
    ("fg_class", "finite-game", '"class":"Certified"', '"class":"Proved"'),
    ("ap_gain_a", "alias-pair", '"gain_a":"1"', '"gain_a":"3/2"'),
    ("ap_probe", "alias-pair", '"probe":"5/8"', '"probe":"1/2"'),
    ("ap_reading", "alias-pair", '"shared_reading":"15/16"', '"shared_reading":"0"'),
    ("ap_reason", "alias-pair", '"reason":"observation-overlap"', '"reason":"late-packet"'),
    ("ap_claim", "alias-pair", '"kind":"family-exclusion"', '"kind":"family-inclusion"'),
    ("pr_weight", "lp-primal", '"weight_newton":"400"', '"weight_newton":"401"'),
    ("pr_cap", "lp-primal", '"capacities_newton":["160"', '"capacities_newton":["100"'),
    ("pr_auth", "lp-primal", '"hardware_safety_signoff":false', '"hardware_safety_signoff":true'),
    ("pr_class", "lp-primal", '"class":"Certified"', '"class":"Proved"'),
    ("pr_schema", "lp-primal", '"frob.cert/1"', '"frob.cert/2"'),
    ("fk_float_dual", "lp-farkas", '"multipliers":["0","1/2","1/2"]', '"multipliers":["0",0.5,"1/2"]'),
    ("fk_closed_boundary", "lp-farkas", '"closed":[false,true]', '"closed":[true,true]'),
    ("fk_bad_dual", "lp-farkas", '"multipliers":["0","1/2","1/2"]', '"multipliers":["0","1/2","1/3"]'),
    ("fk_auth", "lp-farkas", '"sim_to_real_certified":false', '"sim_to_real_certified":true'),
    ("fk_class", "lp-farkas", '"class":"Certified"', '"class":"Proved"'),
]
assert len(mutations) == 20

def next_seq():
    with open(log_path, "r", encoding="utf-8") as fh:
        return sum(1 for ln in fh if ln.strip())

def now_ts():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"

for idx, (name, kind, before, after) in enumerate(mutations, 1):
    bp, qp = by_kind[kind]
    raw = open(bp, encoding="utf-8").read()
    if before not in raw:
        raise SystemExit(f"mutation `{name}` needle `{before}` not found in {bp}")
    mut_path = os.path.join(mut_dir, f"{idx:02d}_{name}.frobcert")
    out_path = os.path.join(mut_dir, f"{idx:02d}_{name}.stdout")
    err_path = os.path.join(mut_dir, f"{idx:02d}_{name}.stderr")
    mut_text = raw.replace(before, after, 1)
    with open(mut_path, "w", encoding="utf-8") as out:
        out.write(mut_text)
    argv = [verify_bin, "--json", "--query", qp, mut_path]
    t0 = int(time.time() * 1000)
    proc = subprocess.run(argv, capture_output=True, text=True)
    wall_ms = max(0, int(time.time() * 1000) - t0)
    open(out_path, "w", encoding="utf-8").write(proc.stdout)
    open(err_path, "w", encoding="utf-8").write(proc.stderr)
    try:
        rep = json.loads(proc.stdout)
    except Exception:
        rep = {"raw": proc.stdout}
    caught = proc.returncode != 0 and rep.get("overall") == "reject"
    step = f"mutant_{idx:02d}_{name}"
    cmd_seq = next_seq()
    cmd_rec = {
        "schema": "frob.e2elog/1",
        "ts": now_ts(),
        "seq": cmd_seq,
        "run_id": run_id,
        "script": "exact_missions",
        "bead": "RC2-24",
        "step": step,
        "event": "cmd",
        "seed": str(seed),
        "argv": argv,
        "cmdline": " ".join(shlex.quote(a) for a in argv),
        "cwd": os.getcwd(),
        "exit": proc.returncode,
        "wall_ms": wall_ms,
        "stdout_path": out_path,
        "stderr_path": err_path,
        "stdout_sha256": hashlib.sha256(proc.stdout.encode("utf-8")).hexdigest(),
        "evidence": {
            "kind": kind,
            "input_digest": hashlib.sha256(mut_text.encode("utf-8")).hexdigest(),
            "auditor_verdict": rep.get("overall"),
            "rule": (rep.get("reports") or [{}])[0].get("rule"),
        },
    }
    assert_rec = {
        "schema": "frob.e2elog/1",
        "ts": now_ts(),
        "seq": cmd_seq + 1,
        "run_id": run_id,
        "script": "exact_missions",
        "bead": "RC2-24",
        "step": step,
        "event": "assert",
        "seed": str(seed),
        "name": f"reject_{step}",
        "kind": "negative-control",
        "status": "pass" if caught else "fail",
        "caught": caught,
        "observed": str(rep.get("overall")),
        "expected": "reject",
    }
    if not caught:
        assert_rec["first_diff"] = {"path": "/overall", "observed": rep.get("overall"), "expected": "reject"}
        assert_rec["repro"] = {"cmd_seq": cmd_seq, "artifacts": [mut_path, out_path]}
    with open(log_path, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(cmd_rec, sort_keys=True, separators=(",", ":")) + "\n")
        fh.write(json.dumps(assert_rec, sort_keys=True, separators=(",", ":")) + "\n")
    if not caught:
        raise SystemExit(f"mutant `{name}` was NOT rejected: exit={proc.returncode} out={proc.stdout}")
PY

# ============================================================================
# 5. --verify-plants: all three negative controls MUST be caught and logged
# ============================================================================
if [ "$VERIFY_PLANTS" = "1" ]; then
  _log_step "verify_plants" "Verify all three planted negative controls with logged verifier runs"

  # Plant 1: Claim losing cell (KA-099 eps=5/16) as winning -> frob-verify rejects!
  python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" <<'PY'
import os, sys
tsv_path, mut_dir = sys.argv[1:3]
fg_bp, fg_qp = None, None
for line in open(tsv_path, encoding="utf-8"):
    cid, kind, bp, qp = line.rstrip("\n").split("\t")
    if kind == "finite-game":
        fg_bp, fg_qp = bp, qp
        break
assert fg_bp and fg_qp, "missing finite-game cert for plant 1"
raw_b = open(fg_bp, encoding="utf-8").read().replace('"reading_error":"1/4"', '"reading_error":"5/16"')
raw_q = open(fg_qp, encoding="utf-8").read().replace('"reading_error":"1/4"', '"reading_error":"5/16"')
open(os.path.join(mut_dir, "plant1_losing_as_winning.frobcert"), "w", encoding="utf-8").write(raw_b)
open(os.path.join(mut_dir, "plant1_losing_as_winning.query.json"), "w", encoding="utf-8").write(raw_q)
PY
  run_logged "plant1_verify_losing_as_winning" "plant-1" \
    "${WORK_DIR}/mutants/plant1_losing_as_winning.frobcert" "any" \
    "$FROB_VERIFY_BIN" --json --query "${WORK_DIR}/mutants/plant1_losing_as_winning.query.json" \
    "${WORK_DIR}/mutants/plant1_losing_as_winning.frobcert"
  PLANT1_V="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("overall",""))' "$LAST_OUT")"
  if [ "$PLANT1_V" = "reject" ]; then
    _log_assert "verify_plants" "plant1_losing_cell_claimed_winning" "negative-control" "pass" "$PLANT1_V" "reject" "true"
  else
    _log_assert "verify_plants" "plant1_losing_cell_claimed_winning" "negative-control" "fail" "$PLANT1_V" "reject" "false"
    FAILURES=$((FAILURES + 1))
  fi

  # Plant 2: Merge separating observations -> docking becomes impossible!
  run_logged "plant2_merged_obs_new" "none" "/dev/null" 0 \
    "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=0 --set merge_observations=true --out "${WORK_DIR}/plant2_merged.fmission" --json --no-daemon
  run_logged "plant2_merged_obs_synth" "rc24-plant2-merged" "${WORK_DIR}/plant2_merged.fmission" 0 \
    "$FROB_BIN" mission synthesize "${WORK_DIR}/plant2_merged.fmission" --out-dir "${WORK_DIR}/store" --key rc24-plant2-merged --json --no-daemon
  PLANT2_OK="$(python3 - "$LAST_OUT" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))["result"]
print("true" if len(r["included"]) == 0 and len(r["excluded"]) == 1 else "false")
PY
)"
  if [ "$PLANT2_OK" = "true" ]; then
    _log_assert "verify_plants" "plant2_merged_observations_impossible" "negative-control" "pass" "excluded" "excluded" "true"
  else
    _log_assert "verify_plants" "plant2_merged_observations_impossible" "negative-control" "fail" "not-excluded" "excluded" "false"
    FAILURES=$((FAILURES + 1))
  fi
  verify_certs_from_envelope "$LAST_OUT" "plant2_merged" "1/3" "merged-observations"

  # Plant 3: Round one Farkas dual multiplier to a float -> frob-verify rejects!
  PLANT3_QP="$(python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" <<'PY'
import os, sys
tsv_path, mut_dir = sys.argv[1:3]
fk_bp, fk_qp = None, None
for line in open(tsv_path, encoding="utf-8"):
    cid, kind, bp, qp = line.rstrip("\n").split("\t")
    if kind == "lp-farkas":
        fk_bp, fk_qp = bp, qp
        break
assert fk_bp and fk_qp, "missing lp-farkas cert for plant 3"
raw = open(fk_bp, encoding="utf-8").read().replace('"multipliers":["0","1/2","1/2"]', '"multipliers":["0",0.5,"1/2"]', 1)
open(os.path.join(mut_dir, "plant3_float_dual.frobcert"), "w", encoding="utf-8").write(raw)
print(fk_qp)
PY
)"
  run_logged "plant3_verify_float_dual" "plant-3" \
    "${WORK_DIR}/mutants/plant3_float_dual.frobcert" "any" \
    "$FROB_VERIFY_BIN" --json --query "$PLANT3_QP" \
    "${WORK_DIR}/mutants/plant3_float_dual.frobcert"
  PLANT3_V="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("overall",""))' "$LAST_OUT")"
  if [ "$PLANT3_V" = "reject" ]; then
    _log_assert "verify_plants" "plant3_float_rounded_dual" "negative-control" "pass" "$PLANT3_V" "reject" "true"
  else
    _log_assert "verify_plants" "plant3_float_rounded_dual" "negative-control" "fail" "$PLANT3_V" "reject" "false"
    FAILURES=$((FAILURES + 1))
  fi
fi

if [ "$FAILURES" -ne 0 ]; then
  _log_finish complete 1
  printf 'exact_missions.sh: %d failure(s); log: %s\n' "$FAILURES" "$LOG_FILE" >&2
  exit "${SUMMARY_EXIT:-1}"
fi
_log_finish complete 0
if [ "${SUMMARY_EXIT:-0}" -ne 0 ]; then
  printf 'exact_missions.sh: summary recorded failure (exit=%s); log: %s\n' "$SUMMARY_EXIT" "$LOG_FILE" >&2
  exit "$SUMMARY_EXIT"
fi
printf 'exact_missions.sh: PASS (log=%s)\n' "$LOG_FILE"
