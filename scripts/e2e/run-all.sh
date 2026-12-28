#!/usr/bin/env bash
# End-to-end test suite runner (bead STD-E2E).
#
# Selects scripts under scripts/e2e/ (or --scripts-dir) by `# e2e:` headers via
# `frob-e2e list`, runs them one at a time under their per-script timeouts (with
# process-group termination on timeout or interrupt), lints every produced log,
# writes a runner index at target/e2e-logs/_runs/<utc>.run.ndjson, and prints
# one summary line per script.
#
# Exit codes:
#   0  every selected script passed and linted (or verified all plants)
#   1  one or more selected scripts failed or failed lint
#   2  harness error, invalid usage, empty selection, or unapproved >3600s timeout
#
# Bash 3.2 compatible; never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

if [ -f "${REPO_ROOT}/scripts/lib/envelope.sh" ]; then
  FROB_REPO_ROOT="${REPO_ROOT}"
  export FROB_REPO_ROOT
  # shellcheck source=scripts/lib/envelope.sh
  source "${REPO_ROOT}/scripts/lib/envelope.sh"
fi

abs_path() {
  local p="$1"
  case "$p" in
    ""|/*) printf '%s' "$p"; return 0 ;;
  esac
  if [ -d "$p" ]; then
    (cd "$p" && pwd -P)
  else
    local d b
    d="$(dirname "$p")"
    b="$(basename "$p")"
    if [ -d "$d" ]; then
      printf '%s/%s' "$(cd "$d" && pwd -P)" "$b"
    else
      printf '%s/%s' "$(pwd -P)" "$p"
    fi
  fi
}

abs_cmd_path() {
  local p="$1"
  case "$p" in
    ""|/*) printf '%s' "$p"; return 0 ;;
    */*) abs_path "$p"; return 0 ;;
  esac
  local resolved=""
  resolved="$(command -v "$p" 2>/dev/null || true)"
  case "$resolved" in
    /*) printf '%s' "$resolved" ;;
    */*) abs_path "$resolved" ;;
    *) printf '%s' "$p" ;;
  esac
}

json_escape_str() {
  if command -v _frob_json_escape >/dev/null 2>&1; then
    _frob_json_escape "$1"
    return 0
  fi
  FROB_JSON_IN="$1" awk '
    BEGIN {
      s = ENVIRON["FROB_JSON_IN"]
      out = ""
      n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (c == "\\") out = out "\\\\"
        else if (c == "\"") out = out "\\\""
        else if (c == "\n") out = out "\\n"
        else if (c == "\r") out = out "\\r"
        else if (c == "\t") out = out "\\t"
        else out = out c
      }
      printf "%s", out
    }
  '
}

SCRIPTS_DIR="${SCRIPT_DIR}"
LOGS_DIR="${E2E_LOGS_ROOT:-${REPO_ROOT}/target/e2e-logs}"
MILESTONE=""
THROUGH=""
LABEL=""
GATE=""
BEAD=""
SCRIPT_FILTER=""
LIST_ONLY="0"
SMALL_MODE="0"
DEVICES=""
FAIL_FAST="0"
VERIFY_PLANTS="0"
APPROVED_ENVELOPE=""

usage() {
  cat <<'EOF'
Usage: scripts/e2e/run-all.sh [OPTIONS]

Options:
  --milestone M<n>           Select scripts with exact milestone M0..M8
  --through M<n>             Select scripts with milestone M0..M<n>
  --label a,b                Select scripts carrying all listed labels
  --gate GATE-...            Select scripts touching the named gate
  --bead <key>               Select scripts for the named bead key
  --script <name>            Select a single script by name (without .sh)
  --scripts-dir <dir>        Override scripts directory (default: scripts/e2e)
  --logs-dir <dir>           Override log root (default: target/e2e-logs)
  --list                     List selected scripts and exit 0
  --small                    Run with E2E_SMALL=1
  --devices <csv>            Run with E2E_DEVICES=<csv>
  --fail-fast                Stop after the first failing script
  --verify-plants            Run each script once per declared plant and assert exit 1 with only plant-named failed asserts
  --approved-envelope <id>   Required when any selected script declares timeout_s > 3600
  -h, --help                 Show this help and exit 0
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --milestone) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; MILESTONE="$2"; shift 2 ;;
    --through) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; THROUGH="$2"; shift 2 ;;
    --label) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; LABEL="$2"; shift 2 ;;
    --gate) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; GATE="$2"; shift 2 ;;
    --bead) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; BEAD="$2"; shift 2 ;;
    --script) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; SCRIPT_FILTER="$2"; shift 2 ;;
    --scripts-dir) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; SCRIPTS_DIR="$2"; shift 2 ;;
    --logs-dir) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; LOGS_DIR="$2"; shift 2 ;;
    --list) LIST_ONLY="1"; shift ;;
    --small) SMALL_MODE="1"; shift ;;
    --devices) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; DEVICES="$2"; shift 2 ;;
    --fail-fast) FAIL_FAST="1"; shift ;;
    --verify-plants) VERIFY_PLANTS="1"; shift ;;
    --approved-envelope) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; APPROVED_ENVELOPE="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) printf 'run-all.sh: unknown option: %s\n' "$1" >&2; usage >&2; exit 2 ;;
  esac
done

SCRIPTS_DIR="$(abs_path "${SCRIPTS_DIR}")"
LOGS_DIR="$(abs_path "${LOGS_DIR}")"
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR="$(abs_path "${CARGO_TARGET_DIR}")"
  export CARGO_TARGET_DIR
fi

ensure_tool() {
  if [ -n "${FROB_E2E_TOOL:-}" ] && [ -x "${FROB_E2E_TOOL}" ]; then
    FROB_E2E_TOOL="$(abs_cmd_path "${FROB_E2E_TOOL}")"
    export FROB_E2E_TOOL
    return 0
  fi
  local tbase="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-e2e"
  local cand
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    for cand in "${CARGO_TARGET_DIR}/debug/frob-e2e" "${CARGO_TARGET_DIR}/release/frob-e2e"; do
      if [ -x "$cand" ]; then
        FROB_E2E_TOOL="$(abs_path "$cand")"
        export FROB_E2E_TOOL
        return 0
      fi
    done
  fi
  for cand in \
    "${REPO_ROOT}/target/debug/frob-e2e" \
    "${REPO_ROOT}/target/release/frob-e2e" \
    "${tbase}/debug/frob-e2e" \
    "${tbase}/release/frob-e2e"; do
    if [ -x "$cand" ]; then
      FROB_E2E_TOOL="$(abs_path "$cand")"
      export FROB_E2E_TOOL
      return 0
    fi
  done
  if ! command -v cargo >/dev/null 2>&1; then
    printf 'run-all.sh: cargo not found and FROB_E2E_TOOL is unset\n' >&2
    exit 2
  fi
  mkdir -p "$tbase"
  tbase="$(abs_path "$tbase")"
  if command -v frob_envelope_run >/dev/null 2>&1; then
    FROB_ENVELOPE_LOG_FILE="${tbase}/ensure_tool_envelope.ndjson" \
      frob_envelope_run --class E0 -- env "CARGO_TARGET_DIR=$tbase" cargo build -p frob-conformance --bin frob-e2e --manifest-path "${REPO_ROOT}/Cargo.toml" >&2 || exit 2
  else
    CARGO_TARGET_DIR="$tbase" cargo build -p frob-conformance --bin frob-e2e --manifest-path "${REPO_ROOT}/Cargo.toml" >&2 || exit 2
  fi
  FROB_E2E_TOOL="${tbase}/debug/frob-e2e"
  export FROB_E2E_TOOL
  [ -x "$FROB_E2E_TOOL" ] || exit 2
}

ensure_tool

LIST_ARGS=(list --scripts-dir "${SCRIPTS_DIR}")
[ -z "$MILESTONE" ] || LIST_ARGS=("${LIST_ARGS[@]}" --milestone "$MILESTONE")
[ -z "$THROUGH" ] || LIST_ARGS=("${LIST_ARGS[@]}" --through "$THROUGH")
[ -z "$LABEL" ] || LIST_ARGS=("${LIST_ARGS[@]}" --label "$LABEL")
[ -z "$GATE" ] || LIST_ARGS=("${LIST_ARGS[@]}" --gate "$GATE")
[ -z "$BEAD" ] || LIST_ARGS=("${LIST_ARGS[@]}" --bead "$BEAD")
[ -z "$SCRIPT_FILTER" ] || LIST_ARGS=("${LIST_ARGS[@]}" --script "$SCRIPT_FILTER")

if [ "$LIST_ONLY" = "1" ]; then
  out="$("${FROB_E2E_TOOL}" "${LIST_ARGS[@]}")" || exit 2
  if [ -z "$out" ]; then
    printf 'run-all.sh: empty selection\n' >&2
    exit 2
  fi
  printf '%s\n' "$out"
  exit 0
fi

# Fetch tab-separated table from `frob-e2e list`:
# path<TAB>bead<TAB>milestone<TAB>seed<TAB>timeout_s<TAB>labels<TAB>gates<TAB>plants
SELECTED="$("${FROB_E2E_TOOL}" "${LIST_ARGS[@]}")" || exit 2
if [ -z "$SELECTED" ]; then
  printf 'run-all.sh: no scripts matched the selection\n' >&2
  exit 2
fi

CURRENT_RUNNER_PID=""
RUN_ALL_INTERRUPTED=0

_run_all_on_signal() {
  local sig_exit="$1"
  RUN_ALL_INTERRUPTED=1
  if [ -n "${CURRENT_RUNNER_PID}" ]; then
    kill -TERM "${CURRENT_RUNNER_PID}" 2>/dev/null || true
    wait "${CURRENT_RUNNER_PID}" 2>/dev/null || true
    CURRENT_RUNNER_PID=""
  fi
  exit "${sig_exit}"
}

trap '_run_all_on_signal 130' INT
trap '_run_all_on_signal 143' TERM HUP

# Run a single script in its own process group with a wall-clock timeout and
# clean SIGINT/SIGTERM process-group teardown. Sets RUN_RC.
run_with_timeout() {
  local timeout_s="$1"
  shift
  RUN_RC=0
  if command -v python3 >/dev/null 2>&1; then
    python3 -B -c '
import os, signal, subprocess, sys
timeout_s = float(sys.argv[1])
cmd = sys.argv[2:]
proc = subprocess.Popen(cmd, start_new_session=True, stdin=subprocess.DEVNULL)

def _kill_process_group():
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        pass
    try:
        proc.wait(timeout=2.0)
    except subprocess.TimeoutExpired:
        pass
    # Always send SIGKILL to the process group after waiting for graceful leader
    # exit so grandchildren ignoring SIGTERM cannot survive as orphans (Rule 4).
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    try:
        proc.wait(timeout=1.0)
    except subprocess.TimeoutExpired:
        pass

def _terminate_pg(signum, _frame):
    _kill_process_group()
    sys.exit(128 + signum)

signal.signal(signal.SIGINT, _terminate_pg)
signal.signal(signal.SIGTERM, _terminate_pg)

try:
    rc = proc.wait(timeout=timeout_s)
    if rc < 0:
        sys.exit(128 + (-rc))
    sys.exit(rc)
except subprocess.TimeoutExpired:
    _kill_process_group()
    sys.exit(124)
' "$timeout_s" "$@" </dev/null &
    CURRENT_RUNNER_PID=$!
    wait "${CURRENT_RUNNER_PID}" || RUN_RC=$?
    CURRENT_RUNNER_PID=""
  elif command -v timeout >/dev/null 2>&1; then
    timeout -k 2 "${timeout_s}" "$@" </dev/null &
    CURRENT_RUNNER_PID=$!
    wait "${CURRENT_RUNNER_PID}" || RUN_RC=$?
    CURRENT_RUNNER_PID=""
  elif command -v gtimeout >/dev/null 2>&1; then
    gtimeout -k 2 "${timeout_s}" "$@" </dev/null &
    CURRENT_RUNNER_PID=$!
    wait "${CURRENT_RUNNER_PID}" || RUN_RC=$?
    CURRENT_RUNNER_PID=""
  else
    "$@" </dev/null &
    CURRENT_RUNNER_PID=$!
    wait "${CURRENT_RUNNER_PID}" || RUN_RC=$?
    CURRENT_RUNNER_PID=""
  fi
}

RUN_UTC="$(date -u +%Y%m%dT%H%M%SZ)"
RUNS_DIR="${LOGS_DIR}/_runs"
mkdir -p "$RUNS_DIR"
if [ ! -w "$RUNS_DIR" ]; then
  printf 'run-all.sh: runs directory is not writable: %s\n' "$RUNS_DIR" >&2
  exit 2
fi
RUN_INDEX="${RUNS_DIR}/${RUN_UTC}.run.ndjson"
if ! (set -C; : > "$RUN_INDEX") 2>/dev/null; then
  RUN_INDEX="${RUNS_DIR}/${RUN_UTC}-$$.run.ndjson"
  run_idx_n=0
  while ! (set -C; : > "$RUN_INDEX") 2>/dev/null; do
    run_idx_n=$((run_idx_n + 1))
    if [ "$run_idx_n" -ge 1000 ]; then
      printf 'run-all.sh: failed to create unique run index under %s\n' "$RUNS_DIR" >&2
      exit 2
    fi
    RUN_INDEX="${RUNS_DIR}/${RUN_UTC}-$$-${run_idx_n}.run.ndjson"
  done
fi

# Inspect failed `assert` events in an NDJSON log for `--verify-plants`.
# Sets PLANT_FAILED_ASSERTS and PLANT_UNRELATED_FAILS; a plant is counted as
# caught only when at least one `assert` event failed AND every failed `assert`
# event's `name` contains the active plant name.
audit_plant_failed_asserts() {
  local log_file="$1" plant="$2"
  PLANT_FAILED_ASSERTS=0
  PLANT_UNRELATED_FAILS=0
  if [ -z "$log_file" ] || [ ! -f "$log_file" ]; then
    return 0
  fi
  if command -v python3 >/dev/null 2>&1; then
    local counts
    counts="$(python3 - "$log_file" "$plant" <<'PY'
import json, sys
log_path, plant = sys.argv[1], sys.argv[2]
total = 0
unrelated = 0
with open(log_path, "r", encoding="utf-8") as fh:
    for raw in fh:
        raw = raw.strip()
        if not raw:
            continue
        try:
            obj = json.loads(raw)
        except Exception:
            print("0 1")
            sys.exit(0)
        if not isinstance(obj, dict):
            print("0 1")
            sys.exit(0)
        if obj.get("event") == "assert" and obj.get("status") == "fail":
            total += 1
            name = obj.get("name")
            if not isinstance(name, str) or plant not in name:
                unrelated += 1
print(f"{total} {unrelated}")
PY
)" || counts="0 1"
    PLANT_FAILED_ASSERTS="${counts%% *}"
    PLANT_UNRELATED_FAILS="${counts#* }"
  else
    local line name_part
    while IFS= read -r line; do
      [ -n "$line" ] || continue
      if printf '%s\n' "$line" | grep -Eq '"event"[[:space:]]*:[[:space:]]*"assert"' \
        && printf '%s\n' "$line" | grep -Eq '"status"[[:space:]]*:[[:space:]]*"fail"'; then
        PLANT_FAILED_ASSERTS=$((PLANT_FAILED_ASSERTS + 1))
        name_part="$(FROB_LINE="$line" awk '
          BEGIN {
            s = ENVIRON["FROB_LINE"]
            if (match(s, /"name"[[:space:]]*:[[:space:]]*"/)) {
              i = RSTART + RLENGTH
              n = length(s)
              out = ""
              esc = 0
              while (i <= n) {
                ch = substr(s, i, 1)
                if (esc) {
                  out = out ch
                  esc = 0
                } else if (ch == "\\") {
                  esc = 1
                } else if (ch == "\"") {
                  print out
                  exit 0
                } else {
                  out = out ch
                }
                i++
              }
            }
          }
        ')"
        if [ -z "$name_part" ] || ! printf '%s\n' "$name_part" | grep -Fq -- "$plant"; then
          PLANT_UNRELATED_FAILS=$((PLANT_UNRELATED_FAILS + 1))
        fi
      fi
    done < "$log_file"
  fi
}

append_index_line() {
  local sname="$1" sbead="$2" plant="$3" rc="$4" lint_rc="$5" log_path="$6"
  printf '{"ts":"%s","script":"%s","bead":"%s","plant":"%s","exit":%s,"lint_exit":%s,"log":"%s"}\n' \
    "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    "$(json_escape_str "$sname")" \
    "$(json_escape_str "$sbead")" \
    "$(json_escape_str "$plant")" \
    "$rc" \
    "$lint_rc" \
    "$(json_escape_str "$log_path")" \
    >> "$RUN_INDEX"
}

OVERALL_RC=0
COUNT=0
PLANTS_RUN=0

run_one_invocation() {
  local sname="$1" spath="$2" sbead="$3" timeout_s="$4" plant="$5"

  if [ "${timeout_s:-600}" -gt 3600 ] && [ -z "${APPROVED_ENVELOPE}" ]; then
    printf 'ERROR %-32s timeout_s=%s > 3600 without --approved-envelope\n' "$sname" "$timeout_s" >&2
    exit 2
  fi
  if [ -n "${APPROVED_ENVELOPE}" ]; then
    if ! command -v frob_envelope_run >/dev/null 2>&1; then
      printf 'ERROR %-32s envelope guard unavailable to validate --approved-envelope %s\n' "$sname" "$APPROVED_ENVELOPE" >&2
      exit 2
    fi
    local appr_log="${RUNS_DIR}/${RUN_UTC}_approval_$$.ndjson"
    local appr_rc=0
    FROB_ENVELOPE_LOG_FILE="${appr_log}" \
      frob_envelope_run --class E0 --wall-s "${timeout_s:-600}" --approval "${APPROVED_ENVELOPE}" -- true >/dev/null 2>&1 || appr_rc=$?
    if [ "$appr_rc" -ne 0 ]; then
      printf 'ERROR %-32s --approved-envelope %s rejected for timeout_s=%s (exit %s)\n' \
        "$sname" "$APPROVED_ENVELOPE" "${timeout_s:-600}" "$appr_rc" >&2
      exit 2
    fi
  fi

  # Options (-u) must precede NAME=VALUE pairs for GNU env compatibility on Linux.
  local env_cmd=(env)
  if [ -z "$plant" ]; then
    env_cmd=("${env_cmd[@]}" -u E2E_PLANT_FAILURE)
  fi
  if [ -z "$THROUGH" ]; then
    env_cmd=("${env_cmd[@]}" -u E2E_THROUGH_MILESTONE)
  fi
  if [ -z "$MILESTONE" ]; then
    env_cmd=("${env_cmd[@]}" -u E2E_MILESTONE)
  fi
  if [ -z "$APPROVED_ENVELOPE" ]; then
    env_cmd=("${env_cmd[@]}" -u E2E_ENVELOPE_APPROVAL)
  fi
  env_cmd=("${env_cmd[@]}" "E2E_LOGS_ROOT=${LOGS_DIR}" "FROB_E2E_TOOL=${FROB_E2E_TOOL}")
  if [ "$SMALL_MODE" = "1" ]; then
    env_cmd=("${env_cmd[@]}" "E2E_SMALL=1")
  fi
  if [ -n "$DEVICES" ]; then
    env_cmd=("${env_cmd[@]}" "E2E_DEVICES=${DEVICES}")
  fi
  if [ -n "$THROUGH" ]; then
    env_cmd=("${env_cmd[@]}" "E2E_THROUGH_MILESTONE=${THROUGH}")
  fi
  if [ -n "$MILESTONE" ]; then
    env_cmd=("${env_cmd[@]}" "E2E_MILESTONE=${MILESTONE}")
  fi
  if [ -n "$APPROVED_ENVELOPE" ]; then
    env_cmd=("${env_cmd[@]}" "E2E_ENVELOPE_APPROVAL=${APPROVED_ENVELOPE}")
  fi
  if [ -n "$plant" ]; then
    env_cmd=("${env_cmd[@]}" "E2E_PLANT_FAILURE=${plant}")
  fi

  local latest_file="${LOGS_DIR}/${sname}/LATEST"
  local prior="" stem="" log_path="" lint_rc=0 summary_exit=""
  if [ -f "$latest_file" ]; then
    prior="$(cat "$latest_file")"
  fi
  run_with_timeout "${timeout_s:-600}" "${env_cmd[@]}" bash "$spath"
  local rc="$RUN_RC"

  # A script can exit before e2e_init. Every real run reserves a fresh stem,
  # including multiple plants that finish in the same second.
  if [ -f "$latest_file" ]; then
    stem="$(cat "$latest_file")"
  fi
  if [ -n "$stem" ] && [ "$stem" != "$prior" ]; then
    log_path="${LOGS_DIR}/${sname}/${stem}.ndjson"
  fi

  if [ -n "$log_path" ] && [ -f "$log_path" ]; then
    "${FROB_E2E_TOOL}" lint "$log_path" || lint_rc=$?
    if [ "$lint_rc" -eq 0 ]; then
      summary_exit="$(tail -n 1 "$log_path" | "${FROB_E2E_TOOL}" get /exit)" || summary_exit=""
      if [ "$summary_exit" != "$rc" ]; then
        printf 'run-all.sh: %s summary exit=%s disagrees with process exit=%s\n' \
          "$sname" "${summary_exit:-missing}" "$rc" >&2
        lint_rc=1
      fi
    fi
  else
    lint_rc=1
  fi

  append_index_line "$sname" "$sbead" "$plant" "$rc" "$lint_rc" "$log_path"

  if [ "${RUN_ALL_INTERRUPTED}" -eq 1 ] || [ "$rc" -eq 130 ]; then
    printf 'INTERRUPTED %-26s exit=%s\n' "$sname" "$rc" >&2
    exit "$rc"
  fi

  if [ -n "$plant" ]; then
    PLANTS_RUN=$((PLANTS_RUN + 1))
    # Planted run MUST exit 1, lint cleanly, fail at least one assertion, and
    # every failed `assert` event must name the active plant (no unrelated clean-path failures).
    local plant_named=0
    audit_plant_failed_asserts "$log_path" "$plant"
    if [ "$PLANT_FAILED_ASSERTS" -ge 1 ] && [ "$PLANT_UNRELATED_FAILS" -eq 0 ]; then
      plant_named=1
    fi
    if [ "$rc" -eq 1 ] && [ "$lint_rc" -eq 0 ] && [ "$plant_named" -eq 1 ]; then
      printf 'PASS  %-32s plant=%s exit=1 (plant caught)\n' "$sname" "$plant"
    else
      printf 'FAIL  %-32s plant=%s exit=%s lint=%s plant_named=%s failed_asserts=%s unrelated_fails=%s log=%s\n' \
        "$sname" "$plant" "$rc" "$lint_rc" "$plant_named" "$PLANT_FAILED_ASSERTS" "$PLANT_UNRELATED_FAILS" "$log_path"
      OVERALL_RC=1
      [ "$FAIL_FAST" = "1" ] && exit 1
    fi
  else
    if [ "$rc" -eq 0 ] && [ "$lint_rc" -eq 0 ]; then
      printf 'PASS  %-32s exit=0 lint=ok log=%s\n' "$sname" "$log_path"
    elif [ "$rc" -eq 77 ]; then
      printf 'SKIP  %-32s exit=77 lint=%s log=%s\n' "$sname" "$lint_rc" "$log_path"
      # A skip is never counted as a pass when running a selected suite
      OVERALL_RC=1
      [ "$FAIL_FAST" = "1" ] && exit 1
    elif [ "$rc" -eq 2 ]; then
      printf 'ERROR %-32s exit=2 lint=%s log=%s\n' "$sname" "$lint_rc" "$log_path"
      [ "$OVERALL_RC" -eq 1 ] || OVERALL_RC=2
      [ "$FAIL_FAST" = "1" ] && exit 2
    else
      printf 'FAIL  %-32s exit=%s lint=%s log=%s\n' "$sname" "$rc" "$lint_rc" "$log_path"
      OVERALL_RC=1
      [ "$FAIL_FAST" = "1" ] && exit 1
    fi
  fi
  # OVERALL_RC carries the result. Don't let a false --fail-fast test
  # trigger errexit and silently skip the remaining scripts or plants.
  return 0
}

while IFS= read -r row; do
  [ -n "$row" ] || continue
  # Use `cut -f` rather than `IFS=$'\t' read` because POSIX read collapses consecutive tabs.
  spath="$(printf '%s\n' "$row" | cut -f1)"
  sbead="$(printf '%s\n' "$row" | cut -f2)"
  stimeout="$(printf '%s\n' "$row" | cut -f5)"
  splants="$(printf '%s\n' "$row" | cut -f8)"
  [ -n "$spath" ] || continue
  sname="$(basename "$spath" .sh)"
  COUNT=$((COUNT + 1))
  if [ "$VERIFY_PLANTS" = "1" ]; then
    if [ -z "$splants" ] || [ "$splants" = "-" ]; then
      continue
    fi
    IFS_SAVED="$IFS"
    IFS=","
    for p in $splants; do
      IFS="$IFS_SAVED"
      [ -n "$p" ] && run_one_invocation "$sname" "$spath" "$sbead" "$stimeout" "$p"
      IFS=","
    done
    IFS="$IFS_SAVED"
  else
    run_one_invocation "$sname" "$spath" "$sbead" "$stimeout" ""
  fi
done <<EOF
$SELECTED
EOF

if [ "$COUNT" -eq 0 ]; then
  printf 'run-all.sh: empty selection\n' >&2
  exit 2
fi
if [ "$VERIFY_PLANTS" = "1" ] && [ "$PLANTS_RUN" -eq 0 ]; then
  printf 'run-all.sh: --verify-plants matched zero declared plants\n' >&2
  exit 2
fi

exit "$OVERALL_RC"
