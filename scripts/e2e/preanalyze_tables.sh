#!/usr/bin/env bash
# e2e: bead=N24b-06 milestone=M1 labels=m1,arena,verb:eval.preanalyze gates=GATE-ARENA-05 seed=1 timeout_s=3500 needs=cpu plants=nc-2912,nc-2913
# FROB_BIN and FROB_MCP_BIN are a CLI and an MCP server; no feature is needed. The two controls need
# FROB_PREANALYZE_MUTANT, a CLI with debug assertions and `frob-verbs/planted`.
# FROB_G1_BIN is a built `g1_known_answers` with `gauntlet-mutations`; without it the last step asks cargo for one.
# FROB_REFERENCE_BIN is the built example `preanalysis_reference`; without it cargo is asked for that too.
# With --mutants the receipt of the last step covers the registered mutations.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ "${1:-}" == --verify-plants ]]; then
  shift
  exec bash "$here/run-all.sh" --script preanalyze_tables --verify-plants "$@"
fi
mutations=()
if [[ "${1:-}" == --mutants ]]; then
  shift
  mutations=(--mutations)
fi
if [[ "${1:-}" != --dry-run ]]; then
  if [[ ! -x "${FROB_BIN:-}" ]]; then
    echo "Set FROB_BIN to the prebuilt CLI." >&2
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
e2e_init preanalyze_tables N24b-06 "$@"
cd "$E2E_WORK_DIR" || exit 1
rule=paired-clopper-pearson/1
record=/result
committed="$E2E_REPO_ROOT/registries/preanalysis/paired-clopper-pearson-1.toml"
frob=("$FROB_BIN")
if [[ -n "${E2E_PLANT_FAILURE:-}" ]]; then
  frob=(env "FROB_PLANTED=frob-arena/$E2E_PLANT_FAILURE" "${FROB_PREANALYZE_MUTANT:?supply the planted CLI}")
fi

# ask NAME ARGUMENT...: the answer goes to NAME.json.
ask() {
  local name="$1"
  shift
  e2e_cmd --name "$name" -- "${frob[@]}" eval preanalyze --rule "$rule" "$@" --json --no-daemon
  cp "$E2E_LAST_STDOUT" "$name.json"
}

# counts NAME PROMOTE INFERIOR TIE INCONCLUSIVE
counts() {
  local name="$1" answer
  shift
  for answer in promote inferior practical-tie inconclusive; do
    e2e_assert_json "${name}_$answer" "$record/counts/$answer" "$1"
    shift
  done
}

if e2e_plant nc-2912; then
  e2e_step enumerate "Tails of half their size give 64 pairs other answers"
  ask n64 --n 64 --margin 0.05 --level 0.05
  e2e_assert_json "the_outcomes_that_prefer_b:nc-2912" "$record/counts/promote" 521
  exit 0
fi
if e2e_plant nc-2913; then
  e2e_step refuse_unreachable "The normal approximation finds a tie among 64 pairs"
  ask n64 --n 64 --margin 0.05 --level 0.05
  e2e_assert_json "no_tie_at_64_pairs:nc-2913" "$record/counts/practical-tie" 0
  exit 0
fi

e2e_step enumerate "Count what every outcome of 64, 86, 128 and 256 pairs leads to"
# The commands inside read the standard input, so the rows come in beside it.
while read -r -u 3 n outcomes promote inferior tie rest; do
  ask "n$n" --n "$n" --margin 0.05 --level 0.05
  e2e_assert_json "n${n}_outcomes" "$record/outcomes" "$outcomes"
  counts "n$n" "$promote" "$inferior" "$tie" "$rest"
done 3<<'ROWS'
64 2145 521 521 0 1103
86 3828 1031 1031 1 1765
128 8385 2517 2517 4 3347
256 33153 11384 11384 39 10346
ROWS
e2e_assert_eq n64_least_b "$(jq -c .result.min_b_for_prefer n64.json)" '[15,17,19,21,23]'
e2e_assert_eq n64_interval_level "$(jq -r .result.interval_level n64.json)" 39/40
e2e_assert_eq n64_evidence "$(jq -c '[.evidence.determinism, .evidence.class, .evidence.tier]' n64.json)" '["D0","Tested","static"]'
# The hash covers the record without itself.
e2e_cmd --name again -- "$FROB_BIN" eval preanalyze --rule "$rule" --n 64 --json --no-daemon
e2e_assert_eq again_same "$(jq -S -c .result "$E2E_LAST_STDOUT")" "$(jq -S -c .result n64.json)"
e2e_cmd --name mcp -- "$FROB_MCP_BIN" --stdio-once "$(jq -cn --arg rule "$rule" '{jsonrpc:"2.0",id:6,method:"tools/call",params:{name:"eval_preanalyze",arguments:{rule:$rule,n:64,margin:"0.05",level:"0.05"}}}')"
e2e_assert_eq mcp_same "$(jq -S -c .result.structuredContent.result "$E2E_LAST_STDOUT")" "$(jq -S -c .result n64.json)"

e2e_step second_enumeration "Compare with the program that shares no code with the verb"
reference=("${FROB_REFERENCE_BIN:-}")
if [[ -z "${FROB_REFERENCE_BIN:-}" ]]; then
  reference=(cargo run --manifest-path "$E2E_REPO_ROOT/Cargo.toml" --quiet -p frob-conformance --example preanalysis_reference --)
fi
for n in 64 86 128 256; do
  e2e_cmd --name "reference_$n" -- "${reference[@]}" --rule "$rule" --n "$n" --margin 0.05 --level 0.05 --json
  e2e_assert_eq "reference_${n}_same" "$(jq -S -c .counts "$E2E_LAST_STDOUT")" "$(jq -S -c .result.counts "n$n.json")"
done

e2e_step power "Work out the chance of each answer under five alternatives"
for n in 64 128 256; do
  ask "power$n" --n "$n" --alternatives 0.17:0,0.25:0.02,0.4:0.02,0.02:0.02,0:0
done
# power NAME N ALTERNATIVE ANSWER VALUE: to the digits printed in section 24.10.
power() {
  e2e_assert_close "$1" "$(jq -r --argjson i "$3" --arg answer "$4" '.result.power[$i][$answer]' "power$2.json")" "$5" abs 5e-5 share
}
power small_64 64 0 promote 0.1165
power middle_64 64 1 promote 0.4061
power large_64 64 2 promote 0.9624
power equal_64 64 3 practical-tie 0
power small_128 128 0 promote 0.7753
power middle_128 128 1 promote 0.9060
power equal_128 128 3 practical-tie 0.0720
power same_128 128 4 practical-tie 1
power small_256 256 0 promote 0.9975
power equal_256 256 3 practical-tie 0.4267

e2e_step levels "Follow the first possible tie from level to level"
index=0
while read -r -u 3 level first; do
  ask "level$index" --n 64 --margin 0.05 --level "$level"
  e2e_assert_json "level_${index}_first_tie" "$record/first_reachable/practical-tie" "$first"
  index=$((index + 1))
done 3<<'ROWS'
0.1 72
0.05 86
0.05/2 99
0.05/110 178
0.05/250500 328
ROWS
ask half --n 64 --margin 0.05 --level 0.05/2
counts half 478 478 0 1189
ask twentieth --n 64 --level 1/20
e2e_assert_eq one_level_one_record "$(jq -S -c .result twentieth.json)" "$(jq -S -c .result n64.json)"

e2e_step refuse_unreachable "Declare a tie that 64 pairs cannot return"
declared=promote,inferior,practical-tie
e2e_expect_refusal FROB-REF-532 3 -- "$FROB_BIN" eval preanalyze --rule "$rule" --n 64 --declared-verdicts "$declared" --json --no-daemon
cp "$E2E_LAST_STDOUT" refused.json
e2e_assert_eq reachable "$(jq -c '.refusal.observed | fromjson | .reachable' refused.json)" '["promote","inferior","inconclusive"]'
e2e_assert_eq first_tie "$(jq -c '.refusal.observed | fromjson | .first_reachable' refused.json)" '{"practical-tie":86}'
e2e_assert_eq repairs "$(jq '.refusal.repairs | length' refused.json)" 3
# Each repair is a command, and each one is accepted.
for index in 0 1 2; do
  repair="$(jq -r --argjson i "$index" '.refusal.repairs[$i].action' refused.json)"
  read -r -a words <<< "$repair"
  e2e_assert_eq "repair_${index}_is_a_command" "${words[*]:0:3}" "frob eval preanalyze"
  e2e_cmd --name "repair_$index" -- "$FROB_BIN" "${words[@]:1}" --no-daemon
done
ask admitted --n 86 --declared-verdicts "$declared"
e2e_assert_json admitted_ok /ok true
e2e_expect_refusal FROB-REF-215 3 -- "$FROB_BIN" eval preanalyze --rule "$rule" --n 1025 --json --no-daemon

e2e_step mixed_modes "Refuse the cadence of a training run beside a sample size"
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" eval preanalyze --rule "$rule" --n 64 --cadence 50x30 --json --no-daemon
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" eval preanalyze --rule "$rule" --n 64 --declared-verdicts tie --json --no-daemon

e2e_step printout "Read the answer as a person does"
e2e_cmd --name printout -- "$FROB_BIN" eval preanalyze --rule "$rule" --n 64 --no-daemon
cp "$E2E_LAST_STDOUT" printout.txt
e2e_assert_eq bound_with_level "$(grep -c '0\.0662.*97\.5%.*α = 0\.05' printout.txt)" 1
e2e_assert_eq tie_with_level "$(grep -c 'n = 86.*α = 0\.05' printout.txt)" 1
e2e_assert_eq printed_hash "$(tail -n 1 printout.txt)" "Record $(jq -r .result.hash n64.json)"

e2e_step committed_tables "Write the table file again from the answers"
answers='promote = \(.counts.promote)\ninferior = \(.counts.inferior)\npractical-tie = \(.counts["practical-tie"])\ninconclusive = \(.counts.inconclusive)\n'
{
  sed '/^\[\[enumeration\]\]/,$d' "$committed"
  for n in 64 86 128 256; do
    jq -r ".result | \"[[enumeration]]\nn = \(.n)\nlevel = \\\"\(.level)\\\"\noutcomes = \(.outcomes)\n$answers\"" "n$n.json"
  done
  for n in 64 128 256; do
    jq -r '.result | .n as $n | .level as $level | .power[]
      | "[[power]]\nn = \($n)\nlevel = \"\($level)\"\nalternative = [\"\(.alternative[0])\", \"\(.alternative[1])\"]\npromote = \"\(.promote)\"\ninferior = \"\(.inferior)\"\npractical-tie = \"\(.["practical-tie"])\"\ninconclusive = \"\(.inconclusive)\"\n"' "power$n.json"
  done
  for index in 0 1 2 3 4; do
    jq -r ".result | \"[[level]]\nlevel = \\\"\(.level)\\\"\nfirst-practical-tie = \(.first_reachable[\"practical-tie\"])\nn = 64\n$answers\"" "level$index.json"
  done
} > generated.toml
# The file ends with its last row, the generation with an empty line.
sed '$d' generated.toml > rewritten.toml
e2e_cmd --name committed_tables -- diff "$committed" rewritten.toml
e2e_assert_eq committed_tables_same "$E2E_LAST_EXIT" 0

e2e_step receipt "Run the known answers of the gate and log the hash of their receipt"
if [[ -n "${FROB_G1_BIN:-}" ]]; then
  e2e_cmd --name g1 -- env "FROB_TEST_SEED=$E2E_SEED" "FROB_GAUNTLET_RECEIPTS_DIR=$E2E_WORK_DIR/receipts" "$FROB_G1_BIN" GATE-ARENA-05
else
  e2e_tier g1_known_answers GATE-ARENA-05 ${mutations[@]+"${mutations[@]}"}
fi
e2e_assert_eq tier_exit "$E2E_LAST_EXIT" 0
receipt="$(awk '/^receipt: / {sub(/^receipt: /, ""); print; exit}' "$E2E_LAST_STDOUT")"
# The program names it from the repository's root.
if [[ -n "$receipt" && "$receipt" != /* ]]; then receipt="$E2E_REPO_ROOT/$receipt"; fi
e2e_assert_file receipt_written "$receipt"
digest=(sha256sum)
if command -v b3sum > /dev/null; then digest=(b3sum); fi
e2e_cmd --name receipt_digest -- "${digest[@]}" "$receipt"
