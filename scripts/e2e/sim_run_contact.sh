#!/usr/bin/env bash
# e2e: bead=RC2-01 milestone=M1 labels=m1,referee,contact,verb:sim.run gates= seed=0 timeout_s=300 needs=cpu plants=loose-joints,no-floor,changed-pose,floor-priority
# A robot stands on the ground through the built CLI: the G1, a quadruped from MJCF and the same one
# from URDF. Two processes give the same digests, and what cannot run is refused by name.
# Needs a frob built with --features referee. RC2-49: provide FROB_FLOOR_MUTANT (a debug frob
# with referee,frob-verbs/planted) for --verify-plants. An explicit FROB_MCP_BIN with the referee
# linked also checks that the same request through MCP gives the same motion and ground report.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
referee_mcp="${FROB_MCP_BIN:-}"
e2e_init sim_run_contact RC2-01 "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ] || [ ! -x "${FROB_BIN}" ]; then
  e2e_skip "Needs a frob built with --features referee"
  exit 77
fi
ASSETS="${E2E_REPO_ROOT}/crates/frob-fsim/assets"
HOME_POSE="FL_hip=0,FL_thigh=0.8,FL_calf=-1.6,FR_hip=0,FR_thigh=0.8,FR_calf=-1.6"
HOME_POSE="${HOME_POSE},RL_hip=0,RL_thigh=0.8,RL_calf=-1.6,RR_hip=0,RR_thigh=0.8,RR_calf=-1.6"

# Robot files are named by relative paths, so every command runs in the work directory.
cd "${E2E_WORK_DIR}" || exit 1
cp "${ASSETS}/quadruped12.xml" "${ASSETS}/quadruped12.urdf" .

record_load() {
  e2e_metric "$1_load_average" "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
}

# sim NAME LEDGER ARGS...: one run in its own process under its own key.
sim() {
  local name="$1" ledger="$2"
  shift 2
  record_load "${name}"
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
  e2e_assert_json "$1_contact_profile" /result/scene/contact_profile/name round-newton
}

# A 2 kg box launched at 2 m/s. It has no material setting of its own. With the old
# priority-zero floor both surfaces participate and the engine chooses max(1, mu).
slide() {
  local name="$1" mu="$2" asked least most distance expected
  local source=floor solved="${mu}"
  local -a run=("${FROB_BIN}")
  record_load "${name}"
  e2e_assert_file "${name}_input" slider.xml
  if e2e_plant floor-priority; then
    : "${FROB_FLOOR_MUTANT:?provide the referee debug frob with frob-verbs/planted}"
    run=(env FROB_PLANTED=frob-verbs/nc-2692 "${FROB_FLOOR_MUTANT}")
    source=both
    solved=1
  fi
  e2e_cmd --name "${name}" -- env "FROB_STORE=${E2E_WORK_DIR}/slides.db" \
    "${run[@]}" sim run slider.xml --scene "flat:${mu}" --hold home --seconds 1.5 \
    --tier referee --key "${name}" --json --no-daemon
  asked="$(e2e_get /result/scene/ground/friction)"
  least="$(e2e_get /result/scene/ground/solved_friction/least)"
  most="$(e2e_get /result/scene/ground/solved_friction/most)"
  distance="$(e2e_get /result/scene/base/displacement_xy_m)"
  expected="$(python3 -c 'import sys; print(2.0**2 / (2 * float(sys.argv[1]) * 9.81))' "${mu}")"
  e2e_metric "${name}_requested" "${asked}" ratio --observe
  e2e_metric "${name}_solved_least" "${least}" ratio --observe
  e2e_metric "${name}_solved_most" "${most}" ratio --observe
  e2e_metric "${name}_distance" "${distance}" m --observe
  e2e_metric "${name}_closed_form" "${expected}" m --observe
  e2e_assert_eq "${name}_requested" "${asked}" "${mu}"
  e2e_assert_eq "${name}_least" "${least}" "${solved}"
  e2e_assert_eq "${name}_most" "${most}" "${solved}"
  e2e_assert_json "${name}_source" /result/scene/ground/decided_by "${source}"
  # Only the distance law may go red under the plant. Check its physical cause as well.
  if e2e_plant floor-priority; then
    e2e_assert_close "${name}_old_distance" "${distance}" 0.2038735983690112 rel 0.02 m
  fi
  e2e_assert_close "${name}_distance:floor-priority" "${distance}" "${expected}" rel 0.02 m
}

if [ -z "${E2E_PLANT_FAILURE:-}" ] || e2e_plant floor-priority; then
  e2e_step friction "The sliding box stops at v squared over twice mu g on two added floors"
  cp "${E2E_REPO_ROOT}/crates/frob-verbs/tests/fixtures/slider.xml" .
  slide ice 0.2
  slide smooth 0.4
  if e2e_plant floor-priority; then
    exit 0
  fi
  if [ -n "${referee_mcp}" ]; then
    digest="$(e2e_get /result/final_state_digest)"
    record_load smooth_mcp
    e2e_assert_file smooth_mcp_input slider.xml
    request='{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"sim_run","arguments":{"design":"slider.xml","tier":"referee","scene":"flat:0.4","hold":"home","seconds":"1.5","idempotency_key":"mcp-smooth"}}}'
    e2e_cmd --name smooth_mcp -- env "FROB_STORE=${E2E_WORK_DIR}/mcp.db" "${referee_mcp}" --stdio-once "${request}"
    e2e_assert_json mcp_ok /result/isError false
    e2e_assert_json mcp_solved /result/structuredContent/result/scene/ground/solved_friction/least 0.4
    e2e_assert_json mcp_most /result/structuredContent/result/scene/ground/solved_friction/most 0.4
    e2e_assert_json mcp_source /result/structuredContent/result/scene/ground/decided_by floor
    e2e_assert_json mcp_digest /result/structuredContent/result/final_state_digest "${digest}"
  fi
  sed 's/<geom /<geom priority="2" friction="0.5 0.005 0.0001" /' slider.xml > rubber.xml
  record_load rubber
  e2e_assert_file rubber_input rubber.xml
  e2e_cmd --name rubber -- env "FROB_STORE=${E2E_WORK_DIR}/slides.db" \
    "${FROB_BIN}" sim run rubber.xml --scene flat --hold home --seconds 0.1 --tier referee --key rubber --no-daemon
  e2e_assert_eq rubber_notice "$(tail -n 1 "${E2E_LAST_STDOUT}")" \
    "Requested floor friction 0.8. Contacts used 0.5 (robot)."
  # A named contact profile is solved with and named (RC2-12). round-pgs-noslip passes the
  # stopping law as well, so the box still stops at v squared over twice mu g.
  record_load smooth_pgs
  e2e_cmd --name smooth_pgs -- env "FROB_STORE=${E2E_WORK_DIR}/slides.db" \
    "${FROB_BIN}" sim run slider.xml --scene flat:0.4 --hold home --seconds 1.5 \
    --tier referee --contact-profile round-pgs-noslip --key smooth_pgs --json --no-daemon
  e2e_assert_json smooth_pgs_profile /result/scene/contact_profile/name round-pgs-noslip
  e2e_assert_close smooth_pgs_distance "$(e2e_get /result/scene/base/displacement_xy_m)" \
    "$(python3 -c 'print(2.0**2 / (2 * 0.4 * 9.81))')" rel 0.02 m
fi

e2e_step g1 "The G1 stands on a flat floor for 2 s"
e2e_assert_file g1_input "${ASSETS}/g1.urdf"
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
e2e_assert_file mjcf_input quadruped12.xml
e2e_assert_file urdf_input quadruped12.urdf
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

meter_rows() {
  local db="$1"
  if [ ! -f "${db}" ]; then
    printf '0\n'
    return 0
  fi
  python3 - "${db}" <<'PY'
import pathlib, sqlite3, sys
p = pathlib.Path(sys.argv[1]).absolute()
con = sqlite3.connect(p.as_uri() + "?mode=ro", uri=True)
has_tbl = con.execute(
    "select 1 from sqlite_master where type='table' and name='scenarios'"
).fetchone()
if not has_tbl:
    print(0)
else:
    n = con.execute(
        "select count(*) from scenarios where name like 'frob/v0/envelope_meter/%'"
    ).fetchone()[0]
    print(int(n))
con.close()
PY
}

refuse_clean() {
  local name="$1" code="$2" want_exit="$3" ledger="$4"
  shift 4
  local db="${E2E_WORK_DIR}/${ledger}"
  local before after got_code
  record_load "${name}"
  before="$(meter_rows "${db}")"
  e2e_expect_refusal "${code}" "${want_exit}" -- env "FROB_STORE=${db}" \
    "${FROB_BIN}" sim run "$@" --tier referee --json
  after="$(meter_rows "${db}")"
  got_code="$(e2e_get /refusal/code)"
  e2e_metric "${name}_meter_rows_before" "${before}" count --observe
  e2e_metric "${name}_meter_rows_after" "${after}" count --observe
  e2e_assert_eq "${name}_refusal_code" "${got_code}" "${code}"
  e2e_assert_eq "${name}_meter_rows_unchanged" "${after}" "${before}"
  e2e_assert_eq "${name}_no_ledger_created" "$([ ! -e "${db}" ] && printf true || printf false)" true
}

e2e_step refusals "What cannot run is refused by name and leaves no ledger or meter rows"
printf '<mujoco><worldbody>' > broken.xml
e2e_assert_file broken_input broken.xml
ln -s quadruped12.xml link.xml
refuse_clean broken_xml FROB-REF-802 3 c.db broken.xml --key refused
refuse_clean urdf_no_home FROB-REF-802 3 c.db quadruped12.urdf --key refused --hold home
refuse_clean symlink_escape FROB-REF-734 5 c.db link.xml --key refused
refuse_clean parent_escape FROB-REF-734 5 c.db ../quadruped12.xml --key refused
# g1 alone solves no contact, so a contact profile would change nothing (RC2-12).
refuse_clean g1_alone_profile FROB-REF-802 3 c.db g1 --contact-profile round-newton --key refused
# A refused request leaves its key free: the corrected one runs under the same key and settles 1 meter row.
before_corrected="$(meter_rows "${E2E_WORK_DIR}/c.db")"
sim refused c.db quadruped12.xml --hold home --seconds 0.1
after_corrected="$(meter_rows "${E2E_WORK_DIR}/c.db")"
e2e_metric refused_corrected_meter_rows_before "${before_corrected}" count --observe
e2e_metric refused_corrected_meter_rows_after "${after_corrected}" count --observe
e2e_assert_json refused_key_is_free /result/reproduced false
e2e_assert_eq refused_corrected_meter_row_settled "${after_corrected}" 1

e2e_step fixture_pose "The controller supplies the pose and a refused override leaves its key free"
fixture=(two-latch --task two-latch --controller fixture:latch-in-law --key fixture-pose)
refuse_clean fixture_home FROB-REF-802 3 fixture.db "${fixture[@]}" --hold home
e2e_assert_json fixture_home_pointer /refusal/pointer /hold
e2e_assert_json fixture_home_observed /refusal/observed home
refuse_clean fixture_joint FROB-REF-802 3 fixture.db "${fixture[@]}" --hold hip=0.1
e2e_assert_json fixture_joint_pointer /refusal/pointer /hold
e2e_assert_json fixture_joint_observed /refusal/observed hip=0.1
# The fixture brings its own world, which the contact profiles do not apply to (RC2-12).
refuse_clean fixture_profile FROB-REF-802 3 fixture.db "${fixture[@]}" --contact-profile round-newton
e2e_assert_json fixture_profile_pointer /refusal/pointer /contact_profile

fixture_db="${E2E_WORK_DIR}/fixture.db"
e2e_cmd --name fixture_corrected -- env "FROB_STORE=${fixture_db}" \
  "${FROB_BIN}" sim run "${fixture[@]}" --tier referee --json
e2e_assert_json fixture_real_verdict /result/verdict/outcome satisfied
e2e_assert_json fixture_steps /result/steps 1
e2e_assert_json fixture_fresh /result/reproduced false
e2e_assert_eq fixture_meter_settled "$(meter_rows "${fixture_db}")" 1
fixture_run="$(e2e_get /result/run)"
fixture_digest="$(e2e_get /result/final_state_digest)"
e2e_cmd --name fixture_replay -- env "FROB_STORE=${fixture_db}" \
  "${FROB_BIN}" sim run "${fixture[@]}" --tier referee --json
e2e_assert_json fixture_key_replayed /idempotent_replay true
e2e_assert_json fixture_same_run /result/run "${fixture_run}"
e2e_assert_json fixture_same_digest /result/final_state_digest "${fixture_digest}"
e2e_assert_eq fixture_replay_not_charged "$(meter_rows "${fixture_db}")" 1
