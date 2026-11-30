#!/usr/bin/env bash
# e2e: bead=UBR-01 milestone=M0 labels=m0,bridge,xtask,contracts,solid seed=0 timeout_s=1800 needs=cpu
#
# Verifies ADR-WS-08 (informational LoC telemetry), ADR-WS-09 (frob-weights and frob-worldmodel
# crate-map rows and layer edges), and that the live workspace passes check-contracts and
# check-layers. The planted controls (missing CONTRACT.md section, reverse
# frob-weights -> frob-worldmodel edge, compute-plane frob-dyn -> frob-worldmodel edge, unlisted
# crate) run in synthetic scratch workspaces inside the xtask tests of step 2.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_contracts_and_map" "UBR-01" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bridge_contracts_and_map.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-ubr01-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_adrs_and_registry" "ADR-WS-08, ADR-WS-09 and registries/subsystems.toml exist"
for req_file in \
  "docs/adr/ADR-WS-08-loc-cap-informational.md" \
  "docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md" \
  "registries/subsystems.toml"; do
  exists=0
  if [ -f "${E2E_REPO_ROOT}/${req_file}" ]; then exists=1; fi
  e2e_assert_eq "exists_${req_file//\//_}" "${exists}" "1"
done

e2e_step "stage2_xtask_tests" "crate_map, check_contracts and check_layers tests, including the planted controls"
e2e_cmd --name "xtask_ubr01_tests" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p xtask \
    --test crate_map --test check_contracts --test check_layers
e2e_assert_eq "xtask_ubr01_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage3_live_check_contracts" "check-contracts on the live workspace: exit 0, advisory LoC telemetry"
e2e_cmd --name "live_check_contracts" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --offline -j 1 --quiet --manifest-path "${MANIFEST}" -p xtask -- \
    check-contracts --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "live_check_contracts_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "cap_enforcement_informational" "/facts/cap_enforcement" '"informational-only (ADR-WS-08)"'
for crate in xtask frob-conformance frob-core; do
  e2e_assert_json "loc_telemetry_${crate}_advisory" "/facts/loc_telemetry/${crate}/advisory_over_115" "true"
done
e2e_assert_json "loc_telemetry_frob_weights_cap" "/facts/loc_telemetry/frob-weights/cap_kloc" "18"
e2e_assert_json "loc_telemetry_frob_worldmodel_cap" "/facts/loc_telemetry/frob-worldmodel/cap_kloc" "20"

e2e_step "stage4_live_check_layers" "check-layers on the live workspace: exit 0"
e2e_cmd --name "live_check_layers" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --offline -j 1 --quiet --manifest-path "${MANIFEST}" -p xtask -- \
    check-layers --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "live_check_layers_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "live_check_layers_no_findings" "/findings" "[]"
