#!/usr/bin/env bash
# Build-free tests of the preview and receipt reader. Synthetic input here
# exercises only the reader and never enters a tier's receipts directory.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 1
script=scripts/e2e/gates_recordable.sh
bash -n "$script"

preview() {
    local output status=0 word
    output="$(bash "$script" "$@")" || status=$?
    [[ $status == 77 ]] || { printf 'unexpected preview exit %s\n' "$status" >&2; return 1; }
    for word in missing-tier empty-controls wrong-seed \
        'g0_laws GATE-GAUNT-01 --mutations' 'g1_known_answers GATE-TRAC-01 --mutations' \
        'g2_parity GATE-GAUNT-05 --mutations'; do
        [[ $output == *"$word"* ]] || { printf 'preview omits %s\n' "$word" >&2; return 1; }
    done
}
preview --dry-run
E2E_DRY_RUN=1 preview

# shellcheck source=scripts/e2e/gates_recordable.sh
source "$script"
scratch="$(mktemp -d "$(frob_scratch_dir frob-recordable-reader.XXXXXXXX)")"
table="$scratch/table.tsv"
printf 'gate\tM1\tGATE-TEST-01\tG1:host\tNC-2001=runnable,NC-2002=not-yet-due,NC-2003=runnable\n' > "$table"

sample() {
    local variant=$1 file="$scratch/$1.input" hash
    python3 -B - "$variant" >"$file" <<'PY'
import json
import sys

variant = sys.argv[1]
gate = "GATE-TEST-01"
controls = [{"id": nc, "gate": gate, "outcome": "caught"} for nc in ["NC-2003", "NC-2001"]]
controls.insert(1, {"id": "NC-2002", "gate": gate, "outcome": "not-yet-due"})
line = {"id": gate, "line": "pass"}
doc = dict(schema="frob.gauntlet.receipt/1", seed=42, tier="G1", filter=gate,
           gates=[line], controls=controls, entries=[{"site": "host", "outcome": "pass", "synthetic": True}])
if variant == "wrong-gate":
    controls[0]["gate"] = "GATE-TEST-02"
elif variant == "duplicate":
    controls.append(controls[0])
elif variant == "missing":
    controls.pop()
elif variant == "missed":
    controls[0]["outcome"] = "missed"
elif variant == "reduced":
    line["reduced"] = True
elif variant == "wrong-tier":
    doc["tier"] = "G2"
elif variant == "mutant":
    doc["planted"] = "NC-2003"
elif variant == "wrong-seed":
    doc["seed"] = 43
elif variant == "credited-future":
    controls[1]["outcome"] = "caught"
elif variant == "missing-future":
    controls.pop(1)
elif variant == "extra-control":
    controls.append({"id":"NC-2999", "gate":gate, "outcome":"caught"})
elif variant == "wrong-site":
    doc["entries"][0]["site"] = "metal"
elif variant == "wrong-entry":
    doc["entries"][0]["outcome"] = "fail"
elif variant == "reduced-entry":
    doc["entries"][0]["reduced"] = {"count": 1, "target": 10}
elif variant == "partial":
    doc["entries"].append({"site": "host", "outcome": "skipped", "synthetic": True})
elif variant == "float-seed":
    doc["seed"] = 42.0
elif variant == "duplicate-field":
    print('{"seed":0,' + json.dumps(doc, sort_keys=True, separators=(",", ":"))[1:])
    sys.exit(0)
elif variant != "valid":
    sys.exit("unknown reader test input")
print(json.dumps(doc, sort_keys=True, separators=(",", ":")))
PY
    hash="$(b3sum --num-threads 1 --no-names "$file")"
    cp "$file" "$scratch/$hash.json"
    printf '%s\n' "$scratch/$hash.json"
}

read_sample() {
    receipt_controls "$1" "$table" G1 GATE-TEST-01 42
}

valid="$(sample valid)"
[[ $(read_sample "$valid") == $'NC-2001\nNC-2003' ]]
blocked="$scratch/with-obligation.tsv"
printf 'gate\tM1\tGATE-TEST-01\tG1:host\tNC-2001=runnable,NC-2002=obligation,NC-2003=runnable\n' > "$blocked"
if receipt_controls "$valid" "$blocked" G1 GATE-TEST-01 42; then
    printf 'accepted a table with a due obligation\n' >&2
    exit 1
fi
for variant in wrong-gate duplicate missing missed reduced wrong-tier mutant wrong-seed \
               wrong-site wrong-entry reduced-entry partial float-seed duplicate-field \
               credited-future missing-future extra-control; do
    file="$(sample "$variant")"
    if partial="$(read_sample "$file")"; then
        printf 'accepted %s\n' "$variant" >&2
        exit 1
    fi
    [[ -z $partial ]] || { printf 'emitted partial results for %s\n' "$variant" >&2; exit 1; }
done
printf ' ' >> "$valid"
if read_sample "$valid"; then
    printf 'accepted a tampered hash-named receipt\n' >&2
    exit 1
fi
printf 'gates_recordable reader passed the valid input and rejected nineteen corruptions\n'
