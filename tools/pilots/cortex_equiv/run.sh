#!/usr/bin/env bash
# e2e: bead=N23b-22 milestone=M3 labels=cortex,pilot seed=40217 timeout_s=3500 needs=cpu
# Supply the RCH-built launcher, e.g. FROB_LAUNCH=/.../frob-launch bash tools/pilots/cortex_equiv/run.sh
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
cd "$root"
# shellcheck source=scripts/e2e/lib.sh
source scripts/e2e/lib.sh
export OPENBLAS_NUM_THREADS=1 VECLIB_MAXIMUM_THREADS=1 OMP_NUM_THREADS=1 MKL_NUM_THREADS=1
oracle=(uv run --offline --isolated --no-project --no-build --python 3.12
        --with numpy==2.2.6 --with mujoco==3.2.7 -- python -I -B)
study=tools/pilots/cortex_equiv
inspect_pilot() { "${oracle[@]}" "$study/analysis.py" "$@"; }
if [ "${1:-}" = "--check" ]; then
    inspect_pilot check
    exit 0
fi
[ "$#" = 0 ] || { echo "expected --check or no arguments" >&2; exit 2; }
[ -x "${FROB_LAUNCH:?provide the RCH-built frob-launch}" ] || exit 2
[ -x "${FROB_E2E_TOOL:-target/debug/frob-e2e}" ] || exit 2
[ "${E2E_DRY_RUN:-0}" = 0 ] || exit 77
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 2
frob_disk_preflight "$root/target" 2
protocol="$(inspect_pilot check)"
output="$root/target/e2e-logs/pilot_cortex_equiv"
mkdir -p "$output"
campaign="$(mktemp -d "$output/inputs.XXXXXXXX")"
export E2E_LOGS_ROOT="$campaign/logs"
export E2E_SCRATCH_ROOT="$campaign/work"
inspect_pilot schedule > "$campaign/pairs"
echo "protocol=$protocol campaign=$campaign"
set +e
(
    set -euo pipefail
    e2e_init pilot_cortex_equiv N23b-22 tool=incumbent evidence=none request=R15 \
        ruling=owner-approved-with-limits "protocol=$protocol"
    cd "$root"
    e2e_gate KILL-EQUIV
    while read -r arm seed; do
        key="$arm-$seed"
        e2e_step "$key" "Incumbent MuJoCo velocity pilot, $arm, paired seed $seed"
        e2e_cmd --name "$key" -- "$FROB_LAUNCH" --scope gate:KILL-EQUIV --request R15 \
            --devices 1 --device-ids 0 --cores 3 --mem-gib 5 --wall-s 1200 --json -- \
            "${oracle[@]}" "$study/pilot.py" run "$arm" "$seed" < /dev/null
        cat "$E2E_LAST_STDERR" >&2
        cat "$E2E_LAST_STDOUT" > "$campaign/$key.jsonl"
        if [ "$E2E_LAST_EXIT" != 0 ]; then
            cat "$E2E_LAST_STDOUT" >&2
            exit "$E2E_LAST_EXIT"
        fi
        inspect_pilot verify "$campaign/$key.jsonl" "$arm" "$seed" > "$campaign/$key.meter"
        echo "$key $(cat "$campaign/$key.meter")"
        e2e_metric "${key}_device_seconds" "$(jq -er '.device_seconds' "$campaign/$key.meter")" s --observe
    done < "$campaign/pairs"
    e2e_step results "Paired sample, compute and distribution-shift comparison"
    report="$campaign/result.json"
    inspect_pilot summary "$campaign" > "$report"
    e2e_assert_eq every_run_metered "$(jq -er '.launches | length' "$report")" 22
    e2e_metric device_hours "$(jq -er '.total_r15_us / 3600000000' "$report")" h "<=" 10
    e2e_metric step_ratio "$(jq -er '.ratio.value' "$report")" ratio "<=" 0.70 --observe
    e2e_metric wall_matched_difference "$(jq -er '.wall_delta.value' "$report")" return ">" 0 --observe
    # Convention 15. Test the reading independently of the scientific verdict.
    e2e_assert_eq sample_clause "$(jq -r '.sample_clause' "$report")" \
        "$(jq -r '(.censored | not) and .ratio.value <= 0.70' "$report")"
    e2e_assert_eq equal_compute_clause "$(jq -r '.compute_clause' "$report")" \
        "$(jq -r '.wall_delta.value > 0' "$report")"
    for arm in raw augment equivariant oversized; do
        e2e_metric "${arm}_wall" "$(jq -er ".means.$arm.wall_ns / 1000000000" "$report")" s --observe
        e2e_metric "${arm}_patch" "$(jq -er ".means.$arm.patch" "$report")" return --observe
    done
    for check in potency nulls latches oversized; do
        e2e_assert_eq "$check" "$(jq -r ".controls.$check" "$report")" true
    done
    # The outcome of the scientific test is independent of harness health.
    e2e_assert_eq registered_protocol "$(jq -er .protocol "$report")" "$(inspect_pilot check)"
    jq -c '{means,rankings,ratio,wall_delta,controls,verdict,device_us}' "$report"
)
status=$?
set -e
inspect_pilot publish "$campaign" "$protocol"
exit "$status"
