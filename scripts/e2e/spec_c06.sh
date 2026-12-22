#!/usr/bin/env bash
# e2e: bead=SPEC-C-06 milestone=M1 labels=marrow,traction,frob-algebra seed=0 timeout_s=3450 needs=cpu
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c06 SPEC-C-06 "$@"
cd "$E2E_REPO_ROOT" || exit 2
dry=${E2E_DRY_RUN:-0}
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 FROB_TEST_SEED="$E2E_SEED"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "spec-c06-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
    export CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 6
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    export FROB_STORE="$E2E_WORK_DIR/contact.db"
fi
require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}

suite=(cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml")
law=("${suite[@]}" -p frob-algebra --test laws_c06)
model=("${suite[@]}" -p frob-contact --test laws_c06_model)
e2e_step laws "Compare projection, impulse and reuse residuals across profiles and worker counts"
run_laws() {
    local label=$1 workers=$2 peak stats
    shift 2
    e2e_cmd --name "$label" -- "${law[@]}" "$@" -- --format=pretty --test-threads="$workers"
    if [[ $dry == 1 ]]; then return 0; fi
    require_equal "$label exit" "$E2E_LAST_EXIT" 0
    require_equal "$label all laws" "$(grep -c '^test result: ok. 9 passed; 0 failed;' "$E2E_LAST_STDOUT" || :)" 1
    stats="$(awk '/c06_projection n=1000000 /{sub(/^.*c06_projection /,"");print}
                  /c06_reuse n=1000 /{sub(/^.*c06_reuse /,"");print}' "$E2E_LAST_STDOUT" | LC_ALL=C sort)"
    peak="$(awk -F'max_ulp=' 'NF==2 {print $2}' <<<"$stats" | cut -d' ' -f1)"
    e2e_metric "${label}_projection" "$peak" ulp '<=' 64
    e2e_metric "${label}_error" "$(awk -F'max_error=' 'NF==2 {print $2}' <<<"$stats"|cut -d' ' -f1)" Ns --observe
    e2e_metric "${label}_bound" "$(awk -F'max_bound=' 'NF==2 {print $2}' <<<"$stats"|cut -d' ' -f1)" Ns --observe
    if [[ $label == debug_one ]]; then
        baseline=$stats
    else
        require_equal "$label replay" "$stats" "$baseline"
    fi
}
run_laws debug_one 1
run_laws debug_two 2
run_laws release_one 1 --release
run_laws release_two 2 --release
e2e_cmd --name contact -- "${model[@]}" -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    require_equal contact_exit "$E2E_LAST_EXIT" 0
    require_equal contact_count "$(grep -c '^test result: ok. 3 passed; 0 failed;' "$E2E_LAST_STDOUT" || :)" 1
    e2e_metric contact_projection "$(awk -F'max_ulp=' '/c06_projection n=1000000 /{print $2}' "$E2E_LAST_STDOUT"|cut -d' ' -f1)" ulp '<=' 64
fi

e2e_step controls "Resolve the seeded controls and run one mutation per build"
e2e_cmd --name routes -- "${suite[@]}" -p frob-conformance --test ka_constructions_part1 -- ka1_controls_resolve --exact
if [[ $dry != 1 ]]; then
    require_equal routes_exit "$E2E_LAST_EXIT" 0
    routes=$E2E_LAST_STDOUT
fi
control() {
    local feature=$1 test=$2 gate=${3:-} nc
    e2e_cmd --name "$feature" --expect-exit 101 -- env "FROB_PLANTED=frob-algebra/$feature" "${law[@]}" --features planted -- "$test" --exact --format=pretty --test-threads=1
    if [[ $dry == 1 ]]; then return 0; fi
    require_equal "exit_$feature" "$E2E_LAST_EXIT" 101
    if [[ -n $gate ]]; then
        nc="$(awk -v marker="C06_CONTROL $feature $gate $test " '
            index($0, marker) && $NF ~ /^NC-[0-9]+$/ { count++; id=$NF }
            END { if (count==1) print id }' "$routes")"
        if [[ -z $nc ]]; then
            require_equal "$feature route" "missing or ambiguous" "one control"
        fi
        e2e_assert_libtest_control "$nc" "$gate" --exact "$test"
    fi
    # Extra property mutants have no allocated NC. In every case reject
    # compilation failures, zero matches and unrelated failing tests.
    require_equal "catch_$feature" "$(awk -v name="$test" '
        /^test [^ ]+ \.\.\. FAILED$/ { n++; if ($2==name) seen++ }
        /^test result: FAILED\. 0 passed; 1 failed;/ { summaries++ }
        END {print (n==1 && seen==1 && summaries==1)?"caught":"miss"}' "$E2E_LAST_STDOUT")" caught
}
control ka-055 s7_pyramid_excess GATE-TRAC-01
control cx-026 s7_pyramid_excess GATE-TRAC-01
control ka-056 s1_projection_three_cases_exact GATE-MARROW-01
control negative-curvature s4_hessian_psd GATE-MARROW-01
control ka-057 s6_factor_reuse_bound GATE-TRAC-09
control wrong-dual s1_projection_three_cases_exact
control non-idempotent s2_idempotent_moreau
control wrong-jordan s3_jordan_identities
control wrong-gradient s5_gradient_bound
control wrong-impulse s8_impulse_in_cone

e2e_step tiers "Exercise the host and lockstep known answers"
answer() {
    local target=$1 row=$2 site=$3
    e2e_tier "$target" "$row"
    if [[ $dry == 1 ]]; then return 0; fi
    require_equal "$row exit" "$E2E_LAST_EXIT" 0
    require_equal "$row measured" "$(jq -r --arg id "ka:$row@$site" '
        [.entries[] | select(.id==$id and .outcome=="pass" and
            (.measured.value | strings | length > 0) and
            (.measured.threshold | strings | length > 0))] | length
    ' "$E2E_LAST_RECEIPT")" 1 --ka "$row"
}
answer g0_laws KA-056 host
answer g1_known_answers KA-055 lockstep
answer g1_known_answers KA-057 lockstep

e2e_step verbs "Check the cone probe and the diagonal-traction study when available"
if [[ $dry == 1 ]]; then exit 77; fi
linked() {
    local verb=$1
    grep -Fxq "name = \"$verb\"" registries/verbs.toml || return 1
    e2e_cmd --name "cap_${verb//./_}" -- "$FROB_BIN" capabilities --verb "$verb" --json
    require_equal "$verb lookup" "$E2E_LAST_EXIT" 0
    require_equal "$verb capability" "$(e2e_get /result/capabilities/0/verb)" "$verb"
    case "$(e2e_get /result/capabilities/0/linked)" in
        true) return 0 ;;
        false) return 1 ;;
        *) require_equal "$verb linked" "invalid response" "boolean" ;;
    esac
}
if linked contact.probe; then
    e2e_cmd --name probe --expect-exit 0,5 -- "$FROB_BIN" --json contact probe --cone --mu 0.5 --normal 100N --slip 0.1m/s
    if [[ $E2E_LAST_EXIT == 5 ]]; then
        require_equal cone_pending "$(e2e_get /refusal/code)" FROB-REF-724
        e2e_skip "pending cone branch of contact.probe (BD-154)"
    else
        require_equal probe_exit "$E2E_LAST_EXIT" 0
        require_equal projection_identities "$(jq -r '.result.output.projection |
            (.in_cone == true and .in_dual == true and .orthogonal == true)' "$E2E_LAST_STDOUT")" true
    fi
else
    e2e_skip "pending contact.probe (BD-154)"
fi
if linked fidelity.modelform; then
    : "${FROB_C06_STUDY:?set to the stored diagonal-traction study}"
    e2e_cmd --name ranking -- "$FROB_BIN" --json fidelity modelform --study "$FROB_C06_STUDY" --k 1 --key c06-mf
    require_equal ranking_exit "$E2E_LAST_EXIT" 0
    e2e_assert_json conditional /result/output/verdict model-conditional
    require_equal flipped_by "$(jq -r '.result.output.flipped_by | tostring | contains("cone")' "$E2E_LAST_STDOUT")" true
else
    e2e_skip "pending fidelity.modelform (BD-266)"
fi
