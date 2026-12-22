#!/usr/bin/env bash
# e2e: bead=RC2-01 milestone=M1 labels=m1,referee,contact,verb:sim.run gates= seed=0 timeout_s=300 needs=cpu plants=loose-joints,no-floor,changed-pose
# A robot stands on the ground through the built CLI: the G1, a quadruped from MJCF and the same one
# from URDF. Two processes give the same digests, and what cannot run is refused by name.
# Needs a frob built with --features referee.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init sim_run_contact RC2-01 "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ] || [ ! -x "${FROB_BIN}" ]; then
  e2e_skip "Needs a frob built with --features referee"
  exit 77
fi
ASSETS="${E2E_REPO_ROOT}/crates/frob-fsim/assets"
HOME_POSE="FL_hip=0,FL_thigh=0.8,FL_calf=-1.6,FR_hip=0,FR_thigh=0.8,FR_calf=-1.6"
HOME_POSE="${HOME_POSE},RL_hip=0,RL_thigh=0.8,RL_calf=-1.6,RR_hip=0,RR_thigh=0.8,RR_calf=-1.6"

# Robot files are named by relative paths, so every command runs in the work directory.
cd "${E2E_WORK_DIR}"
cp "${ASSETS}/quadruped12.xml" "${ASSETS}/quadruped12.urdf" .

# sim NAME LEDGER ARGS...: one run in its own process under its own key.
sim() {
  local name="$1" ledger="$2"
  shift 2
  e2e_cmd --name "${name}" -- env "FROB_STORE=${E2E_WORK_DIR}/${ledger}" \
    "${FROB_BIN}" sim run "$@" --tier referee --key "${name}" --json
  local losses
  losses="$(python3 -c 'import json, sys; print(len(json.load(sys.stdin)["result"]["import_loss"]))' < "${E2E_LAST_STDOUT}")"
  e2e_metric "${name}_force" "$(e2e_get /result/scene/support/mean_force_n)" N --observe
  e2e_metric "${name}_weight" "$(e2e_get /result/scene/support/weight_n)" N --observe
  e2e_metric "${name}_contacts" "$(e2e_get /result/scene/contacts/end)" count --observe
  e2e_metric "${name}_import_losses" "${losses}" count --observe
}

# An assertion that a plant must fail carries the name of that plant.
stands() {
  local share rise
  share="$(e2e_get /result/scene/support/share_of_weight)"
  rise="$(e2e_get /result/scene/base/rise_m)"
  e2e_assert_close "$1_floor_carries_the_weight:no-floor:loose-joints" "${share}" 1 abs 0.01
  e2e_assert_close "$1_base_stays_up:no-floor:loose-joints" "${rise}" 0 abs 0.02 m
  e2e_assert_json "$1_cone" /result/scene/cone elliptic
}

e2e_step g1 "The G1 stands on a flat floor for 2 s"
g1_args=(g1 --scene flat --hold home)
if e2e_plant loose-joints; then
  g1_args=(g1 --scene flat)
elif e2e_plant no-floor; then
  g1_args=(g1 --hold home)
fi
sim g1 a.db "${g1_args[@]}"
stands g1
g1_digest="$(e2e_get /result/final_state_digest)"

e2e_step quadruped "A quadruped stands, from MJCF and from URDF"
sim mjcf a.db quadruped12.xml --hold home
stands mjcf
mjcf_digest="$(e2e_get /result/final_state_digest)"
sim urdf a.db quadruped12.urdf --scene flat --hold "${HOME_POSE}"
stands urdf
urdf_digest="$(e2e_get /result/final_state_digest)"

e2e_step repeat "Other processes with an empty ledger give the same digests"
sim g1_again b.db "${g1_args[@]}"
e2e_assert_json g1_same_digest /result/final_state_digest "${g1_digest}"
e2e_assert_json g1_not_from_the_ledger /result/reproduced false
sim mjcf_again b.db quadruped12.xml --hold home
e2e_assert_json mjcf_same_digest /result/final_state_digest "${mjcf_digest}"
if e2e_plant changed-pose; then
  HOME_POSE="${HOME_POSE/FL_thigh=0.8/FL_thigh=0.801}"
fi
sim urdf_again b.db quadruped12.urdf --scene flat --hold "${HOME_POSE}"
e2e_assert_json urdf_same_digest:changed-pose /result/final_state_digest "${urdf_digest}"

e2e_step refusals "What cannot run is refused by name"
printf '<mujoco><worldbody>' > broken.xml
ln -s quadruped12.xml link.xml
e2e_expect_refusal FROB-REF-802 3 -- env "FROB_STORE=${E2E_WORK_DIR}/c.db" "${FROB_BIN}" sim run broken.xml --key refused --tier referee --json
e2e_expect_refusal FROB-REF-802 3 -- env "FROB_STORE=${E2E_WORK_DIR}/c.db" "${FROB_BIN}" sim run quadruped12.urdf --key refused --hold home --tier referee --json
e2e_expect_refusal FROB-REF-734 5 -- env "FROB_STORE=${E2E_WORK_DIR}/c.db" "${FROB_BIN}" sim run link.xml --key refused --tier referee --json
e2e_expect_refusal FROB-REF-734 5 -- env "FROB_STORE=${E2E_WORK_DIR}/c.db" "${FROB_BIN}" sim run ../quadruped12.xml --key refused --tier referee --json
# A refused request leaves its key free: the corrected one runs under the same key.
sim refused c.db quadruped12.xml --hold home --seconds 0.1
e2e_assert_json refused_key_is_free /result/reproduced false
