#!/usr/bin/env bash
# Standalone driver for PILOT-SKEL-03 (N14b-14): preflight stage 7 doorway clearance pilot.
# Runs outside the Cargo workspace using pinned Python + NumPy + SciPy ndimage.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

exec python3 "${REPO_ROOT}/tools/pilots/stage7_doorway.py" "$@"
