#!/usr/bin/env bash
# e2e: bead=N10a-10 milestone=M1 labels=marrow,algebra,frob-algebra gates=GATE-MARROW-02 seed=0 timeout_s=3500 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
if [ "${1:-}" = --dry-run ]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c09_reps N10a-10 "$@"
dry="${E2E_DRY_RUN:-0}"
cd "$E2E_REPO_ROOT" || exit 2
if [ "$dry" != 1 ]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c09-reps-${E2E_RUN_ID}")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 8
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"

# The one line of the suite that starts with these words, or a failure.
line() {
    awk -v head="c09_reps $1 " 'index($0, head)==1 {n++; text=$0} END {if(n!=1) exit 1; print text}' "$laws"
}
# Compare `name=value` in that line.
same() {
    local text observed=missing
    if text="$(line "$1")"; then
        observed="$(awk -v key="$2=" '{for(i=1;i<=NF;i++) if(index($i,key)==1) print substr($i,length(key)+1)}' <<< "$text")"
    fi
    e2e_assert_eq "$3" "$observed" "$4" --ka KA-067
}

e2e_step laws "Check R1 to R8 on the reference model and on frob_algebra::irreps"
e2e_cmd --name laws -- cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-algebra \
    --config "env.FROB_TEST_SEED='$E2E_SEED'" --test laws_c09_reps -- --test-threads=1 --nocapture
if [ "$dry" != 1 ]; then
    laws="$E2E_LAST_STDOUT"
    # With --nocapture a report may follow "test name ... " on the same line.
    awk '{sub(/^test [^ ]+ \.\.\. /, ""); print}' "$laws" > "$E2E_WORK_DIR/laws.txt"
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    e2e_assert_eq laws_tests "$(awk '/^test result: ok\./ {print $4, $6, $8, $12}' "$laws")" "14 0 0 0"
    laws="$E2E_WORK_DIR/laws.txt"
    same "law=R2" groups groups 49
    same "law=R2" runs character_tables 98
    same "law=R3" runs projector_sets 152
    same "law=R4" averages averages 9800
    same "law=R5" counts commutants 9800
    same "law=R5" block_maps block_maps 4900
    while read -r dimension width name; do
        same "law=hand_pilot dimension=$dimension of=$width" dimension "$name" "$dimension"
    done <<'PILOTS'
3 9 three_legs_c3
16384 65536 regular_c2xc2
4 36 six_legs_d6
2 4 two_legs_c2
PILOTS
fi

e2e_step controls "Leave out the conjugate, which keeps idempotence and exchanges the labels"
if [ "$dry" != 1 ]; then
    for group in C3 C5 C7; do
        for fixture in trace mode table; do
            caught=false
            if line "law=control missing_conjugate $group $fixture:" > /dev/null; then caught=true; fi
            e2e_assert_eq "conjugate_${group}_$fixture" "$caught" true --ka KA-067
        done
    done
fi

e2e_step tiers "Run KA-067 in the Gauntlet, then its registered control in the character gate"
e2e_tier g0_laws KA-067
# The receipt of the planted run stays in this run's work folder, away from those of the clean rows.
# shellcheck disable=SC2016
e2e_expect_caught NC-1268 --gate GATE-MARROW-02 --nc NC-1268 -- \
    bash -c 'FROB_PLANTED=frob-conformance/ka-067 FROB_GAUNTLET_RECEIPTS_DIR="$1" cargo test -j 1 --manifest-path "$2" -p frob-conformance --features planted --test g1_known_answers -- GATE-MARROW-02' \
    _ "$E2E_WORK_DIR/planted_receipts" "$E2E_REPO_ROOT/Cargo.toml"
if [ "$dry" != 1 ]; then
    # A build failure also ends non-zero, so look for the wrong trace itself.
    seen=missing
    if grep -Eq '^  entry .*: fail .*KA-067 KA-249 C3 observed trace numerator' "$E2E_LAST_STDOUT"; then seen=trace; fi
    e2e_assert_eq control_reason "$seen" trace --nc NC-1268
fi

e2e_step verb "Count the free weights of the three layers through algebra.irreps"
count() {
    local name="$1" group="$2" space="$3" free="$4" types="$5"
    e2e_cmd --name "$name" -- "$FROB_BIN" --json algebra irreps "$group" --in "$space" --out "$space" --no-daemon
    if [ "$dry" = 1 ]; then return 0; fi
    e2e_assert_eq "${name}_exit" "$E2E_LAST_EXIT" 0
    e2e_assert_json "${name}_free" /result/free_parameters "$free"
    e2e_assert_json "${name}_rank" /result/reynolds_rank "$free"
    e2e_assert_eq "${name}_types" "$(jq -r '[.result.input.constituents[].type] | sort | join(",")' "$E2E_LAST_STDOUT")" "$types"
    e2e_assert_json "${name}_determinism" /evidence/determinism D0
    # The verb returns a synthetic leaf until a checked certificate exists, as in spec_c09.sh.
    if [ "$(e2e_get /evidence/class)" = Estimated ]; then
        pending=1
    else
        e2e_assert_json "${name}_class" /evidence/class Certified
    fi
}
pending=0
count cluster C3 permutation:3 3 complex,real
count quadruped C2xC2 'regular*64' 16384 real,real,real,real
count hexapod D6 permutation:6 4 real,real,real,real
if [ "$dry" = 1 ]; then exit 77; fi
if [ "$pending" = 1 ]; then e2e_skip "evidence class Certified waits for BD-102 certificates"; fi
