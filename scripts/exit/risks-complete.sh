#!/usr/bin/env bash
# Attached exit-review check `risks-complete` (`N41-01` / `N40-05` §5a step 9).
# Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

if [ $# -lt 1 ]; then
  printf 'usage: scripts/exit/risks-complete.sh <M0..M8> [--root <dir>] [--json]\n' >&2
  exit 2
fi

if [ -n "${FROB_EXIT_REVIEW_BIN:-}" ] && [ -x "${FROB_EXIT_REVIEW_BIN}" ]; then
  exec "${FROB_EXIT_REVIEW_BIN}" check-risks-complete "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline \
  -p frob-conformance --example exit_review -- check-risks-complete "$@"
