#!/usr/bin/env bash
# Read SUITE.lock at the stack-lock revision, even on a fast-forward sibling.
set -euo pipefail
exec python3 -B "$(dirname "${BASH_SOURCE[0]}")/admission.py" pins "$@"
