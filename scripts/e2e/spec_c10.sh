#!/usr/bin/env bash
# e2e: bead=SPEC-C-10 milestone=M4 labels=gait,geometry,frob-gait seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c10 SPEC-C-10 "$@"
dry=${E2E_DRY_RUN:-0}
cd "$E2E_REPO_ROOT" || exit 2
export FROB_TEST_SEED="$E2E_SEED" FROB_MILESTONE=M4
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c10-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 6
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    export FROB_STORE="$E2E_WORK_DIR/clock.db"
fi
law=(cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-gait --test laws_c10)
args=(-- --test-threads=1 --format=pretty)

require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}

# libtest writes "test NAME ... " before invoking each test. The law
# puts its observations on stderr so every status line stays intact.
observation() {
    awk -v prefix="$1 " 'index($0,prefix)==1 { print substr($0,length(prefix)+1) }' "$E2E_LAST_STDERR"
}

e2e_step laws "Enumerate every pair and check both timing regimes, shooting, stability and impacts"
e2e_cmd --name laws_c10 -- "${law[@]}" "${args[@]}"
if [[ $dry != 1 ]]; then
    require_equal laws_exit "$E2E_LAST_EXIT" 0
    require_equal all_laws "$(grep -c '^test result: ok\. 8 passed; 0 failed;' "$E2E_LAST_STDOUT" || :)" 1
    for group in 'Body 2 3 2' 'Klein 5 11 4' 'Clock 8 23 6' 'D3 6 11 2' 'D6 16 41 4'; do
        read -r name subgroups count full <<<"$group"
        require_equal "pairs_$name" "$(observation "c10_pairs group=$name")" \
            "subgroups=$subgroups count=$count expected=$count full=$full" --ka KA-072
    done
    require_equal stride_seconds "$(observation c10_trot)" \
        'period=1/2 unit=s first=1/4 last=1/4' --ka KA-073
fi

mutant() {
    local id=$1 feature=$2 gate=$3
    shift 3
    e2e_cmd --name "$feature" --expect-exit 101 -- env "FROB_PLANTED=frob-gait/$feature" \
        "${law[@]}" --features planted "${args[@]}"
    if [[ $dry == 1 ]]; then return 0; fi
    require_equal "exit_$feature" "$E2E_LAST_EXIT" 101 --nc "$id"
    e2e_assert_libtest_control "$id" "$gate" --exact "$@"
    case "$feature" in
        ka-072)
            require_equal extra_pairs "$(observation 'c10_pairs group=Clock')" \
                'subgroups=8 count=26 expected=23 full=8' --nc "$id" ;;
        ka-073)
            require_equal largest_entry "$(observation c10_trot)" \
                'period=3/4 unit=s first=1/2 last=0' --nc "$id" ;;
        skip-normality)
            for name in D3 D6; do
                require_equal "extra_$name" "$(grep -c "$name missing=None extra=Some" "$E2E_LAST_STDOUT" || :)" 1 --nc "$id"
            done ;;
    esac
}

e2e_step controls "Require exactly the affected laws to fail in a complete test run"
mutant NC-2878 ka-072 GATE-ATEL-02 s1_enumeration_complete s2_primary_gaits
mutant NC-2879 ka-073 GATE-ATEL-02 s4_trot_eigen s4_nonunique_eigenvector
mutant NC-2880 cx-034 GATE-GAIT-01 s6_hidden_transverse_instability
mutant NC-2881 cx-035 GATE-GAIT-02 s7_simultaneity_not_refused
mutant NC-2882 skip-normality GATE-ATEL-02 s1_enumeration_complete

answer() {
    local row=$1 expected=$2
    shift 2
    e2e_tier g1_known_answers "$row" "$@"
    if [[ $dry == 1 ]]; then return 0; fi
    require_equal "$row exit" "$E2E_LAST_EXIT" 0
    require_equal "$row measured" "$(jq -r --arg row "$row" --arg value "$expected" '
        .filter==$row and .planted==null and
        ([.entries[] | select(.id==("ka:"+$row+"@host") and .outcome=="pass" and
            .measured.value==$value and .measured.threshold==$value and
            .measured.unit=="exact")] | length==1) and
        ([.controls[] | select(.gate=="GATE-ATEL-02" and .outcome=="caught") | .id]
            | contains(["NC-2878","NC-2879","NC-2882"]))
    ' "$E2E_LAST_RECEIPT")" true --ka "$row"
}

e2e_step tiers "Compare the independent G1 witnesses and check the mutation receipts"
for row in KA-072 KA-073; do
    case "$row" in
        KA-072) expected='8,23/6,26/8,3' ;;
        KA-073) expected='1/2,[0, 1/4],3/4' ;;
    esac
    answer "$row" "$expected"
    answer "$row" "$expected" --mutations
done

e2e_step atlas "Record the two checks owed when the production atlas lands"
if [[ $dry == 1 ]]; then exit 77; fi
e2e_skip 'pending N33bx-03 and BD-332 s4_agrees_with_fs_tropical on both exact matrices'
e2e_skip 'pending BD-332 frob gait atlas templates/quad-mammal --network quadruped-8cell --json (six primary vectors) and without --network (three body pairs and merged classes), Certified D0'
