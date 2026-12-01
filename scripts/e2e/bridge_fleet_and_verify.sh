#!/usr/bin/env bash
# e2e: bead=UBR-04 milestone=M0 labels=m0,bridge,rch,beads,ops,solid seed=0 timeout_s=300 needs=cpu
#
# Verifies rch fleet status, policy allow_bypass=false, zero bead dependency cycles,
# Rule 1 absolute-cargo refusal negative control, and isolated remote cargo check.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_fleet_and_verify" "UBR-04" "$@"

TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-ubr04-${E2E_RUN_ID}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_policy_and_cycles" "Verify .beads/policy.yaml allow_bypass=false and 0 dep cycles"
# e2e_cmd runs its command with a null stdin, so the program is written to a file first.
_py_policy_allow_bypass_check="${E2E_WORK_DIR}/policy_allow_bypass_check.py"
cat >"${_py_policy_allow_bypass_check}" <<'PY'
import sys
from pathlib import Path

policy = (Path(sys.argv[1]) / ".beads/policy.yaml").read_text()
assert "allow_bypass: false" in policy, "policy.yaml must keep allow_bypass: false"
assert "allow_bypass: true" not in policy, "policy.yaml must never enable allow_bypass: true"
print("policy allow_bypass=false verified")
PY
e2e_cmd --name "policy_allow_bypass_check" -- python3 "${_py_policy_allow_bypass_check}" "${E2E_REPO_ROOT}"
e2e_assert_eq "policy_allow_bypass_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "br_dep_cycles" -- br dep cycles
e2e_assert_eq "br_dep_cycles_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_rule1_negative_control" "Verify absolute /cargo path is refused by envelope.sh"
e2e_cmd --name "abs_cargo_refused" --expect-exit 2 -- \
  sh "${E2E_REPO_ROOT}/scripts/lib/envelope.sh" run -- /usr/bin/cargo --version
e2e_assert_eq "abs_cargo_refused_exit" "${E2E_LAST_EXIT}" "2"

e2e_step "stage3_rch_check" "Check rch status and isolated remote cargo check"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "Dry run mode skips remote cargo check execution"
  exit 0
fi

e2e_cmd --name "rch_status" -- rch status
e2e_assert_eq "rch_status_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "remote_cargo_check_frob_core" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo check --offline -j 3 -p frob-core --all-targets
e2e_assert_eq "remote_cargo_check_frob_core_exit" "${E2E_LAST_EXIT}" "0"
