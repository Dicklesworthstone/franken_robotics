#!/usr/bin/env bash
# e2e: bead=RC2-14 milestone=M1 labels=m1,referee,control,verb:control.synth,verb:sim.run gates= seed=0 timeout_s=3600 needs=cpu plants=nc-2883,nc-2884,nc-2885
# Builds nothing. FROB_BIN and FROB_MCP_BIN are an optimised CLI and MCP server with `referee`, FROB_BASELINE_SURVEY is
# the example `baseline_survey` of frob-verbs. The three controls need FROB_SYNTH_MUTANT, a CLI with debug
# assertions, `referee` and `frob-verbs/planted`.
# FROB_SYNTH_PARTS picks parts of the run, from: robots drive limits templates stairs survey. Without it all of them run.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script control_synth --verify-plants "$@"
fi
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
  if [[ ! -x "${FROB_E2E_TOOL:-}" ]]; then
    echo "Set FROB_E2E_TOOL to the prebuilt log tool." >&2
    exit 77
  fi
  export FROB_MCP_BIN="${FROB_MCP_BIN:-${FROB_BIN%/*}/frob-mcp}"
fi
e2e_init control_synth RC2-14 "$@"
if [[ "${E2E_DRY_RUN:-0}" == 1 ]]; then
  printf '[dry-run] %s.sh\n' "$E2E_SCRIPT"
  exit 77
fi
cd "$E2E_WORK_DIR" || exit 1
export FROB_STORE="$E2E_WORK_DIR/cli.db"
parts=" ${FROB_SYNTH_PARTS:-robots drive limits templates stairs survey} "

load() {
  e2e_metric "$1_load_average" "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
}

yes_if() {
  e2e_assert_eq "$1" "$(jq -r "if ($2) then \"yes\" else \"no\" end" "$E2E_LAST_STDOUT")" yes
}

# design NAME FAMILY [field=value ...]
design() {
  local name="$1" family="$2" edit
  shift 2
  local -a sets=()
  for edit in "$@"; do sets+=(--set "$edit"); done
  e2e_cmd --name "new_$name" -- "$FROB_BIN" design new "$family" ${sets[@]+"${sets[@]}"} --out "$name.fbot" --json --no-daemon
}

# synth NAME FILE [arguments]: 0 for a controller that works, 2 for an answer that says why there is none.
synth() {
  local name="$1" file="$2"
  shift 2
  load "$name"
  e2e_cmd --name "$name" --expect-exit 0,2 -- "$FROB_BIN" control synth "$file" "$@" --key "e2e-$name" --json --no-daemon
  yes_if "${name}_answer" '.ok == true and (.result.outcome|IN("ok","synthesized-failed","not-synthesizable"))
    and .result.note == "a failure under the baseline is not a verdict on the design" and .result.status == "completed"'
  e2e_assert_eq "${name}_exit" "$E2E_LAST_EXIT" "$(jq -r 'if .result.outcome=="ok" then 0 else 2 end' "$E2E_LAST_STDOUT")"
  e2e_metric "${name}_synthesis" "$(e2e_get /result/synthesis_s)" s --observe
  e2e_metric "${name}_wall" "$(e2e_get /result/wall_s)" s --observe
  cp "$E2E_LAST_STDOUT" "$name.answer"
}

# The controller works, and the drive that shows it came to rest at its end.
works() {
  local name="$1" class="$2"
  e2e_assert_eq "${name}_outcome" "$(jq -r .result.outcome "$name.answer")" ok
  e2e_assert_eq "${name}_class" "$(jq -r .result.class "$name.answer")" "$class"
  e2e_assert_eq "${name}_id" "$(jq -r '.result.controller_id|test("^c:[0-9a-f]{64}$")' "$name.answer")" true
  e2e_assert_eq "${name}_arrived" "$(jq -r '.result.trial|.arrived and (.fell|not)' "$name.answer")" true
  e2e_metric "${name}_mean_error" "$(jq -r .result.trial.mean_error_m "$name.answer")" m --observe
  e2e_metric "${name}_end_error" "$(jq -r .result.trial.end_error_m "$name.answer")" m --observe
  e2e_metric "${name}_worst_tilt" "$(jq -r .result.trial.worst_tilt_rad "$name.answer")" rad --observe
}

# The same assertions on the sound program and on one with a single defect.
control() {
  local nc="$1" file="$2"
  local -a driver=("$FROB_BIN")
  if e2e_plant "$nc"; then
    : "${FROB_SYNTH_MUTANT:?supply the planted referee CLI}"
    driver=(env "FROB_PLANTED=frob-control/$nc" "$FROB_SYNTH_MUTANT")
  fi
  e2e_cmd --name "$nc" --expect-exit 0,2 -- "${driver[@]}" control synth "$file" --limits skip --key "e2e-$nc" --json --no-daemon
  yes_if "${nc}_answer" '.ok == true and (.result.trial|type=="object")'
  e2e_assert_eq "${nc}_fell" "$(jq -r .result.trial.fell "$E2E_LAST_STDOUT")" false
  e2e_assert_num "${nc}_end_error" "$(e2e_get /result/trial/end_error_m)" "<" 0.01 m
}

# On level ground a cart stays on its line whatever it does about an error. Rough ground pushes it off, and steering the
# wrong way then takes it further away.
steered() {
  local nc="$1" file="$2"
  local -a driver=("$FROB_BIN")
  if e2e_plant "$nc"; then driver=(env "FROB_PLANTED=frob-control/$nc" "${FROB_SYNTH_MUTANT:?supply the planted referee CLI}"); fi
  e2e_cmd --name "${nc}_ground" -- "$FROB_BIN" scene gen --family rough --set rms=8mm --set length=8m --seed 3 --out rough.fscene --key "e2e-ground-$nc" --json --no-daemon
  e2e_cmd --name "$nc" -- "${driver[@]}" sim run "$file" --scene rough.fscene --tier referee --controller auto --seconds 20 --key "e2e-$nc" --json --no-daemon
  e2e_assert_eq "${nc}_fell" "$(e2e_get /result/scene/drive/fell)" false
  e2e_assert_num "${nc}_most_error" "$(e2e_get /result/scene/drive/most_error_m)" "<" 0.05 m
}

e2e_step controls "One drive each, on which a controller without its feedback fails"
design two balancer
design cart4 cart rear_left=driven rear_right=driven
for defect in nc-2883:two nc-2884:two nc-2885:cart4; do
  if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant "${defect%:*}"; then
    if [[ "$defect" == nc-2885:* ]]; then
      steered "${defect%:*}" "${defect#*:}.fbot"
    else
      control "${defect%:*}" "${defect#*:}.fbot"
    fi
    if e2e_plant "${defect%:*}"; then exit 0; fi
  fi
done
if [[ ! -x "$FROB_MCP_BIN" || ! -x "${FROB_BASELINE_SURVEY:-}" ]]; then
  e2e_skip "Needs a prebuilt referee FROB_MCP_BIN and FROB_BASELINE_SURVEY"
  exit 77
fi

if [[ "$parts" == *" robots "* ]]; then
  e2e_step robots "Every template and an imported robot get a controller of their class that works"
  design cartc cart rear_left=caster rear_right=caster
  design fixed cart
  for legs in 4 6 8; do design "legs$legs" legged "legs=$legs"; done
  # The servos of the file (kp 100, kv 3) are too soft for this baseline: the robot does not come to rest at the end of its
  # drive. Its answer has to say so or be a controller that works. With twice the stiffness it has to work.
  soft="$E2E_REPO_ROOT/crates/frob-fsim/assets/quadruped12.xml"
  sed -e 's/kp="100"/kp="200"/g' -e 's/kv="3"/kv="6"/g' "$soft" > quadruped12.xml
  e2e_assert_eq stiffer_servos "$(grep -c 'kp="200" kv="6"' quadruped12.xml)" 12
  cp "$soft" quadruped_soft.xml
  synth quadruped_soft quadruped_soft.xml --limits skip
  e2e_metric quadruped_soft_works "$(jq -r 'if .result.outcome == "ok" then 1 else 0 end' quadruped_soft.answer)" bool --observe
  while read -r name file class; do
    synth "$name" "$file" --limits skip
    works "$name" "$class"
  done <<'ROBOTS'
cart4 cart4.fbot wheeled
cartc cartc.fbot wheeled
two two.fbot balancing
legs4 legs4.fbot legged
legs6 legs6.fbot legged
legs8 legs8.fbot legged
quadruped12 quadruped12.xml legged
ROBOTS
  e2e_assert_eq imported_timing "$(jq -r .result.timing.from quadruped12.answer)" default
  e2e_assert_eq designed_timing "$(jq -r .result.timing.from two.answer)" design
  e2e_assert_num riccati_residual "$(jq -r .result.controller.riccati_residual two.answer)" "<" 1e-9

  # Asked again: the same controller and the same drive, whatever the key and whichever surface.
  synth two_again two.fbot --limits skip
  e2e_assert_eq two_same_controller "$(jq -r .result.controller_id two_again.answer)" "$(jq -r .result.controller_id two.answer)"
  e2e_assert_eq two_same_result "$(jq -r .result.digest two_again.answer)" "$(jq -r .result.digest two.answer)"
  request="$(jq -cn '{jsonrpc:"2.0",id:14,method:"tools/call",params:{name:"control_synth",arguments:{design:"two.fbot",limits:"skip",idempotency_key:"e2e-mcp"}}}')"
  e2e_cmd --name mcp_two -- env "FROB_STORE=$E2E_WORK_DIR/mcp.db" "$FROB_MCP_BIN" --stdio-once "$request"
  e2e_assert_eq both_surfaces "$(jq -r --slurpfile cli two.answer '.result.structuredContent.result
    | del(.synthesis_s,.wall_s) == ($cli[0].result|del(.synthesis_s,.wall_s)) and (.digest|length==64)' "$E2E_LAST_STDOUT")" true

  # Two fixed wheels behind two driven ones: no wheel can steer it.
  synth fixed fixed.fbot
  e2e_assert_eq fixed_outcome "$(jq -c '[.result.outcome,.result.mode,.result.controller_id]' fixed.answer)" '["not-synthesizable","heading",null]'
  e2e_expect_refusal FROB-REF-421 3 -- "$FROB_BIN" control synth fixed.fbot --require --key e2e-require --json --no-daemon
  e2e_expect_refusal FROB-REF-734 5 -- "$FROB_BIN" control synth ../two.fbot --key e2e-outside --json --no-daemon
fi

# `sim run --controller auto` drives the robot with the same controller, and the ledger can repeat the drive.
if [[ "$parts" == *" drive "* ]]; then
  if [[ ! -f legs4.answer ]]; then
    echo "The part drive compares with the answers of the part robots." >&2
    exit 77
  fi
  e2e_step drive "A run drives the robot with the controller that control synth names, and replay repeats it"
  while read -r name file; do
    load "drive_$name"
    e2e_cmd --name "drive_$name" -- "$FROB_BIN" sim run "$file" --tier referee --controller auto --seconds 3 --key "e2e-drive-$name" --json --no-daemon
    yes_if "drive_${name}_answer" '.ok == true and .result.execution_authorized == false and .result.scene.controller.course == "ahead"'
    e2e_assert_eq "drive_${name}_controller" "$(e2e_get /result/scene/controller/id)" "$(jq -r .result.controller_id "$name.answer")"
    e2e_assert_eq "drive_${name}_fell" "$(e2e_get /result/scene/drive/fell)" false
    e2e_assert_num "drive_${name}_speed" "$(e2e_get /result/scene/controller/speed_m_s)" ">" 0 m/s
    # Under way, at least half as far as the usual speed goes in three seconds.
    e2e_assert_num "drive_${name}_share" "$(jq -r '.result.scene | .drive.gone_m / (3 * .controller.speed_m_s)' "$E2E_LAST_STDOUT")" ">" 0.5
    e2e_metric "drive_${name}_most_error" "$(e2e_get /result/scene/drive/most_error_m)" m --observe
    run="$(e2e_get /result/run)"
    digest="$(e2e_get /result/final_state_digest)"
    e2e_cmd --name "repeat_$name" -- "$FROB_BIN" sim replay --run "$run" --world 0 --key "e2e-repeat-$name" --json --no-daemon
    e2e_assert_eq "repeat_${name}_bitwise" "$(e2e_get /result/result)" Bitwise
    if [[ "$name" == two ]]; then
      e2e_cmd --name again_two -- "$FROB_BIN" sim run "$file" --tier referee --controller auto --seconds 3 --key e2e-again-two --json --no-daemon
      e2e_assert_eq again_two_run "$(e2e_get /result/run)" "$run"
      e2e_assert_eq again_two_state "$(e2e_get /result/final_state_digest)" "$digest"
      e2e_cmd --name page_two -- "$FROB_BIN" telemetry export-html "$run" --out two.html --json --no-daemon
      # A payload 20 mm ahead of the axle: with the controller it stands, by itself it falls.
      design load balancer rated_payload=1kg payload_x=20mm
      e2e_cmd --name held_load -- "$FROB_BIN" sim run load.fbot --tier referee --controller auto --seconds 3 --key e2e-held-load --json --no-daemon
      # The first link turns about the axle, so its height says nothing.
      e2e_assert_num held_load_stands "$(e2e_get /result/scene/base/tilt_change_deg)" "<" 12 degrees
      e2e_cmd --name loose_load -- "$FROB_BIN" sim run load.fbot --tier referee --seconds 3 --key e2e-loose-load --json --no-daemon
      e2e_assert_num loose_load_falls "$(e2e_get /result/scene/base/tilt_change_deg)" ">" 30 degrees
    fi
  done <<'DRIVES'
cart4 cart4.fbot
cartc cartc.fbot
two two.fbot
legs4 legs4.fbot
quadruped12 quadruped12.xml
DRIVES
  # One controller, made for the design as it is written, in 16 worlds with another mass, friction and push each.
  jq -n '{schema:"frob.task/1",execution_authorized:false,hardware_safety_signoff:false,sim_to_real_certified:false,
    randomization:{mass_scale:[0.8,1.2],friction_scale:[0.5,1],velocity_delta:[-0.05,0.05]}}' > draws.ftask
  e2e_cmd --name batch_two -- "$FROB_BIN" sim run two.fbot --tier batch-cpu --worlds 16 --workers 4 --task draws.ftask --controller auto --seconds 3 --seed 14 --key e2e-batch-two --json --no-daemon
  e2e_assert_eq batch_two_controller "$(e2e_get /result/batch/designs/0/controller/id)" "$(jq -r .result.controller_id two.answer)"
  e2e_assert_eq batch_two_completed "$(e2e_get /result/batch/completed)" 16
  e2e_assert_eq batch_two_fell "$(e2e_get /result/batch/fell)" 0
  e2e_assert_num batch_two_shortest_way "$(jq -r '[.result.batch.rows[].drive.gone_m]|min' "$E2E_LAST_STDOUT")" ">" 0.3 m
  e2e_expect_refusal FROB-REF-421 3 -- "$FROB_BIN" sim run fixed.fbot --tier referee --controller auto --key e2e-drive-fixed --json --no-daemon
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" sim run two.fbot --tier referee --controller auto --hold home --key e2e-drive-hold --json --no-daemon
fi

if [[ "$parts" == *" limits "* ]]; then
  e2e_step limits "How far the controllers go: tilt, speed and slope"
  for robot in two cart4; do
    synth "limits_$robot" "$robot.fbot"
    e2e_assert_eq "limits_${robot}_outcome" "$(jq -r .result.outcome "limits_$robot.answer")" ok
    for what in tilt_rad speed_m_s slope_rad; do
      e2e_metric "limits_${robot}_$what" "$(jq -r ".result.limits.$what.passed // 0" "limits_$robot.answer")" 1 --observe
    done
    # What passed lies below what failed, and the usual speed is among what passed.
    e2e_assert_eq "limits_${robot}_order" "$(jq -r '.result|.speed_m_s as $usual|.limits
      | .speed_m_s.passed >= $usual and ([.tilt_rad,.speed_m_s,.slope_rad]|map(select(.!=null))
        |all(.[]; .passed > 0 and (.failed == null or .failed > .passed)))' "limits_$robot.answer")" true
  done
  # 8 degrees.
  e2e_assert_num balancer_gets_up "$(jq -r .result.limits.tilt_rad.passed limits_two.answer)" ">=" 0.1396 rad
fi

# survey CLASS COUNT: one line for each robot in CLASS.jsonl, the last one for the class. The failures go to the log.
survey() {
  local class="$1" count="$2"
  load "survey_$class"
  e2e_cmd --name "survey_$class" -- "$FROB_BASELINE_SURVEY" "$class" "$count" 0 8
  cp "$E2E_LAST_STDOUT" "$class.all"
  e2e_assert_eq "survey_${class}_rows" "$(jq -s '[.[]|select(has("index"))]|length' "$class.all")" "$count"
  for what in built share low high; do
    e2e_metric "survey_${class}_$what" "$(jq -r "select(has(\"class\")).$what" "$class.all")" 1 --observe
  done
  e2e_cmd --name "survey_${class}_failures" -- jq -c 'select(.built and (.good|not))' "$class.all"
}

# of CLASS INDEX FIELD
of() {
  jq -r "select(.index==$2).$3" "$1.all"
}

if [[ "$parts" == *" templates "* ]]; then
  e2e_step templates "Two carts on a figure of eight, and 4, 6 and 8 legs over 5 m at 0.3 m/s"
  survey template 5
  e2e_assert_eq templates_work "$(jq -s -c '[.[]|select(has("index"))|.good==true]' template.all)" '[true,true,true,true,true]'
  for i in 0 1; do e2e_assert_num "cart_${i}_mean_error" "$(of template "$i" mean_error_m)" "<" 0.05 m; done
  for i in 2 3 4; do e2e_assert_num "walker_${i}_went" "$(of template "$i" gone_m)" ">=" 4.95 m; done
fi

if [[ "$parts" == *" stairs "* ]]; then
  e2e_step stairs "The quadruped before five stairs with 280 mm going, 1 to 12 cm high, whose places it knows"
  survey stairs 12
  # Reported, not judged: the rise up to which it climbs every flight.
  e2e_metric highest_rise "$(jq -s '[.[]|select(has("index"))|.good==true]|(index(false) // length)' stairs.all)" cm --observe
fi

if [[ "$parts" == *" survey "* ]]; then
  e2e_step survey "Random robots of each class, and how many of them move as they should"
  survey balancer 200
  e2e_assert_num balancers_that_recover "$(jq -r 'select(has("class")).share' balancer.all)" ">=" 0.95
  survey cart 100
  survey quadruped 100
  # By leg length and mass: the thirds of each.
  walkers="$(jq -s -r 'map(select(.built==true)|{good, leg:((.fields.thigh|rtrimstr("m")|tonumber)+(.fields.shank|rtrimstr("m")|tonumber)),
      mass:(.fields.body_mass|rtrimstr("kg")|tonumber)})
    | (map(.leg)|sort) as $l | (map(.mass)|sort) as $m | ((length/3)|floor) as $n
    | def third($s; $x): if $x < $s[$n] then 0 elif $x < $s[2*$n] then 1 else 2 end;
      group_by([third($l; .leg), third($m; .mass)])[]
    | "leg_third_\(third($l; .[0].leg))_mass_third_\(third($m; .[0].mass)) \(map(select(.good))|length) \(length)"' quadruped.all)"
  while read -r cell good all; do
    e2e_metric "${cell}_walk" "$good" "of-$all" --observe
  done <<< "$walkers"
fi
