#!/usr/bin/env bash
# e2e: bead=UBR-01 milestone=M0 labels=m0,bridge,xtask,contracts,solid seed=0 timeout_s=300 needs=cpu
#
# Verifies ADR-WS-08 (informational LoC telemetry), ADR-WS-09 (frob-weights & frob-worldmodel
# crate-map & subsystem registration), and xtask check-contracts / check-layers tests.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_contracts_and_map" "UBR-01" "$@"

TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-ubr01-${E2E_RUN_ID}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_adrs_and_registry" "Verify ADR-WS-08, ADR-WS-09, and registries/subsystems.toml"
for req_file in \
  "docs/adr/ADR-WS-08-loc-cap-informational.md" \
  "docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md" \
  "registries/subsystems.toml"; do
  exists=0
  if [ -f "${E2E_REPO_ROOT}/${req_file}" ]; then exists=1; fi
  e2e_assert_eq "exists_${req_file//\//_}" "${exists}" "1"
done

e2e_step "stage2_xtask_tests" "Run xtask crate_map, check_contracts, and check_layers tests"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "Dry run mode skips remote cargo test execution"
  exit 0
fi

e2e_cmd --name "xtask_ubr01_tests" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 3 -p xtask --test crate_map --test check_contracts --test check_layers
e2e_assert_eq "xtask_ubr01_tests_exit" "${E2E_LAST_EXIT}" "0"
