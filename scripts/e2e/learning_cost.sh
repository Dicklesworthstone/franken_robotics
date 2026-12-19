#!/usr/bin/env bash
# e2e: bead=frob-learning-cost-rbcge milestone=M4 labels=learn,geometry,symmetry gates= seed=108179 timeout_s=3300 needs=cpu plants=
# Diagnostic N and A on the native planar task, independent of R15.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT"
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
# A missing arm, truncated log, unpaired comparison or future checkpoint
# invalidates the measurement. The direction of the advantage is observed.
e2e_step readback "Reconstruct the clocks and all thirty selections from raw rows"
audit="$(python3 -I -B - "$E2E_LAST_STDOUT" "$pin" <<'PY'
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
                "look", "evaluation", "stop", "pair", "matched", "paired", "diagnostic"}:
            continue
        entries = dict(t.split("=",1) for t in parts[1:])
        require(len(entries)==len(parts)-1, "duplicate field")
        rows[parts[0]].append(entries)

seeds = [108179,110989,113983,116593,118973,121487,127409,131591,137029,139547]
arms = ("none","augmentation")
steps = (160,320,640,1280,2560,5120)
require(len(rows["registration"])==1 and rows["registration"][0]["pin"]==sys.argv[2], "pin")
require([int(r["seed"]) for r in rows["pair"]]==seeds, "seed order")
require([int(r["seed"]) for r in rows["asymmetric"] if r["augmentation"]=="refused"
         and int(r["contacts"])>0]==seeds, "disengagement")
require(len(rows["control"])==20 and all(r["valid"]=="true" for r in rows["control"]), "sham parity")
require(len(rows["diagnostic"])==1 and rows["diagnostic"][0]["gate_claimable"]=="false","scope")
require(len(rows["stop"])==20 and len(rows["matched"])==30, "incomplete join")
keys = {(s,a,t) for s in seeds for a in arms for t in steps}
for tag in ("checkpoint","look","evaluation"):
    require(len(rows[tag])==len(keys) and
            {(int(r["seed"]),r["arm"],int(r["transitions"])) for r in rows[tag]}==keys, tag)
clocks = {}
for r in rows["checkpoint"]:
    key = int(r["seed"]), r["arm"], int(r["transitions"])
    clocks[key] = int(r["elapsed_ns"])
    require(int(r["synthetic"])==key[2]*(key[1]=="augmentation"), "mirror double count")
    require(int(r["train_env"])==key[2]*80, "simulated step count")
    require(int(r["forwards"])==sum(int(r[k+"_forwards"]) for k in
            ("collection","update","freeze","diagnostic","validation","extra")), "forwards")
    require(int(r["backwards"])==int(r["update_forwards"])>0, "backwards")
require({(int(r["seed"]),int(r["percent"])) for r in rows["matched"]}==
        {(s,p) for s in seeds for p in (25,50,100)}, "matched budgets")
for r in rows["matched"]:
    seed = int(r["seed"])
    budget = min(clocks[seed,a,5120] for a in arms)*int(r["percent"])//100
    require(int(r["budget_ns"])==budget, "clock")
    for arm,prefix in zip(arms,("raw","augmentation")):
        pick = max((t for t in steps if clocks[seed,arm,t]<=budget), default=0)
        require(int(r[prefix+"_steps"])==pick and int(r[prefix+"_ns"])==
                clocks.get((seed,arm,pick),0), "selection")
require(len(rows["paired"])==41, "missing uncertainty")
for r in rows["paired"]:
    require(r["resamples"]=="4096" and r["seeds"]=="10", "wrong experimental unit")
    require(all(math.isfinite(float(r[k])) for k in ("lower","upper","value")), "nonfinite estimate")
    if r["metric"] in {"restricted_steps","restricted_ns","equal_cost_score",
                       "equal_steps_left","equal_steps_score","equal_steps_shift"}:
        if int(r["budget"]) in (0,100,5120):
            print(r["metric"], r["value"], r["lower"], r["upper"])
PY
)"
e2e_assert_eq recovered_estimates "$(printf '%s\n' "$audit" | wc -l | tr -d ' ')" 6
while read -r name estimate lo hi; do
    e2e_metric "$name" "$estimate" ratio --interval "$lo" "$hi" --n 10 --observe
done <<< "$audit"
