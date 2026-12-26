#!/usr/bin/env bash
# test_product.sh: build every product test binary once and run them all (RC2-07).
#
#   scripts/test_product.sh [--root DIR] [--jobs N] [--timeout SECS] [--known FILE]
#                           [--artifacts JSON] [--log-dir DIR]
#
# Scope: every workspace test binary except the suites that start a cargo build of their own per
# planted mutant or scratch tree; scripts/test_product.known skips those by name. Of the three
# gauntlet tiers among them it runs the rows and leaves out the controls.
#
# 1. `cargo test --workspace --locked --no-run --message-format=json-render-diagnostics` builds the
#    test executables (plain `cargo`, rule 1) into `frob_target_dir test-product` unless
#    CARGO_TARGET_DIR is set (rule 2), after a disk preflight (rule 3), under `frob_envelope_run`
#    (N cores, one hour). The tests run where the executables are, so run this on the machine that
#    builds them: on a worker, or locally only where the owner has granted the verification-build
#    exception (the caller then sets RCH_SHIM_LOCAL_IDE=1; this script never does). `--artifacts`
#    reuses the JSON of a build that already ran; it must be one complete, successful build.
# 2. scripts/lib/test_product_run.py lists every binary's tests and runs each test as its own
#    process, at most N (default 8) at a time with one test thread each (rule 4), with the
#    environment cargo would give it. CARGO_BUILD_JOBS=1 for the tests, so a test that starts cargo
#    itself stays inside its job slot. It prints every failing test with its first panic line,
#    every test or binary that did not run to the end, and the known failures
#    (scripts/test_product.known) that still fail or now pass.
#
# Exit status: 0 when every test ran and nothing failed beyond the known list; 1 when a test
# failed or did not run to the end; 2 on usage or build errors.
# The batch verifier runs this at the exact commit before it closes a batch (AGENTS.md).
# Never deletes any file or directory (rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd -P)"
FROB_REPO_ROOT="${REPO_ROOT}"
export FROB_REPO_ROOT
# shellcheck source=scripts/lib/envelope.sh
source "${SCRIPT_DIR}/lib/envelope.sh"

root_arg="${REPO_ROOT}"
jobs=8
timeout_s=1800
known="${REPO_ROOT}/scripts/test_product.known"
artifacts=""
artifacts_supplied=0
log_dir=""
log_dir_supplied=0
parse_err=""
extra_args=()
usage() { sed -n '2,6p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2; exit 2; }
need_val() {
  if [ "$#" -lt 2 ]; then
    [ -n "$parse_err" ] || parse_err="$1 requires a value"
    return 1
  fi
  return 0
}
while [ "$#" -gt 0 ]; do
  case "$1" in
    --root) need_val "$@" || break; root_arg="$2"; shift 2 ;;
    --jobs) need_val "$@" || break; jobs="$2"; shift 2 ;;
    --timeout) need_val "$@" || break; timeout_s="$2"; shift 2 ;;
    --known) need_val "$@" || break; known="$2"; shift 2 ;;
    --artifacts) need_val "$@" || break; artifacts="$2"; artifacts_supplied=1; shift 2 ;;
    --log-dir) need_val "$@" || break; log_dir="$2"; log_dir_supplied=1; shift 2 ;;
    -h|--help) usage ;;
    *)
      [ -n "$parse_err" ] || parse_err="unknown argument $1"
      extra_args+=("$1")
      shift
      ;;
  esac
done

target="${CARGO_TARGET_DIR:-$(frob_target_dir test-product)}"
planted_target="${FROB_PLANTED_TARGET_DIR:-${target}/planted}"
if [ -n "$parse_err" ]; then
  if [ "$log_dir_supplied" -eq 0 ] || [ -n "$log_dir" ]; then
    cand_log_dir="$log_dir"
    [ -n "$cand_log_dir" ] || cand_log_dir="${target}/test-product-logs"
    cand_check="$cand_log_dir"
    while [ "$cand_check" != "/" ] && [ "${cand_check%/}" != "$cand_check" ]; do
      cand_check="${cand_check%/}"
    done
    if [ ! -L "$cand_check" ] && [ -d "$cand_log_dir" ] && [ -e "${cand_check}/summary.json" ] && [ ! -L "${cand_check}/summary.json" ]; then
      python3 -B -c '
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import test_product_run as tpr
protected = []
for p in sys.argv[3:]:
    if p:
        protected.append(("argument", Path(p)))
        if p.startswith("--") and "=" in p:
            val = p.split("=", 1)[1]
            if val:
                protected.append(("argument", Path(val)))
tpr._invalidate_existing_summary(Path(sys.argv[2]), protected, "RUN INCOMPLETE: invalid wrapper arguments")
' "${SCRIPT_DIR}/lib" "${cand_check}/summary.json" "$known" "$artifacts" "$root_arg" \
        ${extra_args[@]+"${extra_args[@]}"} || true
    fi
  fi
  printf 'test_product: %s\n' "$parse_err" >&2
  usage
fi

if [ "$log_dir_supplied" -eq 1 ] && [ -z "$log_dir" ]; then
  printf 'test_product: --log-dir must not be empty\n' >&2
  exit 2
fi
[ -n "$log_dir" ] || log_dir="${target}/test-product-logs"
log_dir_check="$log_dir"
while [ "$log_dir_check" != "/" ] && [ "${log_dir_check%/}" != "$log_dir_check" ]; do
  log_dir_check="${log_dir_check%/}"
done
if [ -L "$log_dir_check" ]; then
  printf 'test_product: --log-dir (%s) must not be a symlink\n' "$log_dir" >&2
  exit 2
fi
if [ -e "$log_dir" ] && [ ! -d "$log_dir" ]; then
  printf 'test_product: --log-dir (%s) exists and is not a directory\n' "$log_dir" >&2
  exit 2
fi
mkdir -p "$log_dir" || exit 2
# Resolve paths that will also be used by the build subshell after it changes directory.
log_dir="$(cd "$log_dir" && pwd -P)" || exit 2
summary="${log_dir}/summary.json"
prepare=reuse
if [ "$artifacts_supplied" -eq 0 ]; then
  artifacts="${log_dir}/artifacts.json"
  prepare=build
fi

# Invalidate the previous summary and check inputs before preflight or any cargo invocation.
python3 -B -c '
import sys
sys.path.insert(0, sys.argv[1])
import test_product_run as tpr
sys.exit(tpr.main(sys.argv[3:], prepare=sys.argv[2]))
' "${SCRIPT_DIR}/lib" "$prepare" \
  --summary="$summary" --root="$root_arg" --jobs="$jobs" --timeout="$timeout_s" \
  --known="$known" --artifacts="$artifacts" --log-dir="$log_dir" || exit 2

root="$(cd "$root_arg" && pwd -P)" || exit 2
mkdir -p "$target" "$planted_target" || exit 2
_target_real="$(cd "$target" && pwd -P)" || exit 2
_planted_real="$(cd "$planted_target" && pwd -P)" || exit 2
if [ "$_planted_real" = "$_target_real" ]; then
  printf 'test_product: FROB_PLANTED_TARGET_DIR (%s) must not equal the product target directory (%s)\n' \
    "$planted_target" "$target" >&2
  exit 2
fi
export FROB_PLANTED_TARGET_DIR="$_planted_real"

if [ "$artifacts_supplied" -eq 0 ]; then
  frob_disk_preflight "$target" 40 || exit 2
  if [ -L "$artifacts" ] || { [ -e "$artifacts" ] && [ ! -f "$artifacts" ]; }; then
    printf 'test_product: build artifacts (%s) must be a regular file and not a symlink\n' "$artifacts" >&2
    exit 2
  fi
  printf 'test_product: building test binaries of %s into %s\n' "$root" "$target" >&2
  if ! ( (cd "$root" && export CARGO_TARGET_DIR="$_target_real" \
          && frob_envelope_run --cores "$jobs" --wall-s 3600 -- cargo test --workspace --locked \
            --no-run -j "$jobs" --message-format=json-render-diagnostics) \
        | python3 -B -c '
import sys
sys.path.insert(0, sys.argv[1])
import test_product_run as tpr
sys.exit(tpr._capture_stream(sys.argv[2], sys.argv[3:]))
' "${SCRIPT_DIR}/lib" "$artifacts" "$known" "$summary" ); then
    printf 'test_product: the build failed; compiler messages are above\n' >&2
    exit 2
  fi
fi

export CARGO_BUILD_JOBS=1
exec python3 -B "${SCRIPT_DIR}/lib/test_product_run.py" --artifacts="$artifacts" --root="$root" \
  --jobs="$jobs" --timeout="$timeout_s" --log-dir="$log_dir" --summary="$summary" \
  --known="$known"
