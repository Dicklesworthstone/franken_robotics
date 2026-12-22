#!/usr/bin/env bash
# e2e: bead=SPEC-C-03 milestone=M1 labels=marrow,geometry,frob-algebra seed=0 timeout_s=3450 needs=cpu
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c03 SPEC-C-03 "$@"
cd "$E2E_REPO_ROOT" || exit 2
dry=${E2E_DRY_RUN:-0}
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "spec-c03-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 6
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    export FROB_STORE="$E2E_WORK_DIR/inertia.db"
fi
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-algebra --test laws_c03)
args=(-- --format=pretty --test-threads=1)
e2e_step laws "Integrate eight mass points and verify the independent cone and shell laws"
e2e_cmd --name laws_c03 -- "${law[@]}" "${args[@]}"
if [[ $dry != 1 ]]; then
    e2e_assert_eq law_exit "$E2E_LAST_EXIT" 0
    e2e_assert_eq roundtrips "$(grep -Ec 'c03_round_trip n=1000 max_relative=' "$E2E_LAST_STDOUT" || :)" 1 --ka KA-043
    e2e_assert_eq box "$(grep -Fc 'c03_box solid_kg=324/5 shell_kg=275967/80000 ratio=18.8' "$E2E_LAST_STDOUT" || :)" 1 --ka KA-046
fi

control() {
    local feature="$1" test="$2" gate="${3:-}" nc caught
    e2e_cmd --name "$feature" --expect-exit 101 -- env "FROB_PLANTED=frob-algebra/$feature" "${law[@]}" --features planted "${args[@]}"
    if [[ $dry == 1 ]]; then return 0; fi
    e2e_assert_eq "exit_$feature" "$E2E_LAST_EXIT" 101
    if [[ -n $gate ]]; then
        nc="$(awk -F'"' -v feat="frob-algebra/$feature" '
            /^\[\[control\]\]/ {id=""}
            /^id = / {id=$2}
            /^feature = / && $2==feat {count++; answer=id}
            END {if(count==1 && answer~/^NC-[0-9]+$/) print answer}
        ' crates/frob-conformance/registry/controls.toml)"
        if [[ -z $nc ]]; then
            e2e_assert_eq "registration_$feature" "missing or ambiguous" "one registered control"
            return
        fi
        e2e_assert_libtest_control "$nc" "$gate" "$test"
    else
        # The CX registry owns the two designs. These four *additional*
        # law controls must never claim the planted-design NC receipts.
        caught="$(awk -v name="$test" '
          /^test [^ ]+ \.\.\. FAILED$/ {n++; if($2==name) k++}
          /^test result: FAILED\. [0-9]+ passed; [0-9]+ failed;/ {summaries++; failures=$6}
          END {print (summaries==1 && n==failures && k==1)?"caught":"miss"}
        ' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "catch_$feature" "$caught" caught
    fi
}

e2e_step controls "Require the intended failing comparison from each isolated defect"
control ka-043 s2_triangle_violation GATE-MARROW-01
control ka-044 s3_mass_support_refused GATE-SKEL-07
control ka-045 s3_mass_support_equality GATE-SKEL-07
control ka-046 s7_solid_enclosure_flagged GATE-SKEL-07
control cx-021 s3_mass_support_refused
control cx-022 s7_solid_enclosure_flagged
control wrong-congruence s4_congruence
control f32-shell s6_shell_closed_forms

e2e_step tiers "Compare all four construction rows through the Gauntlet"
e2e_tier g0_laws KA-043
for row in KA-044 KA-045 KA-046; do
    e2e_tier g1_known_answers "$row"
done

e2e_step references "Audit each URDF link and read the exact quantities from the four designs"
e2e_cmd --name bodies -- python3 -I -B "$here/reference_inertias.py"
if [[ $dry != 1 ]]; then
    e2e_assert_eq reference_exit "$E2E_LAST_EXIT" 0
    first="$E2E_LAST_STDOUT"
    e2e_assert_eq findings "$(tail -1 "$first" | jq -r '.failed')" 0
    e2e_assert_eq designs "$(tail -1 "$first" | jq -r '.fixtures')" 4
    e2e_metric checked_bodies "$(tail -1 "$first" | jq -r '.massive_checks')" bodies '>=' 1
    e2e_metric declared_supports "$(tail -1 "$first" | jq -r '.supports_evaluated')" bodies --observe
    for fill in solid shell; do
        if [[ $fill == solid ]]; then expected=324/5; else expected=275967/80000; fi
        mass="$(jq -er --arg key "alu_box_$fill" '
            select(.fixture.robot==$key) | .fixture.mass_kg
        ' "$first")"
        e2e_assert_rational "${fill}_kg" "$mass" "$expected" --ka KA-046
        kg="$(jq -nr --arg q "$mass" '$q | split("/") | map(tonumber) | .[0] / .[1]')"
        e2e_metric "${fill}_mass" "$kg" kg --observe
    done
    e2e_cmd --name replay -- python3 -I -B "$here/reference_inertias.py"
    e2e_assert_eq replay_exit "$E2E_LAST_EXIT" 0
    e2e_cmd --name exact_replay -- cmp "$first" "$E2E_LAST_STDOUT"
    e2e_assert_eq identical_audit "$E2E_LAST_EXIT" 0
fi

e2e_step designs "Check declared support and shell fill through the production design verb"
if [[ $dry == 1 ]]; then exit 77; fi
if ! grep -Fxq 'name = "design.check"' registries/verbs.toml; then
    e2e_skip "pending BD-110 design.check, BD-051 physical cone and BD-062 fill moments"
    exit 0
fi
e2e_cmd --name capability -- "$FROB_BIN" capabilities --verb design.check --json
e2e_assert_eq capabilities_exit "$E2E_LAST_EXIT" 0
e2e_assert_json design_verb /result/capabilities/0/verb design.check
if [[ "$(e2e_get /result/capabilities/0/linked)" == false ]]; then
    e2e_skip "pending BD-110 design.check handler with BD-051 and BD-062"
    exit 0
fi
design=("$FROB_BIN" --json design check)
e2e_expect_refusal FROB-REF-106 3 -- "${design[@]}" @fixture:inertia/part_in_ball.fbot
e2e_assert_json support_needed /refusal/observed 0.012
e2e_assert_json support_limit /refusal/required 0.010
e2e_assert_eq support_repairs "$(jq -r '
    .refusal.repairs | map(tostring|ascii_downcase) |
    length==3 and (.[0]|test("inertia|centre|center")) and
    (.[1]|test("enlarge|region|envelope")) and (.[2]|contains("set-fill"))
' "$E2E_LAST_STDOUT")" true
e2e_cmd --name equality -- "${design[@]}" @fixture:inertia/shell_equality.fbot
e2e_assert_eq equality_exit "$E2E_LAST_EXIT" 0
e2e_expect_refusal FROB-REF-168 3 -- "${design[@]}" @fixture:inertia/alu_box_solid.fbot
e2e_assert_eq solid_repairs "$(jq -r '
    .refusal.repairs | map(tostring|ascii_downcase) |
    length==4 and (.[0]|contains("shell")) and (.[1]|contains("lattice")) and
    (.[2]|contains("intended")) and (.[3]|test("material|region"))
' "$E2E_LAST_STDOUT")" true
e2e_cmd --name wall -- "${design[@]}" @fixture:inertia/alu_box_shell.fbot
e2e_assert_eq shell_exit "$E2E_LAST_EXIT" 0
e2e_assert_eq shell_display "$(printf '%.2f' "$(e2e_get /result/mass_kg)")" 3.45 --ka KA-046
