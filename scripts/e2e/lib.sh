#!/usr/bin/env bash
# Shared end-to-end test harness helper library (bead STD-E2E).
#
# Sourced by scripts/e2e/<name>.sh. Compatible with bash 3.2 (macOS) and Linux.
# Every log line (schema frob.e2elog/1) is written and read through the std-only
# companion binary `frob-e2e` (crates/frob-conformance/src/bin/frob-e2e.rs).
# Never deletes files or directories (COMMON.md 9b).
#
# Reserved public prefix `e2e_` (17 helpers):
#   e2e_init, e2e_step, e2e_cmd, e2e_get, e2e_assert_*, e2e_expect_refusal,
#   e2e_expect_caught, e2e_metric, e2e_gate, e2e_skip, e2e_plant,
#   e2e_scene_ready, e2e_key, e2e_fixture, e2e_tier, e2e_check,
#   e2e_registries_scratch, e2e_session.

# Guard against direct execution
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  printf 'scripts/e2e/lib.sh must be sourced, not executed\n' >&2
  exit 2
fi

_E2E_LIB_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
E2E_REPO_ROOT="$(cd "${_E2E_LIB_DIR}/../.." && pwd -P)"
export E2E_REPO_ROOT

# Source POSIX machine-envelope guard (bead N34-15).
if [ -f "${E2E_REPO_ROOT}/scripts/lib/envelope.sh" ]; then
  FROB_REPO_ROOT="${E2E_REPO_ROOT}"
  export FROB_REPO_ROOT
  # shellcheck source=scripts/lib/envelope.sh
  source "${E2E_REPO_ROOT}/scripts/lib/envelope.sh"
fi

_e2e_is_heavy_cmd() {
  local w0=""
  if command -v _frob_unwrap_cmd0 >/dev/null 2>&1; then
    w0="$(_frob_unwrap_cmd0 "$@")"
  else
    w0="${1:-}"
  fi
  case "$w0" in
    cargo|*/cargo) return 0 ;;
    frob|*/frob)
      local tok="" seen_frob=0 skip_next=0 after_dd=0
      for tok in "$@"; do
        if [ "$seen_frob" -eq 0 ]; then
          [ "$tok" = "$w0" ] && seen_frob=1
          continue
        fi
        if [ "$skip_next" -eq 1 ]; then
          skip_next=0
          continue
        fi
        if [ "$after_dd" -eq 0 ]; then
          case "$tok" in
            --) after_dd=1; continue ;;
            --help|-h|--version|-V) return 1 ;;
            --json|--quiet|-q|--verbose|-v|--no-color|--*=*) continue ;;
            -*) skip_next=1; continue ;;
          esac
        fi
        case "$tok" in
          doctor|capabilities|version|help|status|list|show|inspect|session|schema) return 1 ;;
          *) return 0 ;;
        esac
      done
      # Fail closed if `frob` was inside an opaque wrapper (e.g. `env -S "frob train"`)
      # or if no recognized light subcommand appeared.
      return 0
      ;;
  esac
  return 1
}

_e2e_check_no_abs_cargo() {
  local w0=""
  if command -v _frob_unwrap_cmd0 >/dev/null 2>&1; then
    w0="$(_frob_unwrap_cmd0 "$@")"
  else
    w0="${1:-}"
  fi
  case "$w0" in
    /*/cargo|/cargo)
      if command -v _frob_emit_refusal_assert >/dev/null 2>&1; then
        local env_log="${E2E_META_DIR:-${TMPDIR:-/tmp}}/envelope_abscargo_${E2E_LAST_CMD_SEQ:-0}_$$.ndjson"
        FROB_ENVELOPE_LOG_FILE="${env_log}" _frob_emit_refusal_assert \
          "envelope:absolute_cargo" \
          "$w0" \
          "cargo (via PATH offload shim)" \
          "" \
          "cargo must not be invoked by absolute path: $w0"
      fi
      _e2e_harness_error "cargo must not be invoked by absolute path: $w0"
      ;;
  esac
}

_e2e_abs_path() {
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

_e2e_abs_cmd_path() {
  local p="$1"
  case "$p" in
    ""|/*) printf '%s' "$p"; return 0 ;;
    */*) _e2e_abs_path "$p"; return 0 ;;
  esac
  local resolved=""
  resolved="$(command -v "$p" 2>/dev/null || true)"
  case "$resolved" in
    /*) printf '%s' "$resolved" ;;
    */*) _e2e_abs_path "$resolved" ;;
    *) printf '%s' "$p" ;;
  esac
}

_e2e_run_wrapped_cmd() {
  local env_tag="$1"
  shift
  local run_args=()
  while [ "$#" -gt 0 ]; do
    if [ "$1" = "--" ]; then
      shift
      break
    fi
    run_args=(${run_args[@]+"${run_args[@]}"} "$1")
    shift
  done
  _e2e_check_no_abs_cargo "$@"
  _E2E_WRAP_OUT=""
  _E2E_WRAP_RC=0
  if command -v frob_envelope_run >/dev/null 2>&1 && _e2e_is_heavy_cmd "$@"; then
    local env_log="${E2E_META_DIR}/envelope_${env_tag}_${E2E_LAST_CMD_SEQ:-0}_$$.ndjson"
    local env_args=(--class "${E2E_ENVELOPE_CLASS:-E0}")
    if [ -n "${E2E_ENVELOPE_APPROVAL:-}" ]; then
      env_args=("${env_args[@]}" --approval "${E2E_ENVELOPE_APPROVAL}")
    fi
    _E2E_WRAP_OUT="$(FROB_ENVELOPE_LOG_FILE="${env_log}" frob_envelope_run "${env_args[@]}" -- "${FROB_E2E_TOOL}" "${run_args[@]}" -- "$@")" || _E2E_WRAP_RC=$?
  else
    _E2E_WRAP_OUT="$("${FROB_E2E_TOOL}" "${run_args[@]}" -- "$@")" || _E2E_WRAP_RC=$?
  fi
}

_e2e_cmp_num_or_rational() {
  local val="$1" op="$2" thr="$3"
  case "${val}${thr}" in
    */*)
      if command -v python3 >/dev/null 2>&1; then
        local rc=0
        python3 -B - "$val" "$op" "$thr" <<'PY' >/dev/null 2>&1 || rc=$?
from fractions import Fraction
import sys

v_s, op, t_s = sys.argv[1:4]
try:
    v = Fraction(v_s.strip())
    t = Fraction(t_s.strip())
except Exception:
    sys.exit(2)
ops = {
    "<": v < t,
    "<=": v <= t,
    ">": v > t,
    ">=": v >= t,
    "==": v == t,
    "!=": v != t,
}
if op not in ops:
    sys.exit(2)
sys.exit(0 if ops[op] else 1)
PY
        return "$rc"
      fi
      ;;
  esac
  local rc=0
  "${FROB_E2E_TOOL}" cmp num "$val" "$op" "$thr" >/dev/null 2>&1 || rc=$?
  return "$rc"
}

# Global harness state (initialized by e2e_init; preserve caller E2E_SEED if set)
E2E_SCRIPT=""
E2E_BEAD=""
E2E_RUN_ID=""
E2E_SEED="${E2E_SEED:-}"
E2E_CURRENT_STEP=""
E2E_LOG_FILE=""
E2E_TRANSCRIPT_FILE=""
E2E_ARTIFACTS_DIR=""
E2E_SCRATCH_DIR=""
E2E_WORK_DIR=""
E2E_META_DIR=""
E2E_SCALE="full"
E2E_REGISTRIES_MODE="of-record"
E2E_LAST_EXIT="0"
E2E_LAST_STDOUT=""
E2E_LAST_STDERR=""
E2E_LAST_CMD_SEQ="0"
E2E_LAST_RECEIPT=""
E2E_LAST_SECRET_WRITTEN="0"
_E2E_FINISHED="0"
_E2E_INITIALIZED="0"

_e2e_harness_error() {
  local msg="$1"
  printf 'e2e harness error: %s\n' "$msg" >&2
  if [ -n "${E2E_META_DIR}" ] && [ -d "${E2E_META_DIR}" ]; then
    printf '2\n' > "${E2E_META_DIR}/harness_exit"
  fi
  exit 2
}

_e2e_ensure_tool() {
  if [ -n "${FROB_E2E_TOOL:-}" ] && [ -x "${FROB_E2E_TOOL}" ]; then
    FROB_E2E_TOOL="$(_e2e_abs_cmd_path "${FROB_E2E_TOOL}")"
    export FROB_E2E_TOOL
    return 0
  fi

  local tbase="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-e2e"
  local cand
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    local abs_ctd
    abs_ctd="$(_e2e_abs_path "${CARGO_TARGET_DIR}")"
    for cand in "${abs_ctd}/debug/frob-e2e" "${abs_ctd}/release/frob-e2e"; do
      if [ -x "$cand" ]; then
        FROB_E2E_TOOL="$cand"
        export FROB_E2E_TOOL
        return 0
      fi
    done
  fi
  for cand in \
    "${E2E_REPO_ROOT}/target/debug/frob-e2e" \
    "${E2E_REPO_ROOT}/target/release/frob-e2e" \
    "${tbase}/debug/frob-e2e" \
    "${tbase}/release/frob-e2e"; do
    if [ -x "$cand" ]; then
      FROB_E2E_TOOL="$(_e2e_abs_path "$cand")"
      export FROB_E2E_TOOL
      return 0
    fi
  done

  # Build via PATH cargo shim (never invoke cargo by absolute path).
  if ! command -v cargo >/dev/null 2>&1; then
    _e2e_harness_error "cargo not found on PATH and FROB_E2E_TOOL is unset"
  fi
  mkdir -p "$tbase"
  tbase="$(_e2e_abs_path "$tbase")"
  if command -v frob_envelope_run >/dev/null 2>&1; then
    if ! FROB_ENVELOPE_LOG_FILE="${tbase}/ensure_tool_envelope.ndjson" \
      frob_envelope_run --class E0 -- env "CARGO_TARGET_DIR=$tbase" cargo build -p frob-conformance --bin frob-e2e --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" >&2; then
      _e2e_harness_error "failed to build frob-e2e"
    fi
  elif ! CARGO_TARGET_DIR="$tbase" cargo build -p frob-conformance --bin frob-e2e --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" >&2; then
    _e2e_harness_error "failed to build frob-e2e"
  fi
  if [ -x "${tbase}/debug/frob-e2e" ]; then
    FROB_E2E_TOOL="${tbase}/debug/frob-e2e"
    export FROB_E2E_TOOL
    return 0
  fi
  _e2e_harness_error "frob-e2e binary not found after build"
}

_e2e_read_header_key() {
  local script_path="$1"
  local key="$2"
  [ -f "$script_path" ] || return 0
  local line token
  while IFS= read -r line; do
    case "$line" in
      "# e2e:"*)
        line="${line#\# e2e:}"
        for token in $line; do
          case "$token" in
            "${key}="*)
              printf '%s' "${token#*=}"
              return 0
              ;;
          esac
        done
        ;;
      "#"*|"")
        ;;
      *)
        break
        ;;
    esac
  done < "$script_path"
}

_e2e_read_toolchain() {
  local tc_file="${E2E_REPO_ROOT}/rust-toolchain.toml"
  if [ -f "$tc_file" ]; then
    local ch
    ch="$(awk -F'"' '/^[[:space:]]*channel[[:space:]]*=/{print $2; exit}' "$tc_file")"
    if [ -n "$ch" ]; then
      printf '%s' "$ch"
      return 0
    fi
  fi
  printf 'unknown'
}

_e2e_host_fingerprint() {
  local os arch raw
  os="$(uname -s 2>/dev/null || echo unknown)"
  arch="$(uname -m 2>/dev/null || echo unknown)"
  raw="${os}:${arch}"
  if [ -x "${FROB_E2E_TOOL:-}" ]; then
    local tmpf="${E2E_META_DIR}/host_fp.in"
    printf '%s' "$raw" > "$tmpf"
    "${FROB_E2E_TOOL}" cmp sha256 "$tmpf" 2>/dev/null | cut -c1-16
  else
    printf '0000000000000000'
  fi
}

_e2e_parse_kv_output() {
  local kv_text="$1"
  local line k v
  while IFS= read -r line; do
    case "$line" in
      *=*)
        k="${line%%=*}"
        v="${line#*=}"
        case "$k" in
          E2E_LAST_EXIT) E2E_LAST_EXIT="$v"; export E2E_LAST_EXIT ;;
          E2E_LAST_STDOUT) E2E_LAST_STDOUT="$v"; export E2E_LAST_STDOUT ;;
          E2E_LAST_STDERR) E2E_LAST_STDERR="$v"; export E2E_LAST_STDERR ;;
          E2E_LAST_CMD_SEQ) E2E_LAST_CMD_SEQ="$v"; export E2E_LAST_CMD_SEQ ;;
          E2E_LAST_RECEIPT) E2E_LAST_RECEIPT="$v"; export E2E_LAST_RECEIPT ;;
          E2E_LAST_SECRET_WRITTEN) E2E_LAST_SECRET_WRITTEN="$v" ;;
        esac
        ;;
    esac
  done <<EOF
$kv_text
EOF
}

_e2e_record_gate() {
  local g="$1"
  [ -n "$g" ] || return 0
  if ! grep -Fxq "$g" "${E2E_META_DIR}/gates.txt" 2>/dev/null; then
    printf '%s\n' "$g" >> "${E2E_META_DIR}/gates.txt"
  fi
}

_e2e_gates_csv() {
  if [ ! -s "${E2E_META_DIR}/gates.txt" ]; then
    printf ''
    return 0
  fi
  tr '\n' ',' < "${E2E_META_DIR}/gates.txt" | sed 's/,$//'
}

_e2e_extract_tags() {
  _E2E_TAG_ARGS=()
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --gate)
        [ "$#" -ge 2 ] || _e2e_harness_error "--gate requires an argument"
        _e2e_record_gate "$2"
        _E2E_TAG_ARGS=(${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"} --gate "$2")
        shift 2
        ;;
      --ka|--cx|--nc|--mr)
        [ "$#" -ge 2 ] || _e2e_harness_error "$1 requires an argument"
        _E2E_TAG_ARGS=(${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"} "$1" "$2")
        shift 2
        ;;
      *)
        _e2e_harness_error "unexpected trailing tag option: $1"
        ;;
    esac
  done
}

_e2e_finish() {
  local raw_rc=$?
  if [ "${_E2E_FINISHED}" = "1" ] || [ "${_E2E_INITIALIZED}" != "1" ]; then
    exit "$raw_rc"
  fi
  _E2E_FINISHED="1"

  # Close active step if any
  if [ -n "${E2E_CURRENT_STEP}" ]; then
    "${FROB_E2E_TOOL}" emit \
      --log "${E2E_LOG_FILE}" \
      --transcript "${E2E_TRANSCRIPT_FILE}" \
      --event end \
      --run-id "${E2E_RUN_ID}" \
      --script "${E2E_SCRIPT}" \
      --bead "${E2E_BEAD}" \
      --step "${E2E_CURRENT_STEP}" \
      --seed "${E2E_SEED}" >/dev/null 2>&1 || true
    E2E_CURRENT_STEP=""
  fi

  local harness_rc=""
  if [ -f "${E2E_META_DIR}/harness_exit" ]; then
    harness_rc="$(cat "${E2E_META_DIR}/harness_exit")"
  fi
  local reg_mode="${E2E_REGISTRIES_MODE}"
  if [ -f "${E2E_META_DIR}/registries_mode" ]; then
    reg_mode="$(cat "${E2E_META_DIR}/registries_mode")"
  fi

  local force_exit=""
  if [ -n "$harness_rc" ]; then
    force_exit="$harness_rc"
  elif [ "$raw_rc" -eq 2 ] || [ "$raw_rc" -eq 77 ]; then
    force_exit="$raw_rc"
  elif [ "$raw_rc" -eq 124 ] || [ "$raw_rc" -eq 126 ] || [ "$raw_rc" -eq 127 ] || [ "$raw_rc" -ge 128 ]; then
    # A timeout, missing/unexecutable command, or signal is a harness failure (exit 2),
    # never a caught planted assertion (exit 1).
    force_exit="2"
  elif [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    if [ "$raw_rc" -ne 0 ]; then
      force_exit="$raw_rc"
    else
      force_exit="77"
    fi
  elif [ "$raw_rc" -ne 0 ]; then
    force_exit="1"
  fi

  local gates_csv
  gates_csv="$(_e2e_gates_csv)"

  local emit_args=(
    emit
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --event summary
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step ""
    --seed "${E2E_SEED}"
    --registries "${reg_mode}"
  )
  if [ -n "$gates_csv" ]; then
    emit_args=("${emit_args[@]}" --gates "$gates_csv")
  fi
  if [ -n "$force_exit" ]; then
    emit_args=("${emit_args[@]}" --exit "$force_exit")
  fi

  local sum_out sum_rc=0
  sum_out="$("${FROB_E2E_TOOL}" "${emit_args[@]}" 2>&1)" || sum_rc=$?
  if [ "$sum_rc" -ne 0 ]; then
    printf 'e2e harness error: failed to emit summary: %s\n' "$sum_out" >&2
    exit 2
  fi

  local final_exit="" line
  while IFS= read -r line; do
    case "$line" in
      E2E_SUMMARY_EXIT=*)
        final_exit="${line#E2E_SUMMARY_EXIT=}"
        ;;
    esac
  done <<EOF
$sum_out
EOF

  if [ -n "$force_exit" ]; then
    exit "$force_exit"
  elif [ -n "$final_exit" ]; then
    if [ "$final_exit" -eq 0 ] && [ "$raw_rc" -ne 0 ]; then
      exit 1
    fi
    exit "$final_exit"
  else
    exit "$raw_rc"
  fi
}

# ---------------------------------------------------------------------------
# 1. e2e_init <script> <bead> [script arguments...]
# ---------------------------------------------------------------------------
e2e_init() {
  [ "$#" -ge 2 ] || _e2e_harness_error "e2e_init requires <script> <bead>"
  E2E_SCRIPT="$1"
  E2E_BEAD="$2"
  shift 2

  # A forwarded --dry-run must stop before even building frob-e2e.
  # Scripts that consume the flag themselves can still use E2E_DRY_RUN
  # for logged previews. Arguments after -- belong to the child command.
  local arg
  for arg in "$@"; do
    case "$arg" in
      --) break ;;
      --dry-run)
        printf '[dry-run] %s.sh\n' "$E2E_SCRIPT"
        exit 77
        ;;
    esac
  done

  _e2e_ensure_tool

  # Resolve product binaries and env-overridable paths to absolute paths before cd into E2E_WORK_DIR
  if [ -z "${FROB_BIN:-}" ]; then
    if command -v frob >/dev/null 2>&1; then
      FROB_BIN="$(command -v frob)"
    elif [ -x "${E2E_REPO_ROOT}/target/release/frob" ]; then
      FROB_BIN="${E2E_REPO_ROOT}/target/release/frob"
    else
      FROB_BIN="${E2E_REPO_ROOT}/target/debug/frob"
    fi
  else
    FROB_BIN="$(_e2e_abs_cmd_path "${FROB_BIN}")"
  fi
  if [ -n "${FROBD_BIN:-}" ]; then
    FROBD_BIN="$(_e2e_abs_cmd_path "${FROBD_BIN}")"
  else
    FROBD_BIN="$(command -v frobd 2>/dev/null || echo "${E2E_REPO_ROOT}/target/release/frobd")"
  fi
  if [ -n "${FROB_MCP_BIN:-}" ]; then
    FROB_MCP_BIN="$(_e2e_abs_cmd_path "${FROB_MCP_BIN}")"
  else
    FROB_MCP_BIN="$(command -v frob-mcp 2>/dev/null || echo "${E2E_REPO_ROOT}/target/release/frob-mcp")"
  fi
  export FROB_BIN FROBD_BIN FROB_MCP_BIN

  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    CARGO_TARGET_DIR="$(_e2e_abs_path "${CARGO_TARGET_DIR}")"
    export CARGO_TARGET_DIR
  fi
  if [ -n "${E2E_FIXTURES:-}" ]; then
    E2E_FIXTURES="$(_e2e_abs_path "${E2E_FIXTURES}")"
    export E2E_FIXTURES
  fi
  if [ -n "${FROB_GAUNTLET_RECEIPTS_DIR:-}" ]; then
    FROB_GAUNTLET_RECEIPTS_DIR="$(_e2e_abs_path "${FROB_GAUNTLET_RECEIPTS_DIR}")"
    export FROB_GAUNTLET_RECEIPTS_DIR
  fi
  if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
    FROB_PRIVATE_ROOT="$(_e2e_abs_path "${FROB_PRIVATE_ROOT}")"
    export FROB_PRIVATE_ROOT
  fi

  # Determine seed: FROB_E2E_SEED -> E2E_SEED -> header seed -> 0
  local hdr_seed=""
  if [ -n "${BASH_SOURCE[1]:-}" ]; then
    hdr_seed="$(_e2e_read_header_key "${BASH_SOURCE[1]}" "seed")"
  fi
  if [ -z "$hdr_seed" ] && [ -f "$0" ]; then
    hdr_seed="$(_e2e_read_header_key "$0" "seed")"
  fi
  E2E_SEED="${FROB_E2E_SEED:-${E2E_SEED:-${hdr_seed:-0}}}"
  case "$E2E_SEED" in
    ''|*[!0-9]*)
      _e2e_harness_error "seed must be an unsigned decimal integer, got: ${E2E_SEED}"
      ;;
  esac
  FROB_E2E_SEED="$E2E_SEED"
  export FROB_E2E_SEED E2E_SEED

  # Create log directory layout (canonicalized with pwd -P so symlinked roots never split cwd vs scratch_root)
  local logs_root="${E2E_LOGS_ROOT:-${E2E_REPO_ROOT}/target/e2e-logs}"
  mkdir -p "${logs_root}/${E2E_SCRIPT}"
  local script_log_dir
  script_log_dir="$(cd "${logs_root}/${E2E_SCRIPT}" && pwd -P)"
  [ -w "${script_log_dir}" ] || _e2e_harness_error "log directory is not writable: ${script_log_dir}"

  local utc_base utc_stamp suffix=0
  utc_base="$(date -u +%Y%m%dT%H%M%SZ)"
  utc_stamp="$utc_base"
  # Reserve the artifacts directory atomically with mkdir so concurrent runs
  # starting in the same second never share a log, transcript, or artifact dir.
  if ! mkdir "${script_log_dir}/${utc_stamp}.artifacts" 2>/dev/null; then
    utc_stamp="${utc_base}-$$"
    while ! mkdir "${script_log_dir}/${utc_stamp}.artifacts" 2>/dev/null; do
      suffix=$((suffix + 1))
      if [ "$suffix" -ge 1000 ]; then
        _e2e_harness_error "failed to reserve unique artifacts directory under ${script_log_dir}"
      fi
      utc_stamp="${utc_base}-$$-${suffix}"
    done
  fi

  E2E_LOG_FILE="${script_log_dir}/${utc_stamp}.ndjson"
  E2E_TRANSCRIPT_FILE="${script_log_dir}/${utc_stamp}.transcript.txt"
  E2E_ARTIFACTS_DIR="${script_log_dir}/${utc_stamp}.artifacts"
  printf '%s\n' "${utc_stamp}" > "${script_log_dir}/.LATEST.$$"
  mv "${script_log_dir}/.LATEST.$$" "${script_log_dir}/LATEST"

  # Create scratch directory layout (canonicalized with pwd -P)
  local scratch_root="${E2E_SCRATCH_ROOT:-${E2E_REPO_ROOT}/target/e2e-scratch}"
  mkdir -p "${scratch_root}/${E2E_SCRIPT}"
  local id_seed_dir
  id_seed_dir="$(cd "${scratch_root}/${E2E_SCRIPT}" && pwd -P)"
  local tmp_id_in="${id_seed_dir}/.id_${utc_stamp}_$$"
  printf '%s:%s:%s' "${E2E_SCRIPT}" "${utc_stamp}" "$$" > "$tmp_id_in"
  local hex8
  hex8="$("${FROB_E2E_TOOL}" cmp sha256 "$tmp_id_in" | cut -c1-8)"
  E2E_RUN_ID="${utc_stamp}-${hex8}"

  E2E_SCRATCH_DIR="${id_seed_dir}/${E2E_RUN_ID}"
  E2E_WORK_DIR="${E2E_SCRATCH_DIR}/work"
  E2E_META_DIR="${E2E_SCRATCH_DIR}/_meta"
  FROB_STATE="${E2E_SCRATCH_DIR}/state"

  mkdir -p "${FROB_STATE}" "${E2E_WORK_DIR}" "${E2E_META_DIR}"
  chmod 0700 "${FROB_STATE}"
  : > "${E2E_META_DIR}/keys.txt"
  : > "${E2E_META_DIR}/gates.txt"
  printf 'of-record\n' > "${E2E_META_DIR}/registries_mode"
  export FROB_STATE E2E_RUN_ID E2E_LOG_FILE E2E_TRANSCRIPT_FILE E2E_ARTIFACTS_DIR E2E_SCRATCH_DIR E2E_WORK_DIR

  # Scale, devices, plant
  if [ "${E2E_SMALL:-0}" = "1" ] || [ "${E2E_QUICK:-0}" = "1" ]; then
    E2E_SCALE="small"
  else
    E2E_SCALE="full"
  fi
  local devices="${E2E_DEVICES:-cpu}"
  local plant="${E2E_PLANT_FAILURE:-}"

  # Repo provenance (strictly read-only)
  local commit dirty dirty_out toolchain frob_ver host_os host_arch host_fp
  commit="$(git --no-optional-locks -C "${E2E_REPO_ROOT}" rev-parse HEAD 2>/dev/null || echo unknown)"
  dirty_out="$(git --no-optional-locks -C "${E2E_REPO_ROOT}" status --porcelain --untracked-files=no 2>/dev/null || true)"
  if [ -n "$dirty_out" ]; then
    dirty="true"
  else
    dirty="false"
  fi
  toolchain="$(_e2e_read_toolchain)"
  frob_ver="unbuilt"
  if [ -x "${FROB_BIN}" ]; then
    frob_ver="$("${FROB_BIN}" --version 2>/dev/null | head -n 1 || echo unknown)"
  fi
  host_os="$(uname -s 2>/dev/null | tr 'ABCDEFGHIJKLMNOPQRSTUVWXYZ' 'abcdefghijklmnopqrstuvwxyz' || echo unknown)"
  host_arch="$(uname -m 2>/dev/null || echo unknown)"
  host_fp="$(_e2e_host_fingerprint)"

  cd "${E2E_WORK_DIR}" || _e2e_harness_error "cannot cd to ${E2E_WORK_DIR}"

  local start_args=(
    emit
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --event start
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step ""
    --seed "${E2E_SEED}"
    --commit "${commit}"
    --dirty "${dirty}"
    --toolchain "${toolchain}"
    --frob-version "${frob_ver}"
    --host-os "${host_os}"
    --host-arch "${host_arch}"
    --host-fingerprint "${host_fp}"
    --scale "${E2E_SCALE}"
    --devices "${devices}"
    --plant "${plant}"
  )
  local arg
  for arg in "$@"; do
    start_args=("${start_args[@]}" --arg "$arg")
  done

  if ! "${FROB_E2E_TOOL}" "${start_args[@]}" >/dev/null; then
    _e2e_harness_error "failed to emit script start line"
  fi

  _E2E_INITIALIZED="1"
  # On a fatal signal, Bash can pass the last successful command's status
  # to EXIT. Give the summary an explicit harness failure instead.
  trap 'exit 2' HUP INT TERM
  trap _e2e_finish EXIT
}

# ---------------------------------------------------------------------------
# 2. e2e_step <id> <title>
# ---------------------------------------------------------------------------
e2e_step() {
  [ "$#" -ge 2 ] || _e2e_harness_error "e2e_step requires <id> <title>"
  local step_id="$1"
  local title="$2"

  if [ -n "${E2E_CURRENT_STEP}" ]; then
    "${FROB_E2E_TOOL}" emit \
      --log "${E2E_LOG_FILE}" \
      --transcript "${E2E_TRANSCRIPT_FILE}" \
      --event end \
      --run-id "${E2E_RUN_ID}" \
      --script "${E2E_SCRIPT}" \
      --bead "${E2E_BEAD}" \
      --step "${E2E_CURRENT_STEP}" \
      --seed "${E2E_SEED}" >/dev/null || _e2e_harness_error "failed to emit step end"
  fi

  E2E_CURRENT_STEP="$step_id"
  "${FROB_E2E_TOOL}" emit \
    --log "${E2E_LOG_FILE}" \
    --transcript "${E2E_TRANSCRIPT_FILE}" \
    --event start \
    --run-id "${E2E_RUN_ID}" \
    --script "${E2E_SCRIPT}" \
    --bead "${E2E_BEAD}" \
    --step "${E2E_CURRENT_STEP}" \
    --seed "${E2E_SEED}" \
    --title "${title}" >/dev/null || _e2e_harness_error "failed to emit step start"
}

# ---------------------------------------------------------------------------
# 3. e2e_cmd [--name n] [--expect-exit 0,2] -- <command...>
# ---------------------------------------------------------------------------
# The tool reports the child's status separately from its own. A wrapper
# such as env can run even though the driver it was asked to start cannot.
# Keep those failures out of both plant assertions and expected rejections.
_e2e_parse_run_result() {
  local expected="${2:-}"
  # A truncated result must never reuse the preceding command or its receipt.
  E2E_LAST_EXIT=""
  E2E_LAST_STDOUT=""
  E2E_LAST_STDERR=""
  E2E_LAST_CMD_SEQ=""
  E2E_LAST_RECEIPT=""
  E2E_LAST_SECRET_WRITTEN=0
  _e2e_parse_kv_output "$1"
  case "$E2E_LAST_EXIT" in
    "") _e2e_harness_error "step $E2E_CURRENT_STEP: missing command status" ;;
    *[!0-9]*) _e2e_harness_error "step $E2E_CURRENT_STEP: invalid command status" ;;
    126|127)
      case ",$expected," in
        *,"$E2E_LAST_EXIT",*) return 0 ;;
      esac
      _e2e_harness_error "step $E2E_CURRENT_STEP: driver unavailable (exit $E2E_LAST_EXIT)"
      ;;
  esac
}

e2e_cmd() {
  local name="" expect_exit="0"
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --name)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_cmd --name requires a value"
        name="$2"
        shift 2
        ;;
      --expect-exit)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_cmd --expect-exit requires a value"
        expect_exit="$2"
        shift 2
        ;;
      --)
        shift
        break
        ;;
      *)
        _e2e_harness_error "e2e_cmd: unexpected option '$1' (missing '--'?)"
        ;;
    esac
  done
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_cmd requires a command after --"

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run] %s\n' "$*"
    return 0
  fi

  local run_args=(
    run
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --artifacts-dir "${E2E_ARTIFACTS_DIR}"
    --scratch-root "${E2E_SCRATCH_DIR}"
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step "${E2E_CURRENT_STEP}"
    --seed "${E2E_SEED}"
    --expect-exit "${expect_exit}"
  )
  if [ -n "$name" ]; then
    run_args=("${run_args[@]}" --name "$name")
  fi
  if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
    run_args=("${run_args[@]}" --private-root "${FROB_PRIVATE_ROOT}")
  fi

  _e2e_run_wrapped_cmd "cmd" "${run_args[@]}" -- "$@"
  if [ "${_E2E_WRAP_RC}" -ne 0 ]; then
    _e2e_harness_error "frob-e2e run failed for step $E2E_CURRENT_STEP (exit ${_E2E_WRAP_RC})"
  fi
  _e2e_parse_run_result "${_E2E_WRAP_OUT}" "$expect_exit"
}

# ---------------------------------------------------------------------------
# 4. e2e_get [--file <path>] <json-pointer>
# ---------------------------------------------------------------------------
e2e_get() {
  local file="${E2E_LAST_STDOUT}"
  if [ "${1:-}" = "--file" ]; then
    [ "$#" -ge 3 ] || _e2e_harness_error "e2e_get --file requires <path> <json-pointer>"
    file="$2"
    shift 2
  fi
  [ "$#" -eq 1 ] || _e2e_harness_error "e2e_get requires <json-pointer>"
  local ptr="$1"
  if [ "$file" != "-" ]; then
    [ -n "$file" ] && [ -f "$file" ] || _e2e_harness_error "e2e_get: input file missing: ${file}"
  fi
  "${FROB_E2E_TOOL}" get --file "$file" "$ptr"
}

# ---------------------------------------------------------------------------
# 5. Assertions
# ---------------------------------------------------------------------------
_e2e_emit_assert() {
  local name="$1" kind="$2" status="$3"
  shift 3
  local args=(
    emit
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --event assert
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step "${E2E_CURRENT_STEP}"
    --seed "${E2E_SEED}"
    --name "${name}"
    --kind "${kind}"
    --status "${status}"
  )
  if [ "$status" = "fail" ]; then
    args=("${args[@]}" --cmd-seq "${E2E_LAST_CMD_SEQ:-0}")
    if [ -n "${E2E_LAST_STDOUT:-}" ]; then
      args=("${args[@]}" --artifact "${E2E_LAST_STDOUT}")
    fi
  fi
  if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
    args=("${args[@]}" --private-root "${FROB_PRIVATE_ROOT}")
  fi
  "${FROB_E2E_TOOL}" "${args[@]}" "$@" >/dev/null || _e2e_harness_error "failed to emit assert ${name}"
}

e2e_assert_eq() {
  [ "$#" -ge 3 ] || _e2e_harness_error "e2e_assert_eq requires <name> <observed> <expected>"
  local name="$1" obs="$2" exp="$3"
  shift 3
  _e2e_extract_tags "$@"
  if [ "$obs" = "$exp" ]; then
    _e2e_emit_assert "$name" "eq" "pass" --observed "$obs" --expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    _e2e_emit_assert "$name" "eq" "fail" --observed "$obs" --expected "$exp" \
      --diff-path "$name" --diff-observed "$obs" --diff-expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  fi
}

# Cargo uses 101 for compilation errors too. Count a mutation only when a
# complete libtest --format=pretty run failed every named test exactly once.
# Pass --exact to disallow additional failures (e.g. an isolated mutation).
e2e_assert_libtest_control() {
  [ "$#" -ge 3 ] || _e2e_harness_error "expected <nc> <gate> [--exact] <test>..."
  local id="$1" gate="$2" exact=0 observed expected failures caught=false
  shift 2
  if [ "$1" = --exact ]; then exact=1; shift; fi
  [ "$#" -gt 0 ] || _e2e_harness_error "missing libtest failure names"
  if [ "${E2E_DRY_RUN:-0}" = 1 ]; then return 0; fi
  _e2e_record_gate "$gate"
  expected="exit=101 failed=$*"
  if failures=$(awk -v names="$*" -v exact="$exact" '
    BEGIN { n=split(names,want," ") }
    /^test [^ ]+ \.\.\. FAILED$/ { seen[$2]++; total++; list=list " " $2 }
    /^test result: FAILED\. [0-9]+ passed; [0-9]+ failed;/ { summaries++; count=$6 }
    END {
      ok=(summaries==1 && total==count && (!exact || total==n))
      for (i=1;i<=n;i++) if (seen[want[i]]!=1) ok=0
      print substr(list,2) " (summaries=" summaries+0 ", reported=" count+0 ")"
      exit !ok
    }' "$E2E_LAST_STDOUT") && [ "$E2E_LAST_EXIT" = 101 ]; then
    caught=true
  fi
  observed="exit=$E2E_LAST_EXIT failed=$failures"
  local tags=(--gate "$gate" --nc "$id" --observed "$observed" --expected "$expected")
  if [ "$caught" = true ]; then
    _e2e_emit_assert "$id" negative-control pass --caught true "${tags[@]}"
  else
    _e2e_emit_assert "$id" negative-control fail --caught false "${tags[@]}" \
      --diff-path "$id" --diff-observed "$observed" --diff-expected "$expected"
  fi
}

e2e_assert_num() {
  [ "$#" -ge 4 ] || _e2e_harness_error "e2e_assert_num requires <name> <observed> <op> <threshold> [unit]"
  local name="$1" obs="$2" op="$3" thr="$4" unit=""
  shift 4
  if [ "$#" -gt 0 ]; then
    case "$1" in
      --*) ;;
      *) unit="$1"; shift ;;
    esac
  fi
  _e2e_extract_tags "$@"
  local extra=(--observed "$obs" --expected "$thr" --op "$op")
  if [ -n "$unit" ]; then
    extra=("${extra[@]}" --unit "$unit")
  fi
  local cmp_rc=0
  "${FROB_E2E_TOOL}" cmp num "$obs" "$op" "$thr" >/dev/null 2>&1 || cmp_rc=$?
  if [ "$cmp_rc" -eq 0 ]; then
    _e2e_emit_assert "$name" "num" "pass" "${extra[@]}" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  elif [ "$cmp_rc" -eq 1 ]; then
    _e2e_emit_assert "$name" "num" "fail" "${extra[@]}" \
      --diff-path "$name" --diff-observed "$obs" --diff-expected "${op} ${thr}" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    _e2e_harness_error "e2e_assert_num '${name}': invalid comparison '${obs} ${op} ${thr}' (exit ${cmp_rc})"
  fi
}

e2e_assert_close() {
  [ "$#" -ge 5 ] || _e2e_harness_error "e2e_assert_close requires <name> <observed> <expected> <abs|rel> <tol> [unit]"
  local name="$1" obs="$2" exp="$3" mode="$4" tol="$5" unit=""
  shift 5
  if [ "$#" -gt 0 ]; then
    case "$1" in
      --*) ;;
      *) unit="$1"; shift ;;
    esac
  fi
  _e2e_extract_tags "$@"
  local extra=(--observed "$obs" --expected "$exp" --op "$mode" --tolerance "$tol")
  if [ -n "$unit" ]; then
    extra=("${extra[@]}" --unit "$unit")
  fi
  local cmp_rc=0
  "${FROB_E2E_TOOL}" cmp close "$obs" "$exp" "$mode" "$tol" >/dev/null 2>&1 || cmp_rc=$?
  if [ "$cmp_rc" -eq 0 ]; then
    _e2e_emit_assert "$name" "close" "pass" "${extra[@]}" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  elif [ "$cmp_rc" -eq 1 ]; then
    _e2e_emit_assert "$name" "close" "fail" "${extra[@]}" \
      --diff-path "$name" --diff-observed "$obs" --diff-expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    _e2e_harness_error "e2e_assert_close '${name}': invalid close check '${obs}' vs '${exp}' (${mode} ${tol}, exit ${cmp_rc})"
  fi
}

e2e_assert_rational() {
  [ "$#" -ge 3 ] || _e2e_harness_error "e2e_assert_rational requires <name> <observed> <expected>"
  local name="$1" obs="$2" exp="$3"
  shift 3
  _e2e_extract_tags "$@"
  local cmp_rc=0
  "${FROB_E2E_TOOL}" cmp rational "$obs" "$exp" >/dev/null 2>&1 || cmp_rc=$?
  if [ "$cmp_rc" -eq 0 ]; then
    _e2e_emit_assert "$name" "rational" "pass" --observed "$obs" --expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  elif [ "$cmp_rc" -eq 1 ]; then
    _e2e_emit_assert "$name" "rational" "fail" --observed "$obs" --expected "$exp" \
      --diff-path "$name" --diff-observed "$obs" --diff-expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    _e2e_harness_error "e2e_assert_rational '${name}': invalid rational '${obs}' vs '${exp}' (exit ${cmp_rc})"
  fi
}

e2e_assert_digest_eq() {
  [ "$#" -ge 3 ] || _e2e_harness_error "e2e_assert_digest_eq requires <name> <a> <b>"
  local name="$1" a="$2" b="$3"
  shift 3
  _e2e_extract_tags "$@"
  local cmp_rc=0
  "${FROB_E2E_TOOL}" cmp digest "$a" "$b" >/dev/null 2>&1 || cmp_rc=$?
  if [ "$cmp_rc" -eq 0 ]; then
    _e2e_emit_assert "$name" "digest" "pass" --observed "$a" --expected "$b" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  elif [ "$cmp_rc" -eq 1 ]; then
    _e2e_emit_assert "$name" "digest" "fail" --observed "$a" --expected "$b" \
      --diff-path "$name" --diff-observed "$a" --diff-expected "$b" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    _e2e_harness_error "e2e_assert_digest_eq '${name}': invalid digest comparison (exit ${cmp_rc})"
  fi
}

e2e_assert_json() {
  [ "$#" -ge 3 ] || _e2e_harness_error "e2e_assert_json requires <name> <pointer> <expected>"
  local name="$1" ptr="$2" exp="$3"
  shift 3
  _e2e_extract_tags "$@"
  local obs="" rc=0
  if [ -n "${E2E_LAST_STDOUT}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    obs="$("${FROB_E2E_TOOL}" get --file "${E2E_LAST_STDOUT}" "$ptr" 2>/dev/null)" || rc=$?
  else
    rc=1
  fi
  if [ "$rc" -eq 0 ] && [ "$obs" = "$exp" ]; then
    _e2e_emit_assert "$name" "json" "pass" --observed "$obs" --expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    [ "$rc" -eq 0 ] || obs="<missing:${ptr}>"
    _e2e_emit_assert "$name" "json" "fail" --observed "$obs" --expected "$exp" \
      --diff-path "$ptr" --diff-observed "$obs" --diff-expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  fi
}

e2e_assert_file() {
  [ "$#" -ge 2 ] || _e2e_harness_error "e2e_assert_file requires <name> <path>"
  local name="$1" fpath="$2"
  shift 2
  _e2e_extract_tags "$@"
  if [ -e "$fpath" ]; then
    local sha
    sha="$("${FROB_E2E_TOOL}" cmp sha256 "$fpath" 2>/dev/null || echo present)"
    _e2e_emit_assert "$name" "file" "pass" --observed "$sha" --expected "exists" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    _e2e_emit_assert "$name" "file" "fail" --observed "missing" --expected "exists" \
      --diff-path "$fpath" --diff-observed "missing" --diff-expected "exists" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  fi
}

e2e_assert_repairs_order() {
  [ "$#" -ge 2 ] || _e2e_harness_error "e2e_assert_repairs_order requires <name> <code1,code2,...>"
  local name="$1" codes="$2"
  shift 2
  _e2e_extract_tags "$@"
  local obs="" rc=0
  if [ -n "${E2E_LAST_STDOUT}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    obs="$("${FROB_E2E_TOOL}" cmp repairs "${E2E_LAST_STDOUT}" "$codes" 2>&1)" || rc=$?
  else
    obs="<no-stdout>"
    rc=1
  fi
  if [ "$rc" -eq 0 ]; then
    _e2e_emit_assert "$name" "refusal" "pass" --observed "$codes" --expected "$codes" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    _e2e_emit_assert "$name" "refusal" "fail" --observed "$obs" --expected "$codes" \
      --diff-path "/refusal/repairs" --diff-observed "$obs" --diff-expected "$codes" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  fi
}

# ---------------------------------------------------------------------------
# 6. e2e_expect_refusal <FROB-REF-nnn> [exit] -- <command...>
# ---------------------------------------------------------------------------
e2e_expect_refusal() {
  [ "$#" -ge 3 ] || _e2e_harness_error "e2e_expect_refusal requires <CODE> [exit] -- <command...>"
  local code="$1"
  shift
  local exp_exit="3"
  if [ "${1:-}" != "--" ]; then
    exp_exit="$1"
    shift
  fi
  [ "${1:-}" = "--" ] || _e2e_harness_error "e2e_expect_refusal requires '--' before command"
  shift
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_expect_refusal requires a command after --"

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run expect-refusal %s exit=%s] %s\n' "$code" "$exp_exit" "$*"
    return 0
  fi

  local run_args=(
    run
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --artifacts-dir "${E2E_ARTIFACTS_DIR}"
    --scratch-root "${E2E_SCRATCH_DIR}"
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step "${E2E_CURRENT_STEP}"
    --seed "${E2E_SEED}"
    --expect-refusal "$code"
    --expect-exit "$exp_exit"
  )
  if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
    run_args=("${run_args[@]}" --private-root "${FROB_PRIVATE_ROOT}")
  fi

  _e2e_run_wrapped_cmd "refusal" "${run_args[@]}" -- "$@"
  if [ "${_E2E_WRAP_RC}" -ne 0 ]; then
    _e2e_harness_error "frob-e2e run failed for e2e_expect_refusal $code (exit ${_E2E_WRAP_RC})"
  fi
  _e2e_parse_run_result "${_E2E_WRAP_OUT}" "$exp_exit"
}

# ---------------------------------------------------------------------------
# 7. e2e_expect_caught <control> [--gate G] [--nc NC] -- <command...>
# ---------------------------------------------------------------------------
e2e_expect_caught() {
  [ "$#" -ge 3 ] || _e2e_harness_error "e2e_expect_caught requires <control> [tags...] -- <command...>"
  local control="$1"
  shift
  local extra_tags=()
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --gate)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_expect_caught --gate requires a value"
        _e2e_record_gate "$2"
        extra_tags=(${extra_tags[@]+"${extra_tags[@]}"} --gate "$2")
        shift 2
        ;;
      --nc|--cx|--ka|--mr)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_expect_caught $1 requires a value"
        extra_tags=(${extra_tags[@]+"${extra_tags[@]}"} "$1" "$2")
        shift 2
        ;;
      --)
        shift
        break
        ;;
      *)
        _e2e_harness_error "e2e_expect_caught: unexpected arg '$1' before --"
        ;;
    esac
  done
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_expect_caught requires a command after --"

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run expect-caught %s] %s\n' "$control" "$*"
    return 0
  fi

  local run_args=(
    run
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --artifacts-dir "${E2E_ARTIFACTS_DIR}"
    --scratch-root "${E2E_SCRATCH_DIR}"
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step "${E2E_CURRENT_STEP}"
    --seed "${E2E_SEED}"
    --expect-caught "$control"
    ${extra_tags[@]+"${extra_tags[@]}"}
  )
  if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
    run_args=("${run_args[@]}" --private-root "${FROB_PRIVATE_ROOT}")
  fi

  _e2e_run_wrapped_cmd "caught" "${run_args[@]}" -- "$@"
  if [ "${_E2E_WRAP_RC}" -ne 0 ]; then
    _e2e_harness_error "frob-e2e run failed for e2e_expect_caught $control (exit ${_E2E_WRAP_RC})"
  fi
  _e2e_parse_run_result "${_E2E_WRAP_OUT}"
}

# ---------------------------------------------------------------------------
# 8. e2e_metric <name> <value> <unit> [op threshold] [--observe] [--gate G]
#               [--interval lo hi] [--n count]
#    (Includes review note 5 / Convention 15: --observe logs asserted:false +
#     verdict met|not-met and NEVER emits an assertion.)
# ---------------------------------------------------------------------------
e2e_metric() {
  [ "$#" -ge 3 ] || _e2e_harness_error "e2e_metric requires <name> <value> <unit>"
  local name="$1" val="$2" unit="$3"
  shift 3

  local op="" thr="" observe="0" gate="" iv_lo="" iv_hi="" n_cnt=""
  if [ "$#" -ge 2 ]; then
    case "$1" in
      "<"|"<="|">"|">="|"=="|"!=")
        op="$1"
        thr="$2"
        shift 2
        ;;
    esac
  fi

  while [ "$#" -gt 0 ]; do
    case "$1" in
      --observe)
        observe="1"
        shift
        ;;
      --gate)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_metric --gate requires a value"
        gate="$2"
        _e2e_record_gate "$gate"
        shift 2
        ;;
      --interval)
        [ "$#" -ge 3 ] || _e2e_harness_error "e2e_metric --interval requires <lo> <hi>"
        iv_lo="$2"
        iv_hi="$3"
        shift 3
        ;;
      --n)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_metric --n requires <count>"
        n_cnt="$2"
        shift 2
        ;;
      *)
        _e2e_harness_error "e2e_metric: unknown option '$1'"
        ;;
    esac
  done

  local m_args=(
    emit
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --event metric
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step "${E2E_CURRENT_STEP}"
    --seed "${E2E_SEED}"
    --name "${name}"
    --value "${val}"
    --unit "${unit}"
  )
  local cmp_ok="0"
  if [ -n "$op" ]; then
    m_args=("${m_args[@]}" --op "$op" --threshold "$thr")
    if [ "$observe" = "1" ]; then
      # frob-e2e emit computes the exact rational/decimal verdict when --observe is set.
      m_args=("${m_args[@]}" --observe)
    else
      local cmp_rc=0
      _e2e_cmp_num_or_rational "$val" "$op" "$thr" || cmp_rc=$?
      if [ "$cmp_rc" -eq 0 ]; then
        cmp_ok="1"
      elif [ "$cmp_rc" -ne 1 ]; then
        _e2e_harness_error "e2e_metric '${name}': invalid threshold comparison '${val} ${op} ${thr}' (exit ${cmp_rc})"
      fi
    fi
  elif [ "$observe" = "1" ]; then
    m_args=("${m_args[@]}" --observe)
  fi
  if [ -n "$gate" ]; then
    m_args=("${m_args[@]}" --gate "$gate")
  fi
  if [ -n "$iv_lo" ]; then
    m_args=("${m_args[@]}" --interval-lo "$iv_lo" --interval-hi "$iv_hi")
  fi
  if [ -n "$n_cnt" ]; then
    m_args=("${m_args[@]}" --n "$n_cnt")
  fi

  "${FROB_E2E_TOOL}" "${m_args[@]}" >/dev/null || _e2e_harness_error "failed to emit metric ${name}"

  # Emit threshold assertion ONLY when threshold is given and NOT --observe
  if [ -n "$op" ] && [ "$observe" != "1" ]; then
    local a_tags=()
    if [ -n "$gate" ]; then
      a_tags=(--gate "$gate")
    fi
    if [ "$cmp_ok" = "1" ]; then
      _e2e_emit_assert "metric:${name}" "num" "pass" --observed "$val" --expected "$thr" --op "$op" --unit "$unit" ${a_tags[@]+"${a_tags[@]}"}
    else
      _e2e_emit_assert "metric:${name}" "num" "fail" --observed "$val" --expected "$thr" --op "$op" --unit "$unit" \
        --diff-path "$name" --diff-observed "$val" --diff-expected "${op} ${thr}" ${a_tags[@]+"${a_tags[@]}"}
    fi
  fi
}

# ---------------------------------------------------------------------------
# 9. e2e_gate <GATE-...>  and  e2e_skip <reason>
# ---------------------------------------------------------------------------
e2e_gate() {
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_gate requires <GATE-...>"
  _e2e_record_gate "$1"
}

e2e_skip() {
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_skip requires <reason>"
  local reason="$1"
  _e2e_emit_assert "skip" "check" "skip" --observed "$reason" --reason "$reason"
}

# ---------------------------------------------------------------------------
# 10. e2e_plant <name>
# ---------------------------------------------------------------------------
e2e_plant() {
  [ "$#" -eq 1 ] || _e2e_harness_error "e2e_plant requires <name>"
  [ "${E2E_PLANT_FAILURE:-}" = "$1" ]
}

# ---------------------------------------------------------------------------
# 11. e2e_scene_ready <scene_id> [--tiers ...]
#     (Review note 6: shipped as logged no-op skip naming scene.accept; BD-228
#      fills in the accept body when scene.accept lands.)
# ---------------------------------------------------------------------------
e2e_scene_ready() {
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_scene_ready requires <scene_id>"
  local scene_id="$1"
  _e2e_emit_assert "scene_ready:${scene_id}" "check" "skip" \
    --observed "missing verb: scene.accept" \
    --reason "missing verb: scene.accept"
}

# ---------------------------------------------------------------------------
# 12. e2e_key <label> [--again]
# ---------------------------------------------------------------------------
e2e_key() {
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_key requires <label>"
  local label="$1" again="0"
  shift
  if [ "${1:-}" = "--again" ]; then
    again="1"
    shift
  fi
  [ "$#" -eq 0 ] || _e2e_harness_error "e2e_key: unexpected extra arguments: $*"

  # Validate label grammar: ASCII [a-z0-9][a-z0-9-]* (locale-independent)
  case "$label" in
    [abcdefghijklmnopqrstuvwxyz0123456789]*)
      case "$label" in
        *[!abcdefghijklmnopqrstuvwxyz0123456789-]*)
          _e2e_harness_error "e2e_key: invalid label '${label}'"
          ;;
      esac
      ;;
    *)
      _e2e_harness_error "e2e_key: invalid label '${label}'"
      ;;
  esac

  if grep -Fxq "$label" "${E2E_META_DIR}/keys.txt" 2>/dev/null; then
    if [ "$again" != "1" ]; then
      _e2e_harness_error "e2e_key: label '${label}' already issued in this run (pass --again to replay)"
    fi
  else
    printf '%s\n' "$label" >> "${E2E_META_DIR}/keys.txt"
  fi
  printf 'e2e-%s-%s\n' "${E2E_SCRIPT}" "${label}"
}

# ---------------------------------------------------------------------------
# 13. e2e_fixture <name> [<file>] [--copy]
# ---------------------------------------------------------------------------
e2e_fixture() {
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_fixture requires <name>"
  local name="$1" file="" copy="0"
  shift
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --copy)
        copy="1"
        shift
        ;;
      --*)
        _e2e_harness_error "e2e_fixture: unknown option '$1'"
        ;;
      *)
        if [ -z "$file" ]; then
          file="$1"
          shift
        else
          _e2e_harness_error "e2e_fixture: unexpected argument '$1'"
        fi
        ;;
    esac
  done

  # Validate fixture name grammar (segments [a-z0-9][a-z0-9._-]*, <=255 bytes, no leading /, empty, . or ..)
  case "$name" in
    /*|*//*)
      _e2e_harness_error "e2e_fixture: invalid fixture name '${name}'"
      ;;
  esac
  local stripped="${name%/}"
  if [ -z "$stripped" ] || [ "${#name}" -gt 255 ]; then
    _e2e_harness_error "e2e_fixture: invalid fixture name '${name}'"
  fi
  if [ -n "$file" ]; then
    case "$file" in
      /*|*//*|..|../*|*/..|*/../*)
        _e2e_harness_error "e2e_fixture: invalid file path '${file}'"
        ;;
    esac
  fi
  local IFS_SAVED="$IFS" seg glob_was_off=0
  case "$-" in
    *f*) glob_was_off=1 ;;
  esac
  set -f
  IFS="/"
  for seg in $stripped; do
    IFS="$IFS_SAVED"
    if [ -z "$seg" ] || [ "$seg" = "." ] || [ "$seg" = ".." ]; then
      [ "$glob_was_off" -eq 1 ] || set +f
      _e2e_harness_error "e2e_fixture: invalid segment in fixture name '${name}'"
    fi
    case "$seg" in
      [abcdefghijklmnopqrstuvwxyz0123456789]*)
        case "$seg" in
          *[!abcdefghijklmnopqrstuvwxyz0123456789._-]*)
            [ "$glob_was_off" -eq 1 ] || set +f
            _e2e_harness_error "e2e_fixture: invalid characters in fixture name '${name}'"
            ;;
        esac
        ;;
      *)
        [ "$glob_was_off" -eq 1 ] || set +f
        _e2e_harness_error "e2e_fixture: segment must start with [a-z0-9] in '${name}'"
        ;;
    esac
    IFS="/"
  done
  IFS="$IFS_SAVED"
  [ "$glob_was_off" -eq 1 ] || set +f

  local fixtures_root="${E2E_FIXTURES:-${E2E_REPO_ROOT}/fixtures}"
  local target="${fixtures_root}/${stripped}"
  if [ -n "$file" ]; then
    target="${target}/${file}"
  fi
  if [ ! -e "$target" ]; then
    _e2e_harness_error "e2e_fixture: fixture not found: ${target}"
  fi

  local sha assert_label="fixture:${name}"
  if [ -n "$file" ]; then
    assert_label="fixture:${name}/${file}"
  fi
  sha="$("${FROB_E2E_TOOL}" cmp sha256 "$target")" || _e2e_harness_error "e2e_fixture: sha256 failed on ${target}"
  _e2e_emit_assert "${assert_label}" "file" "pass" --observed "$sha" --expected "$target"

  if [ "$copy" = "1" ]; then
    local dest="${E2E_WORK_DIR}/fixtures/${stripped}"
    if [ -n "$file" ]; then
      dest="${dest}/${file}"
    fi
    if [ -d "$target" ]; then
      mkdir -p "$dest"
      cp -R "${target}/." "${dest}/"
      printf '%s\n' "$dest"
    else
      mkdir -p "$(dirname "$dest")"
      cp "$target" "$dest"
      printf '%s\n' "$dest"
    fi
  else
    printf '%s\n' "$target"
  fi
}

# ---------------------------------------------------------------------------
# 13b. e2e_stage_seed_tree <dst>
# ---------------------------------------------------------------------------
# e2e_stage_seed_tree <dst>: stage the registries at <dst> for scripts that run `seed_controls -- --ignored seed`.
# Seeding the checkout itself adds the seeded control rows to five tracked registry files. Run the seeder, `seed_join`
# and the audits with FROB_SEED_ROOT=<dst>. docs, receipts and fixtures are links to the checkout: seeding reads them.
e2e_stage_seed_tree() {
  local dst="${1:-}" f d m
  [ -n "$dst" ] || { printf 'usage: e2e_stage_seed_tree <dst>\n' >&2; return 2; }
  mkdir -p "${dst}/crates/frob-conformance" || return
  cp -R "${E2E_REPO_ROOT}/crates/frob-conformance/registry" "${dst}/crates/frob-conformance/registry" || return
  cp -R "${E2E_REPO_ROOT}/registries" "${dst}/registries" || return
  for f in Cargo.toml franken-stack.lock rust-toolchain.toml; do
    if [ -f "${E2E_REPO_ROOT}/${f}" ]; then cp "${E2E_REPO_ROOT}/${f}" "${dst}/${f}" || return; fi
  done
  for d in docs receipts fixtures; do
    if [ -d "${E2E_REPO_ROOT}/${d}" ]; then ln -s "${E2E_REPO_ROOT}/${d}" "${dst}/${d}" || return; fi
  done
  for m in "${E2E_REPO_ROOT}"/crates/*/Cargo.toml; do
    [ -f "$m" ] || continue
    f="${m#"${E2E_REPO_ROOT}/"}"
    mkdir -p "${dst}/${f%/*}" && cp "$m" "${dst}/${f}" || return
    if [ -f "${m%/*}/src/planted.rs" ]; then
      mkdir -p "${dst}/${f%/*}/src" && cp "${m%/*}/src/planted.rs" "${dst}/${f%/*}/src/planted.rs" || return
    fi
  done
  for d in crates/frob-conformance/fixtures crates/frob-conformance/tests/fixtures; do
    if [ -d "${E2E_REPO_ROOT}/${d}" ] && [ ! -e "${dst}/${d}" ]; then
      mkdir -p "${dst}/${d%/*}" && ln -s "${E2E_REPO_ROOT}/${d}" "${dst}/${d}" || return
    fi
  done
}

# ---------------------------------------------------------------------------
# 14. e2e_tier <target> <filter> [--mutations] [--expect-exit <csv>]
# ---------------------------------------------------------------------------
e2e_tier() {
  [ "$#" -ge 2 ] || _e2e_harness_error "e2e_tier requires <target> <filter> [--mutations] [--expect-exit <csv>]"
  local target="$1" filter="$2" mutations="0" expect_exit="0"
  shift 2
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --mutations)
        mutations="1"
        shift
        ;;
      --expect-exit)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_tier: --expect-exit requires a value"
        expect_exit="$2"
        shift 2
        ;;
      *)
        _e2e_harness_error "e2e_tier: unexpected argument '$1'"
        ;;
    esac
  done

  case "$target" in
    g0_laws|g1_known_answers|g2_parity|g3_metamorphic|g4_chaos|g5_determinism) ;;
    *)
      _e2e_harness_error "e2e_tier: invalid target '${target}' (must be g0_laws..g5_determinism)"
      ;;
  esac

  local cmd=(env "FROB_TEST_SEED=${E2E_SEED}" cargo test -p frob-conformance --test "${target}")
  if [ "$mutations" = "1" ]; then
    cmd=("${cmd[@]}" --features gauntlet-mutations)
  fi
  cmd=("${cmd[@]}" -- "${filter}")

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run tier] %s\n' "${cmd[*]}"
    return 0
  fi

  local receipts_dir="${FROB_GAUNTLET_RECEIPTS_DIR:-${E2E_REPO_ROOT}/target/gauntlet/receipts}"
  mkdir -p "$receipts_dir"

  local exec_cmd=(env "FROB_TEST_SEED=${E2E_SEED}" "FROB_GAUNTLET_RECEIPTS_DIR=${receipts_dir}")
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    exec_cmd=("${exec_cmd[@]}" "CARGO_TARGET_DIR=${CARGO_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_TARGET_DIR}")
  fi
  exec_cmd=("${exec_cmd[@]}" cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --test "${target}")
  if [ "$mutations" = "1" ]; then
    exec_cmd=("${exec_cmd[@]}" --features gauntlet-mutations)
  fi
  exec_cmd=("${exec_cmd[@]}" -- "${filter}")

  local run_args=(
    run
    --log "${E2E_LOG_FILE}"
    --transcript "${E2E_TRANSCRIPT_FILE}"
    --artifacts-dir "${E2E_ARTIFACTS_DIR}"
    --scratch-root "${E2E_SCRATCH_DIR}"
    --run-id "${E2E_RUN_ID}"
    --script "${E2E_SCRIPT}"
    --bead "${E2E_BEAD}"
    --step "${E2E_CURRENT_STEP}"
    --seed "${E2E_SEED}"
    --name "tier:${target}"
    --expect-exit "${expect_exit}"
    --tier-receipts-dir "${receipts_dir}"
  )
  if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
    run_args=("${run_args[@]}" --private-root "${FROB_PRIVATE_ROOT}")
  fi

  local kv_out rc=0
  if command -v frob_envelope_run >/dev/null 2>&1; then
    local env_log="${E2E_META_DIR}/envelope_tier_${target}_$$.ndjson"
    local env_args=(--class "${E2E_ENVELOPE_CLASS:-E0}")
    if [ -n "${E2E_ENVELOPE_APPROVAL:-}" ]; then
      env_args=("${env_args[@]}" --approval "${E2E_ENVELOPE_APPROVAL}")
    fi
    kv_out="$(FROB_ENVELOPE_LOG_FILE="${env_log}" frob_envelope_run "${env_args[@]}" -- "${FROB_E2E_TOOL}" "${run_args[@]}" -- "${exec_cmd[@]}")" || rc=$?
  else
    kv_out="$("${FROB_E2E_TOOL}" "${run_args[@]}" -- "${exec_cmd[@]}")" || rc=$?
  fi
  if [ "$rc" -ne 0 ]; then
    _e2e_harness_error "frob-e2e run failed for e2e_tier ${target} (exit $rc)"
  fi
  _e2e_parse_run_result "$kv_out" "$expect_exit"
}

# ---------------------------------------------------------------------------
# 15. e2e_check <name> [tags...] -- <args...>
# ---------------------------------------------------------------------------
e2e_check() {
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_check requires <name> [tags...] -- <args...>"
  local name="$1"
  shift
  local raw_tags=()
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --)
        shift
        break
        ;;
      --gate|--ka|--cx|--nc|--mr)
        [ "$#" -ge 2 ] || _e2e_harness_error "e2e_check $1 requires a value"
        raw_tags=(${raw_tags[@]+"${raw_tags[@]}"} "$1" "$2")
        shift 2
        ;;
      *)
        _e2e_harness_error "e2e_check: unexpected arg '$1' before --"
        ;;
    esac
  done
  _e2e_extract_tags ${raw_tags[@]+"${raw_tags[@]}"}

  local chk_file="${E2E_META_DIR}/check_${name}_$$.json"
  local rc=0
  "${FROB_E2E_TOOL}" check "$name" "$@" > "$chk_file" 2>&1 || rc=$?
  if [ "$rc" -ge 2 ]; then
    _e2e_harness_error "e2e_check '${name}' failed with harness error (exit ${rc}): $(cat "$chk_file")"
  fi
  local obs exp dpath dobs dexp
  obs="$("${FROB_E2E_TOOL}" get --file "$chk_file" /observed 2>/dev/null || cat "$chk_file")"
  exp="$("${FROB_E2E_TOOL}" get --file "$chk_file" /expected 2>/dev/null || echo ok)"
  if [ "$rc" -eq 0 ]; then
    _e2e_emit_assert "check:${name}" "check" "pass" --observed "$obs" --expected "$exp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  else
    dpath="$("${FROB_E2E_TOOL}" get --file "$chk_file" /first_diff/path 2>/dev/null || echo "check:${name}")"
    dobs="$("${FROB_E2E_TOOL}" get --file "$chk_file" /first_diff/observed 2>/dev/null || echo "$obs")"
    dexp="$("${FROB_E2E_TOOL}" get --file "$chk_file" /first_diff/expected 2>/dev/null || echo "$exp")"
    _e2e_emit_assert "check:${name}" "check" "fail" --observed "$obs" --expected "$exp" \
      --diff-path "$dpath" --diff-observed "$dobs" --diff-expected "$dexp" ${_E2E_TAG_ARGS[@]+"${_E2E_TAG_ARGS[@]}"}
  fi
}

# ---------------------------------------------------------------------------
# 16. e2e_registries_scratch
# ---------------------------------------------------------------------------
e2e_registries_scratch() {
  local reg_dst="${E2E_SCRATCH_DIR}/registries"
  mkdir -p "$reg_dst"
  if [ -d "${E2E_REPO_ROOT}/registries" ]; then
    cp -R "${E2E_REPO_ROOT}/registries/." "${reg_dst}/"
  fi
  FROB_REGISTRIES_ROOT="$reg_dst"
  E2E_REGISTRIES_MODE="override"
  printf 'override\n' > "${E2E_META_DIR}/registries_mode"
  export FROB_REGISTRIES_ROOT
}

# ---------------------------------------------------------------------------
# 17. e2e_session <grant|open|derive|use> ...
#     (Includes review note 7: optional --principal, --ttl-s, --capture on
#      open, and the fourth form `derive` keeping current FROB_SESSION_TOKEN.)
# ---------------------------------------------------------------------------
_e2e_session_has_open_verb() {
  if [ -z "${FROB_BIN:-}" ] || [ ! -x "${FROB_BIN}" ]; then
    return 1
  fi
  local caps=""
  caps="$("${FROB_BIN}" capabilities 2>/dev/null)" || return 1
  case "$caps" in
    *session.open*) return 0 ;;
    *) return 1 ;;
  esac
}

e2e_session() {
  [ "$#" -ge 1 ] || _e2e_harness_error "e2e_session requires subcommand: grant|open|derive|use"
  local sub="$1"
  shift
  case "$sub" in
    grant)
      [ "$#" -ge 1 ] || _e2e_harness_error "e2e_session grant requires <principal> --scopes <list>"
      local principal="$1"
      shift
      # Refuse if daemon socket already exists/is live
      if [ -S "${FROB_STATE}/frobd.sock" ] || [ -e "${FROB_STATE}/frobd.sock" ]; then
        _e2e_harness_error "e2e_session grant refused: daemon socket present at ${FROB_STATE}/frobd.sock"
      fi
      local safety="${FROB_STATE}/safety.toml"
      if [ -f "$safety" ] && grep -Fxq "[principal.${principal}]" "$safety"; then
        _e2e_harness_error "e2e_session grant refused: principal '${principal}' already granted"
      fi

      local scopes="" namespace="" trace_bytes="" max_lifetime=""
      while [ "$#" -gt 0 ]; do
        case "$1" in
          --scopes) [ "$#" -ge 2 ] || _e2e_harness_error "--scopes requires a value"; scopes="$2"; shift 2 ;;
          --namespace) [ "$#" -ge 2 ] || _e2e_harness_error "--namespace requires a value"; namespace="$2"; shift 2 ;;
          --trace-bytes) [ "$#" -ge 2 ] || _e2e_harness_error "--trace-bytes requires a value"; trace_bytes="$2"; shift 2 ;;
          --max-lifetime-s) [ "$#" -ge 2 ] || _e2e_harness_error "--max-lifetime-s requires a value"; max_lifetime="$2"; shift 2 ;;
          *) _e2e_harness_error "e2e_session grant: unknown option '$1'" ;;
        esac
      done
      [ -n "$scopes" ] || _e2e_harness_error "e2e_session grant requires --scopes"

      # Format comma-separated scopes as TOML array of basic strings (without globbing wildcards)
      local scopes_toml="" item first=1 IFS_SAVED="$IFS" glob_was_off=0
      case "$-" in
        *f*) glob_was_off=1 ;;
      esac
      set -f
      IFS=","
      for item in $scopes; do
        IFS="$IFS_SAVED"
        if [ "$first" -eq 1 ]; then
          scopes_toml="\"${item}\""
          first=0
        else
          scopes_toml="${scopes_toml}, \"${item}\""
        fi
        IFS=","
      done
      IFS="$IFS_SAVED"
      [ "$glob_was_off" -eq 1 ] || set +f

      (
        umask 077
        {
          printf '\n[principal.%s]\n' "$principal"
          printf 'scopes = [%s]\n' "$scopes_toml"
          [ -z "$namespace" ] || printf 'namespace = "%s"\n' "$namespace"
          [ -z "$trace_bytes" ] || printf 'trace_bytes = %s\n' "$trace_bytes"
          [ -z "$max_lifetime" ] || printf 'max_lifetime_s = %s\n' "$max_lifetime"
        } >> "$safety"
      )
      chmod 0600 "$safety"
      ;;

    open)
      [ "$#" -ge 1 ] || _e2e_harness_error "e2e_session open requires <label>"
      local label="$1"
      shift
      if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
        printf '[dry-run session open] %s %s\n' "$label" "$*"
        return 0
      fi
      if ! _e2e_session_has_open_verb; then
        e2e_skip "missing verb: session.open"
        return 0
      fi
      local principal="" scopes="" budget="" namespace="" ttl_s="" capture=""
      while [ "$#" -gt 0 ]; do
        case "$1" in
          --principal) [ "$#" -ge 2 ] || _e2e_harness_error "--principal requires a value"; principal="$2"; shift 2 ;;
          --scopes) [ "$#" -ge 2 ] || _e2e_harness_error "--scopes requires a value"; scopes="$2"; shift 2 ;;
          --budget) [ "$#" -ge 2 ] || _e2e_harness_error "--budget requires a value"; budget="$2"; shift 2 ;;
          --namespace) [ "$#" -ge 2 ] || _e2e_harness_error "--namespace requires a value"; namespace="$2"; shift 2 ;;
          --ttl-s) [ "$#" -ge 2 ] || _e2e_harness_error "--ttl-s requires a value"; ttl_s="$2"; shift 2 ;;
          --capture) [ "$#" -ge 2 ] || _e2e_harness_error "--capture requires a value"; capture="$2"; shift 2 ;;
          *) _e2e_harness_error "e2e_session open: unknown option '$1'" ;;
        esac
      done

      local key
      key="$(e2e_key "$label")"
      local cmd=("${FROB_BIN}" --json session open)
      [ -z "$principal" ] || cmd=("${cmd[@]}" --principal "$principal")
      [ -z "$scopes" ] || cmd=("${cmd[@]}" --scopes "$scopes")
      [ -z "$budget" ] || cmd=("${cmd[@]}" --budget "$budget")
      [ -z "$namespace" ] || cmd=("${cmd[@]}" --namespace "$namespace")
      [ -z "$ttl_s" ] || cmd=("${cmd[@]}" --ttl-s "$ttl_s")
      [ -z "$capture" ] || cmd=("${cmd[@]}" --capture "$capture")
      cmd=("${cmd[@]}" --key "$key")

      local sess_dir="${FROB_STATE}/sessions"
      mkdir -p "$sess_dir"
      chmod 0700 "$sess_dir"
      local tok_file="${sess_dir}/${label}.token"

      local run_args=(
        run
        --log "${E2E_LOG_FILE}"
        --transcript "${E2E_TRANSCRIPT_FILE}"
        --artifacts-dir "${E2E_ARTIFACTS_DIR}"
        --scratch-root "${E2E_SCRATCH_DIR}"
        --run-id "${E2E_RUN_ID}"
        --script "${E2E_SCRIPT}"
        --bead "${E2E_BEAD}"
        --step "${E2E_CURRENT_STEP}"
        --seed "${E2E_SEED}"
        --name "session_open:${label}"
        --expect-exit "0"
        --unset-env FROB_SESSION_TOKEN
        --secret "/result/token"
        --secret-out "${tok_file}"
      )
      if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
        run_args=("${run_args[@]}" --private-root "${FROB_PRIVATE_ROOT}")
      fi

      local kv_out rc=0
      kv_out="$("${FROB_E2E_TOOL}" "${run_args[@]}" -- "${cmd[@]}")" || rc=$?
      if [ "$rc" -ne 0 ]; then
        _e2e_harness_error "frob-e2e run failed for e2e_session open ${label} (exit $rc)"
      fi
      _e2e_parse_run_result "$kv_out"

      if [ "${E2E_LAST_EXIT}" = "0" ] && [ "${E2E_LAST_SECRET_WRITTEN}" = "1" ] && [ -f "$tok_file" ]; then
        chmod 0600 "$tok_file"
        FROB_SESSION_TOKEN="$(cat "$tok_file")"
        export FROB_SESSION_TOKEN
      else
        unset FROB_SESSION_TOKEN 2>/dev/null || true
        if [ "${E2E_LAST_EXIT}" = "0" ]; then
          e2e_skip "missing /result/token"
        fi
      fi
      ;;

    derive)
      [ "$#" -ge 1 ] || _e2e_harness_error "e2e_session derive requires <label>"
      local label="$1"
      shift
      if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
        printf '[dry-run session derive] %s %s\n' "$label" "$*"
        return 0
      fi
      if ! _e2e_session_has_open_verb; then
        e2e_skip "missing verb: session.open"
        return 0
      fi
      local scopes="" budget="" ttl_s=""
      while [ "$#" -gt 0 ]; do
        case "$1" in
          --scopes) [ "$#" -ge 2 ] || _e2e_harness_error "--scopes requires a value"; scopes="$2"; shift 2 ;;
          --budget) [ "$#" -ge 2 ] || _e2e_harness_error "--budget requires a value"; budget="$2"; shift 2 ;;
          --ttl-s) [ "$#" -ge 2 ] || _e2e_harness_error "--ttl-s requires a value"; ttl_s="$2"; shift 2 ;;
          *) _e2e_harness_error "e2e_session derive: unknown option '$1'" ;;
        esac
      done

      local key
      key="$(e2e_key "$label")"
      local cmd=("${FROB_BIN}" --json session open --derive)
      [ -z "$scopes" ] || cmd=("${cmd[@]}" --scopes "$scopes")
      [ -z "$budget" ] || cmd=("${cmd[@]}" --budget "$budget")
      [ -z "$ttl_s" ] || cmd=("${cmd[@]}" --ttl-s "$ttl_s")
      cmd=("${cmd[@]}" --key "$key")

      local sess_dir="${FROB_STATE}/sessions"
      mkdir -p "$sess_dir"
      chmod 0700 "$sess_dir"
      local tok_file="${sess_dir}/${label}.token"

      # Keep current FROB_SESSION_TOKEN in env; on refusal, leave it unchanged.
      local run_args=(
        run
        --log "${E2E_LOG_FILE}"
        --transcript "${E2E_TRANSCRIPT_FILE}"
        --artifacts-dir "${E2E_ARTIFACTS_DIR}"
        --scratch-root "${E2E_SCRATCH_DIR}"
        --run-id "${E2E_RUN_ID}"
        --script "${E2E_SCRIPT}"
        --bead "${E2E_BEAD}"
        --step "${E2E_CURRENT_STEP}"
        --seed "${E2E_SEED}"
        --name "session_derive:${label}"
        --expect-exit "0"
        --secret "/result/token"
        --secret-out "${tok_file}"
      )
      if [ -n "${FROB_PRIVATE_ROOT:-}" ]; then
        run_args=("${run_args[@]}" --private-root "${FROB_PRIVATE_ROOT}")
      fi

      local kv_out rc=0
      kv_out="$("${FROB_E2E_TOOL}" "${run_args[@]}" -- "${cmd[@]}")" || rc=$?
      if [ "$rc" -ne 0 ]; then
        _e2e_harness_error "frob-e2e run failed for e2e_session derive ${label} (exit $rc)"
      fi
      _e2e_parse_run_result "$kv_out"

      if [ "${E2E_LAST_EXIT}" = "0" ] && [ "${E2E_LAST_SECRET_WRITTEN}" = "1" ] && [ -f "$tok_file" ]; then
        chmod 0600 "$tok_file"
        FROB_SESSION_TOKEN="$(cat "$tok_file")"
        export FROB_SESSION_TOKEN
      elif [ "${E2E_LAST_EXIT}" = "0" ]; then
        unset FROB_SESSION_TOKEN 2>/dev/null || true
        e2e_skip "missing /result/token"
      fi
      ;;

    use)
      [ "$#" -eq 1 ] || _e2e_harness_error "e2e_session use requires <label>"
      local label="$1"
      local tok_file="${FROB_STATE}/sessions/${label}.token"
      if [ ! -f "$tok_file" ]; then
        _e2e_harness_error "e2e_session use: unknown session label '${label}'"
      fi
      FROB_SESSION_TOKEN="$(cat "$tok_file")"
      export FROB_SESSION_TOKEN
      ;;

    *)
      _e2e_harness_error "e2e_session: unknown subcommand '${sub}' (expected grant|open|derive|use)"
      ;;
  esac
}
