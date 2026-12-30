#!/usr/bin/env bash
# e2e: bead=RC2-11 milestone=M1 labels=m1,referee,verb:eval.run,verb:eval.compare,verb:run.show,verb:sim.replay gates=GATE-ARENA-01,GATE-QUAL-01 seed=1 timeout_s=3600 needs=cpu plants=nc-2898,nc-2899,nc-2900,nc-2901,nc-2902,nc-2903
# Builds nothing. FROB_BIN and FROB_MCP_BIN are an optimised CLI and MCP server with `referee`. The controls need
# FROB_CELLS_MUTANT, a CLI with debug assertions, `referee` and `frob-verbs/planted`.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script cell_executor --verify-plants "$@"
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
e2e_init cell_executor RC2-11 "$@"
if [[ "${E2E_DRY_RUN:-0}" == 1 ]]; then
  printf '[dry-run] %s.sh\n' "$E2E_SCRIPT"
  exit 77
fi
cd "$E2E_WORK_DIR" || exit 1
export FROB_STORE="$E2E_WORK_DIR/whole.db"
cp "$E2E_REPO_ROOT"/fixtures/flagship/cart-{60,75}.xml "$E2E_REPO_ROOT/crates/frob-verbs/tests/fixtures/slider.xml" .
sed 's/-1.2 1.2/-0.9 0.9/' cart-60.xml > cart-weak.xml
sed 's/qvel="2 /qvel="1e200 /' slider.xml > hot.xml

frob=("$FROB_BIN")
if [[ -n "${E2E_PLANT_FAILURE:-}" ]]; then
  owner="frob-arena"
  if e2e_plant nc-2903; then owner="frob-verbs"; fi
  frob=(env "FROB_PLANTED=$owner/$E2E_PLANT_FAILURE" "${FROB_CELLS_MUTANT:?supply the planted referee CLI}")
fi
# plan NAME EXITS PLAN ARGUMENTS...: a run of PLAN.jsonl under the key NAME. The answer is kept as NAME.json.
plan() {
  local name="$1" exits="$2" file="$3"
  shift 3
  e2e_cmd --name "$name" --expect-exit "$exits" -- "${frob[@]}" eval run --cells "$file.jsonl" --key "$name" "$@" --json --no-daemon
  cp "$E2E_LAST_STDOUT" "$name.json"
}
# count NAME LINE...: how many different cells these lines of a plan are. Nothing runs.
count() {
  local name="$1"
  shift
  printf '%s\n' "$@" > "$name.jsonl"
  plan "$name" 0 "$name" --estimate
  distinct="$(e2e_get /result/estimate/distinct)"
}
# rows ANSWER...: every cell with what it gave, in the order of the ids.
rows() {
  jq -r '.result.rows[]|[.cell, .status, .steps, .final_digest]|@tsv' "$@" | LC_ALL=C sort
}

e2e_step controls "What the address of a cell holds, who is counted, how strict a ranking is, and no result for half an episode"
box='{"design":"slider.xml","scene":"flat:0.4"'
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2898; then
  # Half of the time in half steps: as many steps, so that only the step tells the two cells apart.
  count step "$box,\"seconds\":\"4\"}" "$box,\"half_step\":true,\"seconds\":\"2\"}"
  e2e_assert_num "half_the_step_is_another_cell:nc-2898" "$distinct" == 2 cells
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2899; then
  count draws "$box,\"worlds\":64}"
  e2e_assert_num "every_draw_is_another_cell:nc-2899" "$distinct" == 64 cells
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2900; then
  count mission "$box}" "$box,\"task\":\"none\"}"
  e2e_assert_num "another_mission_is_another_cell:nc-2900" "$distinct" == 2 cells
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2901; then
  # Its square overflows, so the solver gives up on this box in the first step.
  echo '{"design":"hot.xml","scene":"flat:0.4","hold":"home"}' > hot.jsonl
  plan hot 0 hot
  e2e_assert_json hot_is_quarantined /result/counts/quarantined 1
  e2e_assert_eq "a_quarantined_cell_counts:nc-2901" "$(jq -c '.result.designs[0].completed_share' hot.json)" 0
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2902; then
  e2e_cmd --name level -- "${frob[@]}" eval compare --design cart-60.xml --design cart-75.xml --design cart-weak.xml \
    --task sill-crossing --worlds 1 --run-seed 1 --key level --json --no-daemon
  # Any of the three could have led, so there are three pairs.
  e2e_assert_close "the_level_is_for_every_pair:nc-2902" "$(e2e_get /result/ranking/level_of_a_duel)" 0.016666666667 abs 1e-9
fi
if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant nc-2903; then
  echo "$box,\"seconds\":\"3600\"}" > hour.jsonl
  plan hour 0,2 hour --budget wall_s=5
  e2e_assert_json "half_an_episode_has_no_result:nc-2903" /result/rows/0/status not-run
fi
if [[ -n "${E2E_PLANT_FAILURE:-}" ]]; then exit 0; fi
if [[ ! -x "$FROB_MCP_BIN" ]]; then
  e2e_skip "Needs a prebuilt referee FROB_MCP_BIN"
  exit 77
fi

e2e_step plan "1,000 cells of six robots in one plan: estimated, run once, and asked for again"
"$FROB_BIN" design new cart --set rear_left=driven --set rear_right=driven --out cart4.fbot --json --no-daemon > /dev/null
"$FROB_BIN" design new balancer --out two.fbot --json --no-daemon > /dev/null
cat > plan.jsonl <<'JSON'
{"design":"cart-60.xml","task":"sill-crossing","run_seed":"1","worlds":167}
{"design":"cart-75.xml","task":"sill-crossing","run_seed":"1","worlds":167}
{"design":"quadruped-12","hold":"home","seconds":"1","run_seed":"1","worlds":167}
{"design":"cart4.fbot","controller":"auto","seconds":"2","run_seed":"1","worlds":167}
{"design":"two.fbot","controller":"auto","seconds":"2","run_seed":"1","worlds":166}
{"design":"slider.xml","scene":"flat:0.4","hold":"home","seconds":"1","run_seed":"1","worlds":166}
JSON
export FROB_STORE="$E2E_WORK_DIR/thousand.db"
plan before 0 plan --estimate
e2e_assert_json before_distinct /result/estimate/distinct 1000
e2e_assert_json before_to_run /result/estimate/to_run 1000
e2e_assert_num before_never_run "$(jq '.result.estimate.never_run_here|length' before.json)" == 6 designs
e2e_assert_eq estimate_writes_nothing "$(if [[ -e "$FROB_STORE" ]]; then echo ledger; else echo none; fi)" none
plan whole 0 plan --workers 4
e2e_assert_json whole_complete /result/complete true
e2e_assert_json whole_ran /result/ran 1000
e2e_assert_num whole_counts "$(jq '[.result.counts[]]|add' whole.json)" == 1000 cells
e2e_assert_num whole_no_solver_failure "$(jq '.result.counts|.quarantined + .refused + .unknown' whole.json)" == 0 cells
while read -r name value unit; do
  e2e_metric "whole_$name" "$value" "$unit" --observe
done < <(jq -r '.result|(.speed|"steps \(.steps) steps", "wall \(.wall_s) s", "rate \(.steps_per_s) steps/s", "load \(.load_one_minute // 0) load"),
  (.designs|to_entries[]|"share_\(.key) \(.value.completed_share) 1")' whole.json)
plan after 0 plan --estimate --workers 4
e2e_assert_json after_stored /result/estimate/stored 1000
e2e_assert_json after_to_run /result/estimate/to_run 0
plan again 0 plan --workers 4
e2e_assert_json again_ran /result/ran 0
e2e_assert_json again_found /result/found 1000
e2e_assert_eq again_same_result "$(e2e_get /result/result_id)" "$(jq -r .result.result_id whole.json)"
e2e_metric again_wall "$(e2e_get /result/speed/wall_s)" s --observe
e2e_cmd --name same_key -- "$FROB_BIN" eval run --cells plan.jsonl --key whole --workers 4 --json --no-daemon
e2e_assert_json same_key_replays /idempotent_replay true
rows whole.json > whole.tsv

e2e_step resume "Three kills in the middle of the plan lose nothing but the cells that were running"
cat > cut.py <<'PYTHON'
"""cut.py SECONDS COMMAND...: kills the command if it still runs after SECONDS, and then exits with 137."""
import subprocess, sys

child = subprocess.Popen(sys.argv[2:])
try:
    sys.exit(child.wait(float(sys.argv[1])))
except subprocess.TimeoutExpired:
    child.kill()
    child.wait()
    sys.exit(137)
PYTHON
export FROB_STORE="$E2E_WORK_DIR/cut.db"
seconds="$(jq '[.result.speed.wall_s / 4, 2]|max' whole.json)"
kills=0; stored=0
for try in $(seq 1 12); do
  e2e_cmd --name "cut_$try" --expect-exit 0,137 -- python3 cut.py "$seconds" "$FROB_BIN" eval run --cells plan.jsonl --workers 4 --key cut --json --no-daemon
  if [[ "$E2E_LAST_EXIT" != 137 ]]; then break; fi
  if [[ ! -e "$FROB_STORE" ]]; then seconds="$(jq -n "$seconds * 1.5")"; continue; fi
  plan "left_$try" 0 plan --estimate
  now="$(e2e_get /result/estimate/stored)"
  # A kill before the first new result says nothing about resuming.
  if (( now == stored )); then seconds="$(jq -n "$seconds * 1.5")"; continue; fi
  stored="$now"; kills=$((kills + 1))
  e2e_metric "kill_${kills}_stored" "$stored" cells --observe
  if (( kills == 3 )); then break; fi
done
e2e_assert_num three_kills "$kills" == 3 kills
e2e_assert_num killed_in_the_middle "$stored" "<" 1000 cells
plan cut 0 plan --workers 4
e2e_assert_json cut_found /result/found "$stored"
e2e_assert_json cut_ran /result/ran "$((1000 - stored))"
e2e_assert_eq cut_same_result "$(e2e_get /result/result_id)" "$(jq -r .result.result_id whole.json)"
rows cut.json > cut.tsv
e2e_assert_eq cut_same_rows "$(cmp cut.tsv whole.tsv && echo same)" same

e2e_step alone "Twenty cells run alone in new processes, from the ledger and without the files of their robots"
export FROB_STORE="$E2E_WORK_DIR/thousand.db"
mkdir files
mv ./*.fbot ./*.xml files/
i=0
while IFS=$'\t' read -r cell _ steps digest; do
  i=$((i + 1))
  e2e_cmd --name "alone_$i" -- "$FROB_BIN" sim replay "$cell" --digest-every "$steps" --key "alone-$i" --json --no-daemon
  e2e_assert_json "alone_${i}_bitwise" /result/result Bitwise
  e2e_assert_digest_eq "alone_${i}_state" "$(e2e_get /result/digests/0/digest)" "$digest"
done < <(python3 -c 'import random, sys; lines = open("whole.tsv").readlines(); sys.stdout.writelines(random.Random(int(sys.argv[1])).sample(lines, 20))' "$E2E_SEED")
e2e_assert_num alone "$i" == 20 cells
IFS=$'\t' read -r cell _ steps digest < <(jq -r '[.result.rows[]|select(.steps == 500)][0]|[.cell, .status, .steps, .final_digest]|@tsv' whole.json)
e2e_cmd --name show -- "$FROB_BIN" run show "$cell" --json --no-daemon
e2e_assert_digest_eq show_digest "$(e2e_get /result/results/0/final_digest)" "$digest"
jq -S -c .result "$E2E_LAST_STDOUT" > show.json
e2e_cmd --name steps -- "$FROB_BIN" sim replay "$cell" --digest-every 100 --dump-step 200 --key steps --json --no-daemon
e2e_assert_eq steps_ticks "$(jq -c '[.result.digests[].tick]' "$E2E_LAST_STDOUT")" '[100,200,300,400,500]'
e2e_assert_digest_eq steps_last "$(e2e_get /result/digests/4/digest)" "$digest"
e2e_assert_digest_eq steps_state "$(e2e_get /result/state/digest)" "$(e2e_get /result/digests/1/digest)"
mv files/* .

e2e_step order "Neither the workers, the order of a plan nor the cells beside it change a result"
# The first ten worlds of each robot, each on a line of its own, and all lines shuffled.
python3 - <<'PYTHON'
import json, random

lines = [{**line, 'worlds': 1, 'world': w} for line in map(json.loads, open('plan.jsonl')) for w in range(10)]
random.Random(5).shuffle(lines)
open('mixed.jsonl', 'w').writelines(json.dumps(line) + '\n' for line in lines)
PYTHON
for workers in 1 8; do
  FROB_STORE="$E2E_WORK_DIR/workers$workers.db" plan "workers_$workers" 0 mixed --workers "$workers"
  e2e_assert_json "workers_${workers}_ran" /result/ran 60
  rows "workers_$workers.json" > part.tsv
  e2e_assert_num "workers_${workers}_same" "$(LC_ALL=C comm -12 part.tsv whole.tsv | wc -l | tr -d ' ')" == 60 cells
done
FROB_STORE="$E2E_WORK_DIR/batch.db" e2e_cmd --name batch -- "$FROB_BIN" sim run quadruped-12 --hold home --tier batch-cpu --worlds 8 --seconds 1 --seed 1 \
  --workers 2 --key batch --json --no-daemon
e2e_assert_eq a_cell_is_a_world_of_sim_run "$(jq -c '[.result.batch.rows[].terminal_digest]' "$E2E_LAST_STDOUT")" \
  "$(jq -c '[.result.rows[]|select(.design|startswith("m:"))][:8]|map(.final_digest)' whole.json)"

e2e_step budget "A request that is cut short says so and prints the command that finishes it"
export FROB_STORE="$E2E_WORK_DIR/budget.db"
plan budget 2 mixed --workers 2 --budget cells=10
e2e_assert_json budget_complete /result/complete false
e2e_assert_json budget_ran /result/ran 10
e2e_assert_json budget_left /result/counts/not-run 50
finish="$(e2e_get /result/finish)"
read -ra words <<< "$finish"
e2e_cmd --name finish -- "$FROB_BIN" "${words[@]:1}" --no-daemon
e2e_assert_json finish_complete /result/complete true
e2e_assert_json finish_found /result/found 10
e2e_assert_eq finish_same_result "$(e2e_get /result/result_id)" "$(jq -r .result.result_id workers_1.json)"
head -n 59 mixed.jsonl > shorter && mv shorter mixed.jsonl
e2e_expect_refusal FROB-REF-803 7 -- "$FROB_BIN" eval run --cells mixed.jsonl --workers 2 --budget cells=10 --key budget --json --no-daemon
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" eval run --cells mixed.jsonl --budget gpu_s=1 --key gpu --json --no-daemon
e2e_expect_refusal FROB-REF-761 4 -- "$FROB_BIN" eval run --cells mixed.jsonl --workers 9 --key nine --json --no-daemon
echo '{"design":"slider.xml","speed":3}' > odd.jsonl
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" eval run --cells odd.jsonl --key odd --json --no-daemon
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" run show "cell:$(printf '0%.0s' {1..64})" --json --no-daemon

e2e_step compare "Three carts over 256 sills. What the plan has run is found, and a second request runs nothing"
export FROB_STORE="$E2E_WORK_DIR/thousand.db"
compare() {
  e2e_cmd --name "$1" -- "$FROB_BIN" eval compare --design cart-60.xml --design cart-75.xml --design cart-weak.xml \
    --task sill-crossing --worlds 256 --run-seed 1 --workers 4 --key "$1" --json --no-daemon
}
compare rank
cp "$E2E_LAST_STDOUT" rank.json
e2e_assert_json rank_found /result/found 334
e2e_assert_json rank_ran /result/ran 434
e2e_assert_json rank_worlds /result/ranking/worlds_used 256
e2e_assert_num rank_order "$(jq '.result.ranking.order|length' rank.json)" == 3 designs
e2e_assert_eq rank_sorted "$(jq '[.result.ranking.order[].crossed]|. == (sort|reverse)' rank.json)" true
e2e_metric rank_wall "$(e2e_get /result/speed/wall_s)" s --observe
e2e_metric rank_load "$(jq '.result.speed.load_one_minute // 0' rank.json)" load --observe
while IFS=$'\t' read -r design crossed; do
  e2e_metric "crossed_${design%.xml}" "$crossed" worlds --observe
done < <(jq -r '.result.ranking.order[]|[.design, .crossed]|@tsv' rank.json)
compare rank_again
e2e_assert_json rank_again_ran /result/ran 0
e2e_assert_eq rank_again_same "$(e2e_get /result/result_id)" "$(jq -r .result.result_id rank.json)"
e2e_expect_refusal FROB-REF-724 5 -- "$FROB_BIN" eval compare --design cart-60.xml --design cart-75.xml --scene flat --key scene --json --no-daemon
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" eval compare --design cart-60.xml --design cart-75.xml --key bare --json --no-daemon

e2e_step mcp "The MCP server finds the same cells and answers the same"
# mcp NAME TOOL ARGUMENTS: one call against the ledger of the thousand cells.
mcp() {
  e2e_cmd --name "$1" -- "$FROB_MCP_BIN" --stdio-once "$(jq -cn --arg tool "$2" --argjson arguments "$3" '{jsonrpc:"2.0",id:1,method:"tools/call",params:{name:$tool,arguments:$arguments}}')"
  jq -c .result.structuredContent "$E2E_LAST_STDOUT" > "$1.json"
}
mcp mcp_plan eval_run '{"cells":"plan.jsonl","idempotency_key":"mcp-plan"}'
e2e_assert_num mcp_plan_ran "$(jq .result.ran mcp_plan.json)" == 0 cells
e2e_assert_eq mcp_plan_same "$(jq -r .result.result_id mcp_plan.json)" "$(jq -r .result.result_id whole.json)"
mcp mcp_show run_show "{\"run\":\"$cell\"}"
e2e_assert_eq mcp_show_same "$(jq -S -c .result mcp_show.json)" "$(cat show.json)"
mcp mcp_replay sim_replay "{\"episode\":\"$cell\",\"idempotency_key\":\"mcp-replay\"}"
e2e_assert_eq mcp_replay_bitwise "$(jq -r .result.result mcp_replay.json)" Bitwise
mcp mcp_rank eval_compare '{"design":["cart-60.xml","cart-75.xml","cart-weak.xml"],"task":"sill-crossing","worlds":256,"run_seed":"1","idempotency_key":"mcp-rank"}'
e2e_assert_eq mcp_rank_same "$(jq -r .result.result_id mcp_rank.json)" "$(jq -r .result.result_id rank.json)"
