#!/usr/bin/env bash
# e2e: bead=SPEC-C-12 milestone=M1 labels=skeleton,lemma,frob-design seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"

if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c12 SPEC-C-12 "$@"
dry="${E2E_DRY_RUN:-0}"
cd "$E2E_REPO_ROOT" || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c12-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 2 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-conformance --test laws_c12)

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

e2e_step laws "Run C-12 port composition, five-functor, gear/gyrator, energy and incremental laws"
e2e_cmd --name laws_c12 -- "${law[@]}" -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    e2e_assert_eq dirac_wires "$(reading C12_DIRAC wires)" 1000
    e2e_assert_eq dirac_residual "$(reading C12_DIRAC residual)" 0
    e2e_assert_eq gear_ratio "$(reading C12_GEAR ratio)" "15/2"
    e2e_assert_eq gear_power "$(reading C12_GEAR power)" 0
    e2e_assert_eq energy_steps "$(reading C12_ENERGY steps)" 10
    e2e_assert_eq energy_residual "$(reading C12_ENERGY residual)" 0
    e2e_assert_eq thermal_residual "$(reading C12_ENERGY thermal_residual)" 0
    e2e_assert_eq inc_sequences "$(reading C12_INCREMENTAL sequences)" 1000
    e2e_assert_eq inc_steps "$(reading C12_INCREMENTAL steps)" 8
fi

mutant() {
    local id="$1" feature="$2" gate="$3" expected="$4"
    e2e_cmd --name "$id" --expect-exit 101 -- env "FROB_PLANTED=frob-conformance/$feature" "${law[@]}" --features planted -- --test-threads=1 --format=pretty
    if [[ $dry == 1 ]]; then return 0; fi
    e2e_assert_eq "exit-$id" "$E2E_LAST_EXIT" 101 --nc "$id"
    e2e_assert_libtest_control "$id" "$gate" --exact "$expected"
}

e2e_step controls "Inject one C-12 defect per isolated build and assert the exact failing law"
mutant NC-0525 nc-0525 GATE-SKEL-02 s1_functor_laws_kinematic
mutant NC-0526 nc-0526 GATE-SKEL-02 s1_functor_laws_dynamic
mutant NC-0527 nc-0527 GATE-SKEL-02 s1_functor_laws_geometric
mutant NC-0528 nc-0528 GATE-SKEL-02 s1_functor_laws_budget
mutant NC-0529 nc-0529 GATE-SKEL-02 s1_functor_laws_symmetry
mutant NC-0530 nc-0530 GATE-SINEW-02 s2_wiring_power_zero
mutant NC-0531 nc-0531 GATE-SINEW-02 s3_algebraic_loop_refused
mutant NC-0532 nc-0532 GATE-SKEL-02 s4_gear_law
mutant NC-0533 nc-0533 GATE-SKEL-02 s4_gyrator_law
mutant NC-0534 nc-0534 GATE-SINEW-02 s5_energy_balance_exact
mutant NC-0535 nc-0535 GATE-CHRON-03 s5_energy_balance_exact
mutant NC-0536 nc-0536 GATE-SINEW-02 s6_reversed_port_refused
mutant NC-0537 nc-0537 GATE-SKEL-06 s6_reversed_port_refused
mutant NC-0538 nc-0538 GATE-SKEL-02 s7_mirror_equals_expanded
mutant NC-0539 nc-0539 GATE-SKEL-06 s8_incremental_equals_full

e2e_step tiers "Run G0 (KA-075, KA-078) and G1 (KA-076) host rows with and without controls"
e2e_tier g0_laws KA-075
e2e_tier g0_laws KA-078
e2e_tier g1_known_answers KA-076
e2e_tier g0_laws KA-075 --mutations
e2e_tier g0_laws KA-078 --mutations
e2e_tier g1_known_answers KA-076 --mutations
if [[ $dry == 1 ]]; then exit 77; fi

e2e_step design_cli "Check reversed_sign and algebraic_loop fixtures through design.check when landed"
if ! grep -Fxq 'name = "design.check"' registries/verbs.toml; then
    e2e_skip "pending BD-054 for design.check refusal probes on fixtures/ports/*.fbot"
else
    e2e_cmd --name reversed_sign --expect-exit 2 -- "$FROB_BIN" --json design check fixtures/ports/reversed_sign.fbot
    e2e_assert_json reversed_code /refusal/code FROB-REF-108
    e2e_cmd --name algebraic_loop --expect-exit 2 -- "$FROB_BIN" --json design check fixtures/ports/algebraic_loop.fbot
    e2e_assert_json loop_code /refusal/code FROB-REF-108
fi

e2e_step referee_energy "Run motor_gear_link on referee tier and assert telemetry.energy ledger when landed"
if ! grep -Fxq 'name = "telemetry.energy"' registries/verbs.toml || ! grep -Fxq 'name = "sim.run"' registries/verbs.toml; then
    e2e_skip "pending BD-076 and BD-092 for referee rollout and telemetry.energy ledger"
else
    e2e_cmd --name sim_mgl -- "$FROB_BIN" sim run fixtures/ports/motor_gear_link.fbot --tier referee --seconds 2 --seed "$E2E_SEED" --key "spec-c12-mgl-$E2E_RUN_ID" --json
    e2e_assert_eq sim_exit "$E2E_LAST_EXIT" 0
    run_id="$(e2e_get /result/run_id)"
    e2e_cmd --name energy_mgl -- "$FROB_BIN" telemetry energy "$run_id" --json
    e2e_assert_eq energy_exit "$E2E_LAST_EXIT" 0
    e2e_metric referee_residual "$(e2e_get /result/relative_residual)" relative '<=' 1e-9
fi
