#!/usr/bin/env bash
# Exercise real e2e_init callers without a build, registry write or local run.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# Even on a regression, tool discovery finds an executable and the invalid
# seed stops initialization before it creates logs or runs the workload.
guard="$(type -P false)"
test -x "$guard"

check_init() {
  local script="$1" expected="$2" dry_env="$3" rc=0 trace
  shift 3
  trace="$(env -i PATH="$PATH" FROB_E2E_TOOL="$guard" FROB_E2E_SEED=invalid-sentinel \
    E2E_DRY_RUN="$dry_env" "$BASH" -x "$root/$script.sh" "$@" 2>&1)" || rc=$?
  case "$expected:$rc" in
    preview:77)
      if [[ "$trace" == *"+ _e2e_ensure_tool"* || "$trace" != *"[dry-run] $script.sh"* ]]; then
        printf 'unexpected preview path for %s\n%s\n' "$script" "$trace" >&2
        return 1
      fi
      ;;
    setup:2)
      if [[ "$trace" != *"+ _e2e_ensure_tool"* || "$trace" != *"seed must be an unsigned decimal integer"* ]]; then
        printf 'wrong setup failure for %s\n%s\n' "$script" "$trace" >&2
        return 1
      fi
      ;;
    *)
      printf '%s expected %s, got %s\n%s\n' "$script" "$expected" "$rc" "$trace" >&2
      return 1
      ;;
  esac
  printf 'PASS %s %s E2E_DRY_RUN=%s %s\n' "$script" "$expected" "$dry_env" "$*"
}

check_init verbs_registry preview 0 --dry-run
check_init brick_codec preview 0 --plant halve-bound --dry-run
check_init arena_skeleton preview 1 --dry-run --small
check_init verbs_registry setup 0
check_init verbs_registry setup 0 --dry-run=false
check_init brick_codec setup 0 -- --dry-run
# Environment-only previews still initialize the harness for logged dry steps.
check_init arena_skeleton setup 1
