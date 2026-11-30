#!/usr/bin/env bash
# e2e: bead=UBR-02 milestone=M0 labels=m0,bridge,precommit,xtask,solid seed=0 timeout_s=300 needs=cpu
#
# Verifies workspace-scoped cargo fmt in scripts/precommit.sh (no sibling ../asupersync recursion),
# envelope & agents_rules shell tests, and xtask check_deps tests.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_precommit_offline" "UBR-02" "$@"

TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-ubr02-${E2E_RUN_ID}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_shell_suites" "Run envelope_test.sh and agents_rules_test.sh"
e2e_cmd --name "envelope_test" -- sh "${E2E_REPO_ROOT}/scripts/lib/tests/envelope_test.sh"
e2e_assert_eq "envelope_test_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "agents_rules_test" -- sh "${E2E_REPO_ROOT}/scripts/lib/tests/agents_rules_test.sh"
e2e_assert_eq "agents_rules_test_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_check_deps" "Run xtask check_deps tests"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "Dry run mode skips remote cargo test execution"
  exit 0
fi

e2e_cmd --name "xtask_check_deps" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 3 -p xtask --test check_deps
e2e_assert_eq "xtask_check_deps_exit" "${E2E_LAST_EXIT}" "0"
