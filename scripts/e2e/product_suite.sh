#!/usr/bin/env bash
# e2e: bead=frob-wp-84-rc-bridge-se9as.48 milestone=M0 labels=test,reality-check gates= seed=0 timeout_s=900 needs=cpu plants=fixed-margin,no-abort
#
# scripts/test_product.sh on a two-crate fixture workspace (scripts/e2e/fixtures/product_suite/ws,
# copied to scratch): `alpha` passes, `beta` has a failing test. Checks, from the runner's
# summary and output: the failing test is named with its panic line and the run exits 1; the
# same failure on the known list exits 0; a known failure that passes exits 1; a binary that is
# killed (abort) or outlives the timeout is "not run", never passed. Logs binaries built, run,
# passed, failed and not run, and wall time.
# Plants: `fixed-margin` fixes beta's assertion before the first run, `no-abort` leaves alpha
# alive in the kill case; with either, this script must fail.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
e2e_init product_suite frob-wp-84-rc-bridge-se9as.48 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
cd "${E2E_REPO_ROOT}"

scratch="$(frob_scratch_dir "product-suite-$$-${RANDOM}")"
mkdir -p "$scratch"
cp -R scripts/e2e/fixtures/product_suite/ws "$scratch/ws"
ws="$scratch/ws"
if e2e_plant fixed-margin; then
  python3 -c 'import sys,pathlib; p=pathlib.Path(sys.argv[1]); p.write_text(p.read_text().replace("    0.0\n", "    1.0\n"))' "$ws/beta/src/lib.rs"
fi
export CARGO_TARGET_DIR="$scratch/target"
run() { # NAME EXPECTED_EXIT ARGS…: test_product.sh on the fixture, with its own log dir
  local name="$1" want="$2"
  shift 2
  e2e_cmd --name "$name" --expect-exit "$want" -- scripts/test_product.sh --root "$ws" --jobs 2 \
    --log-dir "$scratch/$name" "$@"
  e2e_assert_eq "${name}_exit" "$E2E_LAST_EXIT" "$want"
}
summary() { python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$scratch/$1/summary.json" "$2"; }
has() { grep -c -F -- "$2" "$1" || true; }

e2e_step build "Build the fixture once and run it: the failing test is named and the run exits 1"
start=$(date +%s)
run first 1 --known /dev/null
e2e_metric binaries_built "$(summary first binaries_built)" count '==' 3
e2e_metric binaries_run "$(summary first binaries_run)" count '==' 3
e2e_metric binaries_passed "$(summary first passed)" count '==' 2
e2e_metric binaries_failed "$(summary first failed)" count '==' 1
e2e_metric binaries_not_run "$(summary first not_run)" count '==' 0
e2e_assert_eq names_failing_test "$(has "$E2E_LAST_STDOUT" 'FAILED beta/margin margin_is_positive')" 1
e2e_assert_eq shows_panic_line "$(has "$E2E_LAST_STDOUT" 'margin 0 is not > 0')" 1
artifacts="$scratch/first/artifacts.json"

e2e_step known "The same failure on the known list passes the run; a fixed known failure fails it"
printf 'known beta/margin margin_is_positive frob-wp-84-rc-bridge-se9as.48 fixture failure\n' > "$scratch/known"
run known 0 --artifacts "$artifacts" --known "$scratch/known"
e2e_assert_eq lists_known "$(has "$E2E_LAST_STDOUT" 'known failure beta/margin margin_is_positive')" 1
printf 'known alpha/lib tests::adds frob-wp-84-rc-bridge-se9as.48 stale entry\nknown beta/margin margin_is_positive frob-wp-84-rc-bridge-se9as.48 fixture failure\n' > "$scratch/stale"
run stale 1 --artifacts "$artifacts" --known "$scratch/stale"
e2e_assert_eq reports_now_passing "$(has "$E2E_LAST_STDOUT" 'KNOWN FAILURE NOW PASSES alpha/lib tests::adds')" 1

e2e_step kill "A binary killed mid-run, or past its timeout, is not run and never passed"
if e2e_plant no-abort; then unset PRODUCT_SUITE_ABORT; else export PRODUCT_SUITE_ABORT=1; fi
run aborted 1 --artifacts "$artifacts" --known "$scratch/known"
unset PRODUCT_SUITE_ABORT
e2e_assert_eq abort_not_run "$(has "$E2E_LAST_STDOUT" 'NOT RUN alpha/lib: killed by signal')" 1
e2e_metric aborted_passed "$(summary aborted passed)" count '==' 1
export PRODUCT_SUITE_SLEEP_S=60
run slow 1 --artifacts "$artifacts" --known "$scratch/known" --timeout 3
unset PRODUCT_SUITE_SLEEP_S
e2e_assert_eq timeout_not_run "$(has "$E2E_LAST_STDOUT" 'NOT RUN alpha/lib: timed out')" 1
e2e_metric wall_seconds "$(( $(date +%s) - start ))" s --observe
