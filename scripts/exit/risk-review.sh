#!/usr/bin/env bash
# Attached exit-review check `risk-review` (N41-01 / N40-05 step 9).
#
# Contract:
#   scripts/exit/risk-review.sh <Mn> [--root <dir>] [--reviewer <session>] \
#     [--commit <sha>] [--implementers <csv>] [--readings <path>] [--no-write] [--json]
#
# Thin wrapper over `cargo run -p frob-conformance --example risks -- review ...`
# (or a prebuilt binary pointed to by FROB_RISKS_BIN for fast scratch-root tests).
# Follows the N40-05 attached-check contract: prints one JSON object when given
# `--json`, writes `docs/delivery/exits/<Mn>/risk-review.json`, and exits 0
# whenever the check ran (blocks are reported in `blocks[]`; non-zero means
# refusal or invocation error).

set -euo pipefail

if [ $# -lt 1 ]; then
    echo "usage: scripts/exit/risk-review.sh <M0..M8> [--root <dir>] [--json] ..." >&2
    exit 2
fi

if [ -n "${FROB_RISKS_BIN:-}" ] && [ -x "${FROB_RISKS_BIN}" ]; then
    exec "${FROB_RISKS_BIN}" review "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline -p frob-conformance --example risks -- review "$@"
