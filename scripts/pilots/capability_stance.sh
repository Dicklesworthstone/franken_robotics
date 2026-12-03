#!/usr/bin/env bash
# Standalone driver for PILOT-SKEL-06 (N14b-27): capability tables & composed quasi-static screen.
# Runs outside the Cargo workspace using pinned Python + SciPy HiGHS LP.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

exec python3 "${REPO_ROOT}/tools/pilots/capability_stance.py" "$@"
