#!/usr/bin/env bash
# e2e: bead=SPEC-C-14 milestone=M0 labels=spark,lemma,frob-kir seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"

if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c14 SPEC-C-14 "$@"
dry="${E2E_DRY_RUN:-0}"
cd "$E2E_REPO_ROOT" || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c14-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 2 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-kir --test laws_c14)

reading() {
    awk -v marker="$1" -v key="$2=" '
        index($0,marker " ") {
            for (i=1;i<=NF;i++) if (index($i,key)==1) {
                count++
                value=substr($i,length(key)+1)
            }
        }
        END { if (count!=1 || value=="") exit 1
              print value }' "$E2E_LAST_STDOUT"
}

e2e_step laws "Check dimensions, derivatives, trace replay, binding and resource limits"
e2e_cmd --name laws_c14 -- "${law[@]}" -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    e2e_assert_eq sample_count "$(reading C14_EXACT cases)" 10000
    for output in pose norm single; do
        e2e_metric "host-$output" "$(reading C14_EXACT "$output")" ulp '<=' 4 --n 10000
    done
    e2e_metric adjoint64 "$(reading C14_DUAL double)" ulp '<=' 64 --n 2000
    e2e_metric adjoint32 "$(reading C14_DUAL single)" relative '<=' 1e-5 --n 2000
    e2e_metric rewrites "$(reading C14_TRACE steps)" steps '>=' 20
    e2e_assert_eq trials "$(reading C14_BITS count)" 1000000
    e2e_assert_eq kernels "$(reading C14_BITS kernels)" 2
    e2e_assert_eq formats "$(reading C14_BITS formats)" 2
    for variant in pose_a pose_b norm_a norm_b; do
        for width in 32 64; do
            for kind in source rust; do
                key="${variant}${width}_$kind"
                digest="$(reading C14_ARTIFACT "$key")"
                [[ $digest =~ ^[[:xdigit:]]{64}$ ]] || exit 1
            done
        done
    done
    pose_hash="$(reading C14_ARTIFACT pose_a32_source)"
    e2e_assert_eq trace_source "$(reading C14_TRACE from)" "$pose_hash"
    e2e_assert_eq trace_target "$(reading C14_TRACE to)" "$(reading C14_ARTIFACT pose_b32_source)"
fi

mutant() {
    local id="$1" feature="$2" expected="$3" gate=GATE-LEMMA-01
    if [[ $id == NC-0477 || $id == NC-0488 ]]; then gate=GATE-SPARK-02; fi
    e2e_cmd --name "$id" --expect-exit 101 -- env "FROB_PLANTED=frob-kir/$feature" "${law[@]}" --features planted -- --test-threads=1 --format=pretty
    if [[ $dry == 1 ]]; then return 0; fi
    e2e_assert_eq "exit-$id" "$E2E_LAST_EXIT" 101 --nc "$id"
    e2e_assert_libtest_control "$id" "$gate" --exact "$expected"
}
e2e_step controls "Inject one defect per build and check the exact failed law"
mutant NC-0477 nc-0477 s2_emitted_rust_vs_symbolic
mutant NC-0478 nc-0478 s3_adjoint_duality_float
mutant NC-0479 cx-039 s6_reassociation_rejected
mutant NC-0480 nc-0480 s1_dimension_rules
mutant NC-0481 nc-0481 s1_seeded_violation
mutant NC-0482 nc-0482 s1_odd_root
mutant NC-0483 nc-0483 s3_adjoint_duality_exact
mutant NC-0484 nc-0484 s4_trace_replay
mutant NC-0485 nc-0485 s4_unknown_rule_rejected
mutant NC-0486 nc-0486 s4_liveness_and_schedule
mutant NC-0487 nc-0487 s4_side_condition_rejected
mutant NC-0488 nc-0488 s5_class_e_bit_equal
mutant NC-0489 nc-0489 s7_certificate_binding
mutant NC-0490 nc-0490 s8_caps
mutant NC-0491 nc-0491 s9_adjoint_or_excuse

e2e_step tiers "Run each host case with and without its control"
e2e_tier g0_laws KA-086
e2e_tier g0_laws KA-087
e2e_tier g2_parity KA-085
e2e_tier g0_laws KA-086 --mutations
e2e_tier g0_laws KA-087 --mutations
e2e_tier g2_parity KA-085 --mutations
if [[ $dry == 1 ]]; then exit 77; fi

e2e_step proof "Check T-01 and T-03 online and with the standalone auditor"
if ! grep -Fxq 'name = "prove.kernel"' registries/verbs.toml; then
    e2e_skip "pending BD-019, BD-021 and BD-027 for K-cay-step certificates"
else
    e2e_cmd --name kernel -- "$FROB_BIN" --json prove kernel K-cay-step
    e2e_assert_json proof_class /evidence/class Certified
    proof="$E2E_LAST_STDOUT"
    auditor="${FROB_VERIFY_BIN:-$CARGO_TARGET_DIR/debug/frob-verify}"
    if [[ ! -x $auditor ]]; then
        e2e_cmd --name auditor -- cargo build -p frob-cert --bin frob-verify
        e2e_assert_eq auditor_build "$E2E_LAST_EXIT" 0
    fi
    e2e_assert_file auditor "$auditor"
    empty="$E2E_WORK_DIR/offline"
    mkdir "$empty"
    for card in T-01 T-03; do
        # Each instance has its own checker, digest and bundle.
        row="$(jq -ce --arg id "$card" '
            [.result | (.identities // [.])[] | select(.card == $id)]
            | select(length == 1) | .[0]
            | select((.identity | length) > 0 and (.checker | length) > 0)
        ' "$proof")"
        digest="$(jq -er '.certificate_hash' <<<"$row")"
        [[ $digest =~ ^[[:xdigit:]]{64}$ ]] || exit 1
        e2e_assert_eq "kernel-$card" "$(jq -er '.kernel_hash' <<<"$row")" "$pose_hash"
        cert="$(jq -er '.path // .certificate_path' <<<"$row")"
        if [[ $cert != /* ]]; then cert="$E2E_REPO_ROOT/$cert"; fi
        e2e_assert_file "bundle-$card" "$cert"
        e2e_cmd --name "verify-$card" -- "$FROB_BIN" --json prove verify "$cert"
        e2e_assert_json "verdict-$card" /result/rows/0/verdict accept
        e2e_assert_json "digest-$card" /result/rows/0/digest "$digest"
        e2e_assert_json "class-$card" /evidence/class Certified
        e2e_assert_json "checker-$card" /evidence/checker "$(jq -er '.checker' <<<"$row")"
        cd "$empty" || exit 2
        e2e_cmd --name "offline-$card" -- env -i "$auditor" --json "$cert"
        cd "$E2E_REPO_ROOT" || exit 2
        e2e_assert_json "offline-$card" /reports/0/verdict accept
        e2e_assert_json "offline-hash-$card" /reports/0/blake3 "$digest"
    done
fi

e2e_step parity "Compare one admitted device against batch CPU"
backend="${FROB_C14_BACKEND:-}"
if ! grep -Fxq 'name = "spark.check"' registries/verbs.toml; then
    e2e_skip "pending spark.check"
else
    if [[ -z $backend ]]; then
        e2e_cmd --name devices -- "$FROB_BIN" --json spark devices
        e2e_assert_eq devices_exit "$E2E_LAST_EXIT" 0
        backend="$(jq -er '.result.devices | map(.id | select(test("^gpu-(cuda|metal):[0-9]+$"))) | first // ""' "$E2E_LAST_STDOUT")"
    fi
    if [[ -z $backend ]]; then
        e2e_skip "no CUDA or Metal device"
    else
        [[ $backend =~ ^gpu-(cuda|metal)(:[0-9]+)?$ ]] || exit 1
        e2e_cmd --name device -- "$FROB_BIN" --json spark check --kernel K-cay-step --backend "$backend" --key "spec-c14-${backend//:/-}-$E2E_RUN_ID"
        e2e_assert_json device_kernel /result/kernel K-cay-step
        class="$(e2e_get /result/claimed_class)"
        e2e_assert_json attained /result/attained_class "$class"
        case "$class" in
            D1) e2e_assert_json same_bits /result/bit_equal true ;;
            D3) e2e_metric device_gap "$(e2e_get /result/max_ulp)" ulp '<=' 4 ;;
            *) exit 1 ;;
        esac
    fi
fi
