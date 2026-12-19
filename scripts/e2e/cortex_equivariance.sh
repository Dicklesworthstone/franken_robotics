#!/usr/bin/env bash
# e2e: bead=frob-bd-326-de2nh milestone=M4 labels=learn,geometry,symmetry gates=GATE-CORTEX-03 seed=243059 timeout_s=3500 needs=cpu plants=
# Native E0 development only. Each seed is one bounded job. The full
# reference robot, gated study and independent gate recording are separate.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT"
reader=(python3 -I -B scripts/e2e/cortex_equivariance.py)
# Keep main and mechanics-only registrations disjoint. No seed override.
small=()
if [ "${E2E_SMALL:-0}" = 1 ]; then small=(--small); fi
if [ "${1:-}" = --bounded-seed ]; then
    [ "$#" -eq 4 ] || exit 2
    export FROB_ENVELOPE_LOG_FILE="$2"
    frob_envelope_run --class E0 --wall-s 3300 --mem-gib 8 --cores 2 -- \
        "${FROB_CORTEX_EQ:?missing RCH executable}" run "$3" "$4" ${small[@]+"${small[@]}"}
    exit 0
fi
if [ "${1:-}" = --protocol ]; then
    exec "${reader[@]}" plan ${small[@]+"${small[@]}"}
fi
if [ "${1:-}" = --readback ]; then
    [ "$#" -eq 2 ] || exit 2
    exec "${reader[@]}" reduce "$2" ${small[@]+"${small[@]}"}
fi
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
pin="$("${reader[@]}" pin ${small[@]+"${small[@]}"})"
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 4
e2e_init cortex_equivariance frob-bd-326-de2nh "registration=$pin" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
export FROB_STORE="$E2E_WORK_DIR/cortex.db"
e2e_step registration "D2 paired CPU protocol and reachable verdicts"
e2e_assert_eq first_seed "$E2E_SEED" 243059
root="$E2E_WORK_DIR/native"
mkdir "$root"
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
if [ -n "${FROB_CORTEX_EQ:-}" ]; then
    # Use an RCH-built development binary only after the independent
    # registration reads every live source and matches its compiled pin.
    cmd=("$FROB_CORTEX_EQ")
else
    CARGO_TARGET_DIR="$(frob_target_dir "cortex-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    cmd=(cargo run --quiet --config profile.dev.debug=0 -j 1 -p frob-weights
         --features diagnostic-overrides --example cortex_equivariance --)
fi
e2e_cmd --name protocol -- "${cmd[@]}" protocol ${small[@]+"${small[@]}"}
protocol="$E2E_LAST_STDOUT"
e2e_cmd --name preanalysis -- "${reader[@]}" check "$protocol" ${small[@]+"${small[@]}"}
e2e_assert_json fixed_n /type fixed-n
e2e_assert_json planted /potency/detected true
count="$(jq -er '.seeds|length' "$protocol")"
e2e_assert_json seed_count /n "$count"

e2e_step symmetry "Compute the observed groups and reject the broken generators"
inspect_design() {
    local tag="$1" expected="$2"
    e2e_cmd --name "inspect_$tag" -- "$FROB_BIN" analyze symmetry "velocity-quad-$tag" \
        --task flat-velocity --json --no-daemon
    e2e_assert_json "${tag}_mechanical" /result/mech/order 4
    e2e_assert_json "${tag}_observed" /result/obs/order "$expected"
}
inspect_design sym 4
inspect_design front-lidar 2
refuse_mech() {
    local tag="$1" generator="$2" field="$3" available="$4"
    e2e_expect_refusal FROB-REF-161 3 -- "$FROB_BIN" train start "velocity-quad-$tag" \
        --task flat-velocity --tying equivariant --group mech --network mlp:6 \
        --dry-run --key "eq-sb-$tag" --json --no-daemon
    e2e_assert_json "${tag}_pointer" /refusal/pointer group
    e2e_assert_json "${tag}_requested" /refusal/observed 4
    e2e_assert_json "${tag}_available" /refusal/required "$available"
    e2e_assert_eq "${tag}_breaker" "$(jq -r --arg g "$generator" --arg p "$field" \
        '.refusal.message | contains($g) and contains($p)' "$E2E_LAST_STDOUT")" true
}
refuse_mech loaded m_lr /payload/0 1
refuse_mech front-lidar m_fa /calibration/4 2

run_seed() {
    local name="$1" seed="$2"
    if [ -n "${FROB_CORTEX_EQ:-}" ]; then
        e2e_cmd --name "$name" -- bash scripts/e2e/cortex_equivariance.sh --bounded-seed \
            "$E2E_META_DIR/$name.ndjson" "$pin" "$seed"
    else
        e2e_cmd --name "$name" -- "${cmd[@]}" run "$pin" "$seed" ${small[@]+"${small[@]}"}
    fi
    e2e_assert_eq "${name}_exit" "$E2E_LAST_EXIT" 0
    e2e_assert_eq "${name}_rows" "$(jq -s 'length' "$E2E_LAST_STDOUT")" 8
    cp "$E2E_LAST_STDOUT" "$root/$name.jsonl"
}

e2e_step learning "Eight matched arms per seed, then replay all eight on the first seed"
for seed in $(jq -r '.seeds[]' "$protocol"); do
    run_seed "$seed" "$seed"
done
run_seed replay "$E2E_SEED"
e2e_step comparison "Separate steps, time, final returns and shifted scenes"
e2e_cmd --name reduction -- "${reader[@]}" reduce "$root" ${small[@]+"${small[@]}"}
report="$E2E_LAST_STDOUT"
e2e_assert_json gate_claimable /gate_claimable false
e2e_assert_eq negative_controls "$(jq -r '.controls.failures|length' "$report")" 0
e2e_assert_eq replayed "$(jq -r '.replayed|length' "$report")" 8
e2e_assert_json diagnostic /arms/M/label diagnostic-override
while read -r name value lo hi; do
    e2e_metric "$name" "$value" ratio --interval "$lo" "$hi" --n "$count" --observe
done < <(jq -r '.comparisons | to_entries[] | . as $p |
    ["steps_ratio","wall_ratio","equal_time","final_difference"][] as $k |
    $p.value[$k] | [($p.key|gsub("/";"_"))+"_"+$k, .value, .lower, .upper] | @tsv' "$report")
e2e_metric left_patch_rate "$(jq -r '.patch_rate.value' "$report")" ratio --n "$count" --observe
e2e_metric sample_upper "$(jq -r '.comparisons["E/N"].steps_ratio.upper' "$report")" ratio --n "$count" --observe
e2e_metric gpu_seconds 0 s --observe
printf 'native E0 registration=%s receipt=%s gate_claimable=false\n' "$pin" "$(b3sum --no-names "$report")"
