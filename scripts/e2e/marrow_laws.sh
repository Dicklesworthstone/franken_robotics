#!/usr/bin/env bash
# e2e: bead=N13-08 milestone=M0 labels=marrow,frob-lie gates=GATE-MARROW-01 seed=0 timeout_s=3500 needs=cpu
# The frames driver sources the law reader and proof checks below.
set -euo pipefail

# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"

marrow_setup() {
    cd "$E2E_REPO_ROOT"
    e2e_gate GATE-MARROW-01
    CARGO_TARGET_DIR="$(frob_target_dir "frob-marrow-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_TEST_SEED="$E2E_SEED" MARROW_LAW_CASES=1000000
    frob_disk_preflight "$CARGO_TARGET_DIR" 8
    frob_disk_preflight "$E2E_REPO_ROOT/target" 2
    mkdir -p target/marrow-laws
}

# Read the actual Rust output, including the libtest prefix that --nocapture
# may place on the same line as the first measurement. Refuse missing laws,
# changed tolerances and short runs. Preserve non-repeating run metadata
# outside the part compared between processes.
marrow_measurements() {
    local prefix="$1" kind="$2" names="$3" receipt="$4"
    python3 -I -B - "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$prefix" "$kind" "$names" "$E2E_SEED" > "$receipt" <<'PY'
import json,math,pathlib,sys
stdout,stderr,prefix,kind,names,seed=sys.argv[1:]
records={}
for path in (stdout,stderr):
    for line in pathlib.Path(path).read_text().splitlines():
        start=line.find(prefix+" ")
        if start<0: continue
        fields=line[start+len(prefix)+1:].split()
        row=dict(field.split("=",1) for field in fields)
        law=row["id"]
        short=law=="joint"
        cases=10000 if short else 1000000
        boundary=0 if short else (21 if prefix=="frame_law" else 6)
        worst=float(row["worst_ulp"])
        if (law in records or len(row)!=len(fields) or int(row["cases"])!=cases
                or int(row.get("boundary","0"))!=boundary or int(row["tol"])!=64
                or int(row["seed"])!=int(seed) or not math.isfinite(worst) or not 0<=worst<=64):
            raise ValueError("invalid marrow law "+line)
        index=int(row["worst_case"]) if "worst_case" in row else None
        if index is not None and not 0<=index<cases:
            raise ValueError("invalid worst case "+line)
        records[law]=dict(law=law,group=kind,scalar="f64",cases=cases,boundary=boundary,
            worst_ulp=worst,worst_case=index,
            tol_ulp=64,passed=True,first_failure=None,mutation=None,seed=int(seed))
if set(records)!=set(names.split(",")):
    raise ValueError("expected "+names+", observed "+",".join(records))
for key in sorted(records):
    print(json.dumps(records[key],sort_keys=True,separators=(",",":")))
PY
}

marrow_record() {
    local receipt="$1" rev toolchain name worst cases
    rev="$(git rev-parse HEAD)"
    toolchain="$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)"
    # Preserve all 64 seed bits. A jq build using IEEE doubles can round
    # the high bits on a decode and re-encode even when appending metadata.
    python3 -I -B - "$receipt" "$rev" "$toolchain" >>"target/marrow-laws/$E2E_RUN_ID.ndjson" <<'PY'
import json,sys
path,rev,channel=sys.argv[1:]
if not channel or "\n" in channel:
    raise ValueError("expected one Rust toolchain channel")
with open(path,encoding="utf-8") as stream:
    for line in stream:
        row=json.loads(line)
        row.update(commit=rev,toolchain=channel,gate="GATE-MARROW-01")
        print(json.dumps(row,sort_keys=True,separators=(",",":")))
PY
    while read -r name worst cases; do
        e2e_metric "${name}_worst" "$worst" ulp "<=" 64 --n "$cases" --gate GATE-MARROW-01
    done < <(jq -r '[.law,.worst_ulp,.cases]|@tsv' "$receipt")
}

# Both the accepted equation and its negative controls go through the
# operator entry point. A parse error or missing proof is never a rejection.
marrow_proof() {
    local specimen="$1" verdict="$2" exit_code=0
    local cert="crates/frob-cert/tests/specimens/poly-identity/$specimen.frobcert"
    e2e_assert_file "$specimen" "$cert"
    if [ "$verdict" = reject ]; then exit_code=3; fi
    e2e_cmd --name "$specimen" --expect-exit "$exit_code" -- \
        "${FROB_BIN:-frob}" --json prove verify "$cert"
    e2e_assert_eq "${specimen}_exit" "$E2E_LAST_EXIT" "$exit_code"
    e2e_assert_json "${specimen}_verdict" /result/rows/0/verdict "$verdict"
    e2e_assert_json "${specimen}_kind" /result/rows/0/kind poly-identity
    if [ "$verdict" = reject ]; then
        e2e_assert_eq "${specimen}_rule" "$(jq -r '.result.rows[0].first_failing_rule | (type=="string" and length>0)' "$E2E_LAST_STDOUT")" true
    fi
}

# Extract complete Rust records before interpreting a nonzero test status,
# so the actual failing inputs survive. Compare only deterministic fields.
marrow_group_receipts() {
    local groups="$1" mode="$2" receipt="$3" stable="$4"
    # Pass the parser as a literal argument. This avoids a blocked
    # here-document pipe on a busy macOS host before Python can start.
    python3 -I -B -c '
import json,math,pathlib,re,sys
stdout,stderr,groups,mode,seed,count,commit,toolchain,receipt,stable=sys.argv[1:]
expected=set(groups.split(","))
boundaries={"so2":11,"so3":28,"se3":30}
records={}
digest=None
def unique(pairs):
    row=dict(pairs)
    if len(row)!=len(pairs): raise ValueError("duplicate key in Marrow measurement")
    return row
def diagnostic(example,group):
    if (not isinstance(example,dict) or type(example.get("index")) is not int
            or not 0<=example["index"]<int(count)):
        raise ValueError("invalid case index for "+group)
    words=example.get("inputs")
    if (not isinstance(words,list) or len(words)!=3 or any(
        not isinstance(values,list) or len(values)!=(21 if group=="so2" else 19)
        or any(not re.fullmatch("[0-9a-f]{16}",v) for v in values) for values in words)):
        raise ValueError("invalid replay inputs for "+group)
    if example.get("kind","discrepancy")=="discrepancy" and any(
            not re.fullmatch("[0-9a-f]{16}",example.get(side,"")) for side in ("left","right")):
        raise ValueError("missing compared bits for "+group)
def render(row):
    return json.dumps(row,sort_keys=True,separators=(",",":"),allow_nan=False)
for path in (stdout,stderr):
    for line in pathlib.Path(path).read_text().splitlines():
        if "marrow_inputs " in line:
            value=line.split("marrow_inputs ",1)[1].strip()
            if digest is not None or not re.fullmatch("[0-9a-f]{64}",value):
                raise ValueError("invalid generator digest "+line)
            digest=value
        if "marrow_law " not in line: continue
        row=json.loads(line.split("marrow_law ",1)[1],object_pairs_hook=unique)
        group=row["group"].lower()
        if (group not in expected or group in records or row["law"]!="GroupAxioms"
                or row["known_answer"]!=239 or row["scalar"]!="f64" or row["mutation"] is not None
                or row["tol_ulp"]!=64 or type(row["seed"]) is not int or row["seed"]!=int(seed)
                or row["cases"]!=int(count) or row["boundary"]!=min(boundaries[group],int(count))
                or row["refused_expected"]!=0 or row["partial"] is not (int(count)<1000000)
                or type(row["wall_ns"]) is not int or row["wall_ns"]<0):
            raise ValueError("wrong law or budget "+line)
        worst=row["worst_ulp"]
        if row["worst_case"] is not None:
            diagnostic(row["worst_case"],group)
            if row["worst_case"]["ulp"]!=worst: raise ValueError("wrong worst residual "+line)
        good=(type(worst) in (float,int) and math.isfinite(worst)
            and 0<=worst<=64 and row["worst_case"] is not None)
        if row["first_failure"] is not None:
            diagnostic(row["first_failure"],group)
        elif not good: raise ValueError("missing failure for "+line)
        if row["passed"] is not (good and row["first_failure"] is None):
            raise ValueError("inconsistent law verdict "+line)
        row.update(commit=commit,toolchain=toolchain,profile=mode)
        records[group]=row
if set(records)!=expected or digest is None:
    raise ValueError("missing law or generator digest, observed "+",".join(records))
with open(receipt,"x",encoding="utf-8") as rows,open(stable,"x",encoding="utf-8") as results:
    print(digest,file=results)
    for group in sorted(records):
        row=records[group]
        row["generator_blake3"]=digest
        print(render(row),file=rows)
        print(render({k:v for k,v in row.items() if k not in ("wall_ns","profile")}),file=results)
' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$groups" "$mode" \
        "$E2E_SEED" "$MARROW_LAW_CASES" "$MARROW_COMMIT" "$MARROW_TOOLCHAIN" \
        "$receipt" "$stable"
}

marrow_group_stage() {
    local groups="$1" group mode receipt stable name worst count status wall passed failed
    local ledger="target/marrow-laws/$E2E_RUN_ID.ndjson"
    local filters=() args=() selected=()
    IFS=, read -r -a selected <<< "$groups"
    if [ "$groups" != so2,so3,se3 ]; then
        filters=(--exact generator_reproducible)
        for group in "${selected[@]}"; do filters+=("law_$group"); done
    fi
    MARROW_COMMIT="$(git rev-parse HEAD)"
    MARROW_TOOLCHAIN="$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)"
    test -n "$MARROW_TOOLCHAIN"
    for mode in debug repeat release; do
        e2e_step "law-$mode" "Compare $groups on $MARROW_LAW_CASES cases per group"
        args=(cargo test -j 2 -p frob-lie --features testkit --test laws)
        if [ "$mode" = release ]; then args+=(--release); fi
        e2e_cmd --name "$mode" --expect-exit 0,101 -- "${args[@]}" -- --nocapture \
            --test-threads=1 ${filters[@]+"${filters[@]}"}
        receipt="$E2E_WORK_DIR/$mode.jsonl"
        stable="$E2E_WORK_DIR/$mode.stable"
        marrow_group_receipts "$groups" "$mode" "$receipt" "$stable"
        cat "$receipt" >> "$ledger"
        passed=0
        failed=0
        while read -r name worst count status wall; do
            if [ "$worst" != null ]; then
                e2e_metric "$mode.$name.worst_ulp" "$worst" ulp "<=" 64 --n "$count"
            fi
            e2e_metric "$mode.$name.wall_ns" "$wall" ns
            if [ "$status" = true ]; then
                passed=$((passed+1))
            else
                failed=$((failed+1))
                e2e_assert_eq "$mode.$name.first_failure" \
                    "$ledger $(jq -c --arg name "$name" 'select(.group==$name)|.first_failure' "$receipt")" \
                    no-failure
            fi
        done < <(jq -r '[.group,(.worst_ulp|tostring),.cases,.passed,.wall_ns]|@tsv' "$receipt")
        e2e_metric "$mode.laws_passed" "$passed" laws "==" "${#selected[@]}"
        e2e_metric "$mode.laws_failed" "$failed" laws "==" 0
        e2e_assert_eq "$mode.exit" "$E2E_LAST_EXIT" 0
        if [ "$failed" != 0 ] || [ "$E2E_LAST_EXIT" != 0 ]; then return 1; fi
        if [ "$mode" != debug ]; then
            e2e_assert_digest_eq "$mode.reproduce" \
                "$(b3sum --no-names "$E2E_WORK_DIR/debug.stable")" "$(b3sum --no-names "$stable")"
        fi
    done
    e2e_assert_file law_ledger "$ledger"
}

# The full turn-counter campaign has its own budget. Reconstruct each
# per-stream receipt before comparing serial and parallel executions.
marrow_so2_receipt() {
    local mode="$1" requested="$2" stable="$3" ledger="$4"
    python3 -I -B -c '
import json,math,pathlib,re,sys
stdout,stderr,mode,seed,count,commit,toolchain,stable,ledger=sys.argv[1:]
count=int(count)
laws={}
tracks={}
summary=None
for path in (stdout,stderr):
    for raw in pathlib.Path(path).read_text().splitlines():
        if "PO03stream " in raw:
            tile,n,k,c,d=raw.split("PO03stream ",1)[1].split()
            i=int(tile)
            if (i not in range(8) or i in tracks or not re.fullmatch("[0-9a-f]{64}",d)
                    or int(n)!=count//8+(i<count%8) or not 0<=int(k)<=int(c)<=int(n)):
                raise ValueError("bad PO03 stream "+raw)
            tracks[i]=(int(n),int(k),int(c),d)
        elif "PO03summary " in raw:
            if summary is not None: raise ValueError("duplicate PO03 result")
            summary=raw.split("PO03summary ",1)[1].split()
        elif "so2_law " in raw or "marrow_law " in raw:
            association="marrow_law " in raw
            r=json.loads(raw.split("marrow_law " if association else "so2_law ",1)[1])
            clause="composition" if association else r["law"]
            cases=min(count,1000000)
            if (clause in laws or r["seed"]!=int(seed) or r["cases"]!=cases
                    or r["boundary"]!=min(cases,11) or r["tol_ulp"]!=64 or r["scalar"]!="f64"
                    or r["group"]!="So2" or r["mutation"] is not None or r["passed"] is not True
                    or r["first_failure"] is not None or r["partial"] is not (cases<1000000)
                    or not 0<=r["worst_ulp"]<=64 or r["refused_expected"]!=(3 if clause=="RoundTrip" else 0)
                    or r["known_answer"]!={"GroupAxioms":239,"Retraction":240,"RoundTrip":241}[r["law"]]
                    or (association and r["law"]!="GroupAxioms")):
                raise ValueError("invalid planar result "+raw)
            r.update(commit=commit,toolchain=toolchain,clause=clause,profile=mode)
            laws[clause]=r
if set(tracks)!=set(range(8)) or summary is None: raise ValueError("missing PO03 data")
s,n,t,c,wrong,norm,drift,digest,partial,wall=summary
if (int(s)!=int(seed) or int(n)!=count or int(t)!=max(x[1] for x in tracks.values())
        or int(c)!=sum(x[2] for x in tracks.values()) or int(wrong)!=0
        or not 0<=float(norm)<=4 or not 0<=float(drift)<1e-6
        or (count==1000000000 and (int(t)<=1000 or int(c)<=1000))
        or not re.fullmatch("[0-9a-f]{64}",digest) or partial!="partial="+str(count<1000000000).lower()
        or not re.fullmatch("wall_ns=[0-9]+",wall)):
    raise ValueError("bad PO03 summary "+str(summary))
if set(laws)!={"composition","GroupAxioms","Retraction","RoundTrip"}:
    raise ValueError("incomplete planar law cells")
with open(ledger,"a",encoding="utf8") as output,open(stable,"x",encoding="utf8") as out:
    print(" ".join(summary[:-1]),file=out)
    print(json.dumps(tracks,sort_keys=True),file=out)
    for key in sorted(laws):
        row=laws[key]
        print(json.dumps(row,sort_keys=True,allow_nan=False),file=output)
        print(json.dumps({k:v for k,v in row.items() if k not in ("wall_ns","profile")},sort_keys=True,allow_nan=False),file=out)
print(n,t,c,wrong,norm,drift,wall.split("=")[1])
' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$mode" "$E2E_SEED" "$requested" \
        "$MARROW_COMMIT" "$MARROW_TOOLCHAIN" "$stable" "$ledger"
}

marrow_planar() {
    local requested="$1" mode stable proof record n turns crossings wrong norm drift wall first control
    local ledger="target/marrow-laws/$E2E_RUN_ID.ndjson"
    local args=()
    MARROW_COMMIT="$(git rev-parse HEAD)"
    MARROW_TOOLCHAIN="$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)"
    test -n "$MARROW_TOOLCHAIN"
    export MARROW_LAW_CASES="$requested"
    for mode in release serial repeat debug; do
        e2e_step "so2-$mode" "PO-MARROW-03 $mode on $requested steps across eight keyed streams"
        args=(cargo test -j 2 -p frob-lie --features testkit --test po_marrow_03 --test so2_axioms --test laws)
        if [ "$mode" != debug ]; then args+=(--release); fi
        proof=po_marrow_03_turn_counter_1e9
        if [ "$mode" = serial ]; then proof=po_marrow_03_serial_replay; fi
        e2e_cmd --name "$mode" --expect-exit 0,101 -- "${args[@]}" -- --nocapture --test-threads=1 \
            --include-ignored --exact "$proof" planar::so2_laws law_so2 keyed_turn_tracks_reproduce \
            cut_crossing_both_directions exactly_on_cut_belongs_to_upper_side limit_lexicographic_order \
            zero_crossing_does_not_count spring_energy_distinguishes_turns from_angle_roundtrip \
            planar_cayley_angle so2_both_retractions
        if [ "$E2E_LAST_EXIT" != 0 ]; then
            first="$(awk '/PO03 failure|PO03 refused|[.]rs:.*panicked|first_failure.*"index"/{ print; exit }' \
                "$E2E_LAST_STDERR" "$E2E_LAST_STDOUT")"
            e2e_assert_eq "PO-MARROW-03.$mode.replay" "${first:-missing-diagnostic}" no-failures
            return 1
        fi
        for control in cut_crossing_both_directions exactly_on_cut_belongs_to_upper_side limit_lexicographic_order; do
            e2e_assert_eq "$mode.$control" \
                "$(awk -v name="$control" '$1=="test" && $2==name && $4=="ok" {n++} END {print n+0}' "$E2E_LAST_STDOUT")" 1
        done
        stable="$E2E_WORK_DIR/so2-$mode.stable"
        record="$(marrow_so2_receipt "$mode" "$requested" "$stable" "$ledger")"
        read -r n turns crossings wrong norm drift wall <<< "$record"
        e2e_metric "$mode.steps" "$n" steps "==" "$requested"
        e2e_metric "$mode.turns" "$turns" turns
        e2e_metric "$mode.crossings" "$crossings" count
        e2e_metric "$mode.disagreements" "$wrong" count "==" 0 --n "$n"
        e2e_metric "$mode.norm" "$norm" ulp "<=" 4 --n "$n"
        e2e_metric "$mode.phase_drift" "$drift" rad "<" 1e-6 --n "$n"
        e2e_metric "$mode.wall_ns" "$wall" ns
        while read -r name worst cases; do
            e2e_metric "$mode.$name.worst_ulp" "$worst" ulp "<=" 64 --n "$cases"
        done < <(jq -r --arg mode "$mode" 'select(.profile==$mode)|[.clause,.worst_ulp,.cases]|@tsv' "$ledger")
        if [ "$mode" != release ]; then
            e2e_assert_digest_eq "PO-MARROW-03.$mode" \
                "$(b3sum --no-names "$E2E_WORK_DIR/so2-release.stable")" "$(b3sum --no-names "$stable")"
        fi
    done
    e2e_assert_file so2_law_ledger "$ledger"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi

marrow_unknown() {
    printf 'marrow_laws.sh cannot run %s\n' "$*" >&2
    exit 2
}
milestone=
suite=
groups=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --dry-run) export E2E_DRY_RUN=1; shift ;;
        --gate) marrow_unknown "--gate until N13-19 lands" ;;
        --milestone)
            [ -z "$milestone" ] && [ -n "${2:-}" ] || marrow_unknown "$1 ${2:-}"
            milestone="$2"
            case "$milestone" in m0|m1) ;; *) marrow_unknown "$1 $2" ;; esac
            shift 2 ;;
        --suite)
            [ -z "$suite" ] && [ -n "${2:-}" ] || marrow_unknown "$1 ${2:-}"
            suite="$2"
            case "$suite" in
                reflections|so2) ;;
                subgroups|curvature|open-marrow-1) marrow_unknown "--suite $suite until its tests land" ;;
                *) marrow_unknown "$1 $2" ;;
            esac
            shift 2 ;;
        --groups)
            [ -z "$groups" ] && [ -n "${2:-}" ] || marrow_unknown "$1 ${2:-}"
            groups="$2"
            case "$groups" in ,*|*,|*,,*|*[!a-z0-9,]*) marrow_unknown "$1 $2" ;; esac
            shift 2 ;;
        *) marrow_unknown "$1" ;;
    esac
done
if [ "$suite" = reflections ]; then
    [ "${milestone:-m1}" = m1 ] && [ -z "$groups" ] || marrow_unknown "reflections $milestone $groups"
elif [ "$suite" = so2 ]; then
    [ "${groups:-so2}" = so2 ] || marrow_unknown "so2 $groups"
    count="${MARROW_LAW_CASES:-1000000000}"
    case "$count" in 0*|*[!0-9]*) marrow_unknown "MARROW_LAW_CASES=$count" ;; esac
    [ "$count" -ge 4 ] && [ "$count" -le 1000000000 ] || marrow_unknown "MARROW_LAW_CASES=$count"
    e2e_init marrow_laws BD-012 "milestone=${milestone:-m0}" suite=so2
    if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
    marrow_setup
    marrow_planar "$count"
    exit 0
else
    if [ -z "$groups" ]; then
        groups=so2,so3,se3
    fi
    IFS=, read -r -a selected <<< "$groups"
    seen=,
    for group in "${selected[@]}"; do
        case "$group" in
            so2|so3|se3) ;;
            *) marrow_unknown "--groups $group" ;;
        esac
        case "$seen" in *,"$group",*) marrow_unknown "duplicate group $group" ;; esac
        seen="$seen$group,"
    done
    count="${MARROW_LAW_CASES:-1000000}"
    case "$count" in 0*|*[!0-9]*) marrow_unknown "MARROW_LAW_CASES=$count" ;; esac
    [ "$count" -le 1000000 ] || marrow_unknown "MARROW_LAW_CASES=$count"
    e2e_init marrow_laws N13-08 "milestone=${milestone:-all}" "groups=$groups"
    if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
    marrow_setup
    export MARROW_LAW_CASES="$count"
    marrow_group_stage "$groups"
    exit 0
fi
e2e_init marrow_laws N13-02 milestone=m1 suite=reflections
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
marrow_setup
names=joint,joint_axis,motion_twice,load_twice,inertia_twice,pairing,bracket,proper
for mode in debug repeat release; do
    e2e_step "reflections-$mode" "Reproduce the reflection law and all hand calculations"
    args=(cargo test -j 2 -p frob-lie --test reflections)
    if [ "$mode" = release ]; then args+=(--release); fi
    e2e_cmd --name "$mode" -- "${args[@]}" -- --nocapture --test-threads=1
    e2e_assert_eq "${mode}_exit" "$E2E_LAST_EXIT" 0
    receipt="$E2E_WORK_DIR/$mode.jsonl"
    marrow_measurements reflection_law isometry "$names" "$receipt"
    if [ "$mode" = debug ]; then
        marrow_record "$receipt"
    else
        e2e_assert_digest_eq "${mode}_repeat" "$(b3sum --no-names "$E2E_WORK_DIR/debug.jsonl")" "$(b3sum --no-names "$receipt")"
    fi
    actual="$(grep -h -o 'sagittal pitch=[^ ]* roll=[^ ]* yaw=[^ ]*' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR")"
    e2e_assert_eq "${mode}_sagittal" "$actual" "sagittal pitch=1 roll=-1 yaw=-1"
done

e2e_step parity-control "Treat angular quantities as polar vectors"
e2e_cmd --name cx-100 --expect-exit 101 -- cargo test -j 2 -p frob-lie \
    --features cx-100 --test reflections -- --test-threads=1
e2e_assert_libtest_control CX-100 GATE-MARROW-01 sagittal_mirror_axes \
    pairing_from_point_and_force mirrored_revolute_keeps_coordinate

e2e_step coordinate-control "Use the old coordinate with a polar hinge axis"
e2e_cmd --name cx-124 --expect-exit 101 -- cargo test -j 2 -p frob-lie \
    --features cx-124 --test reflections -- mirrored_revolute_polar_form_negates --exact
e2e_assert_libtest_control CX-124 GATE-MARROW-01 --exact mirrored_revolute_polar_form_negates

e2e_step conventions "Check the coadjoint and reflection polynomial identities"
marrow_proof accept-T-16-coadjoint accept
marrow_proof accept-T-16-parity accept
marrow_proof reject-T-16-minus reject
marrow_proof reject-T-16-polar reject
marrow_proof reject-T-16-coefficient reject
