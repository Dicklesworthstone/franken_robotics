#!/usr/bin/env bash
# e2e: bead=RC2-15 milestone=M1 labels=m1,referee,scene,verb:scene.gen,verb:sim.run gates=GATE-HAB-02 seed=0 timeout_s=3600 needs=cpu plants=nc-2896,nc-2692
# Builds nothing. FROB_BIN and FROB_MCP_BIN are an optimised CLI and MCP server with `referee`. The two controls need
# FROB_TERRAIN_MUTANT, a CLI with debug assertions, `referee` and `frob-verbs/planted`.
# FROB_TERRAIN_PARTS picks parts of the run, from: families lip wheels blocks. Without it all of them run.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script scene_terrain --verify-plants "$@"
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
e2e_init scene_terrain RC2-15 "$@"
if [[ "${E2E_DRY_RUN:-0}" == 1 ]]; then
  printf '[dry-run] %s.sh\n' "$E2E_SCRIPT"
  exit 77
fi
cd "$E2E_WORK_DIR" || exit 1
export FROB_STORE="$E2E_WORK_DIR/cli.db"
parts=" ${FROB_TERRAIN_PARTS:-families lip wheels blocks} "
FAMILIES="flat slope lip stairs rough rubble gaps patches course"

load() {
  e2e_metric "$1_load_average" "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
}

# gen NAME ARGUMENTS...: writes NAME.fscene.
gen() {
  local name="$1"
  shift
  e2e_cmd --name "gen_$name" -- "$FROB_BIN" scene gen "$@" --out "$name.fscene" --key "gen-$name" --json --no-daemon
}

# The two carts of the sill task with 6 kg on top, and what a slow cart with a driven front axle can climb. Its wheels turn
# at 0.05 m/s, as in the lip laws of crates/frob-fsim/tests/engine_truth.rs, so a run-up is worth 0.1 mm of height. With a
# gain of 4 N m s they have their whole torque up to half that speed. With 20 a light wheel jumps between forward and back.
cat > carts.py <<'PYTHON'
"""carts.py cart FILE OUT: the cart with its load and a key frame. carts.py limit FILE FRICTION EDGE_M: the highest lip it
climbs from rest, in m. carts.py wheels COUNT OUT: a cart of 5.8 kg on COUNT driven wheels."""
import math, re, sys

LOAD_KG, G = 6.0, 9.81


def number(xml, tag, attribute, i=0):
    found = re.search(tag + r'[^>]*?\b' + attribute + r'="([^"]*)"', xml)
    return float(found[1].split()[i])


def limit(xml, friction, edge):
    r, rear = (number(xml, f'<geom name="{w}_left"', 'size') for w in ('front', 'rear'))
    half = number(xml, '<body name="front_left"', 'pos')
    most = number(xml, '<velocity name="front_left"', 'forcerange', 1)
    front_kg, rear_kg, body_kg = (number(xml, f'<geom name="{p}"', 'mass') for p in ('front_left', 'rear_left', 'chassis'))
    pitch = math.atan((r - rear) / (2 * half))
    at = lambda x, z: x * math.cos(pitch) - z * math.sin(pitch)
    parts = [(body_kg, at(0, 0.05)), (LOAD_KG, at(0, 0.13)), (2 * front_kg, at(half, 0)), (2 * rear_kg, at(-half, 0))]
    total = sum(m for m, _ in parts)
    middle = sum(m * x for m, x in parts) / total

    # The lip carries a front wheel r sin(a) ahead of its axle, inside the friction cone while a <= atan(friction).
    def torque(a):
        lever = r * math.sin(a)
        return total * G * (middle - at(-half, 0)) / (at(half, 0) + lever - at(-half, 0)) / 2 * lever

    low, high = 0.0, math.atan(friction)
    if torque(high) > most:
        for _ in range(60):
            a = (low + high) / 2
            low, high = (a, high) if torque(a) <= most else (low, a)
    return (r + edge) * (1 - math.cos(high))


def cart(xml):
    load = f'<geom name="load" type="box" pos="0 0 0.13" size="0.09 0.07 0.04" mass="{LOAD_KG}"/>'
    xml = re.sub(r'(<site name="payload"[^>]*/>)', r'\1' + load, xml)
    place, turn = (re.search(rf'<body name="chassis"[^>]*?\b{a}="([^"]*)"', xml)[1] for a in ('pos', 'quat'))
    xml, driven = re.subn(r'(<velocity [^>]*?kv=")[^"]*', r'\g<1>4', xml)
    assert driven == 2
    rate = 0.05 / number(xml, '<geom name="front_left"', 'size')
    key = f'<keyframe><key name="home" qpos="{place} {turn} 0 0 0 0" ctrl="{rate} {rate}"/></keyframe>'
    return xml.replace('</mujoco>', key + '</mujoco>')


def wheels(count):
    r, axles = 0.06, count // 2
    body, drive = '', ''
    for i in range(axles):
        for side, y in (('left', 0.12), ('right', -0.12)):
            name = f'wheel_{i}_{side}'
            body += f'''<body name="{name}" pos="{0.16 - 0.32 * i / (axles - 1)} {y} 0"><joint name="{name}" type="hinge" axis="0 1 0"
              damping="0.002"/><geom type="cylinder" fromto="0 -0.015 0 0 0.015 0" size="{r}" mass="0.2"/></body>'''
            drive += f'<velocity joint="{name}" kv="{1.6 / count}" forcelimited="true" forcerange="{-4.8 / count} {4.8 / count}"/>'
    return f'''<mujoco><!-- 5.8 kg and 4.8 N m over all wheels, however many there are. --><option timestep="0.002"/><worldbody>
      <body name="chassis" pos="0 0 {r}"><freejoint/><geom type="box" pos="0 0 0.05" size="0.2 0.1 0.04" mass="{5.8 - 0.2 * count}"/>
      {body}</body></worldbody><actuator>{drive}</actuator></mujoco>'''


what, first, *more = sys.argv[1:]
if what == 'limit':
    print(limit(open(first).read(), *map(float, more)))
else:
    made = cart(open(first).read()) if what == 'cart' else wheels(int(first))
    open(more[0], 'w').write(made)
PYTHON

# lip CART FRICTION HEIGHT PROFILE NAME: whether the front wheels stand on the lip after 3 s, the time that the engine's
# own lip laws give. A wheel that stands against an edge creeps up it slowly. The front of the wheels starts 0.2 mm
# before the face of the lip, because a robot has to stand on level ground first.
lip() {
  local cart="$1" friction="$2" height="$3" profile="$4" name="$5" approach=220.2 way
  local -a driver=("$FROB_BIN")
  if [[ -n "${E2E_PLANT_FAILURE:-}" ]]; then driver=(env "FROB_PLANTED=frob-scene/$E2E_PLANT_FAILURE" "$FROB_TERRAIN_MUTANT"); fi
  if [[ "$cart" == cart-75 ]]; then approach=235.2; fi
  gen "$name" --family lip --set "height=${height}mm" --set "friction=$friction" --set "approach=${approach}mm" --set body=400mm --set length=1m
  e2e_cmd --name "$name" -- "${driver[@]}" sim run "$cart.xml" --scene "$name.fscene" --hold home --seconds 3 \
    --contact-profile "$profile" --tier referee --key "$name" --json --no-daemon
  way="$(e2e_get /result/scene/base/displacement_xy_m)"
  # The axle is 160 mm ahead of the chassis and stands on the lip once it has passed the edge, 2 mm behind the face.
  climbed="$(python3 -c 'import sys
approach, way = map(float, sys.argv[1:]); print("yes" if way > (approach - 160 + 2) / 1000 + 0.01 else "no")' "$approach" "$way")"
}

if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2896 || e2e_plant nc-2692; then
  e2e_step controls "A sharp edge lets a wheel climb at any friction, and a floor without priority lets the robot decide its friction"
  if [[ -n "${E2E_PLANT_FAILURE:-}" ]]; then : "${FROB_TERRAIN_MUTANT:?supply the planted referee CLI}"; fi
  for cart in cart-60 cart-75; do python3 carts.py cart "$E2E_REPO_ROOT/fixtures/flagship/$cart.xml" "$cart.xml"; done
  cp "$E2E_REPO_ROOT/crates/frob-verbs/tests/fixtures/slider.xml" "$E2E_REPO_ROOT/crates/frob-fsim/assets/quadruped12.xml" .
  if ! e2e_plant nc-2692; then
    # The most this cart climbs at friction 0.4 is 5.5 mm. On a sharp edge it gets over 19 mm.
    lip cart-75 0.4 10 round-pgs-noslip-stiff control_lip
    e2e_assert_eq "a_slow_wheel_stays_below_the_lip:nc-2896" "$climbed" no
    if e2e_plant nc-2896; then exit 0; fi
  fi
  gen level --family flat --set friction=0.2
  slide=("$FROB_BIN")
  if e2e_plant nc-2692; then slide=(env FROB_PLANTED=frob-verbs/nc-2692 "$FROB_TERRAIN_MUTANT"); fi
  e2e_cmd --name slide -- "${slide[@]}" sim run slider.xml --scene level.fscene --hold home --seconds 1.5 --tier referee --key slide --json --no-daemon
  # A box that starts at 2 m/s stops after v^2 / (2 mu g).
  e2e_assert_close "slides_as_far_as_the_world_says:nc-2692" "$(e2e_get /result/scene/base/displacement_xy_m)" 1.0193679918 rel 0.02 m
  if e2e_plant nc-2692; then exit 0; fi
fi
if [[ ! -x "$FROB_MCP_BIN" ]]; then
  e2e_skip "Needs a prebuilt referee FROB_MCP_BIN"
  exit 77
fi

if [[ "$parts" == *" families "* ]]; then
  e2e_step families "Every family: a world file with an address, a robot that stands in it and a cart that drives through it"
  e2e_cmd --name new_cart -- "$FROB_BIN" design new cart --set rear_left=driven --set rear_right=driven --out cart4.fbot --json --no-daemon
  for family in $FAMILIES; do
    more=()
    if [[ "$family" == course ]]; then more=(--segment "slope slope=5deg" --segment "stairs rise=20mm count=3" --segment "patches count=2"); fi
    gen "$family" --family "$family" ${more[@]+"${more[@]}"} --seed 7
    cp "$E2E_LAST_STDOUT" "$family.answer"
    scene="$(e2e_get /result/scene_id)"
    e2e_assert_eq "${family}_id" "$(jq -r '.result.scene_id|test("^s:[0-9a-f]{64}$")' "$family.answer")" true
    e2e_assert_eq "${family}_file" "$(jq -S -c . "$family.fscene")" "$(jq -S -c .result.document "$family.answer")"
    while read -r i kind value unit; do
      e2e_metric "${family}_difficulty_${i}_$kind" "$value" "$unit" --observe
    done < <(jq -r '.result.difficulty|to_entries[]|"\(.key) \(.value.family) \(.value.value) \(.value.unit)"' "$family.answer")
    e2e_metric "${family}_goal" "$(e2e_get /result/goal_m)" m --observe

    # The same request from another process under another key, and the next seed.
    e2e_cmd --name "again_$family" -- "$FROB_BIN" scene gen --family "$family" ${more[@]+"${more[@]}"} --seed 7 --out "$family.fscene" --key "again-$family" --json --no-daemon
    e2e_assert_eq "${family}_same_world" "$(e2e_get /result/scene_id)" "$scene"
    e2e_cmd --name "next_$family" -- "$FROB_BIN" scene gen --family "$family" ${more[@]+"${more[@]}"} --seed 8 --out "$family-8.fscene" --key "next-$family" --json --no-daemon
    e2e_assert_eq "${family}_next_seed" "$([[ "$(e2e_get /result/scene_id)" == "$scene" ]] && echo same || echo other)" other

    load "stand_$family"
    e2e_cmd --name "stand_$family" -- "$FROB_BIN" sim run quadruped12.xml --scene "$family.fscene" --hold home --seconds 1 --tier referee --key "stand-$family" --json --no-daemon
    e2e_assert_eq "stand_${family}_world" "$(e2e_get /result/scene/world/scene_id)" "$scene"
    e2e_assert_close "stand_${family}_weight" "$(e2e_get /result/scene/support/share_of_weight)" 1 abs 0.01
    e2e_assert_close "stand_${family}_rise" "$(e2e_get /result/scene/base/rise_m)" 0 abs 0.02 m

    load "drive_$family"
    e2e_cmd --name "drive_$family" -- "$FROB_BIN" sim run cart4.fbot --scene "$family.fscene" --controller auto --seconds 20 --tier referee --key "drive-$family" --json --no-daemon
    e2e_assert_eq "drive_${family}_course" "$(e2e_get /result/scene/controller/course)" goal
    e2e_metric "drive_${family}_gone" "$(e2e_get /result/scene/drive/gone_m)" m --observe
    e2e_metric "drive_${family}_fell" "$(jq '.result.scene.drive.fell|if . then 1 else 0 end' "$E2E_LAST_STDOUT")" 1 --observe
    # Patches change the friction only. Everywhere else a cart that stays level has missed what the world consists of.
    if [[ "$family" != flat && "$family" != patches ]]; then
      e2e_assert_num "drive_${family}_feels_the_ground" "$(e2e_get /result/scene/drive/worst_tilt_rad)" ">" 0.001 rad
    fi
    if [[ "$family" == flat ]]; then
      e2e_assert_num drive_flat_most_error "$(e2e_get /result/scene/drive/most_error_m)" "<" 0.02 m
    fi
    if [[ "$family" == rubble ]]; then
      run="$(e2e_get /result/run)"
      e2e_cmd --name repeat_rubble -- "$FROB_BIN" sim replay --run "$run" --world 0 --key repeat-rubble --json --no-daemon
      e2e_assert_eq repeat_rubble_bitwise "$(e2e_get /result/result)" Bitwise
      e2e_cmd --name page_rubble -- "$FROB_BIN" telemetry export-html "$run" --out rubble.html --json --no-daemon
    fi
  done

  # MCP writes the same file and runs the same world.
  request='{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"scene_gen","arguments":{"family":"stairs","seed":"7","out":"mcp.fscene","idempotency_key":"mcp-stairs"}}}'
  e2e_cmd --name mcp_stairs -- env "FROB_STORE=$E2E_WORK_DIR/mcp.db" "$FROB_MCP_BIN" --stdio-once "$request"
  e2e_assert_eq mcp_same_world "$(jq -r .result.structuredContent.result.scene_id "$E2E_LAST_STDOUT")" "$(jq -r .result.scene_id stairs.answer)"
  request="$(jq -cn --arg hold home '{jsonrpc:"2.0",id:16,method:"tools/call",params:{name:"sim_run",arguments:{design:"quadruped12.xml",
    scene:"mcp.fscene",hold:$hold,seconds:"1",tier:"referee",idempotency_key:"mcp-stand"}}}')"
  e2e_cmd --name cli_stand -- "$FROB_BIN" sim run quadruped12.xml --scene mcp.fscene --hold home --seconds 1 --tier referee --key cli-stand --json --no-daemon
  digest="$(e2e_get /result/final_state_digest)"
  e2e_cmd --name mcp_stand -- env "FROB_STORE=$E2E_WORK_DIR/mcp.db" "$FROB_MCP_BIN" --stdio-once "$request"
  e2e_assert_eq mcp_same_state "$(jq -r .result.structuredContent.result.final_state_digest "$E2E_LAST_STDOUT")" "$digest"

  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" scene gen --family soil --out soil.fscene --key soil --json --no-daemon
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" scene gen --family stairs --set rise=9m --out high.fscene --key high --json --no-daemon
  e2e_expect_refusal FROB-REF-734 5 -- "$FROB_BIN" scene gen --family flat --out ../flat.fscene --key outside --json --no-daemon
  sed 's/"seed":"7"/"seed":"9"/' stairs.fscene > edited.fscene
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" sim run cart4.fbot --scene edited.fscene --controller auto --tier referee --key edited --json --no-daemon
fi

# highest CART FRICTION PROFILE NAME: the highest lip that the cart climbs, by halves on a grid of 0.25 mm.
highest() {
  local low=9 high=100 middle
  highest=0
  lip "$1" "$2" 2.25 "$3" "$4_$low"
  if [[ "$climbed" != yes ]]; then return; fi
  while (( high - low > 1 )); do
    middle=$(( (low + high) / 2 ))
    lip "$1" "$2" "$(python3 -c "print($middle / 4)")" "$3" "$4_$middle"
    if [[ "$climbed" == yes ]]; then low=$middle; else high=$middle; fi
  done
  highest="$(python3 -c "print($low / 4000)")"
}

if [[ "$parts" == *" lip "* ]]; then
  e2e_step lip "A slow cart climbs a generated lip as high as its friction and its torque allow, within 3 mm"
  # Of the profiles in registries/contact_profiles.toml only this one passes the lip laws, and missions with a lip run under
  # it. The limits from rest under the default profile are a test: the_sill_carts_climb_a_generated_lip_to_their_static_limit.
  profile=round-pgs-noslip-stiff
  for cart in cart-60 cart-75; do
    for friction in 0.4 0.7 1.0; do
      name="lip_${cart//-/_}_${friction//./}"
      highest "$cart" "$friction" "$profile" "$name"
      expected="$(python3 carts.py limit "$cart.xml" "$friction" 0.002)"
      e2e_metric "${name}_expected" "$expected" m --observe
      e2e_assert_close "${name}_highest" "$highest" "$expected" abs 0.003 m
    done
  done
fi

if [[ "$parts" == *" wheels "* ]]; then
  e2e_step wheels "Four and six driven wheels of equal total mass and torque in 32 worlds of stairs and 32 of rubble"
  for count in 4 6; do python3 carts.py wheels "$count" "wheels$count.xml"; done
  load wheels
  for family in stairs rubble; do
    size=rise
    if [[ "$family" == rubble ]]; then size=height; fi
    : > "$family.distances"
    for seed in $(seq 0 31); do
      gen "$family-$seed" --family "$family" --set "$size=20mm" --seed "$seed"
      e2e_cmd --name "wheels_${family}_$seed" -- "$FROB_BIN" sim run --designs wheels4.xml --designs wheels6.xml --worlds-per-design 1 --workers 2 \
        --scene "$family-$seed.fscene" --controller auto --seconds 20 --tier batch-cpu --key "wheels-$family-$seed" --json --no-daemon
      jq -r --arg seed "$seed" '[$seed, .result.batch.rows[].drive.gone_m]|@tsv' "$E2E_LAST_STDOUT" >> "$family.distances"
    done
    e2e_assert_eq "wheels_${family}_worlds" "$(awk 'NF == 3' "$family.distances" | wc -l | tr -d ' ')" 32
    # Reported, not judged.
    while read -r seed four six; do
      e2e_metric "wheels_${family}_${seed}_four" "$four" m --observe
      e2e_metric "wheels_${family}_${seed}_six" "$six" m --observe
    done < "$family.distances"
  done
fi

if [[ "$parts" == *" blocks "* ]]; then
  e2e_step blocks "A quadruped in a world of 200 blocks steps faster than real time"
  gen blocks --family rubble --set length=9m --set share=0.7
  e2e_assert_num blocks_bodies "$(e2e_get /result/bodies)" ">=" 2000
  load blocks
  e2e_cmd --name blocks -- "$FROB_BIN" sim run quadruped12.xml --scene blocks.fscene --hold home --seconds 10 --tier referee --key blocks --json --no-daemon
  e2e_assert_num blocks_wall_per_second "$(jq -r '[..|.wall_s_per_sim_s?|numbers]|first' "$E2E_LAST_STDOUT")" "<" 1 s
fi
