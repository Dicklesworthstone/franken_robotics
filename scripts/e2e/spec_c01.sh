#!/usr/bin/env bash
# e2e: bead=SPEC-C-01 milestone=M1 labels=marrow,lemma,frob-lie seed=0 timeout_s=3300 needs=cpu
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"

if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init spec_c01 SPEC-C-01 "$@"
cd "$E2E_REPO_ROOT" || exit 2
dry="${E2E_DRY_RUN:-0}"
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-spec-c01-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
fi
export FROB_TEST_SEED="$E2E_SEED"
law=(cargo test -j 2 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-lie --test laws_c01)

# libtest may prefix the measurement with a test name. Require exactly
# one matching line, so that a skipped or duplicated sample cannot pass.
reading() {
    awk -v name="C01_$1 " '
        index($0,name) { n++; value=substr($0,index($0,name)+length(name)) }
        END { if (n != 1) exit 1; print value }' "$E2E_LAST_STDOUT"
}

e2e_step laws "Classify screw bases and evaluate both closed loops"
e2e_cmd --name laws_c01 -- "${law[@]}" -- --test-threads=1 --format=pretty
if [[ $dry != 1 ]]; then
    e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0
    e2e_assert_eq composition "$(reading COMPOSE)" "exact=10000 f64=2000" --gate GATE-MARROW-01
    e2e_assert_eq sarrus "$(reading SARRUS)" "mobility=1 rank=5 count=0 lattice=1 samples=1" --ka KA-037 --gate GATE-ATEL-02
    e2e_assert_eq bennett "$(reading BENNETT)" "mobility=1 rank=3 count=-2 lattice=undecided samples=5" --ka KA-038 --gate GATE-ATEL-02
fi

mutant() {
    local id="$1" feature="$2" name count gate=GATE-MARROW-01
    case "$id" in NC-0463|NC-0467) gate=GATE-ATEL-02 ;; esac
    shift 2
    e2e_cmd --name "$id" --expect-exit 101 -- env "FROB_PLANTED=frob-lie/$feature" "${law[@]}" --features planted -- --test-threads=1 --format=pretty
    if [[ $dry == 1 ]]; then return 0; fi
    e2e_assert_eq "exit-$id" "$E2E_LAST_EXIT" 101 --nc "$id"
    e2e_assert_libtest_control "$id" "$gate" "$@"
    for name in "$@"; do
        count="$(awk -v name="$name" '$0=="test " name " ... FAILED" {n++} END {print n+0}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$id-$name" "$count" 1 --nc "$id"
    done
}

e2e_step controls "Require each isolated mutation to fail its named test"
mutant NC-0463 cx-019 s5_sarrus s6_bennett
mutant NC-0464 nc-0464 s2_closure_and_class
mutant NC-0465 nc-0465 s1_bracket_identities
mutant NC-0466 nc-0466 s7_lower_pairs
mutant NC-0467 nc-0467 s6_bennett
mutant NC-0468 nc-0468 s4_universal_is_product
mutant NC-0469 nc-0469 s3_subgroup_composition
mutant NC-0470 nc-0470 t11_certificate_roundtrip

e2e_step tiers "Run each host case in both Gauntlet builds"
for ka in KA-037 KA-038; do
    e2e_tier g1_known_answers "$ka"
    e2e_tier g1_known_answers "$ka" --mutations
done
e2e_tier g0_laws KA-039
e2e_tier g0_laws KA-039 --mutations

# VERBS-analyze and BD-101 require a stored design and a Tested, exact
# analysis envelope. Only the independent instance witnesses are Certified.
analyze() {
    local fixture="$1" count="$2" rank="$3" lattice key
    local design="a01-$fixture" file="fixtures/linkages/$fixture.fbot"
    cp "$file" "$E2E_WORK_DIR/$fixture.fbot"
    key="$(e2e_key "new-$fixture")"
    e2e_cmd --name "store-$fixture" -- "$FROB_BIN" design new "$design" --file "$E2E_WORK_DIR/$fixture.fbot" --key "$key" --json
    e2e_cmd --name "mobility-$fixture" --expect-exit 0,2 -- "$FROB_BIN" analyze mobility "$design" --json
    e2e_assert_json "$fixture-mobility" /result/output/mobility 1
    e2e_assert_json "$fixture-count" /result/output/count "$count"
    e2e_assert_json "$fixture-rank" /result/output/rank "$rank"
    e2e_assert_json "$fixture-first-order" /result/output/first_order true
    e2e_assert_json "$fixture-class" /evidence/class Tested
    e2e_assert_json "$fixture-determinism" /evidence/determinism exact
    lattice="$(e2e_get /result/output/lattice)"
    if [[ ${FROB_FRONTIER_LATTICE_MOBILITY:-0} == 0 ]]; then
        e2e_assert_eq "$fixture-lattice" "$lattice" not-run --gate GATE-ATEL-02
    elif [[ $fixture == sarrus ]]; then
        e2e_assert_eq "$fixture-lattice" "$lattice" 'decided(1)' --gate GATE-ATEL-02
    else
        # Preserve an empty or missing reason as a failure.
        local verdict=invalid
        if [[ $lattice =~ ^undecided\(.+\)$ ]]; then verdict="${lattice%%(*}"; fi
        e2e_assert_eq "$fixture-lattice" "$verdict" undecided --gate GATE-ATEL-02
    fi
}

e2e_step mobility "Check the A-01 output and evidence on both designs"
if [[ $dry == 1 ]]; then
    exit 77
elif ! grep -Fxq 'name = "analyze.mobility"' registries/verbs.toml; then
    e2e_skip "pending BD-101 and N28a-05 analyze.mobility"
else
    analyze sarrus 0 5
    analyze bennett -2 3
fi
