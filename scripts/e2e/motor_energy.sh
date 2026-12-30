#!/usr/bin/env bash
# e2e: bead=RC2-16 milestone=M1 labels=m1,referee,verb:sim.run,verb:eval.run,verb:run.show,verb:sim.replay,verb:telemetry.energy gates=GATE-CHRON-03,GATE-ARENA-01 seed=0 timeout_s=3600 needs=cpu plants=nc-2907,nc-2908,nc-2909,nc-2910
# Builds nothing. FROB_BIN and FROB_MCP_BIN are an optimised CLI and MCP server with `referee`. The four controls need
# FROB_MOTORS_MUTANT, a CLI with debug assertions, `referee` and `frob-verbs/planted`.
# FROB_MOTORS_PARTS picks parts of the run, from: refusals robots limits jobs surfaces. Without it all of them run.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script motor_energy --verify-plants "$@"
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
e2e_init motor_energy RC2-16 "$@"
if [[ "${E2E_DRY_RUN:-0}" == 1 ]]; then
  printf '[dry-run] %s.sh\n' "$E2E_SCRIPT"
  exit 77
fi
cd "$E2E_WORK_DIR" || exit 1
export FROB_STORE="$E2E_WORK_DIR/cli.db"
parts=" ${FROB_MOTORS_PARTS:-refusals robots limits jobs surfaces} "
frob=("$FROB_BIN")
exits=0
if [[ -n "${E2E_PLANT_FAILURE:-}" ]]; then
  frob=(env "FROB_PLANTED=frob-fsim/$E2E_PLANT_FAILURE" "${FROB_MOTORS_MUTANT:?supply the planted referee CLI}")
  # An account that does not add up is a finding.
  exits=0,2
fi

# arm NAME START TARGET KP KV: a joint that lifts 2 kg at 0.4 m from one angle to another with 14 Nm at most.
arm() {
  cat > "$1.xml" <<XML
<mujoco model="$1"><option timestep="0.002"/>
  <worldbody><body name="arm"><joint name="lift" type="hinge" axis="0 -1 0"/>
    <geom type="sphere" size="0.05" pos="0.4 0 0" mass="2"/></body></worldbody>
  <actuator><position name="lift" joint="lift" kp="$4" kv="$5" forcelimited="true" forcerange="-14 14"/></actuator>
  <keyframe><key name="home" qpos="$2" ctrl="$3"/></keyframe></mujoco>
XML
}

# rock NAME TORQUE: a joint that pushes against 100,000 kg m^2, which is as good as a wall.
rock() {
  cat > "$1.xml" <<XML
<mujoco model="$1"><option timestep="0.002" gravity="0 0 0"/>
  <worldbody><body name="rock"><joint name="lift" type="hinge" axis="0 -1 0"/>
    <inertial pos="0 0 0" mass="1" diaginertia="1e5 1e5 1e5"/></body></worldbody>
  <actuator><motor name="lift" joint="lift" gear="1"/></actuator>
  <keyframe><key name="home" qpos="0" ctrl="$2"/></keyframe></mujoco>
XML
}

# card NAME FROM FILTER: writes NAME.fcard, a card of the catalogue after a jq filter over its fields.
card() {
  local kind=actuator
  if [[ "$2" == li-ion-* ]]; then kind=battery; fi
  jq -c --arg name "$1" ".name = \$name | .fields |= ($3)" "$E2E_REPO_ROOT/assets/cards/$kind/$2.fcard" > "$1.fcard"
}

# power NAME SOURCE [field=value]...: NAME.fbot is the robot of SOURCE.xml with motors.
power() {
  local name="$1" source="$2" value
  local -a set=()
  shift 2
  for value in "$@"; do set+=(--set "$value"); done
  e2e_cmd --name "import_$name" -- "$FROB_BIN" design import "$source.xml" --out "$name.ideal.fbot" --json --no-daemon
  e2e_cmd --name "power_$name" -- "$FROB_BIN" design edit "$name.ideal.fbot" "${set[@]}" --out "$name.fbot" --json --no-daemon
}

# ledger NAME RUN: asks where the energy of a run went, keeps the answer as NAME.json, and logs every line of it.
ledger() {
  local name="$1" line joules
  e2e_cmd --name "energy_$name" --expect-exit "$exits" -- "${frob[@]}" telemetry energy "$2" --json --no-daemon
  cp "$E2E_LAST_STDOUT" "$name.json"
  while IFS=$'\t' read -r line joules; do
    e2e_metric "${name}_${line}" "$joules" J --observe
  done < <(jq -r '.result.account.lines_j|to_entries[]|[.key, .value]|@tsv' "$name.json")
  jq -r --arg name "$name" '.result.account
    | "\($name): \(.seconds) s, \(.moved_j) J moved, residual \(.residual), \(.integration) of it made by the time step, \(.made_by_contacts) by contacts",
      "\($name): hottest \(.hottest // "unknown"), battery \(.battery // "none"), events \(.events)",
      (.joints[]? | "\($name): \(.joint) at most \(.peak_current_a) A, \(.hottest_c) degC")' "$name.json"
}

# closes NAME [LABEL]: the lines add up to nothing, within 0.5 % of the energy that was moved.
closes() {
  local missing
  missing="$(jq '.result.account|[.lines_j[]]|add|fabs' "$1.json")"
  e2e_assert_num "$1_closes${2:+:$2}" "$(jq '.result.account.residual|fabs' "$1.json")" "<" 0.005 share
  e2e_assert_num "$1_lines_add_up${2:+:$2}" "$(jq --argjson missing "$missing" '$missing / .result.account.moved_j' "$1.json")" "<" 0.005 share
}

# j NAME LINE: joules of one line.
j() {
  jq --arg line "$2" '.result.account.lines_j[$line]' "$1.json"
}

# at_ms NAME KIND: when a run had its first event of a kind.
at_ms() {
  jq --argjson step "$(jq -c .result.scene.step_s "$1.run")" --arg kind "$2" \
    '[.result.account.events[]|select(.kind == $kind).tick][0] * 1000 * $step[0] / $step[1]' "$1.json"
}

# run NAME DESIGN SECONDS [option]...: one run that starts and holds as the file's keyframe says.
run() {
  local name="$1" design="$2" seconds="$3"
  shift 3
  e2e_cmd --name "$name" -- "${frob[@]}" sim run "$design" --tier referee --hold home --seconds "$seconds" "$@" --key "$name" --json --no-daemon
  cp "$E2E_LAST_STDOUT" "$name.run"
  ledger "$name" "$(jq -r .result.run "$name.run")"
}

# cell NAME DESIGN SECONDS FILTER: the same as a cell, after a jq filter over its address.
cell() {
  local name="$1" id
  jq -cn --arg design "$2" --arg seconds "$3" '{design:$design, hold:"home", seconds:$seconds}' > "$name.plain.jsonl"
  e2e_cmd --name "plain_$name" -- "${frob[@]}" eval run --cells "$name.plain.jsonl" --key "plain-$name" --json --no-daemon
  id="$(e2e_get /result/rows/0/cell)"
  e2e_cmd --name "address_$name" -- "${frob[@]}" run show "$id" --json --no-daemon
  jq -c ".result.address | $4" "$E2E_LAST_STDOUT" > "$name.jsonl"
  e2e_cmd --name "cell_$name" -- "${frob[@]}" eval run --cells "$name.jsonl" --key "cell-$name" --json --no-daemon
  id="$(e2e_get /result/rows/0/cell)"
  printf '%s\n' "$id" > "$name.cell"
  e2e_cmd --name "show_$name" -- "${frob[@]}" run show "$id" --json --no-daemon
  cp "$E2E_LAST_STDOUT" "$name.shown"
}

card arm qdd-m '.alpha_flux.value = "0 1/K" | .backlash.value = "0 rad"'
arm lift -1 1 25 4
arm lower 1 -1 2 3
rock stall 12
power lift lift motor_card=arm.fcard battery=li-ion-24v
power lower lower motor_card=arm.fcard battery=li-ion-24v

# What a lift and a descent have to give, integrated here from the card and the equation of motion of the arm alone.
cat > arm.py <<'PYTHON'
"""arm.py START TARGET KP KV SECONDS: joules of an arm behind the motor of arm.fcard."""
import json, math, sys
start, target, kp, kv, seconds = map(float, sys.argv[1:])
card = json.load(open('arm.fcard'))['fields']
f = lambda name: float(card[name]['value'].split()[0])
ratio, kt, ohm = f('gear_ratio'), f('kt'), f('r_phase')
load = 2 * 9.81 * 0.4
inertia = 2 * 0.4**2 + 0.4 * 2 * 0.05**2 + f('j_rotor') * ratio**2
q, w, h, out = start, 0.0, 1e-5, dict.fromkeys(('copper', 'gear', 'drag', 'electrical'), 0.0)
for _ in range(round(seconds / h)):
    torque = max(-14.0, min(14.0, kp * (target - q) - kv * w)) / ratio
    rotor = w * ratio
    slow = math.exp(-(rotor / f('stribeck_velocity'))**2)
    dry = f('coulomb') + (f('breakaway') - f('coulomb')) * slow + f('iron_drag')
    drag = dry * math.tanh(rotor / 0.05) + (f('viscous') + f('iron_eddy')) * rotor
    before = (torque - drag) * ratio
    # Driven from behind, the motor gets less than the load gives: the load feels more than the motor holds.
    after = before * f('efficiency_forward') if before * w > 0 else before / f('efficiency_back')
    current = torque / kt
    out['copper'] += ohm * current**2 * h
    out['drag'] += drag * rotor * h
    out['gear'] += (before - after) * w * h
    out['electrical'] += (torque * rotor + ohm * current**2) * h
    w += (after - load * math.cos(q)) / inertia * h
    q += w * h
out['potential'] = load * (math.sin(q) - math.sin(start))
print(json.dumps(out))
PYTHON

e2e_step controls "A lift pays for its height, its descent gives back, the gear takes its share, and the digest covers the windings"
if [[ -z "${E2E_PLANT_FAILURE:-}" || "$E2E_PLANT_FAILURE" == nc-2907 || "$E2E_PLANT_FAILURE" == nc-2909 ]]; then
  python3 arm.py -1 1 25 4 1 > lift.hand
  run lift lift.fbot 1
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2907; then
  closes lift nc-2907
  if e2e_plant nc-2907; then exit 0; fi
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2909; then
  e2e_assert_close "lift_gear:nc-2909" "$(j lift gear)" "$(jq .gear lift.hand)" rel 0.15 J
  if e2e_plant nc-2909; then exit 0; fi
  e2e_assert_close lift_potential "$(j lift potential)" "$(jq .potential lift.hand)" rel 0.03 J
  e2e_assert_close lift_copper "$(j lift copper)" "$(jq .copper lift.hand)" rel 0.05 J
  e2e_assert_close lift_drag "$(jq '.result.account.lines_j|.core + .friction' lift.json)" "$(jq .drag lift.hand)" rel 0.15 J
  e2e_assert_close lift_electrical "$(jq '.result.account.joints[0].electrical_j' lift.json)" "$(jq .electrical lift.hand)" rel 0.03 J
  # Shaft work has to be a large part of the total, or a wrong gear or regeneration could hide in it.
  e2e_assert_num lift_is_work "$(jq '.result.account|.joints[0].shaft_j / .drawn_j' lift.json)" ">=" 0.3 share
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2908; then
  cell lower lower.fbot 1.2 '.battery = "charge:0.5"'
  ledger lower "$(cat lower.cell)"
  closes lower nc-2908
  if e2e_plant nc-2908; then exit 0; fi
  python3 arm.py 1 -1 2 3 1.2 > lower.hand
  # The battery ends with more than it had, and it got what the motor made less what its own resistance took.
  e2e_assert_num lower_charges "$(jq .result.account.drawn_j lower.json)" "<" 0 J
  e2e_assert_close lower_potential "$(j lower potential)" "$(jq .potential lower.hand)" rel 0.03 J
  e2e_assert_close lower_back "$(jq '.result.account.lines_j|.battery + ."pack-resistance" + ."brake-resistor"' lower.json)" "$(jq '0 - .electrical' lower.hand)" rel 0.05 J
  e2e_assert_num lower_no_brake "$(j lower brake-resistor)" "<" 0.001 J
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2910; then
  # The supply is ideal and the magnets keep their strength: only the temperature of the winding tells the two apart.
  power stall stall motor_card=arm.fcard
  cell cold stall.fbot 0.1 .
  cell warm stall.fbot 0.1 '.winding = "soaked:60"'
  e2e_assert_eq "digest_of_a_warm_start:nc-2910" "$([[ "$(jq -r .result.results[0].start_digest cold.shown)" != "$(jq -r .result.results[0].start_digest warm.shown)" ]] && echo differs || echo same)" differs
  if e2e_plant nc-2910; then exit 0; fi
  e2e_assert_eq digest_of_a_warm_end "$([[ "$(jq -r .result.results[0].final_digest cold.shown)" != "$(jq -r .result.results[0].final_digest warm.shown)" ]] && echo differs || echo same)" differs
  e2e_assert_eq addresses_of_both "$([[ "$(cat cold.cell)" != "$(cat warm.cell)" ]] && echo differ || echo same)" differ
fi

# refused NAME FIELD CARD FILTER WORD: a card that a run of the arm cannot use, named by field and before a ledger is there.
refused() {
  card "$1" "$3" "$4"
  local -a set=(--set "motor_card=$1.fcard")
  if [[ "$3" == li-ion-* ]]; then set=(--set "motor_card=arm.fcard" --set "battery=$1.fcard"); fi
  e2e_cmd --name "edit_$1" -- "$FROB_BIN" design edit lift.ideal.fbot "${set[@]}" --out "$1.fbot" --json --no-daemon
  e2e_expect_refusal FROB-REF-802 3 -- env "FROB_STORE=$E2E_WORK_DIR/none.db" "$FROB_BIN" sim run "$1.fbot" --tier referee --hold home --seconds 0.1 --key "$1" --json --no-daemon
  e2e_assert_eq "refused_$1" "$(jq --arg a "$2" --arg b "$5" '[.. | strings] | any(contains($a)) and any(contains($b))' "$E2E_LAST_STDOUT")" true
}

if [[ "$parts" == *" refusals "* ]]; then
  e2e_step refusals "A card that says too little or cannot be true is refused by its field, and nothing is filled in"
  refused no_resistance r_phase qdd-m 'del(.r_phase)' r_phase
  refused odd_field r_phaze qdd-m '.r_phaze = .r_phase' r_phaze
  refused wrong_unit kt qdd-m '.kt.value = "0.105 N·m"' Nm/A
  # A constant of 0.105 Nm/A beside 0.2 V s/rad would make power out of nothing.
  refused free_power ke qdd-m '.ke.value = "0.2 V·s/rad"' power
  refused upside_down ocv_full li-ion-24v '.ocv_full.value = "20 V"' ocv_empty
  # voiced NAME WORD VALUE...: a design whose drives cannot be what it says.
  voiced() {
    local name="$1" word="$2" value
    local -a set=()
    shift 2
    for value in "$@"; do set+=(--set "$value"); done
    e2e_cmd --name "edit_$name" -- "$FROB_BIN" design edit lift.ideal.fbot "${set[@]}" --out "$name.fbot" --json --no-daemon
    e2e_expect_refusal FROB-REF-802 3 -- env "FROB_STORE=$E2E_WORK_DIR/none.db" "$FROB_BIN" sim run "$name.fbot" --tier referee --hold home --seconds 0.1 --key "$name" --json --no-daemon
    e2e_assert_eq "refused_$name" "$(jq --arg word "$word" '[.. | strings] | any(contains($word))' "$E2E_LAST_STDOUT")" true
  }
  voiced unknown_card qdd-n motor_card=qdd-n
  voiced unknown_joint elbow motor_card=elbow:qdd-m
  voiced no_motor motor battery=li-ion-24v
  e2e_expect_refusal FROB-REF-802 3 -- env "FROB_STORE=$E2E_WORK_DIR/none.db" "$FROB_BIN" telemetry energy "r:$(printf '0%.0s' {1..64})" --json --no-daemon
  e2e_assert_eq refused_before_a_ledger "$([[ -e "$E2E_WORK_DIR/none.db" ]] && echo yes || echo no)" no
fi

if [[ "$parts" == *" robots "* ]]; then
  e2e_step robots "A cart climbs, a quadruped trots, a box falls: every joule is accounted for"
  e2e_cmd --name new_cart -- "$FROB_BIN" design new cart --set rear_left=driven --set rear_right=driven --set motor_card=hub-motor --set battery=li-ion-24v --out cart.fbot --json --no-daemon
  mass="$(e2e_get /result/measures/mass_kg)"
  e2e_cmd --name new_climb -- "$FROB_BIN" task new cross-lip --out base.ftask --json --no-daemon
  # After 9 s at 0.5 m/s the cart stands or rolls on the level top, 2 m times the tangent of 8 degrees higher.
  jq -c '.ends = "horizon" | .horizon_ticks = 450 | .requirements |= [.[]|select(.name == "upright")|.window_ticks = 450]
    | .world = {"family":"slope","slope":"8deg","length":"2m","top":"8m","friction":"0.8","speed":"0.5m/s"}' base.ftask > climb.ftask
  e2e_cmd --name climb -- "$FROB_BIN" sim run cart.fbot --tier referee --mission climb.ftask --key climb --json --no-daemon
  cp "$E2E_LAST_STDOUT" climb.run
  e2e_assert_eq climb_status "$(jq -r .result.rows[0].status climb.run)" completed
  ledger climb "$(jq -r .result.rows[0].cell climb.run)"
  closes climb
  e2e_assert_close climb_potential "$(j climb potential)" "$(python3 -c 'import math, sys; print(float(sys.argv[1]) * 9.81 * 2 * math.tan(math.radians(8)))' "$mass")" rel 0.03 J
  e2e_assert_num climb_drawn "$(jq .result.account.drawn_j climb.json)" ">" "$(j climb potential)" J

  e2e_cmd --name new_quad -- "$FROB_BIN" design new legged --set legs=4 --set motor_card=qdd-m --set battery=li-ion-24v --out quad.fbot --json --no-daemon
  e2e_metric trot_load_average "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
  e2e_cmd --name trot -- "$FROB_BIN" sim run quad.fbot --tier referee --scene flat --controller auto --seconds 10 --key trot --json --no-daemon
  cp "$E2E_LAST_STDOUT" trot.run
  e2e_assert_json trot_stands /result/scene/drive/fell false
  e2e_metric trot_gone "$(e2e_get /result/scene/drive/gone_m)" m --observe
  # The light legs turn round fast. With the whole step of the contact profile the rotors rang against the body and made
  # up to 59 % of the energy; with motors it is cut into parts, and the energy is known.
  e2e_assert_eq trot_step "$(jq -c .result.scene.step_s trot.run)" "[1,2000]"
  ledger trot "$(jq -r .result.run trot.run)"
  closes trot
  e2e_assert_num trot_made_by_the_step "$(jq '.result.account.integration|fabs' trot.json)" "<=" 0.02 share
  e2e_assert_eq trot_findings "$(jq '.result.findings|length' trot.json)" 0
  e2e_assert_num trot_joints "$(jq '.result.account.joints|length' trot.json)" == 12 joints
  e2e_metric trot_cost_of_transport "$(jq --argjson gone "$(jq .result.scene.drive.gone_m trot.run)" '.result.account.drawn_j / $gone' trot.json)" J/m --observe

  # The floor is the file's own, so that the box starts 0.3 m above it.
  cat > drop.xml <<'XML'
<mujoco model="drop"><option timestep="0.002"/>
  <worldbody><geom name="floor" type="plane" size="5 5 0.1" friction="0.8 0.005 0.0001"/>
    <body name="box" pos="0 0 0.35"><freejoint/><geom type="box" size="0.1 0.1 0.05" mass="5"/>
      <body name="arm" pos="0 0 0.05"><joint name="lift" type="hinge" axis="0 -1 0"/>
        <geom type="sphere" size="0.03" pos="0.3 0 0" mass="0.5"/></body></body></worldbody>
  <actuator><position name="lift" joint="lift" kp="25" kv="4" forcelimited="true" forcerange="-14 14"/></actuator>
  <keyframe><key name="home" qpos="0 0 0.35 1 0 0 0 0" ctrl="0"/></keyframe></mujoco>
XML
  power drop drop motor_card=arm.fcard battery=li-ion-24v
  run drop drop.fbot 0.6
  closes drop
  # The time step makes energy when the box lands. It stands in a line of its own.
  e2e_metric drop_made_by_the_step "$(j drop integration)" J --observe
  e2e_assert_num drop_step_is_shown "$(jq '.result.account.integration|fabs' drop.json)" "<" 0.02 share
fi

if [[ "$parts" == *" limits "* ]]; then
  e2e_step limits "A stalled motor warms as worked out and gives up current, and a weak battery cannot start six joints at once"
  card thin qdd-m '.alpha_flux.value = "0 1/K" | .backlash.value = "0 rad" | .c_winding.value = "5 J/K"'
  # 12 Nm behind a gear of 9 are 12.7 A. The winding warms towards the point where its two ways out carry the heat.
  cat > warm.py <<'PYTHON'
"""warm.py TORQUE SECONDS: kelvins above 25 degC after that time, and seconds until 120 degC."""
import json, math, sys
torque, seconds = map(float, sys.argv[1:])
card = json.load(open('thin.fcard'))['fields']
f = lambda name: float(card[name]['value'].split()[0])
heat = f('r_phase') * (torque / f('gear_ratio') / f('kt'))**2
out = 1 / (1 / f('g_winding_housing') + 1 / f('g_housing_ambient')) - heat * f('alpha_r')
left = 1 - 95 * out / heat
print(heat / out * (1 - math.exp(-out * seconds / f('c_winding'))), -f('c_winding') / out * math.log(left) if left > 0 else 'never')
PYTHON
  power warms stall motor_card=thin.fcard
  run warms warms.fbot 5
  read -r rise _ < <(python3 warm.py 12 5)
  e2e_assert_close stall_rise "$(jq '.result.account.hottest.c - 25' warms.json)" "$rise" rel 0.02 K
  e2e_assert_num stall_quiet "$(jq '.result.account.events|length' warms.json)" == 0 events
  closes warms
  rock push 37
  power push push motor_card=thin.fcard
  run push push.fbot 10
  read -r _ limit < <(python3 warm.py 37 10)
  e2e_assert_close push_derated_at "$(at_ms push derated | jq '. / 1000')" "$limit" rel 0.02 s
  # Less current is allowed between 120 and 155 degC, so the winding stops short of its limit.
  e2e_assert_num push_warmer "$(jq .result.account.hottest.c push.json)" ">" 120 degC
  e2e_assert_num push_kept "$(jq .result.account.hottest.c push.json)" "<" 155 degC
  e2e_assert_eq push_never_too_hot "$(jq '[.result.account.events[]|select(.kind == "too-hot")]|length' push.json)" 0

  # Each joint asks for 27 Nm, some 190 W of heat alone. The battery gives 12 A.
  card weak li-ion-24v '.i_discharge.value = "12 A"'
  # six NAME CONTROLS
  six() {
    python3 - "$1" "$2" <<'PYTHON'
import sys
name, controls = sys.argv[1:]
joints = 'abcdef'
bodies = ''.join(f'<body name="{j}"><joint name="{j}" type="hinge" axis="0 0 1"/>'
                 '<inertial pos="0 0 0" mass="1" diaginertia="0.5 0.5 0.5"/></body>' for j in joints)
drives = ''.join(f'<motor name="{j}" joint="{j}" gear="1"/>' for j in joints)
open(name + '.xml', 'w').write(
    f'<mujoco model="{name}"><option timestep="0.002" gravity="0 0 0"/><worldbody>{bodies}</worldbody>'
    f'<actuator>{drives}</actuator><keyframe><key name="home" qpos="0 0 0 0 0 0" ctrl="{controls}"/></keyframe></mujoco>')
PYTHON
  }
  # A run cannot change its controls on the way yet, so that one joint alone stands for joints that start apart. The
  # engine's own test starts them 50 ms apart.
  six together "27 27 27 27 27 27"
  six alone "27 0 0 0 0 0"
  power together together motor_card=arm.fcard battery=weak.fcard
  power alone alone motor_card=arm.fcard battery=weak.fcard
  run together together.fbot 0.04
  e2e_assert_eq together_gives_up "$(jq -c '[.result.account.events[]|select(.kind == "brownout").bus.why]' together.json)" '["current-limit"]'
  e2e_assert_num together_at_once "$(at_ms together brownout)" "<=" 10 ms
  closes together
  # In the first step the current still rises in the windings. From then on the battery gives all it may: what it loses
  # between two runs, over its open voltage of 29.4 V.
  run together_short together.fbot 0.02
  e2e_assert_close together_current "$(jq -n --argjson long "$(j together battery)" --argjson short "$(j together_short battery)" '($short - $long) / 0.02 / 29.4')" 12 rel 0.02 A
  run alone alone.fbot 0.04
  e2e_assert_eq alone_is_fed "$(jq -c '[.result.account.events[]|select(.kind == "brownout")]' alone.json)" '[]'
  closes alone

  # A battery that is full, and one that cannot be charged, send what comes down through the resistor.
  run full lower.fbot 1.2
  closes full
  card shut li-ion-24v '.i_charge.value = "0 A"'
  power shut lower motor_card=arm.fcard battery=shut.fcard
  cell shut shut.fbot 1.2 '.battery = "charge:0.5"'
  ledger shut "$(cat shut.cell)"
  closes shut
  e2e_assert_num shut_burns "$(j shut brake-resistor)" ">" 1 J
  e2e_assert_num full_burns "$(j full brake-resistor)" ">" 1 J
fi

if [[ "$parts" == *" jobs "* ]]; then
  e2e_step jobs "How long a battery lasts is judged from the run, and is unknown while one joint draws nothing"
  for robot in powered mixed plain; do
    case "$robot" in
      powered) motors=hub-motor battery=li-ion-24v ;;
      mixed) motors=front_left:hub-motor,front_right:hub-motor battery=li-ion-24v ;;
      plain) motors=ideal battery=ideal ;;
    esac
    e2e_cmd --name "new_$robot" -- "$FROB_BIN" design new cart --set rear_left=driven --set rear_right=driven --set "motor_card=$motors" --set "battery=$battery" --out "$robot.fbot" --json --no-daemon
  done
  # A kilometre in an hour: 0.5 m/s are fast enough. The windings start as warm as the whole job makes them.
  e2e_cmd --name new_job -- "$FROB_BIN" task new return-with-charge --out job.ftask --json --no-daemon
  e2e_cmd --name new_job_long --expect-exit 0,2 -- "$FROB_BIN" task new return-with-charge --set distance=1000km --set duration=1000h --out long.ftask --json --no-daemon
  # job NAME ROBOT MISSION
  job() {
    e2e_cmd --name "$1" -- "$FROB_BIN" sim run "$2.fbot" --tier referee --mission "$3.ftask" --key "$1" --json --no-daemon
    cp "$E2E_LAST_STDOUT" "$1.json"
    jq -r --arg name "$1" '.result.rows[0]|"\($name): \(.status)", (.margins[]|"\($name): \(.requirement) is \(.truth) (\(.basis)), margin \(.margin // "-")")' "$1.json"
  }
  # judged NAME REQUIREMENT
  judged() {
    jq -r --arg it "$2" '[.result.rows[0].margins[]|select(.requirement == $it).truth][0]' "$1.json"
  }
  job job_powered powered job
  e2e_assert_eq job_powered_status "$(jq -r .result.rows[0].status job_powered.json)" completed
  e2e_assert_eq job_powered_energy "$(judged job_powered job.energy)" satisfied
  job job_long powered long
  e2e_assert_eq job_long_energy "$(judged job_long job.energy)" violated
  for robot in mixed plain; do
    job "job_$robot" "$robot" job
    e2e_assert_eq "job_${robot}_status" "$(jq -r .result.rows[0].status "job_$robot.json")" unknown
    e2e_assert_eq "job_${robot}_charge" "$(judged "job_$robot" charge)" unknown
  done
  exits=0,2
  ledger job_mixed_energy "$(jq -r .result.rows[0].cell job_mixed.json)"
  exits=0
  e2e_assert_json mixed_is_not_known /result/findings/0/code energy-not-known
  e2e_assert_eq mixed_names_them "$(jq -c '.result.account.ideal_joints|length' job_mixed_energy.json)" 2
fi

if [[ "$parts" == *" surfaces "* ]]; then
  e2e_step surfaces "A replay, a batch and the MCP server tell the same account"
  if [[ ! -x "$FROB_MCP_BIN" ]]; then
    e2e_skip "Needs a prebuilt referee FROB_MCP_BIN"
    exit 77
  fi
  lift="$(jq -r .result.run lift.run)"
  e2e_cmd --name replay_lift -- "$FROB_BIN" sim replay --run "$lift" --world 0 --key replay-lift --json --no-daemon
  e2e_assert_json replay_lift_bitwise /result/result Bitwise
  e2e_cmd --name replay_warm -- "$FROB_BIN" sim replay "$(cat warm.cell)" --key replay-warm --json --no-daemon
  e2e_assert_json replay_warm_bitwise /result/result Bitwise
  e2e_cmd --name mcp_lift -- "$FROB_MCP_BIN" --stdio-once "$(jq -cn --arg run "$lift" '{jsonrpc:"2.0",id:16,method:"tools/call",params:{name:"telemetry_energy",arguments:{run:$run}}}')"
  e2e_assert_eq mcp_lift_same "$(jq -S -c .result.structuredContent.result "$E2E_LAST_STDOUT")" "$(jq -S -c .result lift.json)"
  # Another process with an empty ledger ends in the same state.
  e2e_cmd --name other -- env "FROB_STORE=$E2E_WORK_DIR/other.db" "$FROB_BIN" sim run lift.fbot --tier referee --hold home --seconds 1 --key other --json --no-daemon
  e2e_assert_eq other_same "$(e2e_get /result/scene/motors/account | jq -S -c .)" "$(jq -S -c .result.account lift.json)"
  e2e_cmd --name batch -- "$FROB_BIN" sim run --designs lift.fbot,lower.fbot --worlds-per-design 2 --tier batch-cpu --hold home --seconds 1 --seed 4 --key batch --json --no-daemon
  cp "$E2E_LAST_STDOUT" batch.json
  design="$(jq -r .result.batch.designs[0].design_id batch.json)"
  batch="$(jq -r .result.run batch.json)"
  for world in 0 1; do
    e2e_cmd --name "batch_world_$world" -- "$FROB_BIN" telemetry energy "$batch" --design "$design" --world "$world" --json --no-daemon
    cp "$E2E_LAST_STDOUT" "world$world.json"
    closes "world$world"
  done
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" telemetry energy "$batch" --json --no-daemon
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" telemetry energy "$lift" --world 0 --json --no-daemon
fi
