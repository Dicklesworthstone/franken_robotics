#!/usr/bin/env bash
# e2e: bead=frob-n13-14-qhue milestone=M1 labels=marrow,algebra,irreps gates= seed=0 timeout_s=300 needs=cpu plants=
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
e2e_init algebra_irreps_smoke frob-n13-14-qhue "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
cd "${E2E_REPO_ROOT}"
bin="${FROB_BIN:-frob}"

check_count() {
    local name="$1" group="$2" rep="$3" expected="$4" dense="$5"
    e2e_cmd --name "$name" -- "$bin" algebra irreps "$group" --rep "$rep" --json --no-daemon
    e2e_assert_eq "${name}_exit" "$E2E_LAST_EXIT" 0
    e2e_assert_eq "${name}_exact" "$(jq -rs 'length == 1 and (.[0] |
        .ok == true and .verb == "algebra.irreps" and .evidence.reality == "no-claim"
        and .result.free_parameters == .result.reynolds_rank and
        all(.result.character_table[][]; type=="string"))' "$E2E_LAST_STDOUT")" true
    e2e_metric "${name}_free" "$(jq -er '.result.free_parameters' "$E2E_LAST_STDOUT")" count '==' "$expected"
    e2e_metric "${name}_dense" "$(jq -er '.result.unconstrained_parameters' "$E2E_LAST_STDOUT")" count '==' "$dense"
}

e2e_step counts "Check the cyclic pair, the full regular layer and the registry example"
check_count c3 C3 permutation:3 3 9
check_count regular C2xC2 'regular*64' 16384 65536
check_count published C2xC2 permutation:4 4 16
e2e_assert_eq four_real "$(jq -r '.result.input.constituents |
    length==4 and all(.[]; .type=="real" and .multiplicity==1)' "$E2E_LAST_STDOUT")" true

e2e_step quaternion "Reject the quaternionic block and inspect all four repairs"
e2e_expect_refusal FROB-REF-214 3 -- "$bin" algebra irreps --args-file tests/fixtures/irreps/q8_regular.json --json --no-daemon
e2e_assert_eq q8_exit "$E2E_LAST_EXIT" 3
e2e_assert_eq q8_payload "$(jq -rs 'length==1 and (.[0] |
    .ok==false and .refusal.code=="FROB-REF-214" and .refusal.retry=="never" and
    (.refusal.observed | fromjson | .order==8 and .degree==2 and .indicator== -1
        and (.character|sort)==["-2","0","0","0","2"]) and
    (.refusal.repairs|map(.action) | length==4 and
        (.[0]|contains("analyze.symmetry")) and (.[1]|contains("subgroup")) and
        (.[2]|contains("radial")) and (.[3]|contains("augmentation"))))' "$E2E_LAST_STDOUT")" true
