#!/usr/bin/env bash
# e2e: bead=RC2-03 milestone=M1 labels=m1,referee,batch,verb:sim.run gates= seed=31337 timeout_s=1750 needs=cpu plants=slot-key,drop-count,missed-pair
# FROB_BIN and FROB_MCP_BIN must be optimized referee binaries. FROB_BATCH_MUTANT
# is a debug-assertions CLI with referee,frob-verbs/planted, including the
# non-finite test input. Builds nothing. Each invocation owns its ledger.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ ${1:-} == --dry-run || ${E2E_DRY_RUN:-0} == 1 ]]; then
  printf '%s\n' '8 designs x 8 and 32 addresses, 1/4/8 workers, reversed designs, CLI, MCP, 64 solo processes' \
    'Quarantine, contact refusal, solved friction and three planted defects'
  exit 77
fi
: "${FROB_BIN:?set FROB_BIN to the optimized referee CLI}"
: "${FROB_BATCH_MUTANT:?set FROB_BATCH_MUTANT to the referee CLI with frob-verbs/planted}"
FROB_E2E_TOOL="${FROB_E2E_TOOL:-$(dirname "$FROB_BIN")/frob-e2e}"
FROB_MCP_BIN="${FROB_MCP_BIN:-$(dirname "$FROB_BIN")/frob-mcp}"
for bin in "$FROB_BIN" "$FROB_E2E_TOOL" "$FROB_MCP_BIN" "$FROB_BATCH_MUTANT"; do
  if [[ ! -x "$bin" || "$bin" != /* ]]; then
    printf 'Need an absolute executable path, got %s\n' "$bin" >&2
    exit 2
  fi
done
export FROB_BIN FROB_E2E_TOOL FROB_MCP_BIN FROB_BATCH_MUTANT PYTHONDONTWRITEBYTECODE=1
if [[ ${1:-} == --verify-plants ]]; then
  exec bash "$here/run-all.sh" --script sim_run_batch_cpu --verify-plants
fi
if [[ ${1:-} != --bounded ]]; then
  frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
  frob_envelope_run --class E0 --mem-gib 16 --cores 8 --wall-s 1700 -- \
    bash "$here/sim_run_batch_cpu.sh" --bounded "$@"
  exit 0
fi
shift
E2E_SCRATCH_ROOT="${E2E_SCRATCH_ROOT:-$(frob_scratch_dir e2e-cpu-batch)}"
export E2E_SCRATCH_ROOT
e2e_init sim_run_batch_cpu RC2-03 "$@"
cd "$E2E_WORK_DIR" || exit 2
unset FROB_PLANTED FROB_BATCH_NONFINITE_AT
export FROB_STORE="$E2E_WORK_DIR/batch.db"
check="$here/sim_run_batch_cpu.py"
driver=("$FROB_BIN")
forward=(--designs 'box0.xml,box1.xml,box2.xml,box3.xml' --designs 'box4.xml,box5.xml,box6.xml,box7.xml')
reverse=(--designs 'box7.xml,box6.xml,box5.xml,box4.xml' --designs 'box3.xml,box2.xml,box1.xml,box0.xml')
conditions=(--tier batch-cpu --seconds 0.24 --seed "$E2E_SEED" --json --no-daemon)

measure() {
  local name="$1" prefix="$2" item unit
  for item in workers contacts wall_s loading_wall_s stepping_wall_s load_average_1m world_steps_per_second; do
    case "$item" in
      wall_s|loading_wall_s|stepping_wall_s) unit=s ;;
      load_average_1m) unit=load ;;
      world_steps_per_second) unit=steps_per_s ;;
      *) unit=count ;;
    esac
    e2e_metric "${name}_$item" "$(e2e_get "$prefix/$item")" "$unit" --observe
  done
}
batch() {
  local name="$1" key="$2" codes="$3"
  shift 3
  e2e_cmd --name "$name" --expect-exit "$codes" -- "${driver[@]}" sim run "$@" \
    "${conditions[@]}" --key "$key"
  e2e_assert_json "${name}_scope" /evidence/tier batch-cpu
  e2e_assert_json "${name}_precision" /evidence/determinism D2
  measure "$name" /result/batch
  cp "$E2E_LAST_STDOUT" "$name.json"
}
compare() {
  local name="$1" mode="$2" expected="$3" tag="$4" file world want got n=0
  local reference="${5:-base.json}"
  python3 -B "$check" "$mode" "$reference" "$name.json" "$E2E_SEED" "$expected" > "$name.tsv"
  while IFS=$'\t' read -r file world want got; do
    e2e_assert_digest_eq "${name}_${file%.xml}_${world}$tag" "$got" "$want"
    n=$((n + 1))
  done < "$name.tsv"
  e2e_assert_num "${name}_pairs" "$n" == "$expected" worlds
}

e2e_step inputs "Eight different masses, dampers and starting heights, plus an unsupported pair"
e2e_cmd --name inputs -- python3 -B "$check" fixtures
for file in box{0..7}.xml pair.xml nominal.ftask half.ftask; do
  e2e_assert_file "input_${file%.*}" "$file"
done
e2e_step baseline "64 addressed worlds under the registered contact profile"
if e2e_plant slot-key; then
  driver=(env FROB_PLANTED=frob-verbs/nc-2872 "$FROB_BATCH_MUTANT")
fi
batch base base 0 "${forward[@]}" --worlds-per-design 8 --workers 1
e2e_assert_json baseline_population /result/batch/population 64
e2e_assert_json baseline_completed /result/batch/completed 64
e2e_assert_json baseline_workers /result/batch/workers 1
ticks="$(python3 -B "$check" ticks)"
profile="$(python3 -B "$check" default-profile)"
e2e_assert_json baseline_world_steps /result/steps "$((64 * ticks))"
e2e_assert_json baseline_profile /result/batch/contact_profile/name "$profile"

if [[ -z ${E2E_PLANT_FAILURE:-} ]] || e2e_plant slot-key; then
  e2e_step order "A permutation of the designs preserves each named state"
  batch reversed reversed 0 "${reverse[@]}" --worlds-per-design 8 --workers 4
  compare reversed compare 64 :slot-key
fi
if e2e_plant slot-key; then exit 0; fi

# The debug binary can round a step differently. Compare unaffected worlds
# with that exact binary running clean and keep its traces in a separate store.
e2e_step debug "The unplanted debug build supplies the peer digests"
driver=("$FROB_BATCH_MUTANT")
FROB_STORE="$E2E_WORK_DIR/debug.db" batch debug-base debug-base 0 "${forward[@]}" --worlds-per-design 8 --workers 4
driver=("$FROB_BIN")

if [[ -z ${E2E_PLANT_FAILURE:-} ]] || e2e_plant drop-count; then
  e2e_step quarantine "The first control of box1 in world 5 is non-finite, its 63 peers stay equal"
  driver=(env FROB_BATCH_NONFINITE_AT=13 "$FROB_BATCH_MUTANT")
  if e2e_plant drop-count; then
    driver=(env FROB_BATCH_NONFINITE_AT=13 FROB_PLANTED=frob-verbs/nc-2873 "$FROB_BATCH_MUTANT")
  fi
  batch quarantine quarantine 2 "${forward[@]}" --worlds-per-design 8 --workers 4
  e2e_assert_json population:drop-count /result/batch/population 64
  e2e_assert_json isolated /result/batch/quarantined 1
  e2e_assert_json named /result/batch/rows/13/world 5
  e2e_assert_json first_bad_tick /result/batch/rows/13/first_bad_tick 1
  compare quarantine quarantine 63 '' debug-base.json
  driver=("$FROB_BIN")
fi
if e2e_plant drop-count; then exit 0; fi

e2e_step collision "The two height fields must fail as in the solo scene and leave a healthy peer"
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" sim run pair.xml --tier referee \
  --seconds 0.24 --key pair-alone --json --no-daemon
e2e_assert_json solo_pair_count /refusal/observed 1
pair_reference=base.json
if e2e_plant missed-pair; then
  driver=(env FROB_PLANTED=frob-fsim/nc-2874 "$FROB_BATCH_MUTANT")
  pair_reference=debug-base.json
fi
batch pair pair 0,2 --designs pair.xml,box0.xml --workers 2
e2e_assert_json stopped:missed-pair /result/batch/rows/0/status refused
e2e_assert_json pair_count:missed-pair /result/batch/refused 1
e2e_assert_json held:missed-pair /result/batch/rows/0/first_bad_tick 1
e2e_assert_json refusal:missed-pair /result/batch/rows/0/refusal/code FROB-REF-802
e2e_assert_json peer_completed /result/batch/rows/1/status completed
e2e_assert_digest_eq pair_peer "$(e2e_get /result/batch/rows/1/final_state_digest)" \
  "$(e2e_get --file "$pair_reference" /result/batch/rows/0/final_state_digest)"
if e2e_plant missed-pair; then exit 0; fi

e2e_step workers "A new key measures a new execution, a changed worker count alone replays"
for width in 4 8; do
  batch "width$width" "width$width" 0 "${forward[@]}" --worlds-per-design 8 --workers "$width"
  e2e_assert_json "workers_$width" /result/batch/workers "$width"
  e2e_assert_json "same_run_$width" /result/run "$(e2e_get --file base.json /result/run)"
  e2e_assert_json "same_states_$width" /result/reproduced true
  compare "width$width" compare 64 ''
done
batch again base 0 "${forward[@]}" --worlds-per-design 8 --workers 8
e2e_assert_json stored_receipt /idempotent_replay true
e2e_assert_json original_trace /result/trace "$(e2e_get --file base.json /result/trace)"
e2e_assert_json original_measurement /result/batch/workers 1
for width in 9 512; do
  # Retry the baseline experiment. The width is outside its identity and still subject to E0.
  e2e_expect_refusal FROB-REF-761 4 -- "$FROB_BIN" sim run "${forward[@]}" --worlds-per-design 8 \
    "${conditions[@]}" --workers "$width" --key base
  e2e_assert_json "worker_limit_$width" /refusal/pointer /workers
  e2e_assert_json "worker_time_$width" /cost/wall_ms 0
  observed="$(e2e_get /refusal/observed)"
  required="$(e2e_get /refusal/required)"
  e2e_assert_eq "worker_value_$width" "${observed%% devices=*}" "${observed%% cores=*} cores=$width"
  e2e_assert_eq "worker_budget_$width" "${required%% devices=*}" 'E0 memory=16 GiB cores=8'
done
for width in 0 513; do
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" sim run box0.xml "${conditions[@]}" \
    --workers "$width" --key "invalid-$width"
done

e2e_step mcp "MCP returns all 64 and 256 addressed states from the CLI experiments"
batch wide wide 0 "${forward[@]}" --worlds-per-design 32 --workers 4
e2e_assert_json wide_completed /result/batch/completed 256
for per in 8 32; do
  reference=base.json
  if [[ $per == 32 ]]; then reference=wide.json; fi
  name="mcp$((8 * per))"
  request="$(python3 -B "$check" request "$E2E_SEED" "$per")"
  e2e_cmd --name "$name" -- env "FROB_STORE=$E2E_WORK_DIR/mcp.db" "$FROB_MCP_BIN" --stdio-once "$request"
  e2e_assert_json "${name}_ok" /result/isError false
  e2e_assert_json "${name}_run" /result/structuredContent/result/run "$(e2e_get --file "$reference" /result/run)"
  e2e_assert_json "${name}_completed" /result/structuredContent/result/batch/completed "$((8 * per))"
  measure "$name" /result/structuredContent/result/batch
  cp "$E2E_LAST_STDOUT" "$name.json"
  compare "$name" compare "$((8 * per))" '' "$reference"
done

e2e_step solo "Three seeded addresses first, then the remaining 61 in new processes"
python3 -B "$check" sample base.json "$E2E_SEED" > addresses.tsv
n=0
picked=0
while IFS=$'\t' read -r selection file world ident want; do
  tag="${selection}_${file%.xml}_$world"
  batch "$tag" "$tag" 0 "$file" --world-addr "$world" --workers 1
  got="$(python3 -B "$check" solo "$tag.json" "$E2E_SEED" "$file" "$ident" "$world")"
  e2e_assert_digest_eq "${tag}_digest" "$got" "$want"
  if [[ "$selection" == sample ]]; then picked=$((picked + 1)); fi
  n=$((n+1))
done < addresses.tsv
e2e_assert_num selected "$picked" == 3 worlds
e2e_assert_num all_solo "$n" == 64 worlds

e2e_step friction "Read the solved coefficients under both robots, including the unnamed G1 floor"
for robot in g1 quadruped-12; do
  pose=("$robot" --hold home --contact-profile round-newton)
  if [[ "$robot" == g1 ]]; then pose+=(--scene flat); fi
  batch "nominal-$robot" "nominal-$robot" 0 "${pose[@]}" --task nominal.ftask --workers 1
  e2e_assert_json "${robot}_task_profile" /result/batch/contact_profile/name round-newton
  nominal="$(e2e_get /result/batch/rows/0/first_floor_friction)"
  e2e_assert_num "${robot}_load_bearing" "$nominal" '>' 0 friction
  batch "half-$robot" "half-$robot" 0 "${pose[@]}" --task half.ftask --workers 1
  e2e_assert_json "${robot}_range" /result/batch/randomization/friction_scale/0 0.5
  e2e_assert_close "${robot}_solved_friction" "$(e2e_get /result/batch/rows/0/first_floor_friction)" \
    "$(python3 -c 'import sys; print(float(sys.argv[1]) / 2)' "$nominal")" abs 1e-12 friction
done
