#!/usr/bin/env bash
# Build the referee worker, frob-fsim-worker, under the stack receipt that check-stack has just verified (N33c-12).
#
#   scripts/build/worker.sh [--development]
#
# The stack check has to pass. With --development the worker is built although it fails. It then says
# `development` in its `hello`, and nothing it computes counts for a gate.
#
# The last line of the output is the path of the binary. Exit codes: 0 built, 2 usage, 3 the stack check failed,
# otherwise the code of the failed command.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
# shellcheck source=scripts/lib/envelope.sh
source "${REPO_ROOT}/scripts/lib/envelope.sh"

development=0
case "$*" in
  "") ;;
  --development) development=1 ;;
  *)
    echo "usage: scripts/build/worker.sh [--development]" >&2
    exit 2
    ;;
esac

export CARGO_TARGET_DIR="${FROB_WORKER_TARGET_DIR:-$(frob_target_dir frob-fsim-worker)}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-8}"
mkdir -p "${CARGO_TARGET_DIR}"
frob_disk_preflight "${CARGO_TARGET_DIR}" 10

cd "${REPO_ROOT}"
unset FROB_STACK_DEV
if ! frob_envelope_run --wall-s 3600 -- cargo xtask check-stack; then
  if [ "${development}" = 0 ]; then
    echo "worker.sh: the stack check failed; repair the stack, or build with --development" >&2
    exit 3
  fi
  echo "worker.sh: the stack check failed; this is a development build" >&2
fi
if [ "${development}" = 1 ]; then export FROB_STACK_DEV=1; fi

FROB_STACK_RECEIPT="$(cat receipts/HEAD)"
export FROB_STACK_RECEIPT
# Without them on the build host, the build fails instead of naming another stack.
export RCH_ENV_ALLOWLIST="${RCH_ENV_ALLOWLIST:+${RCH_ENV_ALLOWLIST},}FROB_STACK_RECEIPT,FROB_STACK_DEV"

# Cargo reads the FrankenSim build identity from worker/.cargo/config.toml.
cd worker
frob_envelope_run --wall-s 3600 -- cargo build --release --locked
echo "${CARGO_TARGET_DIR}/release/frob-fsim-worker"
