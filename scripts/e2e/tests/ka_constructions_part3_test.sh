#!/usr/bin/env bash
# Build-free regression checks for KA3 selectors and receipt comparison.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
script=scripts/e2e/ka_constructions_part3.sh
# Extract ka3_compare into a scratch file before sourcing: macOS /bin/bash (3.2)
# silently reads zero bytes from `source <(cmd)` process substitutions.
ka3_fn_file="$(mktemp "${TMPDIR:-/tmp}/ka3_compare.XXXXXX")"
sed -n '/^ka3_compare() {$/,/^}$/p' "$script" > "$ka3_fn_file"
# shellcheck source=/dev/null
source "$ka3_fn_file"
row='{"id":"ka:KA-172@host","site":"host","outcome":"obligation","first_diff":"pending",
      "determinism":"D3","synthetic":true,
      "measured":{"name":"residual","value":"1e-9","unit":"component","threshold":"<= 1e-7"}}'
registry="$(jq -c '{entries:[.]}' <<<"$row")"
direct="$(jq -c '.entries[0]|=(del(.first_diff)|.outcome="pass")' <<<"$registry")"
compare() {
    ka3_compare <(printf '%s\n' "$registry") <(printf '%s\n' "$1")
}
compare "$direct" >/dev/null
# One measured host can coexist with an unavailable referee. An unknown
# site, a failed site or an empty pass cannot hide behind the host result.
registry="$(jq -c '.entries[0].id="ka:KA-176@host" | .entries+=[{id:"ka:KA-176@referee",site:"referee",outcome:"obligation"}]' <<<"$registry")"
direct="$(jq -c '.entries[0].id="ka:KA-176@host"' <<<"$direct")"
mixed="$(jq -c '.entries+=[{id:"ka:KA-176@referee",site:"referee",outcome:"skipped"}]' <<<"$direct")"
compare "$mixed" >/dev/null
compare "$direct" >/dev/null
for change in '.entries=[]' '.entries+=.entries' '.entries[0].outcome="fail"' \
    '.entries[0].synthetic=false' '.entries[0].determinism="D0"' '.entries[0].site="referee"' \
    '.entries[0].measured.threshold="<= 1"' '.entries[0].measured.value="0"' \
    '.entries[0].first_diff="different"' 'del(.entries[0].measured)' \
    '.entries[1].site="device"' '.entries[1].id="other"' '.entries[1].outcome="pass"' \
    '.entries[1].outcome="fail"'; do
    changed="$(jq -ce "$change" <<<"$mixed")"
    status=0
    compare "$changed" >/dev/null || status=$?
    if [[ $status != 1 ]]; then
        printf 'expected rejection of %s, status %s\n' "$change" "$status" >&2
        exit 1
    fi
done

# An explicit dry run uses only the existing log writer. Compare exact
# order and targets, including both G5 rows and the peer G0 lookup.
export FROB_E2E_TOOL="${FROB_E2E_TOOL:-$PWD/target/debug/frob-e2e}"
[[ -x $FROB_E2E_TOOL ]] || { printf 'prebuilt frob-e2e unavailable\n' >&2; exit 77; }
status=0
output="$(bash "$script" --dry-run)" || status=$?
[[ $status == 77 ]] || { printf 'dry-run exit %s\n' "$status" >&2; exit 1; }
printf '%s\n' "$output" | python3 -B -c '
import sys,tomllib
from itertools import zip_longest
with open("crates/frob-conformance/registry/known_answers.toml","rb") as f:
    data=tomllib.load(f)["ka"]
targets={"G0":"g0_laws","G1":"g1_known_answers","G3":"g3_metamorphic","G5":"g5_determinism"}
want=[]
for n in range(142,191):
    key=f"KA-{n}"
    row,=[r for r in data if r["id"]==key]
    want.extend([("g1_known_answers","ka:"+key),(targets[row["tier"]],key)])
seen=[]
for line in sys.stdin:
    if line.startswith("[dry-run tier] "):
        args=line.split()
        seen.append((args[args.index("--test")+1],args[-1]))
for i,(a,b) in enumerate(zip_longest(seen,want)):
    if a!=b:
        raise SystemExit(f"selector {i}: observed {a}, expected {b}")
print(f"KA3 verified {len(seen)} ordered selectors and 14 receipt negatives")
'

# Behavioral --verify-plants replay through the real frob-e2e emitter & linter:
# extract the actual plant-check loop from scripts/e2e/ka_constructions_part3.sh
# and prove every declared plant exits 1, passes `frob-e2e lint`, marks
# GATE-GAUNT-02 measured_ok=false with controls_caught>=1, and fails only its
# plant-named assert. The negative control omits --gate on the first arm: that log
# must not call the gate measured, and `frob-e2e lint` must refuse it with
# [no-control] once it does.
scratch_root="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/ka3-plant-lint-$$"
mkdir -p "$scratch_root/inputs" "$scratch_root/logs"
loop_snippet="$scratch_root/plant_loop.sh"
sed -n '/^    for plant in /,/^    done$/p' "$script" > "$loop_snippet"
[[ -s $loop_snippet ]] || { printf 'failed to extract plant loop from %s\n' "$script" >&2; exit 1; }
chapter_stub="$scratch_root/chapter.out"
: > "$chapter_stub"
for p in duplicate to-set-eligible owner-missing printed-edit; do
    f="$scratch_root/inputs/$p.toml"
    printf 'stub=%s\n' "$p" > "$f"
    printf 'KA3_REJECT %s %s\n' "$p" "$f" >> "$chapter_stub"
done

replay_driver="$scratch_root/replay_driver.sh"
cat > "$replay_driver" <<'DRV'
#!/usr/bin/env bash
set -euo pipefail
snippet_path="$1"
chapter="$2"
# shellcheck source=scripts/e2e/lib.sh
source scripts/e2e/lib.sh
e2e_init ka_constructions_part3 N10-KA3
gate=GATE-GAUNT-02
e2e_gate "$gate"
e2e_step coverage_table "Replay plant loop"
marker() {
    awk -v key="$1 " 'index($0,key){n++; print substr($0,index($0,key)+length(key))} END{if(n!=1)exit 1}' "$chapter"
}
e2e_metric open-tolerances 0 rows == 0 --gate "$gate"
e2e_metric open-controls 0 rows == 0 --gate "$gate"
# shellcheck source=/dev/null
source "$snippet_path"
DRV

run_plant_replay() {
    local active_plant="$1" snippet_path="$2" logs_dir="$3"
    local rc=0
    E2E_LOGS_ROOT="$logs_dir" \
    E2E_PLANT_FAILURE="$active_plant" \
    FROB_KA_SCRATCH="$scratch_root/inputs" \
        bash "$replay_driver" "$snippet_path" "$chapter_stub" >/dev/null 2>&1 || rc=$?
    return "$rc"
}

for p in to-set-eligible owner-missing printed-edit; do
    p_logs="$scratch_root/logs/$p"
    mkdir -p "$p_logs"
    rc=0
    run_plant_replay "$p" "$loop_snippet" "$p_logs" || rc=$?
    [[ $rc == 1 ]] || { printf 'plant %s exited %s (expected 1)\n' "$p" "$rc" >&2; exit 1; }
    stem="$(cat "$p_logs/ka_constructions_part3/LATEST")"
    log="$p_logs/ka_constructions_part3/$stem.ndjson"
    "$FROB_E2E_TOOL" lint "$log" >/dev/null
    python3 -B - "$log" "$p" <<'PY'
import json, sys
log_path, plant = sys.argv[1], sys.argv[2]
failed = []
summary = None
with open(log_path, encoding="utf-8") as fh:
    for line in fh:
        ev = json.loads(line)
        if ev.get("event") == "assert" and ev.get("status") == "fail":
            failed.append(ev.get("name", ""))
        elif ev.get("event") == "summary":
            summary = ev
assert len(failed) == 1 and plant in failed[0], f"{plant}: bad failed asserts {failed}"
assert summary is not None, f"{plant}: missing summary"
gates = [g for g in summary["gates"] if g["id"] == "GATE-GAUNT-02"]
assert len(gates) == 1, f"{plant}: missing GATE-GAUNT-02 in {summary['gates']}"
assert gates[0]["measured_ok"] is False, f"{plant}: expected measured_ok=false, got {gates[0]}"
assert gates[0]["controls_caught"] >= 1, f"{plant}: expected controls_caught>=1, got {gates[0]}"
PY
done

# Negative control: reproducing the pre-fix loop (to-set-eligible first, no --gate)
# catches no control. A failed run calls no gate measured, so its log is clean; the
# same log with that claim must fail `frob-e2e lint` with [no-control].
broken_snippet="$scratch_root/broken_loop.sh"
# shellcheck disable=SC2016
sed 's/for plant in duplicate to-set-eligible owner-missing printed-edit;/for plant in to-set-eligible owner-missing printed-edit duplicate;/; s/ --gate "\$gate"$//' "$loop_snippet" > "$broken_snippet"
neg_logs="$scratch_root/logs/neg-no-control"
mkdir -p "$neg_logs"
neg_rc=0
run_plant_replay "to-set-eligible" "$broken_snippet" "$neg_logs" || neg_rc=$?
[[ $neg_rc == 1 ]] || { printf 'negative control exited %s (expected 1)\n' "$neg_rc" >&2; exit 1; }
neg_stem="$(cat "$neg_logs/ka_constructions_part3/LATEST")"
neg_log="$neg_logs/ka_constructions_part3/$neg_stem.ndjson"
"$FROB_E2E_TOOL" lint "$neg_log" >/dev/null
claimed_log="$neg_logs/claimed.ndjson"
python3 -B - "$neg_log" "$claimed_log" <<'PY'
import json, sys
lines = open(sys.argv[1], encoding="utf-8").read().splitlines()
summary = [i for i, line in enumerate(lines) if json.loads(line).get("event") == "summary"]
assert len(summary) == 1, summary
i = summary[0]
gate = '{"id":"GATE-GAUNT-02","measured_ok":false,"controls_caught":0}'
assert lines[i].count(gate) == 1, lines[i]
lines[i] = lines[i].replace(gate, gate.replace("false", "true"))
with open(sys.argv[2], "x", encoding="utf-8") as fh:
    fh.write("\n".join(lines) + "\n")
PY
lint_rc=0
lint_out="$("$FROB_E2E_TOOL" lint "$claimed_log" 2>&1)" || lint_rc=$?
if [[ $lint_rc == 0 ]] || ! grep -Fq "no-control" <<<"$lint_out"; then
    printf 'negative control failed to trigger [no-control] lint (rc=%s): %s\n' "$lint_rc" "$lint_out" >&2
    exit 1
fi
printf 'KA3 verified 3/3 plant replays through frob-e2e lint + 1 negative no-control check\n'
