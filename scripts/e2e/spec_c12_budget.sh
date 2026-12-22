#!/usr/bin/env bash
# e2e: bead=N10a-11 milestone=M1 labels=skeleton,frob-design,frob-algebra seed=0 timeout_s=3450 needs=cpu
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c12_budget N10a-11 "$@"
cd "$E2E_REPO_ROOT" || exit 2
dry=${E2E_DRY_RUN:-0}
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 FROB_TEST_SEED="$E2E_SEED"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "c12-budget-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
    export CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 6
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    export FROB_STORE="${FROB_C12_STORE:-$E2E_WORK_DIR/budget.db}"
fi
same() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}

suite=(cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml")
law=("${suite[@]}" -p frob-design --test laws_c12_budget)
e2e_step laws "Check fixed points, time-indexed demand and shadow compilation"
e2e_cmd --name laws -- "${law[@]}" -- --format=pretty --test-threads=1
if [[ $dry != 1 ]]; then
    same law_exit "$E2E_LAST_EXIT" 0
    trace=$E2E_LAST_STDOUT
    same law_count "$(grep -c '^test result: ok. 10 passed; 0 failed;' "$trace" || :)" 1
    field() {
        awk -v pattern="$1" -v key="$2=" 'index($0,pattern) {
            for(i=1;i<=NF;i++) if(index($i,key)==1) print substr($i,length(key)+1)
        }' "$trace"
    }
    e2e_metric gain "$(field c12_short gain)" ratio '==' 0.5886
    e2e_metric mass "$(field c12_short mass_kg)" kg --observe
    e2e_metric relative "$(field c12_short relative)" ratio '<=' 1e-9
    e2e_metric crossing "$(field 'c12_divergent gain=1.02024 ' witness_kg)" kg '>' 100
    e2e_metric shadow "$(field c12_shadow edits)" edits '>=' 10000
    same schedules "$(grep -Fc 'c12_bus feasible={[0, 1], [1, 0]}' "$trace" || :)" 1 --ka KA-080
    same global_set "$(grep -Fc 'shared={Electrical, Thermal, Support}' "$trace" || :)" 1 --ka KA-079
fi

e2e_step controls "Match each isolated defect to its intended failing law"
e2e_cmd --name routes -- "${suite[@]}" -p frob-conformance --test ka_constructions_part1 -- ka1_controls_resolve --exact
if [[ $dry != 1 ]]; then
    same routes_exit "$E2E_LAST_EXIT" 0
    routes=$E2E_LAST_STDOUT
fi
control() {
    local feature=$1 test=$2 diagnostic=$3 gate=${4:-} nc
    e2e_cmd --name "$feature" --expect-exit 101 -- env "FROB_PLANTED=frob-design/$feature" "${law[@]}" --features planted -- "$test" --exact --format=pretty --test-threads=1
    if [[ $dry == 1 ]]; then return 0; fi
    same "exit_$feature" "$E2E_LAST_EXIT" 101
    same "caught_$feature" "$(awk -v name="$test" '
        /^test [^ ]+ \.\.\. FAILED$/ {n++; if($2==name) seen++}
        /^test result: FAILED\. 0 passed; 1 failed;/ {summaries++}
        END {print (n==1 && seen==1 && summaries==1)?"caught":"miss"}
    ' "$E2E_LAST_STDOUT")" caught
    # An unrelated panic in the same test is not a caught plant.
    same "diagnostic_$feature" "$(grep -Fc -- "$diagnostic" "$E2E_LAST_STDOUT" || :)" 1
    if [[ -n $gate ]]; then
        nc="$(awk -v marker="C12_CONTROL $feature $gate $test " '
            index($0,marker) && $NF ~ /^NC-[0-9]+$/ {n++; id=$NF}
            END {if(n==1) print id}' "$routes")"
        if [[ -z $nc ]]; then same "$feature route" missing unique; fi
        e2e_assert_libtest_control "$nc" "$gate" --exact "$test"
    fi
}
control ka-077 b3_divergent_loop 'KA-077: observed closure after two steps' GATE-AUGUR-17
control ka-079 b6_controls 'KA-079: observed invalidation after a bus edit' GATE-SKEL-06
control ka-080 b5_two_finger_bus 'KA-080: observed schedules on a unit bus' GATE-AUGUR-17
control cx-037 b8_hash_only_reuse_refused 'CX-037: a cache hit without an equality witness requires FROB-REF-835'

e2e_step answers "Run all three host answers with and without Gauntlet mutations"
answer() {
    local target=$1 row=$2
    shift 2
    e2e_tier "$target" "$row" "$@"
    if [[ $dry == 1 ]]; then return 0; fi
    same "$row exit" "$E2E_LAST_EXIT" 0
    same "$row receipt" "$(jq -r --arg id "ka:$row@host" '
        [.entries[] | select(.id==$id and .outcome=="pass" and
          (.measured.value | strings | length > 0) and
          (.measured.threshold | strings | length > 0))] | length
    ' "$E2E_LAST_RECEIPT")" 1 --ka "$row"
}
for row in KA-077 KA-080 KA-079; do
    target=g1_known_answers
    if [[ $row == KA-079 ]]; then target=g3_metamorphic; fi
    answer "$target" "$row"
    answer "$target" "$row" --mutations
done

linked() {
    local verb=$1
    grep -Fxq "name = \"$verb\"" registries/verbs.toml || return 1
    e2e_cmd --name "cap_${verb//./_}" -- "$FROB_BIN" capabilities --verb "$verb" --json
    same "$verb lookup" "$E2E_LAST_EXIT" 0
    same "$verb name" "$(e2e_get /result/capabilities/0/verb)" "$verb"
    case "$(e2e_get /result/capabilities/0/linked)" in
        true) return 0 ;;
        false) return 1 ;;
        *) same "$verb linked" invalid boolean ;;
    esac
}
evidence() {
    same "$1 evidence" "$(jq -r '(.evidence | type=="object" and length>0)' "$E2E_LAST_STDOUT")" true
}

e2e_step closure "Check the 30 cm and 52 cm designs through stage six"
if [[ $dry == 1 ]]; then exit 77; fi
if linked design.check; then
    design=("$FROB_BIN" --json design check)
    e2e_cmd --name short --expect-exit 0,5 -- "${design[@]}" @fixture:budget/spiral_L030.fbot
    if [[ $E2E_LAST_EXIT == 5 ]]; then
        same pending_code "$(e2e_get /refusal/code)" FROB-REF-724
        e2e_skip "pending BD-103 closure in design.check"
    else
        same short_exit "$E2E_LAST_EXIT" 0
        evidence short
        same short_kg "$(printf '%.1f' "$(e2e_get /result/output/mass_kg)")" 14.6 --ka KA-077
        e2e_expect_refusal FROB-REF-116 3 -- "${design[@]}" @fixture:budget/spiral_L052.fbot
        same repairs "$(jq -r '.refusal.repairs | map(tostring|ascii_downcase) |
            length==4 and (.[0]|test("shorten|lever")) and (.[1]|contains("swap-actuator")) and
            (.[2]|contains("regear")) and (.[3]|contains("mass"))' "$E2E_LAST_STDOUT")" true
    fi
else
    e2e_skip "pending BD-110 design.check and BD-103 closure"
fi

e2e_step substitutes "Compare the mirror and shared resource substitutions"
if linked module.substitute; then
    # BD-077 / N14a-30 supply a disposable store with quad-modular and
    # content-addressed replacements. Never invent their hashes or parent.
    : "${FROB_C12_STORE:?set to the populated disposable modular quadruped store}"
    : "${FROB_C12_PARENT:?set to the initial quad-modular DesignId}"
    : "${FROB_C12_LEG:?front-left leg path}"
    : "${FROB_C12_MIRROR:?mirror leg module@hash}"
    : "${FROB_C12_BUS:?shared bus path}"
    : "${FROB_C12_REPLACEMENT:?replacement bus module@hash}"
    swap() {
        local name=$1 path=$2 replacement=$3 parent=$4 class=$5
        e2e_cmd --name "$name" -- "$FROB_BIN" module substitute quad-modular --at "$path" \
            --with "$replacement" --expected-parent "$parent" --key "$(e2e_key "$name")" --json
        same "$name exit" "$E2E_LAST_EXIT" 0
        evidence "$name"
        same "$name class" "$(e2e_get /result/output/class)" "$class"
    }
    swap mirror "$FROB_C12_LEG" "$FROB_C12_MIRROR" "$FROB_C12_PARENT" leaf-local
    same siblings "$(jq -r '.result.output |
        (.reused_siblings | unique | length)==3 and
        (.invalidation_set | length)>0 and
        ([.reused_siblings[]] - [.invalidation_set[].path] | length)==3' "$E2E_LAST_STDOUT")" true
    parent="$(jq -er '.result.output.design_id | strings | select(length>0)' "$E2E_LAST_STDOUT")"
    swap bus "$FROB_C12_BUS" "$FROB_C12_REPLACEMENT" "$parent" global
    same invalidated "$(jq -r '.result.output.invalidation_set | map(.kind) |
        contains(["electrical","thermal"])' "$E2E_LAST_STDOUT")" true --ka KA-079
else
    e2e_skip "pending BD-063 and BD-077 module.substitute"
fi

e2e_step bus "Require two feasible schedules on the one-unit bus"
if linked analyze.bus-schedule && linked design.new; then
    card="$(e2e_fixture budget two_finger.fbot --copy)"
    e2e_cmd --name fingers -- "$FROB_BIN" design new two-finger --file "$card" --key "$(e2e_key fingers)" --json
    same fingers_exit "$E2E_LAST_EXIT" 0
    e2e_cmd --name one_tick --expect-exit 2 -- "$FROB_BIN" analyze bus-schedule two-finger --deadline 1 --json
    same one_exit "$E2E_LAST_EXIT" 2
    same one_schedule_count "$(e2e_get /result/output/count)" 0
    e2e_cmd --name two_ticks -- "$FROB_BIN" analyze bus-schedule two-finger --deadline 2 --json
    same two_exit "$E2E_LAST_EXIT" 0
    evidence two_ticks
    same feasible "$(jq -r '.result.output |
        .count==2 and .count_capped==false and (.witness|length)>0' "$E2E_LAST_STDOUT")" true --ka KA-080
else
    e2e_skip "pending N14a-21 design.new and N28a-10 / BD-108 analyze.bus-schedule"
fi
