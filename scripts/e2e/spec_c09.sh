#!/usr/bin/env bash
# e2e: bead=SPEC-C-09 milestone=M1 labels=marrow,geometry,frob-algebra seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
if [ "${1:-}" = --dry-run ]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c09 SPEC-C-09 "$@"
dry="${E2E_DRY_RUN:-0}"
cd "$E2E_REPO_ROOT" || exit 2
if [ "$dry" != 1 ]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c09-${E2E_RUN_ID}")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 6
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    export FROB_STORE="$E2E_SCRATCH_DIR/symmetry/ledger.db"
fi
export FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-algebra --test laws_c09)

# Reject duplicate, missing or non-numeric measurements.
measure() {
    awk -v g="$1" -v field="$2" '
        index($0, "c09_step generator=" g " ") {
            lines++
            for(i=1;i<=NF;i++) if(index($i,field "=")==1) {
                count++; value=substr($i,length(field)+2)
            }
        }
        END {
            if(lines!=1 || count!=1 || value!~/^[0-9]+([.][0-9]+)?([eE][+-]?[0-9]+)?$/) exit 1
            print value
        }' "$E2E_LAST_STDOUT"
}

e2e_step laws "Compare exact and floating steps and transport a live asymmetric action"
e2e_cmd --name laws_c09 -- "${law[@]}" -- --test-threads=1 --format=pretty
if [ "$dry" != 1 ]; then
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    for g in 1 2; do
        e2e_assert_eq "states_$g" "$(measure "$g" states)" 1000 --ka KA-066
        e2e_metric "f64_$g" "$(measure "$g" f64)" relative '<=' 1e-12 --n 1000 --gate GATE-MARROW-03
        e2e_metric "f32_$g" "$(measure "$g" f32)" relative '<=' 1e-5 --n 1000 --gate GATE-MARROW-03
    done
fi

e2e_step referee "Compare the full contact-free state of quadruped-12 with its sagittal image"
referee=(cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-conformance
    --features "referee-tests,planted" --test c09_referee -- --test-threads=1 --format=pretty)
e2e_cmd --name referee_lr -- "${referee[@]}"
if [ "$dry" != 1 ]; then
    e2e_assert_eq referee_exit "$E2E_LAST_EXIT" 0
    # Direct stdout may share a line with libtest's progress prefix.
    result="$(awk -v seed="$E2E_SEED" '
        /^test s1_contact_free_referee_equivariance \.\.\. / { target++ }
        /^test result:/ { summaries++ }
        /^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;/ { ok++ }
        /c09_referee / {
            rows++
            sub(/^.*c09_referee /, "")
            if (NF==5 && $1=="generator=lr" && $2~/^states=[0-9]+$/ &&
                $3~/^f64=[0-9]+([.][0-9]+)?([eE][+-]?[0-9]+)?$/ &&
                $4=="seed=" seed && $5=="f32=unavailable") {
                states=substr($2,8); peak=substr($3,5)
            }
        }
        END { if(target!=1 || summaries!=1 || ok!=1 || rows!=1 || peak=="") exit 1; print states,peak }
    ' "$E2E_LAST_STDOUT")" || result="missing -"
    read -r referee_states referee_peak <<< "$result"
    e2e_assert_eq referee_states "$referee_states" 1000 --ka KA-066
    if [ "$referee_states" != 1000 ]; then exit 1; fi
    e2e_metric referee_f64 "$referee_peak" relative '<=' 1e-12 --n 1000 --gate GATE-MARROW-03
fi
e2e_cmd --name referee_polar --expect-exit 101 -- env FROB_PLANTED=frob-algebra/cx-032 "${referee[@]}"
if [ "$dry" != 1 ]; then
    # A different panic in this same test does not demonstrate NC-1932.
    angular_failures="$(awk '
        /^KA-066 observed generator=lr case=[0-9]+ component=v\[[345]\] expected=.* actual=.* residual=/ {
            if (substr($4,6)+0<1000 && $8~/^residual=[0-9]+([.][0-9]+)?([eE][+-]?[0-9]+)?$/ &&
                substr($8,10)+0>1e-12) n++
        }
        END { print n+0 }' "$E2E_LAST_STDOUT")"
    e2e_assert_eq referee_angular_failure "$angular_failures" 1 --nc NC-1932
    if [ "$angular_failures" != 1 ]; then exit 1; fi
    e2e_assert_libtest_control NC-1932 GATE-MARROW-03 --exact s1_contact_free_referee_equivariance
fi

# Resolve the exact executable feature from the seeded control. Never
# treat compilation diagnostics or a zero-test match as a caught defect.
mutant() {
    local feature="$1" gate="$2" id
    shift 2
    if [ "$dry" = 1 ]; then
        id="$feature"
    else
        id="$(awk -F'"' -v name="$feature" '
            /^id = / {id=$2}
            /^feature = / && ($2==name || $2=="frob-algebra/" name) {match_id=id; count++}
            END {if(count!=1 || match_id!~/^NC-[0-9]+$/) exit 1; print match_id}
        ' crates/frob-conformance/registry/controls.toml)"
    fi
    e2e_cmd --name "$feature" --expect-exit 101 -- env "FROB_PLANTED=frob-algebra/$feature" "${law[@]}" --features planted -- --test-threads=1 --format=pretty
    if [ "$dry" != 1 ]; then
        e2e_assert_eq "exit_$feature" "$E2E_LAST_EXIT" 101 --nc "$id"
        e2e_assert_libtest_control "$id" "$gate" "$@"
    fi
}

e2e_step controls "Mutate one law at a time and identify each failed comparison"
parity=(s1_step_equivariance s2_mass_matrix_equivariance s3_parity_axes signed_permutation_derivation)
mutant cx-032 GATE-MARROW-04 "${parity[@]}"
mutant ka-066 GATE-MARROW-03 "${parity[@]}"
mutant ka-068 GATE-MARROW-04 "${parity[@]}"
mutant ka-069 GATE-REFLEX-07 s6_two_latches
mutant ka-070 GATE-MARROW-03 s4_nested_groups s5_front_lidar s8_breakers_replay
mutant ka-071 GATE-MARROW-03 s4_nested_groups s7_one_sided_payload s8_breakers_replay

e2e_step tiers "Carry the same known answers through the Gauntlet"
e2e_tier g3_metamorphic KA-066
e2e_tier g3_metamorphic KA-066 --mutations
for row in KA-068 KA-069 KA-070 KA-071; do
    e2e_tier g1_known_answers "$row"
    e2e_tier g1_known_answers "$row" --mutations
done

e2e_step analysis "Replay the observed subgroup and the least repair on three designs"
pending=0
inspect() {
    local tag="$1" design="$2" order="$3" generators="$4"
    e2e_cmd --name "inspect_$tag" -- "$FROB_BIN" analyze symmetry "$design" --task flat-velocity --no-daemon --json
    if [ "$dry" = 1 ]; then return 0; fi
    e2e_assert_json "${tag}_design" /result/design "$design"
    e2e_assert_json "${tag}_mech" /result/mech/order 4
    e2e_assert_json "${tag}_obs" /result/obs/order "$order"
    e2e_assert_eq "${tag}_mechanical_generators" "$(jq -c .result.mech.generators "$E2E_LAST_STDOUT")" '["m_lr","m_fa"]'
    e2e_assert_eq "${tag}_observation_generators" "$(jq -c .result.obs.generators "$E2E_LAST_STDOUT")" "$generators"
    e2e_assert_json "${tag}_synthetic" /evidence/origin/0 synthetic
    e2e_assert_json "${tag}_reality" /evidence/reality no-claim
    e2e_assert_json "${tag}_determinism" /evidence/determinism D0
    e2e_assert_eq "${tag}_routes" "$(jq -r '(.result.route|length)==4 and all(.result.route[]; .method=="exact-field-arithmetic")' "$E2E_LAST_STDOUT")" true
    case "$tag" in
        symmetric) e2e_assert_eq no_breakers "$(jq -c .result.breakers "$E2E_LAST_STDOUT")" '[]' ;;
        lidar)
            e2e_assert_json lidar_element /result/breakers/0/element m_fa
            e2e_assert_json lidar_path /result/breakers/0/edits/0/path /calibration/4
            e2e_assert_json lidar_repair /result/breakers/0/predicted_obs/order 4
            ;;
        payload)
            e2e_assert_json load_element /result/breakers/0/element m_lr
            e2e_assert_json load_path /result/breakers/0/edits/0/path /payload/0
            e2e_assert_json load_repair /result/breakers/0/predicted_obs/order 2
            ;;
    esac
    # The planar preview emits a synthetic leaf. Exact arithmetic alone
    # cannot promote a preview into a checked BD-102 certificate.
    if [ "$(e2e_get /evidence/class)" = Estimated ]; then
        pending=1
    else
        e2e_assert_json "${tag}_class" /evidence/class Certified
    fi
}
inspect symmetric velocity-quad-sym 4 '["m_lr","m_fa"]'
inspect lidar velocity-quad-front-lidar 2 '["m_lr"]'
inspect payload velocity-quad-loaded 1 '[]'
if [ "$dry" = 1 ]; then exit 77; fi
if [ "$pending" = 1 ]; then
    e2e_skip "pending BD-102 exact certificates and tolerance-route evidence"
fi
