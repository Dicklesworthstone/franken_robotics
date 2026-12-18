#!/usr/bin/env bash
# Attached exit-review check `owner-calendar` (`N40-35` / `N40-05` §5a step 10).
# Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

if [ $# -lt 1 ]; then
  printf 'usage: scripts/exit/owner-calendar.sh <M0..M8> [--root <dir>] [--json]\n' >&2
  exit 2
fi

if [ -n "${FROB_EXIT_REVIEW_BIN:-}" ] && [ -x "${FROB_EXIT_REVIEW_BIN}" ]; then
  exec "${FROB_EXIT_REVIEW_BIN}" check-owner-calendar "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline \
  -p frob-conformance --example exit_review -- check-owner-calendar "$@"
