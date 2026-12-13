#!/usr/bin/env bash
# Attached exit-review check `register-agreement` (N40-09 / N40-05 step 5, GATE-GAUNT-10).
#
# Contract (N40-05 §5a):
#   scripts/exit/register-agreement.sh <Mn> [--root <dir>] [--json] ...
#
# Thin wrapper over `cargo run -p frob-conformance --example register_agreement -- exit-check --check-raw-count ...`
# (or a prebuilt binary pointed to by FROB_REGISTER_AGREEMENT_BIN for fast scratch runs).
# Follows the N40-05 attached-check contract: prints one canonical JSON object
# `{check, milestone, section, blocks, warnings}` when given `--json` (or Markdown
# `section` without `--json`) and exits 0 whenever the check ran (agreement findings
# are reported in `blocks[]`; non-zero exit means invocation, I/O, or parse error).

set -euo pipefail

if [ $# -lt 1 ]; then
    echo "usage: scripts/exit/register-agreement.sh <M0..M8> [--root <dir>] [--json] ..." >&2
    exit 2
fi

if [ -n "${FROB_REGISTER_AGREEMENT_BIN:-}" ] && [ -x "${FROB_REGISTER_AGREEMENT_BIN}" ]; then
    exec "${FROB_REGISTER_AGREEMENT_BIN}" exit-check --check-raw-count "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline -p frob-conformance --example register_agreement -- exit-check --check-raw-count "$@"
