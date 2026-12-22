#!/usr/bin/env bash
# e2e: bead=frob-n13-13-mi14 milestone=M1 labels=marrow,exact,field gates= seed=0 timeout_s=3500 needs=cpu plants=
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
e2e_init marrow_algebra_field frob-n13-13-mi14 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
    printf '%s\n' 'cargo test -p frob-algebra --test cyclotomic' 'frob capabilities --json'
    exit 77
fi
cd "$E2E_REPO_ROOT"
CARGO_TARGET_DIR="$(frob_target_dir "frob-cyclotomic-$E2E_RUN_ID")"
export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 FROB_TEST_SEED="$E2E_SEED"
frob_disk_preflight "$CARGO_TARGET_DIR" 8
e2e_step field "Check seven rational cyclotomic fields at $(git rev-parse HEAD)"
e2e_cmd --name cyclotomic -- cargo test -j 1 --config profile.test.debug=0 \
    --config profile.test.package.frob-algebra.opt-level=1 \
    --config profile.test.package.frob-core.opt-level=1 \
    -p frob-algebra --test cyclotomic -- --nocapture --test-threads=1
e2e_assert_eq field_exit "$E2E_LAST_EXIT" 0
log=("$E2E_LAST_STDOUT" "$E2E_LAST_STDERR")
stats="$(python3 -I -B - "${log[@]}" "$E2E_SEED" <<'PY'
import pathlib, re, sys
orders = (4, 8, 12, 20, 28, 36, 44)
logs = [s for p in sys.argv[1:3] for s in pathlib.Path(p).read_text().splitlines()]
def records(tag, keys):
    for line in logs:
        if tag+" " not in line:
            continue
        pairs = line.split(tag+" ",1)[1].split()
        row = dict(w.split("=",1) for w in pairs)
        if len(row)!=len(pairs) or set(row)!=set(keys.split()):
            raise ValueError(f"invalid {tag} {line}")
        yield row
def indexed(tag, keys, parts=False):
    rows = {}
    for row in records(tag,"order seed cases "+keys):
        if row["seed"]!=sys.argv[3] or any(not re.fullmatch(r"[0-9]+",s) for s in row.values()):
            raise ValueError(f"invalid {tag} {row}")
        row = {k:int(v) for k,v in row.items()}
        m = row["order"]
        if m in rows and not parts:
            raise ValueError(f"duplicate {tag} {m}")
        if m in rows:  # one line per part of the order's cases
            old = rows[m]
            if row["cap"]!=old["cap"]:
                raise ValueError(f"caps differ for {tag} {m}")
            row.update({k:old[k]+row[k] for k in ("cases","inverted","failures","wall_us")})
            row.update({k:max(old[k],row[k]) for k in ("numerator","denominator")})
        rows[m] = row
    if sorted(rows)!=list(orders):
        raise ValueError(f"wrong orders for {tag}: {sorted(rows)}")
    return rows
laws = indexed("cyclotomic_laws","inverted failures numerator denominator cap wall_us",parts=True)
sign = indexed("cyclotomic_sign","bits close exact_zero")
for m in orders:
    r,s = laws[m],sign[m]
    if (r["cases"]!=100000 or not 90000<r["inverted"]<=r["cases"] or r["failures"]!=0 or
        not 0<r["numerator"]<=r["cap"] or not 0<r["denominator"]<=r["cap"] or r["cap"]!=4096 or
        r["wall_us"]<=0 or (s["cases"],s["bits"],s["close"],s["exact_zero"])!=(1000,200,2,1)):
        raise ValueError(f"invalid measurement {r} {s}")
    print(m,r["cases"],r["inverted"],r["failures"],r["numerator"],r["denominator"],r["cap"],r["wall_us"],s["cases"])
ref = list(records("cyclotomic_refusal","code expression ranges budget_bits cap_bits"))
if ref!=[dict(code="FROB-REF-215",expression="x*x",ranges="x=257",budget_bits="17",cap_bits="16")]:
    raise ValueError(f"bad exact refusal payload {ref}")
PY
)"
while read -r m cases inverses failures numerator denominator cap wall signs; do
    printf 'Order %d passed %d field cases and %d sign checks, peaks %d/%d bits against %d, %d us\n' \
        "$m" "$cases" "$signs" "$numerator" "$denominator" "$cap" "$wall"
    e2e_metric "M${m}_cases" "$cases" count '==' 100000
    e2e_metric "M${m}_inverses" "$inverses" count '>' 90000
    e2e_metric "M${m}_failures" "$failures" count '==' 0
    e2e_metric "M${m}_numerator" "$numerator" bits '<=' "$cap"
    e2e_metric "M${m}_denominator" "$denominator" bits '<=' "$cap"
    e2e_metric "M${m}_signs" "$signs" count '==' 1000
    e2e_metric "M${m}_wall" "$wall" us --observe
done <<<"$stats"
"$FROB_E2E_TOOL" emit --log "$E2E_LOG_FILE" --transcript "$E2E_TRANSCRIPT_FILE" --event refusal \
    --run-id "$E2E_RUN_ID" --script "$E2E_SCRIPT" --bead "$E2E_BEAD" --step "$E2E_CURRENT_STEP" \
    --seed "$E2E_SEED" --code FROB-REF-215 --expected true --pointer /expression \
    --message 'expression=x*x ranges=x=257 budget_bits=17 cap_bits=16' --observed 17 --required 16 \
    --unit bits --exit 0 >/dev/null
for test in wrong_modulus_mutant_fails trig_missing_i_refused identity_conjugation_mutant_fails \
    tolerance_equality_mutant_fails exact_isometry_orthogonality parity_rule_exact_hand_values \
    roots_of_unity_identities trig_constants_exact_n1_to_12 min_poly_table rotation_order_exact; do
    e2e_assert_eq "$test" "$(grep -Fhc "$test ... ok" "${log[@]}" | awk '{s+=$1} END{print s}')" 1
done

e2e_step capability "Require the public exact rotation route and bit budget"
e2e_cmd --name capabilities -- "${FROB_BIN:-frob}" capabilities --json
e2e_assert_eq capabilities_exit "$E2E_LAST_EXIT" 0
e2e_assert_eq exact_route "$(e2e_get /result/exact_arithmetic/cyclotomic/route)" rational-cyclotomic
e2e_assert_eq order_limit "$(e2e_get /result/exact_arithmetic/cyclotomic/max_rotation_order)" 12
e2e_assert_eq coefficient_bits "$(e2e_get /result/exact_arithmetic/cyclotomic/coefficient_bits)" 4096
