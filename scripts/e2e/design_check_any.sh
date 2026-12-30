#!/usr/bin/env bash
# e2e: bead=RC2-13 milestone=M1 labels=m1,referee,design,verb:design.check gates= seed=0 timeout_s=3600 needs=cpu plants=nc-2894,nc-2895
# Builds nothing. FROB_BIN and FROB_MCP_BIN are an optimised CLI and MCP server with `referee`, FROB_CHECK_SURVEY is
# the example `design_check_survey` of frob-verbs. The two controls need FROB_CHECK_MUTANT, a CLI with debug
# assertions, `referee` and `frob-verbs/planted`.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script design_check_any --verify-plants "$@"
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
e2e_init design_check_any RC2-13 "$@"
if [[ "${E2E_DRY_RUN:-0}" == 1 ]]; then
  printf '[dry-run] %s.sh\n' "$E2E_SCRIPT"
  exit 77
fi
cd "$E2E_WORK_DIR" || exit 1
export FROB_STORE="$E2E_WORK_DIR/cli.db"
table="$E2E_REPO_ROOT/crates/frob-verbs/tests/fixtures/design_check_defects.json"
assets="$E2E_REPO_ROOT/crates/frob-fsim/assets"

yes_if() {
  e2e_assert_eq "$1" "$(jq -r "if ($2) then \"yes\" else \"no\" end" "$E2E_LAST_STDOUT")" yes
}

run() {
  local name="$1"
  shift
  e2e_cmd --name "$name" -- "$FROB_BIN" "$@" --json --no-daemon
  yes_if "${name}_answer" '.ok == true and (.result|type=="object" and length>0)'
}

# A check that has something to say ends with 2. Its time is logged beside the load, never asserted.
look() {
  local name="$1"
  shift
  e2e_metric "${name}_load_average" "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
  e2e_cmd --name "$name" --expect-exit 0,2 -- "$FROB_BIN" design check "$@" --json --no-daemon
  yes_if "${name}_answer" '.ok == true and (.result.stages|length==8) and (.result.findings|type=="array")
    and (.result.verdict|IN("passes","warns","undecided","fails"))'
  e2e_assert_eq "${name}_exit" "$E2E_LAST_EXIT" "$(jq -r 'if (.result.findings|length)>0 then 2 else 0 end' "$E2E_LAST_STDOUT")"
  e2e_metric "${name}_ms" "$(e2e_get /cost/wall_ms)" ms --observe
  cp "$E2E_LAST_STDOUT" "$name.answer"
}

fails_of() {
  jq -c '[.result.findings[]|select(.severity=="fails")|.code]|unique' "$1.answer"
}

mission() {
  jq -c --arg name "$1" '{schema:"frob.task/1",execution_authorized:false,hardware_safety_signoff:false,
    sim_to_real_certified:false,world:.missions[$name]}' "$table" > "$1.ftask"
}

# Four legs worked by hand, the rear ones mirrored, so that every foot carries the same. On a floor that may be ice
# it pushes straight up with a quarter of 12.8 kg, 0.1 m beside its knee. The shank of 1 kg pulls back at 0.05 m. The knee's drive holds
# 9.80665 * (12.8 / 4 * 0.1 - 0.05) = 2.6477955 Nm and is limited to 2 Nm.
hand_worked() {
  {
    printf '<mujoco model="hand"><option timestep="0.002"/><worldbody><body name="trunk" pos="0 0 0.3"><freejoint/>'
    printf '<inertial pos="0 0 0" mass="8" diaginertia="0.1 0.1 0.1"/>'
    local leg x y out in
    for leg in "FL 0.2 0.1" "FR 0.2 -0.1" "RL -0.2 0.1" "RR -0.2 -0.1"; do
      read -r leg x y <<< "$leg"
      if [[ "$leg" == F* ]]; then out="" in="-"; else out="-" in=""; fi
      printf '<body name="%s_thigh" pos="%s %s 0"><joint name="%s_hip" axis="0 1 0"/>' "$leg" "$x" "$y" "$leg"
      printf '<inertial pos="0 0 0" mass="0.2" diaginertia="0.001 0.001 0.001"/>'
      printf '<body name="%s_shank" pos="%s0.1 0 -0.15"><joint name="%s_knee" axis="0 1 0"/>' "$leg" "$out" "$leg"
      printf '<inertial pos="%s0.05 0 -0.075" mass="1" diaginertia="0.002 0.002 0.002"/>' "$in"
      printf '<geom type="sphere" size="0.01" pos="%s0.1 0 -0.14"/></body></body>' "$in"
    done
    printf '</body></worldbody><actuator>'
    for leg in FL FR RL RR; do
      printf '<motor joint="%s_hip" forcelimited="true" forcerange="-9 9"/>' "$leg"
      printf '<motor joint="%s_knee" forcelimited="true" forcerange="-2 2"/>' "$leg"
    done
    printf '</actuator></mujoco>\n'
  } > hand.xml
  printf '%s\n' '{"schema":"frob.task/1","execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false,"world":{"family":"flat"},"randomization":{"friction_scale":[0,1]}}' > ice.ftask
}

# The same assertions on the sound program and on one with a single defect. The program's exit is 2 in both cases,
# so that the number, named after the control, is what catches the defect.
control() {
  local nc="$1"
  local -a driver=("$FROB_BIN")
  if e2e_plant "$nc"; then
    : "${FROB_CHECK_MUTANT:?supply the planted referee CLI}"
    driver=(env "FROB_PLANTED=frob-analyze/$nc" "$FROB_CHECK_MUTANT")
  fi
  e2e_cmd --name "$nc" --expect-exit 2 -- "${driver[@]}" design check hand.xml --mission ice.ftask --json --no-daemon
  yes_if "${nc}_knee_named" '.result.findings[0]|.code=="too-weak-to-stand" and (.links[0]|endswith("_shank"))'
  case "$nc" in
    # Not from the first finding, which repeats the limit of the file: from one that works it out from the share in use.
    nc-2894) e2e_assert_close "${nc}_stated_limit" "$(jq -r '[.result.findings[]|select(.code=="too-weak-on-the-step")|.margin.has]|first' "$E2E_LAST_STDOUT")" 2 abs 0.00001 Nm ;;
    nc-2895) e2e_assert_close "${nc}_torque_by_hand" "$(e2e_get /result/findings/0/margin/needs)" 2.6477955 abs 0.00001 Nm ;;
  esac
}

e2e_step controls "A knee worked out by hand: its limit and the torque it needs"
hand_worked
for defect in nc-2894 nc-2895; do
  if [[ -z "${E2E_PLANT_FAILURE:-}" ]] || e2e_plant "$defect"; then
    control "$defect"
    if e2e_plant "$defect"; then exit 0; fi
  fi
done
if [[ ! -x "$FROB_MCP_BIN" || ! -x "${FROB_CHECK_SURVEY:-}" ]]; then
  e2e_skip "Needs a prebuilt referee FROB_MCP_BIN and FROB_CHECK_SURVEY"
  exit 77
fi

e2e_step templates "Every template as it comes, on both surfaces"
for robot in cart balancer legged; do
  run "new_$robot" design new "$robot" --out "$robot.fbot"
  identity="$(e2e_get /result/design_id)"
  look "check_$robot" "$robot.fbot"
  e2e_assert_json "${robot}_identity" /result/design_id "$identity"
  e2e_assert_eq "${robot}_has_no_failure" "$(fails_of "check_$robot")" '[]'
  # What nobody has stated is an open question and never a pass.
  yes_if "${robot}_open_questions" '(.result.verdict=="undecided") and all(.result.findings[]; (.severity=="unknown")==(.missing!=null))
    and (.result.stages[]|select(.stage=="energy")|.status=="undecided")'
  request="$(jq -cn --arg d "$robot.fbot" '{jsonrpc:"2.0",id:13,method:"tools/call",params:{name:"design_check",arguments:{design:$d}}}')"
  e2e_cmd --name "mcp_$robot" -- env "FROB_STORE=$E2E_WORK_DIR/mcp.db" "$FROB_MCP_BIN" --stdio-once "$request"
  e2e_assert_eq "${robot}_both_surfaces" "$(jq -r --slurpfile cli "check_$robot.answer" \
    '.result.structuredContent.result == $cli[0].result and ($cli[0].result|type=="object")' "$E2E_LAST_STDOUT")" true
done
for legs in 6 8; do
  run "new_legs_$legs" design new legged --set "legs=$legs" --out "legs-$legs.fbot"
  look "check_legs_$legs" "legs-$legs.fbot"
  e2e_assert_eq "legs_${legs}_have_no_failure" "$(fails_of "check_legs_$legs")" '[]'
done

e2e_step imports "A humanoid and a quadruped as their files come"
cp "$assets/g1.urdf" "$assets/quadruped12.xml" "$assets/quadruped12.urdf" .
look check_humanoid g1.urdf
yes_if humanoid_is_judged '(.result.stages|map(select(.status=="not-run"))|length)==0'
for file in quadruped12.xml quadruped12.urdf; do
  name="check_${file/./_}"
  look "$name" "$file"
  e2e_assert_eq "${name}_has_no_failure" "$(fails_of "$name")" '[]'
done

e2e_step refusals "Missions that cannot be read are refused by name"
for name in ramp hall step; do mission "$name"; done
refuse() {
  local name="$1" change="$2" word="$3"
  jq -c "$change" ramp.ftask > "$name.ftask"
  e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" design check cart.fbot --mission "$name.ftask" --json --no-daemon
  e2e_assert_eq "${name}_named" "$(jq -r --arg w "$word" '.refusal|tostring|contains($w)' "$E2E_LAST_STDOUT")" true
}
refuse unknown_value '.world.slop="4deg"' world.slop
refuse wrong_unit '.world.slope="4mm"' world.slope
refuse beyond_range '.world.friction=7' world.friction
refuse nominal_outside '.randomization={slope:{range:["1deg","2deg"]}}' randomization.slope
refuse authorised '.execution_authorized=true' execution_authorized
e2e_expect_refusal FROB-REF-734 5 -- "$FROB_BIN" design check cart.fbot --mission ../ramp.ftask --json --no-daemon
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" design check cart.fbot --mission ramp.json --json --no-daemon
# A range counts at its hard end.
jq -c '.randomization={slope:{range:["10deg","20deg"]}}' ramp.ftask > ranged.ftask
look check_range legged.fbot --mission ranged.ftask
yes_if range_at_its_hard_end '[.result.findings[].used[]?|select(.name=="slope_rad")]|length>0 and all(.[]; .from=="hard end of the mission'"'"'s range" and ((.value-0.349066)|fabs)<1e-6)'

e2e_step defects "Forty robots with one planted defect each"
e2e_assert_eq forty_defects "$(jq -r '[(.defects|length), ([.defects[].robot|sub("\\..*";"")]|group_by(.)|map(length)|unique)]|tostring' "$table")" '[40,[10]]'
found=0
applied=0
unrepairable=0
while IFS= read -r row; do
  id="$(jq -r .id <<< "$row")"
  robot="$(jq -r .robot <<< "$row")"
  code="$(jq -r .code <<< "$row")"
  task="$(jq -r '.mission // empty' <<< "$row")"
  more=()
  if [[ -n "$task" ]]; then more=(--mission "$task.ftask"); fi
  case "$robot" in
    *.*)
      sound="$id-sound.${robot##*.}"
      broken="$id.${robot##*.}"
      cp "$assets/$robot" "$sound"
      python3 - "$sound" "$broken" "$row" <<'PY'
import json, pathlib, sys
source, target, row = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
text = pathlib.Path(source).read_text()
for old, new, times in row["replace"]:
    assert text.count(old) == times, (old, text.count(old), times)
    text = text.replace(old, new)
pathlib.Path(target).write_text(text)
PY
      place=links
      ;;
    *)
      sound="$id-sound.fbot"
      broken="$id.fbot"
      template="$robot"
      set_base=()
      if [[ "$robot" != cart ]]; then template=legged; fi
      if [[ "$robot" == hexapod ]]; then set_base+=(--set legs=6); fi
      while IFS= read -r edit; do set_base+=(--set "$edit"); done < <(jq -r '.base[]?' <<< "$row")
      set_plant=()
      while IFS= read -r edit; do set_plant+=(--set "$edit"); done < <(jq -r '.plant[]' <<< "$row")
      run "${id}_new" design new "$template" ${set_base[@]+"${set_base[@]}"} --out "$sound"
      run "${id}_plant" design edit "$sound" "${set_plant[@]}" --out "$broken"
      place=fields
      ;;
  esac
  look "${id}_sound" "$sound" ${more[@]+"${more[@]}"}
  e2e_assert_eq "${id}_sound_has_no_failure" "$(fails_of "${id}_sound")" '[]'
  e2e_assert_eq "${id}_sound_lacks_it" "$(jq -r --arg c "$code" 'any(.result.findings[]; .code==$c)' "${id}_sound.answer")" false
  look "$id" "$broken" ${more[@]+"${more[@]}"}
  # The first finding that the sound robot does not have. For a failure this is the first of all.
  first="$(jq -c --slurpfile sound "${id}_sound.answer" \
    '[.result.findings[]|select(.code as $c|all($sound[0].result.findings[]; .code!=$c))][0]' "$id.answer")"
  e2e_assert_eq "${id}_found" "$(jq -r '.code // "nothing"' <<< "$first")" "$code"
  e2e_assert_eq "${id}_named" "$(jq -r --arg p "$place" --argjson row "$row" '.[$p][0] as $n|any($row.names[]; .==$n)' <<< "$first")" true
  # Absent where the finding has no margin or the robot has nothing at all of what it needs.
  short_by="$(jq -r '.margin.short_by // empty' <<< "$first")"
  if [[ -n "$short_by" ]]; then e2e_metric "${id}_short_by" "$short_by" 1 --observe; fi
  found=$((found + 1))
  # Every edit offered for every failure, each on its own. The first one runs exactly as it is printed.
  before="$(fails_of "$id")"
  number=0
  while IFS= read -r offer; do
    number=$((number + 1))
    read -r -a words <<< "$(jq -r .command <<< "$offer")"
    e2e_assert_eq "${id}_edit_${number}_command" "${words[0]} ${words[1]} ${words[2]} ${words[3]}" "frob design edit $broken"
    repaired="$id-repaired-$number.fbot"
    if [[ "$number" == 1 ]]; then
      repaired="$id-repaired.fbot"
      e2e_cmd --name "${id}_edit_1" -- "$FROB_BIN" "${words[@]:1}" --no-daemon
    else
      run "${id}_edit_$number" design edit "$broken" --set "$(jq -r '"\(.field)=\(.after)"' <<< "$offer")" --out "$repaired"
    fi
    look "${id}_repaired_$number" "$repaired" ${more[@]+"${more[@]}"}
    after="$(fails_of "${id}_repaired_$number")"
    e2e_assert_eq "${id}_edit_${number}_removes_it" "$(jq -r --slurpfile now "${id}_repaired_$number.answer" \
      '.code as $c|all($now[0].result.findings[]; .code!=$c)' <<< "$offer")" true
    e2e_assert_eq "${id}_edit_${number}_adds_none" "$(jq -nr --argjson a "$after" --argjson b "$before" '($a-$b)|length')" 0
    applied=$((applied + 1))
  done < <(jq -c '.result.findings[]|select(.severity=="fails")|.code as $code|.edits[]|. + {code:$code}' "$id.answer")
  # A failure without an offer says so in words that a program can read.
  e2e_assert_eq "${id}_says_when_no_edit_helps" \
    "$(jq -r 'all(.result.findings[]; .no_single_edit == (.severity=="fails" and (.edits|length)==0))' "$id.answer")" true
  if jq -e 'any(.result.findings[]; .no_single_edit)' "$id.answer" > /dev/null; then unrepairable=$((unrepairable + 1)); fi
done < <(jq -c '.defects[]' "$table")
e2e_assert_eq all_defects_found "$found" 40
e2e_metric repairs_applied "$applied" edits --observe
e2e_metric defects_without_a_single_edit "$unrepairable" robots --observe

e2e_step survey "Two hundred random robots, checked and then held on their slope for five seconds"
e2e_metric survey_load_average "$(python3 -c 'import os; print(os.getloadavg()[0])')" load --observe
e2e_cmd --name survey -- "$FROB_CHECK_SURVEY" 0 200 8
cp "$E2E_LAST_STDOUT" survey.jsonl
count() { jq -s "[.[]|select($1)]|length" survey.jsonl; }
e2e_assert_eq survey_rows "$(count '.index|type=="number"')" 200
e2e_assert_eq survey_errors "$(count 'has("error")')" 0
e2e_assert_num survey_clear_failures "$(count .clear)" ">=" 40
# Short of torque or tipping by more than 2 %: the simulation has to lose the pose too.
e2e_assert_eq survey_failures_that_stood "$(jq -s -c '[.[]|select(.clear and .lost_at_s==null)|.index]' survey.jsonl)" '[]'
e2e_metric survey_passing "$(count '.code==null')" robots --observe
e2e_metric survey_passing_but_lost "$(count '.code==null and .lost_at_s!=null')" robots --observe
