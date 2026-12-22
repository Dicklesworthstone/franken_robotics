#!/usr/bin/env bash
# e2e: bead=SPEC-C-02 milestone=M0 labels=marrow,lemma,frob-lie seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

if [ "${1:-}" = "--dry-run" ]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c02 SPEC-C-02 "$@"
dry="${E2E_DRY_RUN:-0}"
cd "$E2E_REPO_ROOT" || exit 2
if [ "$dry" != 1 ]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c02-${E2E_RUN_ID}")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 2 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-lie --test laws_c02)
# Only accept a field that occurred once in a measurement emitted by the suite.
measure() {
    awk -v marker="$1" -v field="$2" '
        index($0,marker " ") {
            for (i=1;i<=NF;i++) if (index($i,field "=")==1) {
                value=substr($i,length(field)+2)
                count++
            }
        }
        END { if (count != 1 || value == "") exit 1
              print value }' "$E2E_LAST_STDOUT"
}

e2e_step laws "Run exact, host, chart and compiler cases"
e2e_cmd --name laws_c02 -- "${law[@]}" -- --test-threads=1 --format=pretty
if [ "$dry" != 1 ]; then
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    e2e_assert_eq sample_count "$(measure C02_FLOAT count)" 1000000
    e2e_assert_eq overlap_count "$(measure C02_CHART loops)" 100000
    e2e_assert_eq boundary_count "$(measure C02_CHART boundary)" 4
    e2e_assert_eq chart_cut "$(measure C02_CHART refusal)" FROB-REF-213 --ka KA-042
    e2e_metric f64_peak "$(measure C02_FLOAT f64_ulp)" ulp '<=' 64 --n 1000000 --gate GATE-MARROW-01
    e2e_metric f32_peak "$(measure C02_FLOAT f32_ulp)" ulp '<=' 16 --n 1000000 --gate GATE-MARROW-01
    e2e_metric chart_peak "$(measure C02_CHART peak_ulp)" ulp '<=' 128 --n 100004 --gate GATE-MARROW-01
fi

# Do not accept a build failure as a caught mutation. Inspect each required
# libtest failure independently, even after the first expected failure.
mutant() {
    local id="$1" feature="$2" name count gate=GATE-MARROW-04
    case "$id" in NC-0454|NC-0455|NC-0456) gate=GATE-MARROW-01 ;; esac
    shift 2
    e2e_cmd --name "$id" --expect-exit 101 -- env "FROB_PLANTED=frob-lie/$feature" "${law[@]}" --features planted -- --test-threads=1 --format=pretty
    if [ "$dry" = 1 ]; then return 0; fi
    e2e_assert_eq "exit-$id" "$E2E_LAST_EXIT" 101 --nc "$id"
    e2e_assert_libtest_control "$id" "$gate" "$@"
    for name in "$@"; do
        count="$(awk -v name="$name" '$0=="test " name " ... FAILED" {n++} END {print n+0}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$id-$name" "$count" 1 --nc "$id"
    done
}

e2e_step controls "Build one convention defect at a time"
mutant NC-0454 nc-0454 s1_ad_functor_float s2_pairing_invariant planar_two_link
mutant NC-0455 cx-020 s2_pairing_invariant s1_coadjoint_is_inverse_transpose planar_two_link
mutant NC-0456 nc-0456 s6_chart_loop
mutant NC-0457 nc-0457 s3_coad_dual free_body_momentum s5_generator_sign
mutant NC-0458 nc-0458 s1_coadjoint_is_inverse_transpose s2_pairing_invariant planar_two_link s5_generator_sign
mutant NC-0459 nc-0459 planar_two_link s2_pairing_invariant s5_generator_sign
mutant NC-0460 nc-0460 bracket_basis planar_two_link free_body_momentum s2_pairing_invariant
mutant NC-0461 nc-0461 bracket_tangent bracket_basis s3_coad_dual
mutant NC-0462 nc-0462 s4_parity_preserves reflected_moment_arm reflected_hinge

e2e_step tiers "Check the host rows through the Gauntlet runner"
e2e_tier g0_laws KA-040
e2e_tier g0_laws KA-041
e2e_tier g3_metamorphic KA-042

e2e_step proof "Obtain and replay the T-04 certificate"
if [ "$dry" = 1 ]; then
    exit 77
fi
# The specification precedes both the certifier and the proof verbs.
# Once registered, missing output or refusal is a failure.
if ! grep -Fxq 'name = "prove.kernel"' registries/verbs.toml; then
    e2e_skip "pending BD-021 K-ad-se3 and BD-027 proof commands"
else
    e2e_cmd --name kernel -- "$FROB_BIN" --json prove kernel K-ad-se3
    e2e_assert_json kernel_class /evidence/class Certified
    e2e_assert_json kernel_card /result/card T-04
    digest="$(e2e_get /result/certificate_hash)"
    checker="$(e2e_get /result/checker)"
    test -n "$digest" && test -n "$checker" || exit 1
    e2e_assert_json kernel_hash /evidence/receipt_hash "$digest"
    e2e_assert_json kernel_checker /evidence/checker "$checker"
    cert="$(git ls-files -- '*/K-ad-se3.cert' 'K-ad-se3.cert')"
    e2e_assert_file adjoint_certificate "$E2E_REPO_ROOT/$cert"
    e2e_cmd --name replay -- "$FROB_BIN" --json prove verify "$E2E_REPO_ROOT/$cert"
    e2e_assert_json replay_verdict /result/rows/0/verdict accept
    e2e_assert_json replay_digest /result/rows/0/digest "$digest"
    e2e_assert_json replay_class /evidence/class Certified
    e2e_assert_json replay_checker /evidence/checker "$checker"
fi
