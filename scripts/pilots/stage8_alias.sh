#!/usr/bin/env bash
# Standalone driver for PILOT-SKEL-04 (N14b-15): preflight stage-8 observation-alias pilot.
# Runs outside the Cargo workspace (zero production code / zero frob invocation).
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
exec python3 "${REPO_ROOT}/tools/pilots/stage8_alias.py" "$@"
