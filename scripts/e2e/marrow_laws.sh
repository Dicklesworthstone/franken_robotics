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

# RCH only forwards selected environment variables. Carry the three numeric
# campaign settings with the command as well, then verify the worker receipt.
marrow_test_args() {
    local mode="$1"
    shift
    export MARROW_LAW_THREADS=8
    if [ "$mode" = serial ]; then export MARROW_LAW_THREADS=1; fi
    MARROW_ARGS=(cargo test -j 2 -p frob-lie --features testkit
        --config "env.FROB_TEST_SEED='$E2E_SEED'"
        --config "env.MARROW_LAW_CASES='$MARROW_LAW_CASES'"
        --config "env.MARROW_LAW_THREADS='$MARROW_LAW_THREADS'" "$@")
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
                or type(row["thread_limit"]) is not int or row["thread_limit"]!=8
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
        marrow_test_args "$mode" --test laws
        args=("${MARROW_ARGS[@]}")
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
                    or type(r["thread_limit"]) is not int or r["thread_limit"]!=(1 if mode=="serial" else 8)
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
        print(json.dumps({k:v for k,v in row.items() if k not in ("wall_ns","profile","thread_limit")},sort_keys=True,allow_nan=False),file=out)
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
        marrow_test_args "$mode" --test po_marrow_03 --test so2_axioms --test laws
        args=("${MARROW_ARGS[@]}")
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

# Exercise complete product configurations and each extended column count.
# The gate consumes only complete rows. A shorter diagnostic run still
# needs all laws, both precision levels and the same refusal accounting.
marrow_pose_receipts() {
    local groups="$1" mode="$2" receipt="$3" stable="$4"
    python3 -I -B -c '
import json,math,pathlib,re,sys
stdout,stderr,groups,mode,seed,count,commit,toolchain,receipt,stable=sys.argv[1:]
count=int(count)
families={"se2":["Se2"],"se23":["Extended(1)","Extended(2)"],
    "sek3":["Extended(3)","Extended(4)","Extended(6)"],"product":["Product","DynProduct"]}
laws=["GroupAxioms","Retraction","RoundTrip","Adjoint","CoadjointPair","Pairing","FreeBody","Jacobians"]
wanted={name for family in groups.split(",") for name in families[family]}
expected={(name,law,scalar) for name in wanted for law in laws for scalar in ("f64","f32")
    if (scalar=="f64" or law in laws[:2]) and
    (name!="Extended(1)" or (scalar=="f64" and law==laws[0]))}
found,controls={},[]
def unique(pairs):
    row=dict(pairs)
    if len(row)!=len(pairs): raise ValueError("duplicate field")
    return row
def render(row):
    return json.dumps(row,sort_keys=True,separators=(",",":"),allow_nan=False)
def diagnostic(sample,group):
    n={"Se2":3,"Product":6,"DynProduct":39}.get(group)
    if n is None: n=3*int(group[9:-1])
    rows=sample["inputs"]
    if (type(sample["index"]) is not int or not 0<=sample["index"]<count
        or not isinstance(rows,list) or len(rows)!=n): raise ValueError("missing replay streams")
    for i,values in enumerate(rows):
        width=21 if group=="Se2" else (22 if i>=3 and group in ("Product","DynProduct") else 19)
        if (not isinstance(values,list) or len(values)!=width or
            not all(re.fullmatch("[0-9a-f]{16}",x) for x in values)): raise ValueError("invalid replay words")
    if sample.get("kind","discrepancy")=="discrepancy":
        for k in ("left","right"):
            if not re.fullmatch("[0-9a-f]{16}",sample[k]): raise ValueError("missing operands")
for path in (stdout,stderr):
    for line in pathlib.Path(path).read_text().splitlines():
        for tag in ("marrow_se2_control ","marrow_se2_translation "):
            if tag in line: controls.append(tag+line.split(tag,1)[1].strip())
        if "marrow_pose " not in line: continue
        row=json.loads(line.split("marrow_pose ",1)[1],object_pairs_hook=unique)
        group,law,scalar=key=(row["group"],row["law"],row["scalar"])
        if key not in expected or key in found: raise ValueError("unexpected or duplicate row "+str(key))
        boundaries=11 if group=="Se2" else 30
        permitted=(1,2,3) if group=="Se2" else (1,2,3,4,13,14,15,16,17,18,26,27)
        refusal_count=sum(i<count for i in permitted) if law=="RoundTrip" else 0
        threshold=64 if scalar=="f64" else 16
        if (any(type(row[k]) is not int for k in ("cases","boundary","seed","wall_ns","refused_expected",
                "tol_ulp","known_answer","thread_limit")) or row["known_answer"]!=239+laws.index(law)
            or row["thread_limit"]!=(1 if mode=="serial" else 8)
            or row["cases"]!=count or row["seed"]!=int(seed) or row["wall_ns"]<0
            or row["boundary"]!=min(boundaries,count) or row["partial"] is not (count<1000000)
            or row["mutation"] is not None or row["tol_ulp"]!=threshold):
            raise ValueError("wrong law settings "+line)
        worst=row["worst_ulp"]
        if row["worst_case"] is not None:
            diagnostic(row["worst_case"],group)
            if row["worst_case"]["ulp"]!=worst: raise ValueError("wrong worst residual")
        if row["first_failure"] is not None: diagnostic(row["first_failure"],group)
        good=(row["first_failure"] is None and row["worst_case"] is not None and
            type(worst) in (int,float) and math.isfinite(worst) and 0<=worst<=threshold
            and row["refused_expected"]==refusal_count)
        if row["passed"] is not good: raise ValueError("inconsistent law verdict "+line)
        row.update(commit=commit,toolchain=toolchain,profile=mode)
        found[key]=row
if len(controls)!=2 or not re.fullmatch(r"marrow_se2_control law=246 first=([0-9]|10)",controls[0]) or controls[1]!="marrow_se2_translation original=2,1 mutant=-2,-1":
    raise ValueError("missing planted sign catchers "+str(controls))
with open(receipt,"x") as rows, open(stable,"x") as results:
    print(render(controls),file=results)
    for key in sorted(found):
        row=found[key]
        print(render(row),file=rows)
        print(render({k:v for k,v in row.items() if k not in ("wall_ns","profile","thread_limit")}),file=results)
if set(found)!=expected: raise ValueError("missing pose results "+str(sorted(expected-set(found))))
print(len(found))
' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$groups" "$mode" \
        "$E2E_SEED" "$MARROW_LAW_CASES" "$MARROW_COMMIT" "$MARROW_TOOLCHAIN" "$receipt" "$stable"
}

marrow_pose_stage() {
    local groups="$1" group mode receipt stable name worst count status threshold failed total
    local ledger="target/marrow-laws/$E2E_RUN_ID.ndjson"
    local filters=(ledger::se2_dexp_planted_sign_is_caught ledger::se2_pure_translation_body_column_is_a_second_catcher)
    local args=() selected=()
    IFS=, read -r -a selected <<< "$groups"
    for group in "${selected[@]}"; do filters+=("ledger::pose_campaign_$group"); done
    MARROW_COMMIT="$(git rev-parse HEAD)"
    MARROW_TOOLCHAIN="$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)"
    test -n "$MARROW_TOOLCHAIN"
    for mode in release repeat serial debug; do
        e2e_step "pose-$mode" "Check $groups at $MARROW_LAW_CASES cases per law"
        marrow_test_args "$mode" --test pose_groups
        args=("${MARROW_ARGS[@]}")
        if [ "$mode" != debug ]; then args+=(--release); fi
        e2e_cmd --name "pose-$mode" --expect-exit 0,101 -- "${args[@]}" -- --nocapture \
            --test-threads=1 --include-ignored --exact "${filters[@]}"
        receipt="$E2E_WORK_DIR/pose-$mode.ndjson"
        stable="$E2E_WORK_DIR/pose-$mode.stable"
        total="$(marrow_pose_receipts "$groups" "$mode" "$receipt" "$stable")"
        e2e_assert_eq "$mode.SE2.Jacobian.sign" "$(head -n 1 "$stable" | jq -r length)" 2
        mkdir -p target/marrow-laws
        cat "$receipt" >> "$ledger"
        failed=0
        while read -r name worst count threshold status; do
            if [ "$worst" != null ]; then
                e2e_metric "$mode.$name.worst_ulp" "$worst" ulp "<=" "$threshold" --n "$count"
            fi
            if [ "$status" != true ]; then
                failed=$((failed+1))
                e2e_assert_eq "$mode.$name.first_failure" \
                    "$ledger $(jq -c --arg name "$name" 'select((.group+"."+.law+"."+.scalar)==$name)|.first_failure' "$receipt")" \
                    no-failure
            fi
        done < <(jq -r '[(.group+"."+.law+"."+.scalar),(.worst_ulp|tostring),.cases,.tol_ulp,.passed]|@tsv' "$receipt")
        e2e_metric "$mode.pose.rows" "$total" laws
        e2e_metric "$mode.pose.failed" "$failed" laws "==" 0
        e2e_assert_eq "$mode.pose.exit" "$E2E_LAST_EXIT" 0
        if [ "$failed" != 0 ] || [ "$E2E_LAST_EXIT" != 0 ]; then return 1; fi
        if [ "$mode" != release ]; then
            e2e_assert_digest_eq "pose.$mode" \
                "$(b3sum --no-names "$E2E_WORK_DIR/pose-release.stable")" "$(b3sum --no-names "$stable")"
        fi
    done
    e2e_assert_file pose_law_ledger "$ledger"
}

# The sign, magnitude and shape of these receipts are independent checks
# on the Rust test results. A green process with omitted fixtures cannot pass.
marrow_curvature_receipts() {
    local mode="$1" receipt="$2" stable="$3"
    python3 -I -B -c '
import json,math,pathlib,re,sys
out,err,mode,seed,count,rev,toolchain,receipt,stable=sys.argv[1:]
count,seed=int(count),int(seed)
step=2.0**-10
area=step**2
expected={"so3":area,"se2":area,"large":1.,"exact":2.,"rectangle":-1/8,
    "triangle":-1/16,"polygon":-sum(i*(i+1) for i in range(63))/(2*64**3)}
fixtures,laws,mutants={},{},[]
def unique(pairs):
    d=dict(pairs)
    if len(d)!=len(pairs): raise ValueError("duplicate receipt field")
    return d
def fields(line,keys):
    row=unique([word.split("=",1) for word in line.split()])
    if set(row)!=set(keys.split()): raise ValueError("wrong receipt keys")
    return row
def finite(x):
    return type(x) in (int,float) and math.isfinite(x)
def render(d):
    return json.dumps(d,sort_keys=True,allow_nan=False,separators=(",",":"))
def words(value,width):
    return isinstance(value,list) and len(value)==width and all(
        isinstance(x,str) and re.fullmatch("[0-9a-f]{16}",x) for x in value)
for log in (out,err):
    for line in pathlib.Path(log).read_text().splitlines():
        if "curvature_fixture " in line:
            name,parts=line.split("curvature_fixture ",1)[1].split(None,1)
            if name not in expected or name in fixtures: raise ValueError("unknown or repeated curvature fixture")
            f=fields(parts,"measured expected relative threshold")
            f={k:float(v) for k,v in f.items()}
            limit=2**-8 if name in ("so3","se2") else (0.10 if name=="large" else 0.)
            if (not all(map(finite,f.values())) or f["threshold"]!=limit or f["relative"]<0 or
                not math.isclose(f["expected"],expected[name],rel_tol=2e-15)):
                raise ValueError("wrong fixture target "+name)
            diff=abs(f["measured"]/f["expected"]-1.)
            if name=="large":
                ok=f["relative"]>limit and diff>limit
            elif limit==0:
                ok=f["measured"]==f["expected"]==expected[name] and f["relative"]==0
            else:
                ok=diff<=f["relative"]+1e-15 and f["relative"]<limit
            if not ok: raise ValueError("curvature discrepancy "+name)
            fixtures[name]=f
        elif "curvature_m7 " in line:
            m=fields(line.split("curvature_m7 ",1)[1],"so3 mutant_so3 se2 mutant_se2 exact mutant_exact")
            if (m["exact"]!="true" or m["mutant_exact"]!="false"
                or float(m["se2"])!=area or float(m["mutant_se2"])!=-area
                or not math.isclose(float(m["so3"]),area,rel_tol=2e-15)
                or not math.isclose(float(m["mutant_so3"]),-area,rel_tol=2e-15)):
                raise ValueError("M7 must reverse both displacements and fail the exact identity")
            mutants.append(m)
        elif "curvature_law " in line:
            r=json.loads(line.split("curvature_law ",1)[1],object_pairs_hook=unique)
            group=r["group"]
            if group not in ("Se2","So3") or group in laws: raise ValueError("wrong curvature law group")
            if (r["law"]!="CurvatureSign" or r["known_answer"]!=254 or r["seed"]!=seed or
                r["cases"]!=count or r["partial"] is not (count<1000000) or
                r["thread_limit"]!=8 or r["multiplier"]!=8 or r["epsilon"]!=step or
                any(type(r[k]) is not int for k in ("cases","known_answer","seed","thread_limit","wall_ns"))
                or r["wall_ns"]<0): raise ValueError("wrong curvature settings")
            metrics=("max_constant","worst_relative","half_relative","halving_error","worst_scaled")
            if not all(finite(r[k]) and r[k]>=0 for k in metrics): raise ValueError("nonfinite law")
            fail=r["first_failure"]
            if fail is not None:
                if type(fail["index"]) is not int or not 0<=fail["index"]<count:
                    raise ValueError("invalid failure index")
                for k,width in [("coefficients",18),("base",2),("sides",2),("loop",10),("half_loop",10)]:
                    if not words(fail[k],width): raise ValueError("missing hex replay "+k)
                for k in ("full","half"):
                    data=fail[k]
                    if "error" not in data and (not words(data["actual"],4) or not words(data["predicted"],4)):
                        raise ValueError("missing group replay")
            bound=step*r["max_constant"]
            good=(fail is None and 7<=r["max_constant"]<=9 and 0<r["worst_scaled"]<1 and
                0<r["worst_relative"]<bound and 0<r["half_relative"]<bound/2 and
                r["halving_error"]<bound)
            if r["passed"] is not good: raise ValueError("inconsistent curvature verdict")
            laws[group]=r
if set(fixtures)!=set(expected) or len(mutants)!=1 or set(laws)!={"So3","Se2"}:
    raise ValueError("missing or duplicate KA-200/254 or M7 evidence")
with open(receipt,"x") as rows, open(stable,"x") as proof:
    print(render({"fixtures":fixtures,"m7":mutants[0]}),file=proof)
    for name in sorted(laws):
        r=laws[name]
        print(render(dict(r,profile=mode,commit=rev,toolchain=toolchain)),file=rows)
        print(render({k:v for k,v in r.items() if k!="wall_ns"}),file=proof)
' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$mode" "$E2E_SEED" \
        "$MARROW_LAW_CASES" "$MARROW_COMMIT" "$MARROW_TOOLCHAIN" "$receipt" "$stable"
}

marrow_curvature() {
    local mode receipt stable name measured expected relative threshold op caught n full half constant scale passed
    local ledger="target/marrow-laws/$E2E_RUN_ID.ndjson"
    MARROW_COMMIT="$(git rev-parse HEAD)"
    MARROW_TOOLCHAIN="$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)"
    test -n "$MARROW_TOOLCHAIN"
    for mode in release repeat debug; do
        e2e_step "curvature-$mode" "Curvature and ordered holonomy at $MARROW_LAW_CASES cases per group"
        marrow_test_args "$mode" --test curvature
        if [ "$mode" != debug ]; then MARROW_ARGS+=(--release); fi
        e2e_cmd --name "curvature-$mode" --expect-exit 0,101 -- "${MARROW_ARGS[@]}" -- \
            --nocapture --test-threads=1 --include-ignored --skip law::affine_curvature_and_halving
        receipt="$E2E_WORK_DIR/curvature-$mode.ndjson"
        stable="$E2E_WORK_DIR/curvature-$mode.stable"
        marrow_curvature_receipts "$mode" "$receipt" "$stable"
        cat "$receipt" >> "$ledger"
        while read -r name measured expected relative threshold; do
            op="<"
            case "$name" in large) op=">" ;; triangle|rectangle|polygon|exact) op="==" ;; esac
            e2e_metric "$mode.$name.measured" "$measured" value
            e2e_metric "$mode.$name.expected" "$expected" value
            e2e_metric "$mode.$name.relative" "$relative" ratio "$op" "$threshold"
        done < <(head -1 "$stable" | jq -r '.fixtures | to_entries[] |
            [.key,.value.measured,.value.expected,.value.relative,.value.threshold]|@tsv')
        for name in so3 se2 exact; do
            caught="$(head -1 "$stable" | jq -r --arg k "$name" '.m7[$k]!=.m7["mutant_"+$k]')"
            e2e_assert_eq "$mode.M7.$name" "$caught" true
        done
        while read -r name n full half constant scale passed; do
            e2e_metric "$mode.$name.max_constant" "$constant" ratio "<=" 9 --n "$n"
            e2e_metric "$mode.$name.worst_relative" "$full" ratio --n "$n"
            e2e_metric "$mode.$name.half_relative" "$half" ratio --n "$n"
            e2e_metric "$mode.$name.worst_scaled" "$scale" ratio "<" 1 --n "$n"
            if [ "$passed" != true ]; then
                e2e_assert_eq "$mode.$name.curvature" \
                    "$ledger $(jq -c --arg k "$name" 'select(.group==$k)|.first_failure' "$receipt")" no-failure
                return 1
            fi
        done < <(jq -r '[.group,.cases,.worst_relative,.half_relative,.max_constant,.worst_scaled,.passed]|@tsv' "$receipt")
        e2e_assert_eq "$mode.curvature.exit" "$E2E_LAST_EXIT" 0
        if [ "$mode" != release ]; then
            e2e_assert_digest_eq "curvature.$mode" \
                "$(b3sum --no-names "$E2E_WORK_DIR/curvature-release.stable")" "$(b3sum --no-names "$stable")"
        fi
    done
    e2e_assert_file curvature_ledger "$ledger"
}

# C-01 and T-11 share the live classifier. Match each produced certificate
# against the independent offline specimen before recording the class law.
marrow_subgroup_receipts() {
    python3 -I -B -c '
import json, math, pathlib, re, subprocess, sys
out,err,seed,cases,commit,toolchain,ledger,metrics=sys.argv[1:]
text="\n".join(pathlib.Path(p).read_text() for p in [out,err])
classes=set("identity line-translation rotation helical planar-translation cylindrical spatial-translation planar-gliding spherical translating-screw schoenflies se3".split())
rows={}
proofs={}
law=[]
def require(good, why):
    if not good: raise ValueError(why)
def records(line, marker):
    fields=[v.split("=",1) for v in line.split(marker,1)[1].split()]
    row=dict(fields)
    require(len(row)==len(fields),"duplicate field")
    return row
def unique(pairs):
    row=dict(pairs)
    require(len(row)==len(pairs),"duplicate law field")
    return row
def digest(v): return re.fullmatch("[0-9a-f]{64}",v) is not None
for line in text.splitlines():
    if "marrow_joint " in line:
        r=records(line,"marrow_joint ")
        name=r["class"]
        require(name in classes and name not in rows and r["instances"]=="1000" and r["errors"]=="0"
                and r["seed"]==seed and digest(r["digest"]),"wrong exact joint row "+line)
        rows[name]=r
    if "marrow_joint_certificate " in line:
        r=records(line,"marrow_joint_certificate ")
        key=r["stem"]
        require(key not in proofs and digest(r["leaf"]) and digest(r["digest"]),"wrong witness "+line)
        proofs[key]=r
    if "marrow_subgroups " in line:
        law.append(json.loads(line.split("marrow_subgroups ",1)[1],object_pairs_hook=unique))
require(set(rows)==classes and len({r["digest"] for r in rows.values()})==12,"missing or colliding class digest")
expected={"accept-T-11-"+x for x in classes|{"universal","parallel","tilt"}}
expected.update("reject-T-11-"+x for x in ["universal","spherical","coefficient","pitch"])
require(set(proofs)==expected,"missing or unexpected T-11 witness")
for field in ["leaf","digest"]:
    require(len({r[field] for r in proofs.values()})==len(expected),"colliding T-11 "+field)
for key,r in proofs.items():
    verdict=key.split("-",1)[0]
    require(r["verdict"]==verdict,"wrong audit verdict "+key)
    if key=="accept-T-11-tilt":
        require((r["class"],r["generated"])==("product","schoenflies"),"tilt was snapped to plane")
        continue
    f=pathlib.Path("crates/frob-cert/tests/specimens/poly-identity",key+".frobcert")
    doc=json.loads(f.read_bytes(),object_pairs_hook=unique)
    payload=doc["proof"]["payload"]
    expected_hash=subprocess.check_output(["b3sum","--no-names",str(f)],text=True).strip()
    require(r["digest"]==expected_hash and r["leaf"]==doc["lineage"]["merkle_root"] and
            all(r[k]==payload[k] for k in ["class","generated"]),"T-11 drift "+key)
row,=law
n=int(cases)
require(row["law"]=="Subgroups" and row["known_answer"]==247 and row["group"]=="Se3"
        and row["scalar"]=="f64" and row["tol_ulp"]==64 and row["mutation"] is None
        and type(row["seed"]) is int and row["seed"]==int(seed)
        and type(row["cases"]) is int and row["cases"]==n and row["partial"] is (n<1000000)
        and row["boundary"]==min(30,n) and row["refused_expected"]==0
        and row["thread_limit"]==8 and row["commit"]==commit
        and (row["toolchain"] in ("unlabelled",toolchain) or row["toolchain"].startswith(toolchain+"-"))
        and type(row["wall_ns"]) is int and row["wall_ns"]>=0,"wrong KA-247 settings")
worst=row["worst_ulp"]
require(type(worst) in (int,float) and math.isfinite(worst) and 0<=worst<=64
        and row["passed"] is True and row["first_failure"] is None,"KA-247 failure "+str(row))
require(type(row["worst_case"]["index"]) is int and 0<=row["worst_case"]["index"]<n,
        "missing case for replay")
totals=sorted(map(int,re.findall(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; ",text)))
require(len(totals)==4 and all(got>=want for got,want in zip(totals,[3,8,9,21])),
        "missing C-01, joint, subgroup or T-11 suite")
controls=["bch_second_order_sign","tiny_pitch_exact","tilted_planar_gliding_not_closed",
          "scaled_revolutes_retain_the_low_turn_bits",
          "oversize_rational_refused_215","rotation_plus_perpendicular_translation_not_closed",
          "structure_constant_mutant_rejects","universal_with_structure_constants_rejects",
          "spherical_non_closure_claim_rejects","s2_closure_and_class","s4_universal_is_product"]
for name in controls:
    require(re.search(r"test (?:\w+::)*"+name+r" \.\.\. ok\b",text),"missing control "+name)
require(re.search(r"test tilted_planar_gliding_not_closed \.\.\. marrow_joint_certificate "
                  r"stem=accept-T-11-tilt [^\n]+\nok\b",text),"missing tilt certificate test")
with open(metrics,"x",encoding="utf8") as f:
    json.dump(dict(classes=rows,proofs=proofs,controls=controls,worst=worst),f,sort_keys=True,allow_nan=False)
row.update(toolchain=toolchain,gate="GATE-MARROW-01")
with open(ledger,"a",encoding="utf8") as f:
    f.write(json.dumps(row,sort_keys=True,separators=(",",":"),allow_nan=False)+"\n")
' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$E2E_SEED" \
        "$MARROW_LAW_CASES" "$MARROW_COMMIT" "$MARROW_TOOLCHAIN" "$1" "$2"
}

marrow_subgroups() {
    local ledger="target/marrow-laws/$E2E_RUN_ID.ndjson" metrics="$E2E_WORK_DIR/joints.json"
    MARROW_COMMIT="$(git rev-parse HEAD)"
    MARROW_TOOLCHAIN="$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)"
    test -n "$MARROW_TOOLCHAIN"
    e2e_step "joint-maps" "C-01, T-11 and the KA-247 Subgroups law"
    e2e_cmd --name "subgroups" --expect-exit 0 -- cargo test -j 2 \
        -p frob-lie -p frob-conformance --features frob-lie/testkit \
        --config "env.FROB_TEST_SEED='$E2E_SEED'" --config "env.MARROW_LAW_THREADS='8'" \
        --config "env.MARROW_LAW_CASES='$MARROW_LAW_CASES'" \
        --config "env.FROB_GIT_REV='$MARROW_COMMIT'" \
        --config "profile.test.package.frob-core.opt-level=2" \
        --config "profile.test.package.frob-lie.opt-level=2" \
        --test subgroups --test laws_c01 --test herve --test joint_certificates \
        --no-fail-fast -- --nocapture --test-threads=1 --include-ignored \
        --skip classes::herve_twelve_classes_conjugated --skip map_laws::ledger::subgroups_debug_smoke
    marrow_subgroup_receipts "$ledger" "$metrics"
    marrow_subgroups_emit "$ledger" "$metrics"
}

marrow_subgroups_emit() {
    local ledger="$1" metrics="$2" label verdict instances errors
    e2e_step "joint-results" "GATE-MARROW-01 joint classes, controls and T-11 witness replay"
    while read -r label instances errors; do
        e2e_metric "$label.instances" "$instances" cases "==" 1000
        e2e_metric "$label.errors" "$errors" cases "==" 0 --n "$instances"
    done < <(jq -r '.classes[]|[.class,.instances,.errors]|@tsv' "$metrics")
    while read -r label; do
        e2e_assert_eq "$label" "$(jq -r --arg k "$label" '.controls|index($k)!=null' "$metrics")" true
    done < <(jq -r '.controls[]' "$metrics")
    while read -r label verdict; do
        e2e_assert_eq "$label" "$verdict" "${label%%-*}"
    done < <(jq -r '.proofs|to_entries[]|[.key,.value.verdict]|@tsv' "$metrics")
    e2e_metric "Subgroups.worst_ulp" "$(jq -r '.worst' "$metrics")" ulp "<=" 64 --n "$MARROW_LAW_CASES"
    e2e_assert_file subgroups_ledger "$ledger"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi

marrow_unknown() {
    printf 'marrow_laws.sh cannot run %s\n' "$*" >&2
    exit 2
}
milestone=
suite=
groups=
mutation=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --dry-run) export E2E_DRY_RUN=1; shift ;;
        --gate) marrow_unknown "--gate until N13-19 lands" ;;
        --mutation)
            [ -z "$mutation" ] || marrow_unknown "duplicate --mutation"
            case "${2:-}" in M[1-9]) mutation="$2" ;; *) marrow_unknown "$1 ${2:-}" ;; esac
            shift 2 ;;
        --milestone)
            [ -z "$milestone" ] && [ -n "${2:-}" ] || marrow_unknown "$1 ${2:-}"
            milestone="$2"
            case "$milestone" in m0|m1) ;; *) marrow_unknown "$1 $2" ;; esac
            shift 2 ;;
        --suite)
            [ -z "$suite" ] && [ -n "${2:-}" ] || marrow_unknown "$1 ${2:-}"
            suite="$2"
            case "$suite" in
                reflections|so2|curvature|mutations|subgroups) ;;
                open-marrow-1) marrow_unknown "--suite $suite until its tests land" ;;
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
if [ "$suite" = mutations ] || [ -n "$mutation" ]; then
    [ "${milestone:-m1}" = m1 ] && [ "${suite:-mutations}" = mutations ] &&
        [ -z "$groups" ] || marrow_unknown "mutations $milestone $suite $groups"
    driver="$E2E_REPO_ROOT/scripts/e2e/marrow_mutations.sh"
    if [ -n "$mutation" ]; then exec bash "$driver" --mutation "$mutation"; fi
    exec bash "$driver"
elif [ "$suite" = reflections ]; then
    [ "${milestone:-m1}" = m1 ] && [ -z "$groups" ] || marrow_unknown "reflections $milestone $groups"
elif [ "$suite" = subgroups ]; then
    [ "${milestone:-m1}" = m1 ] && [ -z "$groups" ] || marrow_unknown "subgroups $milestone $groups"
    count="${MARROW_LAW_CASES:-1000000}"
    case "$count" in 0*|*[!0-9]*) marrow_unknown "MARROW_LAW_CASES=$count" ;; esac
    [ "$count" -le 1000000 ] || marrow_unknown "MARROW_LAW_CASES=$count"
    e2e_init marrow_laws BD-046 milestone=m1 suite=subgroups
    if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
    marrow_setup
    export MARROW_LAW_CASES="$count"
    marrow_subgroups
    exit 0
elif [ "$suite" = curvature ]; then
    [ "${milestone:-m1}" = m1 ] && [ -z "$groups" ] || marrow_unknown "curvature $milestone $groups"
    count="${MARROW_LAW_CASES:-1000000}"
    case "$count" in 0*|*[!0-9]*) marrow_unknown "MARROW_LAW_CASES=$count" ;; esac
    [ "$count" -le 1000000 ] || marrow_unknown "MARROW_LAW_CASES=$count"
    e2e_init marrow_laws N13-05 milestone=m1 suite=curvature
    if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
    marrow_setup
    export MARROW_LAW_CASES="$count"
    marrow_curvature
    exit 0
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
    base_groups=
    pose_groups=
    for group in "${selected[@]}"; do
        case "$group" in
            so2|so3|se3) base_groups="${base_groups:+$base_groups,}$group" ;;
            se2|se23|sek3|product)
                [ "${milestone:-m1}" = m1 ] || marrow_unknown "$milestone $group"
                pose_groups="${pose_groups:+$pose_groups,}$group" ;;
            *) marrow_unknown "--groups $group" ;;
        esac
        case "$seen" in *,"$group",*) marrow_unknown "duplicate group $group" ;; esac
        seen="$seen$group,"
    done
    count="${MARROW_LAW_CASES:-1000000}"
    case "$count" in 0*|*[!0-9]*) marrow_unknown "MARROW_LAW_CASES=$count" ;; esac
    [ "$count" -le 1000000 ] || marrow_unknown "MARROW_LAW_CASES=$count"
    owner=N13-08
    if [ -n "$pose_groups" ]; then owner=BD-045; fi
    e2e_init marrow_laws "$owner" "milestone=${milestone:-all}" "groups=$groups"
    if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
    marrow_setup
    export MARROW_LAW_CASES="$count"
    if [ -n "$base_groups" ]; then marrow_group_stage "$base_groups"; fi
    if [ -n "$pose_groups" ]; then marrow_pose_stage "$pose_groups"; fi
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
e2e_cmd --name cx-100 --expect-exit 101 -- env FROB_PLANTED=frob-lie/cx-100 \
    cargo test -j 2 -p frob-lie --features planted --test reflections -- --test-threads=1
e2e_assert_libtest_control CX-100 GATE-MARROW-01 sagittal_mirror_axes \
    pairing_from_point_and_force mirrored_revolute_keeps_coordinate

e2e_step coordinate-control "Use the old coordinate with a polar hinge axis"
e2e_cmd --name cx-124 --expect-exit 101 -- env FROB_PLANTED=frob-lie/cx-124 \
    cargo test -j 2 -p frob-lie --features planted --test reflections -- mirrored_revolute_polar_form_negates --exact
e2e_assert_libtest_control CX-124 GATE-MARROW-01 --exact mirrored_revolute_polar_form_negates

e2e_step conventions "Check the coadjoint and reflection polynomial identities"
marrow_proof accept-T-16-coadjoint accept
marrow_proof accept-T-16-parity accept
marrow_proof reject-T-16-minus reject
marrow_proof reject-T-16-polar reject
marrow_proof reject-T-16-coefficient reject
