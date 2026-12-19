#!/usr/bin/env bash
# e2e: bead=N13-10 milestone=M1 labels=marrow,exact,host gates=GATE-MARROW-01 seed=0 timeout_s=3500 needs=cpu
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"

# A partial campaign or a nominal test exit without the measured rows
# cannot establish the host law. Preserve all failure diagnostics in the
# command artifacts, including stored input words and both residuals.
predicate_read() {
    python3 -I -B -c '
import pathlib, re, sys
seed, out, err = sys.argv[1:]
lines = [line for path in [out, err] for line in pathlib.Path(path).read_text().splitlines()]
def rows(tag):
    for line in lines:
        if tag + " " in line:
            yield line.split(tag + " ", 1)[1]
def require(valid, message):
    if not valid:
        raise ValueError(message)

# With --nocapture, a diagnostic can appear between the test name and ok.
stream = "\n".join(re.sub(r"marrow_(?:budget|predicate|exact) .*", "", s) for s in lines)
tests = re.findall(r"(?m)^test (?:shapes::)?(\w+) \.\.\.\s+ok\s*$", stream)
required = """
limb_carries_signs_and_exact_division rational_parse_design_decimals
rational_reduced_positive_denominator from_f32_exact_roundtrip
finite_f64_extremes_and_nonfinite_refusals exact_linalg_rank_solve_ldlt
host_size_cap_refused_215 source_budget_precedes_cancellation
int_16777216_vs_16777217 f32_03_04_05_exact_sign strict_nonstrict_and_equality_do_not_share_ties
budget_over_256_refused_215 out_of_range_input_falls_through
amplified_subnormal_difference_does_not_certify_the_wrong_sign
nonfinite_and_malformed_programs_are_rejected joint_limits_and_cayley_use_their_stored_thresholds
c_over_ten_changes_the_wrong_sign guarded_agrees_with_exact_adversarial
bit_budget_rule_is_upper_bound full_guarded_predicate_campaign
""".split()
for name in required:
    require(tests.count(name)==1, f"missing or repeated test {name}")
    print("assert", name, tests.count(name), sep="\t")

def fields(body):
    parts = body.split()
    values = dict(kv.split("=",1) for kv in parts)
    require(len(values)==len(parts), f"duplicate field {body}")
    return values
def natural(x):
    require(re.fullmatch("0|[1-9][0-9]*",x), f"bad count {x}")
    return int(x)

exact={}
for line in rows("marrow_exact"):
    r=fields(line)
    k=r.pop("kind")
    if k=="rational":
        require(r.pop("unreduced_rejected")=="true", line)
    require(k not in exact and set(r)=={"cases","peak_bits"}, line)
    exact[k]=(natural(r["cases"]),natural(r["peak_bits"]))
require(set(exact)=={"f32","rational"}, exact)
for k,(count,peak) in sorted(exact.items()):
    require(count==1_000_000 and 0<peak<=4096, (k,count,peak))
    print("exact", k,count,peak,sep="\t")

widths={"cone":91,"product":90,"limit":131,"cayley":179,"difference":46}
shapes={}
for line in rows("marrow_predicate"):
    r=fields(line)
    name=r.pop("shape")
    require(name in widths and name not in shapes and r.pop("seed")==seed, line)
    keys="inputs errors fallback width_inputs peak budget".split()
    require(set(keys)==set(r), line)
    n,e,f,w,p,b=(natural(r[k]) for k in keys)
    require(n==10_000_000 and e==0 and 0<f<=n and w==1_000_000 and 0<p<=b==widths[name], line)
    shapes[name]=(n,e,f,w,p,b)
require(set(shapes)==set(widths),shapes)
for name,(n,e,f,w,p,b) in sorted(shapes.items()):
    print("shape",name,n,e,f,w,p,b,format(f/n,".7f"),sep="\t")

refusals={"host":("257 * 257","257..257",17,16),
          "guard":("x*x+y*y","[-100,25],[-100,25]",300,256)}
budgets=list(rows("marrow_budget"))
require(len(budgets)==2,budgets)
for k,(expr,ranges,bits,cap) in sorted(refusals.items()):
    detail=f"expression={expr} ranges={ranges} budget_bits={bits} cap_bits={cap}"
    expected=f"kind={k} code=FROB-REF-215 exit=3 {detail}"
    require(budgets.count(expected)==1, budgets)
    print("refusal",k,bits,cap,detail,sep="\t")
' "$E2E_SEED" "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" >"$1"
}

predicate_emit() {
    local kind name inputs errors fallback width peak budget fraction
    while IFS=$'\t' read -r kind name inputs errors fallback width peak budget fraction; do
        case "$kind" in
            assert) e2e_assert_eq "$name" "$inputs" 1 ;;
            exact)
                e2e_metric "$name.cases" "$inputs" count '==' 1000000
                e2e_metric "$name.peak" "$errors" bits '<=' 4096 ;;
            shape)
                printf '%s inputs=%s errors=%s fallback=%s/%s fraction=%s peak=%s/%s width_inputs=%s\n' \
                    "$name" "$inputs" "$errors" "$fallback" "$inputs" "$fraction" "$peak" "$budget" "$width"
                e2e_metric "$name.inputs" "$inputs" count '==' 10000000
                e2e_metric "$name.errors" "$errors" count '==' 0 --n "$inputs"
                e2e_metric "$name.fallback" "$fallback" count --n "$inputs"
                e2e_metric "$name.fallback_fraction" "$fraction" ratio --n "$inputs"
                e2e_metric "$name.width_inputs" "$width" count '==' 1000000
                e2e_metric "$name.peak" "$peak" bits '<=' "$budget"
                e2e_metric "$name.budget" "$budget" bits '<=' 256 ;;
            refusal)
                "$FROB_E2E_TOOL" emit --log "$E2E_LOG_FILE" --transcript "$E2E_TRANSCRIPT_FILE" \
                    --event refusal --run-id "$E2E_RUN_ID" --script "$E2E_SCRIPT" --bead "$E2E_BEAD" \
                    --step "$E2E_CURRENT_STEP" --seed "$E2E_SEED" --code FROB-REF-215 --expected true \
                    --pointer /expression --message "$fallback" --observed "$inputs" --required "$errors" \
                    --unit bits --exit 3 >/dev/null ;;
            *) return 1 ;;
        esac
    done <"$1"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi
site=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --dry-run) export E2E_DRY_RUN=1; shift ;;
        --site) [ -z "$site" ] && [ "${2:-}" = host ] || exit 2; site=host; shift 2 ;;
        *) printf 'Unknown predicate option %s\n' "$1" >&2; exit 2 ;;
    esac
done
[ "$site" = host ] || { printf 'Expected --site host\n' >&2; exit 2; }
e2e_init marrow_predicates N13-10 "site=$site"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
cd "$E2E_REPO_ROOT"
e2e_gate GATE-MARROW-01
export RCH_REQUIRE_REMOTE=1 RCH_DISABLE_TARGET_REUSE=1 CARGO_BUILD_JOBS=2
for mode in debug release; do
    CARGO_TARGET_DIR="$(frob_target_dir "frob-predicates-$mode-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR
    frob_disk_preflight "$CARGO_TARGET_DIR" 8
    e2e_step "$mode" "D0 host signs and bit budgets at $(git rev-parse HEAD)"
    profile=(--config profile.test.package.frob-core.opt-level=2 --config profile.test.package.frob-lie.opt-level=2)
    if [ "$mode" = release ]; then profile=(--release); fi
    e2e_cmd --name "$mode" -- cargo test -j 2 "${profile[@]}" \
        -p frob-core -p frob-lie --features frob-core/test-support,frob-lie/testkit \
        --config "env.FROB_TEST_SEED='$E2E_SEED'" --config "env.MARROW_LAW_THREADS='5'" \
        --test exact --test predicates -- --include-ignored --nocapture --test-threads=1
    e2e_assert_eq "$mode.exit" "$E2E_LAST_EXIT" 0
    details="$E2E_WORK_DIR/$mode.tsv"
    if ! predicate_read "$details"; then
        e2e_assert_eq "$mode.campaign" incomplete complete
        exit 1
    fi
    if [ "$mode" = debug ]; then
        predicate_emit "$details"
    else
        e2e_assert_digest_eq exact_replay "$(b3sum --no-names "$E2E_WORK_DIR/debug.tsv")" \
            "$(b3sum --no-names "$details")"
    fi
done
