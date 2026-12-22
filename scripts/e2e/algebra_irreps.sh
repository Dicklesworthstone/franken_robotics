#!/usr/bin/env bash
# e2e: bead=N13-20 milestone=M1 labels=marrow,algebra,irreps gates=GATE-MARROW-02 seed=0 timeout_s=3500 needs=cpu
# FROB_ALGEBRA_MUTANT names a separate RCH build with frob-verbs/planted (invoked with FROB_PLANTED=frob-verbs/nc-algebra-irreps).
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT"
reader=(python3 -I -B scripts/e2e/algebra_irreps.py)
small="${E2E_SMALL:-0}"
dry="${E2E_DRY_RUN:-0}"
if [ "${1:-}" = --dry-run ]; then dry=1; shift; fi
if [ "$dry" = 1 ]; then
    FROB_BIN=frob
    FROB_MCP_BIN=frob-mcp
    FROB_ALGEBRA_MUTANT=frob-with-nc-algebra-irreps
else
    : "${FROB_ALGEBRA_MUTANT:?expected a separate RCH debug mutation binary}"
    e2e_init algebra_irreps N13-20 "$@"
    cd "$E2E_REPO_ROOT"
    if [ "$small" = 0 ]; then e2e_gate GATE-MARROW-02; fi
    e2e_step operator "Discover the linked algebra operator"
    wire="$E2E_WORK_DIR/wire"
    mkdir "$wire"
fi

# Preserve argv in dry mode without opening a store or starting any binaries.
capture() {
    local key="$1" code="$2"
    shift 2
    if [ "$dry" = 1 ]; then printf '%s\n' "$*"; return; fi
    if [ "$code" = ok ]; then
        e2e_cmd --name "$key" -- "$@"
        e2e_assert_eq "${key}_exit" "$E2E_LAST_EXIT" 0
    else
        e2e_expect_refusal "$code" 3 -- "$@"
        e2e_assert_eq "${key}_exit" "$E2E_LAST_EXIT" 3
    fi
    cp "$E2E_LAST_STDOUT" "$wire/$key.json"
}

capture doctor ok "$FROB_BIN" doctor --json --no-daemon
if [ "$dry" != 1 ]; then e2e_assert_json doctor_ok /ok true; fi
capture capabilities ok "$FROB_BIN" capabilities --json --no-daemon
if [ "$dry" != 1 ]; then
    e2e_assert_eq linked "$(jq -r '.ok and
        ([.result.capabilities[] | select(.verb=="algebra.irreps") | .linked] == [true])' \
        "$wire/capabilities.json")" true
    e2e_step families "Compare analytic characters and labelled projector traces twice"
fi
groups="$("${reader[@]}" references)"
start=$SECONDS
for group in $groups; do
    case "$small:$group" in 1:[CD][789]*|1:[CD]1[012]*) continue ;; esac
    args=(algebra irreps --family "$group" --in natural --out natural --json --no-daemon)
    capture "$group" ok "$FROB_BIN" "${args[@]}"
    capture "$group.again" ok "$FROB_BIN" "${args[@]}"
    case "$group" in
        C3|D5|S4)
            request="$(printf '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"algebra_irreps","arguments":{"family":"%s","in":"natural","out":"natural"}}}' "$group")"
            capture "$group.mcp" ok "$FROB_MCP_BIN" --stdio-once "$request"
            if [ "$dry" = 1 ]; then
                capture "$group.mutated" ok "$FROB_ALGEBRA_MUTANT" "${args[@]}"
            else
                capture "$group.mutated" ok env FROB_PLANTED=frob-verbs/nc-algebra-irreps "$FROB_ALGEBRA_MUTANT" "${args[@]}"
            fi
            ;;
    esac
done
if [ "$dry" != 1 ]; then
    e2e_metric gate_loop "$((SECONDS-start))" s '<=' 120 --observe
    e2e_step examples "Permute the four points of S4 and check the published counts"
fi
# Conjugate (01) and (0123) by (02). Preserve the generator order.
renamed='[{"images":[0,2,1,3],"signs":[1,1,1,1]},{"images":[3,0,1,2],"signs":[1,1,1,1]}]'
capture relabel ok "$FROB_BIN" algebra irreps --generators "$renamed" --rep natural --json --no-daemon
known() {
    capture "$1" ok "$FROB_BIN" algebra irreps --family "$2" --in "$3" --out "$3" --json --no-daemon
}
known cyclic C3 permutation:3
known regular C2xC2 'regular*64'
known dihedral D6 permutation:6
known rotation C6 permutation:6
example="$("${reader[@]}" example)"
argv=()
while IFS= read -r arg; do argv+=("$arg"); done <<< "$example"
capture published ok "$FROB_BIN" "${argv[@]}" --no-daemon

if [ "$dry" != 1 ]; then e2e_step refused "Inspect quaternion, size and protocol refusals"; fi
wide='[{"images":[1,0,2,3,4,5],"signs":[1,1,1,1,1,1]},{"images":[1,2,3,4,5,0],"signs":[1,1,1,1,1,1]}]'
bad='[{"images":[0,0],"signs":[1,1]}]'
capture quaternion FROB-REF-214 "$FROB_BIN" algebra irreps --args-file tests/fixtures/irreps/q8_regular.json --json --no-daemon
capture wide FROB-REF-214 "$FROB_BIN" algebra irreps --generators "$wide" --json --no-daemon
capture oversize FROB-REF-215 "$FROB_BIN" algebra irreps --args-file tests/fixtures/irreps/oversize.json --json --no-daemon
capture malformed FROB-REF-802 "$FROB_BIN" algebra irreps --generators "$bad" --json --no-daemon
if [ "$dry" = 1 ]; then
    echo 'python3 -I -B scripts/e2e/algebra_irreps.py compare <wire-directory> <small>'
    if [ "$small" = 0 ]; then
        echo 'cargo test -p frob-conformance --test g1_known_answers --features gauntlet-mutations -- GATE-MARROW-02'
    fi
    exit 77
fi

e2e_step compare "Check the bytes against the pinned oracle and locate each planted defect"
e2e_cmd --name oracle -- "${reader[@]}" compare "$wire" "$small"
if [ "$E2E_LAST_EXIT" != 0 ]; then
    e2e_assert_eq exact_comparison "$(cat "$E2E_LAST_STDERR")" agreement
    cat "$E2E_LAST_STDERR" >&2
    exit 1
fi
summary="$E2E_LAST_STDOUT"
for metric in presentations classes entries disagreements controls parity repeated metamorphisms known_answers refusals; do
    e2e_metric "$metric" "$(jq -er ".$metric" "$summary")" count
done
e2e_metric peak_bits "$(jq -er .peak_bits "$summary")" bits '<=' 63
e2e_assert_json disagreements /disagreements 0
e2e_assert_json controls /controls 3
if [ "$small" = 1 ]; then e2e_assert_json reduced /presentations 25; exit 0; fi
e2e_assert_json complete /presentations 49
e2e_step gate "Run KA-258 with registered controls and verify its content address"
CARGO_TARGET_DIR="$(frob_target_dir "irreps-$E2E_RUN_ID")"
export CARGO_TARGET_DIR CARGO_BUILD_JOBS=1 RCH_REQUIRE_REMOTE=1 FROB_TEST_SEED="$E2E_SEED"
frob_disk_preflight "$CARGO_TARGET_DIR" 8
if [ -n "${FROB_G1_BIN:-}" ]; then
    e2e_cmd --name g1 -- "$FROB_G1_BIN" GATE-MARROW-02
else
    e2e_tier g1_known_answers GATE-MARROW-02 --mutations
fi
e2e_assert_eq tier_exit "$E2E_LAST_EXIT" 0
receipt="$(awk '/^receipt: / {sub(/^receipt: /,""); print}' "$E2E_LAST_STDOUT")"
e2e_cmd --name receipt -- "${reader[@]}" receipt "$receipt" "$E2E_SEED"
e2e_assert_eq receipt_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then cat "$E2E_LAST_STDERR" >&2; exit 1; fi
e2e_assert_json gate /gate GATE-MARROW-02
cat "$E2E_LAST_STDOUT"
