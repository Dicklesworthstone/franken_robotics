#!/usr/bin/env bash
# e2e: bead=N22b-39 milestone=M4 labels=control,geometry,symmetry gates= seed=1 timeout_s=3300 needs=cpu plants=
# Exercise the real synthetic-controller handlers on an isolated
# Chronicle ledger. FROB_BIN must be a build with the referee feature.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 6
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
e2e_init control_equivariance N22b-39 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  printf '[dry-run] control_equivariance.sh\n'
  exit 77
fi
cd "${E2E_REPO_ROOT}"
CARGO_TARGET_DIR="$(frob_target_dir "frob-parity-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR FROB_STORE="${E2E_SCRATCH_DIR}/control/ledger.db"
expected_receipt="sr:$(tr -d '[:space:]' < "${E2E_REPO_ROOT}/receipts/HEAD")"
example=(cargo run --quiet --config profile.dev.debug=0 -j 1 -p frob-control --example equivariance --)

e2e_step parity "Check the applied screw and actuator signs, paired dynamics and address vectors"
e2e_cmd --name controller_laws -- cargo test --config profile.test.debug=0 -j 1 -p frob-control \
  --test symmetry_parity --test equivariance_in_law -- --test-threads=1
for case_name in axial_image_sagittal flip_all_or_none_fails latch_shared_draw \
  replay_reproduces_draws terrain_conditioned_equivariance patch_uses_common_worlds_and_actual_contact; do
  e2e_assert_eq "test_$case_name" "$(awk -v n="$case_name" '$1=="test" && $2==n && $NF=="ok"{found++}END{print found+0}' "$E2E_LAST_STDOUT")" 1
done
e2e_cmd --name reflection_type_barrier -- cargo test --config profile.test.debug=0 -j 1 \
  -p frob-control --doc symmetry::parity -- --test-threads=1
e2e_assert_eq reflection_rejected "$(awk '/symmetry::parity/ && /compile[ _]fail/ && /ok$/{n++}END{print n+0}' "$E2E_LAST_STDOUT")" 1
e2e_cmd --name philox_vectors -- cargo test --config profile.test.debug=0 -j 1 -p frob-core \
  --lib -- philox_address_vectors exposure_is_never_a_decision_index --test-threads=1
e2e_assert_eq address_tests "$(awk '/(philox_address_vectors|exposure_is_never_a_decision_index)/ && /ok$/{n++}END{print n+0}' "$E2E_LAST_STDOUT")" 2

check_fixture_evidence() {
  local name="$1"
  e2e_assert_json "${name}_origin" /evidence/origin/0 synthetic
  e2e_assert_json "${name}_reality" /evidence/reality no-claim
  e2e_assert_json "${name}_receipt" /evidence/stack_receipt "$expected_receipt"
  e2e_assert_eq "${name}_clean" "$(jq -r '.evidence.stack_dev // "absent"' "$E2E_LAST_STDOUT")" absent
}

run_latches() {
  local controller="$1" key="$2" expected="$3"
  e2e_cmd --name "$key" -- "$FROB_BIN" eval run two-latch --task two-latch \
    --controller "fixture:$controller" --worlds 256 --run-seed 1 --tier referee --key "$key" --json
  check_fixture_evidence "$key"
  e2e_assert_json "${key}_worlds" /result/worlds 256
  e2e_assert_json "${key}_successes" /result/successes "$expected"
  e2e_assert_json "${key}_count" /result/counts/satisfied "$expected"
  e2e_assert_json "${key}_execution" /result/execution_authorized false
  e2e_assert_eq "${key}_addresses" "$(jq -r '.result.verdicts | map(.world) == [range(256)]' "$E2E_LAST_STDOUT")" true
}

e2e_step tied "Exhaust the deterministic fixed commands"
run_latches latch-tied ceq-2 0
e2e_cmd --name tied_search -- "${example[@]}" tied-search --fixture two-latch --json
e2e_assert_json tied_candidates /tested 2
e2e_assert_json tied_scope /conclusion 'the tied deterministic controller class is excluded on this task'
e2e_assert_json tied_alternative /suggestion 'Try in-law equivariance with one draw shared by both latch commands.'

e2e_step distribution "Replay all addressed commands and inspect the controller by its content ID"
run_latches latch-in-law ceq-3-1 256
law="$E2E_LAST_STDOUT"
controller="$(e2e_get /result/controller_id)"
e2e_cmd --name manifest -- "$FROB_BIN" control show "$controller" --json
check_fixture_evidence manifest
e2e_assert_json controller_identity /result/controller_id "$controller"
e2e_assert_json in_law /result/equivariance/mode in-law
e2e_assert_json stream /result/equivariance/draw/stream 10
for key in entity decision component; do
  e2e_assert_json "draw_$key" "/result/equivariance/draw/$key" 0
done
e2e_assert_eq shared_by "$(jq -c '.result.equivariance.shared_by' "$E2E_LAST_STDOUT")" '[["latch_L","latch_R"]]'
run_latches latch-in-law ceq-3-2 256
first_difference="$(jq -rs '.[0].result.verdicts as $a | .[1].result.verdicts as $b |
  first(range(256) | select($a[.] != $b[.])) // "none"' "$law" "$E2E_LAST_STDOUT")"
e2e_assert_eq first_differing_address "$first_difference" none
e2e_assert_json replay_digest /result/run_digest "$(e2e_get --file "$law" /result/run_digest)"
e2e_cmd --name single_latch -- "$FROB_BIN" sim run two-latch --tier referee --task two-latch \
  --controller "$controller" --seconds 1 --seed 1 --worlds 1 --key ceq-sim --json
check_fixture_evidence sim
e2e_assert_json same_world /result/verdict/trace_digest "$(e2e_get --file "$law" /result/verdicts/0/trace_digest)"

e2e_step signs "Apply the physical reflection and enumerate both random outcomes"
e2e_cmd --name signed_legs -- "${example[@]}" parity --design fixtures/symmetry/mirrored-leg.fbot --json
e2e_assert_eq signed_legs "$(jq -c '.signs' "$E2E_LAST_STDOUT")" '[-1,1,1]'
e2e_cmd --name conditional_law -- "${example[@]}" in-law-check --fixture two-latch --json
e2e_assert_json law_support /outcomes 2
e2e_assert_json mass_moved /mass_moved 0
e2e_assert_json exact_law /exact true

e2e_step patch "Compare terrain and tied commands on the same 64 strip worlds"
for arm in terrain mech-tied; do
  e2e_cmd --name "eval-$arm" -- "$FROB_BIN" eval run quad-sym --task slippery-strip \
    --controller "fixture:patch-$arm" --worlds 64 --run-seed "$E2E_SEED" --tier referee --key "ceq-5-$arm" --json
  check_fixture_evidence "eval-$arm"
  e2e_assert_json "${arm}_seed" /result/run_seed "$E2E_SEED"
  e2e_assert_json "${arm}_count" /result/worlds 64
  verdicts="$E2E_LAST_STDOUT"
  e2e_cmd --name "strip-$arm" -- "${example[@]}" patch --controller "$arm" --worlds 64 --seed "$E2E_SEED" --json
  e2e_assert_json "${arm}_worlds" /worlds 64
  e2e_assert_json "${arm}_example_seed" /seed "$E2E_SEED"
  e2e_assert_json "${arm}_example_controller" /controller_id "$(e2e_get --file "$verdicts" /result/controller_id)"
  # Native CLI and remote example may differ in their last floating-point
  # bits. Keep all addresses exact and check every dimensionless score.
  first_difference="$(jq -ers '.[0].result.verdicts as $a | .[1].returns as $b |
    if ($a|length)==64 and ($b|length)==64 then
      first(range(64) | select($a[.].world != . or $a[.].episode != 0 or
        ($a[.].return|type) != "number" or ($b[.]|type) != "number" or
        (($a[.].return - $b[.])|fabs) > 1e-12)) // "none"
    else error("incomplete strip records") end' "$verdicts" "$E2E_LAST_STDOUT")"
  e2e_assert_eq "${arm}_first_differing_address" "$first_difference" none
  e2e_metric "${arm}_mirror_error" "$(e2e_get /mirror_error)" ratio '<=' 1e-10 --n 64
  e2e_metric "${arm}_mean_return" "$(e2e_get /mean_return)" ratio --n 64
  if [ "$arm" = terrain ]; then
    terrain="$E2E_LAST_STDOUT"
    terrain_cli="$verdicts"
    e2e_assert_json terrain_asymmetric /asymmetric 64
  else
    e2e_assert_json tied_asymmetric /asymmetric 0
    e2e_assert_json common_worlds /world_digest "$(e2e_get --file "$terrain" /world_digest)"
    delta="$(jq -ers '.[0].returns as $a | .[1].returns as $b |
      if ($a|length)==64 and ($b|length)==64 then [range(64) | $a[.] - $b[.]] | add/64 else error("incomplete pair") end' "$terrain" "$E2E_LAST_STDOUT")"
    e2e_metric terrain_minus_tied "$delta" ratio '>' 0 --n 64
    delta="$(jq -ers '.[0].result.verdicts as $a | .[1].result.verdicts as $b |
      [range(64) | $a[.].return - $b[.].return] | add/64' "$terrain_cli" "$verdicts")"
    e2e_metric cli_terrain_minus_tied "$delta" ratio '>' 0 --n 64
  fi
done

e2e_step controls "Reject both uniform sign tables and split latch draws"
e2e_cmd --name reference_step -- "${example[@]}" step-check --signs computed --json
e2e_metric reference_error "$(e2e_get /step_residual)" ratio '<=' 1e-12
for signs in all none; do
  if [ "$signs" = all ]; then control=flip-all-signs; else control=flip-no-signs; fi
  e2e_expect_caught "$control" -- "${example[@]}" step-check --signs "$signs" --json
  e2e_assert_eq "${control}_exit" "$E2E_LAST_EXIT" 3
  e2e_assert_json "${control}_table" /signs "$signs"
  e2e_metric "${control}_error" "$(e2e_get /step_residual)" ratio '>' 1e-6
done
e2e_cmd --name shared_draws -- "${example[@]}" latch --shared-by pair --json
e2e_assert_json shared_draw_success /successes 10000
e2e_expect_caught independent-draws -- "${example[@]}" latch --shared-by none --json
e2e_assert_eq independent_exit "$E2E_LAST_EXIT" 3
e2e_assert_json independent_worlds /worlds 10000
e2e_metric independent_first_failure "$(e2e_get /first_difference)" index '<' 10000
e2e_metric independent_successes "$(e2e_get /successes)" count '>=' 4700 --n 10000
e2e_metric independent_upper_bound "$(e2e_get /successes)" count '<=' 5300 --n 10000
