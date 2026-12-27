#!/usr/bin/env bash
# Merkle-DAG Surface-Fast / Airlock-Full Cargo Check Driver (RCB-03, Lever M3).
#
# Resolves the exact closure partition via `scripts/lib/closure_partition.py` (pre-pin
# static or post-pin locked metadata), automatically escalating to Airlock-Full on
# feature-unification drift, allocates an isolated `${RCH_TARGET_BASE}/frob-fast-<lane>`
# target directory (Rule 2), runs disk preflight (Rule 3), and executes plain `cargo`
# via the `rch` shim (Rule 1) inside `frob_envelope_run --class E0` (Rule 4).
# Never deletes any file or directory (Rule 6). Bash 3.2 / POSIX compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
FROB_REPO_ROOT="${REPO_ROOT}"
export FROB_REPO_ROOT

# shellcheck source=scripts/lib/envelope.sh
source "${SCRIPT_DIR}/envelope.sh"

CRATES=()
FEATURES=()
ALL_FEATURES="0"
NO_DEFAULT_FEATURES="0"
MODE="auto"
DRY_RUN="0"
JSON_OUT="0"
EXTRA_CARGO_ARGS=()

usage() {
  cat <<'EOF'
Usage: scripts/lib/fast_check.sh -p <crate> [-p <crate> ...] [--features <list>]
                                 [--all-features] [--no-default-features]
                                 [--mode auto|static|metadata] [--dry-run] [--json]
                                 [-- <extra cargo args...>]
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    -p|--package)
      [ "$#" -ge 2 ] || { usage >&2; exit 2; }
      CRATES=("${CRATES[@]+"${CRATES[@]}"}" "$2")
      shift 2
      ;;
    -F|--features)
      [ "$#" -ge 2 ] || { usage >&2; exit 2; }
      FEATURES=("${FEATURES[@]+"${FEATURES[@]}"}" "$2")
      shift 2
      ;;
    --features=*)
      FEATURES=("${FEATURES[@]+"${FEATURES[@]}"}" "${1#--features=}")
      shift
      ;;
    -F=*)
      FEATURES=("${FEATURES[@]+"${FEATURES[@]}"}" "${1#-F=}")
      shift
      ;;
    -F?*)
      FEATURES=("${FEATURES[@]+"${FEATURES[@]}"}" "${1#-F}")
      shift
      ;;
    --all-features)
      ALL_FEATURES="1"
      shift
      ;;
    --no-default-features)
      NO_DEFAULT_FEATURES="1"
      shift
      ;;
    --mode)
      [ "$#" -ge 2 ] || { usage >&2; exit 2; }
      MODE="$2"
      shift 2
      ;;
    --dry-run)
      DRY_RUN="1"
      shift
      ;;
    --json)
      JSON_OUT="1"
      shift
      ;;
    --)
      shift
      EXTRA_CARGO_ARGS=("$@")
      break
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'fast_check.sh: unknown option: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ "${#CRATES[@]}" -eq 0 ]; then
  printf 'fast_check.sh: at least one -p <crate> is required\n' >&2
  usage >&2
  exit 2
fi

# Extract any feature-selection or package/workspace flags passed after `--` so
# closure partitioning classifies the exact crates and features cargo will compile (never fail-open).
PY_CRATES=("${CRATES[@]}")
PY_WORKSPACE="0"
PY_EXTRA_FEATURES=("${FEATURES[@]+"${FEATURES[@]}"}")
PY_ALL_FEATURES="${ALL_FEATURES}"
PY_NO_DEFAULT="${NO_DEFAULT_FEATURES}"
if [ "${#EXTRA_CARGO_ARGS[@]}" -gt 0 ]; then
  _ei=0
  _en="${#EXTRA_CARGO_ARGS[@]}"
  while [ "${_ei}" -lt "${_en}" ]; do
    _ea="${EXTRA_CARGO_ARGS[${_ei}]}"
    case "${_ea}" in
      --all-features)
        PY_ALL_FEATURES="1"
        ;;
      --no-default-features)
        PY_NO_DEFAULT="1"
        ;;
      --workspace|--all)
        PY_WORKSPACE="1"
        ;;
      --package|-p)
        if [ $((_ei + 1)) -lt "${_en}" ]; then
          _ei=$((_ei + 1))
          PY_CRATES=("${PY_CRATES[@]}" "${EXTRA_CARGO_ARGS[${_ei}]}")
        fi
        ;;
      --package=*)
        PY_CRATES=("${PY_CRATES[@]}" "${_ea#--package=}")
        ;;
      -p=*)
        PY_CRATES=("${PY_CRATES[@]}" "${_ea#-p=}")
        ;;
      -p?*)
        PY_CRATES=("${PY_CRATES[@]}" "${_ea#-p}")
        ;;
      --features|-F)
        if [ $((_ei + 1)) -lt "${_en}" ]; then
          _ei=$((_ei + 1))
          PY_EXTRA_FEATURES=("${PY_EXTRA_FEATURES[@]+"${PY_EXTRA_FEATURES[@]}"}" "${EXTRA_CARGO_ARGS[${_ei}]}")
        fi
        ;;
      --features=*)
        PY_EXTRA_FEATURES=("${PY_EXTRA_FEATURES[@]+"${PY_EXTRA_FEATURES[@]}"}" "${_ea#--features=}")
        ;;
      -F=*)
        PY_EXTRA_FEATURES=("${PY_EXTRA_FEATURES[@]+"${PY_EXTRA_FEATURES[@]}"}" "${_ea#-F=}")
        ;;
      -F?*)
        PY_EXTRA_FEATURES=("${PY_EXTRA_FEATURES[@]+"${PY_EXTRA_FEATURES[@]}"}" "${_ea#-F}")
        ;;
    esac
    _ei=$((_ei + 1))
  done
fi

PY_ARGS=(
  "${SCRIPT_DIR}/closure_partition.py"
  "--repo-root" "${REPO_ROOT}"
  "--mode" "${MODE}"
  "--json"
)
if [ "${PY_WORKSPACE}" != "1" ]; then
  for c in "${PY_CRATES[@]}"; do
    PY_ARGS=("${PY_ARGS[@]}" "--crate" "$c")
  done
fi
if [ "${#PY_EXTRA_FEATURES[@]}" -gt 0 ]; then
  for fspec in "${PY_EXTRA_FEATURES[@]}"; do
    PY_ARGS=("${PY_ARGS[@]}" "--features" "${fspec}")
  done
fi
if [ "${PY_ALL_FEATURES}" = "1" ]; then
  PY_ARGS=("${PY_ARGS[@]}" "--all-features")
fi
if [ "${PY_NO_DEFAULT}" = "1" ]; then
  PY_ARGS=("${PY_ARGS[@]}" "--no-default-features")
fi

PART_JSON="$(python3 "${PY_ARGS[@]}")"
OVERALL_PART="$(python3 -c '
import json, sys
d = json.loads(sys.argv[1])
if "overall_partition" in d:
    print(d["overall_partition"])
else:
    print("Airlock-Full" if d.get("airlock_full_count", 0) > 0 or d.get("airlock_full_crates") else "Surface-Fast")
' "${PART_JSON}")"

if [ "${PY_WORKSPACE}" = "1" ]; then
  LANE_KEY="workspace"
else
  LANE_KEY="$(printf '%s' "${PY_CRATES[*]}" | tr ' ' '_' | tr -cd 'A-Za-z0-9_-')"
fi
if [ "${OVERALL_PART}" = "Surface-Fast" ]; then
  TARGET_DIR="$(frob_target_dir "frob-fast-${LANE_KEY}")"
else
  TARGET_DIR="$(frob_target_dir "frob-airlock-${LANE_KEY}")"
fi

CARGO_CMD=(cargo check)
for c in "${CRATES[@]}"; do
  CARGO_CMD=("${CARGO_CMD[@]}" -p "$c")
done
CARGO_CMD=("${CARGO_CMD[@]}" --all-targets)
if [ "${#FEATURES[@]}" -gt 0 ]; then
  for fspec in "${FEATURES[@]}"; do
    CARGO_CMD=("${CARGO_CMD[@]}" --features "${fspec}")
  done
fi
if [ "${ALL_FEATURES}" = "1" ]; then
  CARGO_CMD=("${CARGO_CMD[@]}" --all-features)
fi
if [ "${NO_DEFAULT_FEATURES}" = "1" ]; then
  CARGO_CMD=("${CARGO_CMD[@]}" --no-default-features)
fi
if [ "${#EXTRA_CARGO_ARGS[@]}" -gt 0 ]; then
  CARGO_CMD=("${CARGO_CMD[@]}" "${EXTRA_CARGO_ARGS[@]}")
fi

if [ "${DRY_RUN}" = "1" ]; then
  if [ "${JSON_OUT}" = "1" ]; then
    python3 -c '
import json, sys
p = json.loads(sys.argv[1])
p.setdefault("overall_partition", sys.argv[2])
p["target_dir"] = sys.argv[3]
p["dry_run"] = True
p["command"] = sys.argv[4:]
print(json.dumps(p, indent=2, sort_keys=True))
' "${PART_JSON}" "${OVERALL_PART}" "${TARGET_DIR}" "${CARGO_CMD[@]}"
  else
    printf '[dry-run] partition=%s target_dir=%s cmd=%s\n' "${OVERALL_PART}" "${TARGET_DIR}" "${CARGO_CMD[*]}"
  fi
  exit 0
fi

mkdir -p "${TARGET_DIR}"
frob_disk_preflight "${TARGET_DIR}" "2"
frob_envelope_run --class E0 -- env "CARGO_TARGET_DIR=${TARGET_DIR}" "${CARGO_CMD[@]}"
