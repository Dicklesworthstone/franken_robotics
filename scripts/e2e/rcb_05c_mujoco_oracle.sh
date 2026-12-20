#!/usr/bin/env bash
# e2e: bead=RCB-05C milestone=M0 labels=m0,reality-check,mujoco,incumbent,e2e,parallel-track,no-bead-6,solid,wp-84 seed=0 timeout_s=300 needs=cpu plants=none
#
# Self-contained STD-E2E stage script for RCB-05C (Wave 0 Parallel Track: Hermetic Pinned
# MuJoCo 3.2.7 f64 Oracle & Incumbent Phase Ledger).
# Verifies:
#   1. Provision & hash-verified verify of `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-oracle-venv/py312`
#      via `scripts/admission/mujoco_env.sh` + `scripts/admission/requirements-oracle.lock`.
#   2. Full admission test discovery, including native contact and pendulum checks, zero skips.
#   3. Fail-closed negative controls: corrupted native library SHA-256 AND missing venv MUST
#      exit non-zero (exit 3) loudly; corrupted lockfile hash MUST fail closed.
#   4. Real CPU MuJoCo f64 incumbent baseline phase timing capture with full §36.7 disclosure.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_05c_mujoco_oracle" "RCB-05C" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_05c_mujoco_oracle.sh\n'
  exit 77
fi

ORACLE_SH="${E2E_REPO_ROOT}/scripts/admission/mujoco_env.sh"
LOCK_FILE="${E2E_REPO_ROOT}/scripts/admission/requirements-oracle.lock"
VENV_DIR="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-oracle-venv/py312"
export OPENBLAS_NUM_THREADS=1 MKL_NUM_THREADS=1 OMP_NUM_THREADS=1 VECLIB_MAXIMUM_THREADS=1

e2e_step "stage1_provision_and_verify" "Provision and hash-verify hermetic MuJoCo 3.2.7 f64 oracle venv under BIG_SCRATCH"
e2e_assert_file "mujoco_env_exists" "${ORACLE_SH}"
e2e_assert_file "requirements_lock_exists" "${LOCK_FILE}"

e2e_cmd --name "provision_oracle_venv" -- \
  bash "${ORACLE_SH}" provision --lock "${LOCK_FILE}" --venv "${VENV_DIR}"
e2e_assert_eq "provision_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "verify_oracle_venv_json" -- \
  bash "${ORACLE_SH}" verify --venv "${VENV_DIR}" --json
e2e_assert_eq "verify_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "oracle_schema" "/schema" "frob.oracle-env/1"
e2e_assert_json "oracle_version" "/mujoco_version" "3.2.7"
e2e_assert_json "numpy_version" "/numpy_version" "2.2.6"
e2e_assert_json "oracle_precision_f64" "/precision" "float64"
e2e_assert_json "oracle_sha_verified" "/native_sha256_verified" "true"

e2e_step "stage2_admission_unittest_suite" "Run full scripts/admission/tests suite (test_robot_dynamics.py + test_fsim_candidate.py) with 0 skips"
e2e_cmd --name "run_admission_tests" -- \
  bash "${ORACLE_SH}" run --venv "${VENV_DIR}" -- \
    -m unittest discover -v -s "${E2E_REPO_ROOT}/scripts/admission/tests"
e2e_assert_eq "admission_tests_exit" "${E2E_LAST_EXIT}" "0"
e2e_cmd --name "check_native_coverage" -- python3 -I -B -c '
from pathlib import Path
import re
import sys

log = Path(sys.argv[1]).read_text()
if not re.search(r"^Ran [1-9]\d* tests in .*\n\s*OK\s*\Z", log, re.M):
    raise SystemExit("admission suite was empty, skipped tests, or failed")
for test in ("test_sphere_contact_normal_balances_vertical_acceleration",
             "test_pendulum_gravity_torque_with_offset_inertia"):
    if not re.search(rf"^{test} \(test_robot_dynamics\..*\) \.\.\. ok$", log, re.M):
        raise SystemExit(f"missing successful native oracle test {test}")
' "${E2E_LAST_STDERR}"
e2e_assert_eq "native_checks_ran_without_skips" "${E2E_LAST_EXIT}" "0"

e2e_step "stage3_negative_controls_fail_closed" "Verify corrupted native SHA-256, absent venv, and corrupted lockfile fail closed (exit 3)"
e2e_cmd --name "nc_corrupted_native_sha" --expect-exit "3" -- \
  bash "${ORACLE_SH}" verify --venv "${VENV_DIR}" --expected-native-sha256 "0000000000000000000000000000000000000000000000000000000000000000"
e2e_assert_eq "nc_corrupted_sha_exit_3" "${E2E_LAST_EXIT}" "3"

e2e_cmd --name "nc_missing_venv" --expect-exit "3" -- \
  bash "${ORACLE_SH}" verify --venv "${VENV_DIR%/*}/nonexistent-${E2E_RUN_ID}"
e2e_assert_eq "nc_missing_venv_exit_3" "${E2E_LAST_EXIT}" "3"

# Build a corrupted requirements lockfile in scratch and prove hash check rejects it (using outside-repo venv path).
BAD_VENV="${VENV_DIR%/*}/nc-${E2E_RUN_ID}"
sed '/^mujoco==/,/^[^ ]/s/--hash=sha256:[0-9a-f]*/--hash=sha256:0000000000000000000000000000000000000000000000000000000000000000/' \
  "${LOCK_FILE}" > "${E2E_WORK_DIR}/corrupted.lock"
e2e_cmd --name "nc_corrupted_lockfile" --expect-exit "1,2,3" -- \
  bash "${ORACLE_SH}" provision --lock "${E2E_WORK_DIR}/corrupted.lock" --venv "${BAD_VENV}"
e2e_assert_num "nc_corrupted_lock_nonzero" "${E2E_LAST_EXIT}" ">=" "1"
e2e_cmd --name "nc_cold_hash_diagnostic" -- grep -Ei 'hash mismatch.*mujoco|mujoco.*does not match.*hash' "${E2E_LAST_STDERR}"
e2e_assert_eq "cold_install_rejected_bad_hash" "${E2E_LAST_EXIT}" "0"
# The interpreter exists after the failed wheel installation. No command
# may run in that partially provisioned environment.
e2e_assert_file "partial_venv_exists" "${BAD_VENV}/pyvenv.cfg"
e2e_cmd --name "nc_missing_bindings" --expect-exit "3" -- \
  bash "${ORACLE_SH}" run --venv "${BAD_VENV}" -- -c 'raise SystemExit(1)'
e2e_assert_eq "missing_bindings_refused" "${E2E_LAST_EXIT}" "3"
e2e_cmd --name "nc_missing_diagnostic" -- grep -F 'missing mujoco==3.2.7' "${E2E_LAST_STDERR}"
e2e_assert_eq "missing_bindings_named" "${E2E_LAST_EXIT}" "0"
e2e_cmd --name "nc_warm_corrupted_lock" --expect-exit "3" -- \
  bash "${ORACLE_SH}" provision --lock "${E2E_WORK_DIR}/corrupted.lock" --venv "${VENV_DIR}"
e2e_assert_eq "warm_install_rejected_bad_hash" "${E2E_LAST_EXIT}" "3"

# Negative control: refusing to create venv inside the repository working tree.
e2e_cmd --name "nc_venv_inside_repo_refused" --expect-exit "3" -- \
  bash "${ORACLE_SH}" provision --lock "${LOCK_FILE}" --venv "${E2E_REPO_ROOT}/target/repo-venv-${E2E_RUN_ID}"
e2e_assert_eq "nc_venv_inside_repo_exit_3" "${E2E_LAST_EXIT}" "3"
e2e_cmd --name "nc_wrong_scratch_root" --expect-exit "3" -- \
  env BIG_SCRATCH="${E2E_WORK_DIR}" bash "${ORACLE_SH}" verify --venv "${VENV_DIR}"
e2e_assert_eq "outside_scratch_refused" "${E2E_LAST_EXIT}" "3"

e2e_step "stage4_incumbent_phase_ledger" "Capture real CPU MuJoCo f64 baseline phase timings with §36.7 disclosure"
LEDGER_OUT="${E2E_ARTIFACTS_DIR}/mujoco_c_f64_phase_ledger.json"
e2e_cmd --name "capture_phase_ledger" -- \
  bash "${ORACLE_SH}" benchmark-ledger --venv "${VENV_DIR}" --out "${LEDGER_OUT}"
e2e_assert_eq "ledger_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "ledger_schema" "/schema" "frob.incumbent-phase-ledger/1"
e2e_assert_json "ledger_provenance" "/provenance" "development-oracle"
e2e_assert_json "ledger_not_milestone_evidence" "/supports_milestone_gate" "false"
e2e_assert_json "ledger_dynamics_ok" "/dynamics_check_passed" "true"
e2e_assert_file "ledger_artifact_saved" "${LEDGER_OUT}"

FK_RATE="$(e2e_get --file "${LEDGER_OUT}" "/throughput/fk_states_per_s")"
FD_RATE="$(e2e_get --file "${LEDGER_OUT}" "/throughput/fd_states_per_s")"
e2e_metric "mujoco_fk_states_per_s" "${FK_RATE}" "states/s" ">" "100"
e2e_metric "mujoco_fd_states_per_s" "${FD_RATE}" "states/s" ">" "100"
