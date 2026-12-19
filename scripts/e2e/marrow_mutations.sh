#!/usr/bin/env bash
# e2e: bead=N13-18 milestone=M1 labels=marrow,conformance gates=GATE-MARROW-04 seed=0 timeout_s=3500 needs=cpu
# The M1 measurement is provisional. BD-325 records the M4 gate.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"

# The checked bytes come from the worker. Never read a stale matrix from a
# previous run on the client. Validate values independently of catch counts.
mutation_read() {
    python3 -I -B -c '
import ast, json, math, pathlib, re, subprocess, sys
out, err, seed, dest = sys.argv[1:]
def records(tag):
    found=[]
    for path in (out,err):
        for line in pathlib.Path(path).read_text().splitlines():
            i=line.find(tag+" ")
            if i>=0:
                found.append(line[i+len(tag)+1:].strip())
    return found
def unique(pairs):
    assert len(pairs)==len(dict(pairs)), "duplicate key"
    return dict(pairs)
def literal(value):
    assert type(value) is str
    if value in ("true","false"): return value=="true"
    data=ast.literal_eval(value)
    def check(x):
        if isinstance(x,(tuple,list)):
            for v in x: check(v)
        elif isinstance(x,str): assert re.fullmatch(r"[-+*^z0-9 ]+",x),x
        else: assert type(x) in (float,int) and math.isfinite(x),x
    check(data)
    return data

header,=records("marrow_matrix_header")
columns=records("marrow_matrix_column")
digest,=records("marrow_matrix_blake3")
assert re.fullmatch("[0-9a-f]{64}",digest)
raw="{\"header\":"+header+",\"columns\":["+",".join(columns)+"]}"
local=subprocess.check_output(["b3sum","--no-names"],input=raw.encode()).decode().strip()
assert local==digest, "matrix digest mismatch"
data=json.loads(raw,object_pairs_hook=unique)
assert data["header"]==dict(schema="frob.marrow-mutations/1",seed=int(seed),
    cases=1000000,mutated_cases=10000,partial=False)
assert type(data["header"]["seed"]) is int and data["header"]["partial"] is False
ids=["neutral"]+["M"+str(i) for i in range(1,9)]+["harmless"]
assert [c["id"] for c in data["columns"]]==ids
# Retain a valid content-addressed worker record even if some gate tests fail.
pathlib.Path(dest).write_text(raw)
print("digest",digest,sep="\t")
blinds={"energy_blind","closure_blind"}|{"C%d-%s"%(n,k) for n in (3,5,7)
        for k in ("idempotence","partition")}
random={"random_"+x for x in ("coad","coadjoint","transport","mirror","twist","bracket")}
required=[
    {"free_body_rate","coad_pair","spatial_rate","world_velocity"},
    {"coadjoint_host","coadjoint_power","coadjoint_hand","inverse_transpose"},
    {"two_link","two_link_power","frame_power","frame_inverse"},
    {"mirrored_revolute","mirror_power","sagittal_yaw","quadruped_signs"},
    {"twist_host","two_link","watts31","twist_bracket"},
    {"bracket_host","bch_mixed","adjoint_series","curvature_so3"},
    {"curvature_so3","curvature_se2","curvature_series"},
    {"C%d-%s"%(n,k) for n in (3,5,7) for k in ("trace","mode","labelled")}]
all_names=blinds|random|set().union(*required)
canonical={}
for i,col in enumerate(data["columns"]):
    label=col["id"]
    catches=set()
    sources=set()
    actual=col["cells"]
    assert len(actual)==len(all_names) and {c["fixture"] for c in actual}==all_names, label
    for cell in actual:
        name=cell["fixture"]
        source=cell["source"]
        expected=cell["expected"]
        measured=cell["observed"]
        limit=cell["tolerance"]
        n=cell["cases"]
        first=cell["first_failure"]
        assert re.fullmatch("[A-Za-z0-9_-]+",source)
        assert type(limit) in (int,float) and math.isfinite(limit) and limit>=0
        assert cell["blind"] is (name in blinds)
        assert type(n) is int and n==((1000000 if i==0 else 10000) if name in random else 1)
        key=(source,expected,limit)
        if i==0: canonical[name]=key
        assert canonical[name]==key,(label,name,"changed reference")
        a,b=literal(expected),literal(measured)
        if name=="quadruped_signs":
            assert len(a)==len(b)==48 and all(abs(x)==1 for x in a)
            assert b==[(-x if i==4 and 12<=j<36 else x) for j,x in enumerate(a)]
        good=(a==b) if limit==0 else abs(a-b)<=limit
        assert good is cell["passed"],(label,name,expected,measured,limit)
        if name in random:
            assert a==0 and type(b) is int and 0<=b<=n
        if name in random and not good:
            assert type(first["index"]) is int and 0<=first["index"]<n
            assert first["observed"]!=first["expected"]
            assert all(math.isfinite(x) for x in first.values())
        else: assert first is None
        if not good and name not in blinds:
            catches.add(name)
            sources.add(source)
        payload=json.dumps(cell,allow_nan=False,separators=(",",":"))
        print("cell",label,name,n,payload,sep="\t")
        if name in blinds: print("blind",label,name,int(good),sep="\t")
    assert sorted(catches)==col["catches"] and sorted(sources)==col["sources"]
    missed=sorted(required[i-1]-catches) if 1<=i<=8 else []
    qualified=(not catches if i==0 else
        len(catches)>=3 and len(sources)>=3 and not missed)
    qualified=qualified and all(c["passed"] for c in actual if c["blind"])
    assert qualified is col["accepted"], (label,"incorrect classification")
    if i==9: assert not catches and not sources
    details="catches=%d sources=%d threshold=3 missed=%s"%(len(catches),len(sources),
        ",".join(missed) or "none")
    print("result",label,str(qualified).lower(),details,sep="\t")
binding,=records("marrow_bindings")
assert re.fullmatch(r"columns=8 records=9 rows=18 values=21 committed=(true|false)",binding)
print("binding",binding,sep="\t")
' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$E2E_SEED" "$1" > "$2"
}

# Hash the finalized log, including its summary. The digest goes to stdout
# because appending it to the hashed log would change the bytes.
mutation_summary() {
    local original=$? verdict
    set +e
    (exit "$original")
    (_e2e_finish)
    verdict=$?
    b3sum "$E2E_LOG_FILE" || exit 2
    exit "$verdict"
}

mutation_emit() {
    local kind id name value details accepted
    while IFS=$'\t' read -r kind id name value details; do
        case "$kind" in
            digest) e2e_assert_digest_eq worker_digest "$id" "$(b3sum --no-names "$2")" ;;
            cell) e2e_metric "$id.$name" "$details" comparison --n "$value" ;;
            blind) e2e_assert_eq "$id.$name.blind" "$value" 1 ;;
            result)
                accepted=true
                if [ "$id" = harmless ]; then accepted=false; fi
                e2e_assert_eq "$id $value" "$name" "$accepted"
                if [ "$id" = "$3" ] || { [ "$id" = harmless ] && [ "$3" = M9 ]; }; then
                    e2e_assert_eq "active.$3 $value" "$name" true --gate GATE-MARROW-01
                fi
                printf '%-8s accepted=%s %s\n' "$id" "$name" "$value" ;;
            binding)
                e2e_metric mutation_registry "$id" bindings
                printf 'Registry %s\n' "$id" ;;
            *) return 1 ;;
        esac
    done < "$1"
}

mutation_release() {
    e2e_step release "Inspect the production Lie and projector symbol tables"
    e2e_cmd --name release --expect-exit 0,101 -- cargo test -j 2 --release \
        -p frob-contact --no-default-features --features frob-algebra/frontier-blocks \
        --test marrow_release -- --include-ignored --nocapture --test-threads=1
    local name witness count
    for name in frob_lie frob_algebra; do
        witness=from_angle
        if [ "$name" = frob_algebra ]; then witness=trace_numerator; fi
        count="$(awk -v key="marrow_release crate=$name witness=$witness" \
            'index($0,key) && /defined=[1-9][0-9]* forbidden=0$/ {n++} END {print n+0}' \
            "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR")"
        e2e_assert_eq "release.$name" "$count" 1
    done
    e2e_assert_eq release.exit "$E2E_LAST_EXIT" 0
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi

active=none
release=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --dry-run) export E2E_DRY_RUN=1; shift ;;
        --release-scan) [ "$release" = 0 ] || exit 2; release=1; shift ;;
        --mutation)
            [ "$active" = none ] || exit 2
            case "${2:-}" in M[1-9]) active="$2" ;; *) exit 2 ;; esac
            shift 2 ;;
        *) printf 'Unknown mutation option %s\n' "$1" >&2; exit 2 ;;
    esac
done
[ "$release" = 0 ] || [ "$active" = none ] || exit 2

e2e_init marrow_mutations N13-18 milestone=m1 "active=$active" "release=$release"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
trap mutation_summary EXIT
cd "$E2E_REPO_ROOT"
e2e_gate GATE-MARROW-04
CARGO_TARGET_DIR="$(frob_target_dir "frob-mutations-$E2E_RUN_ID")"
export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 RCH_DISABLE_TARGET_REUSE=1 CARGO_BUILD_JOBS=2
frob_disk_preflight "$CARGO_TARGET_DIR" 8
if [ "$release" = 1 ]; then mutation_release; exit 0; fi
frob_disk_preflight "$E2E_REPO_ROOT/target" 2
mkdir -p target/marrow-laws
matrix=target/marrow-laws/mutation-matrix.json
printf 'Provisional GATE-MARROW-04 matrix %s\n' "$matrix"
for run in first replay; do
    e2e_step "$run" "Run all eight defects and the harmless control"
    e2e_cmd --name "$run" --expect-exit 0,101 -- cargo test -j 2 -p frob-conformance \
        --config "env.FROB_TEST_SEED='$E2E_SEED'" --config "env.MARROW_LAW_CASES='1000000'" \
        --test marrow_mutations -- --nocapture --test-threads=1
    record="$E2E_WORK_DIR/$run.json"
    receipt="$E2E_WORK_DIR/$run.tsv"
    if [ "$run" = first ]; then record="$matrix"; fi
    if ! mutation_read "$record" "$receipt"; then
        e2e_assert_eq "$run.matrix.$record" invalid valid
        exit 1
    fi
    if [ "$run" = first ]; then
        mutation_emit "$receipt" "$record" "$active"
        e2e_assert_file mutation_matrix "$record"
        cat "$record"
        printf '\n'
    else
        e2e_assert_digest_eq exact_replay "$(b3sum --no-names "$record")" "$(b3sum --no-names "$matrix")"
    fi
    e2e_assert_eq "$run.exit" "$E2E_LAST_EXIT" 0
done
