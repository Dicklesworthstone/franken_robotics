#!/usr/bin/env bash
# e2e: bead=frob-learning-cost-rbcge milestone=M4 labels=learn,geometry,symmetry gates= seed=108179 timeout_s=3300 needs=cpu plants=
# Diagnostic N and A on the native planar task, independent of R15.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT"
learning_cost_run() {
pin="$(
python3 -I -B - <<'PY'
from pathlib import Path
import struct
import subprocess

def digest(data):
    return bytes.fromhex(subprocess.check_output(["b3sum", "--no-names"],input=data).decode().strip())

# Match the Rust domain and canonical field order, reading live inputs
# independently of the executable. A stale trainer cannot claim this pin.
root = Path("crates/frob-weights/examples")
files = [
    "learning_cost.rs", "learning_cost/matched.rs",
    "../../frob-learn/src/policy/augmentation/velocity.rs",
    "../../frob-learn/src/policy/augmentation/velocity/plant.rs",
    "../../frob-learn/src/policy/augmentation/ppo.rs",
    "../../frob-learn/src/policy/augmentation/admission.rs",
    "../../frob-learn/src/policy/augmentation.rs",
    "../../frob-learn/src/policy.rs",
    "../../frob-learn/src/ckpt.rs",
    "../../frob-learn/src/ckpt/manifest.rs",
    "../src/safetensors.rs", "../src/policy.rs",
]
tag = b"frob.native.learning-cost/1"
print(digest(struct.pack("<Q",len(tag)) + tag + b"".join(digest((root/f).read_bytes()) for f in files)).hex())
PY
)"
if [ "${1:-}" = --protocol ]; then
    printf '%s\n' "$pin"
    exit 0
fi
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 4
e2e_init learning_cost frob-learning-cost-rbcge "protocol=$pin" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
e2e_step paired "Ten native seed pairs at equal experience and equal source time"
e2e_assert_eq initial_seed "$E2E_SEED" 108179
if [ -n "${FROB_LEARNING_COST:-}" ]; then
    # A previously RCH-built executable must match all input hashes.
    cmd=("$FROB_LEARNING_COST")
else
    export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    CARGO_TARGET_DIR="$(frob_target_dir "frob-learning-cost-${E2E_RUN_ID}")"
    export CARGO_TARGET_DIR
    cmd=(cargo run --config profile.dev.debug=0 -j 1 -p frob-weights
         --features offline-orbit --example learning_cost --)
fi
e2e_cmd --name paired_cost -- "${cmd[@]}" run "$pin"
e2e_assert_eq learner_exit "$E2E_LAST_EXIT" 0
}

# A missing arm, truncated log, unpaired comparison or future checkpoint
# invalidates the measurement. The direction of the advantage is observed.
learning_cost_readback() {
python3 -I -B - "$1" "$2" <<'PY'
from collections import defaultdict
import math
import sys

def require(check, message):
    if not check:
        raise ValueError(message)

rows = defaultdict(list)
with open(sys.argv[1], encoding="utf-8") as data:
    for line in data:
        parts = line.split()
        if not parts or parts[0] not in {"registration", "control", "asymmetric", "checkpoint",
                "probe", "look", "evaluation", "miss", "stop", "pair", "matched", "paired", "diagnostic"}:
            continue
        entries = dict(t.split("=",1) for t in parts[1:])
        require(len(entries)==len(parts)-1, "duplicate field")
        rows[parts[0]].append(entries)

seeds = [108179,110989,113983,116593,118973,121487,127409,131591,137029,139547]
arms = ("none","augmentation")
steps = (160,320,640,1280,2560,5120)
def unique(tag, key, expected):
    indexed = {key(r):r for r in rows[tag]}
    require(len(rows[tag]) == len(indexed) and indexed.keys() == expected, tag+" coverage")
    return indexed

def finite(r, key):
    v = float(r[key])
    require(math.isfinite(v), "nonfinite "+key)
    return v

def score(r,key):
    v = finite(r,key)
    require(0 <= v <= 1, "invalid "+key)
    return v

def flag(value):
    return str(value).lower()

def digest(text):
    return len(text)==64 and all(c in "0123456789abcdef" for c in text)

require(digest(sys.argv[2]) and len(rows["registration"])==1 and
        rows["registration"][0]["pin"]==sys.argv[2], "pin")
reg = rows["registration"][0]
require(reg["model"]=="planar-quad" and reg["arms"]==",".join(arms) and
        int(reg["looks"])==len(steps) and int(reg["pairs_per_look"])==128 and
        finite(reg,"target")==.60 and finite(reg,"alpha")==.05, "protocol")
require([int(r["seed"]) for r in rows["pair"]]==seeds, "seed order")
require(all(digest(r["initial"]) and int(r["unique_worlds"])==
            steps[-1]//10 + len(steps)*256 + 16 + 3*64 for r in rows["pair"]), "world count")
require(all(r["first"]==arms[i%2] and int(r["schedule"])==len(steps)
            for i,r in enumerate(rows["pair"])), "rotation")
unique("asymmetric",lambda r:int(r["seed"]),set(seeds))
require([int(r["seed"]) for r in rows["asymmetric"] if r["augmentation"]=="refused"
         and int(r["contacts"])>0 and int(r["dropped"])>0
         and digest(r["raw_model"]) and digest(r["trace"])]==seeds, "disengagement")
unique("control",lambda r:(int(r["seed"]),r["panel"]),{(s,p) for s in seeds for p in ("Test","Patch")})
for r in rows["control"]:
    require(r["valid"]=="true" and int(r["n"])==64 and finite(r,"zero_residual")==0, "sham parity")
    for k in ("zero","random","nominal"):
        require((min(score(r,k),score(r,k+"_rate"))>=.60)==(k=="nominal"),"control "+k)
require(len(rows["diagnostic"])==1 and rows["diagnostic"][0]["gate_claimable"]=="false","scope")
stops=unique("stop",lambda r:(int(r["seed"]),r["arm"]),{(s,a) for s in seeds for a in arms})
keys = {(s,a,t) for s in seeds for a in arms for t in steps}
def index(tag):
    return unique(tag,lambda r:(int(r["seed"]),r["arm"],int(r["transitions"])),keys)
checkpoints,probes,looks,evaluations=map(index,("checkpoint","probe","look","evaluation"))
# Every failed episode must survive the readback exactly once. Worlds at
# the same test address are immutable across policies and prefixes.
misses,worlds,addresses=defaultdict(set),{},{}
for r in rows["miss"]:
    key=(int(r["seed"]),r["arm"],int(r["transitions"]))
    panel,i=r["split"].lower(),int(r["i"])
    require(key in keys and panel in ("test","shift","patch") and 0<=i<64,"failure address")
    require(i not in misses[key,panel],"duplicate failure")
    misses[key,panel].add(i)
    addr=(key[0],panel,i)
    world=r["world"]
    require(digest(world) and digest(r["trajectory"]) and worlds.setdefault(addr,world)==world
            and addresses.setdefault(world,addr)==addr,"failure world")
    score(r,"score")
    finite(r,"return")
    require(finite(r,"residual")>=0 and min(int(r["overloads"]),int(r["slips"]))>=0,"failure stats")
clocks = {}
for key,r in checkpoints.items():
    clocks[key] = int(r["elapsed_ns"])
    require(clocks[key]>0 and int(r["export_bytes"])>0 and digest(r["model"])
            and digest(r["trajectory"]) and r["policy"].startswith("p:")
            and digest(r["policy"][2:]), "missing measurement")
    probe=probes[key]
    require(int(probe["episodes"])*10==key[2] and int(probe["env"])==int(r["train_env"]) and
            int(probe["updates"])*160==key[2] and
            0<=int(probe["on_policy_drops"])<=int(probe["updates"]), "probe volume")
    require(probe["trace"]==probes[key[0],"none",key[2]]["trace"] and
            digest(probe["trace"]), "probe changed across arms")
    phases=[int(r[k+"_ns"]) for k in ("collect","train","setup","snapshot","validation","external")]
    require(min(phases)>=0 and 0<int(r["export_reload_ns"])<=int(r["external_ns"]) and
            0<int(probe["elapsed_ns"])<=clocks[key]-sum(phases),
            "probe timing")
    require(int(r["env"])==int(probe["env"])+sum(int(r[k+"_env"]) for k in
            ("train","validation","extra")), "environment")
    require(int(r["synthetic"])==key[2]*(key[1]=="augmentation"), "mirror double count")
    require(int(r["train_env"])==key[2]*80, "simulated step count")
    require(0<=int(r["train_failed"])*10<=key[2],"training failures")
    require(all(int(r[k+"_forwards"])>=0 for k in
            ("collection","update","freeze","diagnostic","validation","extra")), "negative work")
    require(int(r["forwards"])==sum(int(r[k+"_forwards"]) for k in
            ("collection","update","freeze","diagnostic","validation","extra")), "forwards")
    require(int(r["backwards"])==int(r["update_forwards"])>0, "backwards")
stop_steps={}
for (s,a),record in stops.items():
    crossed=attained=last=0
    for i,t in enumerate(steps,1):
        clock=clocks[s,a,t]
        require(clock>last,"non-increasing clock")
        last=clock
        r=looks[s,a,t]
        require(int(r["pairs"])==128 and int(r["address"])==(s|(i<<32)), "look panel")
        level=.05/(2*i*(i+1))
        penalty=finite(r,"penalty")
        require(finite(r,"level")==level and math.isclose(penalty,math.sqrt(-math.log(level)/256),
                rel_tol=2e-15), "wrong simultaneous bound")
        q=min(score(r,"score"),score(r,"rate"))
        require(r["attained"]==flag(q-penalty>.60) and r["crossed"]==flag(q>=.60), "look verdict")
        if not crossed and q>=.60: crossed=t
        if not attained and q-penalty>.60: attained=t
        ev=evaluations[s,a,t]
        require(int(ev["n"])==64 and int(ev["checkpoint_steps"])==4*64*10*80
                and int(ev["checkpoint_forwards"])>0 and int(ev["cumulative_ns"])>0,"evaluation panel")
        for panel in ("test","patch","shift"):
            finite(ev,panel+"_return")
            require(digest(ev[panel+"_trace"]) and int(ev[panel+"_hits"])+len(misses[(s,a,t),panel])==64,
                    "failure coverage")
        for k in ("test","patch","left_rate","shift"): score(ev,k)
    cap=attained or steps[-1]
    stop_steps[s,a]=cap
    require(int(record["steps"])==cap and int(record["elapsed_ns"])==clocks[s,a,cap] and
            int(record["crossed_at"])==crossed and record["censored"]==flag(not attained),"stopping rule")
matched=unique("matched",lambda r:(int(r["seed"]),int(r["percent"])),
               {(s,p) for s in seeds for p in (25,50,100)})
picks={}
for r in rows["matched"]:
    seed = int(r["seed"])
    budget = min(clocks[seed,a,5120] for a in arms)*int(r["percent"])//100
    require(int(r["budget_ns"])==budget, "clock")
    for arm,prefix in zip(arms,("raw","augmentation")):
        pick = max((t for t in steps if clocks[seed,arm,t]<=budget), default=0)
        require(int(r[prefix+"_steps"])==pick and int(r[prefix+"_ns"])==
                clocks.get((seed,arm,pick),0), "selection")
        picks[seed,arm,int(r["percent"])]=pick
        expected=score(evaluations[seed,arm,pick],"test") if pick else 0.
        require(score(r,prefix+"_score")==expected and r[prefix+"_miss"]==flag(not pick), "matched result")
metrics={("restricted_steps",0),("restricted_ns",0)}
metrics.update(("equal_steps_"+k,t) for t in steps for k in ("score","left","shift","pass","ns"))
metrics.update(("equal_cost_"+k,p) for p in (25,50,100) for k in ("score","left","shift"))
paired=unique("paired",lambda r:(r["metric"],int(r["budget"])),metrics)
# Regenerate whole-seed indices, never independent arm or episode samples.
state=0x4d595df4d0f33173
mask=(1<<64)-1
resamples=[]
for _ in range(4096):
    indices=[]
    for _ in seeds:
        state^=(state<<13)&mask
        state^=state>>7
        state^=(state<<17)&mask
        indices.append(state*len(seeds)>>64)
    resamples.append(indices)

def summarize(pairs,indices,ratio):
    raw=aug=0.
    for i in indices:
        x,y=pairs[i]
        raw+=x
        aug+=y
    return aug/raw if ratio else (aug-raw)/len(seeds)

for r in rows["paired"]:
    require(r["resamples"]=="4096" and r["seeds"]=="10", "wrong experimental unit")
    metric,b=r["metric"],int(r["budget"])
    name=metric.rsplit("_",1)[-1]
    ratio=name in {"steps","ns"}
    require(r["estimator"]==("Ratio" if ratio else "Difference"),"estimator")
    def observation(s,a):
        t=stop_steps[s,a] if b==0 else picks[s,a,b] if metric.startswith("equal_cost_") else b
        if not t: return 0.
        if name=="steps": return float(t)
        if name=="ns": return float(clocks[s,a,t])
        ev=evaluations[s,a,t]
        if name=="pass": return int(ev["test_hits"])/64
        return score(ev,{"score":"test","left":"left_rate","shift":"shift"}[name])
    pairs=[(observation(s,arms[0]),observation(s,arms[1])) for s in seeds]
    for i,label in enumerate(("raw","augmentation")):
        # Accumulate in the same order as the native paired fold.
        total=0.
        for pair in pairs: total+=pair[i]
        require(finite(r,label)==total/len(seeds),"unpaired "+label)
    require(finite(r,"value")==summarize(pairs,range(len(seeds)),ratio),"estimate")
    samples=sorted(summarize(pairs,idx,ratio) for idx in resamples)
    k=len(samples)//40
    require(finite(r,"lower")==samples[k] and finite(r,"upper")==samples[-1-k],
            "wrong paired interval "+metric)
    if r["metric"] in {"restricted_steps","restricted_ns","equal_cost_score",
                       "equal_steps_left","equal_steps_score","equal_steps_shift"}:
        if int(r["budget"]) in (0,100,5120):
            print(r["metric"], r["value"], r["lower"], r["upper"])
diagnostic=rows["diagnostic"][0]
censored=[sum(stops[s,a]["censored"]=="true" for s in seeds) for a in arms]
require(int(diagnostic["paired_seeds"])==len(seeds) and diagnostic["controls"]=="true" and
        [int(diagnostic["censored_"+a]) for a in ("raw","augmentation")]==censored,"diagnostic")
advantage=(not any(censored) and finite(paired["restricted_steps",0],"upper")<=.70 and
           all(picks[s,a,100] for s in seeds for a in arms) and
           finite(paired["equal_cost_score",100],"lower")>0 and
           all(finite(paired["equal_steps_"+k,steps[-1]],"lower")>=0 for k in ("score","left")))
require(diagnostic["augmentation_advantage"]==flag(advantage),"unsupported advantage")
PY
}

# Recheck a preserved experiment against its independently recorded pin.
# This mode never launches a trainer or creates new measurement events.
if [ "${1:-}" = --readback ]; then
    [ "$#" -eq 3 ] || { echo 'usage: learning_cost.sh --readback STDOUT REGISTERED_PIN' >&2; exit 2; }
    learning_cost_readback "$2" "$3"
    exit 0
fi
learning_cost_run "$@"
e2e_step readback "Reconstruct the clocks and all thirty selections from raw rows"
audit="$(learning_cost_readback "$E2E_LAST_STDOUT" "$pin")"
e2e_assert_eq recovered_estimates "$(printf '%s\n' "$audit" | wc -l | tr -d ' ')" 6
while read -r name estimate lo hi; do
    e2e_metric "$name" "$estimate" ratio --interval "$lo" "$hi" --n 10 --observe
done <<< "$audit"
