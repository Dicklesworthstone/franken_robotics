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

root="${REPO_ROOT}"
jobs=8
timeout_s=1800
known="${REPO_ROOT}/scripts/test_product.known"
artifacts=""
log_dir=""
usage() { sed -n '2,6p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2; exit 2; }
while [ "$#" -gt 0 ]; do
  case "$1" in
    --root) root="$(cd "$2" && pwd -P)"; shift 2 ;;
    --jobs) jobs="$2"; shift 2 ;;
    --timeout) timeout_s="$2"; shift 2 ;;
    --known) known="$2"; shift 2 ;;
    --artifacts) artifacts="$2"; shift 2 ;;
    --log-dir) log_dir="$2"; shift 2 ;;
    -h|--help) usage ;;
    *) printf 'test_product: unknown argument %s\n' "$1" >&2; usage ;;
  esac
done
case "$jobs" in ''|*[!0-9]*) printf 'test_product: --jobs must be a number\n' >&2; exit 2 ;; esac
if [ "$jobs" -lt 1 ] || [ "$jobs" -gt 8 ]; then
  printf 'test_product: --jobs must be between 1 and 8 (machine envelope)\n' >&2
  exit 2
fi

target="${CARGO_TARGET_DIR:-$(frob_target_dir test-product)}"
planted_target="${FROB_PLANTED_TARGET_DIR:-${target}/planted}"
[ -n "$log_dir" ] || log_dir="${target}/test-product-logs"
mkdir -p "$target" "$planted_target" "$log_dir"
_target_real="$(cd "$target" && pwd -P)"
_planted_real="$(cd "$planted_target" && pwd -P)"
if [ "$_planted_real" = "$_target_real" ]; then
  printf 'test_product: FROB_PLANTED_TARGET_DIR (%s) must not equal the product target directory (%s)\n' \
    "$planted_target" "$target" >&2
  exit 2
fi
export FROB_PLANTED_TARGET_DIR="$_planted_real"

if [ -z "$artifacts" ]; then
  frob_disk_preflight "$target" 40 || exit 2
  artifacts="${log_dir}/artifacts.json"
  printf 'test_product: building test binaries of %s into %s\n' "$root" "$target" >&2
  if ! (cd "$root" && export CARGO_TARGET_DIR="$target" \
        && frob_envelope_run --cores "$jobs" --wall-s 3600 -- cargo test --workspace --locked \
          --no-run -j "$jobs" --message-format=json-render-diagnostics > "$artifacts"); then
    printf 'test_product: the build failed; compiler messages are above\n' >&2
    exit 2
  fi
fi

known_args=()
[ -f "$known" ] && known_args=(--known "$known")
export CARGO_BUILD_JOBS=1
exec python3 "${SCRIPT_DIR}/lib/test_product_run.py" --artifacts "$artifacts" --root "$root" \
  --jobs "$jobs" --timeout "$timeout_s" --log-dir "$log_dir" --summary "${log_dir}/summary.json" \
  ${known_args[@]+"${known_args[@]}"}
