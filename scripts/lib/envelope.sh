#!/bin/sh
# Machine-envelope guard and workspace working-rule helpers (bead N34-15).
#
# POSIX sh compatible; sourced standalone or through scripts/e2e/lib.sh.
# Never deletes any file or directory (COMMON.md 9b).
# Signals ONLY processes started by this guard (never kills unrelated PIDs).
#
# Public functions:
#   frob_target_dir <name>
#   frob_scratch_dir <name>
#   frob_disk_preflight <path> <needed_gib>
#   frob_envelope_run [--class E0|E1|E2|E3] [--mem-gib N] [--cores N]
#                     [--wall-s N] [--approval ROW-ID] [--registry FILE]
#                     -- CMD...
#   frob_envelope_selftest [--scripts-dir DIR] [--e2e-dir DIR]

# Fail-closed E0 defaults: the ONLY limits hardcoded in the guard.
FROB_ENVELOPE_E0_MEM_GIB=16
FROB_ENVELOPE_E0_CORES=8
FROB_ENVELOPE_E0_WALL_S=3600
FROB_ENVELOPE_E0_DEVICES=1

# Resolve repository root once without mutating caller state.
_frob_resolve_repo_root() {
  if [ -n "${FROB_REPO_ROOT:-}" ] && [ -f "${FROB_REPO_ROOT}/scripts/lib/envelope.sh" ]; then
    printf '%s\n' "${FROB_REPO_ROOT}"
    return 0
  fi
  if [ -n "${E2E_REPO_ROOT:-}" ] && [ -f "${E2E_REPO_ROOT}/scripts/lib/envelope.sh" ]; then
    printf '%s\n' "${E2E_REPO_ROOT}"
    return 0
  fi
  _frr_git="$(git --no-optional-locks rev-parse --show-toplevel 2>/dev/null || true)"
  if [ -n "$_frr_git" ] && [ -f "${_frr_git}/scripts/lib/envelope.sh" ]; then
    printf '%s\n' "$_frr_git"
    return 0
  fi
  _frr_cand="$(CDPATH='' cd -- "$(dirname -- "$0")/../.." 2>/dev/null && pwd || true)"
  if [ -n "$_frr_cand" ] && [ -f "${_frr_cand}/scripts/lib/envelope.sh" ]; then
    printf '%s\n' "$_frr_cand"
    return 0
  fi
  pwd
}

_frob_validate_rel_name() {
  _fvrn_name="$1"
  _fvrn_fn="$2"
  if [ -z "$_fvrn_name" ]; then
    printf '%s: name must not be empty\n' "$_fvrn_fn" >&2
    return 2
  fi
  case "$_fvrn_name" in
    /*|*".."*|*" "*|*"	"*|*"
"*)
      printf '%s: invalid relative name: %s\n' "$_fvrn_fn" "$_fvrn_name" >&2
      return 2
      ;;
  esac
  return 0
}

frob_target_dir() {
  if [ "$#" -ne 1 ]; then
    printf 'usage: frob_target_dir <name>\n' >&2
    return 2
  fi
  _frob_validate_rel_name "$1" "frob_target_dir" || return $?
  _ftd_base="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}"
  _ftd_base="${_ftd_base%/}"
  [ -n "$_ftd_base" ] || _ftd_base="/"
  if [ "$_ftd_base" = "/" ]; then
    printf '/%s\n' "$1"
  else
    printf '%s/%s\n' "$_ftd_base" "$1"
  fi
}

frob_scratch_dir() {
  if [ "$#" -ne 1 ]; then
    printf 'usage: frob_scratch_dir <name>\n' >&2
    return 2
  fi
  _frob_validate_rel_name "$1" "frob_scratch_dir" || return $?
  _fsd_base="${BIG_SCRATCH:-${TMPDIR:-/tmp}}"
  _fsd_base="${_fsd_base%/}"
  [ -n "$_fsd_base" ] || _fsd_base="/"
  if [ "$_fsd_base" = "/" ]; then
    printf '/%s\n' "$1"
  else
    printf '%s/%s\n' "$_fsd_base" "$1"
  fi
}

_frob_is_positive_number() {
  case "$1" in
    ''|.|.*|*.|*[!0-9.]*|*.*.*|0[0-9]*)
      return 1
      ;;
  esac
  awk -v v="$1" 'BEGIN { exit !(v + 0 > 0) }'
}

_frob_is_positive_int() {
  case "$1" in
    ''|0*|*[!0-9]*)
      return 1
      ;;
  esac
  [ "$1" -gt 0 ]
}

_frob_json_escape() {
  case "$1" in
    '') return 0 ;;
    *[![:alnum:]_.:/@+=-]*) ;;
    *) printf '%s' "$1"; return 0 ;;
  esac
  # Read verbatim via ENVIRON (avoids awk -v backslash unescaping and POSIX awk gsub differences).
  FROB_JSON_IN="$1" awk '
    BEGIN {
      s = ENVIRON["FROB_JSON_IN"]
      n = length(s)
      out = ""
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (c == "\\") out = out "\\\\"
        else if (c == "\"") out = out "\\\""
        else if (c == "\n") out = out "\\n"
        else if (c == "\r") out = out "\\r"
        else if (c == "\t") out = out "\\t"
        else if (c == "\b") out = out "\\b"
        else if (c == "\f") out = out "\\f"
        else out = out c
      }
      printf "%s", out
    }
  '
}

_frob_now_utc_ms() {
  date -u +%Y-%m-%dT%H:%M:%S.000Z
}

_frob_log_emit_standalone() {
  _fles_line="$1"
  if [ -n "${FROB_ENVELOPE_LOG_FILE:-}" ]; then
    printf '%s\n' "$_fles_line" >> "${FROB_ENVELOPE_LOG_FILE}"
  else
    printf '%s\n' "$_fles_line" >&2
  fi
}

_frob_next_seq() {
  if [ -n "${FROB_ENVELOPE_LOG_FILE:-}" ] && [ -f "${FROB_ENVELOPE_LOG_FILE}" ]; then
    _frob_seq_val="$(wc -l < "${FROB_ENVELOPE_LOG_FILE}" | tr -d ' ')"
  else
    _frob_env_seq="${_frob_env_seq:-0}"
    _frob_seq_val="$_frob_env_seq"
    _frob_env_seq=$((_frob_env_seq + 1))
  fi
}

_frob_use_e2e_tool() {
  [ -z "${FROB_ENVELOPE_LOG_FILE:-}" ] &&
    [ "${_E2E_INITIALIZED:-0}" = "1" ] &&
    [ -n "${E2E_LOG_FILE:-}" ] &&
    [ -n "${FROB_E2E_TOOL:-}" ] &&
    [ -x "${FROB_E2E_TOOL}" ]
}

_frob_emit_refusal_assert() {
  _fera_name="$1"
  _fera_obs="$2"
  _fera_exp="$3"
  _fera_unit="$4"
  _fera_msg="$5"
  _fera_ts="$(_frob_now_utc_ms)"

  printf 'frob_envelope_run: refused (%s): %s\n' "$_fera_name" "$_fera_msg" >&2

  if _frob_use_e2e_tool; then
    _fera_step="${E2E_CURRENT_STEP:-envelope}"
    if [ -n "$_fera_unit" ]; then
      "${FROB_E2E_TOOL}" emit \
        --log "${E2E_LOG_FILE}" \
        --transcript "${E2E_TRANSCRIPT_FILE}" \
        --event assert \
        --run-id "${E2E_RUN_ID}" \
        --script "${E2E_SCRIPT}" \
        --bead "${E2E_BEAD}" \
        --step "${_fera_step}" \
        --seed "${E2E_SEED}" \
        --name "${_fera_name}" \
        --kind "check" \
        --status "fail" \
        --observed "${_fera_obs}" \
        --expected "${_fera_exp}" \
        --unit "${_fera_unit}" \
        --diff-path "${_fera_name}" \
        --diff-observed "${_fera_obs}" \
        --diff-expected "${_fera_exp}" \
        --cmd-seq "${E2E_LAST_CMD_SEQ:-0}" >/dev/null 2>&1 || true
    else
      "${FROB_E2E_TOOL}" emit \
        --log "${E2E_LOG_FILE}" \
        --transcript "${E2E_TRANSCRIPT_FILE}" \
        --event assert \
        --run-id "${E2E_RUN_ID}" \
        --script "${E2E_SCRIPT}" \
        --bead "${E2E_BEAD}" \
        --step "${_fera_step}" \
        --seed "${E2E_SEED}" \
        --name "${_fera_name}" \
        --kind "check" \
        --status "fail" \
        --observed "${_fera_obs}" \
        --expected "${_fera_exp}" \
        --diff-path "${_fera_name}" \
        --diff-observed "${_fera_obs}" \
        --diff-expected "${_fera_exp}" \
        --cmd-seq "${E2E_LAST_CMD_SEQ:-0}" >/dev/null 2>&1 || true
    fi
    return 0
  fi

  _frob_next_seq
  _fera_seq="$_frob_seq_val"
  _fera_rid="${E2E_RUN_ID:-env-$$}"
  _fera_scr="${E2E_SCRIPT:-envelope}"
  _fera_bead="${E2E_BEAD:-N34-15}"
  _fera_seed="${E2E_SEED:-0}"
  _fera_n="$(_frob_json_escape "$_fera_name")"
  _fera_o="$(_frob_json_escape "$_fera_obs")"
  _fera_e="$(_frob_json_escape "$_fera_exp")"
  _fera_u="$(_frob_json_escape "$_fera_unit")"
  _fera_m="$(_frob_json_escape "$_fera_msg")"
  _frob_log_emit_standalone "{\"schema\":\"frob.e2elog/1\",\"ts\":\"${_fera_ts}\",\"seq\":${_fera_seq},\"run_id\":\"${_fera_rid}\",\"script\":\"${_fera_scr}\",\"bead\":\"${_fera_bead}\",\"step\":\"envelope\",\"event\":\"assert\",\"seed\":\"${_fera_seed}\",\"name\":\"${_fera_n}\",\"kind\":\"check\",\"status\":\"fail\",\"observed\":\"${_fera_o}\",\"expected\":\"${_fera_e}\",\"unit\":\"${_fera_u}\",\"reason\":\"${_fera_m}\",\"first_diff\":{\"path\":\"${_fera_n}\",\"observed\":\"${_fera_o}\",\"expected\":\"${_fera_e}\"},\"repro\":{\"cmd_seq\":0,\"artifacts\":[]}}"
}

frob_disk_preflight() {
  if [ "$#" -ne 2 ]; then
    printf 'usage: frob_disk_preflight <path> <needed_gib>\n' >&2
    return 2
  fi
  _fdp_path="$1"
  _fdp_need="$2"
  if ! _frob_is_positive_number "$_fdp_need"; then
    printf 'frob_disk_preflight: needed_gib must be a positive number, got: %s\n' "$_fdp_need" >&2
    return 2
  fi

  _fdp_probe="$_fdp_path"
  while [ ! -e "$_fdp_probe" ]; do
    _fdp_parent="$(dirname -- "$_fdp_probe")"
    if [ "$_fdp_parent" = "$_fdp_probe" ]; then
      break
    fi
    _fdp_probe="$_fdp_parent"
  done
  if [ ! -e "$_fdp_probe" ]; then
    printf 'frob_disk_preflight: cannot resolve filesystem for path: %s\n' "$_fdp_path" >&2
    return 4
  fi

  _fdp_avail_kib="$(df -Pk "$_fdp_probe" 2>/dev/null | awk 'NR==2 { print $4 }')"
  case "$_fdp_avail_kib" in
    ''|*[!0-9]*)
      printf 'frob_disk_preflight: failed to query available space for %s\n' "$_fdp_probe" >&2
      return 4
      ;;
  esac

  _fdp_avail_gib="$(awk -v k="$_fdp_avail_kib" 'BEGIN { printf "%.3f", k / 1048576.0 }')"
  if ! awk -v k="$_fdp_avail_kib" -v need="$_fdp_need" 'BEGIN { exit !(k >= need * 1048576.0) }'; then
    _frob_emit_refusal_assert \
      "disk_preflight" \
      "${_fdp_avail_gib}" \
      ">= ${_fdp_need}" \
      "GiB" \
      "insufficient disk space on ${_fdp_probe}: available ${_fdp_avail_gib} GiB < required ${_fdp_need} GiB"
    return 4
  fi
  return 0
}

_frob_class_rank() {
  case "$1" in
    E0) printf '0' ;;
    E1) printf '1' ;;
    E2) printf '2' ;;
    E3) printf '3' ;;
    *)  printf -- '-1' ;;
  esac
}

_frob_host_cores() {
  if command -v nproc >/dev/null 2>&1; then
    nproc 2>/dev/null || printf '8'
  elif command -v sysctl >/dev/null 2>&1; then
    sysctl -n hw.ncpu 2>/dev/null || printf '8'
  else
    printf '8'
  fi
}

_frob_host_mem_gib() {
  if command -v sysctl >/dev/null 2>&1 && sysctl -n hw.memsize >/dev/null 2>&1; then
    _fhm_b="$(sysctl -n hw.memsize 2>/dev/null || printf '17179869184')"
    awk -v b="$_fhm_b" 'BEGIN { printf "%d", int(b / 1073741824) }'
  elif [ -r /proc/meminfo ]; then
    awk '/^MemTotal:/ { printf "%d", int($2 / 1048576); exit }' /proc/meminfo
  else
    printf '16'
  fi
}

_frob_hash_text() {
  if command -v b3sum >/dev/null 2>&1; then
    printf 'blake3:%s' "$(printf '%s' "$1" | b3sum --no-names)"
  elif command -v sha256sum >/dev/null 2>&1; then
    printf 'sha256:%s' "$(printf '%s' "$1" | sha256sum | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    printf 'sha256:%s' "$(printf '%s' "$1" | shasum -a 256 | awk '{print $1}')"
  else
    printf 'none'
  fi
}

# Resolve effective first executable word, unwrapping leading `env` / `command` wrappers.
_frob_unwrap_cmd0() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      env|*/env)
        shift
        while [ "$#" -gt 0 ]; do
          case "$1" in
            -i|-0|-v|--ignore-environment|--null|--debug)
              shift
              ;;
            -u|--unset|-C|--chdir|-P)
              shift
              [ "$#" -gt 0 ] && shift
              ;;
            -S|--split-string|-S*|--split-string=*)
              case "$1" in
                -S|--split-string)
                  shift
                  [ "$#" -gt 0 ] || break
                  _fuc_s="$1"
                  shift
                  ;;
                -S*)
                  _fuc_s="${1#-S}"
                  shift
                  ;;
                --split-string=*)
                  _fuc_s="${1#--split-string=}"
                  shift
                  ;;
              esac
              _fuc_w="$(FROB_SPLIT="$_fuc_s" awk '
                BEGIN {
                  n = split(ENVIRON["FROB_SPLIT"], a, /[[:space:]]+/)
                  i = 1
                  while (i <= n) {
                    w = a[i]
                    if (w == "" || w == "--") {
                      if (w == "--" && i + 1 <= n) { print a[i + 1]; exit }
                      i++; continue
                    }
                    if (w == "-u" || w == "--unset" || w == "-C" || w == "--chdir" || w == "-P") {
                      i += 2; continue
                    }
                    if (substr(w, 1, 1) == "-" || index(w, "=") > 1) {
                      i++; continue
                    }
                    print w; exit
                  }
                }
              ')"
              if [ -n "$_fuc_w" ]; then
                printf '%s' "$_fuc_w"
                return 0
              fi
              break
              ;;
            -u*|-P*)
              shift
              ;;
            --)
              shift
              break
              ;;
            *=*)
              shift
              ;;
            -*)
              shift
              ;;
            *)
              break
              ;;
          esac
        done
        ;;
      command|*/command)
        shift
        _fuc_probe=0
        while [ "$#" -gt 0 ]; do
          case "$1" in
            --) shift; break ;;
            -*v*|-*V*) _fuc_probe=1; shift ;;
            -*) shift ;;
            *) break ;;
          esac
        done
        if [ "$_fuc_probe" -eq 1 ]; then
          printf 'command'
          return 0
        fi
        ;;
      *=*)
        shift
        ;;
      *)
        printf '%s' "$1"
        return 0
        ;;
    esac
  done
  printf ''
}

# Validate a strict calendar ISO date YYYY-MM-DD (matches frob-core valid_date).
_frob_valid_iso_date() {
  awk -v s="$1" '
    BEGIN {
      if (s !~ /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$/) exit 1
      y = substr(s, 1, 4) + 0
      m = substr(s, 6, 2) + 0
      d = substr(s, 9, 2) + 0
      if (m < 1 || m > 12) exit 1
      if (m == 2) {
        leap = ((y % 4 == 0 && y % 100 != 0) || (y % 400 == 0))
        maxd = leap ? 29 : 28
      } else if (m == 4 || m == 6 || m == 9 || m == 11) {
        maxd = 30
      } else {
        maxd = 31
      }
      exit !(d >= 1 && d <= maxd)
    }
  '
}

# Line-oriented reader for registries/compute_envelope.toml (no external TOML parser).
# Prints KEY=VALUE lines for the requested [[request]] row and its class table.
_frob_read_registry_row() {
  _frr_file="$1"
  _frr_row_id="$2"
  awk -v target_id="$_frr_row_id" '
    function trim(s) {
      sub(/^[[:space:]]+/, "", s)
      sub(/[[:space:]]+$/, "", s)
      return s
    }
    function strip_comment(line,    i, ch, in_dq, in_sq, esc, out) {
      in_dq = 0; in_sq = 0; esc = 0; out = ""
      for (i = 1; i <= length(line); i++) {
        ch = substr(line, i, 1)
        if (esc) {
          out = out ch
          esc = 0
          continue
        }
        if (in_dq) {
          if (ch == "\\") esc = 1
          else if (ch == "\"") in_dq = 0
          out = out ch
        } else if (in_sq) {
          if (ch == "\x27") in_sq = 0
          out = out ch
        } else {
          if (ch == "#") break
          if (ch == "\"") in_dq = 1
          else if (ch == "\x27") in_sq = 1
          out = out ch
        }
      }
      return trim(out)
    }
    function unquote(v) {
      v = trim(v)
      if (substr(v, 1, 1) == "\"" && substr(v, length(v), 1) == "\"" && length(v) >= 2) {
        return substr(v, 2, length(v) - 2)
      }
      if (substr(v, 1, 1) == "\x27" && substr(v, length(v), 1) == "\x27" && length(v) >= 2) {
        return substr(v, 2, length(v) - 2)
      }
      return v
    }
    function finalize_row() {
      if (in_req && req_id == target_id) {
        found++
        found_class = req_class
        found_status = req_status
        found_approved_by = req_approved_by
        found_date = req_date
        found_expires = req_expires
        found_limits = req_limits
        found_packages = req_packages
        found_admits = req_admits
        found_ceiling = req_ceiling
        found_kill_rule = req_kill_rule
        found_metered_pilot = req_metered_pilot
        found_raw = req_raw
      }
    }
    BEGIN {
      section = "top"
      in_req = 0
      found = 0
      in_force = ""
      schema = ""
    }
    {
      raw_line = $0
      line = strip_comment($0)
      if (line == "") {
        next
      }
      if (line == "[[request]]") {
        finalize_row()
        section = "request"
        in_req = 1
        req_id = ""; req_class = ""; req_status = ""
        req_approved_by = ""; req_date = ""; req_expires = ""
        req_limits = ""; req_packages = ""; req_admits = ""
        req_ceiling = ""; req_kill_rule = ""; req_metered_pilot = ""
        req_raw = raw_line "\n"
        next
      }
      if (line ~ /^\[class\.[A-Za-z0-9_]+\]$/) {
        finalize_row()
        in_req = 0
        section = substr(line, 8, length(line) - 8)
        next
      }
      if (line ~ /^\[/) {
        finalize_row()
        in_req = 0
        section = "other"
        next
      }
      if (in_req) {
        req_raw = req_raw raw_line "\n"
      }
      eq = index(line, "=")
      if (eq == 0) next
      key = trim(substr(line, 1, eq - 1))
      val = trim(substr(line, eq + 1))
      if (section == "top") {
        if (key == "in_force") in_force = unquote(val)
        else if (key == "schema") schema = unquote(val)
      } else if (in_req) {
        if (key == "id") req_id = unquote(val)
        else if (key == "class") req_class = unquote(val)
        else if (key == "status") req_status = unquote(val)
        else if (key == "approved_by") req_approved_by = unquote(val)
        else if (key == "date") req_date = unquote(val)
        else if (key == "expires") req_expires = unquote(val)
        else if (key == "limits") req_limits = val
        else if (key == "packages") req_packages = val
        else if (key == "admits") req_admits = val
        else if (key == "ceiling") req_ceiling = unquote(val)
        else if (key == "kill_rule") req_kill_rule = unquote(val)
        else if (key == "metered_pilot") req_metered_pilot = unquote(val)
      } else if (section != "other") {
        if (key == "state") class_state[section] = unquote(val)
        else if (key == "limits") class_limits[section] = val
      }
    }
    END {
      finalize_row()
      printf "SCHEMA=%s\n", schema
      printf "IN_FORCE=%s\n", in_force
      printf "FOUND=%d\n", found
      if (found) {
        printf "ROW_CLASS=%s\n", found_class
        printf "ROW_STATUS=%s\n", found_status
        printf "ROW_APPROVED_BY=%s\n", found_approved_by
        printf "ROW_DATE=%s\n", found_date
        printf "ROW_EXPIRES=%s\n", found_expires
        printf "ROW_LIMITS=%s\n", found_limits
        printf "ROW_PACKAGES=%s\n", found_packages
        printf "ROW_ADMITS=%s\n", found_admits
        printf "ROW_CEILING=%s\n", found_ceiling
        printf "ROW_KILL_RULE=%s\n", found_kill_rule
        printf "ROW_METERED_PILOT=%s\n", found_metered_pilot
        printf "CLASS_STATE=%s\n", class_state[found_class]
        printf "CLASS_LIMITS=%s\n", class_limits[found_class]
        printf "ROW_RAW_BEGIN\n%sROW_RAW_END\n", found_raw
      }
    }
  ' "$_frr_file"
}

# Extract a key's value from a TOML inline table string `{ k = v, ... }`.
_frob_inline_table_get() {
  _fitg_tbl="$1"
  _fitg_key="$2"
  printf '%s\n' "$_fitg_tbl" | awk -v k="$_fitg_key" '
    function trim(s) {
      sub(/^[[:space:]]+/, "", s)
      sub(/[[:space:]]+$/, "", s)
      return s
    }
    {
      s = trim($0)
      sub(/^\{/, "", s)
      sub(/\}$/, "", s)
      n = split(s, parts, ",")
      for (i = 1; i <= n; i++) {
        p = trim(parts[i])
        eq = index(p, "=")
        if (eq == 0) continue
        pk = trim(substr(p, 1, eq - 1))
        pv = trim(substr(p, eq + 1))
        if (pk == k) {
          if (substr(pv, 1, 1) == "\"" && substr(pv, length(pv), 1) == "\"" && length(pv) >= 2) {
            pv = substr(pv, 2, length(pv) - 2)
          }
          print pv
          exit 0
        }
      }
    }
  '
}

frob_envelope_run() {
  _fer_class="E0"
  _fer_req_mem=""
  _fer_req_cores=""
  _fer_req_wall=""
  _fer_approval=""
  _fer_registry=""

  while [ "$#" -gt 0 ]; do
    case "$1" in
      --class)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_run: --class requires a value\n' >&2; return 2; }
        _fer_class="$2"
        shift 2
        ;;
      --mem-gib)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_run: --mem-gib requires a value\n' >&2; return 2; }
        _fer_req_mem="$2"
        shift 2
        ;;
      --cores)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_run: --cores requires a value\n' >&2; return 2; }
        _fer_req_cores="$2"
        shift 2
        ;;
      --wall-s)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_run: --wall-s requires a value\n' >&2; return 2; }
        _fer_req_wall="$2"
        shift 2
        ;;
      --approval)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_run: --approval requires a value\n' >&2; return 2; }
        _fer_approval="$2"
        shift 2
        ;;
      --registry)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_run: --registry requires a value\n' >&2; return 2; }
        _fer_registry="$2"
        shift 2
        ;;
      --)
        shift
        break
        ;;
      *)
        printf 'frob_envelope_run: unknown option before --: %s\n' "$1" >&2
        return 2
        ;;
    esac
  done

  if [ "$#" -lt 1 ]; then
    printf 'frob_envelope_run: missing command after --\n' >&2
    return 2
  fi

  _fer_req_rank="$(_frob_class_rank "$_fer_class")"
  if [ "$_fer_req_rank" -lt 0 ]; then
    printf 'frob_envelope_run: invalid class: %s (expected E0|E1|E2|E3)\n' "$_fer_class" >&2
    return 2
  fi

  if [ -n "$_fer_req_mem" ] && ! _frob_is_positive_number "$_fer_req_mem"; then
    printf 'frob_envelope_run: --mem-gib must be a positive number, got: %s\n' "$_fer_req_mem" >&2
    return 2
  fi
  if [ -n "$_fer_req_cores" ] && ! _frob_is_positive_int "$_fer_req_cores"; then
    printf 'frob_envelope_run: --cores must be a positive integer, got: %s\n' "$_fer_req_cores" >&2
    return 2
  fi
  if [ -n "$_fer_req_wall" ] && ! _frob_is_positive_number "$_fer_req_wall"; then
    printf 'frob_envelope_run: --wall-s must be a positive number, got: %s\n' "$_fer_req_wall" >&2
    return 2
  fi

  # Rule 1: refuse any absolute-path /cargo before starting anything.
  _fer_cmd0="$(_frob_unwrap_cmd0 "$@")"
  case "$_fer_cmd0" in
    /*/cargo|/cargo)
      _frob_emit_refusal_assert \
        "envelope:absolute_cargo" \
        "$_fer_cmd0" \
        "cargo (via PATH offload shim)" \
        "" \
        "cargo must not be invoked by absolute path: $_fer_cmd0"
      return 4
      ;;
  esac

  _fer_repo_root="$(_frob_resolve_repo_root)"
  if [ -z "$_fer_registry" ]; then
    _fer_registry="${FROB_ENVELOPE_REGISTRY:-${_fer_repo_root}/registries/compute_envelope.toml}"
  fi

  # Resolve effective limits.
  _fer_eff_mem="$FROB_ENVELOPE_E0_MEM_GIB"
  _fer_eff_cores="$FROB_ENVELOPE_E0_CORES"
  _fer_eff_wall="$FROB_ENVELOPE_E0_WALL_S"
  _fer_eff_devices="$FROB_ENVELOPE_E0_DEVICES"
  _fer_approval_hash=""
  _fer_row_class="E0"

  # Determine whether approval is required (class > E0 or explicit override > E0).
  _fer_needs_approval=0
  if [ "$_fer_req_rank" -gt 0 ]; then
    _fer_needs_approval=1
  else
    if [ -n "$_fer_req_mem" ] && awk -v a="$_fer_req_mem" -v b="$FROB_ENVELOPE_E0_MEM_GIB" 'BEGIN { exit !(a + 0 > b + 0) }'; then
      _fer_needs_approval=1
    fi
    if [ -n "$_fer_req_cores" ] && [ "$_fer_req_cores" -gt "$FROB_ENVELOPE_E0_CORES" ]; then
      _fer_needs_approval=1
    fi
    if [ -n "$_fer_req_wall" ] && awk -v a="$_fer_req_wall" -v b="$FROB_ENVELOPE_E0_WALL_S" 'BEGIN { exit !(a + 0 > b + 0) }'; then
      _fer_needs_approval=1
    fi
  fi

  # Even an E0 launch cannot cite an unverified or meter-only request.
  if [ "$_fer_needs_approval" -eq 1 ] || [ -n "$_fer_approval" ]; then
    if [ -z "$_fer_approval" ]; then
      _frob_emit_refusal_assert \
        "envelope:approval_required" \
        "${_fer_class} (no --approval)" \
        "approved [[request]] row in compute_envelope.toml" \
        "" \
        "class ${_fer_class} (or limits above E0) requires --approval ROW-ID"
      return 4
    fi
    if [ ! -r "$_fer_registry" ]; then
      _frob_emit_refusal_assert \
        "envelope:registry_missing" \
        "${_fer_registry}" \
        "readable compute_envelope.toml" \
        "" \
        "registry absent or unreadable (${_fer_registry}); failing closed to E0"
      return 4
    fi

    _fer_parsed="$(_frob_read_registry_row "$_fer_registry" "$_fer_approval")"
    _fer_in_force=""
    _fer_found="0"
    _fer_row_class=""
    _fer_row_status=""
    _fer_row_approved_by=""
    _fer_row_date=""
    _fer_row_expires=""
    _fer_row_limits=""
    _fer_row_ceiling=""
    _fer_row_kill_rule=""
    _fer_row_metered_pilot=""
    _fer_class_state=""
    _fer_class_limits=""
    _fer_row_raw=""
    _fer_in_raw=0

    while IFS= read -r _fer_pl; do
      if [ "$_fer_in_raw" -eq 1 ]; then
        if [ "$_fer_pl" = "ROW_RAW_END" ]; then
          _fer_in_raw=0
        else
          _fer_row_raw="${_fer_row_raw}${_fer_pl}
"
        fi
        continue
      fi
      case "$_fer_pl" in
        ROW_RAW_BEGIN) _fer_in_raw=1 ;;
        IN_FORCE=*) _fer_in_force="${_fer_pl#IN_FORCE=}" ;;
        FOUND=*) _fer_found="${_fer_pl#FOUND=}" ;;
        ROW_CLASS=*) _fer_row_class="${_fer_pl#ROW_CLASS=}" ;;
        ROW_STATUS=*) _fer_row_status="${_fer_pl#ROW_STATUS=}" ;;
        ROW_APPROVED_BY=*) _fer_row_approved_by="${_fer_pl#ROW_APPROVED_BY=}" ;;
        ROW_DATE=*) _fer_row_date="${_fer_pl#ROW_DATE=}" ;;
        ROW_EXPIRES=*) _fer_row_expires="${_fer_pl#ROW_EXPIRES=}" ;;
        ROW_LIMITS=*) _fer_row_limits="${_fer_pl#ROW_LIMITS=}" ;;
        ROW_CEILING=*) _fer_row_ceiling="${_fer_pl#ROW_CEILING=}" ;;
        ROW_KILL_RULE=*) _fer_row_kill_rule="${_fer_pl#ROW_KILL_RULE=}" ;;
        ROW_METERED_PILOT=*) _fer_row_metered_pilot="${_fer_pl#ROW_METERED_PILOT=}" ;;
        CLASS_STATE=*) _fer_class_state="${_fer_pl#CLASS_STATE=}" ;;
        CLASS_LIMITS=*) _fer_class_limits="${_fer_pl#CLASS_LIMITS=}" ;;
      esac
    done <<EOF
$_fer_parsed
EOF

    if [ -n "$_fer_in_force" ] && [ "$_fer_in_force" != "E0" ]; then
      _frob_emit_refusal_assert \
        "envelope:invalid_in_force" \
        "$_fer_in_force" \
        "E0" \
        "" \
        "registry in_force must be E0, got: $_fer_in_force"
      return 4
    fi

    if [ "${_fer_found:-0}" = "0" ]; then
      _frob_emit_refusal_assert \
        "envelope:approval_not_found" \
        "$_fer_approval" \
        "existing [[request]] id" \
        "" \
        "approval row '${_fer_approval}' not found in ${_fer_registry}"
      return 4
    fi
    if [ "$_fer_found" != "1" ]; then
      _frob_emit_refusal_assert \
        "envelope:approval_duplicate" \
        "id=${_fer_approval},count=${_fer_found}" \
        "unique [[request]] id" \
        "" \
        "approval row '${_fer_approval}' appears ${_fer_found} times in ${_fer_registry}"
      return 4
    fi

    _fer_approval_hash="$(_frob_hash_text "$_fer_row_raw")"

    # The shell guard has no per-pilot ledger. Even if a later decision
    # ratifies the whole class, this row still needs the metered launcher.
    if [ -n "$_fer_row_metered_pilot" ]; then
      _frob_emit_refusal_assert \
        "envelope:metered_pilot" \
        "$_fer_row_metered_pilot" \
        "frob-launch --request $_fer_approval" \
        "" \
        "approval row '$_fer_approval' requires the cumulative pilot meter"
      return 4
    fi

    case "$_fer_row_status" in
      approved|amended) ;;
      *)
        _frob_emit_refusal_assert \
          "envelope:approval_status" \
          "${_fer_row_status:-empty}" \
          "approved|amended" \
          "" \
          "approval row '${_fer_approval}' has status '${_fer_row_status:-empty}' (must be approved or amended)"
        return 4
        ;;
    esac

    if [ -z "$_fer_row_approved_by" ] || [ -z "$_fer_row_date" ]; then
      _frob_emit_refusal_assert \
        "envelope:approval_metadata" \
        "approved_by=${_fer_row_approved_by:-empty},date=${_fer_row_date:-empty}" \
        "non-empty approved_by and date" \
        "" \
        "approval row '${_fer_approval}' missing approved_by or date"
      return 4
    fi

    _fer_today="${FROB_ENVELOPE_TODAY:-$(date -u +%Y-%m-%d)}"
    if ! _frob_valid_iso_date "$_fer_today"; then
      _frob_emit_refusal_assert \
        "envelope:invalid_today" \
        "${_fer_today:-empty}" \
        "YYYY-MM-DD" \
        "" \
        "FROB_ENVELOPE_TODAY '${_fer_today:-empty}' is not a valid ISO YYYY-MM-DD date"
      return 4
    fi

    if ! _frob_valid_iso_date "$_fer_row_date"; then
      _frob_emit_refusal_assert \
        "envelope:approval_date_invalid" \
        "${_fer_row_date:-empty}" \
        "YYYY-MM-DD" \
        "" \
        "approval row '${_fer_approval}' has invalid date '${_fer_row_date:-empty}'"
      return 4
    fi
    if awk -v d="$_fer_row_date" -v t="$_fer_today" 'BEGIN { exit !(d > t) }'; then
      _frob_emit_refusal_assert \
        "envelope:approval_date_future" \
        "$_fer_row_date" \
        "<= ${_fer_today}" \
        "" \
        "approval row '${_fer_approval}' date ${_fer_row_date} is after today ${_fer_today}"
      return 4
    fi

    # Fail closed on expired or malformed expires values (empty means no expiry, matching frob-core).
    if [ -n "$_fer_row_expires" ]; then
      if [ "$_fer_row_expires" = "expired" ]; then
        _frob_emit_refusal_assert \
          "envelope:approval_expired" \
          "$_fer_row_expires" \
          ">= ${_fer_today}" \
          "" \
          "approval row '${_fer_approval}' has expired (${_fer_row_expires})"
        return 4
      elif ! _frob_valid_iso_date "$_fer_row_expires"; then
        _frob_emit_refusal_assert \
          "envelope:approval_expires_invalid" \
          "$_fer_row_expires" \
          "empty or YYYY-MM-DD >= ${_fer_today}" \
          "" \
          "approval row '${_fer_approval}' has malformed expires '${_fer_row_expires}'"
        return 4
      elif awk -v e="$_fer_row_expires" -v t="$_fer_today" 'BEGIN { exit !(e < t) }'; then
        _frob_emit_refusal_assert \
          "envelope:approval_expired" \
          "$_fer_row_expires" \
          ">= ${_fer_today}" \
          "" \
          "approval row '${_fer_approval}' expired on ${_fer_row_expires} (today ${_fer_today})"
        return 4
      fi
    fi

    _fer_row_rank="$(_frob_class_rank "$_fer_row_class")"
    if [ "$_fer_row_rank" -lt 0 ] || [ "$_fer_row_rank" -lt "$_fer_req_rank" ]; then
      _frob_emit_refusal_assert \
        "envelope:approval_class_mismatch" \
        "${_fer_row_class:-empty}" \
        ">= ${_fer_class}" \
        "" \
        "approval row '${_fer_approval}' class '${_fer_row_class:-empty}' is below requested class '${_fer_class}'"
      return 4
    fi

    case "$_fer_class_state" in
      approved|amended) ;;
      *)
        _frob_emit_refusal_assert \
          "envelope:class_not_approved" \
          "${_fer_row_class}:${_fer_class_state:-missing}" \
          "approved|amended" \
          "" \
          "class ${_fer_row_class} state is '${_fer_class_state:-missing}' (must be approved or amended)"
        return 4
        ;;
    esac

    if [ "$_fer_row_class" = "E3" ] && { [ -z "$_fer_row_ceiling" ] || [ -z "$_fer_row_kill_rule" ]; }; then
      _frob_emit_refusal_assert \
        "envelope:e3_ceiling_or_kill_rule_missing" \
        "ceiling=${_fer_row_ceiling:-empty},kill_rule=${_fer_row_kill_rule:-empty}" \
        "non-empty ceiling and kill_rule" \
        "" \
        "E3 approval row '${_fer_approval}' requires both ceiling and kill_rule"
      return 4
    fi

    # Extract per-run limits from the row's limits table, falling back to class limits.
    _fer_l_mem="$(_frob_inline_table_get "$_fer_row_limits" "mem_gib")"
    [ -n "$_fer_l_mem" ] || _fer_l_mem="$(_frob_inline_table_get "$_fer_row_limits" "mem")"
    [ -n "$_fer_l_mem" ] || _fer_l_mem="$(_frob_inline_table_get "$_fer_class_limits" "mem_gib")"
    [ -n "$_fer_l_mem" ] || _fer_l_mem="$(_frob_inline_table_get "$_fer_class_limits" "mem")"

    _fer_l_cores="$(_frob_inline_table_get "$_fer_row_limits" "cores")"
    [ -n "$_fer_l_cores" ] || _fer_l_cores="$(_frob_inline_table_get "$_fer_class_limits" "cores")"

    _fer_l_wall="$(_frob_inline_table_get "$_fer_row_limits" "wall_s_per_run")"
    [ -n "$_fer_l_wall" ] || _fer_l_wall="$(_frob_inline_table_get "$_fer_row_limits" "wall_s")"
    [ -n "$_fer_l_wall" ] || _fer_l_wall="$(_frob_inline_table_get "$_fer_class_limits" "wall_s_per_run")"
    [ -n "$_fer_l_wall" ] || _fer_l_wall="$(_frob_inline_table_get "$_fer_class_limits" "wall_s")"

    _fer_l_dev="$(_frob_inline_table_get "$_fer_row_limits" "devices")"
    [ -n "$_fer_l_dev" ] || _fer_l_dev="$(_frob_inline_table_get "$_fer_class_limits" "devices")"

    if [ "$_fer_l_mem" = "device budget" ] || [ "$_fer_l_mem" = "all" ]; then
      _fer_eff_mem="$(_frob_host_mem_gib)"
    elif [ -n "$_fer_l_mem" ] && _frob_is_positive_number "$_fer_l_mem"; then
      _fer_eff_mem="$_fer_l_mem"
    fi

    if [ "$_fer_l_cores" = "all" ]; then
      _fer_eff_cores="$(_frob_host_cores)"
    elif [ -n "$_fer_l_cores" ] && _frob_is_positive_int "$_fer_l_cores"; then
      _fer_eff_cores="$_fer_l_cores"
    fi

    if [ -n "$_fer_l_wall" ] && _frob_is_positive_number "$_fer_l_wall"; then
      _fer_eff_wall="$_fer_l_wall"
    fi

    if [ -n "$_fer_l_dev" ] && _frob_is_positive_int "$_fer_l_dev"; then
      _fer_eff_devices="$_fer_l_dev"
    fi
    if [ "$_fer_req_rank" -eq 0 ]; then
      # Under class E0, unrequested dimensions stay clamped to E0 (an optional citation
      # or single-dimension override never silently raises the other dimensions or devices).
      if [ "$_fer_needs_approval" -eq 0 ] || [ -z "$_fer_req_mem" ]; then
        _fer_eff_mem="$(awk -v a="$_fer_eff_mem" -v b="$FROB_ENVELOPE_E0_MEM_GIB" 'BEGIN {print (a + 0 < b + 0 ? a : b)}')"
      fi
      if [ "$_fer_needs_approval" -eq 0 ] || [ -z "$_fer_req_wall" ]; then
        _fer_eff_wall="$(awk -v a="$_fer_eff_wall" -v b="$FROB_ENVELOPE_E0_WALL_S" 'BEGIN {print (a + 0 < b + 0 ? a : b)}')"
      fi
      if [ "$_fer_needs_approval" -eq 0 ] || [ -z "$_fer_req_cores" ]; then
        [ "$_fer_eff_cores" -le "$FROB_ENVELOPE_E0_CORES" ] || _fer_eff_cores="$FROB_ENVELOPE_E0_CORES"
      fi
      _fer_eff_devices=1
      if [ "$_fer_needs_approval" -eq 1 ]; then
        _fer_class="$_fer_row_class"
      fi
    fi
  fi

  # Apply caller's explicit tighter bounds, or refuse if caller exceeds resolved row limits.
  if [ -n "$_fer_req_mem" ]; then
    if awk -v a="$_fer_req_mem" -v b="$_fer_eff_mem" 'BEGIN { exit !(a + 0 > b + 0) }'; then
      _frob_emit_refusal_assert \
        "envelope:mem_exceeds_approval" \
        "$_fer_req_mem" \
        "<= ${_fer_eff_mem}" \
        "GiB" \
        "requested --mem-gib ${_fer_req_mem} exceeds resolved limit ${_fer_eff_mem} GiB"
      return 4
    fi
    _fer_eff_mem="$_fer_req_mem"
  fi
  if [ -n "$_fer_req_cores" ]; then
    if [ "$_fer_req_cores" -gt "$_fer_eff_cores" ]; then
      _frob_emit_refusal_assert \
        "envelope:cores_exceeds_approval" \
        "$_fer_req_cores" \
        "<= ${_fer_eff_cores}" \
        "cores" \
        "requested --cores ${_fer_req_cores} exceeds resolved limit ${_fer_eff_cores} cores"
      return 4
    fi
    _fer_eff_cores="$_fer_req_cores"
  fi
  if [ -n "$_fer_req_wall" ]; then
    if awk -v a="$_fer_req_wall" -v b="$_fer_eff_wall" 'BEGIN { exit !(a + 0 > b + 0) }'; then
      _frob_emit_refusal_assert \
        "envelope:wall_exceeds_approval" \
        "$_fer_req_wall" \
        "<= ${_fer_eff_wall}" \
        "s" \
        "requested --wall-s ${_fer_req_wall} exceeds resolved limit ${_fer_eff_wall} s"
      return 4
    fi
    _fer_eff_wall="$_fer_req_wall"
  fi

  # Emit structured start event.
  _fer_cmdline="$*"
  _fer_ts_start="$(_frob_now_utc_ms)"
  _fer_e2e_mode=0
  if _frob_use_e2e_tool; then
    _fer_e2e_mode=1
    _fer_step="${E2E_CURRENT_STEP:-envelope}"
    _fer_title="envelope class=${_fer_class} mem_gib=${_fer_eff_mem} cores=${_fer_eff_cores} wall_s=${_fer_eff_wall}"
    if [ -n "$_fer_approval" ]; then
      _fer_title="${_fer_title} approval=${_fer_approval} hash=${_fer_approval_hash}"
    fi
    "${FROB_E2E_TOOL}" emit \
      --log "${E2E_LOG_FILE}" \
      --transcript "${E2E_TRANSCRIPT_FILE}" \
      --event start \
      --run-id "${E2E_RUN_ID}" \
      --script "${E2E_SCRIPT}" \
      --bead "${E2E_BEAD}" \
      --step "${_fer_step}" \
      --seed "${E2E_SEED}" \
      --title "${_fer_title}" >/dev/null 2>&1 || true
    if [ -n "$_fer_approval" ]; then
      "${FROB_E2E_TOOL}" emit \
        --log "${E2E_LOG_FILE}" \
        --transcript "${E2E_TRANSCRIPT_FILE}" \
        --event assert \
        --run-id "${E2E_RUN_ID}" \
        --script "${E2E_SCRIPT}" \
        --bead "${E2E_BEAD}" \
        --step "${_fer_step}" \
        --seed "${E2E_SEED}" \
        --name "envelope:approval:${_fer_approval}" \
        --kind "check" \
        --status "pass" \
        --observed "${_fer_approval_hash}" \
        --expected "approved:${_fer_class}" >/dev/null 2>&1 || true
    fi
  else
    _frob_next_seq
    _fer_seq_start="$_frob_seq_val"
    _fer_rid="${E2E_RUN_ID:-env-$$}"
    _fer_scr="${E2E_SCRIPT:-envelope}"
    _fer_bead="${E2E_BEAD:-N34-15}"
    _fer_seed="${E2E_SEED:-0}"
    _fer_cmd_esc="$(_frob_json_escape "$_fer_cmdline")"
    _fer_app_esc="$(_frob_json_escape "$_fer_approval")"
    _fer_hash_esc="$(_frob_json_escape "$_fer_approval_hash")"
    _frob_log_emit_standalone "{\"schema\":\"frob.e2elog/1\",\"ts\":\"${_fer_ts_start}\",\"seq\":${_fer_seq_start},\"run_id\":\"${_fer_rid}\",\"script\":\"${_fer_scr}\",\"bead\":\"${_fer_bead}\",\"step\":\"envelope\",\"event\":\"start\",\"seed\":\"${_fer_seed}\",\"title\":\"envelope ${_fer_class}\",\"class\":\"${_fer_class}\",\"limits\":{\"mem_gib\":${_fer_eff_mem},\"cores\":${_fer_eff_cores},\"wall_s\":${_fer_eff_wall},\"devices\":${_fer_eff_devices}},\"approval_id\":\"${_fer_app_esc}\",\"approval_hash\":\"${_fer_hash_esc}\",\"cmdline\":\"${_fer_cmd_esc}\"}"
  fi

  # Prepare a unique scratch result file (mktemp avoids subshell/same-second collisions; never deleted).
  _fer_meta_root="${E2E_META_DIR:-$(frob_scratch_dir "frob-envelope-meta")}"
  mkdir -p "$_fer_meta_root"
  _FROB_ENV_RUN_SEQ=$(( ${_FROB_ENV_RUN_SEQ:-0} + 1 ))
  _fer_now_s="$(date -u +%s)"
  _fer_res_file="$(mktemp "${_fer_meta_root}/run.$$.${_fer_now_s}.${_FROB_ENV_RUN_SEQ}.XXXXXX")"

  # Run guarded command inside a new process group under python3 supervisor.
  # Start supervisor directly in background so the calling shell's INT/TERM/HUP
  # trap fires immediately and forwards SIGTERM ONLY to the supervisor we started,
  # while leaving caller's EXIT trap untouched.
  _fer_rc=0
  if command -v python3 >/dev/null 2>&1 && [ -r "$_fer_repo_root/scripts/lib/envelope_guard.py" ]; then
    env \
      "CARGO_BUILD_JOBS=$_fer_eff_cores" \
      "RUST_TEST_THREADS=$_fer_eff_cores" \
      "RAYON_NUM_THREADS=$_fer_eff_cores" \
      "OMP_NUM_THREADS=$_fer_eff_cores" \
      "OPENBLAS_NUM_THREADS=$_fer_eff_cores" \
      "MKL_NUM_THREADS=$_fer_eff_cores" \
      "VECLIB_MAXIMUM_THREADS=$_fer_eff_cores" \
      "NUMEXPR_NUM_THREADS=$_fer_eff_cores" \
      "FROB_ENVELOPE_CLASS=$_fer_class" \
      "FROB_ENVELOPE_CORES=$_fer_eff_cores" \
      "FROB_ENVELOPE_MEM_GIB=$_fer_eff_mem" \
      "FROB_ENVELOPE_WALL_S=$_fer_eff_wall" \
      "FROB_ENVELOPE_DEVICES=$_fer_eff_devices" \
      "FROB_ENVELOPE_APPROVAL=$_fer_approval" \
      "FROB_ENVELOPE_APPROVAL_HASH=$_fer_approval_hash" \
      python3 -I -B "$_fer_repo_root/scripts/lib/envelope_guard.py" "$_fer_eff_wall" "$_fer_eff_mem" "$_fer_res_file" "$$" "$@" < /dev/null &
    _frob_sup_pid=$!
    _frob_sig_caught=0
    _frob_on_parent_sig() {
      _frob_sig_caught="$1"
      kill -TERM "$_frob_sup_pid" 2>/dev/null || true
      wait "$_frob_sup_pid" 2>/dev/null || true
      trap - INT TERM HUP
      exit $((128 + _frob_sig_caught))
    }
    trap '_frob_on_parent_sig 2' INT
    trap '_frob_on_parent_sig 15' TERM
    trap '_frob_on_parent_sig 1' HUP
    wait "$_frob_sup_pid" || _fer_rc=$?
    # A completed envelope must hand signals back to the active E2E script,
    # including when its envelope events went to a separate log.
    if [ "${_E2E_INITIALIZED:-0}" = 1 ] && [ "${_E2E_FINISHED:-0}" = 0 ]; then
      trap 'exit 2' INT TERM HUP
    else
      trap - INT TERM HUP
    fi
  else
    _frob_emit_refusal_assert \
      "envelope:supervisor_missing" \
      "missing python3 or envelope_guard.py" \
      "python3 + scripts/lib/envelope_guard.py" \
      "" \
      "refusing to run unguarded command without python3 envelope supervisor"
    return 4
  fi

  _fer_exit="$_fer_rc"
  _fer_wall_s="0.000"
  _fer_wall_ms="0"
  _fer_peak_mib="0.000"
  _fer_breach_kind=""
  _fer_breach_obs=""
  _fer_breach_thr=""
  _fer_breach_unit=""
  if [ -r "$_fer_res_file" ]; then
    while IFS= read -r _fer_rl; do
      case "$_fer_rl" in
        EXIT=*)
          _fer_parsed_exit="${_fer_rl#EXIT=}"
          case "$_fer_parsed_exit" in
            ''|*[!0-9]*) ;;
            *) _fer_exit="$_fer_parsed_exit" ;;
          esac
          ;;
        WALL_S=*) _fer_wall_s="${_fer_rl#WALL_S=}" ;;
        WALL_MS=*) _fer_wall_ms="${_fer_rl#WALL_MS=}" ;;
        PEAK_RSS_MIB=*) _fer_peak_mib="${_fer_rl#PEAK_RSS_MIB=}" ;;
        BREACH_KIND=*) _fer_breach_kind="${_fer_rl#BREACH_KIND=}" ;;
        BREACH_OBS=*) _fer_breach_obs="${_fer_rl#BREACH_OBS=}" ;;
        BREACH_THR=*) _fer_breach_thr="${_fer_rl#BREACH_THR=}" ;;
        BREACH_UNIT=*) _fer_breach_unit="${_fer_rl#BREACH_UNIT=}" ;;
      esac
    done < "$_fer_res_file"
  fi

  _fer_ts_end="$(_frob_now_utc_ms)"
  _fer_mem_mib_thr="$(awk -v g="$_fer_eff_mem" 'BEGIN { printf "%.3f", g * 1024.0 }')"

  if [ "$_fer_e2e_mode" -eq 1 ]; then
    _fer_step="${E2E_CURRENT_STEP:-envelope}"
    "${FROB_E2E_TOOL}" emit \
      --log "${E2E_LOG_FILE}" \
      --transcript "${E2E_TRANSCRIPT_FILE}" \
      --event metric \
      --run-id "${E2E_RUN_ID}" \
      --script "${E2E_SCRIPT}" \
      --bead "${E2E_BEAD}" \
      --step "${_fer_step}" \
      --seed "${E2E_SEED}" \
      --name "envelope_peak_rss_mib" \
      --value "${_fer_peak_mib}" \
      --unit "MiB" \
      --op "<=" \
      --threshold "${_fer_mem_mib_thr}" \
      --observe >/dev/null 2>&1 || true
    "${FROB_E2E_TOOL}" emit \
      --log "${E2E_LOG_FILE}" \
      --transcript "${E2E_TRANSCRIPT_FILE}" \
      --event metric \
      --run-id "${E2E_RUN_ID}" \
      --script "${E2E_SCRIPT}" \
      --bead "${E2E_BEAD}" \
      --step "${_fer_step}" \
      --seed "${E2E_SEED}" \
      --name "envelope_wall_s" \
      --value "${_fer_wall_s}" \
      --unit "s" \
      --op "<=" \
      --threshold "${_fer_eff_wall}" \
      --observe >/dev/null 2>&1 || true
    "${FROB_E2E_TOOL}" emit \
      --log "${E2E_LOG_FILE}" \
      --transcript "${E2E_TRANSCRIPT_FILE}" \
      --event metric \
      --run-id "${E2E_RUN_ID}" \
      --script "${E2E_SCRIPT}" \
      --bead "${E2E_BEAD}" \
      --step "${_fer_step}" \
      --seed "${E2E_SEED}" \
      --name "envelope_exit_code" \
      --value "${_fer_exit}" \
      --unit "code" \
      --observe >/dev/null 2>&1 || true

    if [ -n "$_fer_breach_kind" ]; then
      printf 'frob_envelope_run: limit breach (%s): observed=%s %s threshold=<= %s %s\n' \
        "$_fer_breach_kind" "$_fer_breach_obs" "$_fer_breach_unit" "$_fer_breach_thr" "$_fer_breach_unit" >&2
      "${FROB_E2E_TOOL}" emit \
        --log "${E2E_LOG_FILE}" \
        --transcript "${E2E_TRANSCRIPT_FILE}" \
        --event assert \
        --run-id "${E2E_RUN_ID}" \
        --script "${E2E_SCRIPT}" \
        --bead "${E2E_BEAD}" \
        --step "${_fer_step}" \
        --seed "${E2E_SEED}" \
        --name "envelope:${_fer_breach_kind}" \
        --kind "num" \
        --status "fail" \
        --observed "${_fer_breach_obs}" \
        --expected "${_fer_breach_thr}" \
        --op "<=" \
        --unit "${_fer_breach_unit}" \
        --diff-path "envelope:${_fer_breach_kind}" \
        --diff-observed "${_fer_breach_obs}" \
        --diff-expected "<= ${_fer_breach_thr}" \
        --cmd-seq "${E2E_LAST_CMD_SEQ:-0}" >/dev/null 2>&1 || true
    fi

    "${FROB_E2E_TOOL}" emit \
      --log "${E2E_LOG_FILE}" \
      --transcript "${E2E_TRANSCRIPT_FILE}" \
      --event end \
      --run-id "${E2E_RUN_ID}" \
      --script "${E2E_SCRIPT}" \
      --bead "${E2E_BEAD}" \
      --step "${_fer_step}" \
      --seed "${E2E_SEED}" >/dev/null 2>&1 || true
  else
    _fer_rid="${E2E_RUN_ID:-env-$$}"
    _fer_scr="${E2E_SCRIPT:-envelope}"
    _fer_bead="${E2E_BEAD:-N34-15}"
    _fer_seed="${E2E_SEED:-0}"
    _fer_af=0

    _frob_next_seq
    _fer_s1="$_frob_seq_val"
    _frob_log_emit_standalone "{\"schema\":\"frob.e2elog/1\",\"ts\":\"${_fer_ts_end}\",\"seq\":${_fer_s1},\"run_id\":\"${_fer_rid}\",\"script\":\"${_fer_scr}\",\"bead\":\"${_fer_bead}\",\"step\":\"envelope\",\"event\":\"metric\",\"seed\":\"${_fer_seed}\",\"name\":\"peak_rss_mib\",\"value\":${_fer_peak_mib},\"unit\":\"MiB\",\"threshold\":{\"op\":\"<=\",\"value\":${_fer_mem_mib_thr}}}"

    _frob_next_seq
    _fer_s2="$_frob_seq_val"
    _frob_log_emit_standalone "{\"schema\":\"frob.e2elog/1\",\"ts\":\"${_fer_ts_end}\",\"seq\":${_fer_s2},\"run_id\":\"${_fer_rid}\",\"script\":\"${_fer_scr}\",\"bead\":\"${_fer_bead}\",\"step\":\"envelope\",\"event\":\"metric\",\"seed\":\"${_fer_seed}\",\"name\":\"wall_s\",\"value\":${_fer_wall_s},\"unit\":\"s\",\"threshold\":{\"op\":\"<=\",\"value\":${_fer_eff_wall}}}"

    _frob_next_seq
    _fer_s3="$_frob_seq_val"
    _frob_log_emit_standalone "{\"schema\":\"frob.e2elog/1\",\"ts\":\"${_fer_ts_end}\",\"seq\":${_fer_s3},\"run_id\":\"${_fer_rid}\",\"script\":\"${_fer_scr}\",\"bead\":\"${_fer_bead}\",\"step\":\"envelope\",\"event\":\"metric\",\"seed\":\"${_fer_seed}\",\"name\":\"exit_code\",\"value\":${_fer_exit},\"unit\":\"code\"}"

    if [ -n "$_fer_breach_kind" ]; then
      _fer_af=1
      _frob_next_seq
      _fer_s4="$_frob_seq_val"
      _fer_bk="$(_frob_json_escape "$_fer_breach_kind")"
      _fer_bu="$(_frob_json_escape "$_fer_breach_unit")"
      _frob_log_emit_standalone "{\"schema\":\"frob.e2elog/1\",\"ts\":\"${_fer_ts_end}\",\"seq\":${_fer_s4},\"run_id\":\"${_fer_rid}\",\"script\":\"${_fer_scr}\",\"bead\":\"${_fer_bead}\",\"step\":\"envelope\",\"event\":\"assert\",\"seed\":\"${_fer_seed}\",\"name\":\"envelope:${_fer_bk}\",\"kind\":\"num\",\"status\":\"fail\",\"observed\":${_fer_breach_obs},\"expected\":${_fer_breach_thr},\"op\":\"<=\",\"unit\":\"${_fer_bu}\",\"first_diff\":{\"path\":\"envelope:${_fer_bk}\",\"observed\":\"${_fer_breach_obs} ${_fer_bu}\",\"expected\":\"<= ${_fer_breach_thr} ${_fer_bu}\"},\"repro\":{\"cmd_seq\":0,\"artifacts\":[]}}"
    fi

    _frob_next_seq
    _fer_s5="$_frob_seq_val"
    _frob_log_emit_standalone "{\"schema\":\"frob.e2elog/1\",\"ts\":\"${_fer_ts_end}\",\"seq\":${_fer_s5},\"run_id\":\"${_fer_rid}\",\"script\":\"${_fer_scr}\",\"bead\":\"${_fer_bead}\",\"step\":\"envelope\",\"event\":\"end\",\"seed\":\"${_fer_seed}\",\"wall_ms\":${_fer_wall_ms},\"asserts_passed\":0,\"asserts_failed\":${_fer_af}}"
  fi

  return "$_fer_exit"
}

# Static self-test scanner covering N34-15 ACs 7 & 8 and Rule 6:
#  1. scripts/e2e/*.sh must run heavy steps (`cargo` or `frob` run verbs) through
#     the guard (`frob_envelope_run`, `e2e_cmd`, `e2e_tier`, `e2e_expect_caught`,
#     `e2e_expect_refusal`).
#  2. Any script under scripts/ whose header carries label `pilot` or `train`,
#     and any `frob_envelope_run --class E1|E2|E3` call, must invoke only `frob`,
#     `frob-launch`, `cargo`, or a function of the shared helper (`e2e_*`/`frob_*`).
#  3. No deleting commands (`rm`, `rmdir`, `git clean`, `shutil.rmtree`, etc.)
#     in scripts/.
frob_envelope_selftest() {
  _fes_repo_root="$(_frob_resolve_repo_root)"
  _fes_scripts_dir="${_fes_repo_root}/scripts"
  _fes_e2e_dir=""
  _fes_skip_delete=0

  while [ "$#" -gt 0 ]; do
    case "$1" in
      --scripts-dir)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_selftest: --scripts-dir requires a value\n' >&2; return 2; }
        _fes_scripts_dir="$2"
        shift 2
        ;;
      --e2e-dir)
        [ "$#" -ge 2 ] || { printf 'frob_envelope_selftest: --e2e-dir requires a value\n' >&2; return 2; }
        _fes_e2e_dir="$2"
        shift 2
        ;;
      --no-delete-check)
        _fes_skip_delete=1
        shift
        ;;
      *)
        printf 'frob_envelope_selftest: unknown option: %s\n' "$1" >&2
        return 2
        ;;
    esac
  done

  if [ -z "$_fes_e2e_dir" ]; then
    if [ -d "${_fes_scripts_dir}/e2e" ]; then
      _fes_e2e_dir="${_fes_scripts_dir}/e2e"
    fi
  fi

  _fes_self="${_fes_repo_root}/scripts/lib/envelope.sh"
  if [ ! -f "$_fes_self" ] && [ -f "$0" ]; then
    _fes_self="$0"
  fi
  if [ ! -f "$_fes_self" ]; then
    printf 'frob_envelope_selftest: cannot locate scripts/lib/envelope.sh under %s\n' "$_fes_repo_root" >&2
    return 2
  fi

  # Extract embedded Python from file instead of piping a >16 KiB heredoc
  # (avoids macOS Homebrew GNU bash 5.3 heredoc_write pipe deadlock).
  python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27FROB_ENVELOPE_SELFTEST_PY\x27\n", 1)[1].split("\nFROB_ENVELOPE_SELFTEST_PY\n", 1)[0] + "\n"
sys.argv = [sys.argv[1], *sys.argv[2:]]
exec(compile(body, sys.argv[0], "exec"), {"__name__": "__main__", "__file__": sys.argv[0]})
' "$_fes_self" "$_fes_scripts_dir" "$_fes_e2e_dir" "$_fes_skip_delete"
  return $?
  if false; then : <<'FROB_ENVELOPE_SELFTEST_PY'
import os
import re
import shlex
import sys

scripts_dir = sys.argv[1]
e2e_dir = sys.argv[2]
skip_delete = sys.argv[3] == "1"

SHELL_SCAFFOLDING = {
    # POSIX / bash control & builtins
    "set", "unset", "export", "local", "readonly", "typeset", "declare",
    "source", ".", "if", "then", "else", "elif", "fi", "for", "in", "do",
    "done", "while", "until", "case", "esac", "function", "return", "exit",
    "shift", "trap", "true", "false", "break", "continue", "eval", "exec",
    "command", "builtin", "type", "hash", "umask", "ulimit", "wait", "read",
    "printf", "echo", "test", "[", "[[", "cd", "pwd", "pushd", "popd",
    # Lightweight POSIX plumbing utilities (not compute/training workloads)
    "mkdir", "cp", "mv", "chmod", "cat", "date", "uname", "dirname",
    "basename", "awk", "sed", "grep", "rg", "jq", "cut", "tr", "sort",
    "uniq", "head", "tail", "wc", "cmp", "diff", "tee", "b3sum", "shasum",
    "sha256sum", "mktemp", "touch", "sleep", "ls", "find", "stat", "git",
    "env", "timeout", "gtimeout", "xargs", "id", "hostname", "df",
}

FROB_READONLY_VERBS = {
    "doctor", "capabilities", "version", "--version", "-V", "help", "--help",
    "-h", "status", "list", "show", "inspect", "session", "schema",
}

GUARD_WRAPPERS = {
    "frob_envelope_run",
    "e2e_cmd",
    "e2e_tier",
    "e2e_expect_caught",
    "e2e_expect_refusal",
}

ALLOWED_ABOVE_E0_OR_PILOT = {"frob", "frob-launch", "cargo"}

def is_shared_helper(word):
    w = word.strip("\"'")
    return (
        w.startswith("e2e_")
        or w.startswith("frob_")
        or w in ("$FROB_E2E_TOOL", "${FROB_E2E_TOOL}")
        or w.endswith("/frob-e2e")
    )

def is_frob_bin(word):
    w = word.strip("\"'")
    return w in ("frob", "$FROB_BIN", "${FROB_BIN}") or w.endswith("/frob")

def is_frob_launch_bin(word):
    w = word.strip("\"'")
    return w in ("frob-launch", "$FROB_LAUNCH_BIN", "${FROB_LAUNCH_BIN}") or w.endswith("/frob-launch")

def is_cargo_bin(word):
    w = word.strip("\"'")
    return w == "cargo" or w.endswith("/cargo")

def header_has_pilot_or_train(lines):
    for line in lines:
        s = line.strip()
        if not s:
            continue
        if not s.startswith("#"):
            break
        # Match `# e2e: ... labels=pilot,foo` or `# e2e: ... labels=smoke, pilot` or `# labels: train`
        m = re.search(r"(?:\blabels?\s*[:=]\s*)(.+)", s)
        if m:
            raw = m.group(1)
            # Stop before next `key=value` field if `# e2e:` multi-field header
            field = re.split(r"\s+[A-Za-z_][A-Za-z0-9_-]*\s*[:=]", raw, maxsplit=1)[0]
            toks = [t.strip().lower() for t in re.split(r"[,;\s]+", field) if t.strip()]
            if "pilot" in toks or "train" in toks:
                return True
    return False

def collect_local_funcs(lines):
    funcs = set()
    for line in lines:
        m = re.match(r"^\s*(?:function\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*\(\s*\)", line)
        if m:
            funcs.add(m.group(1))
    return funcs

def find_heredoc_delim(buf):
    """Find an unquoted POSIX heredoc delimiter on `buf`, ignoring quotes, `<<<`, and `$((...))`.

    Tracks nested `$(...)` command substitutions inside double quotes so idioms like
    `var="$(python3 - <<'PY'"` still detect their real heredoc delimiter while `echo "a << b"`
    and `$(( 1 << SHIFT ))` do not.
    """
    stack = ["top"]
    esc = False
    j = 0
    m = len(buf)
    while j < m:
        ch = buf[j]
        state = stack[-1]
        if esc:
            esc = False
            j += 1
            continue
        if state == "sq":
            if ch == "'":
                stack.pop()
            j += 1
            continue
        if state == "arith":
            if buf[j:j + 3] == "$((":
                stack.append("arith")
                j += 3
                continue
            if ch == "(":
                stack.append("aparen")
                j += 1
                continue
            if buf[j:j + 2] == "))":
                stack.pop()
                j += 2
                continue
            j += 1
            continue
        if state == "aparen":
            if buf[j:j + 3] == "$((":
                stack.append("arith")
                j += 3
                continue
            if ch == "(":
                stack.append("aparen")
                j += 1
                continue
            if ch == ")":
                stack.pop()
                j += 1
                continue
            j += 1
            continue
        if state == "dq":
            if ch == "\\":
                esc = True
                j += 1
                continue
            if ch == '"':
                stack.pop()
                j += 1
                continue
            if buf[j:j + 3] == "$((":
                stack.append("arith")
                j += 3
                continue
            if buf[j:j + 2] == "$(":
                stack.append("cmdsub")
                j += 2
                continue
            j += 1
            continue
        # state in ("top", "cmdsub")
        if ch == "\\":
            esc = True
            j += 1
            continue
        if ch == "'":
            stack.append("sq")
            j += 1
            continue
        if ch == '"':
            stack.append("dq")
            j += 1
            continue
        if ch == "#":
            break
        if buf[j:j + 3] == "$((":
            stack.append("arith")
            j += 3
            continue
        if buf[j:j + 2] == "$(":
            stack.append("cmdsub")
            j += 2
            continue
        if ch == ")" and state == "cmdsub":
            stack.pop()
            j += 1
            continue
        if buf[j:j + 2] == "<<":
            if j + 2 < m and buf[j + 2] == "<":
                j += 3
                continue
            rest = buf[j + 2:]
            hm = re.match(r"-?\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\1(?:\s|$|[;&|)])", rest)
            if hm:
                return hm.group(2)
            j += 2
            continue
        j += 1
    return None

def join_logical_lines(lines):
    """Yield (start_lineno, text) skipping pure comments and heredoc bodies."""
    i = 0
    n = len(lines)
    heredoc_end = None
    while i < n:
        raw = lines[i]
        lineno = i + 1
        i += 1
        if heredoc_end is not None:
            if raw.strip() == heredoc_end:
                heredoc_end = None
            continue
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        buf = raw.rstrip("\r\n")
        while buf.endswith("\\") and i < n:
            buf = buf[:-1] + " " + lines[i].strip()
            i += 1
        # Detect unquoted heredoc opener on this logical line so body lines are skipped.
        delim = find_heredoc_delim(buf)
        if delim is not None:
            heredoc_end = delim
        yield lineno, buf

def split_commands(stmt):
    """Split a shell logical line on unquoted ;, &&, ||, |."""
    cmds = []
    cur = []
    in_sq = False
    in_dq = False
    esc = False
    j = 0
    m = len(stmt)
    while j < m:
        ch = stmt[j]
        if esc:
            cur.append(ch)
            esc = False
            j += 1
            continue
        if in_sq:
            if ch == "'":
                in_sq = False
            cur.append(ch)
            j += 1
            continue
        if in_dq:
            if ch == "\\":
                esc = True
            elif ch == '"':
                in_dq = False
            cur.append(ch)
            j += 1
            continue
        if ch == "\\":
            esc = True
            cur.append(ch)
            j += 1
            continue
        if ch == "'":
            in_sq = True
            cur.append(ch)
            j += 1
            continue
        if ch == '"':
            in_dq = True
            cur.append(ch)
            j += 1
            continue
        if ch == "#":
            break
        if ch == ";":
            cmds.append("".join(cur).strip())
            cur = []
            j += 1
            continue
        if ch in ("&", "|") and j + 1 < m and stmt[j + 1] == ch:
            cmds.append("".join(cur).strip())
            cur = []
            j += 2
            continue
        if ch == "|":
            cmds.append("".join(cur).strip())
            cur = []
            j += 1
            continue
        cur.append(ch)
        j += 1
    tail = "".join(cur).strip()
    if tail:
        cmds.append(tail)
    return cmds

def tokenize(cmd):
    try:
        return shlex.split(cmd, posix=True)
    except ValueError:
        return cmd.split()

def strip_leading_env_and_assigns(tokens):
    idx = 0
    n = len(tokens)
    while idx < n:
        t = tokens[idx]
        if t in ("if", "then", "else", "elif", "do", "!", "time"):
            idx += 1
            continue
        if re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", t):
            idx += 1
            continue
        if t == "env":
            idx += 1
            while idx < n:
                et = tokens[idx]
                if et == "--":
                    idx += 1
                    break
                if et in ("-u", "--unset", "-C", "--chdir"):
                    idx += 2
                    continue
                if et.startswith("-") or re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", et):
                    idx += 1
                    continue
                break
            continue
        if t in ("timeout", "gtimeout"):
            idx += 1
            while idx < n and tokens[idx].startswith("-"):
                idx += 1
            if idx < n:
                idx += 1  # duration
            continue
        break
    return tokens[idx:]

def frob_subverb(tokens):
    """Return the first non-flag token after frob, or ''."""
    i = 1
    while i < len(tokens):
        t = tokens[i]
        if t.startswith("-"):
            i += 1
            continue
        return t
    return ""

findings = []

def extract_cmd_substitutions(stmt):
    """Extract inner command strings from unquoted/double-quoted `$(...)` and backticks."""
    subs = []
    i = 0
    n = len(stmt)
    in_sq = False
    in_dq = False
    esc = False
    while i < n:
        ch = stmt[i]
        if esc:
            esc = False
            i += 1
            continue
        if in_sq:
            if ch == "'":
                in_sq = False
            i += 1
            continue
        if ch == "\\":
            esc = True
            i += 1
            continue
        if ch == "'" and not in_dq:
            in_sq = True
            i += 1
            continue
        if ch == '"':
            in_dq = not in_dq
            i += 1
            continue
        if ch == "#" and not in_dq:
            break
        if stmt[i:i + 3] == "$((":
            # Skip arithmetic expansion
            depth = 1
            i += 3
            while i < n and depth > 0:
                if stmt[i:i + 3] == "$((":
                    depth += 1
                    i += 3
                elif stmt[i:i + 2] == "))":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        if stmt[i:i + 2] == "$(":
            i += 2
            start = i
            depth = 1
            sub_sq = False
            sub_dq = False
            sub_esc = False
            while i < n and depth > 0:
                sc = stmt[i]
                if sub_esc:
                    sub_esc = False
                elif sub_sq:
                    if sc == "'":
                        sub_sq = False
                elif sc == "\\":
                    sub_esc = True
                elif sc == "'" and not sub_dq:
                    sub_sq = True
                elif sc == '"':
                    sub_dq = not sub_dq
                elif not sub_dq:
                    if sc == "(":
                        depth += 1
                    elif sc == ")":
                        depth -= 1
                        if depth == 0:
                            break
                i += 1
            inner = stmt[start:i].strip()
            if inner:
                subs.append(inner)
                subs.extend(extract_cmd_substitutions(inner))
            i += 1
            continue
        if ch == "`":
            i += 1
            start = i
            while i < n and stmt[i] != "`":
                if stmt[i] == "\\" and i + 1 < n:
                    i += 2
                else:
                    i += 1
            if i < n and stmt[i] == "`":
                inner = stmt[start:i].strip()
                if inner:
                    subs.append(inner)
            i += 1
            continue
        i += 1
    return subs

def unwrap_command_and_exec(ut):
    """Unwrap `command` (non-probe) and `exec` wrappers; returns (is_probe, tokens)."""
    while ut:
        w = ut[0]
        if w == "command":
            k = 1
            is_probe = False
            while k < len(ut) and ut[k].startswith("-"):
                if ut[k] == "--":
                    k += 1
                    break
                if "v" in ut[k][1:] or "V" in ut[k][1:]:
                    is_probe = True
                k += 1
            if is_probe:
                return True, []
            ut = strip_leading_env_and_assigns(ut[k:])
            continue
        if w == "exec":
            k = 1
            while k < len(ut) and ut[k].startswith("-"):
                if ut[k] == "--":
                    k += 1
                    break
                if ut[k] == "-a" and k + 1 < len(ut):
                    k += 2
                    continue
                k += 1
            if k >= len(ut) or re.match(r"^[0-9]*[<>]", ut[k]):
                return True, []
            ut = strip_leading_env_and_assigns(ut[k:])
            continue
        break
    return False, ut

def scan_file(path, is_e2e_script):
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as fh:
            lines = fh.readlines()
    except OSError:
        return
    pilot_or_train = header_has_pilot_or_train(lines)
    local_funcs = collect_local_funcs(lines)
    base = os.path.basename(path)
    is_harness_infra = base in ("lib.sh", "run-all.sh", "selftest.sh", "envelope.sh")

    for lineno, logical in join_logical_lines(lines):
        # Scan both top-level commands and commands nested inside $(...) / backticks.
        all_stmts = [logical] + extract_cmd_substitutions(logical)
        for stmt in all_stmts:
          for raw_cmd in split_commands(stmt):
            cmd = raw_cmd.strip()
            if not cmd or cmd.startswith("#"):
                continue
            # Handle inline `case` pattern prefix: `foo|bar) cmd`
            cm = re.match(r"^[^()\s\"']+\)\s*(.*)$", cmd)
            if cm and not cmd.startswith("("):
                cmd = cm.group(1).strip()
                if not cmd:
                    continue
            # Strip leading subshell paren
            cmd = cmd.lstrip("(").rstrip(")").strip()
            if not cmd:
                continue
            tokens = tokenize(cmd)
            if not tokens:
                continue

            ut = strip_leading_env_and_assigns(tokens)
            if not ut:
                continue
            is_probe, ut = unwrap_command_and_exec(ut)
            if is_probe or not ut:
                continue
            w0 = ut[0]
            w0_base = os.path.basename(w0)

            # Rule 6: deleting commands in scripts/
            if not skip_delete and base != "envelope.sh":
                if w0_base in ("rm", "rmdir", "unlink") or (w0_base == "git" and len(ut) > 1 and ut[1] == "clean"):
                    findings.append((path, lineno, "delete-command-forbidden", f"deleting command '{w0}'"))

            # Check B1: above-E0 frob_envelope_run or `sh ...envelope.sh run`
            # (class E1..E3, --approval, or limits > E0) with non-allowed inner command.
            env_args = None
            if w0 == "frob_envelope_run":
                env_args = ut[1:]
            elif len(ut) >= 3 and w0_base in ("sh", "bash") and ut[1].endswith("envelope.sh") and ut[2] == "run":
                env_args = ut[3:]
            if env_args is not None:
                cls = "E0"
                has_approval = False
                above_e0_override = False
                inner = []
                k = 0
                while k < len(env_args):
                    if env_args[k] == "--class" and k + 1 < len(env_args):
                        cls = env_args[k + 1]
                        k += 2
                        continue
                    if env_args[k] == "--approval" and k + 1 < len(env_args):
                        has_approval = True
                        k += 2
                        continue
                    if env_args[k] == "--mem-gib" and k + 1 < len(env_args):
                        try:
                            if float(env_args[k + 1]) > 16.0:
                                above_e0_override = True
                        except ValueError:
                            above_e0_override = True
                        k += 2
                        continue
                    if env_args[k] == "--cores" and k + 1 < len(env_args):
                        try:
                            if int(env_args[k + 1]) > 8:
                                above_e0_override = True
                        except ValueError:
                            above_e0_override = True
                        k += 2
                        continue
                    if env_args[k] == "--wall-s" and k + 1 < len(env_args):
                        try:
                            if float(env_args[k + 1]) > 3600.0:
                                above_e0_override = True
                        except ValueError:
                            above_e0_override = True
                        k += 2
                        continue
                    if env_args[k] == "--":
                        inner = strip_leading_env_and_assigns(env_args[k + 1:])
                        _, inner = unwrap_command_and_exec(inner)
                        break
                    k += 1
                if not skip_delete and base != "envelope.sh" and inner:
                    iw0_base = os.path.basename(inner[0])
                    if iw0_base in ("rm", "rmdir", "unlink") or (iw0_base == "git" and len(inner) > 1 and inner[1] == "clean"):
                        findings.append((path, lineno, "delete-command-forbidden", f"deleting command '{inner[0]}'"))
                if (cls in ("E1", "E2", "E3") or has_approval or above_e0_override) and inner:
                    iw0 = inner[0]
                    if not (
                        is_frob_bin(iw0)
                        or is_frob_launch_bin(iw0)
                        or is_cargo_bin(iw0)
                        or is_shared_helper(iw0)
                    ):
                        reason_tag = f"--class {cls}" if cls in ("E1", "E2", "E3") else "above-E0/approval"
                        findings.append((
                            path,
                            lineno,
                            "device-lane-outside-launcher",
                            f"above-E0 frob_envelope_run ({reason_tag}) starts '{iw0}' outside frob-launch",
                        ))
                continue

            # Check A (AC 7): scripts/e2e/*.sh calling cargo or frob run-verb outside guard.
            if is_e2e_script and not is_harness_infra:
                # Guarded if any guard wrapper precedes cargo/frob on the command line.
                has_guard = any(t in GUARD_WRAPPERS for t in ut) or (
                    len(ut) >= 3 and ut[0] in ("sh", "bash") and ut[1].endswith("envelope.sh") and ut[2] == "run"
                )
                is_meta_call = w0 in (
                    "echo", "printf", "grep", "rg", "awk", "sed", "cat", "local",
                    "export", "record_assert", "begin_step", "e2e_step", "e2e_assert_eq",
                    "e2e_assert_file", "e2e_assert_json", "e2e_metric", "e2e_skip",
                    "[", "[[", "test",
                )
                if not has_guard and not is_meta_call:
                    for idx_t, tok_t in enumerate(ut):
                        if tok_t == "--":
                            continue
                        if is_cargo_bin(tok_t):
                            findings.append((
                                path,
                                lineno,
                                "unguarded-heavy-command",
                                f"e2e script calls '{tok_t}' outside frob_envelope_run / e2e_cmd",
                            ))
                            break
                        if is_frob_bin(tok_t):
                            sv = frob_subverb(ut[idx_t:])
                            if sv and sv not in FROB_READONLY_VERBS:
                                findings.append((
                                    path,
                                    lineno,
                                    "unguarded-heavy-command",
                                    f"e2e script calls 'frob {sv}' outside frob_envelope_run / e2e_cmd",
                                ))
                            break

            # Check B2 (AC 8): pilot/train script calling a command outside allowed launchers.
            if pilot_or_train:
                if (
                    w0 in SHELL_SCAFFOLDING
                    or w0 in local_funcs
                    or is_frob_bin(w0)
                    or is_frob_launch_bin(w0)
                    or is_cargo_bin(w0)
                    or is_shared_helper(w0)
                    or w0.endswith(")")
                    or w0 in ("{", "}", ";;")
                ):
                    continue
                findings.append((
                    path,
                    lineno,
                    "device-lane-outside-launcher",
                    f"pilot/train script starts '{w0}' outside frob-launch",
                ))

seen = set()

if os.path.isdir(scripts_dir):
    for dp, dns, fns in os.walk(scripts_dir):
        # Skip test fixture/unit-test directories unless scripts_dir itself IS that dir.
        if os.path.abspath(dp) != os.path.abspath(scripts_dir):
            dns[:] = sorted(d for d in dns if d not in ("tests", "selftest", "fixtures"))
        else:
            dns[:] = sorted(d for d in dns if d not in ("tests", "selftest", "fixtures"))
        for fn in sorted(fns):
            if not fn.endswith(".sh"):
                continue
            p = os.path.join(dp, fn)
            ap = os.path.abspath(p)
            seen.add(ap)
            is_e2e = bool(e2e_dir) and os.path.abspath(dp) == os.path.abspath(e2e_dir)
            scan_file(p, is_e2e)

if e2e_dir and os.path.isdir(e2e_dir):
    for fn in sorted(os.listdir(e2e_dir)):
        if not fn.endswith(".sh"):
            continue
        p = os.path.join(e2e_dir, fn)
        ap = os.path.abspath(p)
        if ap not in seen and os.path.isfile(p):
            seen.add(ap)
            scan_file(p, True)

for path, lineno, rule, detail in sorted(set(findings)):
    print(f"{path}:{lineno}: {rule}: {detail}")

sys.exit(1 if findings else 0)
FROB_ENVELOPE_SELFTEST_PY
  fi
}

_frob_envelope_cli() {
  if [ "$#" -lt 1 ]; then
    printf 'usage: scripts/lib/envelope.sh <run|target-dir|scratch-dir|disk-preflight|selftest> [args...]\n' >&2
    return 2
  fi
  _fec_sub="$1"
  shift
  case "$_fec_sub" in
    run) frob_envelope_run "$@" ;;
    target-dir) frob_target_dir "$@" ;;
    scratch-dir) frob_scratch_dir "$@" ;;
    disk-preflight) frob_disk_preflight "$@" ;;
    selftest) frob_envelope_selftest "$@" ;;
    *)
      printf 'envelope.sh: unknown subcommand: %s\n' "$_fec_sub" >&2
      return 2
      ;;
  esac
}

case "$0" in
  */e2e/envelope.sh|e2e/envelope.sh) ;;
  */lib/envelope.sh|lib/envelope.sh|./envelope.sh|envelope.sh)
    _frob_envelope_cli "$@"
    exit $?
    ;;
esac
