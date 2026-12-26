#!/usr/bin/env bash
# e2e: bead=RC2-10 milestone=M1 labels=m1,referee,design,verb:design.new,verb:design.edit,verb:design.view,verb:design.import,verb:design.diff,verb:design.templates gates= seed=0 timeout_s=1500 needs=cpu plants=nc-2875,nc-2876,nc-2877
# Use prebuilt referee CLI + MCP binaries. The three controls need a second
# debug-assertions CLI with frob-verbs/planted, named by FROB_DESIGN_MUTANT.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script design_document --verify-plants "$@"
fi
# lib.sh can bootstrap the runner in other lanes. This script builds nothing.
if [[ "${1:-}" != --dry-run ]]; then
  if [[ ! -x "${FROB_BIN:-}" ]]; then
    echo "Set FROB_BIN to the prebuilt referee CLI." >&2
    exit 77
  fi
  if [[ -z "${FROB_E2E_TOOL:-}" ]]; then
    for driver in "${FROB_BIN%/*}/frob-e2e" "$E2E_REPO_ROOT/target/release/frob-e2e" "$E2E_REPO_ROOT/target/debug/frob-e2e"; do
      if [[ -x "$driver" ]]; then export FROB_E2E_TOOL="$driver"; break; fi
    done
  fi
  if [[ ! -x "${FROB_E2E_TOOL:-}" || ! -x "${FROB_BIN:-}" ]]; then
    echo "Set FROB_E2E_TOOL and FROB_BIN to prebuilt binaries." >&2
    exit 77
  fi
  export FROB_MCP_BIN="${FROB_MCP_BIN:-${FROB_BIN%/*}/frob-mcp}"
fi
e2e_init design_document RC2-10 "$@"
cd "$E2E_WORK_DIR" || exit 1
export FROB_STORE="$E2E_WORK_DIR/cli.db"

observe() {
  e2e_metric "$1_load_average" "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
}

# Each positive answer needs an object. Comparing two missing values cannot
# establish either surface parity or a successful round trip.
check_json() {
  local verdict
  verdict="$(jq -r "if ($2) then \"yes\" else \"no\" end" "$E2E_LAST_STDOUT")"
  e2e_assert_eq "$1" "$verdict" yes
}

cli() {
  local name="$1"
  shift
  observe "$name"
  e2e_cmd --name "$name" -- "$FROB_BIN" "$@" --json --no-daemon
  check_json "${name}_answer" '.ok == true and (.result|type=="object" and length>0)'
  if [[ "$1" == design ]]; then
    # e2e_cmd also records process wall time. STD-E2E observes the 300 ms
    # objective and load on this host without turning timing into a gate.
    e2e_metric "${name}_handler_ms" "$(e2e_get /cost/wall_ms)" ms --observe
    e2e_metric "${name}_objective_ms" 300 ms --observe
  fi
  cp "$E2E_LAST_STDOUT" "$name.answer"
}

# Compare the complete result objects, including the authored bytes and loss
# report. File writes repeat only when the existing bytes are identical.
parity() {
  local label="$1" op="$2" rpc_args="$3" req
  req="$(jq -cn --arg name "design_$op" --argjson args "$rpc_args" \
    '{jsonrpc:"2.0",id:10,method:"tools/call",params:{name:$name,arguments:$args}}')"
  observe "mcp_$label"
  e2e_cmd --name "mcp_$label" -- env "FROB_STORE=$E2E_WORK_DIR/mcp.db" "$FROB_MCP_BIN" --stdio-once "$req"
  e2e_assert_json "${label}_rpc_ok" /result/isError false
  e2e_assert_eq "${label}_both_surfaces" \
    "$(jq -r --slurpfile cli "$label.answer" '.result.structuredContent.result == $cli[0].result and ($cli[0].result|type=="object")' "$E2E_LAST_STDOUT")" true
}

stand() {
  local name="$1" file="$2" identity="$3" mass="$4"
  shift 4
  e2e_assert_file "${name}_input" "$file"
  cli "$name" sim run "$file" --seconds 2 --tier referee --key "$name" "$@"
  e2e_assert_json "${name}_identity" /result/scene/design_document/design_id "$identity"
  e2e_assert_close "${name}_mass" "$(e2e_get /result/scene/mass_kg)" "$mass" abs 0.000000000001 kg
  check_json "${name}_two_seconds" '.result.sim_seconds|length==2 and .[1]>0 and .[0]==2*.[1]'
  e2e_assert_close "${name}_support" "$(e2e_get /result/scene/support/share_of_weight)" 1 abs 0.01
  e2e_assert_close "${name}_rise" "$(e2e_get /result/scene/base/rise_m)" 0 abs 0.02 m
  e2e_assert_close "${name}_tilt" "$(e2e_get /result/scene/base/tilt_change_deg)" 0 abs 5 deg
  check_json "${name}_actual_run" '.result | .steps>0 and .scene.contacts.end>0 and (.final_state_digest|test("^[0-9a-f]{64}$"))'
  e2e_metric "${name}_mass_kg" "$(e2e_get /result/scene/mass_kg)" kg --observe
}

# The very same checks run normally and on a single active mutant. The
# latter accepts both possible exits at transport level so the *semantic*
# assertion, named for that control, is what catches it. A refusal that is
# due has to be announced to the harness, which fails every other one.
control() {
  local nc="$1" radius="$2"
  local -a driver=("$FROB_BIN")
  if e2e_plant "$nc"; then
    : "${FROB_DESIGN_MUTANT:?supply the planted referee CLI}"
    driver=(env "FROB_PLANTED=frob-design/$nc" "$FROB_DESIGN_MUTANT")
  fi
  observe "$nc"
  if [[ "$nc" == nc-2875 ]] && ! e2e_plant "$nc"; then
    e2e_expect_refusal FROB-REF-111 3 -- "${driver[@]}" design new cart \
      --set "wheel_radius=$radius" --out "$nc.fbot" --json --no-daemon
  else
    e2e_cmd --name "$nc" --expect-exit 0,3 -- "${driver[@]}" design new cart \
      --set "wheel_radius=$radius" --out "$nc.fbot" --json --no-daemon
  fi
  case "$nc" in
    nc-2875)
      check_json "${nc}_reject_75_metres" '.ok == false and .refusal.code == "FROB-REF-111"'
      e2e_assert_eq "${nc}_exit" "$E2E_LAST_EXIT" 3 ;;
    nc-2876)
      # m/3 (b^2+c^2) = 5/3 (.1^2+.04^2) on the 400 x 200 x 80 mm box.
      check_json "${nc}_tensor" '.ok and (.result.measures.chassis_inertia_kg_m2|length==6)'
      e2e_assert_close "${nc}_hand_xx" "$(e2e_get /result/measures/chassis_inertia_kg_m2/0)" 0.019333333333333334 abs 0.000000000001
      e2e_assert_close "${nc}_hand_yy" "$(e2e_get /result/measures/chassis_inertia_kg_m2/1)" 0.06933333333333334 abs 0.000000000001 ;;
    nc-2877)
      check_json "${nc}_accept_rounded_geometry" '.ok and (.result.design_id|type=="string")'
      e2e_assert_eq "${nc}_exit" "$E2E_LAST_EXIT" 0 ;;
  esac
}

e2e_step controls "Check dimensional range, hand inertia and contact edge guards"
for defect in nc-2875 nc-2876 nc-2877; do
  if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant "$defect"; then
    if [[ "$defect" == nc-2875 ]]; then control "$defect" 75m; else control "$defect" 60mm; fi
    if e2e_plant "$defect"; then exit 0; fi
  fi
done
if [[ ! -x "$FROB_MCP_BIN" ]]; then
  e2e_skip "Needs a prebuilt referee FROB_MCP_BIN for design surface parity"
  exit 77
fi

e2e_step templates "Create, edit, invert, diff, draw and simulate all three templates"
cli catalogue design templates
check_json leg_servo_constants '.result.templates[]|select(.name=="legged")|.position_servo=={"kp_nm_per_rad":240,"kv_nm_s_per_rad":6,"torque_limit_nm":null}'
check_json parameter_descriptors '(.result.templates|map(.name)|sort)==["balancer","cart","legged"] and all(.result.templates[]; (.parameters|length>0) and all(.parameters[];has("unit") and has("range") and has("default")))'
parity catalogue templates '{}'
for f in cart balancer legged; do
  cli "new_$f" design new "$f" --out "$f.fbot"
  e2e_assert_file "${f}_document" "$f.fbot"
  check_json "${f}_identity" '.result | (.design_id|test("^d:[0-9a-f]{64}$")) and (.contacts|length>0) and (.contacts_guessed==false)'
  original="$(e2e_get /result/design_id)"
  mass="$(e2e_get /result/measures/mass_kg)"
  cli "size_$f" sim estimate "$f.fbot" --tier referee --seconds 2 --worlds 1
  e2e_assert_json "${f}_estimate_identity" /result/design_id "$original"
  check_json "${f}_size" '.result | .memory.per_world_bytes>0 and (.time.hi_s>=.time.lo_s) and (.time.lo_s>0)'
  cli "edit_$f" design edit "$f.fbot" --set rated_payload=4kg --out "$f-loaded.fbot"
  e2e_assert_json "${f}_old_id" /result/parent_id "$original"
  e2e_assert_json "${f}_old_value" /result/changes/0/before "0 kg"
  e2e_assert_json "${f}_new_value" /result/changes/0/after "4 kg"
  cli "diff_$f" design diff "$f.fbot" "$f-loaded.fbot"
  check_json "${f}_derived_mass" '.result | .changes[0].field=="rated_payload" and any(.derived[]; .field=="mass_kg" and ((.after-.before-4)|fabs)<1e-10)'
  cli "view_$f" design view "$f.fbot"
  check_json "${f}_projections" '.result.text|startswith("<svg") and contains("SIDE") and contains("TOP") and (contains("NaN")|not)'
  cli "undo_$f" design edit "$f-loaded.fbot" --set rated_payload=0g --out "$f-back.fbot"
  e2e_assert_json "${f}_inverse_id" /result/design_id "$original"
  e2e_assert_eq "${f}_inverse_bytes" "$(cmp -s "$f.fbot" "$f-back.fbot" && echo equal || echo different)" equal
  stand "run_$f" "$f.fbot" "$original" "$mass"
done
parity new_cart new '{"template":"cart","out":"cart.fbot"}'
parity edit_cart edit '{"design":"cart.fbot","set":["rated_payload=4kg"],"out":"cart-loaded.fbot"}'
parity diff_cart diff '{"baseline":"cart.fbot","candidate":"cart-loaded.fbot"}'
parity view_cart view '{"design":"cart.fbot"}'

e2e_step identities "Exact quantities, migration, file edits and named refusals"
cli millimetres design new cart --set wheel_radius=75mm --out cart75.fbot
cart75="$(e2e_get /result/design_id)"
cli metres design new cart --set wheel_radius=0.075m --out equivalent.fbot
e2e_assert_json equivalent_units /result/design_id "$cart75"
cli micrometre design edit cart75.fbot --set wheel_radius=75001um --out precise.fbot
e2e_assert_eq distinct_micrometre "$(jq -r --arg orig "$cart75" '.result.design_id!=$orig' "$E2E_LAST_STDOUT")" true
cli json_view design view cart75.fbot --as json
e2e_assert_eq canonical_view "$(e2e_get /result/text)" "$(cat cart75.fbot)"
printf 'name = "old"\nfamily = "cart-2wd"\nwheel_radius = 75 mm\n' > legacy.fbot
cli migrated design view legacy.fbot --as json
check_json assumptions_stated '(.result.assumptions|length>1) and (.result.text|fromjson|.use.params.wheel_radius=="0.075 m")'
observe refusals
e2e_expect_refusal FROB-REF-724 5 -- "$FROB_BIN" design view cart.fbot --as sexpr --json --no-daemon
e2e_expect_refusal FROB-REF-102 3 -- "$FROB_BIN" design new cart --set wheel_radius=75kg --out bad.fbot --json --no-daemon
e2e_expect_refusal FROB-REF-103 3 -- "$FROB_BIN" design edit cart.fbot --set wheel_radus=75mm --out bad.fbot --json --no-daemon
e2e_expect_refusal FROB-REF-111 3 -- "$FROB_BIN" design edit cart.fbot --set wheelbase=80mm --out bad.fbot --json --no-daemon
e2e_expect_refusal FROB-REF-734 5 -- "$FROB_BIN" design new cart --out ../escape.fbot --json --no-daemon
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" design new legged --out cart.fbot --json --no-daemon
e2e_assert_eq refusal_wrote_nothing "$([[ ! -e bad.fbot ]] && echo clean || echo leaked)" clean
e2e_assert_eq previous_file_intact "$(cmp -s cart.fbot cart-back.fbot && echo equal || echo changed)" equal

e2e_step contact "Two driven wheels and two trailing casters, then the paired sill task"
cli casters design new cart --set rear_left=caster --set rear_right=caster --set caster_trail=60mm --out casters.fbot
check_json only_drives_in_table '(.result.contacts|map(.link)|sort)==["front_left","front_right"]'
stand run_casters casters.fbot "$(e2e_get /result/design_id)" 5.82
cli threshold eval compare cart-loaded.fbot cart75.fbot --task sill-crossing --worlds 2 --run-seed 1 --tier referee --key sill
e2e_assert_json paired_outcome /result/outcome completed
e2e_assert_json worlds_run /result/worlds_run 2
e2e_assert_json candidate_document /result/candidate/design_document/design_id "$cart75"
e2e_assert_json baseline_document /result/baseline/design_document/design_id "$(jq -r .result.design_id edit_cart.answer)"
e2e_assert_close mission_first_arm_kg "$(e2e_get /result/baseline/mass_kg)" 5.8 abs 0.000000000001 kg
e2e_assert_close mission_second_arm_kg "$(e2e_get /result/candidate/mass_kg)" 5.8 abs 0.000000000001 kg
check_json two_real_pairs '.result|(.rows|length==2) and .baseline.counts.unknown==0 and .candidate.counts.unknown==0 and (.digest|length>0)'

e2e_step imported "An included MJCF with a floor, an embedded source, and a URDF"
assets="$E2E_REPO_ROOT/crates/frob-fsim/assets"
cp "$assets/quadruped12.xml" "$assets/quadruped12.urdf" .
cli ingest design import quadruped12.xml --out quad.fbot
qid="$(e2e_get /result/design_id)"
qmass="$(e2e_get /result/measures/mass_kg)"
check_json only_file_loss 'all(.result.loss[]; (test("^(cone|profile)-override ")|not))'
check_json floor_disclosed '.result|.contacts_guessed and (.contacts|length==4) and any(.loss[];contains("floor")) and (.document.import.source_digest|length==64)'
parity ingest import '{"source":"quadruped12.xml","out":"quad.fbot"}'
cli estimate_direct sim estimate quadruped12.xml --tier referee
e2e_assert_json estimate_source_id /result/design_id "$qid"
estimate_key="$(e2e_get /result/fingerprint)"
cli estimate_document sim estimate quad.fbot --tier referee
e2e_assert_json estimate_document_id /result/design_id "$qid"
e2e_assert_json estimate_same_request /result/fingerprint "$estimate_key"
cli robot_view design view quad.fbot
e2e_assert_json imported_view_id /result/design_id "$qid"
check_json robot_views '.result.text|contains("TOP") and contains("SIDE")'
# An older loader's report remains part of the authored bytes. A reader
# must report its own findings separately and keep the document usable.
jq -c '.import.loss=["older importer report"]' quad.fbot > historical.fbot
cli historical_loss design view historical.fbot --as json
check_json original_and_current_loss '.result | .loss==["older importer report"] and (.text|fromjson|.import.loss==["older importer report"]) and any(.current_loss[];contains("floor"))'
e2e_assert_eq report_matches_source "$(jq -c .result.current_loss historical_loss.answer)" "$(jq -c .result.loss ingest.answer)"
cli tweak design edit quad.fbot --set control_period=15ms --out faster.fbot
e2e_assert_json original_period /result/changes/0/before "0.02 s"
cli robot_diff design diff quadruped12.xml faster.fbot
e2e_assert_json direct_import_id /result/baseline/design_id "$qid"
e2e_assert_json changed_period /result/changes/0/after "0.015 s"
cli restore_period design edit faster.fbot --set control_period=20ms --out restored.fbot
e2e_assert_json restored_import /result/design_id "$qid"
check_json empty_edits '.result.document.import.edits=={}'
cli corrected design edit quad.fbot --set contact.FL_calf_link=none --out corrected.fbot
check_json corrected_contacts '(.result.contacts|length==3) and all(.result.contacts[]; .link!="FL_calf_link")'
e2e_expect_refusal FROB-REF-103 3 -- "$FROB_BIN" design edit quad.fbot --set thigh=14cm --out rejected.fbot --json --no-daemon
stand own_world quad.fbot "$qid" "$qmass" --hold home
check_json no_added_floor '.result.scene|.ground==null and .design_document.contacts_guessed'
own_digest="$(e2e_get /result/final_state_digest)"
stand direct_xml quadruped12.xml "$qid" "$qmass" --hold home
e2e_assert_json same_source_motion /result/final_state_digest "$own_digest"
stand replaced_world quad.fbot "$qid" "$qmass" --scene flat --hold home
check_json one_named_floor '.result.scene.ground.friction==0.8 and any(.result.scene.design_document.loss[];contains("floor"))'
printf '<mujoco><include file="quadruped12.xml"/></mujoco>\n' > included.xml
cli expanded design import included.xml --out expanded.fbot
check_json self_contained '.result.document.import.source|contains("<worldbody") and (contains("<include")|not)'
cli urdf design import quadruped12.urdf --out other.fbot
e2e_assert_json format_urdf /result/document/import/format urdf
uid="$(e2e_get /result/design_id)"
cli urdf_view design view quadruped12.urdf --as json
e2e_assert_json urdf_direct /result/design_id "$uid"
check_json effort_limited_feet '.result|.contacts_guessed and (.contacts|length==4) and all(.contacts[];.kind=="foot")'

e2e_step profiles "Keep the robot fixed while changing the contact solver"
for solver in round-newton round-pgs-noslip-stiff; do
  for kind in xml urdf; do
    if [[ "$kind" == xml ]]; then
      saved_robot=quad.fbot
      source_id="$qid"
    else
      saved_robot=other.fbot
      source_id="$uid"
    fi
    trial="${kind}_${solver//-/_}"
    cli "$trial" sim run "quadruped12.$kind" --tier referee --seconds 0.01 --contact-profile "$solver" --key "$trial"
    e2e_assert_json "${trial}_profile" /result/scene/contact_profile/name "$solver"
    e2e_assert_json "${trial}_raw_id" /result/scene/design_document/design_id "$source_id"
    check_json "${trial}_digest" '.result.scene.contact_profile.digest|test("^[a-f0-9]{64}$")'
    profile_digest="$(e2e_get /result/scene/contact_profile/digest)"
    ending="$(e2e_get /result/final_state_digest)"
    cli "${trial}_file" sim run "$saved_robot" --tier referee --seconds 0.01 --contact-profile "$solver" --key "${trial}_file"
    e2e_assert_json "${trial}_saved_id" /result/scene/design_document/design_id "$source_id"
    e2e_assert_json "${trial}_saved_profile" /result/scene/contact_profile/name "$solver"
    e2e_assert_json "${trial}_saved_digest" /result/scene/contact_profile/digest "$profile_digest"
    e2e_assert_json "${trial}_motion" /result/final_state_digest "$ending"
    if [[ "$solver" == round-pgs-noslip-stiff && "$kind" == xml ]]; then
      check_json runtime_override_reported 'any(.result.import_loss[]; .kind=="profile-override")'
    fi
  done
done
for kind in xml urdf; do
  e2e_assert_eq "${kind}_different_run" "$(jq -rs '.[0].result.run != .[1].result.run and (.[0].result.scene.contact_profile.digest != .[1].result.scene.contact_profile.digest)' "${kind}_round_newton.answer" "${kind}_round_pgs_noslip_stiff.answer")" true
done
printf '<mujoco><asset><mesh name="foot" file="missing.obj"/></asset></mujoco>\n' > missing.xml
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" design import missing.xml --out missing.fbot --json --no-daemon
e2e_assert_json missing_mesh /refusal/code FROB-REF-802
check_json mesh_named '.refusal|tostring|contains("missing.obj")'

e2e_step portable "Save a mesh robot and an edit in directories without the source tree"
mkdir -p author/parts saved revised damaged/blobs damaged/parts incomplete linked
cat > author/parts/corner.obj <<'OBJ'
v 0 0 0
v .1 0 0
v 0 .2 0
v 0 0 .3
f 1 3 2
f 1 2 4
f 1 4 3
f 2 3 4
OBJ
cat > author/footer.urdf <<'URDF'
<robot name="footer">
  <mujoco><compiler meshdir="parts"/></mujoco>
  <link name="base">
    <inertial><origin xyz=".025 .05 .075"/><mass value="2"/>
      <inertia ixx=".01" iyy=".01" izz=".01" ixy="0" ixz="0" iyz="0"/></inertial>
    <collision><geometry><mesh filename="corner.obj"/></geometry></collision>
  </link>
</robot>
URDF
cli portable_import design import author/footer.urdf --out saved/footer.fbot
mesh_id="$(e2e_get /result/design_id)"
check_json mesh_digest_and_loss '.result|(.document.import.meshes["parts/corner.obj"]|test("^[a-f0-9]{64}$")) and any(.loss[];contains("convex hull") and contains("parts/corner.obj"))'
blob="$(jq -r '.result.document.import.meshes["parts/corner.obj"]' "$E2E_LAST_STDOUT")"
e2e_assert_file mesh_published "saved/blobs/$blob"
e2e_cmd --name mesh_unchanged -- cmp author/parts/corner.obj "saved/blobs/$blob"
parity portable_import import '{"source":"author/footer.urdf","out":"saved/footer.fbot"}'
cli portable_view design view saved/footer.fbot --as json
e2e_assert_json moved_mesh_identity /result/design_id "$mesh_id"
cli portable_edit design edit saved/footer.fbot --set control_period=10ms --out revised/footer.fbot
edit_id="$(e2e_get /result/design_id)"
e2e_assert_file edited_blob "revised/blobs/$blob"
e2e_cmd --name edit_kept_bytes -- cmp author/parts/corner.obj "revised/blobs/$blob"
cli revised_view design view revised/footer.fbot --as svg
e2e_assert_json moved_edit_identity /result/design_id "$edit_id"
cli raw_mesh sim run author/footer.urdf --seconds 0.01 --scene flat --tier referee --key raw_mesh
mesh_end="$(e2e_get /result/final_state_digest)"
check_json mesh_completed '.result|.outcome=="completed" and .steps==5 and (.final_state_digest|test("^[a-f0-9]{64}$"))'
cli saved_mesh sim run saved/footer.fbot --seconds 0.01 --scene flat --tier referee --key saved_mesh
e2e_assert_json same_mesh_motion /result/final_state_digest "$mesh_end"
e2e_assert_json run_uses_imported_document /result/scene/design_document/design_id "$mesh_id"

# A valid raw path cannot mask an inconsistent or linked blob. Leave the
# valid document and its published bytes intact in the original directory.
cp saved/footer.fbot incomplete/
cp saved/footer.fbot damaged/
cp author/parts/corner.obj damaged/parts/
printf '%s\n' 'changed mesh' > "damaged/blobs/$blob"
for folder in incomplete damaged; do
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" design view "$folder/footer.fbot" --json --no-daemon
  e2e_assert_json "${folder}_refuses" /refusal/code FROB-REF-802
  check_json "${folder}_names_mesh" '.refusal|tostring|contains("parts/corner.obj")'
done
ln -s ../saved/blobs linked/blobs
e2e_expect_refusal FROB-REF-734 5 -- "$FROB_BIN" design import author/footer.urdf --out linked/footer.fbot --json --no-daemon
e2e_assert_json linked_blob_dir_refused /refusal/code FROB-REF-734
e2e_assert_json linked_blob_write /refusal/observed symlink-in-write-path
e2e_assert_eq linked_output_absent "$(test ! -e linked/footer.fbot && echo yes || echo no)" yes
