#!/usr/bin/env bash
# e2e: bead=RC2-22 milestone=M1 labels=m1,referee,task,verb:task.new,verb:task.check,verb:sim.run,verb:eval.run,verb:eval.compare gates=GATE-ARENA-01 seed=0 timeout_s=3600 needs=cpu plants=nc-2904,nc-2905,nc-2906
# Builds nothing. FROB_BIN and FROB_MCP_BIN are an optimised CLI and MCP server with `referee`. The three controls need
# FROB_MISSION_MUTANT, a CLI with debug assertions, `referee` and `frob-verbs/planted`.
# FROB_MISSION_PARTS picks parts of the run, from: refusals templates memory worlds compare. Without it all of them run.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script mission_judges_runs --verify-plants "$@"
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
e2e_init mission_judges_runs RC2-22 "$@"
if [[ "${E2E_DRY_RUN:-0}" == 1 ]]; then
  printf '[dry-run] %s.sh\n' "$E2E_SCRIPT"
  exit 77
fi
cd "$E2E_WORK_DIR" || exit 1
export FROB_STORE="$E2E_WORK_DIR/cli.db"
parts=" ${FROB_MISSION_PARTS:-refusals templates memory worlds compare} "
frob=("$FROB_BIN")
if [[ -n "${E2E_PLANT_FAILURE:-}" ]]; then
  frob=(env "FROB_PLANTED=frob-spec/$E2E_PLANT_FAILURE" "${FROB_MISSION_MUTANT:?supply the planted referee CLI}")
fi
cp "$E2E_REPO_ROOT/crates/frob-verbs/tests/fixtures/slider.xml" .

# mission NAME TEMPLATE [name=value]...: writes NAME.ftask.
mission() {
  local name="$1" template="$2" value
  local -a set=()
  shift 2
  for value in "$@"; do set+=(--set "$value"); done
  e2e_cmd --name "new_$name" -- "$FROB_BIN" task new "$template" ${set[@]+"${set[@]}"} --out "$name.ftask" --json --no-daemon
}

# edit NAME FROM FILTER: writes NAME.ftask, which is FROM.ftask after a jq filter.
edit() {
  jq -c "$3" "$2.ftask" > "$1.ftask"
}

# run NAME DESIGN MISSION [option]...: one run in world 0. Logs every requirement.
run() {
  local name="$1" design="$2" mission="$3" requirement truth margin step distance unit
  shift 3
  e2e_metric "${name}_load_average" "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
  e2e_cmd --name "$name" -- "${frob[@]}" sim run "$design" --tier referee --mission "$mission.ftask" "$@" --key "$name" --json --no-daemon
  cp "$E2E_LAST_STDOUT" "$name.json"
  while IFS=$'\t' read -r requirement truth margin step distance unit; do
    printf '%s: %s is %s, margin %s, step %s, %s %s from the bound\n' "$name" "$requirement" "$truth" "$margin" "$step" "$distance" "$unit"
    if [[ "$margin" != - ]]; then e2e_metric "${name}_${requirement}_margin" "$margin" 1 --observe; fi
    if [[ "$step" != - ]]; then e2e_metric "${name}_${requirement}_step" "$step" steps --observe; fi
  done < <(jq -r '.result.rows[0].margins[]|[.requirement, .truth, (.margin // "-"), (.step // "-"), (.distance // "-"), (.unit // "-")]|@tsv' "$name.json")
  printf '%s: %s after %s steps, final state %s\n' "$name" "$(jq -r .result.rows[0].status "$name.json")" "$(jq -r .result.rows[0].steps "$name.json")" "$(jq -r .result.rows[0].final_digest "$name.json")"
}

status() {
  jq -r .result.rows[0].status "$1.json"
}

# digest FILTER FILE: of the canonical form of what the filter gives. A few rows are longer than an assertion may be.
digest() {
  jq -S -c "$1" "$2" | shasum -a 256 | cut -c1-64
}

# truth NAME REQUIREMENT
truth() {
  jq -r --arg it "$2" '.result.rows[0].margins[]|select(.requirement == $it).truth' "$1.json"
}

e2e_step controls "A box on a slope: the scales pick the decider, nobody measures a charge, and always is not eventually"
mission holds stand-on-slope friction=0.8
mission slides stand-on-slope friction=0.1
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2906; then
  run box_slides slider.xml slides --controller none
  e2e_assert_eq "a_box_that_slides_fails:nc-2906" "$(status box_slides)" failed-task
  if e2e_plant nc-2906; then exit 0; fi
  # sqrt(2 d / (g (sin - mu cos) cos)) after its start the box has slid d = 20 mm over the ground, in steps of 2 ms.
  expected="$(python3 -c 'import math; a = math.radians(10); s, c = math.sin(a), math.cos(a); print(math.sqrt(0.04 / (9.81 * (s - 0.1 * c) * c)) / 0.002)')"
  e2e_assert_close box_slides_step "$(jq .result.rows[0].failure.tick box_slides.json)" "$expected" rel 0.04 steps
  e2e_assert_eq box_slides_what "$(jq -r .result.rows[0].failure.what box_slides.json)" still
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2905; then
  edit charged holds '.requirements += [{"name":"charge","channel":"battery.charge","operator":"always","comparator":">=","threshold":"20%","scale":"10%"}]'
  run box_charge slider.xml charged --controller none
  e2e_assert_eq "nobody_measured_the_charge:nc-2905" "$(status box_charge)" unknown
  if e2e_plant nc-2905; then exit 0; fi
  e2e_assert_eq box_charge_row "$(truth box_charge charge)" unknown
  e2e_assert_eq box_charge_rest "$(truth box_charge still)" satisfied
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2904; then
  # 20 scales of 1 mm are left to the way it may slide, and 2 of 10 degrees to the angle at which it may lean.
  edit scaled holds '(.requirements[]|select(.name == "still").scale) = "1mm"'
  e2e_cmd --name box_decided -- "${frob[@]}" eval run slider.xml --mission scaled.ftask --worlds 1 --controller none --key box-decided --json --no-daemon
  e2e_assert_eq "the_scale_picks_the_nearest:nc-2904" "$(e2e_get /result/rows/0/decided/requirement)" upright
  if e2e_plant nc-2904; then exit 0; fi
  e2e_assert_close box_decided_margin "$(e2e_get /result/rows/0/decided/margin)" 2 abs 0.05
fi
run box_holds slider.xml holds --controller none
e2e_assert_eq box_holds_status "$(status box_holds)" completed
cell="$(jq -r .result.rows[0].cell box_holds.json)"
e2e_cmd --name show_box -- "$FROB_BIN" run show "$cell" --json --no-daemon
e2e_assert_num show_box_margins "$(jq '.result.results[0].margins|length' "$E2E_LAST_STDOUT")" == 2 requirements
e2e_cmd --name replay_box -- "$FROB_BIN" sim replay "$cell" --key replay-box --json --no-daemon
e2e_assert_json replay_box_bitwise /result/result Bitwise

# A push of 2 N s backwards gives the box of 2 kg 1 m/s, which friction 0.1 brakes: 50 mm are gone after 51.3 ms.
edit pushed holds '.world = {"family":"flat","friction":"0.1","push":{"impulse":"2N s","direction":"180deg","time":"0.1s"},"start":{"back_up":false}} | .requirements |= [.[]|select(.name == "upright")]'
run box_pushed slider.xml pushed --controller none
e2e_assert_eq box_pushed_what "$(jq -r .result.rows[0].failure.what box_pushed.json)" start-rule:back_up
e2e_assert_close box_pushed_step "$(jq .result.rows[0].failure.tick box_pushed.json)" 76 abs 2 steps

if [[ ! -x "$FROB_MCP_BIN" ]]; then
  e2e_skip "Needs a prebuilt referee FROB_MCP_BIN"
  exit 77
fi
# mcp NAME TOOL ARGUMENTS
mcp() {
  e2e_cmd --name "$1" -- "$FROB_MCP_BIN" --stdio-once "$(jq -cn --arg tool "$2" --argjson arguments "$3" '{jsonrpc:"2.0",id:1,method:"tools/call",params:{name:$tool,arguments:$arguments}}')"
  jq -c .result.structuredContent "$E2E_LAST_STDOUT" > "$1.json"
}
mcp mcp_new task_new '{"template":"stand-on-slope","set":["friction=0.8"],"out":"mcp.ftask"}'
e2e_assert_digest_eq mcp_new_same "$(shasum -a 256 < mcp.ftask | cut -c1-64)" "$(shasum -a 256 < holds.ftask | cut -c1-64)"
mcp mcp_check task_check '{"task":"mcp.ftask"}'
e2e_cmd --name check_holds -- "$FROB_BIN" task check holds.ftask --json --no-daemon
e2e_assert_eq mcp_check_same "$(jq -S -c .result mcp_check.json)" "$(jq -S -c .result "$E2E_LAST_STDOUT")"
mcp mcp_run sim_run '{"design":"slider.xml","tier":"referee","mission":"mcp.ftask","controller":"none","idempotency_key":"mcp-run"}'
e2e_assert_num mcp_run_ran "$(jq .result.ran mcp_run.json)" == 0 cells
e2e_assert_digest_eq mcp_run_same "$(digest .result.rows mcp_run.json)" "$(digest .result.rows box_holds.json)"

e2e_step designs "Three robots"
e2e_cmd --name new_cart4 -- "$FROB_BIN" design new cart --set rear_left=driven --set rear_right=driven --out cart4.fbot --json --no-daemon
e2e_cmd --name new_small -- "$FROB_BIN" design new cart --set rear_left=driven --set rear_right=driven --set wheel_radius=40mm --out small.fbot --json --no-daemon
e2e_cmd --name new_quad -- "$FROB_BIN" design new legged --set legs=4 --out quad.fbot --json --no-daemon

if [[ "$parts" == *" refusals "* ]]; then
  e2e_step refusals "What a mission cannot say is named by its field, by task check and before any run"
  mission lip8 cross-lip lip=8mm
  store="$FROB_STORE"
  export FROB_STORE="$E2E_WORK_DIR/none.db"
  # refused NAME FIELD NEEDS FILTER
  refused() {
    edit "$1" lip8 "$4"
    for verb in check run; do
      local -a call=(task check "$1.ftask")
      if [[ "$verb" == run ]]; then call=(eval run cart4.fbot --mission "$1.ftask" --worlds 4 --key "$1"); fi
      e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" "${call[@]}" --json --no-daemon
      e2e_assert_eq "refused_$1_$verb" "$(jq --arg a "$2" --arg b "$3" '[.. | strings] | any(contains($a)) and any(contains($b))' "$E2E_LAST_STDOUT")" true
    done
  }
  refused no_unit world.lip mm '.world.lip = "14"'
  refused wrong_unit world.friction 0.5kg '.world.friction = "0.5kg"'
  refused near_name frictoin friction '.world.frictoin = "0.5"'
  refused no_nominal randomization.payload payload '.randomization.payload = {"range":["1kg","2kg"]}'
  # A lip has to be higher than the radius of its edge, which is 2 mm.
  refused too_low randomization.lip "at least 2.001mm" '.randomization.lip = {"range":["1mm","20mm"]}'
  refused upside_down randomization.friction 0.9 '.randomization.friction = {"range":["0.9","0.3"]}'
  refused no_channel body.lean body.turn '.requirements[1].channel = "body.lean"'
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" task new cross-lap --out x.ftask --json --no-daemon
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" eval run cart4.fbot --mission lip8.ftask --contact-profile round-newton --worlds 4 --key wrong-profile --json --no-daemon
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" sim run cart4.fbot --tier referee --mission lip8.ftask --scene flat --key two-worlds --json --no-daemon
  e2e_assert_eq refused_before_a_ledger "$([[ -e "$FROB_STORE" ]] && echo yes || echo no)" no
  export FROB_STORE="$store"
fi

if [[ "$parts" == *" templates "* ]]; then
  e2e_step templates "Every template on a robot that drives or walks by itself"
  mission low_lip cross-lip lip=8mm
  run low_lip cart4.fbot low_lip
  e2e_assert_eq low_lip_status "$(status low_lip)" completed
  # No wheel climbs a step as high as its axle.
  mission high_lip cross-lip lip=60mm
  run high_lip cart4.fbot high_lip
  e2e_assert_eq high_lip_status "$(status high_lip)" failed-task
  e2e_assert_eq high_lip_over "$(truth high_lip over)" violated

  mission path follow-path
  run path cart4.fbot path
  e2e_assert_eq path_status "$(status path)" completed
  mission payload carry-payload
  # Both carts deliver 2 kg: one drags its four driven wheels sideways to steer, the other has casters.
  run payload4 cart4.fbot payload
  e2e_assert_eq payload4_status "$(status payload4)" completed
  e2e_cmd --name new_cartc -- "$FROB_BIN" design new cart --set rear_left=caster --set rear_right=caster --out cartc.fbot --json --no-daemon
  run payload cartc.fbot payload
  e2e_assert_eq payload_status "$(status payload)" completed

  mission stairs climb-stairs
  run stairs_cart cart4.fbot stairs
  e2e_assert_eq stairs_cart_status "$(status stairs_cart)" failed-task
  run stairs_quad quad.fbot stairs
  run slope_cart cart4.fbot holds
  run slope_quad quad.fbot holds

  # This cart has no battery, and the answer says so.
  mission charge return-with-charge
  e2e_cmd --name check_charge -- "$FROB_BIN" task check charge.ftask --json --no-daemon
  run charge cart4.fbot charge
  e2e_assert_eq charge_status "$(status charge)" unknown
  e2e_assert_eq charge_home "$(truth charge home)" satisfied
  e2e_assert_eq charge_battery "$(truth charge charge)" unknown
fi

if [[ "$parts" == *" memory "* ]]; then
  e2e_step memory "A run of 4,000 s needs no more memory than one of 10 s"
  cat > most.py <<'PYTHON'
"""most.py FILE COMMAND...: runs the command and writes the most memory it held, in MiB."""
import resource, subprocess, sys
done = subprocess.run(sys.argv[2:])
most = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
open(sys.argv[1], 'w').write(str(most / (2**20 if sys.platform == 'darwin' else 2**10)))
sys.exit(done.returncode)
PYTHON
  # On Linux the allocator gives each thread an arena of its own, and equal runs then differ by up to 60 MiB.
  export MALLOC_ARENA_MAX=1
  for seconds in 10 4000; do
    # The friction of the engine lets the box creep down by 20 mm in 1,000 s, so it gets a metre.
    edit "for_$seconds" holds ".horizon_ticks = $((50 * seconds)) | del(.requirements[].window_ticks) | (.requirements[] | select(.name == \"still\") | .threshold) = \"1m\""
    e2e_cmd --name "stand_$seconds" -- python3 most.py "$seconds.mib" "$FROB_BIN" sim run slider.xml --tier referee --mission "for_$seconds.ftask" --controller none --key "stand-$seconds" --json --no-daemon
    e2e_assert_num "stand_${seconds}_steps" "$(e2e_get /result/rows/0/steps)" == "$((500 * seconds))" steps
    e2e_metric "stand_${seconds}_memory" "$(cat "$seconds.mib")" MiB --observe
  done
  unset MALLOC_ARENA_MAX
  # One number per step would add 15 MiB, and what the judge reads in every step 240.
  e2e_assert_num memory_grows_by "$(python3 -c 'print(float(open("4000.mib").read()) - float(open("10.mib").read()))')" "<" 8 MiB
fi

if [[ "$parts" == *" worlds "* ]]; then
  e2e_step worlds "Worlds are drawn in range and the same every time, and a new question about them runs nothing"
  mission lip cross-lip lip=14mm
  edit range lip '.randomization = {"lip":{"range":["4mm","40mm"]},"friction":{"range":["0.3","0.9"]},"payload":{"range":["0kg","4kg"]}} | .world.payload = "0kg"'
  e2e_cmd --name range_64 -- "$FROB_BIN" eval run cart4.fbot --mission range.ftask --worlds 64 --run-seed 3 --workers 4 --key range --json --no-daemon
  cp "$E2E_LAST_STDOUT" range.json
  e2e_assert_num range_rows "$(jq '.result.rows|length' range.json)" == 64 worlds
  e2e_assert_eq range_in_range "$(jq '[.result.rows[].drawn|(.lip|rtrimstr("mm")|tonumber) as $h|(.friction|tonumber) as $mu|(.payload|rtrimstr("kg")|tonumber) as $m
    |$h >= 4 and $h <= 40 and $mu >= 0.3 and $mu <= 0.9 and $m >= 0 and $m <= 4]|all' range.json)" true
  e2e_assert_num range_different "$(jq '[.result.rows[].drawn.lip]|unique|length' range.json)" ">=" 60 heights
  e2e_metric range_completed "$(jq '.result.designs[0].counts.completed' range.json)" worlds --observe
  while IFS=$'\t' read -r world lip friction payload end requirement margin; do
    printf 'world %s: lip %s, friction %s, payload %s: %s, nearest %s with margin %s\n' "$world" "$lip" "$friction" "$payload" "$end" "$requirement" "$margin"
  done < <(jq -r '.result.rows[]|[.world, .drawn.lip, .drawn.friction, .drawn.payload, .status, (.decided.requirement // "-"), (.decided.margin // "-")]|@tsv' range.json)
  # A higher lip is no easier: a cart that fails at one height and friction does not pass both higher and more slippery.
  e2e_metric range_out_of_order "$(jq '[.result.rows[]|{h: (.drawn.lip|rtrimstr("mm")|tonumber), mu: (.drawn.friction|tonumber), ok: (.status == "completed")}]
    | [.[] as $a | .[] as $b | select($a.ok and ($b.ok|not) and $b.h < $a.h and $b.mu > $a.mu)]|length' range.json)" pairs --observe

  # Another process with an empty ledger draws and runs the same.
  e2e_cmd --name range_other -- env "FROB_STORE=$E2E_WORK_DIR/other.db" "$FROB_BIN" eval run cart4.fbot --mission range.ftask --worlds 8 --run-seed 3 --key range --json --no-daemon
  e2e_assert_digest_eq range_other_same "$(digest .result.rows "$E2E_LAST_STDOUT")" "$(digest '.result.rows[:8]' range.json)"
  edit asked range '.study = {"target_rate":0.9}'
  e2e_cmd --name asked -- "$FROB_BIN" eval run cart4.fbot --mission asked.ftask --worlds 64 --run-seed 3 --key asked --json --no-daemon
  e2e_assert_json asked_ran /result/ran 0
  e2e_assert_digest_eq asked_rows "$(digest .result.rows "$E2E_LAST_STDOUT")" "$(digest .result.rows range.json)"
  e2e_expect_refusal FROB-REF-803 7 -- "$FROB_BIN" eval run cart4.fbot --mission asked.ftask --worlds 64 --run-seed 3 --workers 4 --key range --json --no-daemon
  mcp mcp_range eval_run '{"design":"cart4.fbot","mission":"range.ftask","worlds":64,"run_seed":"3","idempotency_key":"mcp-range"}'
  e2e_assert_num mcp_range_ran "$(jq .result.ran mcp_range.json)" == 0 cells
  e2e_assert_eq mcp_range_same "$(jq -r .result.result_id mcp_range.json)" "$(jq -r .result.result_id range.json)"
  e2e_cmd --name batch -- "$FROB_BIN" sim run --designs cart4.fbot --worlds-per-design 64 --tier batch-cpu --mission range.ftask --seed 3 --key batch --json --no-daemon
  e2e_assert_json batch_ran /result/ran 0

  # RC2-06: results from the ledger are an estimate. Tested is what every episode gave when it ran again for the answer.
  e2e_assert_eq range_estimated "$(jq -r .evidence.class range.json)" Estimated
  e2e_cmd --name verified -- "$FROB_BIN" eval run cart4.fbot --mission range.ftask --worlds 64 --run-seed 3 --workers 4 --verify --key verified --json --no-daemon
  e2e_assert_json verified_class /evidence/class Tested
  e2e_assert_json verified_found /result/found 64
  e2e_assert_json verified_cells /result/verified/cells 64
  e2e_assert_eq verified_same "$(e2e_get /result/result_id)" "$(jq -r .result.result_id range.json)"
  e2e_cmd --name verified_kept -- "$FROB_BIN" eval run cart4.fbot --mission range.ftask --worlds 64 --run-seed 3 --workers 4 --verify --key verified --json --no-daemon
  e2e_assert_json verified_kept_class /evidence/class Estimated
fi

if [[ "$parts" == *" compare "* ]]; then
  e2e_step compare "Larger wheels cross more of the same lips"
  mission lip cross-lip lip=14mm
  edit lips lip '.randomization = {"lip":{"range":["10mm","36mm"]}} | .study = {"worlds":64}'
  compare() {
    e2e_cmd --name "$1" -- "$FROB_BIN" eval compare --design small.fbot --design cart4.fbot --mission lips.ftask --run-seed 1 --workers 4 --key "$1" --json --no-daemon
  }
  compare rank
  cp "$E2E_LAST_STDOUT" rank.json
  e2e_assert_num rank_worlds "$(jq .result.worlds rank.json)" == 64 worlds
  e2e_assert_eq rank_leader "$(jq -r .result.ranking.leader rank.json)" cart4.fbot
  while IFS=$'\t' read -r design completed; do
    e2e_metric "completed_${design%.fbot}" "$completed" worlds --observe
  done < <(jq -r '.result.ranking.order[]|[.design, .completed]|@tsv' rank.json)
  compare rank_again
  e2e_assert_json rank_again_ran /result/ran 0
  e2e_assert_eq rank_again_same "$(e2e_get /result/result_id)" "$(jq -r .result.result_id rank.json)"
  mcp mcp_rank eval_compare '{"design":["small.fbot","cart4.fbot"],"mission":"lips.ftask","run_seed":"1","idempotency_key":"mcp-rank"}'
  e2e_assert_eq mcp_rank_same "$(jq -r .result.result_id mcp_rank.json)" "$(jq -r .result.result_id rank.json)"
fi
