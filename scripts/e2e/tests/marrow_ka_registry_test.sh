#!/usr/bin/env bash
# Build-free tests of the actual comparison and selector logic. The two
# small inputs exercise the comparator only, never the gate.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
script=scripts/e2e/marrow_ka_registry.sh
# Extract marrow_compare into a scratch file before sourcing: macOS /bin/bash (3.2)
# silently reads zero bytes from `source <(cmd)` process substitutions.
marrow_fn_file="$(mktemp "${TMPDIR:-/tmp}/marrow_compare.XXXXXX")"
sed -n '/^marrow_compare() {$/,/^}$/p' "$script" > "$marrow_fn_file"
# shellcheck source=/dev/null
source "$marrow_fn_file"
reg='{"entries":[
  {"id":"ka:KA-256@host","site":"host","outcome":"obligation","first_diff":"pending",
   "synthetic":true,"determinism":"D0","measured":{"name":"bits","value":"0","threshold":"0","unit":"bits"}},
  {"id":"ka:KA-256@referee","site":"referee","outcome":"obligation"}]}'
direct="$(jq -c '.entries[0]|=(del(.first_diff)|.outcome="pass")' <<<"$reg")"
compare() {
    marrow_compare <(printf '%s\n' "$1") <(printf '%s\n' "$2") >/dev/null
}
compare "$reg" "$direct"
compare "$reg" "$(jq -c '.entries|=reverse' <<<"$direct")"
compare "$reg" "$(jq -c 'del(.entries[1])' <<<"$direct")"
reject() {
    local rc=0
    compare "$1" "$2" || rc=$?
    if ((rc!=1)); then printf 'bad comparison status %d for %s\n' "$rc" "$3" >&2; exit 1; fi
}
for edit in '.entries=[]' '.entries+=.entries' '.entries[0].outcome="fail"' \
    '.entries[0].first_diff="different"' '.entries[0].site="referee"' '.entries[0].synthetic=false' \
    '.entries[0].determinism="D3"' '.entries[0].measured.value="1"' '.entries[0].measured.threshold="1"' \
    'del(.entries[0].measured)' '.entries[1].id="other"' '.entries[1].outcome="pass"' \
    '.entries[1].outcome="fail"' '.entries[1]|=(.outcome="pass"|.measured={"value":"0","threshold":"0"})'; do
    reject "$reg" "$(jq -ce "$edit" <<<"$direct")" "$edit"
done
for edit in '.entries[0].measured.value=""' 'del(.entries[0].measured.threshold)'; do
    reject "$(jq -ce "$edit" <<<"$reg")" "$(jq -ce "$edit" <<<"$direct")" "$edit"
done

export FROB_E2E_TOOL="${FROB_E2E_TOOL:-$PWD/target/debug/frob-e2e}"
[[ -x $FROB_E2E_TOOL ]] || { printf 'missing prebuilt frob-e2e\n' >&2; exit 77; }
rc=0
out="$(FROB_MILESTONE=M1 bash "$script" --dry-run)" || rc=$?
[[ $rc == 77 ]] || { printf 'dry-run exit %s\n' "$rc" >&2; exit 1; }
printf '%s\n' "$out" | python3 -B -c '
import sys, tomllib
with open("crates/frob-conformance/registry/known_answers.toml","rb") as f:
    rows = [r for r in tomllib.load(f)["ka"] if r["section"].startswith("§13.")]
tiers = dict(G0="g0_laws", G1="g1_known_answers", G2="g2_parity", G5="g5_determinism")
want, actual, stages = [], [], []
for r in rows:
    key = r["id"] or r["slug"]
    want.extend([("g1_known_answers","ka:"+key), (tiers[r["tier"]],key)])
for line in sys.stdin:
    if line.startswith("[dry-run tier] "):
        args = line.split()
        actual.append((args[args.index("--test")+1],args[-1]))
    if line.startswith("[dry-run milestone] "):
        stages.append(line.split()[-2:])
if actual!=want or len(set(actual))!=74:
    raise SystemExit(f"Marrow selector mismatch {actual} vs {want}")
if stages!=[[r["id"] or r["slug"],max("M1",r["due"])] for r in rows]:
    raise SystemExit(f"wrong selection milestone {stages}")
print("Marrow verified 74 ordered selectors, 3 positive and 16 negative comparisons")
'
