#!/usr/bin/env bash
# e2e: bead=BD-052 milestone=M1 labels=marrow,frob-algebra,order gates= seed=0 timeout_s=3500 needs=cpu plants=
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
e2e_init marrow_order BD-052 "$@"
if [[ ${E2E_DRY_RUN:-0} == 1 ]]; then
    printf '%s\n' 'cargo test -p frob-algebra --test order (debug and release, twice each)' \
        'cargo test -p frob-conformance --test compendium_algebra -- oracle_cross_check_d5_kleene --exact'
    exit 77
fi

cd "$E2E_REPO_ROOT" || exit 2
CARGO_TARGET_DIR="$(frob_target_dir "frob-order-$E2E_RUN_ID")"
export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 FROB_TEST_SEED="$E2E_SEED"
frob_disk_preflight "$CARGO_TARGET_DIR" 10
revision="$(git rev-parse HEAD)"

# Use closed forms to reconstruct the exact values independently. Keep
# libtest's timing, build progress and worker metadata out of the D0 bytes.
order_records() {
    python3 -I -B - "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" <<'PY'
from fractions import Fraction as Q
from pathlib import Path
import re
import sys

k = Q(2943, 5000)
def mass(i, gain=k):
    return 6 * i if gain == 1 else 6 * (1 - gain**i) / (1 - gain)

expected = {
    "spiral": f"gain={k} x1={mass(1)} x2={mass(2)} x3={mass(3)} x40={mass(40)} upper={6/(1-k)}",
    "long": "gain=981/1000 upper=6000/19 divergent=50031/50000 exit=17",
    "replay": "component=1 states=4",
    "catalogue": "visits=[0, 6, 10, 12, 13, 14, 15]",
    "least": "fixed=[15, 16] least=15 relabelled=108",
    "wrong_start": "start=5 fixed=7 least=2",
    "pack": f"x527={100*(1-Q(99,100)**527)} upper=100 strict5g=528",
    "increment": f"x528={100*(1-Q(99,100)**528)} rejected=lower-bound-only",
    "antichain": "points=[(1, 5), (2, 2), (5, 1)] digest=7decf0ca0220d9e110a300cd3e6be2966d32a5a26795e783225ad2bf4d27523f",
    "strict_coordinate": "dominated=(2, 6)",
    "capacity": "width=65536 overflow=Capacity { requested: 65537, limit: 65536 }",
    "grid": "membership_pairs=4608",
    "sets": "up=[2, 3] down=[0, 1]",
    "covers": "at22=true at23=false",
    "cycle": "NotAntisymmetric { a: 0, b: 1 }",
    "product": "bottom=[0, 1, 2]",
    "flip": "result=Err(NotAscending { k: 1, x_k: 1, x_k1: 0 })",
    "monotonicity": "Violation { a: 1, b: 2 }",
    "pareto": "points=[(0, 5), (3, 0)] iterations=7",
    "bad_contraction": "evaluations=9 result=lower-bound-only",
    "raising_structure": f"last={20/(1-k)}",
}
for name, gain in (("divergent", Q(2943,2500)), ("ka077", Q(12753,12500)), ("unit_gain", Q(1))):
    n = next(i for i in range(1, 41) if mass(i, gain) > 100)
    expected[name] = f"gain={gain} cap2={mass(2,gain)} exit={n} last={mass(n,gain)}"
for name, base in (("ka262", Q("20.7572625")), ("rounded_input", Q("20.8"))):
    expected[name] = f"structure={base} upper={base/(1-k)}"

observed = {}
summaries = []
for path in sys.argv[1:]:
    for line in Path(path).read_text().splitlines():
        if "BD052 " in line:
            name, value = line.split("BD052 ", 1)[1].split(" ", 1)
            if name in observed or name not in expected or "\t" in value:
                raise SystemExit("unexpected order measurement: " + line)
            observed[name] = value
        if "test result:" in line:
            summaries.append(line)
if len(summaries) != 1 or not re.search(r"test result: ok\. 20 passed; 0 failed; 0 ignored;", summaries[0]):
    raise SystemExit(f"incomplete order test run: {summaries}")
for name in sorted(expected):
    print(name, observed.get(name, "MISSING"), expected[name], sep="\t")
PY
}

order_run() {
    local run=$1 name actual expected rows
    shift
    e2e_step "$run" "Order fixtures at $revision ($run)"
    e2e_cmd --name "$run" -- cargo test --locked -j 1 -p frob-algebra --test order "$@" \
        -- --format=pretty --test-threads=1 --nocapture
    e2e_assert_eq "${run}_exit" "$E2E_LAST_EXIT" 0
    if [[ $E2E_LAST_EXIT != 0 ]]; then
        # Keep the first differing iterate in the transcript as well as the raw output.
        local failure
        failure="$(awk '/first differing iterate|panicked at|edge [0-9]+/ {print; if (++n == 3) exit}' \
            "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR")"
        e2e_assert_eq "${run}_first_difference" "${failure:-test driver failed}" "no difference"
        exit 1
    fi
    rows="$(order_records)"
    while IFS=$'\t' read -r name actual expected; do
        e2e_assert_eq "${run}_$name" "$actual" "$expected"
        [[ $actual == "$expected" ]] || exit 1
    done <<<"$rows"
    printf '%s\n' "$rows" | cut -f1,2 > "$E2E_WORK_DIR/$run.tsv"
    if [[ $run != debug ]]; then
        # The table is longer than one log line may be, so cmp decides and names the first difference.
        e2e_cmd --name "${run}_D0" -- cmp "$E2E_WORK_DIR/$run.tsv" "$E2E_WORK_DIR/debug.tsv"
        [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    fi
}

order_run debug
order_run debug_repeat
order_run release --release
order_run release_repeat --release

e2e_step oracle "Compare with 1,000 finite products in the independent D.5 oracle"
e2e_cmd --name oracle -- cargo test --locked -j 1 -p frob-conformance --test compendium_algebra \
    -- oracle_cross_check_d5_kleene --exact --test-threads=1
e2e_assert_eq oracle_exit "$E2E_LAST_EXIT" 0
e2e_assert_eq oracle_ran "$(awk '/oracle_cross_check_d5_kleene \.\.\. ok$/ {n++} END {print n+0}' \
    "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR")" 1
