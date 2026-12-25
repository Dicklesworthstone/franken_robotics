#!/usr/bin/env bash
# e2e: bead=N33b-10 milestone=M0 labels=suite,traction,sinew,atelier gates=INT-FSIM-08,INT-FSIM-09,INT-FSIM-10 plants=full-extent-as-half,unrotated-support,non-conserving-junction,default-friction,stripped-provenance,naive-partial,wrong-sign seed=0 timeout_s=3500 needs=cpu
# One remote build lane. Only the independent recording session writes
# admissions and gate rows. FROB_MATDB_TARGET_DIR can select the worker's
# prebuilt FrankenSim Cargo target directory for xtask matdb-pack.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
cd "$E2E_REPO_ROOT" || exit 2
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1 FROB_PLANTED_JOBS=1
features=actuation,optimize
suite=scripts/e2e/suite_int_fsim_08_10.sh

if [[ ${1:-} == --dry-run || ${E2E_DRY_RUN:-0} == 1 ]]; then
    printf '%s\n' 'RCH cold and warm cargo check --locked -p frob-fsim --features actuation,optimize --test admission' \
        'cargo test --locked -p frob-fsim --features actuation,optimize --test admission (debug twice, release once)' \
        'e2e_tier g1_known_answers INT-FSIM-08/09/10 --mutations' \
        'cargo xtask check-stack --json and receipt cross-check'
    exit 77
fi

# Measure the compiler process tree on the worker. Measuring a dispatcher
# would give the memory of the network client and include queue latency.
if [[ ${1:-} == --measure-on-worker ]]; then
    [[ ${RCH_CARGO_WRAPPER_ORIGIN:-} == rch ]] || { echo 'worker measurements require RCH' >&2; exit 2; }
    [[ ${2:-} =~ ^[[:alnum:]_-]+$ ]] || exit 2
    target="$(frob_target_dir "fsim-08-10-check-$2")"
    mkdir "$target"
    frob_disk_preflight "$target" 16
    export CARGO_TARGET_DIR="$target" CARGO_BUILD_BUILD_DIR="$target"
    for phase in cold warm; do
        export FROB_ENVELOPE_LOG_FILE="$target/$phase.ndjson"
        frob_envelope_run --class E0 --mem-gib 16 --cores 2 --wall-s 3000 -- \
            cargo check --locked --offline -j 2 -p frob-fsim --features "$features" --test admission \
            --message-format=json-render-diagnostics > "$target/$phase.jsonl"
    done
    python3 -B - "$target" <<'PY'
import json, pathlib, sys
root=pathlib.Path(sys.argv[1])
rss=[]
cost={}
for phase in ('cold','warm'):
    with (root/(phase+'.jsonl')).open() as stream:
        hits=[row['fresh'] for row in map(json.loads,stream)
              if row['reason']=='compiler-artifact' and row['target']['name']=='admission'
              and 'test' in row['target']['kind']]
    if hits != [phase=='warm']:
        sys.exit(f'{phase} admission target freshness {hits}')
    with (root/(phase+'.ndjson')).open() as stream:
        metrics={x['name']:x['value'] for x in map(json.loads,stream) if x['event']=='metric'}
    if metrics['exit_code'] != 0 or not 0 < metrics['peak_rss_mib'] <= 16384 or not 0 < metrics['wall_s'] <= 3600:
        sys.exit(f'{phase} invalid worker measures {metrics}')
    rss.append(metrics['peak_rss_mib'])
    cost[phase+'_check_s']=metrics['wall_s']
cost['peak_rss_gib']=max(rss)/1024
print('fsim-cost',json.dumps(cost))
PY
    exit 0
fi

if [[ ${1:-} != --bounded ]]; then
    frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 16
    frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 1
    frob_envelope_run --class E0 --mem-gib 16 --cores 4 --wall-s 3500 -- bash "$suite" --bounded "$@"
    exit 0
fi
shift
e2e_init suite_int_fsim_08_10 N33b-10 "$@"
export FROB_TEST_SEED="$E2E_SEED"
CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "fsim-08-10-$E2E_RUN_ID")}"
export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
mkdir -p "$CARGO_TARGET_DIR"
frob_disk_preflight "$CARGO_TARGET_DIR" 16
target_args=(--locked --offline -j 2 -p frob-fsim --test admission)
mods=(int_fsim_08:: int_fsim_09:: int_fsim_10::)
gates=(INT-FSIM-08 INT-FSIM-09 INT-FSIM-10)
plants=(full-extent-as-half unrotated-support non-conserving-junction default-friction stripped-provenance naive-partial wrong-sign)
tests=(int_fsim_08::fsim08_cube_gap_hand_cases int_fsim_08::fsim08_cube_gap_hand_cases
       int_fsim_09::fsim09_transformer_power_sum_zero int_fsim_09::fsim09_missing_pair_refused_typed
       int_fsim_09::fsim09_every_parameter_has_provenance
       int_fsim_10::fsim10_linear_fixed_point_closed_form int_fsim_10::fsim10_linear_fixed_point_closed_form)
require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}
for i in "${!plants[@]}"; do
    if e2e_plant "${plants[i]}"; then
        number=$((2820+i))
        gate="INT-FSIM-${tests[i]:9:2}"
        e2e_step planted "Injected ${plants[i]} in the admission adapter"
        export FROB_PLANTED="frob-fsim/nc-$number"
        e2e_cmd --name "plant_$number" --expect-exit 0,101 -- \
            cargo test "${target_args[@]}" --features "planted,$features" -- --exact "${tests[i]}" --format=pretty
        e2e_assert_libtest_control "NC-$number" "$gate" --exact "${tests[i]}"
        require_equal "${plants[i]}_exit" "$E2E_LAST_EXIT" 0 --gate "$gate"
        exit 0
    fi
done
[[ -z ${E2E_PLANT_FAILURE:-} && -z ${FROB_PLANTED:-} ]] || exit 2

e2e_step cost "Cold and warm checks in the same isolated worker target"
worker=(bash "$suite" --measure-on-worker "$E2E_RUN_ID")
if [[ ${RCH_CARGO_WRAPPER_ORIGIN:-} != rch ]]; then
    worker=(rch exec --require-remote --job -- "${worker[@]}")
fi
e2e_cmd --name check_cost -- "${worker[@]}"
cost="$E2E_LAST_STDOUT"
cost_data="$(python3 -B - "$cost" <<'PY'
import json,sys
with open(sys.argv[1]) as stream:
    cost,=[json.loads(line.removeprefix("fsim-cost ")) for line in stream if line.startswith("fsim-cost ")]
print(cost["cold_check_s"],cost["warm_check_s"],cost["peak_rss_gib"])
PY
)"
read -r cold warm peak <<<"$cost_data"
e2e_metric cold_check_s "$cold" s '<=' 3600
e2e_metric warm_check_s "$warm" s '<=' 3600
e2e_metric peak_rss_gib "$peak" GiB '<=' 16

# Extract exactly one canonical report per gate. Includes the worst-case
# indices and the facts that the recorder needs to quote.
lane() {
    local profile="$1"
    shift
    e2e_step "$profile" "Run all three gate modules ($profile)"
    e2e_cmd --name "$profile" -- cargo test "${target_args[@]}" --features "$features" "$@" -- \
        "${mods[@]}" --show-output --format=pretty
    require_equal "${profile}_exit" "$E2E_LAST_EXIT" 0
    python3 -B - "$E2E_LAST_STDOUT" "$E2E_WORK_DIR/$profile" <<'PY'
import pathlib,sys
lines=pathlib.Path(sys.argv[1]).read_text().splitlines()
for n in ('08','09','10'):
    prefix='int-fsim-'+n+' '
    row,=[s[len(prefix):] for s in lines if s.startswith(prefix+'{')]
    pathlib.Path(sys.argv[2]+'-'+n+'.json').write_text(row)
PY
}
lane debug
lane repeat
lane release --release
for gate in "${gates[@]}"; do
    n="${gate##*-}"
    debug="$E2E_WORK_DIR/debug-$n.json"
    for profile in repeat release; do
        require_equal "${profile}_$n" "$(b3sum --no-names "$E2E_WORK_DIR/$profile-$n.json")" \
            "$(b3sum --no-names "$debug")" --gate "$gate"
    done
    python3 -B - "$debug" <<'PY' > "$E2E_WORK_DIR/metrics-$n"
import json,sys
with open(sys.argv[1]) as stream:
    for m in json.load(stream)['measured']:
        print(*(m[k] for k in ('name','value','unit','relation','threshold')),sep='\t')
PY
    while IFS=$'\t' read -r name value unit op bound; do
        e2e_metric "$name" "$value" "$unit" "$op" "$bound" --gate "$gate"
    done < "$E2E_WORK_DIR/metrics-$n"
done

e2e_step binary "Select the exact debug executable used by the tier"
e2e_cmd --name admission_binary -- cargo test "${target_args[@]}" --features "$features" --no-run --message-format=json
FROB_ADMISSION_TEST_BIN="$(python3 -B - "$E2E_LAST_STDOUT" <<'PY'
import json,sys
with open(sys.argv[1]) as stream:
    binary,={m['executable'] for m in map(json.loads,stream) if m.get('reason')=='compiler-artifact'
             and m['target']['name']=='admission' and 'test' in m['target']['kind'] and m.get('executable')}
print(binary)
PY
)"
export FROB_ADMISSION_TEST_BIN
e2e_assert_file admission_binary "$FROB_ADMISSION_TEST_BIN"
[[ -x $FROB_ADMISSION_TEST_BIN ]] || exit 2

# Build the writer's input from actual reports and caught controls. The
# fresh run gets its own hash. A stored admission must instead refer to
# the receipt used by its independent recorder, including its timestamp.
caught=0
inputs=()
for gate in "${gates[@]}"; do
    n="${gate##*-}"
    e2e_step "tier_$n" "G1 known answer and its controls for $gate"
    e2e_gate "$gate"
    E2E_LAST_RECEIPT=""
    e2e_tier g1_known_answers "$gate" --mutations
    e2e_assert_file "${gate}_receipt" "$E2E_LAST_RECEIPT" --gate "$gate"
    receipt="$E2E_LAST_RECEIPT"
    digest="$(b3sum --no-names "$receipt")"
    require_equal "${gate}_harness_receipt" "$(basename "$receipt" .json)" "$digest" --gate "$gate"
    printf '%s receipt %s\n' "$gate" "$digest"
    require_equal "${gate}_exit" "$E2E_LAST_EXIT" 0 --gate "$gate"
    input="$E2E_ARTIFACTS_DIR/$gate-$digest.input.json"
    inputs+=("$input")
    python3 -B - "$gate" "$receipt" "$E2E_WORK_DIR/debug-$n.json" "$input" "$cost_data" <<'PY' > "$E2E_WORK_DIR/caught-$n"
import json,os,sys,tomllib
from pathlib import Path
gate,receipt,report,out,cost=sys.argv[1:]
r=json.loads(Path(receipt).read_bytes())
m=json.loads(Path(report).read_bytes())
seed=int(os.environ["FROB_TEST_SEED"])
g,=[v for v in tomllib.loads(Path("registries/gates.toml").read_text())["gate"] if v["id"]==gate]
if (r["tier"]!="G1" or r["seed"]!=seed or r.get("planted") or r["gates"]!=[{"id":gate,"line":"pass"}]):
    sys.exit(f"{gate}: not a full same-seed G1 pass")
entry,=r["entries"]
head=m["measured"][0]
value=entry["measured"]
op,limit=value["threshold"].split()
if (entry["outcome"]!="pass" or entry["determinism"]!="D2" or entry["synthetic"]
    or g["tier"]!=["G1:"+entry["site"]] or "reduced" in entry
    or value["name"]!=head["name"] or value["unit"]!=head["unit"]
    or op!=head["relation"] or float(limit)!=head["threshold"]
    or float(value["value"])!=head["value"] or not 0<=head["value"]<=head["threshold"]):
    sys.exit(f"{gate}: tier and test disagree")
if sorted((c["gate"],c["id"],c["outcome"]) for c in r["controls"])!=sorted((gate,x,"caught") for x in g["controls"]):
    sys.exit(f"{gate}: registered controls were not all caught by this run")
n=gate[-2:]
components={"08":["fs-query","fs-scene"],"09":["fs-matdb","fs-phs","fs-tribo"],"10":["fs-ad","fs-symmetry"]}
for (name,unit,limit),v in zip([("cold_check_s","s",3600),("warm_check_s","s",3600),("peak_rss_gib","GiB",16)],map(float,cost.split()),strict=True):
    if not 0<v<=limit:
        sys.exit(f"{gate}: invalid {name}={v}")
    m["measured"].append(dict(name=name,value=v,unit=unit,relation="<=",threshold=limit))
m["covers"]=dict(crates=components[n],groups=[],tool=None)
m["command"]=["env",f"FROB_TEST_SEED={seed}","cargo","test","--locked","--offline","-j","2","-p","frob-fsim",
              "--features","actuation,optimize","--test","admission","--",f"int_fsim_{n}::","--show-output"]
m["controls"]=[dict(id=c["id"],caught=c["outcome"]=="caught") for c in r["controls"]]
# Keep developer measurements available, but never prepare a PASS from them.
if r["dirty"] or r["stack_dev"]:
    m["status"]="not-run"
with Path(out).open("x") as f:
    json.dump(m,f,sort_keys=True,allow_nan=False)
for c in r["controls"]:
    print(c["id"])
PY
    while IFS= read -r nc; do
        _e2e_emit_assert "$nc" negative-control pass --caught true --gate "$gate" --nc "$nc" \
            --observed "$digest caught $nc" --expected "$digest caught $nc"
        caught=$((caught+1))
    done < "$E2E_WORK_DIR/caught-$n"
done
e2e_metric planted_caught "$caught" controls '==' 7
require_equal all_seven "$caught" 7

# N33a-07's validator re-reads the pin, lockfile, stack and command output.
# Its empty-directory case is valid at bootstrap, so also require one
# matching, independently recorded pass for each of these three gates.
e2e_step records "Validate admissions and their recording receipts"
e2e_cmd --name check_stack -- cargo xtask check-stack --json
require_equal admission_validation "$E2E_LAST_EXIT" 0
python3 -B - "${gates[@]}" "${inputs[@]}" <<'PY' > "$E2E_WORK_DIR/admitted"
from pathlib import Path
import json,re,subprocess,sys,tomllib
def digest(path):
    return subprocess.check_output(["b3sum","--no-names",str(path)],text=True).strip()
def independent(recorded):
    session=recorded["session"].strip().removeprefix("session:")
    authors=[s.strip().removeprefix("session:") for s in recorded["implemented_by"].split(",")]
    return session and all(authors) and session not in authors
def limits(report):
    return sorted((m["name"],m["relation"],m["threshold"],m["unit"]) for m in report["measured"])
gates=tomllib.loads(Path("registries/gates.toml").read_text())["gate"]
pin=subprocess.check_output(["git","-C","../frankensim","rev-parse","HEAD"],text=True).strip()
if subprocess.check_output(["git","-C","../frankensim","status","--porcelain"]):
    sys.exit("dirty FrankenSim checkout cannot support a pass")
for gate,input_path in zip(sys.argv[1:4],sys.argv[4:],strict=True):
    current=json.loads(Path(input_path).read_bytes())
    spec,=[g for g in gates if g["id"]==gate]
    part,=spec["part"]
    if part["milestone"]!="M0" or part["status"]!="pass" or not independent(part["recorded"]):
        sys.exit(f"{gate}: independent M0 record still required")
    for path in sorted(Path("receipts/admissions",gate).glob("*.json")):
        record=json.loads(path.read_bytes())
        hr=record.get("harness_receipt")
        if (record["gate"]!=gate or record["status"]!="pass" or record["sibling_rev"]!=pin or
            hr!=part["receipt"] or hr not in part["evidence"] or not re.fullmatch("[a-f0-9]{64}",hr or "")):
            continue
        original=Path("receipts/gates",hr+".json")
        if digest(original)!=hr or digest(path)!=path.stem:
            sys.exit(f"{gate}: receipt digest mismatch")
        r=json.loads(original.read_bytes())
        names={m["name"]:m["value"] for m in record["measured"]}
        head=current["measured"][0]
        entry,=r["entries"]
        value=entry["measured"]
        op,bound=value["threshold"].split()
        if (r["dirty"] or r["stack_dev"] or r.get("planted") or r["tier"]!="G1" or
            not independent(record["recorded"]) or record["stack_receipt"]!=r["stack_receipt"] or
            record["covers"]!=current["covers"] or limits(record)!=limits(current) or
            part["seed"]!=str(r["seed"]) or part["commit"]!=r["commit"] or
            part["measured"]!=f'{value["value"]} ({value["unit"]})' or
            r["gates"]!=[{"id":gate,"line":"pass"}] or spec["tier"]!=["G1:"+entry["site"]] or
            entry["outcome"]!="pass" or entry["determinism"]!="D2" or entry["synthetic"] or "reduced" in entry or
            value["name"]!=head["name"] or value["unit"]!=head["unit"] or
            op!=head["relation"] or float(bound)!=head["threshold"] or
            float(value["value"])!=names[head["name"]] or not 0<=float(value["value"])<=head["threshold"] or
            sorted((c["gate"],c["id"],c["outcome"]) for c in r["controls"])!=sorted((gate,i,"caught") for i in spec["controls"]) or
            sorted((c["id"],c["caught"]) for c in record["controls"])!=sorted((i,True) for i in spec["controls"]) or
            not all(0<names[k]<=limit for k,limit in (("cold_check_s",3600),("warm_check_s",3600),("peak_rss_gib",16)))):
            sys.exit(f"{gate}: admission is not supported by the cited G1 run")
        print(gate,hr)
        break
    else:
        sys.exit(f"{gate}: no admission at the current pin cites the registered G1 run")
PY
while read -r gate hash; do
    e2e_assert_file "${gate}_recorded" "receipts/gates/$hash.json" --gate "$gate"
done < "$E2E_WORK_DIR/admitted"
