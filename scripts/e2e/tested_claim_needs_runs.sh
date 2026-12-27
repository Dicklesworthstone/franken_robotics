#!/usr/bin/env bash
# e2e: bead=RC2-06 milestone=M1 labels=honesty,m1,reality-check,solid gates= seed=1 timeout_s=1800 needs=cpu plants=skip-verdict-check
# End-to-end verification of RC2-06: closing the Tested-claim doorway hole in
# frob_arena::runner::issue_tested_scorecard_claim.
#
# Exercises:
#   1. frob-arena unit suite, bare-Scorecard compile-fail doctest, GravityReport
#      compile-fail doctest, and the negative controls rc2-06-skip-verdict-check
#      and rc2-06-trust-ledger.
#   2. Real `frob eval run two-latch` into an isolated Chronicle ledger, claiming
#      it via ChronicleRunSource (capped at Estimated + origin_synthetic=true per
#      Approach #4 / INV-GAUNT-04), and refusing tampered ledger copies (verdict,
#      trace_digest, design_id) naming the exact offending row.
#   3. Invented rows that call themselves a referee run: at most Estimated.
# Not covered: a live Tested claim. Tested needs every episode run again, and no verb
# records referee episodes with verdicts yet (RC2-11 brings the first).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

export RCH_REQUIRE_REMOTE=1
export CARGO_BUILD_JOBS=1

e2e_init tested_claim_needs_runs RC2-06 "$@"

if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  printf '[dry-run] tested_claim_needs_runs.sh\n'
  exit 77
fi

frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 6
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4

cd "${E2E_REPO_ROOT}" || exit 1
CARGO_TARGET_DIR="$(frob_target_dir "frob-rc2-06-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR

claim_tool=(cargo run --quiet --config profile.dev.debug=0 -j 1 -p frob-chronicle --example claim_scorecard --)

arena_extra_args=()
arena_extra_env=()
arena_cmd_name="arena_doorway_unit"
skip_verdict_tag=""
if e2e_plant skip-verdict-check; then
  arena_extra_args=(--features planted)
  arena_extra_env=("FROB_PLANTED=frob-arena/rc2-06-skip-verdict-check")
  arena_cmd_name="skip-verdict-check:arena_doorway_unit"
  skip_verdict_tag="skip-verdict-check:"
fi

e2e_step unit "Run frob-arena & frob-chronicle doorway tests, compile-fail barriers, and negative control"
e2e_cmd --name "${arena_cmd_name}" -- \
  env ${arena_extra_env[@]+"${arena_extra_env[@]}"} \
  cargo test --config profile.test.debug=0 -j 1 -p frob-arena \
  ${arena_extra_args[@]+"${arena_extra_args[@]}"} \
  --test tested_claim_doorway -- --test-threads=1
for case_name in \
  accept_verified_referee_runs_mints_tested_claim \
  missing_run_is_refused_and_names_row \
  unfinished_run_is_refused_and_names_row \
  wrong_design_is_refused_and_names_row \
  wrong_controller_is_refused_and_names_row \
  wrong_trace_digest_is_refused_and_names_exact_row \
  wrong_verdict_is_refused_and_names_exact_row \
  synthetic_and_fixture_runs_are_capped_at_estimated \
  rows_alone_never_give_tested \
  invented_rows_are_refused_by_running_them_and_name_the_row \
  an_episode_that_cannot_be_run_is_refused_and_names_row \
  nothing_is_run_for_a_claim_that_is_capped_or_refused \
  wrong_task_is_refused_and_names_row \
  the_same_episode_counts_once \
  another_order_and_another_seed_are_no_duplicates \
  digest_changes_when_episode_order_or_content_changes; do
  assert_name="unit_${case_name}"
  if [ -n "${skip_verdict_tag}" ] && [ "${case_name}" = "wrong_verdict_is_refused_and_names_exact_row" ]; then
    assert_name="${skip_verdict_tag}${assert_name}"
  fi
  e2e_assert_eq "${assert_name}" \
    "$(awk -v n="$case_name" '$1=="test" && $2==n && $NF=="ok"{found++}END{print found+0}' "$E2E_LAST_STDOUT")" 1
done
if e2e_plant skip-verdict-check; then
  exit 1
fi

e2e_cmd --name bare_scorecard_compile_fail -- \
  cargo test --config profile.test.debug=0 -j 1 -p frob-arena \
  --doc runner::issue_tested_scorecard_claim -- --test-threads=1
e2e_assert_eq bare_scorecard_rejected \
  "$(awk '/issue_tested_scorecard_claim/ && /compile[ _]fail/ && /ok$/{n++}END{print n+0}' "$E2E_LAST_STDOUT")" 1

e2e_cmd --name gravity_report_compile_fail -- \
  cargo test --config profile.test.debug=0 -j 1 -p frob-control \
  --doc symmetry::use_group::GravityReport -- --test-threads=1
e2e_assert_eq gravity_report_rejected \
  "$(awk '/GravityReport/ && /compile[ _]fail/ && /ok$/{n++}END{print n+0}' "$E2E_LAST_STDOUT")" 1

e2e_expect_caught negative_control_skip_verdict -- \
  env FROB_PLANTED=frob-arena/rc2-06-skip-verdict-check \
  cargo test --config profile.test.debug=0 -j 1 -p frob-arena \
  --features planted --test tested_claim_doorway \
  wrong_verdict_is_refused_and_names_exact_row -- --test-threads=1

e2e_expect_caught negative_control_trust_ledger -- \
  env FROB_PLANTED=frob-arena/rc2-06-trust-ledger \
  cargo test --config profile.test.debug=0 -j 1 -p frob-arena \
  --features planted --test tested_claim_doorway \
  rows_alone_never_give_tested -- --test-threads=1

e2e_cmd --name chronicle_run_source_tests -- \
  cargo test --config profile.test.debug=0 -j 1 -p frob-chronicle \
  --test run_source_doorway -- --test-threads=1

e2e_step two_latch "Execute frob eval run two-latch, claim from ledger, and refuse tampered copies"
if [ -z "${FROB_BIN:-}" ] || [ ! -x "${FROB_BIN}" ]; then
  e2e_cmd --name build_frob_referee -- \
    cargo build --config profile.dev.debug=0 -j 1 -p frob-cli --features referee --bin frob
  FROB_BIN="${CARGO_TARGET_DIR}/debug/frob"
  export FROB_BIN
fi
e2e_assert_file frob_bin_exists "${FROB_BIN}"

TWO_LATCH_DB="${E2E_SCRATCH_DIR}/ledger/two_latch.db"
mkdir -p "$(dirname "${TWO_LATCH_DB}")"
export FROB_STORE="${TWO_LATCH_DB}"

e2e_cmd --name eval_run_two_latch -- \
  "${FROB_BIN}" eval run two-latch --task two-latch \
  --controller fixture:latch-in-law --worlds 4 --run-seed "${E2E_SEED}" \
  --tier referee --key "rc2-06-two-latch-${E2E_SEED}" --json
e2e_assert_json two_latch_worlds /result/worlds 4
e2e_assert_json two_latch_successes /result/successes 4

two_latch_run="$(e2e_get /result/run)"
two_latch_run_digest="$(e2e_get /result/run_digest)"
two_latch_ep0_digest="$(e2e_get /result/verdicts/0/trace_digest)"
e2e_assert_eq two_latch_run_digest_len "${#two_latch_run_digest}" 64

e2e_cmd --name claim_two_latch_untampered -- \
  "${claim_tool[@]}" claim --ledger "${TWO_LATCH_DB}" --run "${two_latch_run}" --battery rc2-06-two-latch
e2e_assert_json two_latch_claim_ok /ok true
e2e_assert_json two_latch_claim_run /run_id "${two_latch_run}"
e2e_assert_json two_latch_claim_class /claim_class Estimated
e2e_assert_json two_latch_origin_synthetic /origin_synthetic true
e2e_assert_json two_latch_claim_episodes /episodes 4
e2e_assert_json two_latch_claim_ep0_digest /trace_digests/0 "${two_latch_ep0_digest}"
two_latch_claim_digest="$(e2e_get /claim_digest)"
e2e_assert_eq two_latch_claim_digest_len "${#two_latch_claim_digest}" 64
e2e_metric two_latch_episodes 4 count '==' 4

# Tamper 1: edit stored verdict on world 1 -> verdict-mismatch at row 1
tamper_verdict_db="${E2E_SCRATCH_DIR}/ledger/two_latch_tamper_verdict.db"
e2e_cmd --name tamper_two_latch_verdict -- \
  "${claim_tool[@]}" tamper --src "${TWO_LATCH_DB}" --dst "${tamper_verdict_db}" \
  --run "${two_latch_run}" --mode verdict --world 1
e2e_expect_caught refuse_tampered_verdict -- \
  "${claim_tool[@]}" claim --ledger "${TWO_LATCH_DB}" --verify-ledger "${tamper_verdict_db}" \
  --run "${two_latch_run}" --battery rc2-06-two-latch
e2e_assert_eq tamper_verdict_exit "${E2E_LAST_EXIT}" 3
e2e_assert_json tamper_verdict_ok /ok false
e2e_assert_json tamper_verdict_code /refusal_code verdict-mismatch
e2e_assert_json tamper_verdict_row /row_index 1

# Tamper 2: edit stored trace_digest on world 2 -> trace-digest-mismatch at row 2
tamper_trace_db="${E2E_SCRATCH_DIR}/ledger/two_latch_tamper_trace.db"
e2e_cmd --name tamper_two_latch_trace -- \
  "${claim_tool[@]}" tamper --src "${TWO_LATCH_DB}" --dst "${tamper_trace_db}" \
  --run "${two_latch_run}" --mode trace-digest --world 2
e2e_expect_caught refuse_tampered_trace -- \
  "${claim_tool[@]}" claim --ledger "${TWO_LATCH_DB}" --verify-ledger "${tamper_trace_db}" \
  --run "${two_latch_run}" --battery rc2-06-two-latch
e2e_assert_eq tamper_trace_exit "${E2E_LAST_EXIT}" 3
e2e_assert_json tamper_trace_ok /ok false
e2e_assert_json tamper_trace_code /refusal_code trace-digest-mismatch
e2e_assert_json tamper_trace_row /row_index 2

# Tamper 3: edit stored design_id -> design-mismatch at row 0
tamper_design_db="${E2E_SCRATCH_DIR}/ledger/two_latch_tamper_design.db"
e2e_cmd --name tamper_two_latch_design -- \
  "${claim_tool[@]}" tamper --src "${TWO_LATCH_DB}" --dst "${tamper_design_db}" \
  --run "${two_latch_run}" --mode design-id
e2e_expect_caught refuse_tampered_design -- \
  "${claim_tool[@]}" claim --ledger "${TWO_LATCH_DB}" --verify-ledger "${tamper_design_db}" \
  --run "${two_latch_run}" --battery rc2-06-two-latch
e2e_assert_eq tamper_design_exit "${E2E_LAST_EXIT}" 3
e2e_assert_json tamper_design_ok /ok false
e2e_assert_json tamper_design_code /refusal_code design-mismatch
e2e_assert_json tamper_design_row /row_index 0

# Nothing ran here: the rows are invented and call themselves a referee run. That must never give Tested.
e2e_step invented "Write invented referee rows, get no more than Estimated, and refuse tamper"
INVENTED_DB="${E2E_SCRATCH_DIR}/ledger/invented.db"
e2e_cmd --name record_invented_run -- \
  "${claim_tool[@]}" record-invented --ledger "${INVENTED_DB}" \
  --design threshold-cart-60 --controller c:cart-referee-v1 \
  --task lip-12mm-high-load --worlds 3 --seed "${E2E_SEED}"
invented_run="$(e2e_get /run_id)"
invented_ep0_digest="$(e2e_get /trace_digests/0)"

e2e_cmd --name claim_invented_untampered -- \
  "${claim_tool[@]}" claim --ledger "${INVENTED_DB}" --run "${invented_run}" --battery rc2-06-invented
e2e_assert_json invented_claim_ok /ok true
e2e_assert_json invented_claim_run /run_id "${invented_run}"
e2e_assert_json invented_claim_class /claim_class Estimated
e2e_assert_json invented_origin_synthetic /origin_synthetic false
e2e_assert_json invented_claim_episodes /episodes 3
e2e_assert_json invented_claim_ep0_digest /trace_digests/0 "${invented_ep0_digest}"
invented_claim_digest="$(e2e_get /claim_digest)"
e2e_assert_eq invented_claim_digest_len "${#invented_claim_digest}" 64
e2e_metric invented_episodes 3 count '==' 3

tamper_invented_db="${E2E_SCRATCH_DIR}/ledger/invented_tamper_verdict.db"
e2e_cmd --name tamper_invented_verdict -- \
  "${claim_tool[@]}" tamper --src "${INVENTED_DB}" --dst "${tamper_invented_db}" \
  --run "${invented_run}" --mode verdict --world 1
e2e_expect_caught refuse_tampered_invented -- \
  "${claim_tool[@]}" claim --ledger "${INVENTED_DB}" --verify-ledger "${tamper_invented_db}" \
  --run "${invented_run}" --battery rc2-06-invented
e2e_assert_eq tamper_invented_exit "${E2E_LAST_EXIT}" 3
e2e_assert_json tamper_invented_ok /ok false
e2e_assert_json tamper_invented_code /refusal_code verdict-mismatch
e2e_assert_json tamper_invented_row /row_index 1
