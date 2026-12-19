#!/usr/bin/env bash
# e2e: bead=BD-048 milestone=M1 labels=marrow,representations gates=GATE-MARROW-02 seed=0 timeout_s=3500 needs=cpu
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
e2e_init marrow_algebra_groups BD-048 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
    printf '%s\n' 'cargo test -p frob-algebra --features testkit --lib --test characters --test projectors --test exact_irreps' \
        'cargo test -p frob-conformance --test compendium_algebra'
    exit 77
fi
cd "$E2E_REPO_ROOT"
e2e_gate GATE-MARROW-02
CARGO_TARGET_DIR="$(frob_target_dir "frob-characters-$E2E_RUN_ID")"
export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 FROB_TEST_SEED="$E2E_SEED"
frob_disk_preflight "$CARGO_TARGET_DIR" 8
e2e_step tables "Compare all signed and natural actions with pinned character tables"
e2e_cmd --name tables -- cargo test -j 1 --config profile.test.debug=0 \
    --config profile.test.package.frob-algebra.opt-level=1 -p frob-algebra --features testkit \
    --lib --test characters --test projectors --test exact_irreps -- --nocapture --test-threads=1
e2e_assert_eq algebra_exit "$E2E_LAST_EXIT" 0
# Accept each marker exactly once. The library test harness may print a
# test prefix on the same line as the first write to stdout.
log=( "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" )
stats="$(python3 -I -B - "${log[@]}" "$E2E_SEED" <<'PY'
import json, pathlib, sys
data = [s for path in sys.argv[1:3] for s in pathlib.Path(path).read_text().splitlines()]
def records(event):
    for line in data:
        if event+" " in line:
            fields = line.split(event+" ",1)[1].split()
            row = dict(x.split("=",1) for x in fields)
            if len(row)!=len(fields):
                raise ValueError("repeated field in "+line)
            yield row
families={p+str(n)+suffix for p in ("C","D") for n in range(1,13) for suffix in ("","xC2")}|{"S4"}
for row in records("character_oracle"):
    family=row["family"]
    families.remove(family)
    path=pathlib.Path("tests/fixtures/oracle/characters",family+".json")
    truth=json.loads(path.read_bytes())["payload"]
    cols=len(truth["classes"])
    order,prime,peak,cap,wall=map(int,(row[k] for k in ("order","prime","peak_bits","cap","wall_us")))
    if (row["path"]!=str(path) or order!=truth["order"] or int(row["classes"])!=cols or
        int(row["entries"])!=cols*cols or int(row["spaces"])!=2+(family=="S4") or
        not 0<peak<=cap or prime*prime<=4*order or (prime-1)%truth["exponent"] or wall<0):
        raise ValueError(f"{path} bad measurement {row}")
    print(family,order,cols,prime,peak,cap,wall)
laws=list(records("representation_law"))
if families or len(laws)!=49 or len({r["group"] for r in laws})!=49 or any(
    r["seed"]!=sys.argv[3] or r["cases"]!="100" for r in laws):
    raise ValueError(f"missing or duplicated presentation {families}")
if list(records("reynolds_exact"))!=[dict(groups="49",matrices="49000",seed=sys.argv[3])]:
    raise ValueError("incomplete rational Reynolds run")
PY
)"
while read -r name order classes prime bits cap wall; do
    e2e_assert_eq "${name}_table_and_projectors" "$(grep -Fhc "character_oracle family=$name " "${log[@]}" | awk '{s+=$1} END{print s}')" 1
    e2e_metric "${name}_order" "$order" count --observe
    e2e_metric "${name}_classes" "$classes" count --observe
    e2e_metric "${name}_splitting_prime" "$prime" integer --observe
    e2e_metric "${name}_peak_bits" "$bits" bits '<=' "$cap"
    e2e_metric "${name}_wall" "$wall" us --observe
done <<<"$stats"
for test in positive_degree_and_d5_row_values_are_both_checked corrupted_table_is_caught \
        projector_missing_conjugate_is_caught mixed_sign_composition_is_checked_at_the_permuted_index; do
    e2e_assert_eq "$test" "$(grep -Fhc "$test ... ok" "${log[@]}" | awk '{s+=$1} END{print s}')" 1
done
e2e_step appendix "Cross-check C2, C3 and D3 against the independent Appendix D.5 oracle"
e2e_cmd --name compendium -- cargo test -j 1 --config profile.test.debug=0 -p frob-conformance \
    --test compendium_algebra -- compendium_d5_cross_check --exact
e2e_assert_eq compendium_exit "$E2E_LAST_EXIT" 0
e2e_assert_eq appendix_test "$(grep -Fhc 'compendium_d5_cross_check ... ok' \
    "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" | awk '{s+=$1} END{print s}')" 1
