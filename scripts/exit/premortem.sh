#!/usr/bin/env bash
# Attached exit-review check `premortem` (`N41-PM`, step 9, after `risk-review`).
#
# Contract: scripts/exit/premortem.sh <Mn> [--root <dir>] [--json]
#
# Thin wrapper over `cargo run -p frob-conformance --example premortem -- read ...` (or a prebuilt
# program named by FROB_PREMORTEM_BIN). Prints one JSON object when given `--json` and exits 0
# whenever the check ran: an unanswered adverse reason is a block in its answer, not an exit code.
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

if [ $# -lt 1 ]; then
  printf 'usage: scripts/exit/premortem.sh <M0..M8> [--root <dir>] [--json]\n' >&2
  exit 2
fi

if [ -n "${FROB_PREMORTEM_BIN:-}" ] && [ -x "${FROB_PREMORTEM_BIN}" ]; then
  exec "${FROB_PREMORTEM_BIN}" read "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline \
  -p frob-conformance --example premortem -- read "$@"
