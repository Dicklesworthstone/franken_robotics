#!/usr/bin/env bash
# Attached exit-review check `register-agreement` (N40-09 / M1 exit runner step 5, GATE-GAUNT-10).
#
# Contract:
#   scripts/exit/register-agreement.sh [--exit <M0..M8>] [--root <dir>] [--json] ...
#
# Thin wrapper over `cargo run -p frob-conformance --example register_agreement -- ...`
# (or a prebuilt binary pointed to by FROB_REGISTER_AGREEMENT_BIN for fast scratch runs).

set -euo pipefail

if [ -n "${FROB_REGISTER_AGREEMENT_BIN:-}" ] && [ -x "${FROB_REGISTER_AGREEMENT_BIN}" ]; then
    exec "${FROB_REGISTER_AGREEMENT_BIN}" --check-raw-count "$@"
fi

exec cargo run --quiet --offline -p frob-conformance --example register_agreement -- --check-raw-count "$@"
